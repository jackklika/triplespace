//! z-base-32, the text form of identifiers (01 §3.3; 0006 §2), and the key ID of a public key
//! (0015 §1), in one place (0121 §1). `scatter-log`'s instance keys and `scatter-actors`'
//! actor keys both take them from here, so a key ID has one encoding (22 §1.2 rule 4) and
//! one type, [`KeyId`] (22 §1.2 rule 14; 0129 §2).

use std::fmt;

use sha2::Digest as _;

/// The alphabet of z-base-32, in the order of its values.
const ALPHABET: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";

/// z-base-32 as Scatterbase writes it: the alphabet `ybndrfg8ejkmcpqxot1uwisza345h769`, no
/// padding (implements 0121 §1).
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u64 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        buffer = (buffer << 8) | u64::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// The key ID of a public key: z-base-32 of its SHA-256 (0015 §1; 0006 §6), 52 characters.
///
/// It is a type with a private field (22 §1.2 rule 14; 0129 §2, A7), so a function that
/// looks a key up takes a `&KeyId` and cannot be handed any other text. Two functions make
/// one: [`KeyId::of`], from the public key, and [`KeyId::parse`], which checks text that
/// claims to be a key ID (from a URL, a signature, a stored row) and changes nothing in it.
/// The `key_id` a record carries stays text as written, and is compared with
/// [`KeyId::of`] of the record's public key where the record is validated.
///
/// A lookup takes the type:
///
/// ```
/// use scatter_zbase32::KeyId;
/// fn holder(_key: &KeyId) {}
/// let text = KeyId::of(&[7; 32]).to_string();
/// let id = KeyId::parse(&text).unwrap();
/// holder(&id);
/// ```
///
/// and text that was not checked is not a key ID:
///
/// ```compile_fail
/// use scatter_zbase32::KeyId;
/// fn holder(_key: &KeyId) {}
/// let text = KeyId::of(&[7; 32]).to_string();
/// let id = KeyId::parse(&text).unwrap();
/// holder(&text);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyId(String);

/// The length of a key ID: 256 bits, five to a character.
const KEY_ID_LEN: usize = 52;

impl KeyId {
    /// The key ID of `public_key`.
    #[must_use]
    pub fn of(public_key: &[u8]) -> Self {
        Self(encode(&sha2::Sha256::digest(public_key)))
    }

    /// `text` as a key ID, if it is one some public key could have: 52 characters of the
    /// alphabet, the last of them carrying the hash's one remaining bit (`y` or `o`). The
    /// text is taken as written: nothing is trimmed and no case is folded, so another
    /// spelling of a key ID is not that key ID.
    ///
    /// # Errors
    ///
    /// [`NotAKeyId`] for any other text.
    pub fn parse(text: &str) -> Result<Self, NotAKeyId> {
        let bytes = text.as_bytes();
        let shaped = bytes.len() == KEY_ID_LEN
            && bytes.iter().all(|b| ALPHABET.contains(b))
            && matches!(bytes[KEY_ID_LEN - 1], b'y' | b'o');
        if shaped {
            Ok(Self(text.to_owned()))
        } else {
            Err(NotAKeyId)
        }
    }

    /// The key ID as text, for a statement's parameter, a record's field or a response.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Text that is not a key ID ([`KeyId::parse`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAKeyId;

impl fmt::Display for NotAKeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a key ID: 52 characters of z-base-32 are expected")
    }
}

impl std::error::Error for NotAKeyId {}

#[cfg(test)]
mod tests {
    use super::*;

    // 0121 §1: one z-base-32 and one key ID, pinned by the vectors both earlier copies used.
    #[test]
    fn vectors_and_key_ids() {
        assert_eq!(encode(b""), "");
        assert_eq!(encode(&[0x00]), "yy");
        assert_eq!(encode(&[0xff]), "9h");
        assert_eq!(encode(b"hello"), "pb1sa5dx");
        assert_eq!(encode(&[0x10, 0x11, 0x10]), "nyety");
        let id = KeyId::of(&[7; 32]);
        assert_eq!(id.as_str().len(), 52, "256 bits in z-base-32");
        assert_eq!(id.as_str(), encode(&sha2::Sha256::digest([7; 32])));
        assert_eq!(id.to_string(), id.as_str());
    }

    // 0129 §2; 22 §1.2 rule 14: text becomes a key ID only where it is one, as written.
    #[test]
    fn parse_takes_what_of_makes_and_nothing_else() {
        for seed in 0..=255u8 {
            let id = KeyId::of(&[seed; 32]);
            assert_eq!(KeyId::parse(id.as_str()), Ok(id));
        }
        let good = KeyId::of(&[7; 32]).to_string();
        assert_eq!(KeyId::parse(""), Err(NotAKeyId));
        assert_eq!(KeyId::parse(&good[..51]), Err(NotAKeyId), "too short");
        assert_eq!(
            KeyId::parse(&format!("{good}y")),
            Err(NotAKeyId),
            "too long"
        );
        // `l`, `v`, `0` and `2` are not in the alphabet.
        for letter in ["l", "v", "0", "2", "-", " ", "é"] {
            let wrong = format!("{letter}{}", &good[letter.len()..]);
            assert_eq!(wrong.len(), 52);
            assert_eq!(KeyId::parse(&wrong), Err(NotAKeyId), "{letter}");
        }
        // Another spelling is another text: no case is folded and nothing is trimmed.
        assert_eq!(KeyId::parse(&good.to_uppercase()), Err(NotAKeyId));
        assert_eq!(KeyId::parse(&format!(" {}", &good[1..])), Err(NotAKeyId));
        // The last character holds one bit of the hash, so only two letters can end one.
        let ends: std::collections::BTreeSet<char> = (0..=255u8)
            .map(|seed| KeyId::of(&[seed; 32]).as_str().chars().last().unwrap())
            .collect();
        assert_eq!(ends.into_iter().collect::<String>(), "oy");
        assert_eq!(KeyId::parse(&format!("{}b", &good[..51])), Err(NotAKeyId));
    }
}

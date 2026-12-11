//! [C2SP signed notes](https://c2sp.org/signed-note): the envelope every checkpoint and
//! segment manifest is signed in (0006 §6).
//!
//! ```text
//! <text, one or more lines>
//!
//! — <name> <base64(key hash[0..4] ‖ signature)>
//! ```
//!
//! The signature is over the text, trailing newline included, by a key of a
//! [`Scheme`](crate::scheme::Scheme): Ed25519 in every log this version writes. The key
//! hash is `SHA-256(name ‖ "\n" ‖ type ‖ public key)`, where the type is the scheme's
//! signature type, `0x01` for Ed25519; its first four bytes let a verifier pick the key
//! without trying every one. A verifier's text form is
//! `<name>+<hash as 8 hex digits>+<base64(type ‖ public key)>`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest as _, Sha256};

use crate::scheme::{PublicKey, Schemes, Signer};

/// The signed-note algorithm byte for Ed25519.
pub const ALG_ED25519: u8 = 0x01;

/// The signature line prefix: an em dash and a space.
pub const SIGNATURE_PREFIX: &str = "\u{2014} ";

/// Why bytes are not a signed note, or a note does not verify.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NoteError {
    /// Not UTF-8, no blank line, or a malformed line.
    #[error("signed note: {0}")]
    Malformed(&'static str),
    /// A name with whitespace or `+`, or empty.
    #[error("signed note: `{0}` is not a valid key name")]
    Name(String),
    /// Not base64, or the wrong length.
    #[error("signed note: bad signature encoding")]
    Encoding,
    /// A key string is not `name+hash+key`.
    #[error("signed note: bad verifier `{0}`")]
    Verifier(String),
    /// The bytes are not a public key of the scheme.
    #[error("signed note: bad public key")]
    PublicKey,
    /// No signature by a known key verified.
    #[error("signed note: no signature verifies")]
    Unverified,
}

/// Whether a name may sign a note: non-empty, no whitespace, no `+`.
#[must_use]
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('+') && !name.chars().any(char::is_whitespace)
}

/// The key hash of a name and an Ed25519 public key.
#[must_use]
pub fn key_hash(name: &str, public_key: &[u8; 32]) -> [u8; 32] {
    key_hash_of(name, &[ALG_ED25519], public_key)
}

/// The key hash of a name, a signature type and a public key of that type.
#[must_use]
pub fn key_hash_of(name: &str, note_type: &[u8], public_key: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(name.as_bytes());
    h.update(b"\n");
    h.update(note_type);
    h.update(public_key);
    h.finalize().into()
}

/// A key that signs notes, with the name it signs under.
pub struct NoteSigner<'a> {
    name: String,
    key: Box<dyn Signer + 'a>,
}

impl std::fmt::Debug for NoteSigner<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoteSigner")
            .field("name", &self.name)
            .field("alg", &self.key.scheme().alg())
            .finish_non_exhaustive()
    }
}

impl<'a> NoteSigner<'a> {
    /// A signer for `name`, with a key of any scheme, owned or borrowed.
    pub fn new(name: &str, key: impl Signer + 'a) -> Result<Self, NoteError> {
        if !is_name(name) {
            return Err(NoteError::Name(name.to_string()));
        }
        Ok(Self {
            name: name.to_string(),
            key: Box::new(key),
        })
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The matching verifier.
    #[must_use]
    pub fn verifier(&self) -> NoteVerifier {
        NoteVerifier::with_key(&self.name, PublicKey::of(&*self.key)).expect("the name was checked")
    }

    /// Signs the text, which must end with a newline, and returns the complete note.
    pub fn sign(&self, text: &str) -> Result<Note, NoteError> {
        Note::check_text(text)?;
        let sig = self.key.sign(text.as_bytes());
        let hash = key_hash_of(
            &self.name,
            self.key.scheme().note_type(),
            &self.key.public_key(),
        );
        let mut bytes = hash[..4].to_vec();
        bytes.extend_from_slice(&sig);
        Ok(Note {
            text: text.to_string(),
            signatures: vec![NoteSignature {
                name: self.name.clone(),
                bytes,
            }],
        })
    }
}

/// A key that verifies notes signed under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteVerifier {
    name: String,
    public_key: PublicKey,
    hash: [u8; 32],
}

impl NoteVerifier {
    /// A verifier for `name` and an Ed25519 public key.
    #[cfg(feature = "ed25519")]
    pub fn new(name: &str, public_key: [u8; 32]) -> Result<Self, NoteError> {
        if !is_name(name) {
            return Err(NoteError::Name(name.to_string()));
        }
        let key = PublicKey::ed25519(public_key).ok_or(NoteError::PublicKey)?;
        Self::with_key(name, key)
    }

    /// A verifier for `name` and a public key of any scheme.
    pub fn with_key(name: &str, public_key: PublicKey) -> Result<Self, NoteError> {
        if !is_name(name) {
            return Err(NoteError::Name(name.to_string()));
        }
        let hash = key_hash_of(name, public_key.scheme().note_type(), public_key.bytes());
        Ok(Self {
            name: name.to_string(),
            public_key,
            hash,
        })
    }

    /// Parses `name+hash+base64(type ‖ key)` for a type of the default set: Ed25519's
    /// `0x01`.
    pub fn parse(s: &str) -> Result<Self, NoteError> {
        Self::parse_with(s, &Schemes::default())
    }

    /// Parses `name+hash+base64(type ‖ key)`, where the type is one of `schemes`.
    pub fn parse_with(s: &str, schemes: &Schemes) -> Result<Self, NoteError> {
        let bad = || NoteError::Verifier(s.to_string());
        let mut parts = s.splitn(3, '+');
        let (name, hash, key) = (
            parts.next().ok_or_else(bad)?,
            parts.next().ok_or_else(bad)?,
            parts.next().ok_or_else(bad)?,
        );
        let key = BASE64.decode(key).map_err(|_| bad())?;
        let (scheme, pk) = schemes.split_note_key(&key).ok_or_else(bad)?;
        let public_key = PublicKey::new(scheme, pk).ok_or_else(bad)?;
        let v = Self::with_key(name, public_key)?;
        if hash != v.hash_hex() {
            return Err(bad());
        }
        Ok(v)
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The public key.
    #[must_use]
    pub fn public_key(&self) -> &PublicKey {
        &self.public_key
    }

    /// The first four bytes of the key hash, as eight hex digits.
    #[must_use]
    pub fn hash_hex(&self) -> String {
        scatter_log::hash::hex(&self.hash[..4])
    }

    /// The text form, `name+hash+base64(type ‖ key)`.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut key = self.public_key.scheme().note_type().to_vec();
        key.extend_from_slice(self.public_key.bytes());
        format!("{}+{}+{}", self.name, self.hash_hex(), BASE64.encode(key))
    }

    /// Whether a signature line's bytes are by this key over `text`.
    #[must_use]
    pub fn verifies(&self, text: &str, sig: &NoteSignature) -> bool {
        if sig.name != self.name || sig.bytes.len() < 4 || sig.bytes[..4] != self.hash[..4] {
            return false;
        }
        self.public_key.verify(text.as_bytes(), &sig.bytes[4..])
    }
}

/// One signature line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSignature {
    /// The key name.
    pub name: String,
    /// Four bytes of key hash, then the signature.
    pub bytes: Vec<u8>,
}

/// A note: text and the signatures on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The signed text, trailing newline included.
    pub text: String,
    /// The signatures, in order.
    pub signatures: Vec<NoteSignature>,
}

impl Note {
    fn check_text(text: &str) -> Result<(), NoteError> {
        if text.is_empty() || !text.ends_with('\n') {
            return Err(NoteError::Malformed("the text ends with a newline"));
        }
        if text.contains("\n\n") || text.starts_with('\n') {
            return Err(NoteError::Malformed("the text has no blank line"));
        }
        if text.lines().any(|l| l.starts_with(SIGNATURE_PREFIX)) {
            return Err(NoteError::Malformed("a text line begins like a signature"));
        }
        Ok(())
    }

    /// Parses a note's bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, NoteError> {
        let s = std::str::from_utf8(bytes).map_err(|_| NoteError::Malformed("not UTF-8"))?;
        let (text, sigs) = s
            .split_once("\n\n")
            .ok_or(NoteError::Malformed("no blank line"))?;
        let text = format!("{text}\n");
        Self::check_text(&text)?;
        if !sigs.ends_with('\n') {
            return Err(NoteError::Malformed("the note ends with a newline"));
        }
        let mut signatures = Vec::new();
        for line in sigs.split_terminator('\n') {
            let rest = line
                .strip_prefix(SIGNATURE_PREFIX)
                .ok_or(NoteError::Malformed("a signature line"))?;
            let (name, b64) = rest
                .split_once(' ')
                .ok_or(NoteError::Malformed("a signature line"))?;
            if !is_name(name) {
                return Err(NoteError::Name(name.to_string()));
            }
            let bytes = BASE64.decode(b64).map_err(|_| NoteError::Encoding)?;
            if bytes.len() < 5 {
                return Err(NoteError::Encoding);
            }
            signatures.push(NoteSignature {
                name: name.to_string(),
                bytes,
            });
        }
        if signatures.is_empty() {
            return Err(NoteError::Malformed("no signature"));
        }
        Ok(Self { text, signatures })
    }

    /// The note's bytes.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = self.text.clone();
        out.push('\n');
        for s in &self.signatures {
            out.push_str(SIGNATURE_PREFIX);
            out.push_str(&s.name);
            out.push(' ');
            out.push_str(&BASE64.encode(&s.bytes));
            out.push('\n');
        }
        out
    }

    /// Adds a signature by `signer`.
    pub fn add_signature(&mut self, signer: &NoteSigner<'_>) -> Result<(), NoteError> {
        let fresh = signer.sign(&self.text)?;
        self.signatures.extend(fresh.signatures);
        Ok(())
    }

    /// The verifiers among `verifiers` whose signature on this note checks out.
    #[must_use]
    pub fn verified_by<'a>(&self, verifiers: &'a [NoteVerifier]) -> Vec<&'a NoteVerifier> {
        verifiers
            .iter()
            .filter(|v| self.signatures.iter().any(|s| v.verifies(&self.text, s)))
            .collect()
    }

    /// Checks that at least one of `verifiers` signed the note.
    pub fn verify(&self, verifiers: &[NoteVerifier]) -> Result<(), NoteError> {
        if self.verified_by(verifiers).is_empty() {
            Err(NoteError::Unverified)
        } else {
            Ok(())
        }
    }
}

#[cfg(all(test, feature = "ed25519"))]
mod tests {
    use ed25519_dalek::SigningKey;

    use super::*;
    use crate::scheme::Ed25519;
    use crate::scheme::testing::{Toy, ToyKey};

    fn signer(seed: u8, name: &str) -> NoteSigner<'static> {
        NoteSigner::new(name, SigningKey::from_bytes(&[seed; 32])).unwrap()
    }

    #[test]
    fn a_note_by_another_scheme_verifies_and_ed25519_alone_does_not_read_its_key() {
        let key = ToyKey([5; 48]);
        let s = NoteSigner::new("example.org/log/local", &key).unwrap();
        let note = s.sign("example.org/log/local\n42\nAAAA\n").unwrap();
        assert_eq!(note.signatures[0].bytes.len(), 4 + 65);
        let back = Note::parse(note.to_text().as_bytes()).unwrap();
        back.verify(&[s.verifier()]).unwrap();
        // An Ed25519 key under the same name is another key hash: it does not verify.
        let ed = signer(1, "example.org/log/local");
        assert_eq!(back.verify(&[ed.verifier()]), Err(NoteError::Unverified));
        // The text form names the scheme by its type, and only a set with it reads it.
        let text = s.verifier().to_text();
        assert!(matches!(
            NoteVerifier::parse(&text),
            Err(NoteError::Verifier(_))
        ));
        let both = Schemes::of(&[&Ed25519, &Toy]);
        assert_eq!(
            NoteVerifier::parse_with(&text, &both).unwrap(),
            s.verifier()
        );
        assert_eq!(
            NoteVerifier::parse_with(&ed.verifier().to_text(), &both).unwrap(),
            ed.verifier()
        );
        // Two lines of two schemes on one note: each verifier finds its own.
        let mut two = back;
        two.add_signature(&ed).unwrap();
        assert_eq!(two.verified_by(&[s.verifier(), ed.verifier()]).len(), 2);
        assert_eq!(Note::parse(two.to_text().as_bytes()).unwrap(), two);
    }

    #[test]
    fn sign_parse_verify() {
        let s = signer(1, "example.org/log/local");
        let note = s.sign("example.org/log/local\n42\nAAAA\n").unwrap();
        let text = note.to_text();
        assert!(
            text.starts_with("example.org/log/local\n42\nAAAA\n\n\u{2014} example.org/log/local ")
        );
        assert!(text.ends_with('\n'));
        let back = Note::parse(text.as_bytes()).unwrap();
        assert_eq!(back, note);
        back.verify(&[s.verifier()]).unwrap();
        let other = signer(2, "example.org/log/local");
        assert_eq!(back.verify(&[other.verifier()]), Err(NoteError::Unverified));
        // A tampered text fails.
        let mut tampered = back.clone();
        tampered.text = "example.org/log/local\n43\nAAAA\n".into();
        assert_eq!(tampered.verify(&[s.verifier()]), Err(NoteError::Unverified));
        // Two signatures: either verifier accepts.
        let mut both = back;
        both.add_signature(&other).unwrap();
        assert_eq!(both.verified_by(&[s.verifier(), other.verifier()]).len(), 2);
        assert_eq!(Note::parse(both.to_text().as_bytes()).unwrap(), both);
    }

    #[test]
    fn verifier_text_form_round_trips() {
        let s = signer(3, "witness.example");
        let v = s.verifier();
        let text = v.to_text();
        assert!(text.starts_with("witness.example+"));
        assert_eq!(text.split('+').nth(1).unwrap().len(), 8);
        assert_eq!(NoteVerifier::parse(&text).unwrap(), v);
        let (name, rest) = text.split_once('+').unwrap();
        let (hash, key) = rest.split_once('+').unwrap();
        let flipped = if hash.starts_with('0') { "1" } else { "0" };
        let wrong = format!("{name}+{flipped}{}+{key}", &hash[1..]);
        assert!(matches!(
            NoteVerifier::parse(&wrong),
            Err(NoteError::Verifier(_))
        ));
        assert!(matches!(
            NoteVerifier::parse("nohash"),
            Err(NoteError::Verifier(_))
        ));
        assert!(matches!(
            NoteVerifier::new("bad name", [0; 32]),
            Err(NoteError::Name(_))
        ));
        assert!(matches!(
            NoteVerifier::new("a+b", [0; 32]),
            Err(NoteError::Name(_))
        ));
    }

    #[test]
    fn malformed_notes_are_refused() {
        let s = signer(1, "n");
        assert!(matches!(s.sign("no newline"), Err(NoteError::Malformed(_))));
        assert!(matches!(s.sign("a\n\nb\n"), Err(NoteError::Malformed(_))));
        assert!(matches!(
            s.sign("\u{2014} x\n"),
            Err(NoteError::Malformed(_))
        ));
        assert!(matches!(
            Note::parse(b"text\n"),
            Err(NoteError::Malformed(_))
        ));
        assert!(matches!(
            Note::parse(b"text\n\n"),
            Err(NoteError::Malformed(_))
        ));
        assert!(matches!(
            Note::parse(b"text\n\n- n AAAA\n"),
            Err(NoteError::Malformed(_))
        ));
        assert!(matches!(
            Note::parse("text\n\n\u{2014} n !!!\n".as_bytes()),
            Err(NoteError::Encoding)
        ));
        assert!(matches!(
            Note::parse("text\n\n\u{2014} n AAAA".as_bytes()),
            Err(NoteError::Malformed(_))
        ));
    }
}

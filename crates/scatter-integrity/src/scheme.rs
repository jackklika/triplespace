//! The signature seam (0006 A38): every signature this crate makes or checks
//! goes through a [`Scheme`], so a log can be signed with another algorithm than Ed25519
//! without a change to this crate.
//!
//! - A [`Scheme`] is an algorithm: its name in `key:` records and signature maps, its
//!   signed-note signature type, and how a signature is checked.
//! - A [`Signer`] is a private key of one scheme.
//! - A [`PublicKey`] is public key bytes with their scheme.
//! - [`Schemes`] is the set a verifier accepts. Its default is `Ed25519` alone, which
//!   is every log this version writes, and is empty when the crate is built without the
//!   `ed25519` feature.
//!
//! Both kinds of signer go through it: the instance key (checkpoints, segment manifests,
//! instance and founding attestations) and an actor's own key (client signatures). Each
//! names its algorithm where its public key is registered, in the `alg` of its key
//! record, and [`Schemes::public_key`] turns that name and the key's bytes into a
//! [`PublicKey`].
//!
//! Public keys and signatures are byte strings of any length: a scheme checks its own.

use std::fmt;

#[cfg(feature = "ed25519")]
use ed25519_dalek::{Signature, SigningKey, Verifier as _, VerifyingKey};
#[cfg(feature = "ed25519")]
use scatter_log::registry::ALG_ED25519;

/// A signature algorithm.
pub trait Scheme: Send + Sync {
    /// The name in a `key:` record's `alg` and in a signature map: `ed25519`.
    fn alg(&self) -> &'static str;

    /// The [signed-note](https://c2sp.org/signed-note) signature type: the bytes that go
    /// before the public key in a key hash and in a verifier's text form. One assigned
    /// byte, or `0xff` and a longer identifier for a type without one.
    fn note_type(&self) -> &'static [u8];

    /// Whether the bytes are a public key of this scheme.
    fn is_public_key(&self, public_key: &[u8]) -> bool;

    /// Whether the bytes have the shape of a signature of this scheme.
    fn is_signature(&self, signature: &[u8]) -> bool;

    /// Whether `signature` is by `public_key` over `message`. False for a key or a
    /// signature of the wrong shape.
    fn verify(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> bool;
}

/// A private key that signs under one scheme.
pub trait Signer: Send + Sync {
    /// The algorithm.
    fn scheme(&self) -> &'static dyn Scheme;

    /// The public key bytes.
    fn public_key(&self) -> Vec<u8>;

    /// Signs the message.
    fn sign(&self, message: &[u8]) -> Vec<u8>;
}

impl<T: Signer + ?Sized> Signer for &T {
    fn scheme(&self) -> &'static dyn Scheme {
        (**self).scheme()
    }

    fn public_key(&self) -> Vec<u8> {
        (**self).public_key()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        (**self).sign(message)
    }
}

/// A public key with its scheme.
#[derive(Clone)]
pub struct PublicKey {
    scheme: &'static dyn Scheme,
    bytes: Vec<u8>,
}

impl PublicKey {
    /// The key, or `None` when the bytes are not a public key of the scheme.
    #[must_use]
    pub fn new(scheme: &'static dyn Scheme, bytes: &[u8]) -> Option<Self> {
        scheme.is_public_key(bytes).then(|| Self {
            scheme,
            bytes: bytes.to_vec(),
        })
    }

    /// An Ed25519 public key, or `None` when the bytes are not a valid point.
    #[cfg(feature = "ed25519")]
    #[must_use]
    pub fn ed25519(bytes: [u8; 32]) -> Option<Self> {
        Self::new(&Ed25519, &bytes)
    }

    /// The public key of a signer.
    #[must_use]
    pub fn of(signer: &dyn Signer) -> Self {
        Self {
            scheme: signer.scheme(),
            bytes: signer.public_key(),
        }
    }

    /// The algorithm.
    #[must_use]
    pub fn scheme(&self) -> &'static dyn Scheme {
        self.scheme
    }

    /// The bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether `signature` is by this key over `message`.
    #[must_use]
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        self.scheme.verify(&self.bytes, message, signature)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublicKey")
            .field("alg", &self.scheme.alg())
            .field("bytes", &self.bytes)
            .finish()
    }
}

impl PartialEq for PublicKey {
    fn eq(&self, other: &Self) -> bool {
        self.scheme.alg() == other.scheme.alg() && self.bytes == other.bytes
    }
}

impl Eq for PublicKey {}

/// The algorithms a verifier accepts.
#[derive(Clone)]
pub struct Schemes(Vec<&'static dyn Scheme>);

impl Schemes {
    /// These schemes and no other. A later scheme with the name or the note type of an
    /// earlier one is left out.
    #[must_use]
    pub fn of(schemes: &[&'static dyn Scheme]) -> Self {
        let mut out: Vec<&'static dyn Scheme> = Vec::new();
        for s in schemes {
            if !out
                .iter()
                .any(|o| o.alg() == s.alg() || o.note_type() == s.note_type())
            {
                out.push(*s);
            }
        }
        Self(out)
    }

    /// The scheme with a name.
    #[must_use]
    pub fn by_alg(&self, alg: &str) -> Option<&'static dyn Scheme> {
        self.0.iter().copied().find(|s| s.alg() == alg)
    }

    /// The public key a key record registers: its `alg` and its bytes. `None` when the
    /// algorithm is not in the set, or the bytes are not a public key of it.
    #[must_use]
    pub fn public_key(&self, alg: &str, bytes: &[u8]) -> Option<PublicKey> {
        PublicKey::new(self.by_alg(alg)?, bytes)
    }

    /// The scheme whose note type `key` begins with, and the public key after it: how
    /// a verifier's text form names its algorithm.
    #[must_use]
    pub fn split_note_key<'a>(&self, key: &'a [u8]) -> Option<(&'static dyn Scheme, &'a [u8])> {
        self.0
            .iter()
            .find_map(|s| Some((*s, key.strip_prefix(s.note_type())?)))
    }

    /// The names, in order.
    pub fn algs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().map(|s| s.alg())
    }
}

impl Default for Schemes {
    /// Ed25519 alone; no scheme at all without the `ed25519` feature.
    fn default() -> Self {
        #[cfg(feature = "ed25519")]
        let built_in: Vec<&'static dyn Scheme> = vec![&Ed25519];
        #[cfg(not(feature = "ed25519"))]
        let built_in: Vec<&'static dyn Scheme> = Vec::new();
        Self(built_in)
    }
}

impl fmt::Debug for Schemes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.algs()).finish()
    }
}

impl PartialEq for Schemes {
    fn eq(&self, other: &Self) -> bool {
        self.algs().eq(other.algs())
    }
}

impl Eq for Schemes {}

/// Ed25519 (RFC 8032): signed-note type `0x01`, a 32-byte public key and a 64-byte
/// signature.
#[cfg(feature = "ed25519")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ed25519;

/// The signed-note signature type of Ed25519.
pub const NOTE_TYPE_ED25519: &[u8] = &[0x01];

#[cfg(feature = "ed25519")]
impl Scheme for Ed25519 {
    fn alg(&self) -> &'static str {
        ALG_ED25519
    }

    fn note_type(&self) -> &'static [u8] {
        NOTE_TYPE_ED25519
    }

    fn is_public_key(&self, public_key: &[u8]) -> bool {
        <[u8; 32]>::try_from(public_key).is_ok_and(|k| VerifyingKey::from_bytes(&k).is_ok())
    }

    fn is_signature(&self, signature: &[u8]) -> bool {
        signature.len() == 64
    }

    fn verify(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        let Ok(key) = <[u8; 32]>::try_from(public_key) else {
            return false;
        };
        let Ok(signature) = Signature::from_slice(signature) else {
            return false;
        };
        VerifyingKey::from_bytes(&key).is_ok_and(|k| k.verify(message, &signature).is_ok())
    }
}

#[cfg(feature = "ed25519")]
impl Signer for SigningKey {
    fn scheme(&self) -> &'static dyn Scheme {
        &Ed25519
    }

    fn public_key(&self) -> Vec<u8> {
        self.verifying_key().to_bytes().to_vec()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        ed25519_dalek::Signer::sign(self, message)
            .to_bytes()
            .to_vec()
    }
}

#[cfg(all(test, feature = "ed25519"))]
pub(crate) mod testing {
    //! A second scheme, for tests of the seam only. It is not a signature scheme: the
    //! "public key" is the secret, and a "signature" is a hash anyone with the key can
    //! make. It has another name, another note type, and keys and signatures of other
    //! lengths than Ed25519's, which is what the seam has to carry.

    use sha2::{Digest as _, Sha256};

    use super::{Scheme, Signer};

    /// The scheme.
    #[derive(Debug)]
    pub(crate) struct Toy;

    /// A key of it: 48 bytes.
    #[derive(Debug, Clone)]
    pub(crate) struct ToyKey(pub(crate) [u8; 48]);

    fn tag(key: &[u8], message: &[u8]) -> Vec<u8> {
        let mut h = Sha256::new();
        h.update(key);
        h.update(message);
        let first = h.finalize();
        let mut out = first.to_vec();
        out.extend_from_slice(&Sha256::digest(first));
        out.push(0x2a);
        out
    }

    impl Scheme for Toy {
        fn alg(&self) -> &'static str {
            "toy-for-tests"
        }

        fn note_type(&self) -> &'static [u8] {
            b"\xfftoy-for-tests/v1\n"
        }

        fn is_public_key(&self, public_key: &[u8]) -> bool {
            public_key.len() == 48
        }

        fn is_signature(&self, signature: &[u8]) -> bool {
            signature.len() == 65
        }

        fn verify(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
            self.is_public_key(public_key) && tag(public_key, message) == signature
        }
    }

    impl Signer for ToyKey {
        fn scheme(&self) -> &'static dyn Scheme {
            &Toy
        }

        fn public_key(&self) -> Vec<u8> {
            self.0.to_vec()
        }

        fn sign(&self, message: &[u8]) -> Vec<u8> {
            tag(&self.0, message)
        }
    }
}

#[cfg(all(test, feature = "ed25519"))]
mod tests {
    use super::testing::{Toy, ToyKey};
    use super::*;

    #[test]
    fn ed25519_signs_and_verifies_through_the_seam() {
        let key = SigningKey::from_bytes(&[4; 32]);
        let public = PublicKey::of(&key);
        assert_eq!(public.scheme().alg(), "ed25519");
        assert_eq!(public.bytes().len(), 32);
        let sig = Signer::sign(&key, b"text");
        assert_eq!(sig.len(), 64);
        assert!(public.verify(b"text", &sig));
        assert!(!public.verify(b"other", &sig));
        assert!(!public.verify(b"text", &sig[..63]));
        assert!(!Ed25519.verify(&[0; 31], b"text", &sig));
    }

    #[test]
    fn a_public_key_must_be_one_of_its_scheme() {
        assert!(PublicKey::new(&Ed25519, &[1; 31]).is_none());
        assert!(PublicKey::new(&Toy, &[1; 32]).is_none());
        assert!(PublicKey::new(&Toy, &[1; 48]).is_some());
    }

    #[test]
    fn the_default_set_is_ed25519_alone() {
        let d = Schemes::default();
        assert_eq!(d.algs().collect::<Vec<_>>(), ["ed25519"]);
        assert!(d.by_alg("toy-for-tests").is_none());
        assert!(d.public_key("toy-for-tests", &[7; 48]).is_none());
        assert!(d.public_key("ed25519", &[7; 48]).is_none());
        let both = Schemes::of(&[&Ed25519, &Toy, &Ed25519]);
        assert_eq!(
            both.algs().collect::<Vec<_>>(),
            ["ed25519", "toy-for-tests"]
        );
        let mut key = Toy.note_type().to_vec();
        key.extend_from_slice(&[7; 48]);
        let (scheme, rest) = both.split_note_key(&key).unwrap();
        assert_eq!((scheme.alg(), rest.len()), ("toy-for-tests", 48));
        assert!(d.split_note_key(&key).is_none());
    }

    #[test]
    fn another_scheme_has_its_own_lengths() {
        let key = ToyKey([9; 48]);
        let public = PublicKey::of(&key);
        let sig = key.sign(b"text");
        assert_eq!(sig.len(), 65);
        assert!(public.verify(b"text", &sig));
        assert!(!public.verify(b"texT", &sig));
    }
}

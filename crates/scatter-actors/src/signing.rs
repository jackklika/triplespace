//! Signing keys (0015 §1; 0024 §4): the `scatter:v0/key` payload, the current key of an
//! actor, and signature verification.
//!
//! A subsidiary may hold Ed25519 signing keys whose public half is registered as a
//! `scatter:v0/key` record in the tenant's `actors` partition, keyed by the actor. A later
//! record under the same key ID rotates or revokes it. A write submitted with a signature
//! is verified against the actor's keys before the append, in the write's unit of work:
//! `triplespace-api-ingest` reads them and calls [`verify_submitted`] (01 §2.4; 07 §5.4;
//! 0024 A31).
//! The signature is over
//! `H(0x05 ‖ H(0x03 ‖ content) ‖ H(0x03 ‖ comment))`, which
//! `scatter_log::hash::signature_preimage` computes: the preimage has that one encoding
//! (22 §1.2 rule 4), and this crate verifies a signature over the bytes it is given. A
//! signature never grants anything.
//!
//! The **key ID** is the Base32z (z-base-32) encoding of the SHA-256 of the public key,
//! the text form 0006 §2 gives identifiers.

use std::collections::BTreeMap;
use std::fmt;

use ed25519_dalek::{Signature, VerifyingKey};
pub use scatter_zbase32::{KeyId, NotAKeyId};
use serde::{Deserialize, Serialize};

use crate::time::Timestamp;

/// The one algorithm (0033 §6).
pub const ED25519: &str = "ed25519";

/// A 32-byte public key, serialized as bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey(pub [u8; 32]);

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", scatter_zbase32::encode(&self.0))
    }
}

impl Serialize for PublicKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = PublicKey;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("32 bytes")
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                <[u8; 32]>::try_from(v)
                    .map(PublicKey)
                    .map_err(|_| E::invalid_length(v.len(), &self))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut v = Vec::with_capacity(32);
                while let Some(b) = seq.next_element::<u8>()? {
                    v.push(b);
                }
                self.visit_bytes(&v)
            }
        }
        d.deserialize_bytes(V)
    }
}

/// The content part of a `scatter:v0/key` record, keyed by the actor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRecord {
    /// The key ID: Base32z of SHA-256 of the public key. Text as the record gives it
    /// (the encoding is unchanged, 22 §1.2 rule 4); [`KeyRecord::validate`] compares it
    /// with [`key_id`] of the public key, and a lookup takes a [`KeyId`] (0129 §2).
    pub key_id: String,
    /// `ed25519`.
    pub alg: String,
    /// The public key.
    pub public_key: PublicKey,
    /// Valid from this instant.
    pub valid_from: Timestamp,
    /// Valid until this instant, if the key expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<Timestamp>,
    /// Revoked: a later record for the same key ID with this set ends its validity at
    /// once. A revoked record keeps the public key so that older signatures stay checkable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revoked: bool,
}

/// Why a key record or a signature is not acceptable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SigningError {
    /// The key ID is not the hash of the public key.
    #[error("key ID `{0}` does not match the public key (expected `{1}`)")]
    KeyId(String, String),
    /// An algorithm other than `ed25519`.
    #[error("unsupported signature algorithm `{0}`")]
    Algorithm(String),
    /// The public key bytes are not a valid Ed25519 point.
    #[error("the public key is not a valid Ed25519 key")]
    PublicKey,
    /// The actor has no current key, or none with the signature's key ID.
    #[error("no current signing key `{0}` for this actor")]
    NoKey(String),
    /// The key is outside its validity, or revoked.
    #[error("signing key `{0}` is not valid at {1}")]
    NotValid(String, Timestamp),
    /// Another actor registered the key first, and a key signs for one actor
    /// (`ts-signing-key-taken`).
    #[error("signing key `{0}` signs for another actor")]
    OtherActor(String),
    /// The signature does not verify (`ts-bad-signature`).
    #[error("the signature does not verify against key `{0}`")]
    BadSignature(String),
}

impl KeyRecord {
    /// A registration of `public_key`, valid from `valid_from`.
    pub fn register(
        public_key: PublicKey,
        valid_from: Timestamp,
        valid_until: Option<Timestamp>,
    ) -> Result<Self, SigningError> {
        VerifyingKey::from_bytes(&public_key.0).map_err(|_| SigningError::PublicKey)?;
        Ok(Self {
            key_id: key_id(&public_key).to_string(),
            alg: ED25519.to_string(),
            public_key,
            valid_from,
            valid_until,
            revoked: false,
        })
    }

    /// The record that revokes this key.
    #[must_use]
    pub fn revoke(&self) -> Self {
        Self {
            revoked: true,
            ..self.clone()
        }
    }

    /// Checks the record's own consistency: the algorithm, the key ID and the key.
    pub fn validate(&self) -> Result<(), SigningError> {
        if self.alg != ED25519 {
            return Err(SigningError::Algorithm(self.alg.clone()));
        }
        VerifyingKey::from_bytes(&self.public_key.0).map_err(|_| SigningError::PublicKey)?;
        let expected = key_id(&self.public_key);
        if self.key_id != expected.as_str() {
            return Err(SigningError::KeyId(
                self.key_id.clone(),
                expected.to_string(),
            ));
        }
        Ok(())
    }

    /// Whether the key is valid at `at`: registered, not expired, not revoked.
    #[must_use]
    pub fn is_valid_at(&self, at: Timestamp) -> bool {
        !self.revoked && self.valid_from <= at && self.valid_until.is_none_or(|u| at < u)
    }

    /// Verifies `signature` over `message` with this key, which must be valid at `at`.
    pub fn verify(
        &self,
        message: &[u8],
        signature: &[u8; 64],
        at: Timestamp,
    ) -> Result<(), SigningError> {
        self.validate()?;
        if !self.is_valid_at(at) {
            return Err(SigningError::NotValid(self.key_id.clone(), at));
        }
        let vk =
            VerifyingKey::from_bytes(&self.public_key.0).map_err(|_| SigningError::PublicKey)?;
        vk.verify_strict(message, &Signature::from_bytes(signature))
            .map_err(|_| SigningError::BadSignature(self.key_id.clone()))
    }
}

/// The key ID of a public key: [`KeyId::of`] its bytes (0121 §1; 0129 §2).
#[must_use]
pub fn key_id(public_key: &PublicKey) -> KeyId {
    KeyId::of(&public_key.0)
}

/// The current key records of an actor, from its `scatter:v0/key` records in log order:
/// the latest record per key ID wins, and a revoked one is dropped. Keys that have expired
/// are kept, since [`KeyRecord::is_valid_at`] decides by time.
#[must_use]
pub fn current_keys(records: &[KeyRecord]) -> Vec<&KeyRecord> {
    let mut latest: Vec<&KeyRecord> = Vec::new();
    for r in records {
        latest.retain(|k| k.key_id != r.key_id);
        latest.push(r);
    }
    latest.into_iter().filter(|k| !k.revoked).collect()
}

/// Verifies a submitted signature against the actor's key records (0015 §1): the key named
/// by `key_id` must be current and valid at `at`, and the signature must verify over
/// `message`, which is `scatter_log::hash::signature_preimage` of the record's parts.
pub fn verify_submitted(
    records: &[KeyRecord],
    key_id: &KeyId,
    message: &[u8],
    signature: &[u8; 64],
    at: Timestamp,
) -> Result<(), SigningError> {
    let key = current_keys(records)
        .into_iter()
        .find(|k| k.key_id == key_id.as_str())
        .ok_or_else(|| SigningError::NoKey(key_id.to_string()))?;
    key.verify(message, signature, at)
}

/// The signing keys of a tenant's actors through time (01 §2.4), folded from the
/// `scatter:v0/key` records of its `actors` partition in log order: what tells whether a
/// signature already in the log was by a key its actor held when the record was appended,
/// as [`verify_submitted`] tells it of one about to be. A key signs for the actor that
/// registered it first, and a later record of the same key changes its validity or revokes
/// it from the time that record was appended, not before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyHistory {
    keys: BTreeMap<KeyId, Held>,
}

/// One key: the actor it signs for, and that actor's records of it with when each was
/// appended, in log order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    actor: String,
    records: Vec<(Timestamp, KeyRecord)>,
}

impl KeyHistory {
    /// An empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the next record in log order: `actor`'s, appended at `at`. Another actor's
    /// record of a key somebody registered before is passed over: it gives that actor
    /// nothing.
    ///
    /// # Errors
    ///
    /// A record that is not consistent with itself ([`KeyRecord::validate`]).
    pub fn push(
        &mut self,
        actor: &str,
        at: Timestamp,
        record: KeyRecord,
    ) -> Result<(), SigningError> {
        record.validate()?;
        // Validated, so the record's own `key_id` is this one.
        let held = self
            .keys
            .entry(key_id(&record.public_key))
            .or_insert_with(|| Held {
                actor: actor.to_string(),
                records: Vec::new(),
            });
        if held.actor == actor {
            held.records.push((at, record));
        }
        Ok(())
    }

    /// The public key of `actor`'s key `key_id`, where it could sign at `at`: by the
    /// actor's last record of it appended by then.
    ///
    /// # Errors
    ///
    /// [`SigningError::NoKey`] for a key no record names, [`SigningError::OtherActor`] for
    /// one that signs for somebody else, and [`SigningError::NotValid`] for one that was
    /// not yet registered, had expired or was revoked by `at`.
    pub fn key_at(
        &self,
        actor: &str,
        key_id: &KeyId,
        at: Timestamp,
    ) -> Result<PublicKey, SigningError> {
        let held = self
            .keys
            .get(key_id)
            .ok_or_else(|| SigningError::NoKey(key_id.to_string()))?;
        if held.actor != actor {
            return Err(SigningError::OtherActor(key_id.to_string()));
        }
        held.records
            .iter()
            .rev()
            .find(|(appended, _)| *appended <= at)
            .map(|(_, record)| record)
            .filter(|record| record.is_valid_at(at))
            .map(|record| record.public_key)
            .ok_or_else(|| SigningError::NotValid(key_id.to_string(), at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey};

    fn keypair(seed: u8) -> (SigningKey, PublicKey) {
        let sk = SigningKey::from_bytes(&[seed; 32]);
        let pk = PublicKey(sk.verifying_key().to_bytes());
        (sk, pk)
    }

    #[test]
    fn register_rotate_revoke_and_verify() {
        let (sk, pk) = keypair(1);
        let reg = KeyRecord::register(pk, Timestamp(100), None).unwrap();
        assert_eq!(reg.key_id, key_id(&pk).as_str());
        assert_eq!(reg.key_id.len(), 52, "256 bits in z-base-32");
        reg.validate().unwrap();
        let id = key_id(&pk);
        let msg = [5; 32];
        let sig = sk.sign(&msg).to_bytes();
        assert!(
            verify_submitted(std::slice::from_ref(&reg), &id, &msg, &sig, Timestamp(150)).is_ok()
        );
        assert!(matches!(
            verify_submitted(std::slice::from_ref(&reg), &id, &msg, &sig, Timestamp(50)),
            Err(SigningError::NotValid(..))
        ));
        let mut tampered = msg;
        tampered[0] ^= 1;
        assert!(matches!(
            verify_submitted(
                std::slice::from_ref(&reg),
                &id,
                &tampered,
                &sig,
                Timestamp(150)
            ),
            Err(SigningError::BadSignature(_))
        ));
        // Rotation: a second key; both current until the first is revoked.
        let (sk2, pk2) = keypair(2);
        let reg2 = KeyRecord::register(pk2, Timestamp(200), Some(Timestamp(300))).unwrap();
        let records = vec![reg.clone(), reg2.clone()];
        assert_eq!(current_keys(&records).len(), 2);
        let sig2 = sk2.sign(&msg).to_bytes();
        let id2 = key_id(&pk2);
        assert!(verify_submitted(&records, &id2, &msg, &sig2, Timestamp(250)).is_ok());
        assert!(
            matches!(
                verify_submitted(&records, &id2, &msg, &sig2, Timestamp(300)),
                Err(SigningError::NotValid(..))
            ),
            "expired at valid_until"
        );
        let records = vec![reg.clone(), reg2, reg.revoke()];
        assert_eq!(current_keys(&records).len(), 1);
        assert!(matches!(
            verify_submitted(&records, &id, &msg, &sig, Timestamp(150)),
            Err(SigningError::NoKey(_))
        ));
        // A key signed with another key's ID does not verify.
        let (_, pk3) = keypair(3);
        assert!(matches!(
            verify_submitted(&records, &key_id(&pk3), &msg, &sig2, Timestamp(250)),
            Err(SigningError::NoKey(_))
        ));
    }

    // 0129 §2; 22 §1.2 rule 14: a submitted key ID is text until it is parsed. The text as
    // registered parses to the ID the public key derives, and verifies. Another spelling
    // never reaches `verify_submitted`, which takes a `&KeyId`: `parse` refuses it (its
    // refusals are tested in `scatter-zbase32`; one stands here for them), and a record
    // that carries it is refused by this crate's own comparison in `validate`.
    #[test]
    fn a_submitted_key_in_another_spelling_is_refused_at_parse() {
        let (sk, pk) = keypair(1);
        let reg = KeyRecord::register(pk, Timestamp(100), None).unwrap();
        let msg = [5; 32];
        let sig = sk.sign(&msg).to_bytes();
        let records = std::slice::from_ref(&reg);
        let submitted = KeyId::parse(&reg.key_id).expect("as registered");
        assert_eq!(submitted, key_id(&pk));
        verify_submitted(records, &submitted, &msg, &sig, Timestamp(150)).unwrap();

        let upper = reg.key_id.to_uppercase();
        assert_ne!(upper, reg.key_id);
        assert_eq!(KeyId::parse(&upper), Err(NotAKeyId));
        // The record's own text is compared as written with `KeyId::of` of its key.
        let mut respelled = reg.clone();
        respelled.key_id = upper.clone();
        assert!(matches!(
            respelled.validate(),
            Err(SigningError::KeyId(given, expected)) if given == upper && expected == reg.key_id
        ));
        // And such a record does not answer for the key: the lookup compares as written.
        assert!(matches!(
            verify_submitted(
                std::slice::from_ref(&respelled),
                &submitted,
                &msg,
                &sig,
                Timestamp(150)
            ),
            Err(SigningError::NoKey(_))
        ));
    }

    #[test]
    fn record_consistency() {
        let (_, pk) = keypair(3);
        let mut r = KeyRecord::register(pk, Timestamp(0), None).unwrap();
        r.key_id = "wrong".into();
        assert!(matches!(r.validate(), Err(SigningError::KeyId(..))));
        let mut r = KeyRecord::register(pk, Timestamp(0), None).unwrap();
        r.alg = "rsa".into();
        assert!(matches!(r.validate(), Err(SigningError::Algorithm(_))));
        // Serde: the public key is bytes, which JSON renders as an array.
        let r = KeyRecord::register(pk, Timestamp(7), None).unwrap();
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"alg\":\"ed25519\"") && !json.contains("revoked"));
        let back: KeyRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }

    /// 01 §2.4; 0024 A32: what was signed is judged by the key as it stood then: a
    /// revocation or a new expiry changes nothing signed before it, and a key signs for
    /// the actor that registered it first.
    #[test]
    fn a_history_answers_for_the_time_asked() {
        let (_, pk) = keypair(1);
        let reg = KeyRecord::register(pk, Timestamp(100), Some(Timestamp(200))).unwrap();
        let id = key_id(&pk);
        let text = reg.key_id.clone();
        let mut keys = KeyHistory::new();
        keys.push("w:1", Timestamp(100), reg.clone()).unwrap();
        let longer = KeyRecord {
            valid_until: Some(Timestamp(400)),
            ..reg.clone()
        };
        keys.push("w:1", Timestamp(150), longer.clone()).unwrap();
        // Another actor that registers the same key is given nothing by it.
        keys.push("w:2", Timestamp(160), longer.clone()).unwrap();
        keys.push("w:1", Timestamp(300), longer.revoke()).unwrap();
        let at = |t| keys.key_at("w:1", &id, Timestamp(t));
        assert_eq!(
            at(99),
            Err(SigningError::NotValid(text.clone(), Timestamp(99)))
        );
        assert_eq!(at(100), Ok(pk));
        assert_eq!(at(250), Ok(pk), "the expiry was moved before it passed");
        assert_eq!(at(299), Ok(pk));
        assert_eq!(
            at(300),
            Err(SigningError::NotValid(text.clone(), Timestamp(300)))
        );
        let other = key_id(&keypair(9).1);
        assert_eq!(
            keys.key_at("w:2", &id, Timestamp(170)),
            Err(SigningError::OtherActor(text.clone()))
        );
        assert_eq!(
            keys.key_at("w:1", &other, Timestamp(170)),
            Err(SigningError::NoKey(other.to_string()))
        );
        // Before the expiry was moved, it stood as registered.
        let mut first = KeyHistory::new();
        first.push("w:1", Timestamp(100), reg.clone()).unwrap();
        assert_eq!(
            first.key_at("w:1", &id, Timestamp(200)),
            Err(SigningError::NotValid(text, Timestamp(200)))
        );
        let forged = KeyRecord {
            key_id: "forged".into(),
            ..reg
        };
        assert!(first.push("w:1", Timestamp(110), forged).is_err());
    }
}

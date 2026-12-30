//! The key chain (0006 §6; 0015 §3; 0018 §2, §10): the `key:` records of a `config`
//! partition, in order. The first is the partition's trust anchor; each later one is a
//! rotation, whose attestation must carry a signature by the key before it over the
//! new record's preimage. A tenant move is a rotation naming the new instance's key and
//! the tenant's final checkpoint.
//!
//! A tenant's `config` holds copies of the instance's rotations, and a copy it missed is
//! made late, after records that follow it (01 §4.3; 0006 A73). So the chain is followed by
//! who signed what, not by offset: from the founding key, the next is the one named by the
//! record the current key signed. A late copy says since when its key has been the
//! instance's, in its attestation ([`SINCE`]).
//!
//! Recovery keys and continuations (01 §4.3; 0081 §1–4) are not built yet. The chain
//! follows rotations only: a `recovery-key` record, a `continuation` that a tenant's
//! recovery keys authorize in place of the old key, and its delay and cancellation are
//! not read.

use scatter_log::cbor::Value;
use scatter_log::record::Record;
use scatter_log::registry::{ALG_ED25519, KeyEntry, KeyId, PAYLOAD_CONFIG};

use crate::attest::{AttestError, Attestation};
use crate::note::NoteVerifier;

/// The attestation field of a rotation copied late (01 §4.3; 0006 A73): when the key it
/// names became the instance's current one, µs since the epoch: header field 3 of the
/// instance's own record. The signature does not cover it; the tree does, as it does the
/// header's times.
pub const SINCE: &str = "since";

/// One link of the chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainKey {
    /// The entry.
    pub entry: KeyEntry,
    /// The partition and offset of the record that introduced it.
    pub partition: u64,
    /// The offset.
    pub offset: u64,
    /// When the key became the instance's current one: header field 3 of that record, or
    /// what a late copy says ([`SINCE`]).
    pub since: u64,
    /// Header field 3 of that record: when this partition's chain took the key. After
    /// `since` for a late copy, else the same.
    pub taken: u64,
}

impl ChainKey {
    /// The public key as 32 bytes, when it is one.
    #[must_use]
    pub fn public_key(&self) -> Option<[u8; 32]> {
        self.entry.public_key.as_slice().try_into().ok()
    }

    /// The key's ID: that of its public key, which is the one its entry gives
    /// ([`KeyChain::push`] takes no other).
    #[must_use]
    pub fn id(&self) -> KeyId {
        KeyId::of(&self.entry.public_key)
    }
}

/// Why a record does not extend the chain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChainError {
    /// Not a `scatter:v0/config` record with a `key:` key.
    #[error("key chain: offset {0} is not a key record")]
    NotAKey(u64),
    /// The content part is erased or not a key entry.
    #[error("key chain: offset {0}: {1}")]
    Entry(u64, String),
    /// The key ID is not the hash of the public key, or the algorithm is unknown.
    #[error("key chain: offset {0}: key `{1}` is inconsistent")]
    Key(u64, String),
    /// A rotation is not signed by the previous key.
    #[error("key chain: offset {0}: rotation is not signed by the previous key `{1}`")]
    Rotation(u64, String),
    /// The rotation's signature is malformed or wrong.
    #[error("key chain: offset {0}: {1}")]
    Signature(u64, AttestError),
    /// The chain's first record is not a founding record, under the founding attestation
    /// and signed by the key it registers (01 §2.4, §4.3).
    #[error("key chain: offset {0}: the first key is not a founding record signed by itself")]
    Founding(u64),
    /// A late copy's `since` is not a time at or before the record's own.
    #[error("key chain: offset {0}: `since` is not a time before the record")]
    Since(u64),
    /// A tenant's record is not a copy of the instance's rotation to that key.
    #[error("key chain: offset {0}: key `{1}` is not the one the instance rotated to there")]
    Copy(u64, String),
    /// A tenant's chain ends at a key the instance has left.
    #[error("key chain: it ends at `{0}`, a key the instance has left")]
    Behind(String),
}

/// The ID of the key that signed `record`, where its attestation carries a signature.
fn signer_of(record: &Record) -> Option<String> {
    let attestation = Attestation::of(record).ok()?;
    Some(attestation.signature()?.key.clone())
}

/// What `record`'s attestation says under [`SINCE`], if it does.
fn since_of(record: &Record) -> Option<Value> {
    let attestation = record.body().attestation().value().ok()??;
    attestation.get(SINCE).cloned()
}

/// The key chain of one `config` partition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyChain {
    keys: Vec<ChainKey>,
}

impl KeyChain {
    /// An empty chain.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `record` is a `key:` record.
    #[must_use]
    pub fn is_key_record(record: &Record) -> bool {
        record.header().payload_type == PAYLOAD_CONFIG
            && record
                .header()
                .key
                .as_deref()
                .is_some_and(|k| k.starts_with("key:"))
    }

    /// Extends the chain with a `key:` record, checking the rotation signature when
    /// there is a previous key.
    pub fn push(&mut self, record: &Record) -> Result<&ChainKey, ChainError> {
        let h = record.header();
        if !Self::is_key_record(record) {
            return Err(ChainError::NotAKey(h.offset));
        }
        let content = record
            .body()
            .content()
            .value()
            .map_err(|e| ChainError::Entry(h.offset, e.to_string()))?
            .ok_or_else(|| ChainError::Entry(h.offset, "content erased".into()))?;
        let entry = KeyEntry::from_value(&content)
            .map_err(|e| ChainError::Entry(h.offset, e.to_string()))?;
        if h.key.as_deref() != Some(entry.key().as_str()) {
            return Err(ChainError::Entry(
                h.offset,
                "header key does not name the entry".into(),
            ));
        }
        if entry.alg != ALG_ED25519 || !entry.id_matches() || entry.public_key.len() != 32 {
            return Err(ChainError::Key(h.offset, entry.key_id));
        }
        if self.keys.is_empty() {
            // The founding record (0015 A52) is self-certifying: it names no actor and is
            // signed by the key it registers, and an unsigned one does not open a chain
            // (0006 A54).
            let attestation =
                Attestation::of(record).map_err(|e| ChainError::Signature(h.offset, e))?;
            let Attestation::Founding { signature, .. } = &attestation else {
                return Err(ChainError::Founding(h.offset));
            };
            if signature.key != entry.key_id {
                return Err(ChainError::Founding(h.offset));
            }
            let public: Option<[u8; 32]> = entry.public_key.as_slice().try_into().ok();
            if !attestation
                .verify(record, |_| public)
                .map_err(|e| ChainError::Signature(h.offset, e))?
            {
                return Err(ChainError::Founding(h.offset));
            }
        }
        if let Some(previous) = self.keys.last() {
            let attestation =
                Attestation::of(record).map_err(|e| ChainError::Signature(h.offset, e))?;
            let signer = attestation.signature().map(|s| s.key.clone());
            if signer.as_deref() != Some(previous.entry.key_id.as_str()) {
                return Err(ChainError::Rotation(
                    h.offset,
                    previous.entry.key_id.clone(),
                ));
            }
            let public = previous.public_key();
            let verified = attestation
                .verify(record, |_| public)
                .map_err(|e| ChainError::Signature(h.offset, e))?;
            if !verified {
                return Err(ChainError::Rotation(
                    h.offset,
                    previous.entry.key_id.clone(),
                ));
            }
        }
        let since = match since_of(record) {
            Some(_) if self.keys.is_empty() => return Err(ChainError::Since(h.offset)),
            Some(Value::Int(t)) => u64::try_from(t)
                .ok()
                .filter(|t| *t <= h.appended_at)
                .ok_or(ChainError::Since(h.offset))?,
            Some(_) => return Err(ChainError::Since(h.offset)),
            None => h.appended_at,
        };
        self.keys.push(ChainKey {
            entry,
            partition: h.partition,
            offset: h.offset,
            since,
            taken: h.appended_at,
        });
        Ok(self.keys.last().expect("just pushed"))
    }

    /// Builds a chain from the `key:` records among `records`, given in offset order; other
    /// records are skipped. The first founds it. Each next one is the first left that the
    /// chain's current key signed, wherever it stands, since a copy may have been made late
    /// (01 §4.3; 0006 A73). Every record must find its place: one that no key of the chain
    /// signed, or a second one that the same key signed, is an error, as a rotation signed
    /// by the wrong key.
    pub fn from_records<'a>(
        records: impl IntoIterator<Item = &'a Record>,
    ) -> Result<Self, ChainError> {
        let mut chain = Self::new();
        let mut left: Vec<&Record> = records
            .into_iter()
            .filter(|r| Self::is_key_record(r))
            .collect();
        while !left.is_empty() {
            let next = chain
                .current()
                .and_then(|key| {
                    left.iter()
                        .position(|r| signer_of(r).as_deref() == Some(&*key.entry.key_id))
                })
                .unwrap_or(0);
            chain.push(left.remove(next))?;
        }
        Ok(chain)
    }

    /// Checks that this chain, a tenant's, is the instance's from the key the tenant was
    /// founded with to the current one (08 §2.4): the same keys in the same order, and a
    /// late copy dated as the instance's own record is.
    ///
    /// # Errors
    ///
    /// The first record that is not such a copy, or [`ChainError::Behind`] where the
    /// instance has gone on.
    pub fn is_copy_of(&self, instance: &Self) -> Result<(), ChainError> {
        let Some(first) = self.keys.first() else {
            return Ok(());
        };
        let mut own = self.keys.iter();
        for theirs in instance
            .keys
            .iter()
            .skip_while(|k| k.entry.key_id != first.entry.key_id)
        {
            let Some(k) = own.next() else {
                let last = self.keys.last().unwrap_or(first);
                return Err(ChainError::Behind(last.entry.key_id.clone()));
            };
            let late = k.since != k.taken;
            if k.entry != theirs.entry || (late && k.since != theirs.since) {
                return Err(ChainError::Copy(k.offset, k.entry.key_id.clone()));
            }
        }
        match own.next() {
            Some(k) => Err(ChainError::Copy(k.offset, k.entry.key_id.clone())),
            None => Ok(()),
        }
    }

    /// The keys, oldest first.
    #[must_use]
    pub fn keys(&self) -> &[ChainKey] {
        &self.keys
    }

    /// The current key: the last one.
    #[must_use]
    pub fn current(&self) -> Option<&ChainKey> {
        self.keys.last()
    }

    /// Whether a record dated `at` may be signed by the key `key_id`: it was the instance's
    /// by then, and this chain had taken no later one. Where every copy was made in time
    /// that is one key at any moment; until a late copy is made, the key before it, which
    /// the tenant still went by, is accepted beside it (01 §4.3; 0006 A73).
    #[must_use]
    pub fn signs_at(&self, key_id: &KeyId, at: u64) -> bool {
        self.keys.iter().enumerate().any(|(i, k)| {
            k.entry.key_id == key_id.as_str()
                && k.since <= at
                && self.keys[i + 1..].iter().all(|later| later.taken > at)
        })
    }

    /// The key with an ID. A chain holds only entries whose ID is their public key's
    /// ([`KeyChain::push`]), so the entry's text is compared with a [`KeyId`] as it stands
    /// (0129 §2).
    #[must_use]
    pub fn get(&self, key_id: &KeyId) -> Option<&ChainKey> {
        self.keys.iter().find(|k| k.entry.key_id == key_id.as_str())
    }

    /// The public key for an ID, in the form [`Attestation::verify`] takes.
    #[must_use]
    pub fn lookup(&self, key_id: &KeyId) -> Option<[u8; 32]> {
        self.get(key_id).and_then(ChainKey::public_key)
    }

    /// Every key as a note verifier under `origin`, so a checkpoint signed by any key
    /// of the chain verifies (0006 §6: checkpoints identify their key by the note's key
    /// hash).
    #[must_use]
    pub fn verifiers(&self, origin: &str) -> Vec<NoteVerifier> {
        self.keys
            .iter()
            .filter_map(|k| NoteVerifier::new(origin, k.public_key()?).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use scatter_log::body::{Body, COMMENT};
    use scatter_log::cbor::{self, Value};
    use scatter_log::header::Header;

    use crate::attest::{client_signature, founding_attestation};

    /// A founding record registering `entry`, signed by `signer`.
    fn founding(entry: &KeyEntry, signer: &SigningKey) -> Record {
        let comment = Value::text("founding");
        let attestation = founding_attestation(signer, &entry.to_value(), &comment, None).unwrap();
        let mut r = key_record(0, entry, None);
        *r.body_mut() = Body::core(&entry.to_value(), &comment, &attestation).unwrap();
        let header = r.header().clone();
        Record::seal(header, r.body().clone())
    }

    fn key_record(offset: u64, entry: &KeyEntry, signer: Option<(&SigningKey, &str)>) -> Record {
        let content = cbor::encode(&entry.to_value()).unwrap();
        let comment = cbor::encode(&Value::text("rotation")).unwrap();
        let mut attestation = vec![(Value::text("actor"), Value::text("instance:scatter"))];
        if let Some((sk, id)) = signer {
            attestation.push((
                Value::text("signature"),
                client_signature(sk, &KeyId::parse(id).unwrap(), &content, &comment),
            ));
        }
        let body = Body::core(
            &entry.to_value(),
            &Value::text("rotation"),
            &Value::map(attestation),
        )
        .unwrap();
        let header = Header {
            version: 1,
            partition: 0,
            offset,
            appended_at: 1000 + offset,
            payload_type: PAYLOAD_CONFIG.into(),
            key: Some(entry.key()),
            commitment: [0; 32],
            revid: None,
            logid: None,
            page_id: None,
        };
        Record::seal(header, body)
    }

    #[test]
    fn rotations_must_be_signed_by_the_previous_key() {
        let a = SigningKey::from_bytes(&[1; 32]);
        let b = SigningKey::from_bytes(&[2; 32]);
        let c = SigningKey::from_bytes(&[3; 32]);
        let ea = KeyEntry::ed25519(a.verifying_key().to_bytes());
        let eb = KeyEntry::ed25519(b.verifying_key().to_bytes());
        let ec = KeyEntry::ed25519(c.verifying_key().to_bytes());

        let r0 = founding(&ea, &a);
        let r1 = key_record(1, &eb, Some((&a, &ea.key_id)));
        let r2 = key_record(2, &ec, Some((&b, &eb.key_id)));
        let chain = KeyChain::from_records([&r0, &r1, &r2]).unwrap();
        assert_eq!(chain.keys().len(), 3);
        assert_eq!(chain.current().unwrap().entry, ec);
        for (at, signs) in [
            (999, [false, false, false]),
            (1000, [true, false, false]),
            (1001, [false, true, false]),
            (1002, [false, false, true]),
        ] {
            let ids = [&ea, &eb, &ec].map(|e| e.id().unwrap());
            assert_eq!(ids.map(|id| chain.signs_at(&id, at)), signs, "{at}");
        }
        assert_eq!(
            chain.lookup(&ea.id().unwrap()),
            Some(a.verifying_key().to_bytes())
        );
        assert_eq!(chain.verifiers("h/log/config").len(), 3);

        // Signed by the wrong key.
        let bad = key_record(2, &ec, Some((&a, &ea.key_id)));
        assert!(matches!(
            KeyChain::from_records([&r0, &r1, &bad]),
            Err(ChainError::Rotation(2, _))
        ));
        // Unsigned rotation.
        let unsigned = key_record(1, &eb, None);
        assert!(matches!(
            KeyChain::from_records([&r0, &unsigned]),
            Err(ChainError::Rotation(1, _))
        ));
        // Claims the previous key but the signature is wrong.
        let forged = key_record(1, &eb, Some((&c, &ea.key_id)));
        assert!(matches!(
            KeyChain::from_records([&r0, &forged]),
            Err(ChainError::Signature(1, AttestError::BadSignature(_)))
        ));
        // An erased comment makes the rotation unverifiable, which is a chain failure.
        let mut erased = r1.clone();
        erased.body_mut().erase(COMMENT).unwrap();
        assert!(matches!(
            KeyChain::from_records([&r0, &erased]),
            Err(ChainError::Rotation(1, _))
        ));
        // The first key opens the chain only as a founding record signed by itself.
        for first in [
            key_record(0, &ea, None),
            founding(&ea, &b),
            key_record(0, &ea, Some((&a, &ea.key_id))),
        ] {
            assert!(matches!(
                KeyChain::from_records([&first]),
                Err(ChainError::Founding(0))
            ));
        }
        // A key ID that does not match its public key.
        let mut wrong = ea.clone();
        wrong.key_id = eb.key_id.clone();
        assert!(matches!(
            KeyChain::from_records([&key_record(0, &wrong, None)]),
            Err(ChainError::Key(0, _))
        ));
    }

    /// `record`, moved to `offset` and carrying `since`: a copy made late.
    fn late(record: &Record, offset: u64, since: Value) -> Record {
        let part = |p: &scatter_log::body::Part| p.value().unwrap().unwrap();
        let body = record.body();
        let Value::Map(mut attestation) = part(body.attestation()) else {
            panic!("an attestation is a map")
        };
        attestation.push((Value::text(SINCE), since));
        let header = Header {
            offset,
            appended_at: 1000 + offset,
            ..record.header().clone()
        };
        let body = Body::core(
            &part(body.content()),
            &part(body.comment()),
            &Value::map(attestation),
        )
        .unwrap();
        Record::seal(header, body)
    }

    // 01 §4.3; 0006 A73: a chain is followed by who signed what, so a copy made late
    // takes its place, and the keys sign in the windows they held.
    #[test]
    fn a_late_copy_takes_its_place_in_the_chain() {
        let sk = [1, 2, 3, 4].map(|n| SigningKey::from_bytes(&[n; 32]));
        let e = [0, 1, 2, 3].map(|n| KeyEntry::ed25519(sk[n].verifying_key().to_bytes()));
        let rotation = |offset, to: usize, by: usize| {
            key_record(offset, &e[to], Some((&sk[by], &e[by].key_id)))
        };
        let r = [
            founding(&e[0], &sk[0]),
            rotation(10, 1, 0),
            rotation(20, 2, 1),
            rotation(30, 3, 2),
        ];
        let instance = KeyChain::from_records(&r).unwrap();

        // The tenant took the last two in time and the first of them only at 40.
        let copy = late(&r[1], 40, Value::Int(1010));
        let held = [&r[0], &r[2], &r[3], &copy];
        let chain = KeyChain::from_records(held).unwrap();
        let ids = |c: &KeyChain| -> Vec<String> {
            c.keys().iter().map(|k| k.entry.key_id.clone()).collect()
        };
        assert_eq!(ids(&chain), ids(&instance));
        assert_eq!((chain.keys()[1].since, chain.keys()[1].taken), (1010, 1040));
        assert_eq!(chain.is_copy_of(&instance), Ok(()));
        // The first key, until the chain took any other; the second from when it was the
        // instance's, until the chain took the third.
        for (at, signs) in [
            (1005, [true, false, false, false]),
            (1015, [true, true, false, false]),
            (1020, [false, false, true, false]),
            (1030, [false, false, false, true]),
            (1050, [false, false, false, true]),
        ] {
            assert_eq!(
                [0, 1, 2, 3].map(|n: usize| chain.signs_at(&e[n].id().unwrap(), at)),
                signs,
                "{at}"
            );
        }

        // A gap is not passed over, wherever it is.
        assert!(matches!(
            KeyChain::from_records([&r[0], &r[2], &r[3]]),
            Err(ChainError::Rotation(20, _))
        ));
        // Nor a second record signed by the same key, though the chain is whole without it.
        let fork = rotation(40, 3, 0);
        assert!(matches!(
            KeyChain::from_records([&r[0], &r[1], &r[2], &fork]),
            Err(ChainError::Rotation(40, _))
        ));
        // `since` is a time, and no later than the record; and no part of a founding.
        for since in [Value::Int(1041), Value::Int(-1), Value::text("1010")] {
            assert_eq!(
                KeyChain::from_records([&r[0], &late(&r[1], 40, since)]),
                Err(ChainError::Since(40))
            );
        }
        assert_eq!(
            KeyChain::from_records([&late(&r[0], 0, Value::Int(1))]),
            Err(ChainError::Since(0))
        );
    }

    // 08 §2.4; 0006 A73: a tenant's chain is the instance's from the key it was founded
    // with to the current one.
    #[test]
    fn a_tenants_chain_is_checked_against_the_instances() {
        let sk = [1, 2, 3, 9].map(|n| SigningKey::from_bytes(&[n; 32]));
        let e = [0, 1, 2, 3].map(|n| KeyEntry::ed25519(sk[n].verifying_key().to_bytes()));
        let rotation = |offset, to: usize, by: usize| {
            key_record(offset, &e[to], Some((&sk[by], &e[by].key_id)))
        };
        let r = [
            founding(&e[0], &sk[0]),
            rotation(10, 1, 0),
            rotation(20, 2, 1),
        ];
        let instance = KeyChain::from_records(&r).unwrap();
        let of = |records: &[&Record]| {
            KeyChain::from_records(records.iter().copied())
                .unwrap()
                .is_copy_of(&instance)
        };
        assert_eq!(of(&[&r[0], &r[1], &r[2]]), Ok(()));
        // Founded after a rotation, it begins at the key of its time.
        let later = founding(&e[1], &sk[1]);
        assert_eq!(of(&[&later, &r[2]]), Ok(()));
        assert_eq!(
            of(&[&r[0], &r[1]]),
            Err(ChainError::Behind(e[1].key_id.clone()))
        );
        // Another key, in the instance's place or after it, or founded with one.
        let other = Err(ChainError::Copy(20, e[3].key_id.clone()));
        assert_eq!(of(&[&r[0], &r[1], &rotation(20, 3, 1)]), other);
        assert_eq!(
            of(&[&r[0], &r[1], &r[2], &rotation(30, 3, 2)]),
            Err(ChainError::Copy(30, e[3].key_id.clone()))
        );
        assert_eq!(
            of(&[&founding(&e[3], &sk[3])]),
            Err(ChainError::Copy(0, e[3].key_id.clone()))
        );
        // A late copy says when the instance rotated, not another time before its own.
        for (since, says) in [(1010, true), (1011, false), (1009, false)] {
            let copy = late(&r[1], 40, Value::Int(since));
            assert_eq!(of(&[&r[0], &r[2], &copy]).is_ok(), says, "{since}");
        }
        assert_eq!(KeyChain::new().is_copy_of(&instance), Ok(()));
    }
}

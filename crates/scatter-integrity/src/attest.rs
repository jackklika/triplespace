//! Signatures in the attestation part (0015 §1; 0040 §3): a client signature by the
//! actor's key over `H(0x05 ‖ H(0x03 ‖ content) ‖ H(0x03 ‖ comment))`, and an instance
//! attestation's signature by the instance key over
//! `H(0x06 ‖ H(0x03 ‖ content) ‖ H(0x03 ‖ comment) ‖ authority)`.
//!
//! Both have the shape `{"key": <key ID>, "alg": <name>, "sig": <bytes>}`, where the name
//! is the [`Scheme`](crate::scheme::Scheme)'s: `"ed25519"` with 64 bytes in every log this
//! version writes. The `authority` field tells them apart. The third form, the **founding attestation** of
//! the record at offset 0 of a `config` partition (0015 §1, A52; 0079 §2), names no actor:
//! its signature is by the key the record itself registers, over the client preimage, or
//! over the instance preimage when it carries an `authority` (a tenant's, citing the
//! instance's founding record). Erasing the content, the comment or the
//! attestation makes a signature unverifiable, which 0006 §7 accepts: that is reported
//! as [`Attestation::Unverifiable`], not as a failure.

use scatter_log::cbor::{self, Value};
use scatter_log::hash::{self, Hash};
use scatter_log::record::Record;

use crate::scheme::{PublicKey, Schemes, Signer};

/// What an attestation carries, as far as signatures go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attestation {
    /// No signature field.
    Unsigned,
    /// A part the signature covers was erased.
    Unverifiable,
    /// A client signature (0015 §1).
    Client(SignatureField),
    /// An instance attestation (0040 §3), with the canonical bytes of its `authority`.
    Instance {
        /// The signature.
        signature: SignatureField,
        /// The canonical CBOR of the `authority` map.
        authority: Vec<u8>,
    },
    /// A founding attestation (0015 A52): no actor, a signature by the key the record
    /// registers, and, for a tenant's founding record, an `authority`.
    Founding {
        /// The signature.
        signature: SignatureField,
        /// The canonical CBOR of the `authority` map, where there is one.
        authority: Option<Vec<u8>>,
    },
}

/// The `authority` of an instance or founding attestation (0040 §3): an instance record
/// by its partition, offset and leaf hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Authority {
    /// The partition of the authority record.
    pub partition: u64,
    /// Its offset.
    pub offset: u64,
    /// Its Merkle leaf hash.
    pub leaf: Hash,
}

impl Authority {
    /// The `authority` map: `{"partition", "offset", "leaf"}`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        Value::map(vec![
            (
                Value::text("partition"),
                Value::Int(i128::from(self.partition)),
            ),
            (Value::text("offset"), Value::Int(i128::from(self.offset))),
            (Value::text("leaf"), Value::Bytes(self.leaf.to_vec())),
        ])
    }
}

/// Why an attestation could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("attestation: a part does not encode as canonical CBOR")]
pub struct BuildError;

fn encoded(v: &Value) -> Result<Vec<u8>, BuildError> {
    cbor::encode(v).map_err(|_| BuildError)
}

/// The founding attestation of a `config` partition's `key:` record (0015 A52; 0079 §2),
/// signed by `key`, the key the record registers: the instance's own carries no
/// authority, a tenant's cites the instance's founding record.
pub fn founding_attestation(
    key: &dyn Signer,
    content: &Value,
    comment: &Value,
    authority: Option<&Authority>,
) -> Result<Value, BuildError> {
    let key_id = scatter_log::registry::key_id(&key.public_key());
    let (content, comment) = (encoded(content)?, encoded(comment)?);
    Ok(match authority {
        None => Value::map(vec![(
            Value::text("signature"),
            client_signature(key, &key_id, &content, &comment),
        )]),
        Some(a) => {
            let authority = a.to_value();
            let signature =
                instance_signature(key, &key_id, &content, &comment, &encoded(&authority)?);
            Value::map(vec![
                (Value::text("authority"), authority),
                (Value::text("signature"), signature),
            ])
        }
    })
}

/// An instance attestation (0040 §3) for a record the instance writes on its own
/// authority: `actor` (`instance:{farm code}`), `authority`, `job`, `binding`, and a
/// signature by the instance key over the instance preimage.
pub fn instance_attestation(
    key: &dyn Signer,
    actor: &str,
    authority: &Authority,
    job: Option<u64>,
    binding: bool,
    content: &Value,
    comment: &Value,
) -> Result<Value, BuildError> {
    let key_id = scatter_log::registry::key_id(&key.public_key());
    let authority_value = authority.to_value();
    let signature = instance_signature(
        key,
        &key_id,
        &encoded(content)?,
        &encoded(comment)?,
        &encoded(&authority_value)?,
    );
    let mut pairs = vec![
        (Value::text("actor"), Value::text(actor)),
        (Value::text("authority"), authority_value),
        (Value::text("binding"), Value::Bool(binding)),
        (Value::text("signature"), signature),
    ];
    if let Some(job) = job {
        pairs.push((Value::text("job"), Value::Int(i128::from(job))));
    }
    Ok(Value::map(pairs))
}

/// A `signature` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureField {
    /// The key ID.
    pub key: String,
    /// The algorithm: a scheme's name, such as `ed25519`.
    pub alg: String,
    /// The signature.
    pub sig: Vec<u8>,
}

/// Why a signature is not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AttestError {
    /// The attestation part is not canonical CBOR, or not a map.
    #[error("attestation: {0}")]
    Shape(&'static str),
    /// A `signature` field without `key`, `alg` and a `sig` of the algorithm's length.
    #[error("attestation: malformed signature field")]
    Field,
    /// An algorithm that is not the one of the signing key.
    #[error("attestation: unsupported algorithm `{0}`")]
    Algorithm(String),
    /// No key with that ID is known to the verifier.
    #[error("attestation: unknown key `{0}`")]
    UnknownKey(String),
    /// The key is not a public key of its algorithm.
    #[error("attestation: key `{0}` is not a valid public key")]
    PublicKey(String),
    /// The signature does not verify.
    #[error("attestation: signature by `{0}` does not verify")]
    BadSignature(String),
}

impl Attestation {
    /// Reads a record's attestation part, where a signature is Ed25519's.
    pub fn of(record: &Record) -> Result<Self, AttestError> {
        Self::of_with(record, &Schemes::default())
    }

    /// Reads a record's attestation part. A signature of one of `schemes` must have that
    /// scheme's shape; one of another algorithm is kept as it is, and does not verify.
    pub fn of_with(record: &Record, schemes: &Schemes) -> Result<Self, AttestError> {
        let body = record.body();
        let Some(bytes) = body.attestation().bytes() else {
            return Ok(Self::Unverifiable);
        };
        let v = cbor::decode(bytes).map_err(|_| AttestError::Shape("not canonical CBOR"))?;
        if !matches!(v, Value::Map(_)) {
            return Err(AttestError::Shape("not a map"));
        }
        let Some(sig) = v.get("signature") else {
            return Ok(Self::Unsigned);
        };
        let field = SignatureField {
            key: sig
                .get("key")
                .and_then(Value::as_text)
                .ok_or(AttestError::Field)?
                .to_string(),
            alg: sig
                .get("alg")
                .and_then(Value::as_text)
                .ok_or(AttestError::Field)?
                .to_string(),
            sig: sig
                .get("sig")
                .and_then(Value::as_bytes)
                .ok_or(AttestError::Field)?
                .to_vec(),
        };
        let shaped = schemes
            .by_alg(&field.alg)
            .is_none_or(|s| s.is_signature(&field.sig));
        if !shaped || field.sig.is_empty() {
            return Err(AttestError::Field);
        }
        if body.content().is_erased() || body.comment().is_erased() {
            return Ok(Self::Unverifiable);
        }
        let authority = v
            .get("authority")
            .map(|a| cbor::encode(a).map_err(|_| AttestError::Shape("authority does not encode")))
            .transpose()?;
        Ok(match (v.get("actor"), authority) {
            (None, authority) => Self::Founding {
                signature: field,
                authority,
            },
            (Some(_), Some(authority)) => Self::Instance {
                signature: field,
                authority,
            },
            (Some(_), None) => Self::Client(field),
        })
    }

    /// The signature field, if any.
    #[must_use]
    pub fn signature(&self) -> Option<&SignatureField> {
        match self {
            Self::Client(s)
            | Self::Instance { signature: s, .. }
            | Self::Founding { signature: s, .. } => Some(s),
            Self::Unsigned | Self::Unverifiable => None,
        }
    }

    /// The preimage the signature is over, for a record whose parts are present.
    #[must_use]
    pub fn preimage(&self, record: &Record) -> Option<Hash> {
        let body = record.body();
        let content = body.content().bytes()?;
        let comment = body.comment().bytes()?;
        match self {
            Self::Client(_)
            | Self::Founding {
                authority: None, ..
            } => Some(hash::signature_preimage(content, comment)),
            Self::Instance { authority, .. }
            | Self::Founding {
                authority: Some(authority),
                ..
            } => Some(hash::instance_preimage(content, comment, authority)),
            Self::Unsigned | Self::Unverifiable => None,
        }
    }

    /// Checks the signature against the public key `lookup` gives for its key ID.
    ///
    /// `Ok(false)` means there was nothing to check (unsigned, or unverifiable after an
    /// erasure); `Ok(true)` that the signature verified.
    pub fn verify(
        &self,
        record: &Record,
        lookup: impl Fn(&str) -> Option<PublicKey>,
    ) -> Result<bool, AttestError> {
        let Some(field) = self.signature() else {
            return Ok(false);
        };
        let Some(preimage) = self.preimage(record) else {
            return Ok(false);
        };
        let public =
            lookup(&field.key).ok_or_else(|| AttestError::UnknownKey(field.key.clone()))?;
        if field.alg != public.scheme().alg() {
            return Err(AttestError::Algorithm(field.alg.clone()));
        }
        if !public.verify(&preimage, &field.sig) {
            return Err(AttestError::BadSignature(field.key.clone()));
        }
        Ok(true)
    }
}

/// Signs a record's content and comment as a client (0015 §1): the `signature` map to
/// put in the attestation.
#[must_use]
pub fn client_signature(key: &dyn Signer, key_id: &str, content: &[u8], comment: &[u8]) -> Value {
    let sig = key.sign(&hash::signature_preimage(content, comment));
    signature_value(key_id, key.scheme().alg(), &sig)
}

/// Signs an instance act (0040 §3): the `signature` map for an attestation that carries
/// `authority`, whose canonical bytes are `authority`.
#[must_use]
pub fn instance_signature(
    key: &dyn Signer,
    key_id: &str,
    content: &[u8],
    comment: &[u8],
    authority: &[u8],
) -> Value {
    let sig = key.sign(&hash::instance_preimage(content, comment, authority));
    signature_value(key_id, key.scheme().alg(), &sig)
}

fn signature_value(key_id: &str, alg: &str, sig: &[u8]) -> Value {
    Value::map(vec![
        (Value::text("key"), Value::text(key_id)),
        (Value::text("alg"), Value::text(alg)),
        (Value::text("sig"), Value::Bytes(sig.to_vec())),
    ])
}

#[cfg(all(test, feature = "ed25519"))]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use scatter_log::body::{ATTESTATION, Body, COMMENT, Part};
    use scatter_log::header::Header;
    use scatter_log::registry::key_id;

    fn header() -> Header {
        Header {
            version: 1,
            partition: 7,
            offset: 0,
            appended_at: 1,
            payload_type: "scatter:v0/changeset".into(),
            key: None,
            commitment: [0; 32],
            revid: None,
            logid: None,
            page_id: None,
        }
    }

    fn record(attestation: &Value) -> Record {
        let content =
            cbor::encode(&Value::map(vec![(Value::text("op"), Value::text("put"))])).unwrap();
        let comment = cbor::encode(&Value::text("hi")).unwrap();
        let body = Body::new(vec![
            Part::new(content),
            Part::new(comment),
            Part::of(attestation).unwrap(),
        ])
        .unwrap();
        Record::seal(header(), body)
    }

    fn parts() -> (Value, Value) {
        (
            Value::map(vec![(Value::text("op"), Value::text("put"))]),
            Value::text("hi"),
        )
    }

    #[test]
    fn a_signature_of_another_scheme_names_it_and_verifies_under_its_key() {
        use crate::scheme::testing::{Toy, ToyKey};
        use crate::scheme::{Ed25519, Scheme as _};
        let key = ToyKey([6; 48]);
        let public = PublicKey::of(&key);
        let (content, comment) = parts();
        let r = record(&founding_attestation(&key, &content, &comment, None).unwrap());
        // Read with Ed25519 alone, the field is kept; read with the scheme, its shape is checked.
        let a = Attestation::of(&r).unwrap();
        let both = Schemes::of(&[&Ed25519, &Toy]);
        assert_eq!(Attestation::of_with(&r, &both).unwrap(), a);
        let field = a.signature().unwrap();
        assert_eq!((field.alg.as_str(), field.sig.len()), (Toy.alg(), 65));
        assert_eq!(field.key, key_id(&key.0));
        assert_eq!(a.verify(&r, |_| Some(public.clone())), Ok(true));
        // A client signature by an actor's key of the scheme, found by the `alg` and the
        // bytes of the actor's key record.
        let (c, m) = (
            cbor::encode(&content).unwrap(),
            cbor::encode(&comment).unwrap(),
        );
        let id = key_id(&key.0);
        let client = record(&Value::map(vec![
            (Value::text("actor"), Value::text("local:1")),
            (
                Value::text("signature"),
                client_signature(&key, &id, &c, &m),
            ),
        ]));
        let a_client = Attestation::of_with(&client, &both).unwrap();
        assert!(matches!(a_client, Attestation::Client(_)));
        let actor_keys = |k: &str| {
            (k == id)
                .then(|| both.public_key(Toy.alg(), &key.0))
                .flatten()
        };
        assert_eq!(a_client.verify(&client, actor_keys), Ok(true));
        // Under an Ed25519 key the algorithm is not the key's.
        let ed = SigningKey::from_bytes(&[5; 32]).verifying_key().to_bytes();
        assert!(matches!(
            a.verify(&r, |_| PublicKey::ed25519(ed)),
            Err(AttestError::Algorithm(_))
        ));
        // A signature of the scheme with another length is malformed where the scheme is known.
        let short = record(&Value::map(vec![(
            Value::text("signature"),
            Value::map(vec![
                (Value::text("key"), Value::text("k")),
                (Value::text("alg"), Value::text(Toy.alg())),
                (Value::text("sig"), Value::Bytes(vec![0; 64])),
            ]),
        )]));
        assert_eq!(Attestation::of_with(&short, &both), Err(AttestError::Field));
        assert!(Attestation::of(&short).is_ok());
    }

    #[test]
    fn founding_and_instance_attestations_verify() {
        let sk = SigningKey::from_bytes(&[5; 32]);
        let pk = sk.verifying_key().to_bytes();
        let id = key_id(&pk);
        let lookup = |k: &str| (k == id).then(|| PublicKey::ed25519(pk)).flatten();
        let (content, comment) = parts();

        // The instance's founding record: no actor, no authority.
        let r = record(&founding_attestation(&sk, &content, &comment, None).unwrap());
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(
            a,
            Attestation::Founding {
                authority: None,
                ..
            }
        ));
        assert_eq!(a.verify(&r, lookup), Ok(true));

        // A tenant's: the authority is bound into the signature.
        let authority = Authority {
            partition: 0,
            offset: 0,
            leaf: [9; 32],
        };
        let att = founding_attestation(&sk, &content, &comment, Some(&authority)).unwrap();
        assert!(att.get("actor").is_none());
        let r = record(&att);
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(
            a,
            Attestation::Founding {
                authority: Some(_),
                ..
            }
        ));
        assert_eq!(a.verify(&r, lookup), Ok(true));

        // An instance act.
        let att = instance_attestation(
            &sk,
            "instance:x",
            &authority,
            Some(3),
            false,
            &content,
            &comment,
        )
        .unwrap();
        assert_eq!(att.get("binding"), Some(&Value::Bool(false)));
        let r = record(&att);
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(a, Attestation::Instance { .. }));
        assert_eq!(a.verify(&r, lookup), Ok(true));
    }

    #[test]
    fn client_signatures_verify() {
        let sk = SigningKey::from_bytes(&[1; 32]);
        let pk = sk.verifying_key().to_bytes();
        let id = key_id(&pk);
        let content =
            cbor::encode(&Value::map(vec![(Value::text("op"), Value::text("put"))])).unwrap();
        let comment = cbor::encode(&Value::text("hi")).unwrap();
        let sig = client_signature(&sk, &id, &content, &comment);
        let r = record(&Value::map(vec![
            (Value::text("actor"), Value::text("local:42")),
            (Value::text("signature"), sig),
        ]));
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(a, Attestation::Client(_)));
        let lookup = |k: &str| (k == id).then(|| PublicKey::ed25519(pk)).flatten();
        assert_eq!(a.verify(&r, lookup), Ok(true));
        assert!(matches!(
            a.verify(&r, |_| None),
            Err(AttestError::UnknownKey(_))
        ));
        let other = SigningKey::from_bytes(&[2; 32]).verifying_key().to_bytes();
        assert!(matches!(
            a.verify(&r, |_| PublicKey::ed25519(other)),
            Err(AttestError::BadSignature(_))
        ));

        // Unsigned records have nothing to check.
        let plain = record(&Value::map(vec![(
            Value::text("actor"),
            Value::text("local:42"),
        )]));
        let a = Attestation::of(&plain).unwrap();
        assert_eq!(a, Attestation::Unsigned);
        assert_eq!(a.verify(&plain, lookup), Ok(false));

        // Erasing the comment makes it unverifiable, not wrong.
        let mut erased = r.clone();
        erased.body_mut().erase(COMMENT).unwrap();
        assert_eq!(Attestation::of(&erased).unwrap(), Attestation::Unverifiable);
        let mut erased = r;
        erased.body_mut().erase(ATTESTATION).unwrap();
        assert_eq!(Attestation::of(&erased).unwrap(), Attestation::Unverifiable);
    }

    #[test]
    fn instance_attestations_bind_the_authority() {
        let sk = SigningKey::from_bytes(&[3; 32]);
        let pk = sk.verifying_key().to_bytes();
        let id = key_id(&pk);
        let content =
            cbor::encode(&Value::map(vec![(Value::text("op"), Value::text("put"))])).unwrap();
        let comment = cbor::encode(&Value::text("hi")).unwrap();
        let authority = Value::map(vec![
            (Value::text("partition"), Value::Int(7)),
            (Value::text("offset"), Value::Int(3)),
            (Value::text("leaf"), Value::Bytes(vec![5; 32])),
        ]);
        let authority_bytes = cbor::encode(&authority).unwrap();
        let sig = instance_signature(&sk, &id, &content, &comment, &authority_bytes);
        let r = record(&Value::map(vec![
            (Value::text("actor"), Value::text("instance:scatter")),
            (Value::text("authority"), authority.clone()),
            (Value::text("binding"), Value::Bool(true)),
            (Value::text("signature"), sig.clone()),
        ]));
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(a, Attestation::Instance { .. }));
        assert_eq!(a.verify(&r, |_| PublicKey::ed25519(pk)), Ok(true));

        // The same signature under a different authority fails.
        let mut other_authority = authority;
        if let Value::Map(p) = &mut other_authority {
            p.iter_mut().find(|(k, _)| k.text_eq("offset")).unwrap().1 = Value::Int(4);
        }
        let r2 = record(&Value::map(vec![
            (Value::text("actor"), Value::text("instance:scatter")),
            (Value::text("authority"), other_authority),
            (Value::text("signature"), sig),
        ]));
        let a2 = Attestation::of(&r2).unwrap();
        assert!(matches!(
            a2.verify(&r2, |_| PublicKey::ed25519(pk)),
            Err(AttestError::BadSignature(_))
        ));
    }

    #[test]
    fn malformed_fields() {
        let r = record(&Value::map(vec![(
            Value::text("signature"),
            Value::map(vec![(Value::text("key"), Value::text("k"))]),
        )]));
        assert_eq!(Attestation::of(&r), Err(AttestError::Field));
        let r = record(&Value::map(vec![(
            Value::text("signature"),
            Value::map(vec![
                (Value::text("key"), Value::text("k")),
                (Value::text("alg"), Value::text("rsa")),
                (Value::text("sig"), Value::Bytes(vec![0; 64])),
            ]),
        )]));
        let a = Attestation::of(&r).unwrap();
        assert!(matches!(
            a.verify(&r, |_| PublicKey::ed25519(
                SigningKey::from_bytes(&[2; 32]).verifying_key().to_bytes()
            )),
            Err(AttestError::Algorithm(_))
        ));
        let r = record(&Value::Array(vec![]));
        assert_eq!(Attestation::of(&r), Err(AttestError::Shape("not a map")));
    }

    /// "`job` | The job that wrote it, where one did" — 0040 §3: with no job the field
    /// is not present at all.
    #[test]
    fn job_is_absent_when_no_job_wrote_the_record() {
        let sk = SigningKey::from_bytes(&[8; 32]);
        let authority = Authority {
            partition: 0,
            offset: 0,
            leaf: [2; 32],
        };
        let att = instance_attestation(
            &sk,
            "instance:x",
            &authority,
            None,
            false,
            &Value::map(vec![(Value::text("op"), Value::text("put"))]),
            &Value::text("hi"),
        )
        .unwrap();
        assert!(att.get("job").is_none());
    }

    /// "`binding` | `true` for a prerogative, `false` for a provision" — 0040 §3.
    #[test]
    fn binding_is_true_for_a_prerogative_and_false_for_a_provision() {
        let sk = SigningKey::from_bytes(&[9; 32]);
        let authority = Authority {
            partition: 0,
            offset: 0,
            leaf: [3; 32],
        };
        let content = Value::map(vec![(Value::text("op"), Value::text("put"))]);
        let comment = Value::text("hi");
        let prerogative = instance_attestation(
            &sk,
            "instance:x",
            &authority,
            None,
            true,
            &content,
            &comment,
        )
        .unwrap();
        assert_eq!(prerogative.get("binding"), Some(&Value::Bool(true)));
        let provision = instance_attestation(
            &sk,
            "instance:x",
            &authority,
            None,
            false,
            &content,
            &comment,
        )
        .unwrap();
        assert_eq!(provision.get("binding"), Some(&Value::Bool(false)));
    }

    /// "`authority` | The authority record's partition, offset and leaf hash (0006 §5)"
    /// — 0040 §3.
    #[test]
    fn authority_holds_partition_offset_and_leaf_hash() {
        let authority = Authority {
            partition: 12,
            offset: 34,
            leaf: [11; 32],
        };
        let v = authority.to_value();
        assert_eq!(v.get("partition"), Some(&Value::Int(12)));
        assert_eq!(v.get("offset"), Some(&Value::Int(34)));
        assert_eq!(v.get("leaf"), Some(&Value::Bytes(vec![11; 32])));
    }
}

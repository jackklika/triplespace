//! Integrity over the log (0006 §6–9): signed checkpoints, inclusion and consistency
//! proofs, the key chain, attestation signatures, export bundles and `verify`.
//!
//! - [`scheme`]: the signature algorithms, and the seam every signature goes through;
//! - [`note`]: C2SP signed notes;
//! - [`checkpoint`]: C2SP tlog-checkpoints and segment manifests, signed by the instance key;
//! - [`proof`]: RFC 9162 inclusion and consistency proofs;
//! - [`attest`]: client signatures and instance attestations in the attestation part;
//! - [`keys`]: the key chain of a `config` partition;
//! - [`checkpoints`]: where checkpoints and manifests are kept, and how they are made;
//! - [`mod@verify`]: levels 1 and 2 of 0006 §9.3 over a store and its checkpoints;
//! - [`bundle`]: export bundles, written from any store and verified on their own;
//! - [`records`]: the `records` export, a selection of records with their proofs.
//!
//! Two features, both on by default (0006 A39): `ed25519` is the Ed25519 scheme and the
//! default set of schemes, and `backup-key` is [`backup_key`]. Without them the crate
//! links no elliptic-curve code, and a caller passes its own scheme in a
//! [`Schemes`].

pub mod attest;
#[cfg(feature = "backup-key")]
pub mod backup_key;
pub mod bundle;
pub mod checkpoint;
pub mod checkpoints;
pub mod keys;
pub mod note;
pub mod proof;
pub mod records;
pub mod scheme;
pub mod verify;

pub use attest::{
    AttestError, Attestation, Authority, BuildError, founding_attestation, instance_attestation,
};
pub use bundle::{Bundle, BundleError, BundlePartition, PartitionRegistry};
pub use checkpoint::{Checkpoint, CheckpointError, SignedCheckpoint};
pub use checkpoints::{CheckpointStore, CheckpointStoreError, FileCheckpoints, MemoryCheckpoints};
pub use keys::{ChainError, KeyChain};
pub use note::{Note, NoteError, NoteSigner, NoteVerifier};
pub use proof::ProofError;
#[cfg(feature = "ed25519")]
pub use scheme::Ed25519;
pub use scheme::{PublicKey, Scheme, Schemes, Signer};
pub use verify::{Level, Problem, Report, Verify, verify};

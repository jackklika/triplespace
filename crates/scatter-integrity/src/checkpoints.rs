//! Where signed checkpoints and segment manifests live, and how they are produced.
//!
//! Checkpoints are stored beside their partition, never in it (0006 §6); every one is
//! kept so consistency between any two can be proved. A store keeps the first checkpoint
//! of each size and the first manifest of each segment: the same root again is a no-op,
//! and another root, which only a fork could sign, is refused (0006 A55). [`CheckpointStore`] is the
//! contract, with the same asynchronous shape as `LogStore`; [`FileCheckpoints`] keeps
//! them next to a `segments` partition directory:
//!
//! ```text
//! {root}/{partition as 16 hex digits}/
//!   checkpoints.seg   a CBOR sequence (RFC 8742) of [tree size, signed note], by size
//!   manifests.seg     a CBOR sequence of [segment, signed note], by segment
//! ```
//!
//! A partition written without pause is signed 525,600 times a year, so its checkpoints are
//! one file and not one each (0103 A21). Releases before that wrote each to a file of its
//! own, `checkpoints/{size as 20 digits}.txt` and `manifests/{segment as 8 digits}.txt`,
//! which are still read.
//!
//! [`checkpoint`] and [`segment_manifest`] read a partition's head or a sealed segment
//! from a `LogStore` and sign it with the instance key.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::future::Future;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use scatter_log::cbor::{self, Value};
use scatter_log::hash::Hash;
use scatter_log::store::{LogStore, StoreError};
use scatter_log::tree::root_of;

use crate::checkpoint::{Checkpoint, CheckpointError, SignedCheckpoint, segment_origin};
use crate::proof::{consistency_proof, inclusion_proof};

/// Why a checkpoint could not be stored, read or made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CheckpointStoreError {
    /// The backend's storage failed.
    #[error("checkpoints: {0}")]
    Storage(String),
    /// Stored bytes are not a signed checkpoint.
    #[error("checkpoints: {0}")]
    Checkpoint(#[from] CheckpointError),
    /// The log refused.
    #[error(transparent)]
    Log(#[from] StoreError),
    /// A segment that is not full yet has no manifest.
    #[error("checkpoints: segment {0} is not sealed")]
    NotSealed(u64),
    /// A checkpoint of this size, or a manifest of this segment, is held already with
    /// another root: two signed heads that cannot both be the log's (0006 A55).
    #[error("checkpoints: {0} is held already with another root")]
    Conflict(String),
}

/// Whether `new` is to be written where `held` is: the first is kept, the same root
/// again is a no-op, and another root is refused (0006 A55).
///
/// # Errors
///
/// [`CheckpointStoreError::Conflict`], naming `what`, when the roots differ.
pub fn keep_first(
    held: Option<&SignedCheckpoint>,
    new: &SignedCheckpoint,
    what: impl FnOnce() -> String,
) -> Result<bool, CheckpointStoreError> {
    match held {
        None => Ok(true),
        Some(h) if h.checkpoint.root == new.checkpoint.root => Ok(false),
        Some(_) => Err(CheckpointStoreError::Conflict(what())),
    }
}

impl From<std::io::Error> for CheckpointStoreError {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// Signed checkpoints and segment manifests, per partition.
pub trait CheckpointStore: Send + Sync {
    /// Stores a checkpoint, keeping the first of each size: the same root again is a no-op
    /// and another root is refused ([`keep_first`]).
    fn put(
        &mut self,
        partition: u64,
        checkpoint: &SignedCheckpoint,
    ) -> impl Future<Output = Result<(), CheckpointStoreError>> + Send;

    /// Every checkpoint of a partition, by ascending size.
    fn list(
        &self,
        partition: u64,
    ) -> impl Future<Output = Result<Vec<SignedCheckpoint>, CheckpointStoreError>> + Send;

    /// The largest checkpoint.
    fn latest(
        &self,
        partition: u64,
    ) -> impl Future<Output = Result<Option<SignedCheckpoint>, CheckpointStoreError>> + Send {
        async move { Ok(self.list(partition).await?.pop()) }
    }

    /// Stores segment `n`'s manifest, keeping the first, as [`CheckpointStore::put`].
    fn put_manifest(
        &mut self,
        partition: u64,
        n: u64,
        manifest: &SignedCheckpoint,
    ) -> impl Future<Output = Result<(), CheckpointStoreError>> + Send;

    /// Every manifest of a partition, by segment.
    fn manifests(
        &self,
        partition: u64,
    ) -> impl Future<Output = Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError>> + Send;
}

/// Checkpoints in memory.
#[derive(Debug, Clone, Default)]
pub struct MemoryCheckpoints {
    checkpoints: BTreeMap<u64, BTreeMap<u64, SignedCheckpoint>>,
    manifests: BTreeMap<u64, BTreeMap<u64, SignedCheckpoint>>,
}

impl MemoryCheckpoints {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl CheckpointStore for MemoryCheckpoints {
    async fn put(
        &mut self,
        partition: u64,
        checkpoint: &SignedCheckpoint,
    ) -> Result<(), CheckpointStoreError> {
        let held = self.checkpoints.entry(partition).or_default();
        let size = checkpoint.checkpoint.size;
        if keep_first(held.get(&size), checkpoint, || {
            format!("checkpoint of size {size}")
        })? {
            held.insert(size, checkpoint.clone());
        }
        Ok(())
    }

    async fn list(&self, partition: u64) -> Result<Vec<SignedCheckpoint>, CheckpointStoreError> {
        Ok(self
            .checkpoints
            .get(&partition)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default())
    }

    async fn put_manifest(
        &mut self,
        partition: u64,
        n: u64,
        manifest: &SignedCheckpoint,
    ) -> Result<(), CheckpointStoreError> {
        let held = self.manifests.entry(partition).or_default();
        if keep_first(held.get(&n), manifest, || {
            format!("manifest of segment {n}")
        })? {
            held.insert(n, manifest.clone());
        }
        Ok(())
    }

    async fn manifests(
        &self,
        partition: u64,
    ) -> Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError> {
        Ok(self
            .manifests
            .get(&partition)
            .map(|m| m.iter().map(|(n, c)| (*n, c.clone())).collect())
            .unwrap_or_default())
    }
}

/// Checkpoints as files beside a `segments` partition directory.
#[derive(Debug, Clone)]
pub struct FileCheckpoints {
    root: PathBuf,
}

/// Where a partition keeps one kind of signed note.
struct Kept {
    /// The file that holds them all.
    file: &'static str,
    /// The directory that held one file for each before (0103 A21).
    before: &'static str,
}

const CHECKPOINTS: Kept = Kept {
    file: "checkpoints.seg",
    before: "checkpoints",
};
const MANIFESTS: Kept = Kept {
    file: "manifests.seg",
    before: "manifests",
};

impl Kept {
    /// The notes `bytes` holds, each under its tree size or segment.
    fn decode(&self, bytes: &[u8]) -> Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError> {
        let bad = |at: usize, why: &str| {
            CheckpointStoreError::Storage(format!("{}: at byte {at}: {why}", self.file))
        };
        let mut out: Vec<(u64, SignedCheckpoint)> = Vec::new();
        let mut pos = 0;
        while pos < bytes.len() {
            let (item, len) =
                cbor::decode_prefix(&bytes[pos..]).map_err(|e| bad(pos, &e.to_string()))?;
            let Value::Array(pair) = &item else {
                return Err(bad(pos, "not a pair"));
            };
            let [n, Value::Text(note)] = pair.as_slice() else {
                return Err(bad(pos, "not a number and a signed note"));
            };
            let n = n.as_u64().ok_or_else(|| bad(pos, "not a number"))?;
            if out.last().is_some_and(|(before, _)| *before >= n) {
                return Err(bad(pos, "out of order"));
            }
            out.push((n, SignedCheckpoint::parse(note.as_bytes())?));
            pos += len;
        }
        Ok(out)
    }

    /// The notes of a directory that holds one file for each.
    fn read_before(dir: &Path) -> Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError> {
        let mut out = Vec::new();
        if !dir.exists() {
            return Ok(out);
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".txt"))
            else {
                continue;
            };
            let Ok(n) = stem.parse::<u64>() else {
                continue;
            };
            out.push((n, SignedCheckpoint::parse(&fs::read(&path)?)?));
        }
        out.sort_by_key(|(n, _)| *n);
        Ok(out)
    }
}

impl FileCheckpoints {
    /// A store under `root`, the same root as the `SegmentStore`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn partition_dir(&self, partition: u64) -> PathBuf {
        self.root.join(format!("{partition:016x}"))
    }

    fn read(
        &self,
        partition: u64,
        kept: &Kept,
    ) -> Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError> {
        let dir = self.partition_dir(partition);
        match fs::read(dir.join(kept.file)) {
            Ok(bytes) => kept.decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Kept::read_before(&dir.join(kept.before))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Writes `notes`, in ascending order, as the whole of a partition's file; no file where
    /// there are none.
    fn write<'a>(
        &self,
        partition: u64,
        kept: &Kept,
        notes: impl IntoIterator<Item = (u64, &'a SignedCheckpoint)>,
    ) -> Result<(), CheckpointStoreError> {
        let mut notes = notes.into_iter().peekable();
        if notes.peek().is_none() {
            return Ok(());
        }
        let dir = self.partition_dir(partition);
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(kept.file).with_extension("tmp");
        let mut out = BufWriter::new(File::create(&tmp)?);
        for (n, note) in notes {
            let pair = Value::Array(vec![
                Value::Int(i128::from(n)),
                Value::text(&note.to_text()),
            ]);
            out.write_all(&cbor::encode(&pair).expect("a number and a text encode"))?;
        }
        out.into_inner()
            .map_err(std::io::IntoInnerError::into_error)?
            .sync_all()?;
        fs::rename(&tmp, dir.join(kept.file))?;
        Ok(())
    }

    /// Writes all the checkpoints and manifests of a partition that has none yet, each list
    /// in ascending order: an export's way, where [`CheckpointStore::put`] writes the whole
    /// file again for each.
    ///
    /// # Errors
    ///
    /// The file system's.
    pub fn write_all(
        &mut self,
        partition: u64,
        checkpoints: &[SignedCheckpoint],
        manifests: &[(u64, SignedCheckpoint)],
    ) -> Result<(), CheckpointStoreError> {
        let by_size = checkpoints.iter().map(|c| (c.checkpoint.size, c));
        self.write(partition, &CHECKPOINTS, by_size)?;
        let by_segment = manifests.iter().map(|(n, m)| (*n, m));
        self.write(partition, &MANIFESTS, by_segment)
    }

    /// How many checkpoints and how many manifests a partition has.
    ///
    /// # Errors
    ///
    /// The file system's, or a file that is not a sequence of signed notes.
    pub fn count(&self, partition: u64) -> Result<(u64, u64), CheckpointStoreError> {
        Ok((
            self.read(partition, &CHECKPOINTS)?.len() as u64,
            self.read(partition, &MANIFESTS)?.len() as u64,
        ))
    }

    /// Adds `note` under `n` unless one is there ([`keep_first`]).
    fn keep(
        &self,
        partition: u64,
        kept: &Kept,
        n: u64,
        note: &SignedCheckpoint,
        what: impl FnOnce() -> String,
    ) -> Result<(), CheckpointStoreError> {
        let mut held = self.read(partition, kept)?;
        match held.binary_search_by_key(&n, |(m, _)| *m) {
            Ok(i) => keep_first(Some(&held[i].1), note, what).map(|_| ()),
            Err(i) => {
                held.insert(i, (n, note.clone()));
                self.write(partition, kept, held.iter().map(|(m, c)| (*m, c)))
            }
        }
    }
}

impl CheckpointStore for FileCheckpoints {
    async fn put(
        &mut self,
        partition: u64,
        checkpoint: &SignedCheckpoint,
    ) -> Result<(), CheckpointStoreError> {
        let size = checkpoint.checkpoint.size;
        self.keep(partition, &CHECKPOINTS, size, checkpoint, || {
            format!("checkpoint of size {size}")
        })
    }

    async fn list(&self, partition: u64) -> Result<Vec<SignedCheckpoint>, CheckpointStoreError> {
        let held = self.read(partition, &CHECKPOINTS)?;
        Ok(held.into_iter().map(|(_, c)| c).collect())
    }

    async fn put_manifest(
        &mut self,
        partition: u64,
        n: u64,
        manifest: &SignedCheckpoint,
    ) -> Result<(), CheckpointStoreError> {
        self.keep(partition, &MANIFESTS, n, manifest, || {
            format!("manifest of segment {n}")
        })
    }

    async fn manifests(
        &self,
        partition: u64,
    ) -> Result<Vec<(u64, SignedCheckpoint)>, CheckpointStoreError> {
        self.read(partition, &MANIFESTS)
    }
}

/// The leaves of offsets `range` of a partition, compacted ones included.
pub async fn leaves<S: LogStore>(
    store: &S,
    partition: u64,
    range: std::ops::Range<u64>,
) -> Result<Vec<Hash>, StoreError> {
    let mut out = Vec::with_capacity(usize::try_from(range.end - range.start).unwrap_or(0));
    for offset in range {
        out.push(store.read(partition, offset).await?.leaf());
    }
    Ok(out)
}

/// Signs the partition's current head under `origin` with the instance key.
pub async fn checkpoint<S: LogStore>(
    store: &S,
    partition: u64,
    origin: &str,
    key: &SigningKey,
) -> Result<SignedCheckpoint, CheckpointStoreError> {
    let head = store.head(partition).await?;
    Ok(Checkpoint {
        origin: origin.to_string(),
        size: head.size,
        root: head.root,
    }
    .sign(key)?)
}

/// Signs the manifest of sealed segment `n`: its own tree head, under
/// `{origin}/segment/{n}` (0006 §5–6). The segment must be full.
pub async fn segment_manifest<S: LogStore>(
    store: &S,
    partition: u64,
    n: u64,
    origin: &str,
    key: &SigningKey,
) -> Result<SignedCheckpoint, CheckpointStoreError> {
    let head = store.head(partition).await?;
    if !head.segments.is_full(n, head.size) {
        return Err(CheckpointStoreError::NotSealed(n));
    }
    let range = head.segments.range(n);
    let seg_leaves = leaves(store, partition, range).await?;
    Ok(Checkpoint {
        origin: segment_origin(origin, n),
        size: head.segments.len(),
        root: root_of(&seg_leaves),
    }
    .sign(key)?)
}

/// The leaf at `index` and its inclusion proof against the tree of `size` leaves.
pub async fn inclusion<S: LogStore>(
    store: &S,
    partition: u64,
    index: u64,
    size: u64,
) -> Result<(Hash, Vec<Hash>), StoreError> {
    let all = leaves(store, partition, 0..size).await?;
    let leaf = all
        .get(usize::try_from(index).unwrap_or(usize::MAX))
        .copied();
    let leaf = leaf.ok_or(StoreError::NoOffset {
        partition,
        offset: index,
    })?;
    Ok((leaf, inclusion_proof(&all, index)))
}

/// The consistency proof between the trees of `first` and `second` leaves.
pub async fn consistency<S: LogStore>(
    store: &S,
    partition: u64,
    first: u64,
    second: u64,
) -> Result<Vec<Hash>, StoreError> {
    let all = leaves(store, partition, 0..second).await?;
    Ok(consistency_proof(&all, first, second))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scatter_log::conformance::draft;
    use scatter_log::memory::MemoryStore;
    use scatter_log::segments::SegmentStore;
    use scatter_log::tree::Segments;

    use crate::checkpoint::tenant_origin;
    use crate::note::NoteVerifier;
    use crate::proof::{verify_consistency, verify_inclusion};

    #[test]
    fn checkpoints_manifests_and_proofs() {
        pollster::block_on(async {
            let key = SigningKey::from_bytes(&[5; 32]);
            let verifier =
                |origin: &str| NoteVerifier::new(origin, key.verifying_key().to_bytes()).unwrap();
            let origin = tenant_origin("librarybase.org", "local");
            let mut store = MemoryStore::new();
            store
                .create_partition(7, Segments::new(2).unwrap())
                .await
                .unwrap();
            let mut cps = MemoryCheckpoints::new();

            let empty = checkpoint(&store, 7, &origin, &key).await.unwrap();
            assert_eq!(empty.checkpoint.size, 0);
            cps.put(7, &empty).await.unwrap();
            let mut appended = Vec::new();
            for n in 0..10 {
                appended.push(store.append(7, draft(n)).await.unwrap());
                if n % 3 == 2 {
                    cps.put(7, &checkpoint(&store, 7, &origin, &key).await.unwrap())
                        .await
                        .unwrap();
                }
            }
            let list = cps.list(7).await.unwrap();
            assert_eq!(
                list.iter().map(|c| c.checkpoint.size).collect::<Vec<_>>(),
                vec![0, 3, 6, 9]
            );
            let latest = cps.latest(7).await.unwrap().unwrap();
            assert_eq!(latest.checkpoint.size, 9);
            assert_eq!(latest.checkpoint.root, appended[8].root);
            latest.verify(&origin, &[verifier(&origin)]).unwrap();

            // Inclusion of offset 4 against the checkpoint at 9, and consistency 3 → 9.
            let (leaf, proof) = inclusion(&store, 7, 4, 9).await.unwrap();
            assert_eq!(leaf, appended[4].leaf);
            verify_inclusion(&leaf, 4, 9, &proof, &latest.checkpoint.root).unwrap();
            let proof = consistency(&store, 7, 3, 9).await.unwrap();
            verify_consistency(
                3,
                9,
                &list[1].checkpoint.root,
                &latest.checkpoint.root,
                &proof,
            )
            .unwrap();

            // Manifests for the two full segments of four; the third is not sealed.
            let m0 = segment_manifest(&store, 7, 0, &origin, &key).await.unwrap();
            assert_eq!(m0.checkpoint.origin, "librarybase.org/log/local/segment/0");
            assert_eq!(m0.checkpoint.size, 4);
            assert_eq!(
                m0.checkpoint.root,
                root_of(&appended[..4].iter().map(|a| a.leaf).collect::<Vec<_>>())
            );
            m0.verify(&m0.checkpoint.origin, &[verifier(&m0.checkpoint.origin)])
                .unwrap();
            cps.put_manifest(7, 0, &m0).await.unwrap();
            cps.put_manifest(
                7,
                1,
                &segment_manifest(&store, 7, 1, &origin, &key).await.unwrap(),
            )
            .await
            .unwrap();
            assert!(matches!(
                segment_manifest(&store, 7, 2, &origin, &key).await,
                Err(CheckpointStoreError::NotSealed(2))
            ));
            assert_eq!(
                cps.manifests(7)
                    .await
                    .unwrap()
                    .iter()
                    .map(|(n, _)| *n)
                    .collect::<Vec<_>>(),
                vec![0, 1]
            );
        });
    }

    #[test]
    fn file_checkpoints_live_beside_the_partition() {
        pollster::block_on(async {
            let root =
                std::env::temp_dir().join(format!("scatter-integrity-cps-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let key = SigningKey::from_bytes(&[6; 32]);
            let mut store = SegmentStore::open(&root).unwrap();
            store
                .create_partition(0x42, Segments::new(1).unwrap())
                .await
                .unwrap();
            for n in 0..4 {
                store.append(0x42, draft(n)).await.unwrap();
            }
            let mut cps = FileCheckpoints::new(&root);
            let cp = checkpoint(&store, 0x42, "h/log/local", &key).await.unwrap();
            cps.put(0x42, &cp).await.unwrap();
            let m1 = segment_manifest(&store, 0x42, 1, "h/log/local", &key)
                .await
                .unwrap();
            cps.put_manifest(0x42, 1, &m1).await.unwrap();
            let dir = root.join("0000000000000042");
            assert!(dir.join("checkpoints.seg").exists() && dir.join("manifests.seg").exists());
            let again = FileCheckpoints::new(&root);
            assert_eq!(again.list(0x42).await.unwrap(), vec![cp.clone()]);
            assert_eq!(again.latest(0x42).await.unwrap(), Some(cp));
            assert_eq!(again.manifests(0x42).await.unwrap(), vec![(1, m1)]);
            assert!(again.list(0x43).await.unwrap().is_empty());

            // What is not an ascending sequence of numbered notes is refused.
            let whole = fs::read(dir.join("checkpoints.seg")).unwrap();
            let junk = cbor::encode(&Value::Array(vec![Value::Int(9), Value::text("junk")]));
            for (bytes, why) in [
                (whole[..whole.len() - 1].to_vec(), "at byte 0"),
                ([&whole[..], &whole[..]].concat(), "out of order"),
                ([&whole[..], &[0x01]].concat(), "not a pair"),
                ([&whole[..], &junk.unwrap()].concat(), "checkpoint"),
            ] {
                fs::write(dir.join("checkpoints.seg"), bytes).unwrap();
                let refused = again.list(0x42).await.unwrap_err().to_string();
                assert!(refused.contains(why), "{refused}");
            }
            fs::remove_dir_all(&root).unwrap();
        });
    }

    /// 0103 A21: the files of a release that kept each checkpoint and manifest in its own
    /// are read, and are taken up into the one file when another is kept.
    #[test]
    fn a_file_for_each_is_still_read() {
        pollster::block_on(async {
            let root =
                std::env::temp_dir().join(format!("scatter-integrity-old-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let key = SigningKey::from_bytes(&[7; 32]);
            let signed = |size: u64, root: u8| {
                Checkpoint {
                    origin: "h/log/local".into(),
                    size,
                    root: [root; 32],
                }
                .sign(&key)
                .unwrap()
            };
            let dir = root.join("0000000000000042");
            for kept in ["checkpoints", "manifests"] {
                fs::create_dir_all(dir.join(kept)).unwrap();
            }
            let old: Vec<_> = [2, 10, 9].map(|n| signed(n, 1)).into();
            for cp in &old {
                let name = format!("checkpoints/{:020}.txt", cp.checkpoint.size);
                fs::write(dir.join(name), cp.to_text()).unwrap();
            }
            fs::write(dir.join("manifests/00000003.txt"), old[0].to_text()).unwrap();

            let mut cps = FileCheckpoints::new(&root);
            let sizes = async |cps: &FileCheckpoints| -> Vec<u64> {
                let held = cps.list(0x42).await.unwrap();
                held.iter().map(|c| c.checkpoint.size).collect()
            };
            assert_eq!(sizes(&cps).await, [2, 9, 10]);
            assert_eq!(
                cps.manifests(0x42).await.unwrap(),
                vec![(3, old[0].clone())]
            );
            assert_eq!(cps.count(0x42).unwrap(), (3, 1));
            assert!(matches!(
                cps.put(0x42, &signed(9, 2)).await,
                Err(CheckpointStoreError::Conflict(_))
            ));
            cps.put(0x42, &signed(5, 1)).await.unwrap();
            assert_eq!(sizes(&cps).await, [2, 5, 9, 10]);
            fs::remove_dir_all(dir.join("checkpoints")).unwrap();
            assert_eq!(
                sizes(&cps).await,
                [2, 5, 9, 10],
                "the one file has them all"
            );
            fs::remove_dir_all(&root).unwrap();
        });
    }

    /// 0006 A55: each store keeps the first checkpoint of a size and the first manifest of
    /// a segment; the same root again is a no-op, another root is refused.
    #[test]
    fn the_first_checkpoint_of_a_size_is_kept() {
        pollster::block_on(async {
            let key = SigningKey::from_bytes(&[5; 32]);
            let other = SigningKey::from_bytes(&[6; 32]);
            let signed = |root: [u8; 32], k: &SigningKey| {
                Checkpoint {
                    origin: "h/log/local".into(),
                    size: 3,
                    root,
                }
                .sign(k)
                .unwrap()
            };
            let first = signed([1; 32], &key);
            let resigned = signed([1; 32], &other);
            let forked = signed([2; 32], &key);
            let root =
                std::env::temp_dir().join(format!("scatter-integrity-keep-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let mut memory = MemoryCheckpoints::new();
            let mut files = FileCheckpoints::new(&root);
            for cps in [&mut memory as &mut dyn Probe, &mut files] {
                cps.both(&first).unwrap();
                cps.both(&resigned).unwrap();
                assert!(matches!(
                    cps.both(&forked),
                    Err(CheckpointStoreError::Conflict(_))
                ));
                assert_eq!(cps.held(), (first.to_text(), first.to_text()));
            }
            let _ = fs::remove_dir_all(&root);
        });
    }

    /// Puts a checkpoint as size 3 and as segment 3's manifest, and reads both back.
    trait Probe {
        fn both(&mut self, cp: &SignedCheckpoint) -> Result<(), CheckpointStoreError>;
        fn held(&self) -> (String, String);
    }

    impl<S: CheckpointStore> Probe for S {
        fn both(&mut self, cp: &SignedCheckpoint) -> Result<(), CheckpointStoreError> {
            pollster::block_on(async {
                let a = self.put(1, cp).await;
                let b = self.put_manifest(1, 3, cp).await;
                a.and(b)
            })
        }
        fn held(&self) -> (String, String) {
            pollster::block_on(async {
                (
                    self.list(1).await.unwrap()[0].to_text(),
                    self.manifests(1).await.unwrap()[0].1.to_text(),
                )
            })
        }
    }
}

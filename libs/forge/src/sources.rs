//! The drain state of a source: where a forge was read up to, kept in the repository.
//!
//! The ref is `refs/azlin/sources/<host>/<owner>/<repo>`; its tree is a set of immutable records
//! (see [`crate::records`]) in the folder `s/`. Each record is the state at the end of one run:
//! the watermark, the resume cursor and the items to retry ([`crate::drain::DrainState`]) of the
//! issues and of the pull requests, and the time of the run. The reader takes the newest. A second device that opens the repository
//! then continues where the first stopped; and when two devices drained, the union of their
//! records holds both and the newer one wins.
//!
//! The state is a SPEED-UP, not a truth: without it a drain reads everything again and writes
//! the same packs (the packs are deterministic, see [`crate::drain`]). So a lost or stale record
//! costs time, never correctness.
//!
//! [`crate::migrate::copy`] writes one record when it ends; [`crate::migrate_run`] one after every few
//! items, so a killed run goes on where it was. Every record is one small file.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};

use crate::drain::{DrainState, Resume};
use crate::limits::{MAX_HOST_LEN, MAX_PATH_SEGMENTS};
use crate::ops::{OpsError, PackHasher, FORMAT};
use crate::store::{AppendReport, ShardRepo, ShardStore, Skipped, StoreError, SOURCES_PREFIX};

/// The folder of the records.
pub const SOURCE_DIR: &str = "s";
/// The most items to retry kept in a state.
pub const MAX_RETRY: usize = 10_000;

/// A repository on a forge, as a ref name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceKey {
    pub host: String,
    pub owner: String,
    pub repo: String,
}

fn plain(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= MAX_HOST_LEN
        && !part.starts_with('.')
        && !part.ends_with('.')
        && !part.ends_with(".lock")
        && !part.contains("..")
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

impl SourceKey {
    /// The ref of this source. A `:` in the host (a port) becomes `_`. An owner or repository
    /// that is no plain ref component (letters, digits, `_`, `.`, `-`) has no ref.
    ///
    /// A GitLab owner can be a group inside a group (`group/sub`). Each segment is checked, and
    /// the `/` between them becomes `+`, which no plain name holds. So `group/sub` + `x` is
    /// `group+sub/x` and never a folder of the ref `group/sub`: git cannot hold both a ref and a
    /// folder of that name.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a part that cannot be a ref component, or for an owner with more
    /// than [`MAX_PATH_SEGMENTS`] segments.
    pub fn ref_name(&self) -> Result<String, StoreError> {
        let host = self.host.to_ascii_lowercase().replace(':', "_");
        let segments: Vec<&str> = self.owner.split('/').collect();
        let owner_ok = segments.len() <= MAX_PATH_SEGMENTS && segments.iter().all(|s| plain(s));
        for (what, ok) in [
            ("host", plain(&host)),
            ("owner", owner_ok),
            ("repo", plain(&self.repo)),
        ] {
            if !ok {
                return Err(StoreError::Limit(format!(
                    "the {what} of a source is no plain name"
                )));
            }
        }
        Ok(format!(
            "{SOURCES_PREFIX}{host}/{}/{}",
            segments.join("+"),
            self.repo
        ))
    }
}

/// The state of a source after a run: where the issues and where the pull requests were read up to
/// (their update orders are separate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub issues: DrainState,
    pub changes: DrainState,
    /// When the run ended (an import takes the forge's time of the newest item).
    pub at_ms: u64,
}

/// The keys of the issues' state in a record, and of the pull requests'.
static ISSUE_KEYS: [u64; 3] = [3, 4, 5];
static CHANGE_KEYS: [u64; 3] = [6, 7, 8];

fn put_state(mut m: IntMapBuilder, keys: &[u64; 3], state: &DrainState) -> IntMapBuilder {
    let nat = |n: i64| u64::try_from(n).unwrap_or(0);
    if let Some(w) = state.watermark {
        m = m.put(keys[0], Value::Uint(nat(w)));
    }
    if let Some(r) = &state.resume {
        m = m.put(
            keys[1],
            Value::Array(vec![Value::Uint(nat(r.high)), Value::Uint(nat(r.cursor))]),
        );
    }
    let retry: Vec<Value> = state
        .retry
        .iter()
        .take(MAX_RETRY)
        .map(|n| Value::Uint(*n))
        .collect();
    m.put(keys[2], Value::Array(retry))
}

fn read_state(m: &mut IntMap<'_>, keys: &[u64; 3]) -> Result<DrainState, OpsError> {
    let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    let watermark = m.opt_u64(keys[0])?.map(int);
    let resume = match m.opt_array(keys[1])? {
        Some([high, cursor]) => match (high.as_uint(), cursor.as_uint()) {
            (Some(h), Some(c)) => Some(Resume {
                high: int(h),
                cursor: int(c),
            }),
            _ => return Err(resume_shape()),
        },
        Some(_) => return Err(resume_shape()),
        None => None,
    };
    let retry = match m.opt_array(keys[2])? {
        Some(list) => list
            .iter()
            .take(MAX_RETRY)
            .filter_map(Value::as_uint)
            .collect(),
        None => Vec::new(),
    };
    Ok(DrainState {
        watermark,
        resume,
        retry,
    })
}

impl SourceState {
    /// The canonical bytes of this state. A negative time is written as 0 and a retry list is cut
    /// to [`MAX_RETRY`].
    ///
    /// # Errors
    ///
    /// The codec's refusal.
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        let m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Uint(self.at_ms));
        let m = put_state(m, &ISSUE_KEYS, &self.issues);
        let m = put_state(m, &CHANGE_KEYS, &self.changes);
        Ok(encode(&m.build()?, &Limits::OBJECT)?)
    }

    /// A state from the bytes of its record.
    ///
    /// # Errors
    ///
    /// The codec's refusal or a wrong shape.
    pub fn from_bytes(bytes: &[u8]) -> Result<SourceState, OpsError> {
        let value = decode(bytes, &Limits::OBJECT)?;
        let mut m = IntMap::new(&value)?;
        let format = m.req_u64(1)?;
        if format != FORMAT {
            return Err(OpsError::Format(format));
        }
        let at_ms = m.req_u64(2)?;
        let issues = read_state(&mut m, &ISSUE_KEYS)?;
        let changes = read_state(&mut m, &CHANGE_KEYS)?;
        m.finish()?;
        Ok(SourceState {
            issues,
            changes,
            at_ms,
        })
    }
}

fn resume_shape() -> OpsError {
    OpsError::BadCode {
        what: "resume cursor",
        code: 0,
    }
}

/// What a read of the state of a source found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceRead {
    /// The newest state; `None` when this source was never drained here or by a device we merged.
    pub state: Option<SourceState>,
    /// Records of older runs.
    pub older: usize,
    pub skipped: Vec<Skipped>,
}

impl<R: ShardRepo> ShardStore<R> {
    /// Writes the state of a source at the end of a run.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a source with no ref name, or what [`ShardStore::add_records`]
    /// says.
    pub fn save_source_state(
        &mut self,
        key: &SourceKey,
        state: &SourceState,
        hasher: &dyn PackHasher,
    ) -> Result<AppendReport, StoreError> {
        let name = key.ref_name()?;
        self.add_records(&name, SOURCE_DIR, &[state.to_bytes()?], hasher)
    }

    /// The newest state of a source.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a source with no ref name, or what the repository says.
    pub fn load_source_state(
        &self,
        key: &SourceKey,
        hasher: &dyn PackHasher,
    ) -> Result<SourceRead, StoreError> {
        let name = key.ref_name()?;
        let read = self.read_records(&name, SOURCE_DIR, hasher)?;
        let mut out = SourceRead {
            skipped: read.skipped,
            ..SourceRead::default()
        };
        for (id, bytes) in read.records {
            match SourceState::from_bytes(&bytes) {
                Ok(state) => {
                    if out.state.is_some() {
                        out.older += 1;
                    }
                    // The records come ordered by id: the newest time wins, a tie goes to the later id.
                    if out
                        .state
                        .as_ref()
                        .is_none_or(|have| have.at_ms <= state.at_ms)
                    {
                        out.state = Some(state);
                    }
                }
                Err(e) => out.skipped.push(Skipped {
                    path: crate::records::record_path(SOURCE_DIR, &id),
                    code: e.code(),
                }),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "sources_test.rs"]
mod sources_test;

#[cfg(test)]
#[path = "sources_nested_test.rs"]
mod sources_nested_test;

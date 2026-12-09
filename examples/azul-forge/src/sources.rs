//! The drain state of a source: where a forge was read up to, kept in the repository.
//!
//! The ref is `refs/azlin/sources/<host>/<owner>/<repo>`; its tree is a set of immutable records
//! (see [`crate::records`]) in the folder `s/`. Each record is the state at the end of one run:
//! the watermark, the resume cursor and the items to retry ([`crate::drain::DrainState`]), and
//! the time of the run. The reader takes the newest. A second device that opens the repository
//! then continues where the first stopped; and when two devices drained, the union of their
//! records holds both and the newer one wins.
//!
//! The state is a SPEED-UP, not a truth: without it a drain reads everything again and writes
//! the same packs (the packs are deterministic, see [`crate::drain`]). So a lost or stale record
//! costs time, never correctness.
//!
//! A run writes one record when it ends, not one per page. A caller that wants to survive a crash
//! mid-run can save after each page; every save is one small file.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};

use crate::drain::{DrainState, Resume};
use crate::limits::MAX_HOST_LEN;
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
    /// The ref of this source. A `:` in the host (a port) becomes `_`; an owner or repository
    /// that is no plain ref component (letters, digits, `_`, `.`, `-`) has no ref.
    ///
    /// # Errors
    ///
    /// [`StoreError::Limit`] for a part that cannot be a ref component.
    pub fn ref_name(&self) -> Result<String, StoreError> {
        let host = self.host.to_ascii_lowercase().replace(':', "_");
        for (what, part) in [
            ("host", &host),
            ("owner", &self.owner),
            ("repo", &self.repo),
        ] {
            if !plain(part) {
                return Err(StoreError::Limit(format!(
                    "the {what} of a source is no plain name"
                )));
            }
        }
        Ok(format!(
            "{SOURCES_PREFIX}{host}/{}/{}",
            self.owner, self.repo
        ))
    }
}

/// The state of a source after a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub drain: DrainState,
    /// When the run ended (an import takes the forge's time of the newest item).
    pub at_ms: u64,
}

impl SourceState {
    /// The canonical bytes of this state. A negative time is written as 0 and the retry list is
    /// cut to [`MAX_RETRY`].
    ///
    /// # Errors
    ///
    /// The codec's refusal.
    pub fn to_bytes(&self) -> Result<Vec<u8>, OpsError> {
        let nat = |n: i64| u64::try_from(n).unwrap_or(0);
        let mut m = IntMapBuilder::new()
            .put(1, Value::Uint(FORMAT))
            .put(2, Value::Uint(self.at_ms));
        if let Some(w) = self.drain.watermark {
            m = m.put(3, Value::Uint(nat(w)));
        }
        if let Some(r) = &self.drain.resume {
            m = m.put(
                4,
                Value::Array(vec![Value::Uint(nat(r.high)), Value::Uint(nat(r.cursor))]),
            );
        }
        let retry: Vec<Value> = self
            .drain
            .retry
            .iter()
            .take(MAX_RETRY)
            .map(|n| Value::Uint(*n))
            .collect();
        m = m.put(5, Value::Array(retry));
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
        let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let watermark = m.opt_u64(3)?.map(int);
        let resume = match m.opt_array(4)? {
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
        let retry = m
            .req_array(5)?
            .iter()
            .take(MAX_RETRY)
            .filter_map(Value::as_uint)
            .collect();
        m.finish()?;
        Ok(SourceState {
            drain: DrainState {
                watermark,
                resume,
                retry,
            },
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

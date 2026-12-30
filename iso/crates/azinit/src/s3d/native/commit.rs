//! Gives bytes that are on the disks their name, and finds out what became of a try whose answer got lost.
//!
//! Packs and heads both come through here. The metadata group compares the condition and puts the object there in
//! one step, so of two devices that expect the same version one gets it, and the other hears of it.

use azlin_proto::raft::{ObjectMeta, RaftRequest, RaftResponse};
use azlin_regbase::LeaderTime;
use azlin_wire::ids::ObjectVersion;

use super::answer::Refused;
use super::mark::Mark;
use super::names::Place;
use super::store::Store;
use super::uploads::OnlyIf;
use super::verbs::Inner;
use crate::s3d::placed::BodyWritten;

/// The version of an object, and when it came to be, by the clock of the leader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub number: ObjectVersion,
    pub time: LeaderTime,
}

/// What the metadata group says to a commit. In every case but the first the upload is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Counts(Version),
    /// Something else is there than the condition says.
    NotMet,
    /// The account has no room for it.
    Full,
    /// It does not know the upload: it was ended before.
    NoUpload,
}

/// What became of a commit whose answer nobody heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Counted(Version),
    /// It did not count, and it never will.
    Never,
}

/// The version that a row has.
///
/// # Errors
/// It has the number 0, which the metadata group never gives.
pub fn version_of(number: u64, time: i64) -> Result<Version, Refused> {
    let Some(number) = ObjectVersion::new(number) else {
        log::error!(target: "azlin::native", "azlin/1: an object has the version 0");
        return Err(Refused::NotReadable);
    };
    let time = LeaderTime::from_secs(u64::try_from(time).unwrap_or(0));
    Ok(Version { number, time })
}

impl<S: Store> Inner<S> {
    /// Asks the metadata group to make `written` the object at `place`, if `only_if` holds there.
    ///
    /// # Errors
    /// [`Refused::TooFew`]: it did not count, and it never will, because nothing was logged. Every other one:
    /// nobody knows whether it counted. Whoever asks the same again hears what became of it, and
    /// [`Inner::settle`] decides it.
    pub(super) async fn commit(
        &self,
        written: &BodyWritten,
        place: &Place,
        mark: &Mark,
        only_if: &OnlyIf,
    ) -> Result<Verdict, Refused> {
        let object = ObjectMeta {
            size: written.size,
            etag: mark.to_string(),
            chunks: written.chunks.clone(),
            created_at: i64::try_from(self.store.now().as_secs()).unwrap_or(i64::MAX),
            ..ObjectMeta::default()
        };
        let (if_match, if_nothing) = match only_if {
            OnlyIf::Always => (None, false),
            OnlyIf::Nothing => (None, true),
            OnlyIf::Mark(mark) => (Some(mark.clone()), false),
        };
        let bucket = place.bucket().as_str().to_string();
        let key = place.key().to_string();
        let request = written.put_request(bucket, key, object, if_match, if_nothing);
        let said = self.store.propose(request).await;
        let said = said.map_err(|why| Refused::by_store(&why, "committing an object"))?;
        let verdict = match said {
            RaftResponse::Written {
                version,
                last_modified,
                ..
            } => return version_of(version, last_modified).map(Verdict::Counts),
            RaftResponse::PreconditionFailed => Verdict::NotMet,
            RaftResponse::QuotaExceeded => Verdict::Full,
            RaftResponse::NoSuchSession => Verdict::NoUpload,
            other @ (RaftResponse::Ok
            | RaftResponse::Deleted { .. }
            | RaftResponse::NotFound
            | RaftResponse::NoSuchUpload
            | RaftResponse::InvalidPart
            | RaftResponse::EntityTooSmall
            | RaftResponse::Restored { .. }
            | RaftResponse::Purged { .. }
            | RaftResponse::PurgedPage { .. }
            | RaftResponse::RestoredPage { .. }
            | RaftResponse::Error(_)) => {
                log::error!(target: "azlin::native", "azlin/1: the metadata group answered a commit with {other:?}");
                return Err(Refused::NotReadable);
            }
        };
        if written.session.is_none() {
            // a session ends with its commit; pieces without one have nobody else who clears them away
            self.store.forget(written).await;
        }
        Ok(verdict)
    }

    /// Ends an upload whose commit was asked for, and says whether that commit counted.
    ///
    /// The session ends first. After that the commit cannot count any more, so what stands there now is the
    /// answer for good. In the other order a commit that was still on its way could count after the look.
    ///
    /// # Errors
    /// The metadata group does not answer now. That is never [`Refused::TooFew`]: the commit before this may count.
    pub(super) async fn settle(
        &self,
        written: &BodyWritten,
        place: &Place,
        mark: &Mark,
    ) -> Result<Fate, Refused> {
        if let Some(session) = written.session {
            let end = RaftRequest::SessionAbort { session, at: 0 };
            let ended = self.store.propose(end).await;
            ended.map_err(|why| Refused::by_store(&why, "ending an upload").after_a_step())?;
        }
        let row = self.store.row(place).await;
        let row =
            row.map_err(|why| Refused::by_store(&why, "looking for an object").after_a_step())?;
        match row {
            Some(row) if row.etag == mark.to_string() => {
                version_of(row.version, row.created_at).map(Fate::Counted)
            }
            Some(_) | None => {
                if written.session.is_none() {
                    self.store.forget(written).await;
                }
                Ok(Fate::Never)
            }
        }
    }
}

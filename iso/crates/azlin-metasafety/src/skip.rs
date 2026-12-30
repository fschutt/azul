//! The operator's word that one entry is passed over (planning/architecture.md section 2.4: "a committed entry that cannot be applied is
//! passed over by a signed skip (`azctl meta skip <index>`, the map key, Touch ID)").
//!
//! A server that is stuck applies no later entry, so the word cannot come through the log: AzCtl sends it to every server, and each one
//! checks it and keeps it on its disk until it has come to the entry. It names the entry by its number and by its hash. So it never skips
//! another entry that stands at the same number after a restore.
//!
//! That a skip was used is part of the state: the server writes it in the same transaction as the number of the last entry
//! ([`crate::guard::PassOver`]). A server that gets a snapshot later has it with it, and two servers of which one skipped and the other
//! did not have different states.

use azlin_proto::placement::names::{ClusterName, MapKeyId};
use azlin_proto::placement::sign::{MapTrust, RestoreSigRefusal};
use azlin_regbase::{DayStart, LeaderTime, LogIndex, MetaGroupId};

use crate::entry::EntryHash;
use crate::text::{hex, unhex, Lines, NotOurs};

/// The most skips that wait at a server. A group that needs more has a fault that skipping does not fix.
pub const MAX_SKIPS: usize = 16;

const HEAD: &str = "azlin-meta-skip 1";
const HEAD_SIGNED: &str = "azlin-signed-skip 1";
const MAX_RECORD: usize = 512;
/// A signature of suite 3 has about 4,700 bytes, and stands here in hexadecimal digits.
const MAX_SIGNED: usize = 32 * 1024;

/// Which group of which cluster this server belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipPlace {
    pub cluster: ClusterName,
    pub group: MetaGroupId,
}

/// What the operator signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipRecord {
    pub place: SkipPlace,
    pub index: LogIndex,
    pub entry: EntryHash,
    /// The day of the signature, for the operator's own list. No rule asks it.
    pub day: DayStart,
}

/// The bytes are no skip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is no skip of an entry")]
pub struct NotASkip;

impl From<NotOurs> for NotASkip {
    fn from(_: NotOurs) -> NotASkip {
        NotASkip
    }
}

impl SkipRecord {
    /// The text that the map key signs. Each skip has one text.
    ///
    /// Caller: `azctl meta skip`, before it asks for the fingerprint.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        format!(
            "{HEAD}\ncluster {}\ngroup {}\nindex {}\nentry {}\nday {}\n",
            self.place.cluster,
            self.place.group,
            self.index,
            self.entry,
            self.day.start().as_secs()
        )
        .into_bytes()
    }

    /// # Errors
    /// Any text that [`SkipRecord::to_bytes`] does not write.
    pub fn from_bytes(bytes: &[u8]) -> Result<SkipRecord, NotASkip> {
        let mut lines = Lines::of(bytes, HEAD, MAX_RECORD)?;
        let cluster = ClusterName::parse(lines.value("cluster")?).map_err(|_| NotASkip)?;
        let group = u16::try_from(lines.number("group")?).map_err(|_| NotASkip)?;
        let index = LogIndex::new(lines.number("index")?);
        let entry = EntryHash::parse(lines.value("entry")?).ok_or(NotASkip)?;
        let day = DayStart::from_start(LeaderTime::from_secs(lines.number("day")?));
        lines.end()?;
        Ok(SkipRecord {
            place: SkipPlace {
                cluster,
                group: MetaGroupId::new(group),
            },
            index,
            entry,
            day: day.ok_or(NotASkip)?,
        })
    }
}

/// A skip as AzCtl sends it. Nothing in it is believed before [`verify_skip`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedSkip {
    /// [`SkipRecord::to_bytes`].
    pub record: Vec<u8>,
    /// The name of the map key that signed.
    pub key: MapKeyId,
    /// `MapKey::sign_skip` over `record`.
    pub signature: Vec<u8>,
}

impl SignedSkip {
    /// The one form for the wire between AzCtl and a server and for the disk.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        format!(
            "{HEAD_SIGNED}\nrecord {}\nkey {}\nsignature {}\n",
            hex(&self.record),
            self.key,
            hex(&self.signature)
        )
        .into_bytes()
    }

    /// # Errors
    /// Any other bytes, or more than a skip can have.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignedSkip, NotASkip> {
        let mut lines = Lines::of(bytes, HEAD_SIGNED, MAX_SIGNED)?;
        let record = unhex(lines.value("record")?).ok_or(NotASkip)?;
        let key = MapKeyId::parse(lines.value("key")?).map_err(|_| NotASkip)?;
        let signature = unhex(lines.value("signature")?).ok_or(NotASkip)?;
        lines.end()?;
        Ok(SignedSkip {
            record,
            key,
            signature,
        })
    }
}

/// Why a skip is not taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SkipError {
    #[error(transparent)]
    NotASkip(#[from] NotASkip),
    #[error("the skip is for group {} of cluster {}", .0.group, .0.cluster)]
    OtherPlace(SkipPlace),
    #[error(transparent)]
    Signature(#[from] RestoreSigRefusal),
    #[error("another skip for entry {0} waits here already")]
    AnotherForThisIndex(LogIndex),
    #[error("{MAX_SKIPS} skips wait here already")]
    TooMany,
    #[error(transparent)]
    Store(#[from] SkipFault),
}

/// A skip whose signature holds, for this group. Only [`verify_skip`] makes one.
#[derive(Debug)]
pub struct VerifiedSkip {
    record: SkipRecord,
}

azlin_proto::witness!(VerifiedSkip);

impl VerifiedSkip {
    #[must_use]
    pub const fn record(&self) -> &SkipRecord {
        &self.record
    }
}

/// Whether a map key that the root allows to sign skips signed this one, for this group. `now` is the server's own checked clock: the
/// time of the log stands still in a group that is stuck.
///
/// # Errors
/// Why it does not count.
///
/// Caller: [`crate::guard::Guard`].
pub fn verify_skip(
    signed: &SignedSkip,
    here: &SkipPlace,
    trust: &MapTrust,
    now: LeaderTime,
) -> Result<VerifiedSkip, SkipError> {
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    trust.check_skip(&signed.key, &signed.record, &signed.signature, now)?;
    let record = SkipRecord::from_bytes(&signed.record)?;
    if record.place != *here {
        return Err(SkipError::OtherPlace(record.place));
    }
    Ok(VerifiedSkip { record })
}

/// A skip that waits at this server, and when the server took it. The key was good at that moment; that it was replaced since then does
/// not take the skip back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub signed: SignedSkip,
    pub taken: LeaderTime,
}

/// The skips could not be read or written, with the words of the system.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the skips that wait here: {0}")]
pub struct SkipFault(pub String);

/// The place of the skips that wait. A write counts only when it is on the disk.
pub trait SkipStore {
    /// # Errors
    /// They cannot be read. That is never "there is none": the server would apply an entry that the others passed over.
    fn load(&mut self) -> Result<Vec<Waiting>, SkipFault>;

    /// Puts this list in the place of the old one, all of it or none of it.
    ///
    /// # Errors
    /// The new list is not on the disk.
    fn store(&mut self, waiting: &[Waiting]) -> Result<(), SkipFault>;
}

#[cfg(test)]
#[path = "skip_test.rs"]
mod tests;

//! What time it is, by a signature and not by the clock of the computer.
//!
//! The battery of a laptop was empty, and it thinks that it is Tuesday. It is Thursday. A server shows it a head from Tuesday, and by the
//! laptop's own clock that one is new. So this device sends 32 random bytes with a `ping`, and the metadata group signs the time together
//! with them ([`azlin_chain::TimeAnswer`]). From then on the device counts with the clock that only runs forward. After twelve hours, and
//! after it slept, it asks again.
//!
//! Without a signed time nobody says "there is nothing new" and nobody says "the server lies". It is not known then.

use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_chain::{TimeAnswer, TimeQuestion, TimeRefusal};
use azlin_seams::{Span, Stamp};
use azlin_wire::values::Told;
use bytes::Bytes;

use crate::{
    client::{Client, Unanswered},
    disk::Name,
    fault::NotDone,
    group::{GroupKey, NoGroupKey},
    nodes::Whom,
    signs::ping,
    turns::held,
};

/// So long a signed time is counted on.
const LASTS: Duration = Duration::from_secs(12 * 60 * 60);

/// When the two clocks of the computer differ by more than this since the signed time, it has slept: some systems stop the clock that only
/// runs forward meanwhile. Or somebody has set the other one. Both are a reason to ask again.
const SLEPT: Duration = Duration::from_secs(60);

/// How far the clock on the wall may be off before a person is told.
const OFF_FROM: Span = Span::minutes(5);

/// The two clocks of this computer, read at one moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading {
    forward: Instant,
    wall: SystemTime,
}

impl Reading {
    pub(crate) fn now() -> Reading {
        Reading {
            forward: Instant::now(),
            wall: SystemTime::now(),
        }
    }
}

/// The clock of the computer against the signed time. Nothing is decided by it: everything goes on, and the person may want to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputerClock {
    /// It is right, up to five minutes.
    Right,
    Behind(Span),
    Ahead(Span),
}

#[derive(Clone, Copy, Debug)]
struct Set {
    /// The time that was signed.
    time: Stamp,
    /// When the answer was here. It was signed before that, so what is counted from here on is at most as late as the answer was.
    at: Reading,
}

#[derive(Debug)]
struct Known {
    set: Option<Set>,
    /// The latest time that this device has seen signed, also before the last start. No earlier one counts after it.
    latest: Option<Stamp>,
}

/// The time of the storage on this device.
#[derive(Debug)]
pub(crate) struct Clock(Mutex<Known>);

impl Clock {
    /// `latest` is what the device wrote down before.
    pub(crate) const fn new(latest: Option<Stamp>) -> Clock {
        Clock(Mutex::new(Known { set: None, latest }))
    }

    /// The latest signed time, for the check of the next answer.
    pub(crate) fn latest(&self) -> Option<Stamp> {
        held(&self.0).latest
    }

    /// Takes a time that was checked ([`azlin_chain::TimeAnswer::check`]).
    pub(crate) fn set(&self, time: Stamp, at: Reading) {
        let mut known = held(&self.0);
        // Two answers can come in the other order than they were signed.
        if known.latest.is_some_and(|latest| latest > time) {
            return;
        }
        known.latest = Some(time);
        known.set = Some(Set { time, at });
    }

    /// The time at this reading. `None`: it is not known, and somebody has to ask.
    pub(crate) fn at(&self, now: Reading) -> Option<Stamp> {
        let set = held(&self.0).set?;
        let passed = now.forward.checked_duration_since(set.at.forward)?;
        let on_the_wall = now.wall.duration_since(set.at.wall).ok()?;
        if passed > LASTS || on_the_wall.abs_diff(passed) > SLEPT {
            return None;
        }
        set.time.checked_add(Span::secs(passed.as_secs()))
    }

    /// How the clock on the wall stands to the signed time.
    pub(crate) fn of_the_computer(&self) -> Option<ComputerClock> {
        let set = held(&self.0).set?;
        // A clock before 1970 has never been set.
        let since = set.at.wall.duration_since(UNIX_EPOCH);
        let wall = Stamp::from_secs(since.map_or(0, |since| since.as_secs()));
        let behind = set.time.elapsed_since(wall).unwrap_or(Span::ZERO);
        let ahead = wall.elapsed_since(set.time).unwrap_or(Span::ZERO);
        Some(if behind > OFF_FROM {
            ComputerClock::Behind(behind)
        } else if ahead > OFF_FROM {
            ComputerClock::Ahead(ahead)
        } else {
            ComputerClock::Right
        })
    }
}

/// Why the time is not known, although a server has answered. It is no sign that something is wrong with the storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoTime {
    /// The answer came without it: the metadata group cannot sign now, or the client speaks for nobody.
    #[error("the storage says no signed time now")]
    NotSigned,
    #[error(transparent)]
    NoKey(#[from] NoGroupKey),
    /// The group signs with another key than the one in the credential of this device. A new credential has it.
    #[error("the storage signs with a new key, and this device needs a new credential")]
    OtherKey,
    #[error(transparent)]
    Refused(#[from] TimeRefusal),
}

impl Client {
    /// The time by a signature of the metadata group. `None`: nobody has asked for it in the last twelve hours, or the computer slept
    /// since then.
    #[must_use]
    pub fn known_time(&self) -> Option<Stamp> {
        self.clock.at(Reading::now())
    }

    /// Whether the clock of this computer is right, as far as a signed time says so. An app may show it: "the clock of this computer is 2
    /// days behind". Nothing in here goes by that clock.
    #[must_use]
    pub fn computer_clock(&self) -> Option<ComputerClock> {
        self.clock.of_the_computer()
    }

    /// The key of the metadata group, for a thread that may take its time: the signature of a certificate is checked.
    pub(crate) fn group_key(
        &self,
    ) -> impl FnOnce() -> Result<GroupKey, NoGroupKey> + Send + 'static {
        let (groups, credential) = (self.chart.groups(), self.pool.credential());
        move || {
            let groups = groups.ok_or(NoGroupKey::NoMap)?;
            let credential = credential.ok_or(NoGroupKey::NoCredential)?;
            let credential = azlin_creds::Credential::decode(credential.as_bytes());
            let credential = credential.map_err(|_| NoGroupKey::NoCredential)?;
            groups.certified(credential.certificate())
        }
    }

    /// The time by a signature of the metadata group: the one that this device knows, or that of a new answer.
    ///
    /// # Errors
    ///
    /// The storage could not be asked. That its answer has no time that counts is no error of the question, and stands inside.
    pub async fn time(&self) -> Result<Result<Stamp, NoTime>, NotDone> {
        self.until_stopped(Box::pin(async {
            match self.known_time() {
                Some(time) => Ok(Ok(time)),
                None => Box::pin(self.asked_time()).await,
            }
        }))
        .await
    }

    /// Asks for the time.
    pub(crate) async fn asked_time(&self) -> Result<Result<Stamp, NoTime>, NotDone> {
        let ping = ping()?;
        let make = |_| Ok(ping.clone());
        let answer = self.ask(make, Bytes::new(), 0, Whom::Anybody).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        let at = Reading::now();
        match answer.said.to_check().time {
            Told::Known(time) => self.believe_time(ping.nonce, time, at).await,
            Told::NotThere | Told::NotKnown(_) | Told::SignedByAnother => {
                Ok(Err(NoTime::NotSigned))
            }
        }
    }

    /// Checks the answer to a question that this device has drawn, and counts from its time on. `at` is when the answer was here.
    async fn believe_time(
        &self,
        question: TimeQuestion,
        answer: TimeAnswer,
        at: Reading,
    ) -> Result<Result<Stamp, NoTime>, NotDone> {
        let (key, latest) = (self.group_key(), self.clock.latest());
        let checking = self.tasks.blocking(move || {
            let key = key()?;
            if !key.is_named_by(&answer.time) {
                return Err(NoTime::OtherKey);
            }
            Ok(answer.check(&question, latest, &key)?)
        });
        let time = match checking.await.map_err(|_| NotDone::Stopped)? {
            Ok(time) => time,
            Err(why) => return Ok(Err(why)),
        };
        // First on the disk: a time that counted before a restart counts after it.
        self.on_disk(move |folder| folder.write(Name::Time, &time.as_secs().to_be_bytes()))
            .await?
            .map_err(NotDone::Disk)?;
        self.clock.set(time, at);
        Ok(Ok(time))
    }
}

/// The time that this device wrote down. `None`: the bytes are none of ours.
pub(crate) fn from_kept(bytes: &[u8]) -> Option<Stamp> {
    let seconds = <[u8; 8]>::try_from(bytes).ok()?;
    Some(Stamp::from_secs(u64::from_be_bytes(seconds)))
}

#[cfg(test)]
#[path = "clock_test.rs"]
mod tests;

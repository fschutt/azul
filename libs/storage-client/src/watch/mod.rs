//! A program follows what changes in the spaces of this device, for days, and also over a night in which the device slept.
//!
//! [`Changes`] opens the line to a server and goes on where the last one broke. Here lies what a program would otherwise write
//! itself around it, and where it would lose something:
//!
//! - **The place is on the disk only after the program has taken a change.** Example: the program hears that a space has head 7,
//!   and the computer loses its power before the files are written. After the start the program hears of head 7 again.
//! - **What was not taken comes again.** A program that could not write a file and asks for the next change gets the same one, so
//!   no later one can go over it.
//! - **No server is there:** the next try comes after a second, then after two, and at last once in a minute.
//! - **"Read everything again"** ([`Heard::ReadAgain`]) and **"you were taken out"** ([`Heard::TakenOut`]) are answers of their
//!   own, so that no program takes them for "no change" or for "no network".
//!
//! Two pieces of news are about sealed keys. Both name an account or a space ([`KeysAt`](azlin_wire::verbs::KeysAt)) and neither a key nor a person:
//!
//! | news | what the program does |
//! |---|---|
//! | [`News::KeyArrived`]: a key has come for this person | it asks for its keys there, and opens and checks them as always |
//! | [`News::KeyAwaited`]: somebody waits for a key that this person may give | it waits for [`wait_first`](crate::new_keys::wait_first), and then calls [`keep_groups`](crate::new_keys::keep_groups) for an account or [`keep_space`](crate::new_keys::keep_space) for a space |
//!
//! They are hints, and a server leaves one out when it cannot keep up. So a program goes on asking by itself, once a day.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use azlin_client::{Client, Heard, NotDone};
//! # use azlin_seams::{AccountId, SpaceId};
//! # use azlin_wire::verbs::{Level, News};
//! # async fn read(_: Option<&News>) {}
//! # async fn example(client: Arc<Client>, account: AccountId, spaces: Vec<(SpaceId, Level)>) -> Result<(), NotDone> {
//! let mut following = client.follow(account, spaces).await?;
//! loop {
//!     match following.next().await {
//!         Heard::ReadAgain => read(None).await,
//!         Heard::News(news) => read(Some(&news)).await,
//!         Heard::StandsStill(why) => println!("{why}"),
//!         Heard::TakenOut(who) => {
//!             println!("{who}");
//!             return Ok(());
//!         }
//!         Heard::Stopped => return Ok(()),
//!     }
//!     following.taken().await?;
//! }
//! # }
//! ```

use std::{collections::BTreeMap, fmt, sync::Arc, time::Duration};

use azlin_known::Read;
use azlin_seams::{AccountId, SpaceId};
use azlin_wire::{
    claimed::Claimed,
    ids::HeadNumber,
    refuse::{Refusal, Revoked, WhatRevoked},
    verbs::{Level, News},
};
use azul_crypto::{rng::OsRng, Rng};
use tokio::time::Instant;

use crate::{
    changes::{Changes, Differing, Places, Reads, Told},
    client::Client,
    disk::Name,
    fault::{NoLink, NotDone},
};

/// The first wait after a try that brought nothing. Each further one is twice as long, up to [`LONGEST`].
const SHORTEST: Duration = Duration::from_secs(1);
/// A device whose network comes back waits no longer than this, also when the program does not say that it is back.
const LONGEST: Duration = Duration::from_secs(60);

/// What a program hears.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Heard {
    /// Nobody can say what happened before this moment: the first time on this device, or after a long time without a line. The
    /// program compares its spaces ([`Following::differing`]), or reads the head and the lists of each one, and then says
    /// [`Following::taken`].
    ReadAgain,
    /// Something has changed. It says where and never what: the program reads the head, the log or the list itself and checks it,
    /// and then says [`Following::taken`].
    News(News),
    /// The servers take no line until the program or a person has done something, for example renewed the credential or installed an
    /// update. The program shows the reason. The next [`Following::next`] tries it again, after a wait.
    StandsStill(NotDone),
    /// This device or its person was taken out, or the account is closed. No server is asked again.
    ///
    /// It is the word of a server, and a server alone could say it about anybody. So the program shows it and stops, and it
    /// deletes nothing because of it: what happens to the files stands in the signed entry of the team log.
    TakenOut(Out),
    /// The client was stopped.
    Stopped,
}

/// Who was taken out, as a server says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Device,
    Person,
    Account,
    /// A right has ended, and the server does not say whose.
    NotSaid,
}

impl fmt::Display for Out {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Out::Device => "the storage says that this device was taken out of the account",
            Out::Person => "the storage says that this person is no longer in the account",
            Out::Account => "the storage says that the account is closed",
            Out::NotSaid => "the storage says that this device has no right there any more",
        })
    }
}

/// What follows a line that no server took.
#[derive(Clone, Debug, PartialEq, Eq)]
enum After {
    /// It may be otherwise in a moment.
    Again,
    StandsStill(NotDone),
    TakenOut(Out),
    Stopped,
}

/// What changes, for one program, until it drops this. See [`Client::follow`].
pub struct Following {
    client: Arc<Client>,
    account: AccountId,
    changes: Changes,
    /// What the program has heard and not taken.
    given: Option<Told>,
    /// What lies on the disk.
    kept: Option<Vec<u8>>,
    waits: Waits,
    out: Option<Out>,
}

impl Client {
    /// Follows what changes in these spaces, from the place up to which the program has taken it on this device. The account is the
    /// one of [`Client::sign_in`]: another one has a place of its own, so nobody goes on where somebody else was.
    ///
    /// No server is asked before the first [`Following::next`]. A program has one of these for all its spaces and hands on what it
    /// hears: a server takes at most eight of a device, and two of them would write the same place.
    ///
    /// # Errors
    ///
    /// The client was stopped.
    pub async fn follow(
        self: &Arc<Client>,
        account: AccountId,
        spaces: impl IntoIterator<Item = (SpaceId, Level)>,
    ) -> Result<Following, NotDone> {
        let kept = self.on_disk(move |folder| folder.read(Name::Told(account)));
        let places = match kept.await? {
            Read::Known(bytes) => Places::from_bytes(&bytes).unwrap_or_default(),
            // Both begin without a place, and then the program first hears `ReadAgain`. A file that cannot be read costs time
            // that way and no change. When the disk does not work, `taken` says so.
            Read::NotThere | Read::NotKnown(_) => Places::default(),
        };
        Ok(Following {
            client: Arc::clone(self),
            account,
            changes: self.changes(places, spaces),
            given: None,
            kept: None,
            waits: Waits::none(),
            out: None,
        })
    }
}

impl Following {
    /// Waits for the next change, for as long as it takes. While no server is there it goes on trying. A program may stop waiting at
    /// any time and call it again: no change is lost by that.
    pub async fn next(&mut self) -> Heard {
        if let Some(out) = self.out {
            return Heard::TakenOut(out);
        }
        loop {
            self.waits.over().await;
            if let Some(told) = &self.given {
                self.waits.longer(&mut OsRng);
                return heard(told.clone());
            }
            let why = match self.changes.next().await {
                Ok(told) => {
                    self.waits = Waits::none();
                    self.given = Some(told.clone());
                    return heard(told);
                }
                Err(why) => why,
            };
            self.waits.longer(&mut OsRng);
            match after(why) {
                After::Again => {}
                After::StandsStill(why) => return Heard::StandsStill(why),
                After::TakenOut(out) => {
                    self.out = Some(out);
                    return Heard::TakenOut(out);
                }
                After::Stopped => return Heard::Stopped,
            }
        }
    }

    /// The program has worked off what it heard last, and what came of it is on the disk. Only now the place moves.
    ///
    /// # Errors
    ///
    /// The place could not be written. The program goes on: after its next start it hears some changes a second time.
    pub async fn taken(&mut self) -> Result<(), NotDone> {
        if self.given.take().is_none() {
            return Ok(());
        }
        self.waits = Waits::none();
        self.changes.done();
        let bytes = self.changes.places().to_bytes()?;
        if self.kept.as_ref() == Some(&bytes) {
            return Ok(());
        }
        let (name, copy) = (Name::Told(self.account), bytes.clone());
        let written = self
            .client
            .on_disk(move |folder| folder.write(name, &copy))
            .await?;
        written?;
        self.kept = Some(bytes);
        Ok(())
    }

    /// From now on the program hears so much of this space, for example everything at once while a person looks at it.
    pub fn wants(&mut self, space: SpaceId, level: Level) -> Reads {
        self.changes.wants(space, level)
    }

    /// After [`Heard::ReadAgain`]: which spaces are not the same here and in the storage. `heads` has every space that this device
    /// knows, with the number of the head that it has read last.
    ///
    /// # Errors
    ///
    /// The line broke. The program goes on with [`Following::next`] and hears `ReadAgain` once more, on a new line.
    pub async fn differing(
        &mut self,
        heads: &BTreeMap<SpaceId, Option<HeadNumber>>,
    ) -> Result<Differing, NotDone> {
        let differing = self.changes.differing(heads).await;
        if differing.is_err() {
            // Without this the program would hear the old one again, and there would be no line on which it could compare.
            self.given = None;
        }
        differing
    }

    /// The network of this device is back, or a person wants to see the newest state now: the next try does not wait.
    pub fn at_once(&mut self) {
        self.waits = Waits::none();
    }
}

fn heard(told: Told) -> Heard {
    match told {
        Told::FromNow => Heard::ReadAgain,
        Told::News(news) => Heard::News(news),
    }
}

fn after(why: NotDone) -> After {
    let refusal = match &why {
        NotDone::Stopped => return After::Stopped,
        NotDone::NoRightAnyMore => return After::TakenOut(Out::NotSaid),
        // The server closed the connection with this status, and its answer that says why got lost. The next try brings it.
        NotDone::NoNode(NoLink::TurnedAway(_)) => return After::Again,
        NotDone::Refused(refusal) | NotDone::NoNode(NoLink::Refused(refusal)) => Some(refusal),
        NotDone::NoNode(_)
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Disk(_) => None,
    };
    match refusal.and_then(taken_out) {
        Some(out) => After::TakenOut(out),
        None if why.is_final() => After::StandsStill(why),
        None => After::Again,
    }
}

/// Who is out, when the refusal says that.
fn taken_out(refusal: &Claimed<Refusal>) -> Option<Out> {
    let Refusal::Revoked(Revoked { what, .. }) = refusal.to_ask_next() else {
        return None;
    };
    Some(match what {
        WhatRevoked::Device => Out::Device,
        WhatRevoked::Member => Out::Person,
        WhatRevoked::Account => Out::Account,
    })
}

/// How long the next try waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waits {
    /// How many tries in a row brought nothing.
    tries: u32,
    until: Option<Instant>,
}

impl Waits {
    const fn none() -> Waits {
        Waits {
            tries: 0,
            until: None,
        }
    }

    /// Waits what is left. Whoever gives it up in the middle and comes back waits for the rest only.
    async fn over(&self) {
        if let Some(until) = self.until {
            tokio::time::sleep_until(until).await;
        }
    }

    fn longer(&mut self, rng: &mut dyn Rng) {
        self.until = Some(Instant::now() + pause(self.tries, rng));
        self.tries = self.tries.saturating_add(1);
    }
}

/// The wait after so many tries before this one. Half of it is by chance: when a server starts again, all its devices would come in
/// the same moment otherwise.
fn pause(tries: u32, rng: &mut dyn Rng) -> Duration {
    let whole = SHORTEST.saturating_mul(1 << tries.min(16)).min(LONGEST);
    let mut byte = [u8::MAX];
    // drop: without randomness the wait is the whole one
    let _ = rng.fill(&mut byte);
    whole / 2 + (whole / 2).mul_f64(f64::from(byte[0]) / 255.0)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;

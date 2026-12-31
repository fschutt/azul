//! One round of work for the keys of an account. Every program that has an account open for longer makes it: [`ThisDevice::key_round`].
//!
//! Example: Anna presses "Remove" beside a laptop that was stolen. The servers refuse the laptop from this moment on, and the same order gives her
//! a new key of her own. The keys of her groups and of her four spaces are still those of yesterday, and the laptop has them. So AzDrive makes a
//! round at once: the groups first, then one space after the other. Without it a server that somebody has broken into could give the thief the
//! contract that Anna saves next week, and he could open it.
//!
//! A round is made
//!
//! | when | why |
//! |---|---|
//! | at once, when this program has taken somebody out | this computer knows it first |
//! | soon after the account was opened, and then every ten to twenty minutes ([`KeyClock`]) | somebody was taken out on another computer, somebody new waits for a key, or the round before did not go through |
//!
//! What is due stands in the signed lists and never in a program. When AzDrive is closed in the middle of a round, the next one begins where it
//! has ended, here or on another computer.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use azlin_client::{
    new_keys::{wait_first, WAIT_MOST},
    NotDone,
};
use azlin_seams::{Entropy, SpaceId};
use azul_storage::DriveError;

use super::{
    fault::Fault,
    keep::{KeysNow, SpaceKeyNow},
    own_spaces::OutOfSpace,
    this_device::{HowNew, ThisDevice},
};

/// How the keys stand after a round.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use = "a person has to hear of a key that is still due"]
pub struct KeyRound {
    /// The keys of the person, of the groups and of the names. When they cannot be looked at, `spaces` can be empty: nobody looked there.
    pub account: Result<KeysNow, Fault>,
    /// The spaces of the person. One that somebody has taken her out of is not in it.
    pub spaces: BTreeMap<SpaceId, Result<SpaceKeyNow, Fault>>,
    /// This program has taken somebody out, and these spaces went through since. `None`: all of them did, or nobody was taken out here.
    went_through: Option<BTreeSet<SpaceId>>,
}

/// Why a program makes a round now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyNow {
    /// The [`KeyClock`] says so.
    Clock,
    /// This program has just taken somebody out, so keys are due.
    TookOut,
}

/// What a person has to hear about the keys. The most important thing, when there are several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysLeft<'a> {
    /// Whoever was taken out has no key of today.
    Nothing,
    /// A server showed something that cannot be right. She hears it each time.
    Alarm(&'a Fault),
    /// As [`KeysNow::NobodyHasHerKey`]: only she can help, with her paper or two cards.
    HerKey,
    /// Something could not be done. The next round tries it again.
    Failed(&'a Fault),
    /// The storage gave no answer. The next round tries it again. Whether a key is due, nobody can say, unless this program has just taken somebody
    /// out.
    NoAnswer(&'a Fault),
    /// The servers sign no time now, so no key is made ([`KeysNow::NoSignedTime`]).
    NoSignedTime,
    /// A computer of a manager of this space makes the next key ([`SpaceKeyNow::OthersHaveIt`]).
    AManager,
}

impl KeyRound {
    /// The answers of one round.
    pub const fn of(
        account: Result<KeysNow, Fault>,
        spaces: BTreeMap<SpaceId, Result<SpaceKeyNow, Fault>>,
    ) -> KeyRound {
        KeyRound {
            account,
            spaces,
            went_through: None,
        }
    }

    /// What the person has to hear beside the files of `space`. A fault anywhere in the account is said beside each of its spaces: she may have no
    /// window open for the one with the fault.
    #[must_use]
    pub fn left(&self, space: SpaceId) -> KeysLeft<'_> {
        if let Some(alarm) = self.faults().find(|why| why.is_alarm()) {
            return KeysLeft::Alarm(alarm);
        }
        if self.account == Ok(KeysNow::NobodyHasHerKey) {
            return KeysLeft::HerKey;
        }
        if let Some(why) = self.faults().find(|why| !passes(why)) {
            return KeysLeft::Failed(why);
        }
        if let Some(why) = self.faults().next() {
            return KeysLeft::NoAnswer(why);
        }
        let no_time = |now: &Result<SpaceKeyNow, Fault>| *now == Ok(SpaceKeyNow::NoSignedTime);
        if self.account == Ok(KeysNow::NoSignedTime) || self.spaces.values().any(no_time) {
            return KeysLeft::NoSignedTime;
        }
        match self.spaces.get(&space) {
            Some(Ok(SpaceKeyNow::OthersHaveIt)) => KeysLeft::AManager,
            Some(
                Ok(SpaceKeyNow::Good | SpaceKeyNow::NoSignedTime | SpaceKeyNow::OfAnotherAccount)
                | Err(_),
            )
            | None => KeysLeft::Nothing,
        }
    }

    fn faults(&self) -> impl Iterator<Item = &Fault> {
        let of_spaces = self.spaces.values().filter_map(|now| now.as_ref().err());
        self.account.as_ref().err().into_iter().chain(of_spaces)
    }

    /// What holds after this round: itself, or `before` when the storage gave no answer. Example: her laptop was offline for an hour. Nobody has
    /// taken anybody out, so there is nothing to say. When she has pressed "Remove" at the beginning of that hour, this program knows that keys are
    /// due, says it, and goes on saying it.
    ///
    /// The same goes for a space that the servers refuse her, while no signed entry shows that she is out of it. As a rule she is, since a time when
    /// this program did not run, and its files say that they do not open. But when she has pressed "Remove", a server that somebody has broken into
    /// may refuse her "Plans", so that the stolen laptop keeps the key. She hears that until a round has gone through for "Plans".
    pub fn since(mut self, before: Option<KeyRound>, why: WhyNow) -> KeyRound {
        let mut went_through = match why {
            WhyNow::TookOut => Some(BTreeSet::new()),
            WhyNow::Clock => before
                .as_ref()
                .and_then(|before| before.went_through.clone()),
        };
        if let Some(went) = &mut went_through {
            let good = self.spaces.iter().filter(|(_, now)| went_well(now));
            went.extend(good.map(|(space, _)| *space));
        }
        self.spaces.retain(|space, now| {
            let waits_for_it = |went: &BTreeSet<SpaceId>| !went.contains(space);
            !is_refused(now) || went_through.as_ref().is_some_and(waits_for_it)
        });
        if self.account == Ok(KeysNow::Good) && self.spaces.values().all(went_well) {
            went_through = None;
        }
        let heard_nothing = self.account != Ok(KeysNow::NobodyHasHerKey)
            && self.faults().next().is_some()
            && self.faults().all(passes);
        let holds = match (why, before) {
            (WhyNow::Clock, Some(before)) if heard_nothing => before,
            (WhyNow::Clock, None) if heard_nothing => {
                KeyRound::of(Ok(KeysNow::Good), BTreeMap::new())
            }
            (WhyNow::Clock | WhyNow::TookOut, Some(_) | None) => self,
        };
        KeyRound {
            went_through,
            ..holds
        }
    }

    /// Whether the next round comes sooner than usual.
    fn is_done(&self) -> bool {
        // The servers do not think better of a refusal in the next five minutes.
        let good = |now| went_well(now) || is_refused(now);
        match self.account {
            Ok(KeysNow::Good) => self.spaces.values().all(good),
            // It waits for a person.
            Ok(KeysNow::NobodyHasHerKey) => true,
            Ok(KeysNow::NoSignedTime) | Err(_) => false,
        }
    }
}

/// Whether the servers have said no, and will say it again.
fn is_refusal(why: &NotDone) -> bool {
    matches!(why, NotDone::Refused(_)) && why.is_final()
}

/// Whether nothing is left for this computer to do in a space.
fn went_well(now: &Result<SpaceKeyNow, Fault>) -> bool {
    match now {
        Ok(SpaceKeyNow::Good | SpaceKeyNow::OthersHaveIt | SpaceKeyNow::OfAnotherAccount) => true,
        Ok(SpaceKeyNow::NoSignedTime) | Err(_) => false,
    }
}

fn is_refused(now: &Result<SpaceKeyNow, Fault>) -> bool {
    matches!(now, Err(Fault::NoAnswer(why)) if is_refusal(why))
}

/// Whether it is over by itself, for example when this computer is online again. A person can do nothing about it.
fn passes(why: &Fault) -> bool {
    match why {
        Fault::NoAnswer(why) => !why.is_final(),
        Fault::Drive(DriveError::Transport(_) | DriveError::Cancelled)
        | Fault::Busy
        | Fault::TooManyTries
        | Fault::NoTime(_) => true,
        Fault::BadList { why, .. } => !why.is_alarm(),
        Fault::Drive(_)
        | Fault::NoAccount
        | Fault::HalfOpened
        | Fault::HasAccount
        | Fault::InUse
        | Fault::SignedOut(_)
        | Fault::Waits { .. }
        | Fault::NoCredential(_)
        | Fault::BadCredential(_)
        | Fault::NoPersonKey(_)
        | Fault::NotOpened(_)
        | Fault::OtherKind { .. }
        | Fault::NoRestore(_)
        | Fault::Passkey(_)
        | Fault::NoOrder(_)
        | Fault::NoHelp(_)
        | Fault::NoGroup(_)
        | Fault::NotLetIn(_)
        | Fault::NotTakenOut(_)
        | Fault::NoSpace(_)
        | Fault::NoSpaceKnown
        | Fault::Paper(_)
        | Fault::Invitation(_)
        | Fault::NoNewKey(_)
        | Fault::NoKeys(_)
        | Fault::CodeTooOld
        | Fault::OtherAccount
        | Fault::BadNote(_)
        | Fault::NotConfirmed
        | Fault::PlainSecrets(_)
        | Fault::Keychain(_)
        | Fault::Computer(_) => false,
    }
}

/// Whether every space would get the same answer as the account.
fn goes_for_all(account: &Result<KeysNow, Fault>) -> bool {
    match account {
        // Nobody makes a key without a signed time. Without her own key this person opens none of the others.
        Ok(KeysNow::NoSignedTime | KeysNow::NobodyHasHerKey)
        | Err(Fault::SignedOut(_) | Fault::NoCredential(_)) => true,
        Err(Fault::NoAnswer(why)) => !why.is_final(),
        // An error can be about the key of one group, for example. The spaces can still go well.
        Ok(KeysNow::Good) | Err(_) => false,
    }
}

impl ThisDevice {
    /// Does everything that is due for the keys: those of the account ([`ThisDevice::keep_keys`]), then those of each space of the person
    /// ([`ThisDevice::keep_keys_of`]), also of the spaces that no window shows. It waits for the network, for a minute or longer in a large
    /// account.
    ///
    /// `device_name` stands in the names of conflict copies, as for [`ThisDevice::drive`].
    ///
    /// A round that could not do something says so. It is made again by the [`KeyClock`], and the person hears what [`KeyRound::left`] says.
    pub fn key_round(&self, device_name: &str) -> KeyRound {
        let mut account = self.ready().and_then(|()| self.keep_keys());
        let mut spaces = BTreeMap::new();
        if goes_for_all(&account) {
            return KeyRound::of(account, spaces);
        }
        // Another computer of hers can have made a space of which this one has not heard.
        let known = self.look_for_spaces().or_else(|why| {
            let known = self.spaces();
            if account.is_ok() {
                account = Err(why);
            }
            known
        });
        let known = match known {
            Ok(known) => known,
            Err(why) => return KeyRound::of(Err(why), spaces),
        };
        for space in known {
            // `None`: she is out of it.
            if let Some(now) = self.space_round(space, device_name).transpose() {
                spaces.insert(space, now);
            }
        }
        KeyRound::of(account, spaces)
    }

    fn space_round(&self, space: SpaceId, device_name: &str) -> Result<Option<SpaceKeyNow>, Fault> {
        match self.space(space, HowNew::Now) {
            Err(Fault::NoAnswer(why)) if is_refusal(&why) => {
                return match self.leaves_space(space)? {
                    OutOfSpace::Shown => Ok(None),
                    OutOfSpace::NotShown => Err(why.into()),
                };
            }
            // What else is wrong with the list, the next step says in its own words.
            Ok(_) | Err(_) => {}
        }
        let read_up_to = || {
            self.drive(space, device_name, Some(self.folder_of(space)))?
                .read_up_to()
        };
        self.keeps_space(space, &read_up_to).map(Some)
    }
}

/// The shortest time between two rounds, and the longest one is twice as long. A person who has just come in and waits for a key gets it after half of
/// this time, when one computer of the account is on.
const BETWEEN: Duration = Duration::from_secs(10 * 60);

/// When a program makes its rounds.
///
/// The first one comes within a minute, and then one every ten to twenty minutes. Both times are drawn once: after a power cut all computers of a
/// company start in the same second, and with the same times each of them would make the same key all day long. The servers take one of them, so that
/// costs only work.
///
/// ```no_run
/// use std::{thread::sleep, time::Instant};
/// use azcloud_kit::devices::{KeyClock, ThisDevice};
///
/// fn runs(device: &ThisDevice) {
///     let mut clock = KeyClock::new(Instant::now(), &mut azlin_seams::OsEntropy);
///     loop {
///         sleep(clock.wait(Instant::now()));
///         let round = device.key_round("Laptop");
///         clock.went(&round, Instant::now());
///         // Here the program keeps `round.since(before, WhyNow::Clock)`, and shows what `left(space)` says of it.
///     }
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyClock {
    next: Instant,
    between: Duration,
}

impl KeyClock {
    /// The account has just been opened.
    #[must_use]
    pub fn new(now: Instant, ent: &mut dyn Entropy) -> KeyClock {
        // A computer without random numbers makes no key either, and the round says so.
        let mut drawn =
            || wait_first(ent).unwrap_or(Duration::ZERO).as_secs_f64() / WAIT_MOST.as_secs_f64();
        KeyClock {
            next: now + Duration::from_secs(60).mul_f64(drawn()),
            between: BETWEEN + BETWEEN.mul_f64(drawn()),
        }
    }

    /// This program has taken somebody out: the next round is due now.
    pub fn at_once(&mut self, now: Instant) {
        self.next = now;
    }

    /// How long it is until the next round. Zero: it is due.
    #[must_use]
    pub fn wait(&self, now: Instant) -> Duration {
        self.next.saturating_duration_since(now)
    }

    /// A round has ended. After one that did not go through the next one comes sooner.
    pub fn went(&mut self, round: &KeyRound, now: Instant) {
        let part = if round.is_done() { 1 } else { 3 };
        self.next = now + self.between / part;
    }
}

#[cfg(test)]
#[path = "key_round_test.rs"]
mod key_round_test;

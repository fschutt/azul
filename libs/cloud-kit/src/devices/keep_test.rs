//! When a key is made, and what a program hears when none can be made now. The team log is a real one, signed with real keys. Only the servers are
//! missing: what they would take is put into the log here.

use std::time::Instant;

use azlin_client::{
    enroll::{
        lock_without_new_key, DeviceNote, Inside, NewAccount, NewDevice, OwnDevice, SeenCode, Whom,
        WithKey,
    },
    new_keys::names::{EntryNames, Name},
    signed_in::{BadList, TeamLog},
    NoTime,
};
use azlin_keys::strong::{recovery::WayForm, StrongPublic};
use azlin_seams::{AccountKind, Epoch, KeyId};
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::{TeamChange, TeamRow};

use super::*;

const HOUR: u64 = 3600;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// The servers take a change at this time, or refuse it.
fn takes(log: &mut TeamLog, change: Option<&TeamChange>, time: Stamp) -> Result<(), BadList> {
    let mut seq = log.next();
    let entries = change.map_or(&[][..], |change| change.entries.as_slice());
    let rows = entries.iter().map(|entry| {
        let row = TeamRow {
            seq: seq.unwrap(),
            time,
            entry: entry.clone(),
        };
        seq = row.seq.next();
        row
    });
    log.take(&rows.collect::<Vec<_>>(), time)
}

/// Anna's account, opened on her phone.
struct Anna {
    new: NewAccount,
    log: TeamLog,
}

impl Anna {
    fn new() -> Anna {
        let names = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let new = NewAccount::draw(AccountKind::Personal, &names, at(0), &mut OsEntropy).unwrap();
        let mut log = TeamLog::new(new.account(), TrustedKeys::none());
        let opens = new.first_change(WayForm::ForTests, &mut OsEntropy).unwrap();
        takes(&mut log, Some(&opens), at(0)).unwrap();
        Anna { new, log }
    }

    fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    /// The phone lets another device of hers in.
    fn lets_in(&mut self, now: Stamp) -> NewDevice {
        let device = NewDevice::draw(None, Instant::now(), &mut OsEntropy).unwrap();
        let code = SeenCode::new(device.code(Instant::now()).unwrap()).same_words();
        takes(&mut self.log, None, now).unwrap();
        let note = DeviceNote {
            team: self.log.place().unwrap(),
            spaces: Vec::new(),
        };
        let nothing = BTreeSet::new();
        let inside = WithKey::of(&self.log, self.phone(), self.new.person(), &nothing, now);
        let change = code.let_in(&inside.unwrap(), &note, &mut OsEntropy);
        takes(&mut self.log, Some(&change.unwrap()), now).unwrap();
        device
    }

    /// The next key of Anna, as `by` makes it out of what it has read. `None`: it sees that none is due.
    fn round(&self, by: &OwnDevice, now: Stamp) -> Option<TeamChange> {
        let nothing = BTreeSet::new();
        if !own_key_is_due(&self.log.at(now), &self.new.member()) {
            return None;
        }
        let inside = WithKey::of(&self.log, by, self.new.person(), &nothing, now).unwrap();
        let next = Renewed::make(&inside, NewWays::AsBefore, &mut OsEntropy).unwrap();
        Some(next.change().clone())
    }

    fn key_epoch(&self, now: Stamp) -> Epoch {
        let log = self.log.at(now);
        log.member(&self.new.member()).unwrap().key_epoch
    }
}

/// The servers have no signed time for hours. RED when a program that asks before it writes hears a fault, because then Anna saves nothing until
/// evening, and when a computer gives keys to anybody by a list from this morning.
#[test]
fn without_signed_time_files_are_still_saved() {
    let anna = Anna::new();
    let nothing = BTreeSet::new();
    let gives = |now: Stamp| {
        let lists = TeamJustRead::of(&anna.log, anna.phone(), now).map_err(Fault::NoNewKey);
        or_no_time(lists.map(|_| KeysNow::Good), KeysNow::NoSignedTime)
    };
    let makes = |now: Stamp| {
        let (phone, person) = (anna.phone(), anna.new.person());
        let inside = WithKey::of(&anna.log, phone, person, &nothing, now);
        let inside = inside.map_err(Fault::NotOpened);
        or_no_time(inside.map(|_| KeysNow::Good), KeysNow::NoSignedTime)
    };
    for now in [at(60), at(9 * 60)] {
        assert_eq!(
            (gives(now), makes(now)),
            (Ok(KeysNow::Good), Ok(KeysNow::Good))
        );
    }
    let not_now = Ok(KeysNow::NoSignedTime);
    let later = at(3 * HOUR);
    assert_eq!((gives(later), makes(later)), (not_now.clone(), not_now));

    let no_time = Err(Fault::NoTime(NoTime::NotSigned));
    let space = or_no_time(no_time, SpaceKeyNow::NoSignedTime);
    assert_eq!(space, Ok(SpaceKeyNow::NoSignedTime));
}

/// RED when another reason is taken for the missing time: this computer was taken out, and nobody would hear of it.
#[test]
fn every_other_reason_is_still_a_fault() {
    for why in [
        Fault::NoNewKey(NoNewKey::NotIn),
        Fault::NotOpened(NoEntry::NotIn),
        Fault::TooManyTries,
    ] {
        let heard = or_no_time(Err(why.clone()), KeysNow::NoSignedTime);
        assert_eq!(heard, Err(why));
    }
}

/// At three in the night the servers know no time, and the phone is stolen. The laptop locks it, and the lock goes alone. In the morning the laptop and
/// the tablet wake up at the same moment. RED when two keys are made, when none is made, and when the phone gets an envelope of the new one.
#[test]
fn after_a_lock_that_came_alone_one_device_makes_one_key() {
    let mut anna = Anna::new();
    let (laptop, tablet) = (anna.lets_in(at(60)), anna.lets_in(at(70)));
    let phone = anna.phone().id();
    takes(&mut anna.log, None, at(120)).unwrap();
    let night = at(120 + 3 * HOUR);
    let inside = Inside::of(&anna.log, laptop.own(), night).unwrap();
    let lock = lock_without_new_key(&inside, Whom::One(phone), &mut OsEntropy).unwrap();
    // The time of the servers still stands at 120.
    takes(&mut anna.log, Some(&lock), at(120)).unwrap();
    let before = anna.key_epoch(at(120));

    let morning = at(8 * HOUR);
    takes(&mut anna.log, None, morning).unwrap();
    let first = anna.round(laptop.own(), morning).unwrap();
    let second = anna.round(tablet.own(), morning).unwrap();
    takes(&mut anna.log, Some(&first), morning).unwrap();
    // The place is taken, so the tablet reads on and looks once more.
    let mut at_the_servers = anna.log.clone();
    assert!(takes(&mut at_the_servers, Some(&second), morning).is_err());
    assert_eq!(anna.round(tablet.own(), morning), None);
    assert_eq!(anna.round(laptop.own(), morning), None);
    assert_eq!(Some(anna.key_epoch(morning)), before.next());

    let of = |device: &OwnDevice| {
        let keys = StrongPublic::from_bytes(&device.public().columns().to_bytes()).unwrap();
        KeyId::of_kem(&keys.kem)
    };
    let gets = |device: &OwnDevice| {
        let mut keys = first.keys.as_slice().iter();
        keys.any(|key| key.recipient == of(device))
    };
    assert!(gets(laptop.own()) && gets(tablet.own()));
    assert!(!gets(anna.phone()));
}

/// RED when a computer waits for a device that is out, and when it says "nobody has your key" while the tablet lies on the table.
#[test]
fn only_a_device_that_counts_can_give_the_key() {
    let mut anna = Anna::new();
    let has_another = |anna: &Anna, me: &OwnDevice, now: Stamp| {
        super::has_another(&anna.log.at(now), me.id(), now).unwrap()
    };
    assert!(!has_another(&anna, anna.phone(), at(10)));
    let laptop = anna.lets_in(at(60));
    assert!(has_another(&anna, laptop.own(), at(61)));

    takes(&mut anna.log, None, at(120)).unwrap();
    let night = at(120 + 3 * HOUR);
    let inside = Inside::of(&anna.log, laptop.own(), night).unwrap();
    let lock = lock_without_new_key(&inside, Whom::AllOthers, &mut OsEntropy).unwrap();
    takes(&mut anna.log, Some(&lock), at(120)).unwrap();
    assert!(!has_another(&anna, laptop.own(), at(121)));
}

//! What a person hears about the files on a computer that she takes out. The team log is a real one, signed with real keys. Only the servers are
//! missing: what they would take is put into the log here.

use std::time::Instant;

use azlin_client::{
    enroll::{NewAccount, NewDevice, OwnDevice, SeenCode},
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::AccountKind;
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::TeamRow;

use super::*;

const DAY: u64 = 86_400;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// The servers take a change, or say that there is no new one.
fn takes(log: &mut TeamLog, change: Option<&TeamChange>, time: Stamp) {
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
    log.take(&rows.collect::<Vec<_>>(), time).unwrap();
}

/// Anna's account: opened on her phone, which has let a laptop in.
struct Anna {
    new: NewAccount,
    laptop: NewDevice,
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
        takes(&mut log, Some(&opens), at(0));

        let laptop = NewDevice::draw(None, Instant::now(), &mut OsEntropy).unwrap();
        let code = SeenCode::new(laptop.code(Instant::now()).unwrap()).same_words();
        let note = DeviceNote {
            team: log.place().unwrap(),
            spaces: Vec::new(),
        };
        let comes = {
            let nothing = BTreeSet::new();
            let inside = WithKey::of(&log, new.first_device(), new.person(), &nothing, at(1));
            code.let_in(&inside.unwrap(), &note, &mut OsEntropy)
                .unwrap()
        };
        takes(&mut log, Some(&comes), at(1));
        Anna { new, laptop, log }
    }

    fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    /// The phone takes the laptop out.
    fn takes_the_laptop_out(&mut self, wipe: Wipe, now: Stamp) {
        takes(&mut self.log, None, now);
        let out = {
            let nothing = BTreeSet::new();
            let inside = WithKey::of(&self.log, self.phone(), self.new.person(), &nothing, now);
            TakeOut::make(&inside.unwrap(), Whom::AllOthers, wipe, &mut OsEntropy).unwrap()
        };
        takes(&mut self.log, Some(out.change()), now);
    }

    fn hears(&self, wipe: Wipe, waited: &[Place], now: Stamp) -> FilesThere {
        let log = self.log.at(now);
        let laptop = log.device(&self.laptop.own().id()).unwrap();
        assert!(laptop.revoked_at.is_some(), "the laptop is still in");
        files_there(wipe, NewKey::Made, waited, &log, self.phone().id())
    }
}

/// Anna orders that the stolen laptop deletes her files. RED when the program says "deleted" at once: for a day somebody can stop it, and the thief
/// still has them.
#[test]
fn she_hears_from_when_on_the_files_are_deleted() {
    let mut anna = Anna::new();
    let now = at(60);
    anna.takes_the_laptop_out(Wipe::Erase, now);
    let heard = anna.hears(Wipe::Erase, &[], now);
    assert_eq!(heard, FilesThere::GoFrom(at(60 + DAY)));

    // An order that waited before is not the one of today.
    let log = anna.log.at(now);
    let waited: Vec<Place> = erases_of(&log, anna.phone().id())
        .map(|(place, _)| place)
        .collect();
    assert_eq!(waited.len(), 1);
    assert_eq!(anna.hears(Wipe::Erase, &waited, now), FilesThere::Go);
    // Nobody hears of an order of another device as if it were his own.
    assert_eq!(erases_of(&log, anna.laptop.own().id()).count(), 0);
}

/// RED when files are deleted, or are said to be, although nobody asked for it.
#[test]
fn without_the_order_the_files_stay() {
    let mut anna = Anna::new();
    let now = at(60);
    anna.takes_the_laptop_out(Wipe::Keep, now);
    assert_eq!(anna.hears(Wipe::Keep, &[], now), FilesThere::Stay);
    assert_eq!(anna.log.at(now).waiting().count(), 0);
}

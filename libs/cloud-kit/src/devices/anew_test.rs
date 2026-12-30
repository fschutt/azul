//! The team log is a real one, signed with real keys. Only the servers are missing: what they would take is put into the log here.

use std::{collections::BTreeSet, time::Instant};

use azlin_client::{
    enroll::{
        person_key, set_role, take_out_for, AdminOrder, DeviceNote, GivenRole, InvitedAs,
        NewAccount, NewDevice, NewInvitation, NewPerson, SeenAnswer, SeenCode, Theirs, Vouched,
        WayStanding, WithKey,
    },
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::{StrongCode, WayForm, WayOwner};
use azlin_seams::AccountKind;
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::TeamRow;

use super::*;

const HOUR: u64 = 3_600;
const DAY: u64 = 24 * HOUR;
/// Everybody has been in his role for more than the seven days that the rules ask for.
const LATER: u64 = 14 * DAY;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// What the servers have of Anna's account.
struct Account {
    log: TeamLog,
    keys: Vec<WrappedKey>,
}

impl Account {
    /// Anna opens it on her phone.
    fn of_anna() -> (NewAccount, Account) {
        let names = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let anna = NewAccount::draw(AccountKind::Family, &names, at(0), &mut OsEntropy).unwrap();
        let first = anna.first_change(WayForm::ForTests, &mut OsEntropy);
        let mut account = Account {
            log: TeamLog::new(anna.account(), TrustedKeys::none()),
            keys: Vec::new(),
        };
        account.takes(&first.unwrap(), at(0));
        (anna, account)
    }

    /// The servers take a change that the rules allow.
    fn takes(&mut self, change: &TeamChange, time: Stamp) {
        self.keys.extend_from_slice(change.keys.as_slice());
        self.without_its_keys(change, time);
    }

    /// The same, and the keys that came with it are held back.
    fn without_its_keys(&mut self, change: &TeamChange, time: Stamp) {
        let mut seq = self.log.next();
        let entries = change.entries.as_slice().iter();
        let rows = entries.map(|entry| {
            let row = TeamRow {
                seq: seq.unwrap(),
                time,
                entry: entry.clone(),
            };
            seq = row.seq.next();
            row
        });
        let rows: Vec<TeamRow> = rows.collect();
        self.log.take(&rows, time).unwrap();
    }

    /// The servers say that nothing came since.
    fn is_read(&mut self, now: Stamp) {
        self.log.take(&[], now).unwrap();
    }

    /// One owner gives an order that needs nobody else.
    fn orders<W: std::fmt::Debug>(
        &mut self,
        me: &OwnDevice,
        now: Stamp,
        makes: impl FnOnce(&Inside<'_>) -> Result<AdminOrder, W>,
    ) {
        self.is_read(now);
        let inside = Inside::of(&self.log, me, now).unwrap();
        let change = makes(&inside).unwrap().change(&inside).unwrap();
        self.takes(&change, now);
    }

    /// Bob comes in and is the second owner.
    fn gets_bob(&mut self, anna: &NewAccount) -> NewPerson {
        let phone = anna.first_device();
        let (now, ent) = (at(60), &mut OsEntropy);
        let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), ent).unwrap();
        self.is_read(now);
        let inside = Inside::of(&self.log, phone, now).unwrap();
        let invites = new.change(&inside, ent).unwrap();
        self.takes(&invites, now);
        let invitation = new.invitation(&self.log.at(now)).unwrap();
        let bob = NewPerson::draw(invitation, ent).unwrap();
        let answer = bob.answer().unwrap().squares().unwrap().join("\n");
        let compared = SeenAnswer::from_text(&answer).unwrap().same_words();
        let inside = Inside::of(&self.log, phone, now).unwrap();
        let welcome = compared.welcome(&inside, ent).unwrap();
        let comes = bob.change(&welcome, WayForm::ForTests, ent).unwrap();
        self.takes(&comes, now);
        let member = bob.invitation().member;
        self.orders(phone, now, |inside| {
            set_role(&member, GivenRole::Owner, inside, &mut OsEntropy)
        });
        bob
    }

    /// The change with her next key, as this computer makes it.
    fn next(
        &self,
        own: &OwnDevice,
        others: OldDevices,
        paper: Option<&WayPublic>,
        now: Stamp,
    ) -> Result<Result<TeamChange, WhoHasHerKey>, Fault> {
        next_key(&self.log, own, others, paper, now)
    }
}

/// A new paper of Anna's.
fn new_paper(anna: &NewAccount) -> WayBack {
    let owner = WayOwner {
        account: anna.account(),
        member: anna.member(),
    };
    let code = StrongCode::generate(&mut OsEntropy).unwrap();
    WayBack::by_code(&owner, &code, WayForm::ForTests, at(0)).unwrap()
}

fn device() -> NewDevice {
    NewDevice::draw(None, Instant::now(), &mut OsEntropy).unwrap()
}

/// Two people have compared the words on both screens.
fn vouched(device: &NewDevice) -> Vouched {
    SeenCode::new(device.code(Instant::now()).unwrap()).same_words()
}

/// Anna has lost her phone and her paper in a fire. Bob takes the phone out and lets her new laptop in, and it makes her next key and prints a paper.
/// RED when it makes one before the day is over in which she can still stop it, when it does not open the new key, and when the new paper is one that
/// brings nobody back.
#[test]
fn a_person_without_devices_and_paper_opens_her_account_again() {
    let (anna, mut account) = Account::of_anna();
    let bob = account.gets_bob(&anna);
    let (member, laptop, stay) = (anna.member(), device(), OldDevices::Stay);
    account.orders(bob.first_device(), at(LATER), |inside| {
        take_out_for(Theirs::All(member), Wipe::Keep, inside, &mut OsEntropy)
    });
    account.orders(bob.first_device(), at(LATER), |inside| {
        vouched(&laptop).let_in_for(&member, inside, &mut OsEntropy)
    });
    let early = account.next(laptop.own(), stay, None, at(LATER + 60));
    assert_eq!(early.err(), Some(Fault::NotOpened(NoEntry::NotIn)));

    let now = at(LATER + DAY);
    account.is_read(now);
    let none = person_key(&account.log.at(now), laptop.own(), &account.keys, now);
    assert_eq!(none.err(), Some(NoPersonKey::NotGiven));
    let paper = new_paper(&anna);
    let public = paper.public().unwrap();
    let change = account.next(laptop.own(), stay, Some(&public), now);
    account.takes(&change.unwrap().unwrap(), now);

    let team = account.log.at(now);
    let hers = person_key(&team, laptop.own(), &account.keys, now).unwrap();
    assert_ne!(hers.signer().verify_key(), anna.person().signer().verify_key());
    assert_eq!(paper.standing(&team), WayStanding::Counts);
    let by_paper = paper.person_key(&team, &account.keys, now).unwrap();
    assert_eq!(by_paper.signer().verify_key(), hers.signer().verify_key());
}

/// A laptop is in the account beside her phone, and it has never got her key. The phone is stolen. RED when the laptop makes a key while the phone may
/// still be hers, when the phone stays in, and when the lock goes by a message that the servers do not take with a paper beside it.
#[test]
fn the_only_device_with_her_key_is_stolen() {
    let (anna, mut account) = Account::of_anna();
    let laptop = device();
    let phone = anna.first_device().id();
    let (now, nothing) = (at(60), BTreeSet::new());
    account.is_read(now);
    let person = anna.person();
    let inside = WithKey::of(&account.log, anna.first_device(), person, &nothing, now);
    let note = DeviceNote {
        team: account.log.place().unwrap(),
        spaces: Vec::new(),
    };
    let lets_in = vouched(&laptop).let_in(&inside.unwrap(), &note, &mut OsEntropy);
    account.without_its_keys(&lets_in.unwrap(), now);

    let another = account.next(laptop.own(), OldDevices::Stay, None, now);
    assert_eq!(another.unwrap().err(), Some(WhoHasHerKey::AnotherOfHers));

    let out = OldDevices::Out { wipe: Wipe::Keep };
    let member = anna.member();
    let others = takes_one_out(&account.log.at(now), member, laptop.own().id(), now);
    let public = new_paper(&anna).public().unwrap();
    for (paper, public, entries) in [
        (HerPaper::Stays, None, 2),
        (HerPaper::New, Some(&public), 3),
    ] {
        let change = account.next(laptop.own(), out, public, now).unwrap();
        assert_eq!(change.unwrap().entries.as_slice().len(), entries);
        // `device_remove` takes the lock and one key behind it.
        let is_away = matches!(sends(paper, out, others), Sends::Away);
        assert_eq!(is_away, entries == 2);
    }

    let change = account.next(laptop.own(), out, None, now).unwrap().unwrap();
    account.takes(&change, now);
    let team = account.log.at(now);
    assert!(!team.device_is_active_at(&phone, now));
    assert!(person_key(&team, laptop.own(), &account.keys, now).is_ok());
    // Nobody else is left, and a change that takes nobody out is none for `device_remove`.
    let others = takes_one_out(&team, member, laptop.own().id(), now);
    assert!(matches!(sends(HerPaper::Stays, out, others), Sends::New));
}

/// Anna has nothing left, and Bob lets her laptop in. A stranger has found her old paper and comes in with it. RED when nobody names him, when he
/// counts as a device that her laptop can take out, and when a new paper that counts at once leaves him where he is.
#[test]
fn a_stranger_who_comes_with_her_old_paper_is_named_and_a_new_paper_ends_it() {
    let (anna, mut account) = Account::of_anna();
    let bob = account.gets_bob(&anna);
    let (member, laptop, strangers) = (anna.member(), device(), device());
    account.orders(bob.first_device(), at(LATER), |inside| {
        take_out_for(Theirs::All(member), Wipe::Keep, inside, &mut OsEntropy)
    });
    let owner = WayOwner {
        account: anna.account(),
        member,
    };
    let found = WayBack::by_code(&owner, anna.paper(), WayForm::ForTests, at(LATER)).unwrap();
    let team = account.log.at(at(LATER));
    let stay = OldDevices::Stay;
    let comes = found.bring_in(&team, strangers.own(), stay, at(LATER), &mut OsEntropy);
    account.takes(&comes.unwrap(), at(LATER));
    account.orders(bob.first_device(), at(LATER), |inside| {
        vouched(&laptop).let_in_for(&member, inside, &mut OsEntropy)
    });

    let (now, until) = (at(LATER + DAY), at(LATER + 2 * DAY));
    account.is_read(now);
    let team = account.log.at(now);
    let named = StillComes {
        device: strangers.own().id(),
        until,
    };
    let me = laptop.own().id();
    assert_eq!(comes_with_the_paper(&team, &member, now), Some(until));
    assert_eq!(still_come(&team, &member, me, now), [named]);
    assert!(!takes_one_out(&team, member, me, now));

    let out = OldDevices::Out { wipe: Wipe::Keep };
    let paper = new_paper(&anna).public().unwrap();
    let change = account.next(laptop.own(), out, Some(&paper), now);
    account.takes(&change.unwrap().unwrap(), now);
    let team = account.log.at(now);
    assert_eq!(still_come(&team, &member, me, now), []);
    assert!(!team.device_is_active_at(&strangers.own().id(), until));
}

/// The servers know no time. RED when a key is made then: somebody may be out since the evening, and this computer would not know it.
#[test]
fn at_night_without_a_time_no_key_is_made() {
    let (anna, account) = Account::of_anna();
    let phone = anna.first_device();
    let made = account.next(phone, OldDevices::Stay, None, at(3 * HOUR));
    assert_eq!(made.err(), Some(Fault::NotOpened(NoEntry::LogOld)));
}

//! Carol needs a new paper, because somebody has a copy of the old one. Who has to sign beside her, and when does the new one count?
//! The people are those of `company_test.rs`: Anna is the owner, Bob is an admin, and Carol is a member.

use std::collections::BTreeSet;

use azlin_keys::strong::recovery::{StrongCode, WayForm, WayOwner};
use azlin_regbase::Way;
use azlin_seams::{AccountKind, GroupId, MemberId, Stamp};
use azlin_teamlog::{Op, Refusal, A_DAY, ONE_DEVICE_ALONE};
use azlin_wire::{
    values::{List, Setting},
    verbs::TeamChange,
};

use super::{NewSet, NoNewSet, SetCounts, SetSooner};
use crate::enroll::{
    company_test::{at, drawn, Company, ANNAS, A_STRANGERS, HOUR, LATER},
    members::{set_role, GivenRole},
    person_key, NoEntry, OwnDevice, ToSend, WayBack, WayStanding, WithKey,
};

/// Carol writes to nobody else's account.
fn paper(company: &Company, member: MemberId, code: &StrongCode) -> WayBack {
    let owner = WayOwner {
        account: company.anna.account(),
        member,
    };
    WayBack::by_code(&owner, code, WayForm::ForTests, at(0)).unwrap()
}

fn carol(company: &Company) -> MemberId {
    company.carol.invitation().member
}

fn new_paper(company: &Company, seed: u64) -> WayBack {
    let code = StrongCode::generate(&mut drawn(seed)).unwrap();
    paper(company, carol(company), &code)
}

/// Carol's phone makes the set with this paper.
fn made(company: &Company, paper: &WayBack, now: Stamp) -> NewSet {
    let ways = [paper.public().unwrap()];
    company.servers.read_on(company.carols(), now, |inside| {
        NewSet::make(&ways, inside, &mut drawn(41)).unwrap()
    })
}

/// It goes to this device as a message, and its owner signs beside.
fn beside(company: &Company, set: &NewSet, device: &OwnDevice, now: Stamp) -> NewSet {
    let sent = set.for_another().unwrap();
    company.servers.read_on(device, now, |inside| {
        let read = NewSet::read(&sent, inside).unwrap();
        assert_eq!(read.whose(), carol(company));
        assert_eq!(read.made_by(), company.carols().id());
        assert_eq!(read.ways(), set.ways());
        read.sign_beside(inside, &mut drawn(42)).unwrap()
    })
}

fn counts(company: &Company, set: &NewSet, now: Stamp) -> SetCounts {
    company.on_the_phone(now, |inside| set.counts(inside).unwrap())
}

fn alone(now: Stamp) -> SetCounts {
    SetCounts::From {
        time: now.checked_add(ONE_DEVICE_ALONE).unwrap(),
        sooner: SetSooner::SomebodyAbove,
    }
}

/// The set comes back to Carol's phone, which sends it with her key.
fn sent(company: &Company, set: &NewSet, now: Stamp) -> TeamChange {
    comes_back(company, set, set, now).unwrap()
}

/// `set` comes back to Carol's phone, and the paper of `printed` lies in her drawer.
fn comes_back(
    company: &Company,
    set: &NewSet,
    printed: &NewSet,
    now: Stamp,
) -> Result<TeamChange, NoNewSet> {
    match to_send(company, set, printed, now)? {
        ToSend::Change(change) => Ok(change),
        ToSend::InTheLog { entry } => panic!("it stands there already: {entry:?}"),
    }
}

fn to_send(
    company: &Company,
    set: &NewSet,
    printed: &NewSet,
    now: Stamp,
) -> Result<ToSend, NoNewSet> {
    let message = set.for_another().unwrap();
    let (log, none) = (company.servers.log(now), BTreeSet::new());
    let person = company.carol.person();
    let inside = WithKey::of(&log, company.carols(), person, &none, now).unwrap();
    let read = NewSet::read(&message, &inside).unwrap();
    read.to_send(&printed.hash(), &inside, &mut drawn(43))
}

#[test]
fn a_new_paper_counts_at_once_with_an_owner_and_his_passkey() {
    let mut company = Company::of(AccountKind::Family);
    let (now, new) = (at(LATER), new_paper(&company, 50));
    let set = made(&company, &new, now);
    assert!(set.ways().contains_key(&Way::Code));
    assert_eq!(counts(&company, &set, now), alone(now));

    let signed = beside(&company, &set, company.phone(), now);
    let in_a_day = SetCounts::From {
        time: now.checked_add(A_DAY).unwrap(),
        sooner: SetSooner::HisPasskey,
    };
    assert_eq!(counts(&company, &signed, now), in_a_day);
    let confirmed = company.on_the_phone(now, |inside| {
        let of_a_stranger = signed.confirmed_by(A_STRANGERS.says_yes_to(&signed.hash()), inside);
        assert!(of_a_stranger.is_err());
        let yes = ANNAS.says_yes_to(&signed.hash());
        signed.confirmed_by(yes, inside).unwrap()
    });
    assert_eq!(counts(&company, &confirmed, now), SetCounts::AtOnce);

    let change = sent(&company, &confirmed, now);
    company.servers.take(&change, now);
    let team = company.servers.log(now).at(now);
    let old = paper(&company, carol(&company), company.carol.paper());
    assert_eq!(new.standing(&team), WayStanding::Counts);
    assert_eq!(old.standing(&team), WayStanding::NotKnown);
    // The new paper opens her key. The old one is no way of hers any more.
    let key = company.carol.person().signer().verify_key();
    let opened = new.person_key(&team, &company.servers.wraps, now).unwrap();
    assert_eq!(opened.signer().verify_key(), key);
    let on_her_phone = person_key(&team, company.carols(), &company.servers.wraps, now);
    assert_eq!(on_her_phone.unwrap().signer().verify_key(), key);
}

/// Nobody has a passkey with him. The set waits for a day, and the servers and the devices say the same time.
#[test]
fn without_a_passkey_it_counts_a_day_later() {
    let mut company = Company::of(AccountKind::Family);
    let (now, new) = (at(LATER), new_paper(&company, 51));
    let signed = beside(&company, &made(&company, &new, now), company.bobs(), now);
    let change = sent(&company, &signed, now);
    company.servers.take(&change, now);

    let until = now.checked_add(A_DAY).unwrap();
    let standing = |now: Stamp| new.standing(&company.servers.log(now).at(now));
    assert_eq!(standing(now), WayStanding::Waits { until });
    assert_eq!(standing(until), WayStanding::Counts);
}

/// While the set was on its way, Anna has made a group. Carol's phone carries the set in, with her key, and Anna is not asked once more. When the
/// answer of the servers gets lost and the phone does it again, it hears that the set is there.
#[test]
fn a_set_is_sent_although_the_log_went_on() {
    let mut company = Company::of(AccountKind::Family);
    let (now, new) = (at(LATER), new_paper(&company, 63));
    let set = made(&company, &new, now);
    let makes_a_group = |company: &mut Company, number: u8| {
        let group = GroupId::from_bytes([number; 16]);
        let order = Op::GroupCreate {
            group,
            parent: None,
        };
        let phone = company.anna.first_device();
        company.servers.order(phone, vec![order], now);
    };
    makes_a_group(&mut company, 1);
    let signed = beside(&company, &set, company.phone(), now);
    makes_a_group(&mut company, 2);
    let confirmed = company.on_the_phone(now, |inside| {
        let yes = ANNAS.says_yes_to(&signed.hash());
        signed.confirmed_by(yes, inside).unwrap()
    });
    let change = sent(&company, &confirmed, now);
    let entry = change.entries.as_slice().first().unwrap();
    assert_ne!(entry.entry, set.entry.entry, "it goes inside another entry");
    company.servers.take(&change, now);

    let team = company.servers.log(now).at(now);
    assert_eq!(new.standing(&team), WayStanding::Counts);
    let opened = new.person_key(&team, &company.servers.wraps, now);
    assert!(opened.is_ok(), "her key is sealed to the new paper");
    let again = to_send(&company, &confirmed, &set, now);
    let Ok(ToSend::InTheLog { entry }) = again else {
        panic!("{again:?}");
    };
    let stands = SetCounts::InTheLog { entry };
    assert_eq!(counts(&company, &confirmed, now), stands);
}

/// The signature of somebody who does not stand above her changes nothing, and the program sees it by the time.
#[test]
fn a_member_beside_an_admin_changes_nothing() {
    let company = Company::of(AccountKind::Family);
    let now = at(LATER);
    let member = company.bob.invitation().member;
    let code = StrongCode::generate(&mut drawn(52)).unwrap();
    let ways = [paper(&company, member, &code).public().unwrap()];
    let set = company.servers.read_on(company.bobs(), now, |inside| {
        NewSet::make(&ways, inside, &mut drawn(53)).unwrap()
    });
    let signed = company.servers.read_on(company.carols(), now, |inside| {
        set.sign_beside(inside, &mut drawn(54)).unwrap()
    });
    assert_eq!(counts(&company, &signed, now), alone(now));
}

#[test]
fn nobody_signs_twice_or_for_himself_and_only_her_device_sends_it() {
    let company = Company::of(AccountKind::Family);
    let (now, new) = (at(LATER), new_paper(&company, 55));
    let set = made(&company, &new, now);
    let own = company.servers.read_on(company.carols(), now, |inside| {
        set.sign_beside(inside, &mut drawn(56)).err()
    });
    assert_eq!(own, Some(NoNewSet::Yourself));

    // The laptop is another device of the same Anna.
    let signed = beside(&company, &set, company.phone(), now);
    for device in [company.phone(), &company.laptop] {
        let again = company.servers.read_on(device, now, |inside| {
            signed.sign_beside(inside, &mut drawn(57)).err()
        });
        assert_eq!(again, Some(NoNewSet::SignedAlready));
    }

    let (log, none) = (company.servers.log(now), BTreeSet::new());
    let person = company.anna.person();
    let inside = WithKey::of(&log, company.phone(), person, &none, now).unwrap();
    let not_hers = signed.to_send(&signed.hash(), &inside, &mut drawn(58));
    let not_hers = not_hers.err();
    assert_eq!(not_hers, Some(NoNewSet::OtherDevice));
}

/// The printer jams, and Carol prints a second paper. Bob signs beside the first set.
#[test]
fn the_set_of_a_paper_that_was_thrown_away_is_not_sent() {
    let company = Company::of(AccountKind::Family);
    let (now, bin, drawer) = (at(LATER), new_paper(&company, 61), new_paper(&company, 62));
    let (first, second) = (made(&company, &bin, now), made(&company, &drawer, now));
    let signed = beside(&company, &first, company.phone(), now);
    let refused = comes_back(&company, &signed, &second, now);
    assert_eq!(refused.err(), Some(NoNewSet::OtherSet));
    let signed = beside(&company, &second, company.phone(), now);
    assert!(comes_back(&company, &signed, &second, now).is_ok());
}

/// What another device sends is looked at before somebody is asked for his signature.
#[test]
fn a_message_that_is_no_set_is_not_shown() {
    let mut company = Company::of(AccountKind::Family);
    let (now, new) = (at(LATER), new_paper(&company, 59));
    let set = made(&company, &new, now);
    let good = set.for_another().unwrap();
    let read = |company: &Company, sent: &TeamChange, now: Stamp| {
        company.on_the_phone(now, |inside| NewSet::read(sent, inside).err())
    };
    assert_eq!(read(&company, &good, now), None);

    // Somebody writes an order beside it that he would like to have signed as well.
    let member = carol(&company);
    let role = company.on_the_phone(now, |inside| {
        set_role(&member, GivenRole::Admin, inside, &mut drawn(60)).unwrap()
    });
    let role = role.for_another().unwrap();
    assert_eq!(read(&company, &role, now), Some(NoNewSet::NotASet));
    let both = [good.entries.as_slice(), role.entries.as_slice()].concat();
    let both = TeamChange {
        entries: List::new(both).unwrap(),
        keys: List::new(Vec::new()).unwrap(),
        note: Setting::Unset,
    };
    assert_eq!(read(&company, &both, now), Some(NoNewSet::NotASet));

    // She has made another set since then, so this one would take her new paper away.
    let other = made(&company, &new_paper(&company, 61), now);
    let change = sent(&company, &other, now);
    company.servers.take(&change, now);
    let late = read(&company, &good, at(LATER + HOUR));
    let is_late = matches!(
        late,
        Some(NoNewSet::Entry(NoEntry::Refused(
            Refusal::ChangedSince { .. }
        )))
    );
    assert!(is_late, "{late:?}");
}

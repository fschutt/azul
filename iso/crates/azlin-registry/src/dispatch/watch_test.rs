//! A device says how it is reached. Each act of somebody else, and each address that must not go on, meets one refusal.

use azlin_keys::UnixTime;
use azlin_regbase::written::{fields, group};
use azlin_regbase::{DeviceId, MemberId, PeerAddress, PeerId, SealedBlob, Written};

use super::{NoReach, WatchCmd, WatchReply, Way};
use crate::apply::{refusal_defects, Applied};
use crate::canon::{from_slice, to_vec, Canon};
use crate::check::AccountSays;
use crate::dispatch::tests::support::{entry, TODAY};
use crate::dispatch::{apply, Answer, Command, Order, Reply, Stopped};
use crate::events::{Audience, EventKind, EventSubject};
use crate::rows::{AccountState, DeviceRow, DeviceState};
use crate::store::{Change, RegistryRead};
use crate::testkit::{keys_with, signing_key, Fixture, SeededEntropy};

/// Which second key the device of the fixture has.
const HERS: u8 = 1;
const PEER: PeerId = PeerId::from_bytes([0x77; 32]);

/// A person with one device that can sign.
fn anna() -> Fixture {
    let mut fx = Fixture::personal();
    let row = fx.reg.device(&fx.device).unwrap().unwrap();
    let keys = keys_with(&signing_key(HERS));
    fx.reg.seed(&[Change::PutDevice(DeviceRow { keys, ..row })]);
    fx
}

fn says(fx: &Fixture, way: Way) -> WatchCmd {
    WatchCmd::Reach {
        account: fx.account,
        member: fx.owner,
        device: fx.device,
        way,
    }
}

/// An address of `device` that counts until `secs` seconds after the day of the fixture began.
fn address(device: DeviceId, key: u8, secs: u64) -> PeerAddress {
    let until = UnixTime::from_secs(TODAY + secs);
    let mut random = SeededEntropy::new(9);
    PeerAddress::sign(device, PEER, until, &signing_key(key), &mut random).unwrap()
}

fn token(byte: u8) -> SealedBlob {
    SealedBlob::from_slice(&[byte; 1_500]).unwrap()
}

/// Gives the order `secs` seconds after the day began, as entry 1, and writes what comes of it.
fn give(fx: &mut Fixture, secs: u64, cmd: &WatchCmd) -> Applied<WatchReply> {
    let applied = cmd.apply(&fx.reg, &entry(fx, secs)).unwrap();
    fx.commit(&applied).unwrap();
    applied
}

fn device(fx: &Fixture) -> DeviceRow {
    fx.reg.device(&fx.device).unwrap().unwrap()
}

#[track_caller]
fn is_refused(fx: &Fixture, secs: u64, cmd: &WatchCmd, why: NoReach) {
    let applied = cmd.apply(&fx.reg, &entry(fx, secs)).unwrap();
    assert_eq!(applied, Applied::nothing(WatchReply::Refused(why)));
}

#[test]
fn a_device_sets_its_token_and_its_address_and_neither_changes_the_other() {
    let mut fx = anna();
    let before = device(&fx);
    let set = says(&fx, Way::Push(token(1)));
    let applied = give(&mut fx, 0, &set);
    assert_eq!(applied.reply, WatchReply::Kept);
    assert!(applied.events.is_empty(), "nobody is told of a token");

    let hers = address(fx.device, HERS, 3_600);
    let set = says(&fx, Way::Peer(hers.clone()));
    let applied = give(&mut fx, 0, &set);
    let [event] = applied.events.as_slice() else {
        panic!("{:?}", applied.events);
    };
    assert_eq!(event.kind, EventKind::PeerOnline);
    assert_eq!(event.subject, EventSubject::Peer(hers));
    assert_eq!(event.audience, Audience::MemberDevices(fx.owner));
    let both = DeviceRow {
        push_sealed: Some(token(1)),
        p2p_id: Some([0x77; 32]),
        ..before.clone()
    };
    assert_eq!(device(&fx), both);

    let set = says(&fx, Way::NoPush);
    give(&mut fx, 0, &set);
    assert_eq!(
        device(&fx),
        DeviceRow {
            push_sealed: None,
            ..both
        }
    );
    let set = says(&fx, Way::NoPeer);
    give(&mut fx, 0, &set);
    assert_eq!(device(&fx), before);
}

/// The row stays the same, and still the others have to hear that the address counts for another hour.
#[test]
fn the_same_address_with_a_later_end_is_told_again() {
    let mut fx = anna();
    let set = says(&fx, Way::Peer(address(fx.device, HERS, 3_600)));
    give(&mut fx, 0, &set);
    let later = address(fx.device, HERS, 6_600);
    let set = says(&fx, Way::Peer(later.clone()));
    let applied = give(&mut fx, 3_000, &set);
    assert!(applied.changes.is_empty());
    assert_eq!(applied.events[0].subject, EventSubject::Peer(later));
}

#[test]
fn an_address_goes_on_only_when_this_device_signed_it_for_now() {
    let fx = anna();
    let other = DeviceId::from_bytes([9; 16]);
    let cases = [
        (address(other, HERS, 3_600), NoReach::OfAnother),
        (address(fx.device, 2, 3_600), NoReach::NotSigned),
        (address(fx.device, HERS, 100), NoReach::Over),
        (address(fx.device, HERS, 100 + 3_601), NoReach::TooLong),
    ];
    for (address, why) in cases {
        is_refused(&fx, 100, &says(&fx, Way::Peer(address)), why);
    }
    // the server gives another address the signature of the real one
    let real = address(fx.device, HERS, 3_600).to_value();
    let [device, _, until, signatures] = fields(&real).unwrap().map(Clone::clone);
    let other = PeerId::from_bytes([0x66; 32]).to_value();
    let forged = PeerAddress::from_value(&group([device, other, until, signatures])).unwrap();
    is_refused(&fx, 100, &says(&fx, Way::Peer(forged)), NoReach::NotSigned);
}

#[test]
fn a_device_that_is_out_or_waits_or_is_somebody_elses_says_nothing() {
    for (state, why) in [
        (DeviceState::Pending, NoReach::NotActive),
        (DeviceState::Revoked, NoReach::Revoked),
    ] {
        let mut fx = anna();
        let row = DeviceRow {
            state,
            ..device(&fx)
        };
        fx.reg.seed(&[Change::PutDevice(row)]);
        is_refused(&fx, 0, &says(&fx, Way::Push(token(1))), why);
    }
    let fx = anna();
    let of_another_person = WatchCmd::Reach {
        account: fx.account,
        member: MemberId::from_bytes([3; 16]),
        device: fx.device,
        way: Way::NoPush,
    };
    is_refused(&fx, 0, &of_another_person, NoReach::NoDevice);
    let of_no_one = WatchCmd::Reach {
        account: fx.account,
        member: fx.owner,
        device: DeviceId::from_bytes([3; 16]),
        way: Way::NoPush,
    };
    is_refused(&fx, 0, &of_no_one, NoReach::NoDevice);
}

/// Whoever has not paid reads on, and his devices still find each other. A locked account does neither.
#[test]
fn an_unpaid_account_can_still_say_it_and_a_locked_one_cannot() {
    let mut fx = anna();
    let cmd = Command::Watch(says(&fx, Way::Push(token(1))));
    fx.set_account(fx.account, |row| row.state = AccountState::ReadOnly);
    let applied = apply(&fx.reg, &entry(&fx, 0), &cmd).unwrap();
    assert_eq!(applied.reply, Answer::Watch(WatchReply::Kept));
    fx.set_account(fx.account, |row| row.state = AccountState::Locked);
    let applied = apply(&fx.reg, &entry(&fx, 0), &cmd).unwrap();
    let closed = Stopped::Account(AccountSays::Closed);
    assert_eq!(applied.reply, Answer::Stopped(closed));
}

#[test]
fn orders_and_answers_come_out_of_the_log_as_they_went_in() {
    fn there_and_back<T: Canon + PartialEq + std::fmt::Debug>(value: &T) {
        let bytes = to_vec(value);
        assert_eq!(from_slice::<T>(&bytes).as_ref(), Ok(value));
        assert!(from_slice::<T>(&bytes[..bytes.len() - 1]).is_err());
        let longer = [bytes, vec![0]].concat();
        assert!(from_slice::<T>(&longer).is_err());
    }
    let fx = anna();
    for way in [
        Way::Push(token(1)),
        Way::NoPush,
        Way::Peer(address(fx.device, HERS, 3_600)),
        Way::NoPeer,
    ] {
        there_and_back(&says(&fx, way));
    }
    there_and_back(&WatchReply::Kept);
    for why in NoReach::VARIANTS {
        there_and_back(&WatchReply::Refused(*why));
    }
}

#[test]
fn each_refusal_has_a_status_and_a_word() {
    for why in NoReach::VARIANTS {
        assert_eq!(refusal_defects(why), Vec::<&str>::new(), "{why:?}");
        assert!(WatchReply::Refused(*why).refusal().is_some());
    }
    assert!(WatchReply::Kept.refusal().is_none());
}

//! "Berlin" lies in "Sales", Anna is in "Berlin", and "Plans" is shared with "Sales". Every entry and every envelope here is
//! a real one.

use azlin_groupkeys::KeyRing;
use azlin_keys::strong::{Fault, KeyBundle, StrongKeys};
use azlin_regbase::StrongColumns;
use azlin_seams::{Epoch, GroupId, KeyId, Stamp};
use azlin_spaces::{EntryText, GrantRole, GrantTo, Payer, SpaceOp};
use azlin_teamlog::{GroupKeyReason, NextMemberKeys, Op, PublicKeys, Signer};
use azlin_wire::{
    body::Body,
    verbs::{KeyOf, MissingWrap, WrapKind, WrappedKey},
};

use super::{
    damaged_test::{rubbish, Said},
    groups::open_groups,
    signed,
    space_test::{at, drawn, key_of, Anna, PLANS},
    NextGroupKeys, NextSpaceKey, NoNewKey, Outcome, TeamJustRead, Why,
};
use crate::{
    enroll::Signed,
    signed_in::{NoSpaceKey, OpensWith, SpaceKeys},
};

const SALES: GroupId = GroupId::from_bytes([0x5a; 16]);
const BERLIN: GroupId = GroupId::from_bytes([0xbe; 16]);

/// The numbers of the first two keys.
const FIRST: Epoch = Epoch::FIRST;

fn second() -> Epoch {
    FIRST.next().unwrap()
}

fn new_group(group: GroupId, parent: Option<GroupId>) -> Op {
    Op::GroupCreate { group, parent }
}

impl Anna {
    /// The phone signs orders, and the servers take them.
    fn orders(&mut self, orders: Vec<Op>, now: Stamp) {
        let log = self.log(now).at(now);
        let key = self.phone().signing_key().unwrap();
        let by = (Signer::Device(self.phone().id()), &key);
        let signed = Signed::behind(&log, by, now, orders, &mut drawn(20)).unwrap();
        self.log_gets(&signed.entries, now);
    }

    fn comes_into(&self, group: GroupId) -> Op {
        Op::GroupMember {
            group,
            member: self.new.member(),
            present: true,
        }
    }

    /// Both groups have their first key since 111.
    fn in_berlin() -> Anna {
        let mut anna = Anna::with_plans();
        let orders = vec![
            new_group(SALES, None),
            new_group(BERLIN, Some(SALES)),
            anna.comes_into(BERLIN),
        ];
        anna.orders(orders, at(110));
        let next = anna.next_keys(at(111));
        assert_eq!(next.keys(), [(BERLIN, FIRST), (SALES, FIRST)]);
        anna.servers_take_keys(&next, at(111));
        anna
    }

    /// Reads the log on the phone, and does something with it at once.
    fn reads_the_team<T>(&self, now: Stamp, does: impl FnOnce(&TeamJustRead<'_>) -> T) -> T {
        does(&TeamJustRead::of(&self.log(now), self.phone(), now).unwrap())
    }

    fn due(&self, now: Stamp) -> Vec<GroupId> {
        let due = self.reads_the_team(now, |lists| lists.next_groups().unwrap());
        due.into_iter().map(|due| due.group).collect()
    }

    /// The phone makes the keys that are due.
    fn next_keys(&self, now: Stamp) -> NextGroupKeys {
        let due = self.due(now);
        self.reads_the_team(now, |lists| {
            NextGroupKeys::make(lists, &due, &mut drawn(21)).unwrap()
        })
    }

    fn servers_take_keys(&mut self, next: &NextGroupKeys, time: Stamp) {
        self.team_takes(next.change(), time);
        self.wraps.extend_from_slice(next.change().keys.as_slice());
    }

    /// The keys of groups that somebody opens who has this key of Anna.
    fn ring(&self, person: &KeyBundle, now: Stamp) -> KeyRing {
        let keys = StrongKeys::from_bundle(person).unwrap();
        let team = self.log(now).at(now);
        let opened = open_groups(&team, &[keys.kem_secret()], &self.wraps, now).unwrap();
        assert!(opened.failed.is_empty(), "{:?}", opened.failed);
        opened.ring
    }

    fn held(&self, person: &KeyBundle, now: Stamp) -> Vec<(GroupId, Epoch)> {
        self.ring(person, now).held().collect()
    }

    /// Anna with this key, and with the keys of the groups that it opens.
    fn with(&self, person: &KeyBundle, now: Stamp) -> OpensWith {
        let opens = OpensWith::new(self.new.member(), [person]).unwrap();
        opens.with_groups(self.ring(person, now), Vec::new())
    }
}

fn key_id(anna: &Anna, group: GroupId, now: Stamp) -> KeyId {
    let team = anna.log(now).at(now);
    let public = &team.group_key(&group).unwrap().public;
    KeyId::of_sealing(public.suite(), public.keys())
}

fn misses(kind: WrapKind, recipient: KeyId) -> MissingWrap {
    MissingWrap { kind, recipient }
}

#[test]
fn whoever_is_in_a_group_opens_its_key_and_the_keys_of_the_groups_above() {
    let anna = Anna::in_berlin();
    let of_groups = |wrap: &&WrappedKey| matches!(wrap.of, KeyOf::Group { .. });
    let sealed = anna.wraps.iter().filter(of_groups);
    let sealed: Vec<_> = sealed.map(|wrap| (wrap.of, wrap.recipient)).collect();
    // Anna is not in "Sales" herself, so she needs no envelope of its key.
    let expected = [
        (KeyOf::Group { group: BERLIN }, key_of(&anna.person[0])),
        (
            KeyOf::Group { group: SALES },
            key_id(&anna, BERLIN, at(120)),
        ),
    ];
    assert_eq!(sealed, expected);
    let mut held = anna.held(&anna.person[0], at(120));
    held.sort();
    assert_eq!(held, [(SALES, FIRST), (BERLIN, FIRST)]);
    assert!(anna.due(at(120)).is_empty());
}

#[test]
fn after_a_theft_the_groups_have_keys_that_the_thief_does_not_have() {
    let mut anna = Anna::in_berlin();
    anna.loses_the_laptop(at(200));
    let due = anna.reads_the_team(at(210), |lists| lists.next_groups().unwrap());
    let by_the_theft = due.iter().map(|due| {
        due.reasons.iter().any(|reason| match reason {
            GroupKeyReason::Device { device, .. } => *device == anna.laptop.id(),
            GroupKeyReason::NoKeyYet
            | GroupKeyReason::Member { .. }
            | GroupKeyReason::Ways { .. } => false,
        })
    });
    assert_eq!(by_the_theft.collect::<Vec<_>>(), [true, true]);

    let next = anna.next_keys(at(210));
    assert_eq!(next.keys(), [(BERLIN, second()), (SALES, second())]);
    assert!(next.change().write().is_ok(), "it fits into a message");
    assert!(next.later().is_empty());
    assert_eq!(next.outcome(&anna.log(at(210))), Outcome::NotThere);
    anna.servers_take_keys(&next, at(211));
    assert_eq!(next.outcome(&anna.log(at(212))), Outcome::Counts);
    assert!(anna.due(at(212)).is_empty());

    let numbers = |person: &KeyBundle| {
        let held = anna.held(person, at(212)).into_iter();
        held.map(|(_, epoch)| epoch).collect::<Vec<_>>()
    };
    assert_eq!(numbers(&anna.person[0]), [second(), second()]);
    // The thief has the laptop with the key that Anna had before.
    assert_eq!(numbers(&anna.person[1]), [FIRST, FIRST]);
}

/// Ben is in "Plans" only through "Sales". The key of the space is sealed to the group and not to him.
#[test]
fn whoever_is_in_a_space_through_a_group_opens_its_key() {
    let mut anna = Anna::in_berlin();
    let list = anna.list(at(130));
    let place = list.place().unwrap();
    let text = EntryText {
        space: PLANS,
        seq: list.next().unwrap(),
        prev: place.hash,
        epoch: place.restores,
        signer: anna.phone().id(),
        team: anna.log(at(130)).place().unwrap(),
        op: SpaceOp::Grant {
            to: GrantTo::Group(SALES),
            role: GrantRole::Editor,
            cap_bytes: None,
            payer: Payer::Owner,
        },
    };
    let entry = signed(&text, anna.phone(), &mut drawn(22)).unwrap();
    anna.plans_takes(entry, at(130));

    let now = at(140);
    let keys = anna.opens_all(now);
    let sales = misses(WrapKind::SpaceKey, key_id(&anna, SALES, now));
    let given = anna.reads(anna.phone(), now, |lists| {
        lists.space_keys_for_others(&keys, &[sales], &mut drawn(23))
    });
    let given = given.unwrap().unwrap();
    let [part] = given.as_slice() else {
        panic!("one message: {given:?}");
    };
    let to_the_group = part.keys.as_slice();
    assert_eq!(to_the_group.len(), 1);

    let list = anna.list(now);
    let opens = |person: &OpensWith| {
        let keys = SpaceKeys::open(list.state(), person, to_the_group, now).unwrap();
        keys.newest().map(|key| key.key_id())
    };
    let named = list.state().commitment(FIRST).unwrap().key_id;
    assert_eq!(opens(&anna.with(&anna.person[0], now)), Ok(named));
    let without_groups = OpensWith::new(anna.new.member(), [&anna.person[0]]).unwrap();
    let not_given = NoSpaceKey::NotGiven { epoch: FIRST };
    assert_eq!(opens(&without_groups), Err(not_given));
}

/// Anna makes new keys because she wants to. Nobody is out, so the groups keep theirs, and somebody seals them to her new
/// one.
#[test]
fn a_member_with_a_new_key_gets_the_keys_of_his_groups() {
    let mut anna = Anna::in_berlin();
    let next = KeyBundle::generate(&mut drawn(24)).unwrap();
    let public = StrongKeys::from_bundle(&next).unwrap().public().unwrap();
    let columns = StrongColumns::from_bytes(&public.to_bytes()).unwrap();
    let rekey = Op::MemberRekey {
        member: anna.new.member(),
        keys: NextMemberKeys {
            epoch: second(),
            keys: PublicKeys::from_columns(columns).unwrap(),
        },
    };
    anna.orders(vec![rekey], at(130));
    anna.person.insert(0, next);
    let now = at(140);
    assert!(anna.due(now).is_empty(), "nobody is out");
    assert!(anna.held(&anna.person[0], now).is_empty());

    let old = anna.with(&anna.person[1], now);
    let mut mine = anna.reads_the_team(now, |lists| lists.groups_with_a_key(&old).unwrap());
    mine.sort();
    assert_eq!(mine, [(SALES, FIRST), (BERLIN, FIRST)]);
    let gives = |person: &OpensWith, missing: &[MissingWrap]| {
        anna.reads_the_team(now, |lists| {
            lists.group_keys_for_others(person, &BERLIN, missing, &mut drawn(25))
        })
    };
    let to_new = misses(WrapKind::GroupKey, key_of(&anna.person[0]));
    let to_old = misses(WrapKind::GroupKey, key_of(&anna.person[1]));
    // The server names an old key of hers, too. The log does not.
    let given = gives(&old, &[to_old, to_new]).unwrap();
    let [part] = given.as_slice() else {
        panic!("one message: {given:?}");
    };
    let sealed = part.keys.as_slice().iter().map(|wrap| wrap.recipient);
    assert_eq!(sealed.collect::<Vec<_>>(), [to_new.recipient]);
    assert_eq!(gives(&old, &[to_old]), Ok(Vec::new()));

    // Somebody who does not have the key seals nobody another one.
    let new = anna.with(&anna.person[0], now);
    let none = NoNewKey::NoGroupKey { group: BERLIN };
    assert_eq!(gives(&new, &[to_new]), Err(none));

    let given = part.keys.as_slice().to_vec();
    anna.wraps.extend(given);
    assert_eq!(anna.held(&anna.person[0], now).len(), 2);
}

/// The laptop is Anna's own here. What it seals counts like the envelope of somebody else.
#[test]
fn rubbish_as_the_key_of_a_group_does_not_open_and_names_the_device() {
    let mut anna = Anna::in_berlin();
    let now = at(120);
    let said = Said::Group(BERLIN, key_id(&anna, BERLIN, now));
    let sealed = rubbish(&said, &anna.person[0], &anna.laptop);
    let berlin = KeyOf::Group { group: BERLIN };
    anna.wraps.retain(|wrap| wrap.of != berlin);
    anna.wraps.push(sealed);

    let keys = StrongKeys::from_bundle(&anna.person[0]).unwrap();
    let team = anna.log(now).at(now);
    let opened = open_groups(&team, &[keys.kem_secret()], &anna.wraps, now).unwrap();
    assert!(opened.ring.is_empty(), "\"Sales\" opens with \"Berlin\"");
    let [failed] = opened.failed.as_slice() else {
        panic!("one envelope: {:?}", opened.failed);
    };
    let to = key_of(&anna.person[0]);
    assert_eq!(failed.slot, (BERLIN, FIRST, to));
    assert_eq!(failed.made_by, anna.laptop.id());
    assert_eq!(failed.why.fault(), Fault::Envelope);
}

/// Two devices see the same at once. The log takes the entries of one of them.
#[test]
fn whoever_was_too_late_makes_the_keys_again() {
    let mut anna = Anna::in_berlin();
    anna.loses_the_laptop(at(200));
    let late = anna.next_keys(at(210));
    anna.orders(vec![new_group(GroupId::from_bytes([1; 16]), None)], at(211));
    assert_eq!(late.outcome(&anna.log(at(212))), Outcome::AnotherOne);
    assert_eq!(anna.due(at(212)), [BERLIN, SALES]);
}

/// What the phone makes next.
enum Made {
    Groups(NextGroupKeys),
    Space(NextSpaceKey),
}

/// First the groups, because the key of a space is sealed to theirs. `None`: no key is due.
fn made(anna: &Anna, now: Stamp) -> Option<Made> {
    if !anna.due(now).is_empty() {
        return Some(Made::Groups(anna.next_keys(now)));
    }
    let due = anna.reads(anna.phone(), now, |lists| lists.space_key_due());
    let reason = due.unwrap().unwrap().first()?.reason;
    let next = anna.next_key(Why::Due(reason), now).unwrap();
    Some(Made::Space(next))
}

fn sent(anna: &mut Anna, made: &Made, now: Stamp) {
    match made {
        Made::Groups(next) => anna.servers_take_keys(next, now),
        Made::Space(next) => anna.servers_take(next, now),
    }
}

/// After a theft the phone makes the keys of the groups and then the key of the space. It keeps no list of what is still to
/// do: that stands in the lists. No old envelope goes, so in between Anna opens everything too.
#[test]
fn the_power_goes_off_after_each_step_and_the_next_start_ends_the_work() {
    for steps in 0..=2 {
        for is_one_more_lost in [false, true] {
            let mut anna = Anna::in_berlin();
            anna.loses_the_laptop(at(200));
            let mut seconds = 210..;
            let mut now = || at(seconds.next().unwrap());
            for _ in 0..steps {
                let next = made(&anna, now()).unwrap();
                sent(&mut anna, &next, now());
            }
            if is_one_more_lost {
                // Made, and the power goes off before it is sent.
                drop(made(&anna, now()));
            }

            let time = now();
            assert!(anna.opens_all(time).newest().is_ok(), "after {steps}");
            let held =
                anna.held(&anna.person[1], time).len() + anna.held(&anna.person[0], time).len();
            assert!(
                held >= 2,
                "after {steps}: both groups have a key that she opens"
            );

            let mut still_to_do = 0;
            while let Some(next) = made(&anna, now()) {
                sent(&mut anna, &next, now());
                still_to_do += 1;
            }
            assert_eq!(steps + still_to_do, 2);
            let time = now();
            assert!(anna.opens(&[&anna.person[0]], time).newest().is_ok());
            assert!(anna.opens(&[&anna.person[1]], time).newest().is_err());
            assert_eq!(anna.held(&anna.person[0], time).len(), 2);
        }
    }
}

#[test]
fn a_change_has_the_keys_of_four_groups_and_the_others_come_next() {
    let mut anna = Anna::with_plans();
    let groups: Vec<GroupId> = (1..=5).map(|n| GroupId::from_bytes([n; 16])).collect();
    for (second, group) in (110..).zip(&groups) {
        let orders = vec![new_group(*group, None), anna.comes_into(*group)];
        anna.orders(orders, at(second));
    }
    assert_eq!(anna.due(at(120)), groups[..4]);
    // Whoever asks for all of them gets as many as fit.
    let next = anna.reads_the_team(at(120), |lists| {
        NextGroupKeys::make(lists, &groups, &mut drawn(26)).unwrap()
    });
    assert_eq!(next.keys().len(), 4);
    assert_eq!(next.change().entries.as_slice().len(), 4);
    anna.servers_take_keys(&next, at(121));
    assert_eq!(anna.due(at(122)), groups[4..]);
}

#[test]
fn a_group_without_people_gets_no_key() {
    let mut anna = Anna::with_plans();
    anna.orders(vec![new_group(SALES, None)], at(110));
    assert!(anna.due(at(111)).is_empty());
    let made = anna.reads_the_team(at(111), |lists| {
        NextGroupKeys::make(lists, &[SALES], &mut drawn(27)).err()
    });
    assert_eq!(made, Some(NoNewKey::NobodyOpens));
}

#[test]
fn the_keys_of_groups_need_a_log_of_now_and_a_device_that_is_in() {
    let mut anna = Anna::in_berlin();
    anna.loses_the_laptop(at(200));
    let log = anna.log(at(300));
    let read = |device, now| TeamJustRead::of(&log, device, now).map(|_| ());
    let ten_minutes = 10 * 60;
    assert_eq!(read(anna.phone(), at(300 + ten_minutes)), Ok(()));
    let old = Err(NoNewKey::ListsOld);
    assert_eq!(read(anna.phone(), at(301 + ten_minutes)), old);
    assert_eq!(read(&anna.laptop, at(300)), Err(NoNewKey::NotIn));
}

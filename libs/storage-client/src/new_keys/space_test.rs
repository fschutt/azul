//! A stolen laptop, and the keys of the space "Plans" afterwards. Every entry here is a real one, signed with real keys.

use std::{collections::BTreeSet, sync::Arc, time::Instant};

use azlin_chain::{LogRecordEnd, Restores, Signed, SignedEnds};
use azlin_keys::strong::{recovery::WayForm, KeyBundle, StrongKeys};
use azlin_known::Read;
use azlin_regbase::{LogName, RecordNumber, RecordPlace, SignerId};
use azlin_seams::{
    sim::Rng, AccountId, AccountKind, ChainSeq, Entropy, EntropyError, Epoch, Hash48, KeyId, SpaceId, Stamp,
};
use azlin_space_log::UpTo;
use azlin_spaces::{
    DueReason, EntryText, GrantRole, GrantTo, HistoryMode, Payer, SpaceKind, SpaceOp,
};
use azlin_teamlog::{TrustedKeys, Wipe};
use azlin_wire::{
    body::Body,
    values::Setting,
    verbs::{
        MissingWrap, SpaceEntry, SpaceRow, TeamChange, TeamEntry, TeamRow, WrapKind, WrappedKey,
    },
};

use super::{
    names::{EntryNames, Name},
    signed, wait_first, Files, JustRead, NextSpaceKey, NoNewKey, Outcome, ReadSoFar, Why, WAIT_MOST,
};
use crate::{
    enroll::{DeviceNote, NewAccount, NewDevice, NewPerson, OwnDevice, SeenCode, TakeOut, Whom, WithKey},
    signed_in::{MemberList, NewSpace, NoSpaceKey, OpensWith, SpaceKeys, TeamLog},
    SpaceEnds,
};

pub(super) const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);

/// The metadata group of the storage, by name only: these tests do not check its signature.
const SIGNER: SignerId = SignerId::from_bytes([9; SignerId::LEN]);

/// The space has no file yet, and no log.
pub(super) const NOTHING_READ: ReadSoFar<'static> = ReadSoFar {
    files: UpTo::Nothing,
    logs: &[],
};
const NO_FILES: Files<'static> = Files {
    read: NOTHING_READ,
    ends: &SpaceEnds::NoLog,
};

/// Random bytes that are the same in each run.
pub(super) struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

pub(super) fn drawn(seed: u64) -> Drawn {
    Drawn(Rng::new(seed))
}

pub(super) fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

pub(super) fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

/// Anna, with a phone and a laptop, and what the servers have.
pub(super) struct Anna {
    pub(super) new: NewAccount,
    pub(super) laptop: OwnDevice,
    /// Her keys, the newest first.
    pub(super) person: Vec<KeyBundle>,
    team: Vec<TeamRow>,
    plans: Vec<SpaceRow>,
    pub(super) wraps: Vec<WrappedKey>,
}

impl Anna {
    /// The phone opens the account and lets the laptop in. The laptop makes "Plans" at 100.
    pub(super) fn with_plans() -> Anna {
        Anna::with_plans_in(AccountKind::Personal)
    }

    pub(super) fn with_plans_in(kind: AccountKind) -> Anna {
        let who = EntryNames::Person {
            name: name("Anna Weiss"),
            mail: Some(name("anna@example.org")),
            device: Some(name("Annas Telefon")),
        };
        let new = NewAccount::draw(kind, &who, at(0), &mut drawn(1)).unwrap();
        let laptop = NewDevice::draw(None, Instant::now(), &mut drawn(2)).unwrap();
        let code = laptop.code(Instant::now()).unwrap();
        let mut anna = Anna {
            person: vec![new.person().duplicate()],
            laptop: laptop.into_own(),
            team: Vec::new(),
            plans: Vec::new(),
            wraps: Vec::new(),
            new,
        };
        let first = anna.new.first_change(WayForm::ForTests, &mut drawn(3));
        let first = first.unwrap();
        anna.wraps.extend_from_slice(first.keys.as_slice());
        anna.team_takes(&first, at(0));
        let note = DeviceNote {
            team: anna.log(at(1)).place().unwrap(),
            spaces: Vec::new(),
        };
        let vouched = SeenCode::new(code).same_words();
        let change = anna.phone_says(at(60), |inside| {
            vouched.let_in(inside, &note, &mut drawn(4)).unwrap()
        });
        anna.team_takes(&change, at(60));

        let log = anna.log(at(100));
        let kind = SpaceKind::Shared;
        let plans = NewSpace::make(PLANS, kind, &log, &anna.laptop, at(100), &mut drawn(5));
        let plans = plans.unwrap();
        anna.wraps.extend_from_slice(plans.change().keys.as_slice());
        anna.plans_takes(plans.change().entry.clone(), at(100));
        anna
    }

    /// The laptop is stolen, and the phone takes it out at 200. Anna has a new key since.
    pub(super) fn after_the_theft() -> Anna {
        let mut anna = Anna::with_plans();
        anna.loses_the_laptop(at(200));
        anna
    }

    pub(super) fn loses_the_laptop(&mut self, now: Stamp) {
        let out = self.phone_says(now, |inside| {
            let whom = Whom::One(self.laptop.id());
            TakeOut::make(inside, whom, Wipe::Keep, &mut drawn(6)).unwrap()
        });
        self.wraps.extend_from_slice(out.change().keys.as_slice());
        self.team_takes(out.change(), now);
        self.person.insert(0, out.person().duplicate());
    }

    pub(super) fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    pub(super) fn phone_says<T>(&self, now: Stamp, says: impl FnOnce(&WithKey<'_>) -> T) -> T {
        let (log, stored) = (self.log(now), std::collections::BTreeSet::new());
        says(&WithKey::of(&log, self.phone(), &self.person[0], &stored, now).unwrap())
    }

    pub(super) fn team_takes(&mut self, change: &TeamChange, time: Stamp) {
        self.log_gets(change.entries.as_slice(), time);
    }

    pub(super) fn log_gets(&mut self, entries: &[TeamEntry], time: Stamp) {
        for entry in entries {
            let seq = ChainSeq::new(self.team.len() as u64);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
    }

    pub(super) fn plans_takes(&mut self, entry: SpaceEntry, time: Stamp) {
        let seq = ChainSeq::new(self.plans.len() as u64);
        self.plans.push(SpaceRow { seq, time, entry });
    }

    /// The phone signs an order about "Plans", and the servers take it.
    pub(super) fn orders_for_plans(&mut self, op: SpaceOp, now: Stamp) {
        let list = self.list(now);
        let place = list.place().unwrap();
        let text = EntryText {
            space: PLANS,
            seq: list.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: self.phone().id(),
            team: self.log(now).place().unwrap(),
            op,
        };
        let entry = signed(&text, self.phone(), &mut drawn(22)).unwrap();
        self.plans_takes(entry, now);
    }

    /// The team log, read to its end with a head that was signed at that time.
    pub(super) fn log(&self, signed: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.new.account(), TrustedKeys::none());
        log.take(&self.team, signed).unwrap();
        log
    }

    /// Every byte about the team that the servers have: the entries with what goes beside them, and the envelopes.
    pub(super) fn all_that_the_servers_have(&self) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        for row in &self.team {
            all.push(row.entry.entry.as_bytes().to_vec());
            if let Setting::Is(names) = &row.entry.names {
                all.push(names.as_bytes().to_vec());
            }
        }
        all.extend(self.wraps.iter().map(|wrap| wrap.envelope.as_bytes().to_vec()));
        all
    }

    /// The same for the member list of "Plans".
    pub(super) fn list(&self, signed: Stamp) -> MemberList {
        let log = self.log(signed);
        let mut list = MemberList::new(PLANS, &log);
        list.take(&self.plans, &log, signed).unwrap();
        list
    }

    /// The keys of "Plans" that somebody opens who has these keys of Anna.
    pub(super) fn opens(&self, person: &[&KeyBundle], now: Stamp) -> SpaceKeys {
        let person = OpensWith::new(self.new.member(), person.iter().copied()).unwrap();
        SpaceKeys::open(self.list(now).state(), &person, &self.wraps, now).unwrap()
    }

    /// The same with every key that Anna has.
    pub(super) fn opens_all(&self, now: Stamp) -> SpaceKeys {
        self.opens(&self.person.iter().collect::<Vec<_>>(), now)
    }

    /// Reads both lists, and lets a device do something with them at once.
    pub(super) fn reads<T>(
        &self,
        me: &OwnDevice,
        now: Stamp,
        does: impl FnOnce(&JustRead<'_>) -> T,
    ) -> Result<T, NoNewKey> {
        let log = self.log(now);
        let lists = JustRead::of(&log, &self.list(now), Arc::new(Restores::new()), me, now)?;
        Ok(does(&lists))
    }

    /// The phone makes the next key of "Plans".
    pub(super) fn next_key(&self, why: Why, now: Stamp) -> Result<NextSpaceKey, NoNewKey> {
        let keys = self.opens_all(now);
        self.reads(self.phone(), now, |lists| {
            let mut ent = drawn(now.as_secs());
            NextSpaceKey::make(lists, &keys, why, &NO_FILES, &mut ent)
        })?
    }

    pub(super) fn servers_take(&mut self, next: &NextSpaceKey, time: Stamp) {
        self.wraps.extend_from_slice(next.change().keys.as_slice());
        self.plans_takes(next.change().entry.clone(), time);
    }
}

pub(super) fn stolen(anna: &Anna) -> Why {
    Why::Due(DueReason::Device {
        account: anna.new.account(),
        member: anna.new.member(),
        device: anna.laptop.id(),
    })
}

/// The id of the key to which something for a person is sealed.
pub(super) fn key_of(person: &KeyBundle) -> KeyId {
    let public = StrongKeys::from_bundle(person).unwrap().public().unwrap();
    KeyId::of_kem(&public.kem)
}

fn missing(person: &KeyBundle) -> MissingWrap {
    MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: key_of(person),
    }
}

/// The number of the key after the first one.
pub(super) fn second() -> Epoch {
    Epoch::FIRST.next().unwrap()
}

#[test]
fn after_a_theft_the_space_has_a_key_that_the_thief_does_not_have() {
    let mut anna = Anna::after_the_theft();
    let due = anna.reads(anna.phone(), at(210), |lists| lists.space_key_due());
    let due = due.unwrap().unwrap();
    let reasons: Vec<Why> = due.iter().map(|due| Why::Due(due.reason)).collect();
    assert!(reasons.contains(&stolen(&anna)), "{reasons:?}");

    let next = anna.next_key(stolen(&anna), at(210)).unwrap();
    assert_eq!(next.outcome(&anna.list(at(210))), Outcome::NotThere);
    assert!(next.later().is_empty());
    assert!(next.change().write().is_ok(), "it fits into a message");
    let sealed = next.change().keys.as_slice().iter();
    let sealed: Vec<_> = sealed
        .map(|wrap| (wrap.kind, wrap.epoch, wrap.recipient))
        .collect();
    let newest = key_of(&anna.person[0]);
    assert_eq!(sealed.len(), 2, "the link, and one for Anna: {sealed:?}");
    assert!(sealed.contains(&(WrapKind::SpaceKey, second(), newest)));
    assert!(sealed
        .iter()
        .any(|(kind, epoch, _)| (*kind, *epoch) == (WrapKind::Older, Epoch::FIRST)));

    anna.servers_take(&next, at(211));
    assert_eq!(next.outcome(&anna.list(at(212))), Outcome::Counts);
    // With her newest key alone Anna opens both keys of the space, the first one through the link.
    let keys = anna.opens(&[&anna.person[0]], at(212));
    assert_eq!(keys.newest().unwrap().key_id(), next.key().key_id());
    assert!(matches!(keys.numbered(Epoch::FIRST), Read::Known(_)));
    // The thief has the laptop with the key that Anna had before.
    let thief = anna.opens(&[&anna.person[1]], at(212));
    let not_given = NoSpaceKey::NotGiven { epoch: second() };
    assert_eq!(thief.newest().err(), Some(not_given));

    let due = anna.reads(anna.phone(), at(212), |lists| lists.space_key_due());
    assert_eq!(due.unwrap(), Ok(Vec::new()));
}

/// The phone was off when key 2 was made. It still has key 1, and nobody has sealed key 2 to it. With key 1 it would write
/// for the thief, and by key 1 it would make a third key that nobody can put in order.
#[test]
fn a_device_that_missed_a_new_key_is_told_so_and_writes_nothing() {
    let mut anna = Anna::after_the_theft();
    let from_before = anna.opens_all(at(205));
    assert!(from_before.newest().is_ok());
    let next = anna.next_key(stolen(&anna), at(210)).unwrap();
    let wraps = anna.wraps.clone();
    anna.servers_take(&next, at(211));
    anna.wraps = wraps;

    let missed = NoSpaceKey::NotGiven { epoch: second() };
    let now = at(220);
    // What it reads now says so before it writes a file.
    let reads = anna.opens_all(now);
    assert_eq!(reads.newest().err(), Some(missed));
    // So does every function that seals, also when the app still holds what it opened before.
    for keys in [&reads, &from_before] {
        let made = anna.reads(anna.phone(), now, |lists| {
            NextSpaceKey::make(lists, keys, Why::Wanted, &NO_FILES, &mut drawn(8))
        });
        assert_eq!(made.unwrap().err(), Some(NoNewKey::NotMine(missed)));
        let given = anna.reads(anna.phone(), now, |lists| {
            let missing = [missing(&anna.person[0])];
            lists.space_keys_for_others(keys, &missing, &mut drawn(9))
        });
        assert_eq!(given.unwrap().err(), Some(NoNewKey::NotMine(missed)));
    }
}

/// A server names somebody who misses the key. That is no proof that he may have it.
#[test]
fn a_key_goes_only_to_somebody_whom_the_lists_name() {
    let mut anna = Anna::after_the_theft();
    let next = anna.next_key(stolen(&anna), at(210)).unwrap();
    anna.servers_take(&next, at(211));
    let keys = anna.opens_all(at(212));
    let gives = |missing: &[MissingWrap]| {
        let given = anna.reads(anna.phone(), at(212), |lists| {
            lists.space_keys_for_others(&keys, missing, &mut drawn(9))
        });
        given.unwrap().unwrap()
    };
    let (anna_now, thief) = (missing(&anna.person[0]), missing(&anna.person[1]));
    assert!(gives(&[]).is_empty());
    assert!(gives(&[thief]).is_empty());
    let given = gives(&[thief, anna_now]);
    assert_eq!(given.len(), 1);
    let [wrap] = given[0].keys.as_slice() else {
        panic!("one envelope: {given:?}");
    };
    assert_eq!(
        (wrap.kind, wrap.recipient),
        (WrapKind::SpaceKey, anna_now.recipient)
    );
    assert_eq!(wrap.epoch, second());
}

#[test]
fn no_key_is_sealed_by_a_list_that_is_older_than_ten_minutes() {
    let anna = Anna::after_the_theft();
    let restores = Arc::new(Restores::new());
    let read = |team: u64, plans: u64, now: u64| {
        let (log, list) = (anna.log(at(team)), anna.list(at(plans)));
        JustRead::of(&log, &list, restores.clone(), anna.phone(), at(now)).map(|_| ())
    };
    let ten_minutes = 10 * 60;
    assert_eq!(read(300, 300, 300 + ten_minutes), Ok(()));
    let old = Err(NoNewKey::ListsOld);
    assert_eq!(read(300, 301, 301 + ten_minutes), old, "the team log");
    assert_eq!(read(301, 300, 301 + ten_minutes), old, "the member list");
    // A clock of the servers was wrong. A list from next week would be new until then.
    let next_week = 7 * 24 * 60 * 60;
    assert_eq!(read(next_week, 300, 300), old);

    // A list that was never read says nothing about anybody.
    let (log, never) = (
        anna.log(at(300)),
        MemberList::new(PLANS, &anna.log(at(300))),
    );
    let read = JustRead::of(&log, &never, restores, anna.phone(), at(300));
    assert_eq!(read.map(|_| ()), old);
}

#[test]
fn a_device_that_is_out_makes_no_key() {
    let anna = Anna::after_the_theft();
    let by_the_thief = anna.reads(&anna.laptop, at(210), |_| ());
    assert_eq!(by_the_thief, Err(NoNewKey::NotIn));
}

/// "Plans" is a space of another company, and Anna is a guest in it. Her team log names her colleagues. If it decided who is in,
/// all of them would get the key of the other company.
#[test]
fn a_guest_makes_no_key_for_the_space_of_another_company() {
    let anna = Anna::after_the_theft();
    let log = anna.log(at(210));
    let other_company = AccountId::from_bytes([0x77; 16]);
    let list = MemberList::of_another(PLANS, other_company, Hash48::from_bytes([1; 48]));
    let read = JustRead::of(&log, &list, Arc::new(Restores::new()), anna.phone(), at(210));
    assert_eq!(read.map(|_| ()), Err(NoNewKey::NotIn));
}

/// "Plans" shows older files to newcomers or not, and Bob, who was never in it, is its new manager. He has got no key.
fn with_bob_as_manager(history: HistoryMode) -> (Anna, NewPerson) {
    let mut anna = Anna::with_plans_in(AccountKind::Family);
    let bob = anna.lets_bob_in(at(110));
    anna.orders_for_plans(SpaceOp::History { mode: history }, at(120));
    let named = SpaceOp::Grant {
        to: GrantTo::Member(bob.invitation().member),
        role: GrantRole::Manager,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    anna.orders_for_plans(named, at(130));
    (anna, bob)
}

fn opens_as(bob: &NewPerson, anna: &Anna, now: Stamp) -> SpaceKeys {
    let person = OpensWith::new(bob.invitation().member, [bob.person()]).unwrap();
    SpaceKeys::open(anna.list(now).state(), &person, &anna.wraps, now).unwrap()
}

/// What is older is not for Bob, and he is the one who has to make the next key.
#[test]
fn a_new_manager_makes_the_next_key_where_newcomers_see_nothing_older() {
    let (mut anna, bob) = with_bob_as_manager(HistoryMode::Forward);
    let keys = opens_as(&bob, &anna, at(140));
    let not_given = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    assert_eq!(keys.newest().err(), Some(not_given));
    let next = anna.reads(bob.first_device(), at(140), |lists| {
        let due = lists.space_key_due().unwrap();
        let why = Why::Due(due.first().unwrap().reason);
        NextSpaceKey::make(lists, &keys, why, &NO_FILES, &mut drawn(50))
    });
    let next = next.unwrap().unwrap();
    assert_eq!(next.key().epoch, second());
    assert_eq!(next.key().dedup_epoch(), second(), "all of it is new");
    let sealed = next.change().keys.as_slice().iter();
    let sealed: BTreeSet<_> = sealed.map(|wrap| (wrap.kind, wrap.recipient)).collect();
    let whom = [&anna.person[0], bob.person()].map(|person| (WrapKind::SpaceKey, key_of(person)));
    assert_eq!(sealed, BTreeSet::from(whom), "one for each, and no link");

    anna.servers_take(&next, at(141));
    assert_eq!(next.outcome(&anna.list(at(142))), Outcome::Counts);
    let his = opens_as(&bob, &anna, at(142));
    assert_eq!(his.newest().unwrap().key_id(), next.key().key_id());
    assert!(matches!(his.numbered(Epoch::FIRST), Read::NotThere));
    // Anna was there before, so she reads on in both.
    let hers = anna.opens_all(at(142));
    assert_eq!(hers.newest().unwrap().key_id(), next.key().key_id());
    assert!(matches!(hers.numbered(Epoch::FIRST), Read::Known(_)));
    let due = anna.reads(anna.phone(), at(142), |lists| lists.space_key_due());
    assert_eq!(due.unwrap(), Ok(Vec::new()));
}

/// Without key 1 no link can be made to it, and whoever comes later would find the older files closed. So Bob waits until
/// somebody has sealed key 1 to him.
#[test]
fn a_new_manager_makes_no_key_that_would_close_the_older_files() {
    let (anna, bob) = with_bob_as_manager(HistoryMode::Full);
    let keys = opens_as(&bob, &anna, at(140));
    let made = anna.reads(bob.first_device(), at(140), |lists| {
        NextSpaceKey::make(lists, &keys, Why::Wanted, &NO_FILES, &mut drawn(50))
    });
    let not_given = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    assert_eq!(made.unwrap().err(), Some(NoNewKey::NotMine(not_given)));
}

/// Newcomers see nothing older in "Plans", but Anna is no newcomer: key 1 is for her, and it has not come. If she made key 2 now,
/// nobody would seal key 1 to her any more.
#[test]
fn whoever_waits_for_the_newest_key_does_not_make_the_next_one_over_it() {
    let (mut anna, _bob) = with_bob_as_manager(HistoryMode::Forward);
    anna.wraps.clear();
    let not_given = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    let made = anna.next_key(Why::Wanted, at(140));
    assert_eq!(made.err(), Some(NoNewKey::NotMine(not_given)));
}

/// When somebody is out, a new name for each piece would mean that every file is uploaded again.
#[test]
fn only_a_person_who_asks_for_it_gives_the_pieces_of_files_new_names() {
    let anna = Anna::after_the_theft();
    let pieces = |why| anna.next_key(why, at(210)).unwrap().key().dedup_epoch();
    assert_eq!(pieces(stolen(&anna)), Epoch::FIRST);
    assert_eq!(pieces(Why::Wanted), second());
}

#[test]
fn the_ends_of_the_logs_are_of_this_space_and_of_now() {
    let anna = Anna::after_the_theft();
    let keys = anna.opens_all(at(210));
    let makes = |space: SpaceId, signed: Stamp, now: Stamp| {
        let ends = SignedEnds {
            account: anna.new.account(),
            space,
            at: signed,
            ends: Vec::new(),
        };
        // Whoever reads it from a server checks the signature first.
        let ends = SpaceEnds::Signed(Signed::new(ends, SIGNER, vec![7; 64]).unwrap());
        let files = Files {
            read: NOTHING_READ,
            ends: &ends,
        };
        let made = anna.reads(anna.phone(), now, |lists| {
            NextSpaceKey::make(lists, &keys, stolen(&anna), &files, &mut drawn(7))
        });
        made.unwrap().map(|next| next.change().ends.clone())
    };
    let good = makes(PLANS, at(205), at(210));
    assert!(matches!(good, Ok(Setting::Is(_))), "{good:?}");
    let other = SpaceId::from_bytes([0x52; 16]);
    assert_eq!(makes(other, at(205), at(210)), Err(NoNewKey::EndsOld));
    assert_eq!(makes(PLANS, at(205), at(900)), Err(NoNewKey::EndsOld));
}

/// Anna has read the conversation up to message 40. When the table ends it at 38, or at another message 40, somebody wants
/// messages to count for nobody, and Anna's phone puts no name under that.
#[test]
fn the_ends_are_not_behind_what_this_device_has_read() {
    let anna = Anna::after_the_theft();
    let keys = anna.opens_all(at(210));
    let end = |number: u64, hash: u8| LogRecordEnd {
        log: LogName::from_bytes([0x10; 16]),
        end: RecordPlace {
            number: RecordNumber::new(number).unwrap(),
            running: Hash48::from_bytes([hash; 48]),
        },
    };
    let makes = |ends: &SpaceEnds| {
        let read = ReadSoFar {
            files: UpTo::Nothing,
            logs: &[end(40, 1)],
        };
        let files = Files { read, ends };
        let made = anna.reads(anna.phone(), at(210), |lists| {
            NextSpaceKey::make(lists, &keys, stolen(&anna), &files, &mut drawn(7))
        });
        made.unwrap().map(|_next| ())
    };
    let table = |ends: Vec<LogRecordEnd>| {
        let ends = SignedEnds {
            account: anna.new.account(),
            space: PLANS,
            at: at(205),
            ends,
        };
        SpaceEnds::Signed(Signed::new(ends, SIGNER, vec![7; 64]).unwrap())
    };
    assert_eq!(makes(&table(vec![end(40, 1)])), Ok(()));
    // Ben has written since.
    assert_eq!(makes(&table(vec![end(41, 2)])), Ok(()));
    let differs = Err(NoNewKey::EndsDiffer);
    assert_eq!(makes(&table(vec![end(38, 3)])), differs);
    assert_eq!(makes(&table(vec![end(40, 2)])), differs);
    assert_eq!(makes(&table(Vec::new())), differs);
    assert_eq!(makes(&SpaceEnds::NoLog), differs);
}

/// The head of the team log is from 202, and at 205 somebody wrote into the member list. The own entry stands behind that one
/// and has no earlier time.
#[test]
fn an_entry_that_is_newer_than_the_head_of_the_team_log_holds_up_no_key() {
    let mut anna = Anna::after_the_theft();
    let full = HistoryMode::Full;
    anna.orders_for_plans(SpaceOp::History { mode: full }, at(205));
    let (log, list) = (anna.log(at(202)), anna.list(at(205)));
    let restores = Arc::new(Restores::new());
    let lists = JustRead::of(&log, &list, restores, anna.phone(), at(206)).unwrap();
    let keys = anna.opens_all(at(206));
    let next = NextSpaceKey::make(&lists, &keys, stolen(&anna), &NO_FILES, &mut drawn(7));
    assert_eq!(next.unwrap().key().epoch, second());
}

/// A key that is sealed here has to fit into a message.
#[test]
fn an_envelope_is_as_long_here_as_on_the_way() {
    let sealed = azlin_keys::strong::space::ENVELOPE_MOST;
    assert_eq!(u32::try_from(sealed), Ok(azlin_wire::limits::ENVELOPE_MOST));
}

#[test]
fn nobody_waits_for_longer_than_ten_minutes() {
    struct Always(u8);
    impl Entropy for Always {
        fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
            out.fill(self.0);
            Ok(())
        }
    }
    assert_eq!(wait_first(&mut Always(0)), Ok(std::time::Duration::ZERO));
    assert_eq!(wait_first(&mut Always(0xff)), Ok(WAIT_MOST));
    assert_ne!(wait_first(&mut drawn(1)), wait_first(&mut drawn(2)));
}

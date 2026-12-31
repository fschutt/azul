//! The rounds with a storage that the test plays. It keeps what it gets, and it lies when a test asks for it.

use std::{
    future::Future,
    mem,
    sync::{Mutex, PoisonError},
};

use azlin_chain::ChainRefusal;
use azlin_keys::strong::space::{first_space_key, OlderKey};
use azlin_seams::{AccountId, ChainSeq, Epoch, SpaceId, Stamp};
use azlin_spaces::{SpaceOpName, SpaceRefusal, TableName};
use azlin_wire::{
    claimed::Claimed,
    refuse,
    verbs::{
        GuestPlaces, KeyOf, MissingWrap, NewWraps, SpaceChange, TeamChange, WrapAt, WrapKind,
        WrappedKey,
    },
};

use super::{
    due::due_by,
    round::{round_of_groups, round_of_space, somebody_else_makes_it},
    sealed,
    servers::Servers,
    space_test::{at, drawn, second, Anna, NOTHING_READ, PLANS},
    NextGroupKeys, NextSpaceKey, NoNewKey, NotKept, Round, Why,
};
use crate::{
    signed_in::{BadList, WhyNot},
    Lost, NotDone, SpaceEnds,
};

/// What the storage says when it is asked who misses a key.
enum Misses {
    Nobody,
    /// "A newer key is there."
    Conflict,
    NoAnswer,
}

/// What the storage got since it was asked the last time.
#[derive(Default)]
struct Got {
    wraps: Vec<WrappedKey>,
    damaged: Vec<WrapAt>,
    spaces: Vec<SpaceChange>,
    teams: Vec<TeamChange>,
}

struct Storage {
    misses: Misses,
    got: Mutex<Got>,
}

impl Storage {
    fn that_says(misses: Misses) -> Storage {
        Storage {
            misses,
            got: Mutex::default(),
        }
    }

    fn gets(&self, what: impl FnOnce(&mut Got)) {
        what(&mut self.got.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn got(&self) -> Got {
        let mut all = Got::default();
        self.gets(|got| all = mem::take(got));
        all
    }
}

impl Servers for Storage {
    async fn missing(&self, _of: KeyOf, _key: Epoch) -> Result<Vec<MissingWrap>, NotDone> {
        match self.misses {
            Misses::Nobody => Ok(Vec::new()),
            Misses::Conflict => {
                let with = refuse::Lost::KeyEpoch { epoch: second() };
                let conflict = refuse::Conflict { with };
                Err(NotDone::Refused(Claimed::of(conflict.into())))
            }
            Misses::NoAnswer => Err(NotDone::NoAnswer(Lost::Late)),
        }
    }

    async fn ends(&self, _account: AccountId, _space: SpaceId) -> Result<SpaceEnds, NotDone> {
        Ok(SpaceEnds::NoLog)
    }

    async fn guests_of_key(
        &self,
        _space: SpaceId,
        _key: Epoch,
        _named: &TableName,
    ) -> Result<Option<GuestPlaces>, NotDone> {
        Ok(None)
    }

    async fn add(&self, wraps: &NewWraps) -> Result<(), NotDone> {
        self.gets(|got| {
            got.wraps.extend_from_slice(wraps.keys.as_slice());
            got.damaged.extend_from_slice(wraps.damaged.as_slice());
        });
        Ok(())
    }

    async fn change_space(&self, next: &NextSpaceKey) -> Result<(), NotDone> {
        self.gets(|got| got.spaces.push(next.change().clone()));
        Ok(())
    }

    async fn change_team(&self, next: &NextGroupKeys) -> Result<(), NotDone> {
        self.gets(|got| got.teams.push(next.change().clone()));
        Ok(())
    }
}

/// Here every answer is there at once, so nobody waits.
fn run<T>(round: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    runtime.unwrap().block_on(round)
}

impl Anna {
    /// One round of the phone over "Plans", with every key that Anna has.
    fn goes_round_plans(&self, storage: &Storage, now: Stamp) -> Result<Round, NotKept> {
        let keys = self.opens_all(now);
        let round = self.reads(self.phone(), now, |lists| {
            let mut ent = drawn(60);
            let due = run(due_by(storage, lists)).unwrap();
            run(round_of_space(
                storage,
                lists,
                &keys,
                &due,
                &NOTHING_READ,
                &mut ent,
            ))
        });
        round.unwrap()
    }

    /// The same over her groups.
    fn goes_round_her_groups(&self, storage: &Storage, now: Stamp) -> Result<Round, NotKept> {
        let person = self.with(&self.person[0], now);
        self.reads_the_team(now, |lists| {
            run(round_of_groups(storage, lists, &person, &mut drawn(61)))
        })
    }

    /// What the storage got counts from now on.
    fn servers_have(&mut self, got: Got, time: Stamp) {
        for change in got.teams {
            self.team_takes(&change, time);
            self.wraps.extend(change.keys.into_vec());
        }
        for change in got.spaces {
            self.plans_takes(change.entry, time);
            self.wraps.extend(change.keys.into_vec());
        }
        self.wraps.extend(got.wraps);
    }
}

/// The laptop is stolen, and the phone asks a server that helps the thief. That the key is due stands in the signed lists, so the
/// server cannot keep it from the phone.
#[test]
fn no_answer_of_a_server_holds_up_a_new_key() {
    for misses in [Misses::Conflict, Misses::NoAnswer] {
        let mut anna = Anna::after_the_theft();
        let storage = Storage::that_says(misses);
        let round = anna.goes_round_plans(&storage, at(210));
        assert!(matches!(round, Ok(Round::ReadAgain)), "{round:?}");
        anna.servers_have(storage.got(), at(211));
        let keys = anna.opens(&[&anna.person[0]], at(212));
        assert_eq!(keys.newest().unwrap().epoch, second());
    }
}

#[test]
fn the_caller_hears_of_a_step_that_failed_and_not_of_a_newer_key() {
    let anna = Anna::with_plans();
    let goes = |misses| anna.goes_round_plans(&Storage::that_says(misses), at(120));
    assert!(matches!(goes(Misses::Nobody), Ok(Round::Done)));
    assert!(matches!(goes(Misses::Conflict), Ok(Round::Done)));
    let late = goes(Misses::NoAnswer);
    let is_late = matches!(late, Err(NotKept::Asked(NotDone::NoAnswer(Lost::Late))));
    assert!(is_late, "{late:?}");
}

/// Only a person who does not manage the space leaves the key to somebody else. A clock that runs backwards is a fault, and
/// whoever took it for the same thing would believe that no key is due.
#[test]
fn a_refusal_counts_as_done_only_for_whoever_does_not_manage() {
    let refused = |why| {
        let at = ChainSeq::MIN;
        somebody_else_makes_it(&NoNewKey::Refused(BadList::Entry { at, why }))
    };
    let op = SpaceOpName::Rekey;
    assert!(refused(SpaceRefusal::NotAManager { op }.into()));
    let backwards = ChainRefusal::StampBackwards;
    assert!(!refused(SpaceRefusal::Chain(backwards).into()));
    assert!(!refused(SpaceRefusal::KeyIdReused.into()));
    assert!(!refused(WhyNot::NoEntry));
}

/// A program on a computer that manages "Plans" makes key 2, and what it seals to key 2 as "key 1" is another key. Whoever comes in
/// later has key 3 alone. From key 3 the links lead to key 2 and no further.
#[test]
fn a_link_that_is_rubbish_is_made_again_for_the_next_key() {
    let mut anna = Anna::with_plans();
    let next = anna.next_key(Why::Wanted, at(110)).unwrap();
    anna.servers_take(&next, at(111));
    let keys = anna.opens_all(at(112));
    let other = first_space_key(&PLANS, &mut drawn(51)).unwrap();
    let rubbish = anna.reads(anna.phone(), at(112), |lists| {
        let (newest, link) = (keys.newest().unwrap(), OlderKey::Linked(&other));
        sealed(lists, newest, link, Vec::new(), &mut drawn(52))
    });
    anna.wraps.retain(|wrap| wrap.kind != WrapKind::Older);
    anna.wraps.extend(rubbish.unwrap().unwrap());

    // The place of the link from key 2 is taken, and the servers leave what lies there.
    let storage = Storage::that_says(Misses::Nobody);
    let round = anna.goes_round_plans(&storage, at(115));
    assert!(matches!(round, Ok(Round::Done)), "{round:?}");
    assert!(storage.got().wraps.is_empty());

    let next = anna.next_key(Why::Wanted, at(120)).unwrap();
    let third = next.key().epoch;
    anna.servers_take(&next, at(121));
    let round = anna.goes_round_plans(&storage, at(122));
    assert!(matches!(round, Ok(Round::Done)), "{round:?}");
    let again = storage.got().wraps;
    let names: Vec<_> = again.iter().map(|wrap| (wrap.kind, wrap.epoch)).collect();
    assert_eq!(names, [(WrapKind::Older, Epoch::FIRST)]);

    // With this link there is no more to do.
    anna.wraps.extend(again.clone());
    let round = anna.goes_round_plans(&storage, at(124));
    assert!(matches!(round, Ok(Round::Done)), "{round:?}");
    assert!(storage.got().wraps.is_empty());

    // What somebody gets who comes in now: key 3, and the links.
    let kinds = |wrap: &WrappedKey| wrap.kind == WrapKind::Older || wrap.epoch == third;
    anna.wraps.retain(kinds);
    assert_eq!(anna.opens_all(at(125)).missing_from(), None);
    anna.wraps
        .retain(|wrap| again.iter().all(|link| link.at() != wrap.at()));
    let missing = anna.opens_all(at(125)).missing_from();
    assert_eq!(missing, Some(Epoch::FIRST));
}

/// One step of a program that goes round: first the groups, because the key of a space is sealed to theirs, and then "Plans".
/// `None`: there is no step any more.
fn next_step(anna: &Anna, now: Stamp) -> Option<Got> {
    let storage = Storage::that_says(Misses::Nobody);
    let round = match anna.goes_round_her_groups(&storage, now).unwrap() {
        Round::ReadAgain => Round::ReadAgain,
        Round::Done => anna.goes_round_plans(&storage, now).unwrap(),
    };
    match round {
        Round::ReadAgain => Some(storage.got()),
        Round::Done => None,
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
                let got = next_step(&anna, now()).unwrap();
                anna.servers_have(got, now());
            }
            if is_one_more_lost {
                // Made, and the power goes off before the servers have it.
                drop(next_step(&anna, now()));
            }

            let time = now();
            assert!(anna.opens_all(time).newest().is_ok(), "after {steps}");
            let (new, old) = (&anna.person[0], &anna.person[1]);
            assert_eq!(anna.held(old, time).len(), 2, "after {steps}");
            // Her new key opens the groups as soon as they have new keys too.
            let with_the_new = if steps == 0 { 0 } else { 2 };
            assert_eq!(anna.held(new, time).len(), with_the_new, "after {steps}");

            let mut still_to_do = 0;
            while let Some(got) = next_step(&anna, now()) {
                anna.servers_have(got, now());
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

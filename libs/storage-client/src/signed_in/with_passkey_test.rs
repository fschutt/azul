//! Anna shares her space "Plans", and makes Bob a manager of it with her passkey. The people are those of `company_test.rs`.

use std::{slice, sync::Arc};

use azlin_chain::Restores;
use azlin_keys::strong::KeyBundle;
use azlin_seams::{AccountKind, ChainSeq, MemberId, SpaceId, Stamp};
use azlin_spaces::{SpaceKind, Takes};
use azlin_webauthn::PasskeyAnswer;
use azlin_wire::verbs::{SpaceRow, WrappedKey};

use super::{Confirmed, NoOrder, RightChange, RightToConfirm, SharedWith};
use crate::{
    enroll::{
        company_test::{at, drawn, Company, Passkey, ANNAS, A_STRANGERS, BOBS, DAY, LATER},
        OwnDevice, ToAsk,
    },
    new_keys::JustRead,
    signed_in::{MemberList, NewSpace, OpensWith, RightStands, SharedAs, SpaceKeys},
};

const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);

/// The company, and what the servers have of "Plans".
struct Plans {
    company: Company,
    rows: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

impl Plans {
    fn new() -> Plans {
        let company = Company::of(AccountKind::Team);
        let (now, kind) = (at(LATER), SpaceKind::Shared);
        let log = company.servers.log(now);
        let new = NewSpace::make(PLANS, kind, &log, company.phone(), now, &mut drawn(70));
        let new = new.unwrap();
        let first = SpaceRow {
            seq: ChainSeq::MIN,
            time: now,
            entry: new.change().entry.clone(),
        };
        Plans {
            company,
            rows: vec![first],
            wraps: new.change().keys.as_slice().to_vec(),
        }
    }

    fn bob(&self) -> SharedWith {
        SharedWith::Member(self.company.bob.invitation().member)
    }

    fn carol(&self) -> SharedWith {
        SharedWith::Member(self.company.carol.invitation().member)
    }

    fn list(&self, now: Stamp) -> MemberList {
        let log = self.company.servers.log(now);
        let mut list = MemberList::new(PLANS, &log);
        list.take(&self.rows, &log, now).unwrap();
        list
    }

    /// Reads both lists, and lets the device do something with them at once.
    fn reads<T>(&self, on: &OwnDevice, now: Stamp, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let (log, list) = (self.company.servers.log(now), self.list(now));
        does(&JustRead::of(&log, &list, Arc::new(Restores::new()), on, now).unwrap())
    }

    fn opens(&self, member: MemberId, person: &KeyBundle, now: Stamp) -> SpaceKeys {
        let person = OpensWith::new(member, [person]).unwrap();
        SpaceKeys::open(self.list(now).state(), &person, &self.wraps, now).unwrap()
    }

    fn annas_keys(&self, now: Stamp) -> SpaceKeys {
        let anna = &self.company.anna;
        self.opens(anna.member(), anna.person(), now)
    }

    /// Anna wants to share "Plans" on her phone.
    fn gives(&self, to: SharedWith, role: SharedAs, now: Stamp) -> RightChange {
        let keys = self.annas_keys(now);
        self.reads(self.company.phone(), now, |lists| {
            RightChange::gives(lists, &keys, to, role, &mut drawn(71)).unwrap()
        })
    }

    /// Anna wants to make somebody a manager. Her phone has signed that, and asks her.
    fn manages(&self, whom: SharedWith, now: Stamp) -> RightToConfirm {
        let gives = self.gives(whom, SharedAs::Manager, now);
        assert!(matches!(gives.needs, Takes::PasskeyOrWait { .. }));
        assert!(gives.keys.is_empty(), "nobody has said yes");
        self.reads(self.company.phone(), now, |lists| {
            gives.to_confirm(lists, &mut drawn(72)).unwrap().unwrap()
        })
    }

    fn answered(
        &self,
        asked: &RightToConfirm,
        answer: PasskeyAnswer,
        now: Stamp,
    ) -> Result<Confirmed, NoOrder> {
        let keys = self.annas_keys(now);
        self.reads(self.company.phone(), now, |lists| {
            asked.answered(lists, &keys, answer, &mut drawn(73))
        })
    }

    fn takes(&mut self, confirmed: &Confirmed, now: Stamp) {
        let row = SpaceRow {
            seq: confirmed.place.seq,
            time: now,
            entry: confirmed.change.entry.clone(),
        };
        let log = self.company.servers.log(now);
        self.list(now)
            .take(slice::from_ref(&row), &log, now)
            .unwrap();
        self.rows.push(row);
        self.wraps
            .extend_from_slice(confirmed.change.keys.as_slice());
    }

    fn stands(&self, whom: SharedWith, now: Stamp) -> RightStands {
        RightStands::of(self.list(now).state(), whom)
    }
}

/// What the system gives back when the owner of this passkey puts a finger on it.
fn finger(passkey: Passkey, asked: &RightToConfirm) -> PasskeyAnswer {
    let proof = passkey.says_yes_to(&asked.hash);
    PasskeyAnswer {
        passkey: proof.passkey.as_bytes().to_vec(),
        client_data: proof.client_data.as_bytes().to_vec(),
        auth_data: proof.authenticator_data.as_bytes().to_vec(),
        signature: proof.signature.as_bytes().to_vec(),
    }
}

#[test]
fn a_manager_whom_a_finger_confirms_counts_at_once_and_has_his_key() {
    let mut plans = Plans::new();
    let now = at(LATER + 60);
    let asked = plans.manages(plans.bob(), now);
    assert_eq!(
        (asked.whom(), asked.until()),
        (plans.bob(), at(LATER + 60 + DAY))
    );
    let to_ask = plans.reads(plans.company.phone(), now, |lists| {
        asked.to_ask(lists).unwrap()
    });
    let ToAsk::Her(question) = to_ask else {
        panic!("{to_ask:?}");
    };
    assert_eq!(question.party, "azlin.io");
    assert_eq!(question.challenge, asked.hash.as_bytes());
    assert_eq!(question.may_answer, [ANNAS.id().as_bytes()]);

    let confirmed = plans.answered(&asked, finger(ANNAS, &asked), now).unwrap();
    plans.takes(&confirmed, now);
    assert_eq!(
        plans.stands(plans.bob(), now),
        RightStands::Counts(SharedAs::Manager)
    );
    let bob = &plans.company.bob;
    let his = plans.opens(bob.invitation().member, bob.person(), now);
    assert!(his.newest().is_ok());
}

/// The entry goes to the servers only when her own passkey has said yes to exactly this one.
#[test]
fn a_finger_on_something_else_gives_no_key() {
    let plans = Plans::new();
    let now = at(LATER + 60);
    let asked = plans.manages(plans.bob(), now);
    for passkey in [BOBS, A_STRANGERS] {
        let refused = plans.answered(&asked, finger(passkey, &asked), now);
        assert_eq!(refused.unwrap_err(), NoOrder::AnotherPasskey);
    }

    // Anna has said yes to Bob, and a program shows her answer beside Carol.
    let carol = plans.manages(plans.carol(), now);
    let refused = plans.answered(&carol, finger(ANNAS, &asked), now);
    assert_eq!(refused.unwrap_err(), NoOrder::AnotherPasskey);
}

/// While Anna looks for her key, somebody else writes into the list. Her yes belongs to one place, so she is asked again.
#[test]
fn an_answer_is_good_only_behind_the_entry_that_she_saw() {
    let mut plans = Plans::new();
    let now = at(LATER + 60);
    let asked = plans.manages(plans.bob(), now);
    let carol = plans.manages(plans.carol(), now);
    let faster = plans.answered(&carol, finger(ANNAS, &carol), now).unwrap();
    plans.takes(&faster, now);

    let refused = plans.answered(&asked, finger(ANNAS, &asked), at(LATER + 120));
    assert_eq!(refused.unwrap_err(), NoOrder::ListMoved);
    assert!(!asked.is_in(&plans.list(now)));
    // The same answer comes for an entry that is in already, so a program looks for that first.
    let again = plans.answered(&carol, finger(ANNAS, &carol), at(LATER + 120));
    assert_eq!(again.unwrap_err(), NoOrder::ListMoved);
    assert!(carol.is_in(&plans.list(now)));
}

/// An editor counts at once, so nobody is asked. Carol has set up no passkey, so she hears that the order waits.
#[test]
fn nobody_is_asked_when_it_changes_nothing_or_when_she_has_no_passkey() {
    let mut plans = Plans::new();
    let now = at(LATER + 60);
    let editor = plans.gives(plans.bob(), SharedAs::Editor, now);
    let asks = plans.reads(plans.company.phone(), now, |lists| {
        editor.to_confirm(lists, &mut drawn(75)).unwrap()
    });
    assert!(asks.is_none());

    let carol = plans.manages(plans.carol(), now);
    let confirmed = plans.answered(&carol, finger(ANNAS, &carol), now).unwrap();
    plans.takes(&confirmed, now);
    let carol = &plans.company.carol;
    let hers = plans.opens(carol.invitation().member, carol.person(), now);
    let (bob, role) = (plans.bob(), SharedAs::Manager);
    let to_ask = plans.reads(plans.company.carols(), now, |lists| {
        let gives = RightChange::gives(lists, &hers, bob, role, &mut drawn(76)).unwrap();
        let asked = gives.to_confirm(lists, &mut drawn(77)).unwrap().unwrap();
        asked.to_ask(lists).unwrap()
    });
    assert_eq!(to_ask, ToAsk::SheHasNone);
}

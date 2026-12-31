//! Two administrators give a space a new manager. The people are those of `company_test.rs`: Anna is the owner, Bob is an
//! administrator, and Carol is a member. Every entry here is a real one, signed with real keys.

use std::sync::Arc;

use azlin_chain::Restores;
use azlin_enroll::squares::{cut, NoRow, NoSquare, What};
use azlin_seams::{AccountKind, ChainSeq, MemberId, SpaceId, Stamp};
use azlin_spaces::{GrantRole, Grantee, HistoryMode, SpaceKind, SpaceOpName, SpaceRefusal};
use azlin_wire::{
    body::Body,
    verbs::{SpaceEntry, SpaceRow},
};

use super::{names_manager, NewManager, NotNamed, SentManager};
use crate::{
    enroll::{
        company_test::{at, drawn, Company, Passkey, ANNAS, A_STRANGERS, BOBS, DAY, LATER},
        remove_member, Needs, OwnDevice, Sooner,
    },
    new_keys::JustRead,
    signed_in::{
        orders::{set_history, NoOrder},
        MemberList, NewSpace,
    },
};

const PLANS: SpaceId = SpaceId::from_bytes([0x51; 16]);

/// The company, and the member list of "Plans" as the servers have it.
struct Plans {
    company: Company,
    rows: Vec<SpaceRow>,
}

impl Plans {
    /// Carol has made "Plans", and she alone manages it.
    fn of_carol(kind: AccountKind) -> Plans {
        let company = Company::of(kind);
        let now = at(LATER);
        let log = company.servers.log(now);
        let carols = company.carols();
        let made = NewSpace::make(PLANS, SpaceKind::Shared, &log, carols, now, &mut drawn(60));
        let entry = made.unwrap().change().entry.clone();
        let rows = Vec::new();
        let mut plans = Plans { company, rows };
        plans.takes(&entry, now);
        plans
    }

    /// The same after Carol has left the company.
    fn of_nobody(kind: AccountKind) -> Plans {
        let mut plans = Plans::of_carol(kind);
        let carol = plans.company.carol.invitation().member;
        let now = at(LATER + 60);
        let order = plans.company.on_the_phone(now, |inside| {
            remove_member(&carol, inside, &mut drawn(61)).unwrap()
        });
        plans.company.takes(&order, now);
        plans
    }

    fn takes(&mut self, entry: &SpaceEntry, time: Stamp) {
        let seq = ChainSeq::new(self.rows.len() as u64);
        let entry = entry.clone();
        self.rows.push(SpaceRow { seq, time, entry });
    }

    /// What this device does with both lists.
    fn read_on<T>(&self, by: &OwnDevice, now: Stamp, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let log = self.company.servers.log(now);
        let mut list = MemberList::new(PLANS, &log);
        list.take(&self.rows, &log, now).unwrap();
        let restores = Arc::new(Restores::new());
        does(&JustRead::of(&log, &list, restores, by, now).unwrap())
    }

    fn bob(&self) -> MemberId {
        self.company.bob.invitation().member
    }

    /// Anna names Bob.
    fn anna_names_bob(&self, now: Stamp) -> Result<NewManager, NotNamed> {
        self.read_on(self.company.phone(), now, |lists| {
            names_manager(lists, self.bob(), &mut drawn(62))
        })
    }

    fn needs(&self, order: &NewManager, now: Stamp) -> Result<Needs, NotNamed> {
        self.read_on(self.company.phone(), now, |lists| order.needs(lists))
    }

    /// Somebody pastes a text, and his device reads the lists.
    fn pastes(&self, by: &OwnDevice, text: &str, now: Stamp) -> Result<NewManager, NotNamed> {
        let sent = SentManager::from_text(text)?;
        assert_eq!(sent.space(), PLANS);
        self.read_on(by, now, |lists| sent.read(lists))
    }

    fn signs_beside(
        &self,
        by: &OwnDevice,
        order: &NewManager,
        now: Stamp,
    ) -> Result<NewManager, NotNamed> {
        self.read_on(by, now, |lists| order.sign_beside(lists, &mut drawn(63)))
    }

    /// Somebody touches a key at this device.
    fn confirms(
        &self,
        by: &OwnDevice,
        order: &NewManager,
        passkey: Passkey,
        now: Stamp,
    ) -> Result<NewManager, NotNamed> {
        let answer = passkey.says_yes_to(&order.hash());
        self.read_on(by, now, |lists| order.confirmed_by(lists, answer))
    }

    fn is_managed_by_bob(&self, now: Stamp) -> bool {
        let bob = Grantee::Member(self.bob());
        self.read_on(self.company.phone(), now, |lists| {
            let grant = lists.who.list().state().grant(&bob);
            grant.is_some_and(|grant| grant.is_active() && grant.role == GrantRole::Manager)
        })
    }
}

fn text(order: &NewManager) -> String {
    order.squares().unwrap().join("\n")
}

fn in_a_day(now: u64) -> Needs {
    Needs::Time {
        until: at(now + DAY),
        sooner: Sooner::WithPasskeys,
    }
}

const ONE_OF_TWO: Needs = Needs::People { have: 1, need: 2 };
const NOW: u64 = LATER + 120;

/// Anna and Bob sit in two offices. He gets her order as a text, sees whom it names, signs it and sends it back.
#[test]
fn two_administrators_of_a_company_name_a_manager() {
    let mut plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let order = plans.anna_names_bob(now).unwrap();
    assert_eq!(plans.needs(&order, now), Ok(ONE_OF_TWO));
    let phone = plans.company.phone();
    let early = plans.read_on(phone, now, |lists| order.order(lists).map(|_| ()));
    let short = SpaceRefusal::QuorumShort { have: 1, need: 2 };
    assert_eq!(early, Err(NotNamed::Order(NoOrder::Refused(short))));

    let bobs = plans.company.bobs();
    let shown = plans.pastes(bobs, &text(&order), now).unwrap();
    assert_eq!((shown.member(), shown.hash()), (plans.bob(), order.hash()));
    let asked_by = plans.read_on(bobs, now, |lists| shown.asked_by(lists));
    assert_eq!(asked_by, Some(plans.company.anna.member()));
    let both = plans.signs_beside(bobs, &shown, now).unwrap();

    let back = plans.pastes(phone, &text(&both), now).unwrap();
    assert_eq!(plans.needs(&back, now), Ok(in_a_day(NOW)));
    let sent = plans.read_on(phone, now, |lists| back.order(lists).unwrap());
    assert!(
        sent.change().keys.as_slice().is_empty(),
        "nobody of the two has the key"
    );
    plans.takes(&sent.change().entry, now);
    assert!(!plans.is_managed_by_bob(at(NOW + 60)));
    assert!(plans.is_managed_by_bob(at(NOW + DAY)));
}

/// A program on Bob's laptop can sign beside Anna, and it has no finger. So her passkey alone is not enough.
#[test]
fn with_the_passkeys_of_both_it_counts_at_once() {
    let mut plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let (phone, bobs) = (plans.company.phone(), plans.company.bobs());
    let order = plans.anna_names_bob(now).unwrap();
    for (by, passkey) in [(phone, ANNAS), (bobs, BOBS)] {
        let theirs = plans.read_on(by, now, |lists| order.passkeys(lists));
        assert_eq!(theirs, [passkey.id()]);
    }

    // Bob has not signed yet, so his passkey says nothing about it.
    for other in [BOBS, A_STRANGERS] {
        let refused = plans.confirms(bobs, &order, other, now).unwrap_err();
        assert_eq!(refused, NotNamed::Order(NoOrder::AnotherPasskey));
    }
    let hers = plans.confirms(phone, &order, ANNAS, now).unwrap();
    assert_eq!(plans.needs(&hers, now), Ok(ONE_OF_TWO));
    let signed = plans.signs_beside(bobs, &hers, now).unwrap();
    assert_eq!(plans.needs(&signed, now), Ok(in_a_day(NOW)));
    let waits = plans.read_on(phone, now, |lists| signed.order(lists).unwrap());
    let passkeys = waits.change().entry.passkeys.as_slice();
    assert!(passkeys.is_empty(), "the servers would refuse one of two");

    let both = plans.confirms(bobs, &signed, BOBS, now).unwrap();
    assert_eq!(plans.needs(&both, now), Ok(Needs::OnlySending));
    let again = plans.confirms(phone, &both, ANNAS, now).unwrap();
    assert_eq!(again.squares().unwrap(), both.squares().unwrap());
    let sent = plans.read_on(phone, now, |lists| both.order(lists).unwrap());
    plans.takes(&sent.change().entry, now);
    assert!(plans.is_managed_by_bob(at(NOW + 60)));
}

/// Bob signs and confirms his copy while Anna looks for her key.
#[test]
fn two_copies_together_have_the_passkeys_of_both() {
    let plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let (phone, bobs) = (plans.company.phone(), plans.company.bobs());
    let order = plans.anna_names_bob(now).unwrap();
    let his = plans.signs_beside(bobs, &order, now).unwrap();
    let his = plans.confirms(bobs, &his, BOBS, now).unwrap();
    assert_eq!(plans.needs(&his, now), Ok(in_a_day(NOW)));
    let hers = plans.confirms(phone, &order, ANNAS, now).unwrap();
    let his = plans.pastes(phone, &text(&his), now).unwrap();
    let both = plans.read_on(phone, now, |lists| hers.together_with(lists, &his).unwrap());
    assert_eq!(plans.needs(&both, now), Ok(Needs::OnlySending));
}

/// In a team one administrator is enough, and so is her passkey.
#[test]
fn an_order_of_one_administrator_needs_only_her_passkey() {
    let plans = Plans::of_nobody(AccountKind::Team);
    let now = at(NOW);
    let order = plans.anna_names_bob(now).unwrap();
    assert_eq!(plans.needs(&order, now), Ok(in_a_day(NOW)));
    let phone = plans.company.phone();
    let hers = plans.confirms(phone, &order, ANNAS, now).unwrap();
    assert_eq!(plans.needs(&hers, now), Ok(Needs::OnlySending));
}

/// One person has two computers, and a member of the company is no administrator.
#[test]
fn a_signature_that_changes_nothing_is_not_made() {
    let plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let order = plans.anna_names_bob(now).unwrap();
    let again = plans.signs_beside(&plans.company.laptop, &order, now);
    assert_eq!(again.unwrap_err(), NotNamed::SignedAlready);

    let bobs = plans.company.bobs();
    let both = plans.signs_beside(bobs, &order, now).unwrap();
    let once_more = plans.signs_beside(bobs, &both, now);
    assert_eq!(once_more.unwrap_err(), NotNamed::EnoughSigned);

    // In a team one administrator is enough.
    let plans = Plans::of_nobody(AccountKind::Team);
    let order = plans.anna_names_bob(now).unwrap();
    assert_eq!(plans.needs(&order, now), Ok(in_a_day(NOW)));
    let beside = plans.signs_beside(plans.company.bobs(), &order, now);
    assert_eq!(beside.unwrap_err(), NotNamed::EnoughSigned);
}

/// Carol is still there. What she and Bob try is refused before anybody is asked for a second signature.
#[test]
fn a_space_with_a_manager_gets_none_from_an_administrator() {
    let plans = Plans::of_carol(AccountKind::Business);
    let now = at(NOW);
    let no_manager = NotNamed::Order(NoOrder::Refused(SpaceRefusal::NotAManager {
        op: SpaceOpName::Grant,
    }));
    assert_eq!(plans.anna_names_bob(now).unwrap_err(), no_manager);
    let hers = plans.read_on(plans.company.carols(), now, |lists| {
        names_manager(lists, plans.bob(), &mut drawn(62))
    });
    assert_eq!(hers.unwrap_err(), NotNamed::ManagesItself);
}

/// Somebody has let the text lie for a day, or it is a text of another kind.
#[test]
fn a_text_that_is_no_order_for_this_list_is_not_signed() {
    let mut plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let order = plans.anna_names_bob(now).unwrap();
    let old = text(&order);
    let both = plans
        .signs_beside(plans.company.bobs(), &order, now)
        .unwrap();
    let sent = plans.read_on(plans.company.phone(), now, |lists| {
        both.order(lists).unwrap()
    });
    plans.takes(&sent.change().entry, now);
    let tomorrow = at(NOW + DAY);
    let bobs = plans.company.bobs();
    let late = plans.pastes(bobs, &old, tomorrow).unwrap_err();
    assert_eq!(late, NotNamed::Order(NoOrder::ListMoved));

    // An order of the new manager for the same space, as a row of squares of this kind.
    let other = plans.read_on(bobs, tomorrow, |lists| {
        set_history(lists, HistoryMode::Forward, &mut drawn(64)).unwrap()
    });
    let other = cut(What::SpaceOrder, &other.change().write().unwrap()).unwrap();
    let read = SentManager::from_text(&other.join("\n"));
    assert_eq!(read.unwrap_err(), NotNamed::NotAnOrder);
    let of_the_team = cut(What::Order, b"an order for the log of the team").unwrap();
    let read = SentManager::from_text(&of_the_team.join("\n"));
    let something_else = NoRow::Square(NoSquare::SomethingElse);
    assert_eq!(read.unwrap_err(), NotNamed::Text(something_else));
}

/// Two orders name the same person at the same place, and their signatures are for other bytes.
#[test]
fn the_copies_of_two_orders_are_not_put_together() {
    let plans = Plans::of_nobody(AccountKind::Business);
    let now = at(NOW);
    let hers = plans.anna_names_bob(now).unwrap();
    let his = plans.read_on(plans.company.bobs(), now, |lists| {
        names_manager(lists, plans.bob(), &mut drawn(65)).unwrap()
    });
    let both = plans.read_on(plans.company.phone(), now, |lists| {
        hers.together_with(lists, &his)
    });
    assert_eq!(both.unwrap_err(), NotNamed::OtherOrder);
}

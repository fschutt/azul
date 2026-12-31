//! Anna confirms orders with her passkey. The people are those of `company_test.rs`: Anna is the owner, Bob is an admin, and Carol is
//! a member. Anna and Bob have a passkey in the list, Carol has none.

use std::{collections::BTreeSet, time::Instant};

use azlin_keys::strong::{KeyBundle, StrongKeys};
use azlin_seams::{AccountKind, MemberId, Stamp};
use azlin_teamlog::{PasskeyRefusal, Refusal, Role, A_DAY};
use azlin_webauthn::{PasskeyAnswer, PasskeyQuestion, WebauthnError};

use super::{AskAgain, ToAsk};
use crate::enroll::{
    company_test::{at, drawn, Company, Passkey, ANNAS, A_STRANGERS, BOBS, DAY, LATER},
    delete_account, person_key, set_role, suspend_member, AdminOrder, DeviceNote, GivenRole,
    Inside, Needs, NewDevice, NoEntry, NoPersonKey, NotOrdered, SeenCode, Sooner, Vouched, WithKey,
};

/// Eleven minutes: one more than an answer may take without another look into the log.
const TOO_LONG: u64 = 11 * 60;

fn carol(company: &Company) -> MemberId {
    company.carol.invitation().member
}

/// Anna wants to make Carol an admin.
fn carol_is_admin(company: &Company, now: Stamp) -> AdminOrder {
    company.on_the_phone(now, |inside| {
        set_role(&carol(company), GivenRole::Admin, inside, &mut drawn(60)).unwrap()
    })
}

fn asked(to_ask: ToAsk) -> PasskeyQuestion {
    match to_ask {
        ToAsk::Her(question) => question,
        nobody @ (ToAsk::SheHasNone | ToAsk::Nobody) => panic!("{nobody:?}"),
    }
}

/// What the system gives back when the owner of this passkey puts a finger on it.
fn finger(passkey: Passkey, order: &AdminOrder) -> PasskeyAnswer {
    let proof = passkey.confirms(order);
    PasskeyAnswer {
        passkey: proof.passkey.as_bytes().to_vec(),
        client_data: proof.client_data.as_bytes().to_vec(),
        auth_data: proof.authenticator_data.as_bytes().to_vec(),
        signature: proof.signature.as_bytes().to_vec(),
    }
}

fn why(refused: NotOrdered) -> NoEntry {
    match refused {
        NotOrdered::Entry(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_order_with_a_passkey_counts_at_once_and_a_changed_one_is_refused() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let order = carol_is_admin(&company, now);
    let question = company.on_the_phone(now, |inside| asked(order.to_ask(inside).unwrap()));
    assert_eq!(question.party, "azlin.io");
    assert_eq!(question.challenge, order.hash().as_bytes());
    assert_eq!(question.may_answer, [ANNAS.id().as_bytes()]);

    // Anna has said yes to Carol. A program shows the servers her answer beside another order.
    let other = company.on_the_phone(now, |inside| {
        set_role(&carol(&company), GivenRole::Guest, inside, &mut drawn(61)).unwrap()
    });
    let beside_another = company.on_the_phone(now, |inside| {
        other.answered(inside, finger(ANNAS, &order)).unwrap_err()
    });
    let says = PasskeyRefusal::Answer(WebauthnError::Challenge);
    assert_eq!(why(beside_another), Refusal::Passkey(says).into());

    let yes = finger(ANNAS, &order);
    let confirmed =
        company.on_the_phone(now, |inside| order.answered(inside, yes.clone()).unwrap());
    company.on_the_phone(now, |inside| {
        assert_eq!(confirmed.needs(inside), Ok(Needs::OnlySending));
        // Nobody is asked twice.
        assert_eq!(confirmed.to_ask(inside), Ok(ToAsk::Nobody));
    });
    company.takes(&confirmed, now);
    let team = company.servers.log(now).at(now);
    let role = team.member(&carol(&company)).map(|carol| carol.role);
    assert_eq!(role, Some(Role::Admin));
}

/// Bob has a passkey too, and he has not signed this order. Neither has the stranger.
#[test]
fn the_passkey_of_somebody_who_did_not_sign_is_refused() {
    let company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let order = carol_is_admin(&company, now);
    for passkey in [BOBS, A_STRANGERS] {
        let refused = company.on_the_phone(now, |inside| {
            order.answered(inside, finger(passkey, &order)).unwrap_err()
        });
        let not_listed = Refusal::Passkey(PasskeyRefusal::NotListed);
        assert_eq!(why(refused), not_listed.into());
    }
    // On Bob's own computer nobody asks him, because his yes would change nothing.
    company.servers.read_on(company.bobs(), now, |inside| {
        assert_eq!(order.to_ask(inside), Ok(ToAsk::Nobody));
    });
}

/// While Anna looks for her key, Bob suspends Carol. She must not become an admin by the finger that Anna put on the older order.
#[test]
fn when_somebody_was_faster_the_answer_is_worth_nothing_and_the_reason_says_so() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let order = carol_is_admin(&company, now);
    let suspends = company.servers.read_on(company.bobs(), now, |inside| {
        let order = suspend_member(&carol(&company), inside, &mut drawn(62)).unwrap();
        order.change(inside).unwrap()
    });
    company.servers.take(&suspends, now);

    let later = at(LATER + 60);
    let refused = company.on_the_phone(later, |inside| {
        order.answered(inside, finger(ANNAS, &order)).unwrap_err()
    });
    assert_eq!(AskAgain::why(&why(refused)), Some(AskAgain::SomebodyElse));
}

/// The end of the log is eleven minutes old when Anna has found her key. Somebody could be out since then, so nothing is sent. The device
/// reads the log again, and when nobody has written into it, the same answer is good.
#[test]
fn an_answer_after_eleven_minutes_needs_the_log_read_again() {
    let company = Company::of(AccountKind::Team);
    let (now, later) = (at(LATER), at(LATER + TOO_LONG));
    let order = carol_is_admin(&company, now);
    let old = company.servers.log(now);
    let inside = Inside::of(&old, company.phone(), later).unwrap();
    let refused = order.answered(&inside, finger(ANNAS, &order)).unwrap_err();
    assert_eq!(why(refused), NoEntry::LogOld);
    assert_eq!(AskAgain::why(&NoEntry::LogOld), Some(AskAgain::TooLate));

    let confirmed = company.on_the_phone(later, |inside| {
        order.answered(inside, finger(ANNAS, &order)).unwrap()
    });
    let late = confirmed.change(&inside).unwrap_err();
    assert_eq!(why(late), NoEntry::LogOld);
    company.on_the_phone(later, |inside| {
        assert_eq!(confirmed.needs(inside), Ok(Needs::OnlySending));
        assert!(confirmed.change(inside).is_ok());
    });
}

/// Without a passkey the account stays. With one it goes, two weeks later, and the program still says "waits" after the finger.
#[test]
fn an_account_is_deleted_only_with_a_passkey_and_waits_all_the_same() {
    let company = Company::of(AccountKind::Team);
    let now = at(LATER);
    company.on_the_phone(now, |inside| {
        let order = delete_account(inside, &mut drawn(63)).unwrap();
        assert_eq!(order.needs(inside), Ok(Needs::Passkeys));
        assert!(order.change(inside).is_err());
        let question = asked(order.to_ask(inside).unwrap());
        assert_eq!(question.challenge, order.hash().as_bytes());

        let confirmed = order.answered(inside, finger(ANNAS, &order)).unwrap();
        let Ok(Needs::Time { until, sooner }) = confirmed.needs(inside) else {
            panic!("{:?}", confirmed.needs(inside));
        };
        assert_eq!(sooner, Sooner::No);
        assert_eq!(until.elapsed_since(now), A_DAY.checked_mul(14));
        assert_eq!(confirmed.to_ask(inside), Ok(ToAsk::Nobody));
        assert!(confirmed.change(inside).is_ok());
    });
}

/// Anna's new tablet, with the same six words on both screens.
fn tablet(seed: u64) -> (NewDevice, Vouched) {
    let now = Instant::now();
    let new = NewDevice::draw(None, now, &mut drawn(seed)).unwrap();
    let code = new.code(now).unwrap();
    (new, SeenCode::new(code).same_words())
}

fn note(inside: &Inside<'_>) -> DeviceNote {
    DeviceNote {
        team: inside.end().unwrap(),
        spaces: Vec::new(),
    }
}

/// The key of Anna goes out behind her finger, sealed to the tablet too. Before the finger the servers would not take the tablet.
#[test]
fn a_new_device_that_a_finger_lets_in_has_her_key_at_once() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let (new, vouched) = tablet(64);
    let (log, none) = (company.servers.log(now), BTreeSet::new());
    let change = {
        let phone = company.anna.first_device();
        let inside = WithKey::of(&log, phone, company.anna.person(), &none, now).unwrap();
        let order = vouched.order(&inside, &note(&inside), &mut drawn(65));
        let order = order.unwrap();
        assert_eq!(order.needs(&inside), Ok(Needs::Passkeys));
        assert!(order.change_with_her_key(&inside, &mut drawn(66)).is_err());
        asked(order.to_ask(&inside).unwrap());
        let confirmed = order.answered(&inside, finger(ANNAS, &order)).unwrap();
        confirmed
            .change_with_her_key(&inside, &mut drawn(66))
            .unwrap()
    };
    company.servers.take(&change, now);
    let team = company.servers.log(now).at(now);
    let opened = person_key(&team, new.own(), &company.servers.wraps, now).unwrap();
    let public = |key: &KeyBundle| StrongKeys::from_bundle(key).unwrap().public().unwrap();
    assert_eq!(public(&opened), public(company.anna.person()));
}

/// The key of Anna goes to a device of her own and beside no other order. Bob cannot have her phone seal it for an order of his either.
#[test]
fn her_key_goes_beside_no_other_order() {
    let company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let (log, none) = (company.servers.log(now), BTreeSet::new());
    let phone = company.anna.first_device();
    let inside = WithKey::of(&log, phone, company.anna.person(), &none, now).unwrap();
    let order = carol_is_admin(&company, now);
    let refused = order.change_with_her_key(&inside, &mut drawn(71));
    assert!(matches!(refused, Err(NotOrdered::NotAnOrder)));

    let (_, vouched) = tablet(72);
    let bobs = company.servers.read_on(company.bobs(), now, |bob| {
        let order = vouched.order(bob, &note(bob), &mut drawn(73)).unwrap();
        order.for_another().unwrap()
    });
    let bobs = AdminOrder::read(&inside, &bobs).unwrap();
    let refused = bobs.change_with_her_key(&inside, &mut drawn(74));
    assert!(matches!(refused, Err(NotOrdered::NotAnOrder)));
}

/// A program on her phone has taken her passkey out and lets a tablet in a minute later. Nobody has confirmed that, so the tablet waits, and
/// no key is sealed to it.
#[test]
fn a_new_device_that_waits_gets_no_key() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let takes_out = company.on_the_phone(now, |inside| {
        let order = crate::enroll::Passkey::take_out(&ANNAS.id(), inside, &mut drawn(67));
        order.unwrap().change(inside).unwrap()
    });
    company.servers.take(&takes_out, now);

    let now = at(LATER + 60);
    let (new, vouched) = tablet(68);
    let (log, none) = (company.servers.log(now), BTreeSet::new());
    let change = {
        let phone = company.anna.first_device();
        let inside = WithKey::of(&log, phone, company.anna.person(), &none, now).unwrap();
        let order = vouched.order(&inside, &note(&inside), &mut drawn(69));
        let order = order.unwrap();
        assert!(matches!(
            order.needs(&inside),
            Ok(Needs::Time {
                sooner: Sooner::No,
                ..
            })
        ));
        assert_eq!(order.to_ask(&inside), Ok(ToAsk::Nobody));
        order.change_with_her_key(&inside, &mut drawn(70)).unwrap()
    };
    company.servers.take(&change, now);
    // A day later the tablet counts, and it has to ask for the key: nobody sealed one to it before.
    let its_day = at(LATER + 60 + DAY);
    let team = company.servers.log(its_day).at(its_day);
    let found = person_key(&team, new.own(), &company.servers.wraps, its_day);
    assert_eq!(found.err(), Some(NoPersonKey::NotGiven));
}

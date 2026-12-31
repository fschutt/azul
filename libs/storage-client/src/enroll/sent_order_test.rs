//! A text comes in over a chat, and the program finds out what it is. The people are those of `company_test.rs`: Anna is the owner, Bob is an admin, and
//! Carol is a member.

use std::collections::BTreeSet;

use azlin_keys::strong::recovery::{StrongCode, WayForm, WayOwner};
use azlin_seams::{AccountKind, MemberId, Stamp};
use azlin_teamlog::{Op, Refusal, A_DAY};

use super::{NotTaken, SentOrder};
use crate::enroll::{
    company_test::{at, drawn, Company, HOUR, LATER},
    members::{set_role, suspend_member, GivenRole},
    Needs, NewSet, NoEntry, NotOrdered, OwnDevice, SetCounts, SetSooner, WayBack,
};

fn carol(company: &Company) -> MemberId {
    company.carol.invitation().member
}

/// Anna wants to make Carol an admin.
fn carol_is_admin(company: &Company, now: Stamp) -> String {
    let order = company.on_the_phone(now, |inside| {
        set_role(&carol(company), GivenRole::Admin, inside, &mut drawn(60)).unwrap()
    });
    order.squares().unwrap().join("\n")
}

/// Carol makes a new paper on her phone.
fn new_paper(company: &Company, now: Stamp) -> String {
    let owner = WayOwner {
        account: company.anna.account(),
        member: carol(company),
    };
    let code = StrongCode::generate(&mut drawn(61)).unwrap();
    let paper = WayBack::by_code(&owner, &code, WayForm::ForTests, at(0)).unwrap();
    let set = company.servers.read_on(company.carols(), now, |inside| {
        NewSet::make(&[paper.public().unwrap()], inside, &mut drawn(62)).unwrap()
    });
    set.squares().unwrap().join("\n")
}

fn read(company: &Company, by: &OwnDevice, text: &str, now: Stamp) -> Result<SentOrder, NotTaken> {
    let servers = &company.servers;
    servers.read_on(by, now, |inside| SentOrder::from_text(inside, text))
}

/// Reads the text on this device, signs beside, and gives the text back.
fn signed_on(company: &Company, by: &OwnDevice, text: &str, now: Stamp) -> String {
    let order = read(company, by, text, now).unwrap();
    company.servers.read_on(by, now, |inside| {
        let signed = order.sign_beside(inside, &mut drawn(63)).unwrap();
        signed.squares().unwrap().join("\n")
    })
}

fn signers(company: &Company, order: &SentOrder, now: Stamp) -> BTreeSet<MemberId> {
    company.on_the_phone(now, |inside| order.signed_by(inside))
}

#[test]
fn a_text_says_itself_whether_it_is_an_order_or_a_new_paper() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let (anna, bob) = (company.anna.member(), company.bob.invitation().member);
    let order = signed_on(
        &company,
        company.bobs(),
        &carol_is_admin(&company, now),
        now,
    );
    let order = read(&company, company.phone(), &order, now).unwrap();
    let SentOrder::Order(role) = &order else {
        panic!("{order:?}");
    };
    assert!(matches!(role.order(), Op::MemberRole { .. }));
    assert_eq!(signers(&company, &order, now), BTreeSet::from([anna, bob]));

    let paper = read(&company, company.bobs(), &new_paper(&company, now), now).unwrap();
    assert!(matches!(paper, SentOrder::NewWays(_)));
    company.on_the_phone(now, |inside| {
        assert_eq!(paper.asked_by(inside), Some(carol(&company)));
        let mixed = order.together_with(inside, &paper).err();
        assert_eq!(mixed, Some(NotTaken::Order(NotOrdered::OtherOrder)));
    });
    // Half of a text that somebody has marked with the mouse.
    let half = carol_is_admin(&company, now);
    let half = read(&company, company.bobs(), &half[..half.len() / 2], now);
    assert!(matches!(half, Err(NotTaken::Order(NotOrdered::Text(_)))));
}

/// In a company two people help Carol with her new paper. She has sent the same text to both, and each has sent his own signature back.
#[test]
fn two_people_sign_their_own_copies_of_a_new_paper() {
    let company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let text = new_paper(&company, now);
    let copies = [company.phone(), company.bobs()].map(|by| {
        let copy = signed_on(&company, by, &text, now);
        read(&company, company.carols(), &copy, now).unwrap()
    });
    let counts = |order: &SentOrder| {
        let SentOrder::NewWays(set) = order else {
            panic!("{order:?}");
        };
        company.on_the_phone(now, |inside| set.counts(inside).unwrap())
    };
    let waits_for_one_more = |counts| {
        matches!(
            counts,
            SetCounts::From {
                sooner: SetSooner::SomebodyAbove,
                ..
            }
        )
    };
    assert!(copies.iter().all(|copy| waits_for_one_more(counts(copy))));
    let [annas, bobs] = &copies;
    let both = company.on_the_phone(now, |inside| annas.together_with(inside, bobs).unwrap());
    let in_a_day = SetCounts::From {
        time: now.checked_add(A_DAY).unwrap(),
        sooner: SetSooner::HisPasskey,
    };
    assert_eq!(counts(&both), in_a_day);
}

/// Bob opens the text an hour later. Since then Anna has suspended Carol, and he sees that before he signs that she becomes an admin.
#[test]
fn whoever_signs_later_hears_what_was_changed() {
    let mut company = Company::of(AccountKind::Business);
    let now = at(LATER);
    let text = carol_is_admin(&company, now);
    let suspends = company.on_the_phone(now, |inside| {
        suspend_member(&carol(&company), inside, &mut drawn(64)).unwrap()
    });
    let signed = match company.on_the_phone(now, |inside| suspends.needs(inside).unwrap()) {
        Needs::People { .. } => company.bob_signs(&suspends, now),
        Needs::OnlySending | Needs::Time { .. } | Needs::Passkeys | Needs::InTheLog { .. } => {
            suspends
        }
    };
    company.takes(&signed, now);

    let later = at(LATER + HOUR);
    let late = read(&company, company.bobs(), &text, later);
    let Err(NotTaken::Entry(NoEntry::Refused(Refusal::ChangedSince { entry }))) = late else {
        panic!("{late:?}");
    };
    let log = company.servers.log(later);
    let since = log.order_at(entry.seq).unwrap();
    let member = carol(&company);
    assert_eq!(since.op, &Op::MemberSuspend { member });
}

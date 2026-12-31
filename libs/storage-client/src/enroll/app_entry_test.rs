//! Every entry here is a real one. Carol is a member like everybody else, so the servers take what she writes.

use azlin_seams::{AccountKind, MemberId, Stamp};
use azlin_teamlog::Which;

use super::*;
use crate::enroll::company_test::{at, drawn, Company, DAY, LATER};

fn mail() -> AppName {
    AppName::new("mail").unwrap()
}

/// What somebody signs without asking [`tell_the_team`] first.
fn says(body: &str) -> Vec<Op> {
    vec![Op::App {
        name: mail(),
        body: body.as_bytes().to_vec(),
    }]
}

fn becomes(member: MemberId, role: Role) -> Vec<Op> {
    vec![Op::MemberRole {
        member,
        role,
        admin_scope: None,
    }]
}

fn heard(company: &Company, now: Stamp) -> Option<String> {
    let log = company.servers.log(now);
    let told = log.told_by_an_admin(&mail())?;
    Some(String::from_utf8(told.to_vec()).unwrap())
}

#[test]
fn an_address_that_a_member_wrote_is_not_taken() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    assert_eq!(heard(&company, now), None);

    // Bob is an admin.
    let told = company.servers.read_on(company.bobs(), now, |inside| {
        tell_the_team(inside, &mail(), b"one".to_vec(), &mut drawn(70)).unwrap()
    });
    company.servers.take(&told, now);
    assert_eq!(heard(&company, now).as_deref(), Some("one"));

    let refused = company.servers.read_on(company.carols(), now, |inside| {
        tell_the_team(inside, &mail(), b"carols".to_vec(), &mut drawn(71))
    });
    let refused = refused.unwrap_err();
    assert!(
        matches!(refused, NoEntry::Refused(Refusal::RoleMaySignNo { .. })),
        "{refused}"
    );
    let carol = company.carol.first_device();
    company.servers.order(carol, says("carols"), now);
    assert_eq!(heard(&company, now).as_deref(), Some("one"));

    // Another program has a name of its own.
    let other = AppName::new("tasks").unwrap();
    assert_eq!(company.servers.log(now).told_by_an_admin(&other), None);
}

/// It counts what the signer was at that moment, and not what he is today.
#[test]
fn an_admin_is_heard_for_what_he_wrote_as_an_admin() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let bob = company.bob.first_device();
    company.servers.order(bob, says("one"), now);
    let carol = company.carol.first_device();
    company.servers.order(carol, says("too early"), now);

    let bobs = company.bob.invitation().member;
    let carols = company.carol.invitation().member;
    let phone = company.anna.first_device();
    company
        .servers
        .order(phone, becomes(bobs, Role::Member), now);
    company
        .servers
        .order(phone, becomes(carols, Role::Admin), now);

    // Nobody has put a finger on a passkey, so Carol is an admin a day later.
    let later = at(LATER + 2 * DAY);
    assert_eq!(heard(&company, later).as_deref(), Some("one"));
    let bob = company.bob.first_device();
    company.servers.order(bob, says("too late"), later);
    assert_eq!(heard(&company, later).as_deref(), Some("one"));

    let carol = company.carol.first_device();
    company.servers.order(carol, says(""), later);
    assert_eq!(heard(&company, later).as_deref(), Some(""));
}

/// Anna writes on her laptop and somebody writes on her phone. Then she takes the phone out. The answer is what counts afterwards.
fn after_her_phone_is_out(wipe: Wipe) -> Option<String> {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    company.servers.order(&company.laptop, says("hers"), now);
    let phone = company.anna.first_device();
    company.servers.order(phone, says("on the phone"), now);
    assert_eq!(heard(&company, now).as_deref(), Some("on the phone"));

    let which = Which::One { device: phone.id() };
    let out = vec![Op::DeviceRemove { which, wipe }];
    company.servers.order(&company.laptop, out, now);
    heard(&company, now)
}

#[test]
fn what_was_written_on_a_stolen_phone_is_not_read_once_it_is_taken_out() {
    assert_eq!(
        after_her_phone_is_out(Wipe::Erase).as_deref(),
        Some("hers")
    );
}

#[test]
fn what_was_written_on_a_phone_goes_on_counting_when_it_is_replaced() {
    assert_eq!(
        after_her_phone_is_out(Wipe::Keep).as_deref(),
        Some("on the phone")
    );
}

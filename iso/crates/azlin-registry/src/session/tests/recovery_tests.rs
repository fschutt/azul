//! Somebody has no working device any more, and signs with the key that comes out of the code on his paper, or
//! out of the help of two contacts (planning/architecture.md section 7.5). He gets a credential for ten minutes
//! that lets his next device in and does nothing else.

use azlin_contract::DriveAccess;
use azlin_creds::RECOVERY_LIFETIME;
use azlin_keys::{Epoch, Span};
use azlin_regbase::{
    AccountId, AccountRole, AsksFrom, ClientVersion, DocumentKey, HardwareSignature, MemberId, Way,
};

use crate::rows::{AccountDoor, AccountState, DeviceState, MemberState, ProofOnConnection};
use crate::session::{Reaches, RefreshOutcome, RefreshRefusal, RefreshSubject};
use crate::store::{Change, RegistryRead};
use crate::team_rows::TeamRowKey;
use crate::testkit::{connection, key_proof, Fixture};

use super::support::{
    changes_nothing, day, device_cmd, edit_account, edit_device, edit_member, give_device_key,
    grant_of, key_of, nonce, put_way, refusal_of, run, stamp, way_cmd, SCENARIO_NOW,
};

const NOW: u64 = SCENARIO_NOW;

/// A personal account whose owner has a paper with a code, and the key that comes out of that code.
fn with_paper() -> (Fixture, DocumentKey) {
    let mut fx = Fixture::personal();
    let key = key_of(0x37);
    let owner = fx.owner;
    put_way(&mut fx, owner, Way::Code, Epoch::FIRST, &key);
    (fx, key)
}

/// What the owner gets for the key of his code.
fn with_code(fx: &Fixture, key: &DocumentKey) -> crate::apply::Applied<RefreshOutcome> {
    run(&fx.reg, fx, NOW, &way_cmd(fx, fx.owner, Way::Code, key, 4))
}

/// The second set of ways of a person.
fn second() -> Epoch {
    Epoch::FIRST.next().unwrap()
}

/// Anna's laptop is stolen and her phone is broken. She types the code from her paper into a new laptop, and
/// that one gets ten minutes. No row changes, so it may ask again.
#[test]
fn the_code_from_the_paper_is_good_for_ten_minutes_and_one_thing() {
    let (mut fx, key) = with_paper();
    let device = fx.device;
    edit_device(&mut fx, device, |row| row.state = DeviceState::Revoked);
    let applied = with_code(&fx, &key);
    assert!(changes_nothing(&applied));
    let grant = grant_of(&applied);
    let facts = &grant.facts;
    assert_eq!((facts.account, facts.member), (fx.account, fx.owner));
    assert_eq!(facts.device, None);
    assert_eq!(facts.reaches, Reaches::Recovering);
    assert_eq!(facts.issued_at, stamp(NOW));
    assert_eq!(facts.expires_at, stamp(NOW + 600));
    assert_eq!(RECOVERY_LIFETIME, Span::minutes(10));
    assert_eq!(facts.nonce, nonce(4));
    assert_eq!(facts.holder, key.public().id(), "good with this key only");
    assert_eq!((facts.sso.as_ref(), facts.hardware), (None, None));
    assert_eq!(grant.access, DriveAccess::Writable);
    assert!(grant.own.is_empty(), "the list of devices is for a device");
}

/// The policy of the account, or the end of a ban's grace, may leave less than ten minutes. Neither can leave
/// more.
#[test]
fn ten_minutes_are_the_most_that_a_way_back_gets() {
    let (mut fx, key) = with_paper();
    for (policy, lives) in [
        (Span::hours(12), 600),
        (Span::minutes(11), 600),
        (Span::minutes(3), 180),
        (Span::ZERO, 60),
    ] {
        edit_account(&mut fx, |row| row.policy.core.credential_ttl = policy);
        let ends = grant_of(&with_code(&fx, &key)).facts.expires_at;
        assert_eq!(ends, stamp(NOW + lives), "policy {policy:?}");
    }
    let (mut fx, key) = with_paper();
    edit_account(&mut fx, |row| row.ban_until = Some(day(3)));
    let last_minutes = day(3).start().as_secs() - 120;
    let cmd = way_cmd(&fx, fx.owner, Way::Code, &key, 4);
    let applied = run(&fx.reg, &fx, last_minutes, &cmd);
    let grant = grant_of(&applied);
    assert_eq!(grant.facts.expires_at, day(3).start());
    assert_eq!(grant.access, DriveAccess::Banned);
}

/// Somebody has stolen Anna's laptop and orders a new set of ways with it. The set waits, so Anna can stop it.
/// While it waits, the registry has the keys of the old set only: the code of the thief signs nobody in, and
/// the one on Anna's paper still does.
#[test]
fn a_set_that_still_waits_signs_nobody_in() {
    let (fx, paper) = with_paper();
    let thief = key_of(0x38);
    let applied = with_code(&fx, &thief);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    assert!(changes_nothing(&applied));
    assert!(matches!(
        with_code(&fx, &paper).reply,
        RefreshOutcome::Granted(_)
    ));
    // nor does the code of the very first set, before that one counts
    let fx = Fixture::personal();
    let applied = with_code(&fx, &paper);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// Anna has written a new paper. From the entry on that makes the new set count, whoever finds the old paper
/// gets nothing for it.
#[test]
fn the_old_code_after_a_new_set_signs_nobody_in() {
    let (mut fx, old) = with_paper();
    let new = key_of(0x39);
    let owner = fx.owner;
    put_way(&mut fx, owner, Way::Code, second(), &new);
    let applied = with_code(&fx, &old);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    assert!(changes_nothing(&applied));
    let applied = with_code(&fx, &new);
    assert_eq!(grant_of(&applied).facts.holder, new.public().id());

    // her next set has two contacts and no code: then no code signs in at all
    let contacts = key_of(0x3a);
    let key = TeamRowKey::Way {
        member: owner,
        way: Way::Code,
    };
    let account = fx.account;
    fx.reg.seed(&[Change::DropTeamRow { account, key }]);
    let third = second().next().unwrap();
    put_way(&mut fx, owner, Way::Contacts, third, &contacts);
    assert_eq!(fx.reg.team_row(&account, &key).unwrap(), None);
    for code in [&old, &new, &contacts] {
        let applied = with_code(&fx, code);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    }
    let cmd = way_cmd(&fx, owner, Way::Contacts, &contacts, 5);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(grant_of(&applied).facts.reaches, Reaches::Recovering);
}

/// The signature is for this person, this account, this connection and this way of asking. Whoever has no such
/// signature hears the same as for a person who has no paper.
#[test]
fn a_code_is_good_for_its_person_and_this_connection_only() {
    let (mut fx, key) = with_paper();
    let (account, owner) = (fx.account, fx.owner);
    let bob = fx.add_member(account, AccountRole::Member, MemberState::Active);
    let bobs = key_of(0x3b);
    put_way(&mut fx, bob, Way::Code, Epoch::FIRST, &bobs);
    let nobody = MemberId::from_bytes([0xcc; 16]);
    let elsewhere = AccountId::from_bytes([0xee; 16]);
    let signs = |from: AsksFrom, account: &AccountId| key_proof(&from, account, 4, &key);
    let good = signs(AsksFrom::Recovery(owner), &account);
    let foreign = HardwareSignature::from_bytes([7; HardwareSignature::LEN]);
    let cases: Vec<(&str, MemberId, Way, ProofOnConnection)> = vec![
        ("for somebody else", bob, Way::Code, good.clone()),
        (
            "his name in it, and this key",
            bob,
            Way::Code,
            signs(AsksFrom::Recovery(bob), &account),
        ),
        ("somebody who is not there", nobody, Way::Code, good.clone()),
        ("a way that he has not", owner, Way::Contacts, good.clone()),
        (
            "another connection",
            owner,
            Way::Code,
            ProofOnConnection {
                exporter: connection(5),
                ..good.clone()
            },
        ),
        (
            "another account",
            owner,
            Way::Code,
            signs(AsksFrom::Recovery(owner), &elsewhere),
        ),
        (
            "the question of an app",
            owner,
            Way::Code,
            signs(AsksFrom::App(owner), &account),
        ),
        (
            "with the signature of a chip that no way has",
            owner,
            Way::Code,
            good.clone().with_hardware(foreign),
        ),
    ];
    for (what, member, way, proof) in cases {
        let mut cmd = way_cmd(&fx, owner, Way::Code, &key, 4);
        cmd.subject = RefreshSubject::Recovering { member, way, proof };
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
    let mut cmd = way_cmd(&fx, owner, Way::Code, &key, 4);
    cmd.subject = RefreshSubject::Recovering {
        member: owner,
        way: Way::Code,
        proof: good,
    };
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(matches!(applied.reply, RefreshOutcome::Granted(_)));
}

/// A thief has Emil's laptop, and the operator has closed the account. The laptop still has its key and gets no credential for it. Emil finds
/// his paper later and gets the ten minutes in which his next device comes in. That one waits until the operator opens the account again.
#[test]
fn the_paper_opens_a_closed_account_for_its_owner_only() {
    let (mut fx, paper) = with_paper();
    let laptop = key_of(0x31);
    let device = fx.device;
    give_device_key(&mut fx, device, &laptop);
    let of_the_laptop = device_cmd(&fx, &laptop, None, 1);
    let laptop_asks = |fx: &Fixture| run(&fx.reg, fx, NOW, &of_the_laptop);
    assert_eq!(
        grant_of(&laptop_asks(&fx)).facts.reaches,
        Reaches::AllOfThePerson
    );

    edit_account(&mut fx, |row| row.door = AccountDoor::Closed);
    let refused = laptop_asks(&fx);
    assert_eq!(refusal_of(&refused), RefreshRefusal::AccountLocked);
    assert!(changes_nothing(&refused));
    let applied = with_code(&fx, &paper);
    let facts = &grant_of(&applied).facts;
    assert_eq!(facts.reaches, Reaches::Recovering);
    assert_eq!(facts.expires_at, stamp(NOW + 600));
    let of_a_thief = with_code(&fx, &key_of(0x38));
    assert_eq!(refusal_of(&of_a_thief), RefreshRefusal::Unauthorized);

    edit_account(&mut fx, |row| row.door = AccountDoor::Open);
    let again = laptop_asks(&fx);
    assert_eq!(grant_of(&again).facts.reaches, Reaches::AllOfThePerson);
}

/// What stands in the way of whoever has the right code, and what he hears.
type Hurdle = (&'static str, fn(&mut Fixture), RefreshRefusal);

/// A paper brings nobody back who was taken out, and opens no closed account.
#[test]
fn a_code_does_not_help_against_a_removal_or_a_lock() {
    let min = ClientVersion::new(2, 0, 0);
    let hurdles: Vec<Hurdle> = vec![
        (
            "taken out",
            |fx| owner_is(fx, MemberState::Removed),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "suspended",
            |fx| owner_is(fx, MemberState::Suspended),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "a locked account",
            |fx| {
                owner_becomes(fx, AccountRole::Member);
                edit_account(fx, |row| row.state = AccountState::Locked);
            },
            RefreshRefusal::AccountLocked,
        ),
        (
            "a ban whose grace is over",
            |fx| {
                owner_becomes(fx, AccountRole::Member);
                edit_account(fx, |row| row.ban_until = Some(day(2)));
            },
            RefreshRefusal::AccountBanned { until: day(2) },
        ),
        (
            "an old client",
            |fx| {
                owner_becomes(fx, AccountRole::Member);
                let min = ClientVersion::new(2, 0, 0);
                edit_account(fx, |row| row.min_client = Some(min));
            },
            RefreshRefusal::ClientTooOld { min },
        ),
    ];
    for (what, edit, expected) in hurdles {
        let (mut fx, key) = with_paper();
        edit(&mut fx);
        assert_eq!(refusal_of(&with_code(&fx, &key)), expected, "{what}");
        // without the code nobody learns which of these it is
        let applied = with_code(&fx, &key_of(0x38));
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
    }
}

fn owner_is(fx: &mut Fixture, state: MemberState) {
    let id = fx.owner;
    edit_member(fx, id, |row| row.state = state);
}

fn owner_becomes(fx: &mut Fixture, role: AccountRole) {
    let id = fx.owner;
    edit_member(fx, id, |row| row.role = role);
}

/// A thief has deleted Emil's archived account with Emil's laptop. Emil has only his paper, and with it he stops the deletion.
#[test]
fn the_paper_of_an_owner_opens_an_archived_account_to_stop_its_deletion() {
    let (mut fx, key) = with_paper();
    edit_account(&mut fx, |row| row.state = AccountState::Archived);
    let grant = with_code(&fx, &key);
    let grant = grant_of(&grant);
    assert_eq!(grant.access, DriveAccess::Closed);
    assert_eq!(grant.facts.reaches, Reaches::Recovering);
    assert_eq!(grant.facts.expires_at, stamp(NOW + 600));
}

/// Whoever has only his paper cannot sign in at the company on this device. His next device will have to.
#[test]
fn a_way_back_is_not_asked_for_the_sign_in_of_the_company() {
    let (mut fx, key) = with_paper();
    let owner = fx.owner;
    edit_member(&mut fx, owner, |row| row.role = AccountRole::Member);
    edit_account(&mut fx, |row| row.policy.core.sso_required = true);
    let applied = with_code(&fx, &key);
    assert_eq!(grant_of(&applied).facts.sso, None);
    assert_eq!(grant_of(&applied).facts.reaches, Reaches::Recovering);
}

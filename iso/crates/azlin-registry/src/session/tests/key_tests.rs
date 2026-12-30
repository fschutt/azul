//! What a signature has to be about: S9B-14, the key of a device (and the one in its chip), and S9B-15, the
//! key of an app principal (section 5.3), which refreshes without a change of any row.

use azlin_contract::DriveAccess;
use azlin_regbase::{
    AccountId, AccountRole, AsksFrom, ClientVersion, DayStart, DeviceId, HardwareChip,
    HardwareSignature, MemberId, MemberKind,
};

use crate::digest::registry_digest;
use crate::rows::{AccountState, DeviceState, MemberState, ProofOnConnection};
use crate::session::{
    apply_refresh, AttestationFacts, Reaches, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use crate::store::{Overlay, RegistryRead};
use crate::testkit::{connection, key_proof, keys_with, public_point, Fixture};

use super::support::{
    add_app, app_cmd, app_proof, at, changes_nothing, commit, day, device_cmd, device_proof,
    edit_account, edit_device, edit_member, give_device_key, grant_of, key_of, memory, nonce,
    proof_cmd, refusal_of, run, scopes, second_account, stamp, text, with_key, SCENARIO_NOW,
};

const NOW: u64 = SCENARIO_NOW;

/// S9B-14: the signature is one of this device, for this account, over this connection, about this question and
/// for nothing else. Everything else is `Unauthorized`, and no row changes.
#[test]
fn s9b_14_a_key_proof_must_be_this_devices_signature_over_this_exact_thing() {
    let (mut fx, key) = with_key(0x36);
    let (account, owner, device) = (fx.account, fx.owner, fx.device);
    // a second device of the same person with a key of its own
    let other_device = fx.add_device(account, owner, DeviceState::Active);
    let other_key = key_of(0x37);
    give_device_key(&mut fx, other_device, &other_key);
    let (other_account, other_account_device) = second_account(&mut fx, &key);

    let signs = |from: AsksFrom, account: &AccountId| key_proof(&from, account, 0x51, &key);
    let asks = |device: DeviceId, last: Option<u8>, attempt: u32| AsksFrom::Device {
        device,
        last: last.map(nonce),
        attempt,
    };
    // an app and a way back are named by the id of a member. This one has the bytes of the device's id
    let same_id = MemberId::from_bytes(*device.as_bytes());
    let good = device_proof(&fx, device, &key, 0x51);
    let other_connection = ProofOnConnection {
        exporter: connection(0x61),
        ..good.clone()
    };
    let proofs: Vec<(&str, DeviceId, ProofOnConnection)> = vec![
        (
            "another key",
            device,
            device_proof(&fx, device, &other_key, 0x51),
        ),
        ("another connection", device, other_connection),
        (
            "the other device's subject, signed with this key",
            device,
            signs(asks(other_device, None, 1), &account),
        ),
        (
            "another account",
            device,
            signs(asks(device, None, 1), &other_account),
        ),
        (
            "another number",
            device,
            signs(asks(device, None, 2), &account),
        ),
        (
            "another last credential",
            device,
            signs(asks(device, Some(1), 1), &account),
        ),
        (
            "the question of an app principal",
            device,
            signs(AsksFrom::App(same_id), &account),
        ),
        (
            "the question of a way back",
            device,
            signs(AsksFrom::Recovery(same_id), &account),
        ),
        (
            "this key, another device's row",
            other_device,
            device_proof(&fx, other_device, &key, 0x51),
        ),
        (
            "a device nobody registered",
            DeviceId::from_bytes([0xdd; 16]),
            good.clone(),
        ),
        (
            "a device of another account",
            other_account_device,
            good.clone(),
        ),
        (
            "a device of another account, signed for that one",
            other_account_device,
            signs(asks(other_account_device, None, 1), &other_account),
        ),
    ];
    for (what, subject, proof) in proofs {
        let applied = run(&fx.reg, &fx, NOW, &proof_cmd(&fx, subject, proof, 1));
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
    // the control: the good proof is accepted
    let ok = run(&fx.reg, &fx, NOW, &proof_cmd(&fx, device, good, 1));
    assert!(matches!(ok.reply, RefreshOutcome::Granted(_)));
}

/// S9B-14: a device whose row names a key in a security chip refreshes only with a signature of that key
/// too. (That a good one of both is taken: `libs/regbase/tests/regbase/hardware.rs`.)
#[test]
fn s9b_14_a_refresh_needs_the_chips_signature_when_the_row_names_one() {
    let (mut fx, key) = with_key(0x39);
    let device = fx.device;
    let chip = public_point(HardwareChip::Tpm);
    edit_device(&mut fx, device, |row| row.hardware = Some(chip));
    let own = device_proof(&fx, device, &key, 0x5a);
    let foreign = HardwareSignature::from_bytes([7; HardwareSignature::LEN]);
    for (what, proof) in [
        ("missing", own.clone()),
        ("wrong", own.with_hardware(foreign)),
    ] {
        let applied = run(&fx.reg, &fx, NOW, &proof_cmd(&fx, device, proof, 1));
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
}

/// A key in a chip that the row does not name proves nothing: the refresh is refused although the
/// device's own signature is good.
#[test]
fn s9b_14_a_chips_signature_that_the_row_does_not_name_is_refused() {
    let (fx, key) = with_key(0x3a);
    let proof = device_proof(&fx, fx.device, &key, 0x5b)
        .with_hardware(HardwareSignature::from_bytes([7; HardwareSignature::LEN]));
    let cmd = proof_cmd(&fx, fx.device, proof, 1);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    assert!(changes_nothing(&applied));
}

/// A device that got another key (it was enrolled again) signs with the new one. The old one is over.
#[test]
fn the_key_in_the_row_is_the_one_that_counts() {
    let (mut fx, old) = with_key(0x3b);
    let new = key_of(0x3c);
    let device = fx.device;
    let before = device_cmd(&fx, &old, None, 1);
    give_device_key(&mut fx, device, &new);
    let applied = run(&fx.reg, &fx, NOW, &before);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    let after = device_cmd(&fx, &new, None, 1);
    let applied = run(&fx.reg, &fx, NOW, &after);
    assert_eq!(grant_of(&applied).facts.holder, new.public().id());
}

// ---- S9B-15: app principals ------------------------------------------------------------------------------

/// S9B-15 (section 5.3): no change at all; no device in the grant and no list of devices; the principal's
/// apps are in it.
#[test]
fn s9b_15_an_app_principal_changes_no_row() {
    let mut fx = Fixture::personal();
    let key = key_of(0x41);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let proof = app_proof(&fx, member, &key, 0x71);
    let cmd = app_cmd(&fx, member, proof);
    let digest = registry_digest(&fx.reg).unwrap();
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(changes_nothing(&applied), "no row, no log, no event");
    let grant = grant_of(&applied);
    assert_eq!(grant.facts.account, fx.account);
    assert_eq!(grant.facts.member, member);
    assert_eq!(grant.facts.device, None);
    assert_eq!(
        grant.facts.reaches,
        Reaches::Apps(scopes(b"ci\n")),
        "the apps it signs for"
    );
    assert_eq!(grant.facts.holder, key.public().id());
    assert_eq!(grant.facts.sso, None);
    assert_eq!(grant.facts.issued_at, stamp(NOW));
    assert_eq!(grant.facts.expires_at, stamp(NOW + 12 * 3_600));
    assert_eq!(grant.facts.nonce, nonce(3));
    assert!(grant.own.is_empty());
    assert_eq!(grant.access, DriveAccess::Writable);
    commit(&mut fx, &applied);
    assert_eq!(
        registry_digest(&fx.reg).unwrap(),
        digest,
        "the registry is as it was"
    );
}

/// A principal whose invitation names no end works until somebody takes it out.
#[test]
fn an_app_without_an_end_works_for_years() {
    let mut fx = Fixture::personal();
    let key = key_of(0x43);
    let member = add_app(&mut fx, &key, None::<DayStart>, MemberState::Active, None);
    let cmd = app_cmd(&fx, member, app_proof(&fx, member, &key, 0x73));
    let applied = run(&fx.reg, &fx, at(3_000, 0), &cmd);
    let grant = grant_of(&applied);
    assert_eq!(grant.facts.member, member);
}

/// A row without keys belongs to somebody who was invited and has not come yet. Whatever proof is shown, it is not his.
#[test]
fn an_app_that_has_not_come_yet_gets_no_credential() {
    let mut fx = Fixture::personal();
    let key = key_of(0x44);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let cmd = app_cmd(&fx, member, app_proof(&fx, member, &key, 0x74));
    edit_member(&mut fx, member, |row| row.keys = None);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// S9B-15: the principal works through the day it expires on and is refused from the next; a suspended
/// or a removed principal is `AppNotActive`.
#[test]
fn s9b_15_expiry_and_state() {
    let mut fx = Fixture::personal();
    let key = key_of(0x42);
    let member = add_app(&mut fx, &key, day(5), MemberState::Active, None);
    let cmd = app_cmd(&fx, member, app_proof(&fx, member, &key, 0x72));
    for (now, expired) in [
        (at(4, 100), false),
        (at(5, 0), false),
        (at(5, 86_399), false),
        (at(6, 0), true),
        (at(60, 0), true),
    ] {
        let applied = run(&fx.reg, &fx, now, &cmd);
        if expired {
            assert_eq!(
                refusal_of(&applied),
                RefreshRefusal::AppExpired,
                "now {now}"
            );
            assert!(changes_nothing(&applied));
        } else {
            assert!(
                matches!(applied.reply, RefreshOutcome::Granted(_)),
                "now {now}"
            );
        }
    }
    for state in [MemberState::Suspended, MemberState::Removed] {
        edit_member(&mut fx, member, |row| row.state = state);
        let applied = run(&fx.reg, &fx, at(1, 0), &cmd);
        assert_eq!(
            refusal_of(&applied),
            RefreshRefusal::AppNotActive,
            "{state:?}"
        );
        assert!(changes_nothing(&applied));
    }
}

/// S9B-15: an app runs on fifty machines with one key, and all of them refresh at once. Each gets its
/// credential, and none of them stands in the way of another one.
#[test]
fn s9b_15_concurrent_instances_all_refresh() {
    let mut fx = Fixture::personal();
    let key = key_of(0x43);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let base = fx.reg.clone();
    let mut batch = Overlay::new(&base);
    let digest = registry_digest(&base).unwrap();
    for instance in 0..50u8 {
        let proof = app_proof(&fx, member, &key, instance);
        let mut cmd = app_cmd(&fx, member, proof);
        cmd.nonce = nonce(instance);
        let applied = apply_refresh(
            &batch,
            &memory(),
            &fx.ctx(100 + u64::from(instance), NOW + u64::from(instance)),
            &cmd,
        )
        .unwrap();
        assert!(
            matches!(applied.reply, RefreshOutcome::Granted(_)),
            "instance {instance}"
        );
        batch.push(&applied.changes);
    }
    assert!(batch.changes().is_empty(), "fifty refreshes, no change");
    assert_eq!(registry_digest(&base).unwrap(), digest);
}

/// S9B-15 (who may): a bad signature, one about another question, a person's id, an unknown member and another
/// account are `Unauthorized`; an attestation policy on the row needs matching facts; the account's
/// own checks apply (a lock, a ban, an old client) and the single sign-on rule does not.
#[test]
fn s9b_15_who_may_refresh_as_an_app() {
    let mut fx = Fixture::personal();
    let key = key_of(0x44);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let good = app_proof(&fx, member, &key, 0x73);
    let (account, owner) = (fx.account, fx.owner);
    let of_a_device = AsksFrom::Device {
        device: DeviceId::from_bytes(*member.as_bytes()),
        last: None,
        attempt: 1,
    };
    let proofs: Vec<(&str, MemberId, ProofOnConnection)> = vec![
        (
            "another key",
            member,
            app_proof(&fx, member, &key_of(0x45), 0x73),
        ),
        (
            "the question of a device",
            member,
            key_proof(&of_a_device, &account, 0x73, &key),
        ),
        (
            "another connection",
            member,
            ProofOnConnection {
                exporter: connection(0x74),
                ..good.clone()
            },
        ),
        (
            "an unknown member",
            MemberId::from_bytes([0xcc; 16]),
            good.clone(),
        ),
        ("a person's id", owner, good),
    ];
    for (what, subject, proof) in proofs {
        let applied = run(&fx.reg, &fx, NOW, &app_cmd(&fx, subject, proof));
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
    assert_eq!(
        fx.reg.member(&account, &owner).unwrap().unwrap().kind,
        MemberKind::Person
    );
    // a person's id with a valid proof of a key the person's row holds: only the member's kind refuses it
    edit_member(&mut fx, owner, |row| row.keys = Some(keys_with(&key)));
    let person_proof = app_proof(&fx, owner, &key, 0x78);
    let person = run(&fx.reg, &fx, NOW, &app_cmd(&fx, owner, person_proof));
    assert_eq!(
        refusal_of(&person),
        RefreshRefusal::Unauthorized,
        "a person is no app principal"
    );
    assert!(changes_nothing(&person));

    // an attestation policy on the row
    let mut fx = Fixture::personal();
    let member = add_app(
        &mut fx,
        &key,
        day(30),
        MemberState::Active,
        Some("platform"),
    );
    let proof = app_proof(&fx, member, &key, 0x75);
    let mut cmd = app_cmd(&fx, member, proof);
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::Unauthorized,
        "no attestation"
    );
    cmd.attestation = Some(AttestationFacts {
        policy: text("other"),
    });
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::Unauthorized,
        "another policy"
    );
    cmd.attestation = Some(AttestationFacts {
        policy: text("platform"),
    });
    assert!(matches!(
        run(&fx.reg, &fx, NOW, &cmd).reply,
        RefreshOutcome::Granted(_)
    ));
    // a principal with no policy ignores any attestation
    let mut fx = Fixture::personal();
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let mut cmd = app_cmd(&fx, member, app_proof(&fx, member, &key, 0x76));
    cmd.attestation = Some(AttestationFacts {
        policy: text("anything"),
    });
    assert!(matches!(
        run(&fx.reg, &fx, NOW, &cmd).reply,
        RefreshOutcome::Granted(_)
    ));
}

/// S9B-15 (the account's standing): a locked account refuses, a ban's grace caps the credential and
/// reads only, an old client refuses, and the single sign-on rule is for people: an app is granted
/// with no attestation although the policy requires one.
#[test]
fn s9b_15_the_accounts_standing_applies_to_apps() {
    let build = |arrange: &dyn Fn(&mut Fixture)| {
        let mut fx = Fixture::personal();
        let key = key_of(0x46);
        let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
        arrange(&mut fx);
        let cmd = app_cmd(&fx, member, app_proof(&fx, member, &key, 0x77));
        (fx, cmd)
    };
    let (mut fx, cmd) =
        build(&|fx: &mut Fixture| edit_account(fx, |row| row.state = AccountState::Locked));
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::AccountLocked
    );
    // An owner still comes in, to delete the account. An app that has his role does not.
    let RefreshSubject::App { member, .. } = cmd.subject.clone() else {
        panic!("an app asks: {cmd:?}");
    };
    edit_member(&mut fx, member, |row| row.role = AccountRole::Owner);
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::AccountLocked
    );

    let (fx, cmd) = build(&|fx: &mut Fixture| {
        edit_account(fx, |row| row.min_client = Some(ClientVersion::new(3, 0, 0)))
    });
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::ClientTooOld {
            min: ClientVersion::new(3, 0, 0)
        }
    );

    let (fx, cmd) = build(&|fx: &mut Fixture| edit_account(fx, |row| row.ban_until = Some(day(2))));
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::AccountBanned { until: day(2) }
    );
    let grace = run(&fx.reg, &fx, at(1, 100), &cmd);
    assert_eq!(grant_of(&grace).access, DriveAccess::Banned);
    assert_eq!(grant_of(&grace).facts.expires_at, stamp(at(1, 100) + 3_600));

    let (fx, cmd) =
        build(&|fx: &mut Fixture| edit_account(fx, |row| row.policy.core.sso_required = true));
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(
        grant_of(&applied).facts.sso,
        None,
        "an app signs in with its key, not through an identity provider"
    );
}

//! S9B-14 `refresh_by_the_device_key` [M] (DRIFT X-D-07) and S9B-15 `an_app_principal_never_rotates`
//! (section 5.3): the two refreshes that carry a signature and no token.

use azlin_contract::DriveAccess;
use azlin_regbase::{
    ClientVersion, DayStart, DeviceId, DocumentKey, FamilyId, Generation, HardwareChip,
    HardwareSignature, MemberKind, ProofPurpose, UsedHashes,
};

use crate::apply::Refusal;
use crate::digest::registry_digest;
use crate::error::{ApplyError, Invariant};
use crate::family;
use crate::rows::{
    AccountState, DeviceState, FamilyRow, LogAction, LogActor, LogLine, MemberState,
    ProofOnConnection, RevokeReason,
};
use crate::session::{apply_refresh, RefreshCmd, RefreshOutcome, RefreshRefusal};
use crate::store::{Change, Overlay, RegistryRead};
use crate::testkit::{connection, key_proof, keys_with, public_point, Fixture};

use super::support::{
    add_app, app_cmd, app_proof, at, changes_nothing, commit, day, edit_account, edit_device,
    edit_family, edit_member, family_row, give_device_key, grant_of, key_cmd, key_of, next_family,
    next_token, nonce, refusal_of, run, scopes, second_account, stamp, text, token_cmd,
    token_cmd_of, SCENARIO_NOW,
};

const NOW: u64 = SCENARIO_NOW;

/// A fixture whose device has a key of its own and a proof for it.
fn with_device_key(seed: u8) -> (Fixture, DocumentKey, DeviceId) {
    let mut fx = Fixture::personal();
    let key = key_of(seed);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    (fx, key, device)
}

/// The command of a key refresh: a proof on a connection, a new token and a drawn family.
fn key_refresh(fx: &mut Fixture, device: DeviceId, key: &DocumentKey) -> (RefreshCmd, FamilyId) {
    let proof = super::support::device_proof(fx, device, key, 0x51);
    let new = next_token(fx);
    let drawn = next_family(fx);
    (key_cmd(fx, device, proof, &new, drawn), drawn)
}

/// S9B-14 (the live family goes on): a valid proof of an active device whose token is unknown
/// continues the device's live family: the generation grows, every earlier hash stays spent, the
/// new token is current and unused, and ONE line `token_reanchored` is logged; the family id the
/// leader drew is not used.
#[test]
fn s9b_14_refresh_by_the_device_key_continues_the_live_family() {
    let (mut fx, key, device) = with_device_key(0x31);
    let (account, owner) = (fx.account, fx.owner);
    let (cmd, drawn) = key_refresh(&mut fx, device, &key);
    let new_hash = cmd.new_hash.unwrap();
    let now = at(3, 1_000);
    let before = family_row(&fx, fx.family);
    let applied = run(&fx.reg, &fx, now, &cmd);

    let continued = FamilyRow {
        current: new_hash,
        used: UsedHashes::new(vec![fx.token.hash]).unwrap(),
        generation: Generation::new(1),
        current_used: false,
        rotated_at: day(3),
        last_used: day(3),
        ..before
    };
    assert_eq!(
        applied.changes,
        vec![
            Change::PutFamily(continued.clone()),
            Change::AppendLog(LogLine {
                account,
                at: day(3),
                action: LogAction::TokenReanchored,
                by: Some(LogActor::Member(owner)),
                detail: text("continued"),
            }),
        ]
    );
    assert!(
        applied.events.is_empty() && applied.effects.is_empty(),
        "a key proof is no reuse"
    );
    let grant = grant_of(&applied);
    assert_eq!(grant.facts.family, Some(fx.family));
    assert_eq!(grant.facts.device, Some(device));
    assert_eq!(grant.generation, Some(Generation::new(1)));
    assert_eq!(grant.family_expires_at, Some(day(93)));
    assert_eq!(grant.facts.scopes, None);
    commit(&mut fx, &applied);
    assert_eq!(family_row(&fx, fx.family), continued);
    assert_eq!(
        fx.reg.family(&drawn).unwrap(),
        None,
        "the drawn family was not needed"
    );

    // all earlier hashes stay spent: a second key refresh spends the first one's token too, and
    // the first token of the family is then an old one: presenting it is a reuse
    let (cmd2, _) = key_refresh(&mut fx, device, &key);
    let second = run(&fx.reg, &fx, now + 10, &cmd2);
    assert_eq!(grant_of(&second).generation, Some(Generation::new(2)));
    commit(&mut fx, &second);
    let stale = next_token(&mut fx);
    let old = run(
        &fx.reg,
        &fx,
        now + 20,
        &token_cmd(&fx, fx.family, fx.token.hash, &stale),
    );
    assert_eq!(
        refusal_of(&old),
        RefreshRefusal::TokenReuse,
        "the token the device lost is a reuse once it is two back"
    );
}

/// S9B-14 (no live family): a device whose last family was revoked by a reuse gets a NEW family
/// (`family::first`: the drawn id, generation 0, unused), so the credentials of the revoked family
/// stay cut: the revoked row is untouched and its token still says `CredentialsRevoked`. [M]
/// mutant (f): a key proof that revives a revoked family.
#[test]
fn s9b_14_a_device_with_no_live_family_gets_a_new_one() {
    let (mut fx, key, device) = with_device_key(0x32);
    let (account, owner) = (fx.account, fx.owner);
    let old_id = fx.family;
    edit_family(&mut fx, old_id, |row| {
        *row = family::revoke(row, day(1), RevokeReason::Reuse);
    });
    let revoked_before = family_row(&fx, old_id);
    let (cmd, drawn) = key_refresh(&mut fx, device, &key);
    let new_hash = cmd.new_hash.unwrap();
    let now = at(3, 1_000);
    let applied = run(&fx.reg, &fx, now, &cmd);

    let first = family::first(account, owner, device, drawn, new_hash, day(3));
    assert_eq!(
        applied.changes,
        vec![
            Change::PutFamily(first.clone()),
            Change::AppendLog(LogLine {
                account,
                at: day(3),
                action: LogAction::TokenReanchored,
                by: Some(LogActor::Member(owner)),
                detail: text("new_family"),
            }),
        ]
    );
    let grant = grant_of(&applied);
    assert_eq!(
        grant.facts.family,
        Some(drawn),
        "the credential names the NEW family"
    );
    assert_ne!(grant.facts.family, Some(old_id));
    assert_eq!(grant.generation, Some(Generation::ZERO));
    assert_eq!(grant.family_expires_at, Some(day(93)));
    commit(&mut fx, &applied);
    assert_eq!(
        family_row(&fx, old_id),
        revoked_before,
        "the revoked family is untouched"
    );
    assert_eq!(family_row(&fx, drawn), first);

    // the revoked family still refuses its tokens; the new one works with its token
    let stale = next_token(&mut fx);
    let old = run(
        &fx.reg,
        &fx,
        now + 5,
        &token_cmd(&fx, old_id, fx.token.hash, &stale),
    );
    assert_eq!(refusal_of(&old), RefreshRefusal::CredentialsRevoked);
    let next = next_token(&mut fx);
    let cmd = super::support::token_cmd_of(&fx, device, drawn, new_hash, next.hash, 8);
    let by_token = run(&fx.reg, &fx, now + 10, &cmd);
    assert_eq!(grant_of(&by_token).generation, Some(Generation::new(1)));
}

/// S9B-14 (never revives): a family that lapsed (idle, or never held past its deadline) is not
/// revived by a key proof either: the device gets a new family, and the lapsed row is untouched. With
/// a revoked family and a live one, the live one goes on.
#[test]
fn s9b_14_a_key_proof_never_revives_a_family() {
    // idle for 100 days, never revoked
    let (mut fx, key, device) = with_device_key(0x33);
    let id = fx.family;
    edit_family(&mut fx, id, |row| {
        row.generation = Generation::new(1);
        row.last_used = day(-100);
    });
    let lapsed = family_row(&fx, id);
    let (cmd, drawn) = key_refresh(&mut fx, device, &key);
    let applied = run(&fx.reg, &fx, at(0, 10), &cmd);
    assert_eq!(grant_of(&applied).facts.family, Some(drawn));
    commit(&mut fx, &applied);
    assert_eq!(family_row(&fx, id), lapsed);

    // never held and past its join deadline
    let (mut fx, key, device) = with_device_key(0x34);
    let id = fx.family;
    edit_family(&mut fx, id, |row| {
        row.created_at = day(-9);
        row.last_used = day(-9);
        row.rotated_at = day(-9);
    });
    let (cmd, drawn) = key_refresh(&mut fx, device, &key);
    let applied = run(&fx.reg, &fx, at(0, 10), &cmd);
    assert_eq!(grant_of(&applied).facts.family, Some(drawn));

    // a revoked family with the later use and a live one with the earlier: the live one goes on
    let (mut fx, key, device) = with_device_key(0x35);
    let revoked_id = fx.family;
    edit_family(&mut fx, revoked_id, |row| {
        row.generation = Generation::new(3);
        row.last_used = day(1);
        *row = family::revoke(row, day(1), RevokeReason::Reuse);
    });
    let (live_id, _live_token) = fx.add_family(device).unwrap();
    edit_family(&mut fx, live_id, |row| {
        row.generation = Generation::new(1);
        row.last_used = day(0);
    });
    let (cmd, drawn) = key_refresh(&mut fx, device, &key);
    let applied = run(&fx.reg, &fx, at(2, 10), &cmd);
    assert_eq!(
        grant_of(&applied).facts.family,
        Some(live_id),
        "the live family, not the revoked one"
    );
    assert_eq!(grant_of(&applied).generation, Some(Generation::new(2)));
    commit(&mut fx, &applied);
    assert_eq!(fx.reg.family(&drawn).unwrap(), None);
    assert_eq!(
        family_row(&fx, revoked_id).reason,
        Some(RevokeReason::Reuse)
    );
}

/// S9B-14 (what the signature must cover): a wrong signature, a signature over another device, over
/// another connection, another account or another purpose, a revoked device, an unknown device, a
/// device of another account and a key of another device are all `Unauthorized` with nothing spent
/// and nothing written. [M] mutant (d): the signature check skipped.
#[test]
fn s9b_14_a_key_proof_must_be_this_devices_signature_over_this_exact_thing() {
    let (mut fx, key, device) = with_device_key(0x36);
    let (account, owner) = (fx.account, fx.owner);
    // a second device of the same member with a key of its own
    let other_device = fx.add_device(account, owner, DeviceState::Active);
    let other_key = key_of(0x37);
    give_device_key(&mut fx, other_device, &other_key);
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let (other_account, other_account_device, _, _) = second_account(&mut fx);

    let good = super::support::device_proof(&fx, device, &key, 0x51);
    let other_connection = ProofOnConnection {
        exporter: connection(0x61),
        ..good.clone()
    };
    let proofs: Vec<(&str, DeviceId, ProofOnConnection)> = vec![
        (
            "another key",
            device,
            super::support::device_proof(&fx, device, &other_key, 0x51),
        ),
        ("another connection", device, other_connection),
        (
            "the other device's subject, signed with this key",
            device,
            key_proof(
                ProofPurpose::Refresh,
                &account,
                other_device.as_bytes(),
                0x51,
                &key,
            ),
        ),
        (
            "another account",
            device,
            key_proof(
                ProofPurpose::Refresh,
                &other_account,
                device.as_bytes(),
                0x51,
                &key,
            ),
        ),
        (
            "the purpose of an enrollment",
            device,
            key_proof(
                ProofPurpose::EnrollFinish,
                &account,
                device.as_bytes(),
                0x51,
                &key,
            ),
        ),
        (
            "the purpose of an app principal",
            device,
            key_proof(
                ProofPurpose::AppRefresh,
                &account,
                device.as_bytes(),
                0x51,
                &key,
            ),
        ),
        (
            "this key, another device's row",
            other_device,
            super::support::device_proof(&fx, other_device, &key, 0x51),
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
    ];
    for (what, subject, proof) in proofs {
        let cmd = key_cmd(&fx, subject, proof, &new, drawn);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
    // the control: the good proof is accepted
    let cmd = key_cmd(&fx, device, good, &new, drawn);
    let ok = run(&fx.reg, &fx, NOW, &cmd);
    assert!(matches!(ok.reply, RefreshOutcome::Granted(_)));

    // a revoked device with a valid proof is not authorized either
    edit_device(&mut fx, device, |row| row.state = DeviceState::Revoked);
    let revoked = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(refusal_of(&revoked), RefreshRefusal::Unauthorized);
    assert!(changes_nothing(&revoked));
}

/// S9B-14: a valid proof does not skip the rest of the standing: a pending device, a locked account,
/// a removed member, an old client and a missing attestation refuse as they do for a token.
#[test]
fn s9b_14_a_valid_proof_still_meets_the_standing_checks() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Fixture)>, RefreshRefusal)> = vec![
        (
            "a device in its hold",
            Box::new(|fx: &mut Fixture| {
                let device = fx.device;
                edit_device(fx, device, |row| {
                    row.state = DeviceState::Pending;
                    row.hold_until = Some(stamp(NOW + 60));
                });
            }),
            RefreshRefusal::DevicePending {
                hold_until: Some(stamp(NOW + 60)),
            },
        ),
        (
            "a locked account",
            Box::new(|fx: &mut Fixture| edit_account(fx, |row| row.state = AccountState::Locked)),
            RefreshRefusal::AccountLocked,
        ),
        (
            "a removed member",
            Box::new(|fx: &mut Fixture| {
                let owner = fx.owner;
                edit_member(fx, owner, |row| row.state = MemberState::Removed);
            }),
            RefreshRefusal::CredentialsRevoked,
        ),
        (
            "an old client",
            Box::new(|fx: &mut Fixture| {
                edit_account(fx, |row| row.min_client = Some(ClientVersion::new(9, 0, 0)))
            }),
            RefreshRefusal::ClientTooOld {
                min: ClientVersion::new(9, 0, 0),
            },
        ),
        (
            "no attestation",
            Box::new(|fx: &mut Fixture| {
                edit_account(fx, |row| row.policy.core.sso_required = true)
            }),
            RefreshRefusal::SsoRequired,
        ),
    ];
    for (what, arrange, expected) in cases {
        let (mut fx, key, device) = with_device_key(0x38);
        arrange(&mut fx);
        let (cmd, _) = key_refresh(&mut fx, device, &key);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(refusal_of(&applied), expected, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
}

/// S9B-14: a key proof NEVER triggers a reuse revocation (it presents no token), on every path.
#[test]
fn s9b_14_a_key_proof_never_triggers_a_reuse() {
    for scenario in super::support::scenarios() {
        if !scenario.name.starts_with("key_") {
            continue;
        }
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        assert!(applied.events.is_empty(), "{}", scenario.name);
        assert!(
            !applied
                .changes
                .iter()
                .any(|change| matches!(change, Change::PutRevocation(_))),
            "{}",
            scenario.name
        );
        assert_ne!(
            applied.reply,
            RefreshOutcome::Refused(RefreshRefusal::TokenReuse),
            "{}",
            scenario.name
        );
    }
}

/// The shape of a command is the proposer's: what the leader must have drawn for each kind of proof
/// is checked before anything is read, and a command that breaks it is an invariant error (never a
/// refusal, never a repair); a family id that already exists and a hash the family already knows are
/// refused the same way.
#[test]
fn s9b_14_a_malformed_command_is_an_invariant_error() {
    let invariant = |name: &'static str| Err(ApplyError::Invariant(Invariant::new(name)));
    let (mut fx, key, device) = with_device_key(0x39);
    let (good, drawn) = key_refresh(&mut fx, device, &key);
    let apply = |fx: &Fixture, cmd: &RefreshCmd| apply_refresh(&fx.reg, &fx.ctx(7, NOW), cmd);

    let mut no_family = good.clone();
    no_family.new_family = None;
    assert_eq!(
        apply(&fx, &no_family),
        invariant("refresh_new_family_misplaced")
    );
    let mut no_hash = good.clone();
    no_hash.new_hash = None;
    assert_eq!(
        apply(&fx, &no_hash),
        invariant("refresh_new_hash_misplaced")
    );

    let new = next_token(&mut fx);
    let mut by_token = token_cmd(&fx, fx.family, fx.token.hash, &new);
    by_token.new_family = Some(drawn);
    assert_eq!(
        apply(&fx, &by_token),
        invariant("refresh_new_family_misplaced")
    );
    let mut by_token = token_cmd(&fx, fx.family, fx.token.hash, &new);
    by_token.new_hash = None;
    assert_eq!(
        apply(&fx, &by_token),
        invariant("refresh_new_hash_misplaced")
    );
    let by_token = token_cmd(&fx, fx.family, fx.token.hash, &new);

    // a hash the family already knows is no new token: its current one, and a spent one
    let current = token_cmd_of(&fx, fx.device, fx.family, fx.token.hash, fx.token.hash, 1);
    assert_eq!(apply(&fx, &current), invariant("refresh_new_hash_known"));
    let rotated = run(&fx.reg, &fx, NOW, &by_token);
    commit(&mut fx, &rotated);
    let spent = token_cmd_of(&fx, fx.device, fx.family, new.hash, fx.token.hash, 1);
    assert_eq!(apply(&fx, &spent), invariant("refresh_new_hash_known"));

    // a drawn family that exists already is never overwritten
    let id = fx.family;
    edit_family(&mut fx, id, |row| {
        *row = family::revoke(row, day(1), RevokeReason::Reuse);
    });
    let mut collides = good;
    collides.new_family = Some(fx.family);
    assert_eq!(
        apply(&fx, &collides),
        invariant("refresh_new_family_exists")
    );
}

// ---- S9B-15: app principals ------------------------------------------------------------------------------

/// S9B-15 `an_app_principal_never_rotates` (section 5.3): no change at all, no new hash, no device and no
/// family in the grant, the principal's scopes in it, no generation and no family expiry.
#[test]
fn s9b_15_an_app_principal_never_rotates() {
    let mut fx = Fixture::personal();
    let key = key_of(0x41);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let proof = app_proof(&fx, member, &key, 0x71);
    let cmd = app_cmd(&fx, member, proof);
    assert_eq!(cmd.new_hash, None, "nothing rotates");
    assert_eq!(cmd.new_family, None);
    let digest = registry_digest(&fx.reg).unwrap();
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(changes_nothing(&applied), "no PutFamily, no log, no event");
    let grant = grant_of(&applied);
    assert_eq!(grant.facts.account, fx.account);
    assert_eq!(grant.facts.member, member);
    assert_eq!(grant.facts.device, None);
    assert_eq!(grant.facts.family, None);
    assert_eq!(
        grant.facts.scopes,
        Some(scopes(b"ci\n")),
        "the apps it signs for"
    );
    assert_eq!(grant.facts.sso, None);
    assert_eq!(grant.facts.issued_at, stamp(NOW));
    assert_eq!(grant.facts.expires_at, stamp(NOW + 12 * 3_600));
    assert_eq!(grant.facts.nonce, nonce(3));
    assert_eq!(grant.generation, None);
    assert_eq!(grant.family_expires_at, None);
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
    let grant = grant_of(&run(&fx.reg, &fx, at(3_000, 0), &cmd));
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

/// S9B-15: two refreshes at once (two entries of one batch, and many more) all grant and revoke
/// nothing: "concurrent instances ... would trip reuse detection and revoke themselves".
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

/// A device whose row names a key in a security chip refreshes by its key only with a signature of that
/// key too. Its token still works: the credential it gets names the chip's key, and `hello` asks for
/// the signature then.
#[test]
fn s9b_14_a_refresh_by_key_needs_the_chips_signature_when_the_row_names_one() {
    let (mut fx, key, device) = with_device_key(0x39);
    let chip = public_point(HardwareChip::Tpm);
    edit_device(&mut fx, device, |row| row.hardware = Some(chip));
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let own = super::support::device_proof(&fx, device, &key, 0x5a);
    let foreign = HardwareSignature::from_bytes([7; HardwareSignature::LEN]);
    for (what, proof) in [
        ("missing", own.clone()),
        ("wrong", own.clone().with_hardware(foreign)),
    ] {
        let applied = run(&fx.reg, &fx, NOW, &key_cmd(&fx, device, proof, &new, drawn));
        assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized, "{what}");
        assert!(changes_nothing(&applied), "{what}");
    }
    let by_token = token_cmd(&fx, fx.family, fx.token.hash, &new);
    let granted = run(&fx.reg, &fx, NOW, &by_token);
    assert_eq!(grant_of(&granted).facts.hardware, Some(chip));
    assert_eq!(grant_of(&granted).facts.holder, key.public().id());
}

/// A key in a chip that the row does not name proves nothing: the refresh is refused although the
/// device's own signature is good.
#[test]
fn s9b_14_a_chips_signature_that_the_row_does_not_name_is_refused() {
    let (mut fx, key, device) = with_device_key(0x3a);
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let proof = super::support::device_proof(&fx, device, &key, 0x5b)
        .with_hardware(HardwareSignature::from_bytes([7; HardwareSignature::LEN]));
    let applied = run(&fx.reg, &fx, NOW, &key_cmd(&fx, device, proof, &new, drawn));
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    assert!(changes_nothing(&applied));
}

/// S9B-15 (who may): a bad signature, another purpose, a person's id, an unknown member and another
/// account are `Unauthorized`; an attestation policy on the row needs matching facts; the account's
/// own checks apply (a lock, a ban, an old client) and the single sign-on rule does not.
#[test]
fn s9b_15_who_may_refresh_as_an_app() {
    let mut fx = Fixture::personal();
    let key = key_of(0x44);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let good = app_proof(&fx, member, &key, 0x73);
    let (account, owner) = (fx.account, fx.owner);
    let proofs: Vec<(&str, azlin_regbase::MemberId, ProofOnConnection)> = vec![
        (
            "another key",
            member,
            app_proof(&fx, member, &key_of(0x45), 0x73),
        ),
        (
            "the purpose of a device",
            member,
            key_proof(
                ProofPurpose::Refresh,
                &account,
                member.as_bytes(),
                0x73,
                &key,
            ),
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
            azlin_regbase::MemberId::from_bytes([0xcc; 16]),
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
    cmd.attestation = Some(crate::session::AttestationFacts {
        policy: text("other"),
    });
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::Unauthorized,
        "another policy"
    );
    cmd.attestation = Some(crate::session::AttestationFacts {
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
    cmd.attestation = Some(crate::session::AttestationFacts {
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
    let (fx, cmd) =
        build(&|fx: &mut Fixture| edit_account(fx, |row| row.state = AccountState::Locked));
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

/// The refusals of the key paths all say that nothing was spent: a refusal of a signature has no
/// token to spend.
#[test]
fn the_refusals_of_the_key_paths_spend_nothing() {
    for scenario in super::support::scenarios() {
        if !(scenario.name.starts_with("key_") || scenario.name.starts_with("app_")) {
            continue;
        }
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        if let RefreshOutcome::Refused(refusal) = &applied.reply {
            assert!(refusal.spent_nothing(), "{}", scenario.name);
            assert!(changes_nothing(&applied), "{}", scenario.name);
        }
    }
}

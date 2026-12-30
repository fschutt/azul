//! S9B-01 to S9B-13, S9B-18 and S9B-21 to S9B-25: the refresh of a device with its token, through the
//! function the dispatcher calls (`apply_refresh`), on a `MemRegistry` that the changes are committed
//! to; the checks that run over every path of the apply run over `support::scenarios()`.

use azlin_contract::{DriveAccess, ReadOnlyWhy};
use azlin_keys::Span;
use azlin_regbase::{
    AccountKind, ClientVersion, DayStart, FamilyId, Generation, LogIndex, Place, PolicyEpoch,
    SmallText, TokenHash, UsedHashes,
};
use azlin_seams::{ChainSeq, RestoreEpoch};

use crate::apply::Refusal;
use crate::columns::{ColumnKind, TimeKind, REGISTRY_COLUMNS};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::events::{audience_devices, Audience, DerivedEvent, EventKind, EventSubject};
use crate::family;
use crate::rows::{
    AccountState, DeviceState, FamilyRow, Holds, LogAction, LogActor, LogLine, MemberState,
    RevocationRow, RevocationSubject, RevokeReason,
};
use crate::session::{
    apply_refresh, family_expires_at, GrantFacts, RefreshCmd, RefreshOutcome, RefreshRefusal,
    SsoFacts,
};
use crate::store::{Change, Overlay, RegistryRead, RegistryStore};
use crate::testkit::{first_entry, log_of, CountingRead, FaultyRead, Fixture, SeededRng, TestToken};

use super::support::{
    at, changes_nothing, commit, day, day_of, edit_account, edit_device, edit_family, edit_member,
    give_device_key, grant_of, key_cmd, key_of, next_family, next_token, nonce, refusal_of, run,
    scenarios, second_account, stamp, token_cmd, token_cmd_of, DAY, SCENARIO_NOW, TODAY,
};

/// The refresh time of most checks.
const NOW: u64 = SCENARIO_NOW;

fn holds(whys: &[ReadOnlyWhy]) -> Holds {
    let mut set = Holds::empty();
    for why in whys {
        set = set.with(*why).unwrap();
    }
    set
}

// ---- S9B-01 ------------------------------------------------------------------------------------------

/// S9B-01 `refresh_with_the_current_token_rotates_and_grants` (old `the_rotation_is_the_refresh_s_last_write`):
/// the family moves one generation on, the old token is the newest spent one, and the facts of the
/// credential are the entry's.
#[test]
fn s9b_01_refresh_with_the_current_token_rotates_and_grants() {
    let mut fx = Fixture::personal();
    let before = super::support::family_row(&fx, fx.family);
    let new = next_token(&mut fx);
    let now = at(3, 5 * 3_600);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.restores = RestoreEpoch::new(4);
    let applied = run(&fx.reg, &fx, now, &cmd);

    let expected = FamilyRow {
        current: new.hash,
        used: UsedHashes::new(vec![fx.token.hash]).unwrap(),
        generation: Generation::new(1),
        current_used: false,
        rotated_at: day(3),
        last_used: day(3),
        ..before.clone()
    };
    assert_eq!(applied.changes, vec![Change::PutFamily(expected.clone())]);
    assert!(applied.events.is_empty() && applied.effects.is_empty());

    let grant = grant_of(&applied).clone();
    let row_of_device = fx.reg.device(&fx.device).unwrap().unwrap();
    assert_eq!(
        grant.facts,
        GrantFacts {
            account: fx.account,
            member: fx.owner,
            device: Some(fx.device),
            family: Some(fx.family),
            policy_epoch: PolicyEpoch::new(1),
            issued_at: stamp(now),
            expires_at: stamp(now + 12 * 3_600),
            nonce: nonce(1),
            scopes: None,
            sso: None,
            holder: row_of_device.keys.signer().unwrap().id(),
            hardware: None,
            place: Place {
                seq: ChainSeq::MIN,
                hash: first_entry(fx.account).hash,
                restores: RestoreEpoch::new(4),
            },
        }
    );
    assert_eq!(grant.generation, Some(Generation::new(1)));
    assert_eq!(
        grant.family_expires_at,
        Some(day(93)),
        "today plus the 90 idle days"
    );
    assert_eq!(grant.access, DriveAccess::Writable);

    commit(&mut fx, &applied);
    assert_eq!(super::support::family_row(&fx, fx.family), expected);
}

/// S9B-01: the credential lives 12 hours for a personal, family and team account and an hour for a
/// business account, from the account's policy; the policy's value is clamped to 12 hours at most
/// and one minute at least.
#[test]
fn s9b_01_the_credential_lifetime_follows_the_account_policy() {
    for kind in [
        AccountKind::Personal,
        AccountKind::Family,
        AccountKind::Team,
    ] {
        let mut fx = Fixture::personal();
        let policy = Fixture::new().account_row(fx.account, kind).policy;
        edit_account(&mut fx, |row| {
            row.kind = kind;
            row.policy = policy;
        });
        let new = next_token(&mut fx);
        let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(
            grant_of(&applied).facts.expires_at,
            stamp(NOW + 12 * 3_600),
            "{kind:?}"
        );
    }
    let mut fx = Fixture::business(1, 1);
    let device = fx.device;
    let (family, token) = fx.add_family(device).unwrap();
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, family, token.hash, &new);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(
        grant_of(&applied).facts.expires_at,
        stamp(NOW + 3_600),
        "business"
    );

    for (asked, lives) in [
        (Span::days(2), 12 * 3_600),
        (Span::hours(12), 12 * 3_600),
        (Span::minutes(30), 30 * 60),
        (Span::secs(60), 60),
        (Span::secs(10), 60),
        (Span::ZERO, 60),
    ] {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| row.policy.core.credential_ttl = asked);
        let new = next_token(&mut fx);
        let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        assert_eq!(
            grant_of(&applied).facts.expires_at,
            stamp(NOW + lives),
            "policy asks {asked:?}"
        );
    }
}

// ---- S9B-02 ------------------------------------------------------------------------------------------

type Refused = (&'static str, Fixture, RefreshCmd, u64, RefreshRefusal);

/// Every refusal that spends nothing, with the registry and the command that meet it.
fn refusals_that_spend_nothing() -> Vec<Refused> {
    let mut out: Vec<Refused> = Vec::new();

    let mut fx = Fixture::personal();
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, FamilyId::from_bytes([0x99; 16]), fx.token.hash, &new);
    out.push((
        "an unknown family",
        fx,
        cmd,
        NOW,
        RefreshRefusal::Unauthorized,
    ));

    let mut fx = Fixture::personal();
    let (_, _, other_family, other_token) = second_account(&mut fx);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, other_family, other_token.hash, &new);
    out.push((
        "the family of another account",
        fx,
        cmd,
        NOW,
        RefreshRefusal::Unauthorized,
    ));

    let mut fx = Fixture::personal();
    let (account, owner) = (fx.account, fx.owner);
    let second_device = fx.add_device(account, owner, DeviceState::Active);
    let (second_family, second_token) = fx.add_family(second_device).unwrap();
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, second_family, second_token.hash, &new);
    out.push((
        "the family of another device",
        fx,
        cmd,
        NOW,
        RefreshRefusal::Unauthorized,
    ));

    let mut fx = Fixture::personal();
    let stranger = next_token(&mut fx);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, stranger.hash, &new);
    out.push((
        "a token the family never had",
        fx,
        cmd,
        NOW,
        RefreshRefusal::Unauthorized,
    ));

    for (what, state) in [
        ("locked", AccountState::Locked),
        ("archived", AccountState::Archived),
    ] {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| row.state = state);
        let new = next_token(&mut fx);
        let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        out.push((what, fx, cmd, NOW, RefreshRefusal::AccountLocked));
    }

    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.ban_until = Some(day(2)));
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "banned, the grace over",
        fx,
        cmd,
        NOW,
        RefreshRefusal::AccountBanned { until: day(2) },
    ));

    let mut fx = Fixture::personal();
    let device = fx.device;
    let hold = stamp(NOW + 3_600);
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = Some(hold);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a device in its hold",
        fx,
        cmd,
        NOW,
        RefreshRefusal::DevicePending {
            hold_until: Some(hold),
        },
    ));

    for (what, state) in [
        ("suspended", MemberState::Suspended),
        ("removed", MemberState::Removed),
    ] {
        let mut fx = Fixture::personal();
        let owner = fx.owner;
        edit_member(&mut fx, owner, |row| row.state = state);
        let new = next_token(&mut fx);
        let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        out.push((what, fx, cmd, NOW, RefreshRefusal::CredentialsRevoked));
    }

    let mut fx = Fixture::personal();
    let device = fx.device;
    edit_device(&mut fx, device, |row| row.state = DeviceState::Revoked);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a revoked device",
        fx,
        cmd,
        NOW,
        RefreshRefusal::CredentialsRevoked,
    ));

    let mut fx = Fixture::personal();
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        *row = family::revoke(row, day(1), RevokeReason::Lockdown);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a revoked family",
        fx,
        cmd,
        NOW,
        RefreshRefusal::CredentialsRevoked,
    ));

    let mut fx = Fixture::personal();
    let min = ClientVersion::new(2, 0, 0);
    edit_account(&mut fx, |row| row.min_client = Some(min));
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a client that is too old",
        fx,
        cmd,
        NOW,
        RefreshRefusal::ClientTooOld { min },
    ));

    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.policy.core.sso_required = true);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(("no attestation", fx, cmd, NOW, RefreshRefusal::SsoRequired));

    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| {
        row.policy.core.sso_required = true;
        row.policy.core.sso_max_age = Some(Span::hours(8));
    });
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.sso = Some(SsoFacts {
        provider: super::support::text("acme"),
        auth_time: stamp(NOW - 9 * 3_600),
    });
    out.push((
        "a stale attestation",
        fx,
        cmd,
        NOW,
        RefreshRefusal::SsoStale,
    ));

    let mut fx = Fixture::personal();
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        row.generation = Generation::new(1);
        row.last_used = day(-91);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a family idle for 91 days",
        fx,
        cmd,
        NOW - 2 * DAY,
        RefreshRefusal::CredentialsRevoked,
    ));

    let mut fx = Fixture::personal();
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        row.created_at = day(-9);
        row.last_used = day(-9);
        row.rotated_at = day(-9);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push((
        "a family nobody held past its deadline",
        fx,
        cmd,
        NOW,
        RefreshRefusal::CredentialsRevoked,
    ));

    out
}

/// S9B-02 `a_refusal_before_the_rotation_spends_nothing` [M] (old
/// `a_failure_before_the_rotation_spends_nothing_and_says_so`): for every refusal but a reuse,
/// `Applied` has no change, no event and no effect, the reply is the refusal, and the refusal says
/// that nothing was spent; then the SAME token works once the cause is gone.
#[test]
fn s9b_02_a_refusal_before_the_rotation_spends_nothing() {
    let cases = refusals_that_spend_nothing();
    assert!(cases.len() >= 17, "{} cases", cases.len());
    for (what, fx, cmd, unix, expected) in cases {
        let applied = run(&fx.reg, &fx, unix, &cmd);
        assert!(changes_nothing(&applied), "{what}: {applied:?}");
        assert_eq!(refusal_of(&applied), expected, "{what}");
        assert!(expected.spent_nothing(), "{what}");
        // nothing was applied: the registry is as it was
        let again = run(&fx.reg, &fx, unix, &cmd);
        assert_eq!(
            again, applied,
            "{what}: the same request is refused the same way"
        );
    }
}

/// S9B-02: a refusal that spent nothing leaves the token good: the pending device's refresh succeeds
/// with the very token the refusal kept, once the hold is over (and so for a locked account that is
/// unlocked, a client that is updated).
#[test]
fn s9b_02_the_token_a_refusal_kept_works_after_the_cause_is_gone() {
    let mut fx = Fixture::personal();
    let device = fx.device;
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = Some(stamp(NOW + 100));
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    let refused = run(&fx.reg, &fx, NOW, &cmd);
    assert!(changes_nothing(&refused));
    commit(&mut fx, &refused);
    edit_device(&mut fx, device, |row| row.state = DeviceState::Active);
    let granted = run(&fx.reg, &fx, NOW + 200, &cmd);
    assert_eq!(grant_of(&granted).generation, Some(Generation::new(1)));
}

// ---- S9B-03, -04, -05 --------------------------------------------------------------------------------

/// S9B-03 `a_lost_answer_is_answered_again` [M] (old
/// `a_refresh_whose_answer_was_lost_is_answered_again_from_the_same_token`): T1 grants T2; the
/// answer is lost; presenting T1 again grants T3 (T2 is spent now, T1 stays the newest of the spent
/// ones, so a third ask of T1 is answered again), until T3 itself is presented.
#[test]
fn s9b_03_a_lost_answer_is_answered_again() {
    let mut fx = Fixture::personal();
    let t1 = fx.token.hash;
    let (t2, t3, t4) = (
        next_token(&mut fx),
        next_token(&mut fx),
        next_token(&mut fx),
    );
    let first = run(&fx.reg, &fx, NOW, &token_cmd(&fx, fx.family, t1, &t2));
    assert_eq!(grant_of(&first).generation, Some(Generation::new(1)));
    commit(&mut fx, &first);

    // the answer was lost: T1 again
    let second_cmd = token_cmd(&fx, fx.family, t1, &t3);
    let second = run(&fx.reg, &fx, NOW + 5, &second_cmd);
    assert_eq!(grant_of(&second).generation, Some(Generation::new(2)));
    assert!(second.events.is_empty() && second.effects.is_empty());
    let row = match second.changes.as_slice() {
        [Change::PutFamily(row)] => row.clone(),
        other => panic!("one family change: {other:?}"),
    };
    assert_eq!(row.current, t3.hash, "T3 is current: the hash only");
    assert_eq!(
        row.used.as_slice(),
        [t2.hash, t1],
        "T2 is spent, T1 stays the newest"
    );
    assert!(!row.current_used);
    commit(&mut fx, &second);

    // a third ask of T1 is answered again
    let third = run(&fx.reg, &fx, NOW + 10, &token_cmd(&fx, fx.family, t1, &t4));
    assert_eq!(grant_of(&third).generation, Some(Generation::new(3)));
    // T2 is spent: a later presentation of it is a reuse
    let reuse = run(
        &fx.reg,
        &fx,
        NOW + 10,
        &token_cmd(&fx, fx.family, t2.hash, &t4),
    );
    assert_eq!(refusal_of(&reuse), RefreshRefusal::TokenReuse);
    assert!(!reuse.changes.is_empty(), "a reuse revokes the family");
    // T3 is current: presenting it ends the grace of T1 (it is no longer the newest spent token)
    let current = run(
        &fx.reg,
        &fx,
        NOW + 10,
        &token_cmd(&fx, fx.family, t3.hash, &t4),
    );
    assert_eq!(grant_of(&current).generation, Some(Generation::new(3)));
    let mut after = fx.reg.clone();
    after.commit(&current.changes).unwrap();
    let t5 = next_token(&mut fx);
    let late = apply_refresh(
        &after,
        &fx.ctx(8, NOW + 20),
        &token_cmd(&fx, fx.family, t1, &t5),
    )
    .unwrap();
    assert_eq!(
        refusal_of(&late),
        RefreshRefusal::TokenReuse,
        "T1 is a reuse once T3 was presented"
    );
}

/// S9B-04 `once_the_new_token_was_used_the_old_one_is_a_reuse` [M]: T1 grants T2, T2 grants T3,
/// T1 again is a REUSE: the refusal is an `Ok(Applied)` with the effects of the revocation, the
/// member's other families are untouched, and the same family never refreshes again.
#[test]
fn s9b_04_once_the_new_token_was_used_the_old_one_is_a_reuse() {
    let mut fx = Fixture::personal();
    let (account, owner) = (fx.account, fx.owner);
    // another device of the member, with a family of its own
    let other_device = fx.add_device(account, owner, DeviceState::Active);
    let (other_family, other_token) = fx.add_family(other_device).unwrap();
    let other_before = super::support::family_row(&fx, other_family);

    let t1 = fx.token.hash;
    let (t2, t3, t4) = (
        next_token(&mut fx),
        next_token(&mut fx),
        next_token(&mut fx),
    );
    let a = run(&fx.reg, &fx, NOW, &token_cmd(&fx, fx.family, t1, &t2));
    commit(&mut fx, &a);
    let b = run(
        &fx.reg,
        &fx,
        NOW + 10,
        &token_cmd(&fx, fx.family, t2.hash, &t3),
    );
    commit(&mut fx, &b);

    let now = NOW + 20;
    let applied = run(&fx.reg, &fx, now, &token_cmd(&fx, fx.family, t1, &t4));
    assert_eq!(refusal_of(&applied), RefreshRefusal::TokenReuse);
    let before = super::support::family_row(&fx, fx.family);
    assert_eq!(
        applied.changes,
        vec![
            Change::PutFamily(family::revoke(&before, day_of(now), RevokeReason::Reuse)),
            Change::PutRevocation(RevocationRow {
                subject: RevocationSubject::Family(fx.family),
                at: day_of(now),
                reason: RevokeReason::Reuse,
                prune_after: None,
            }),
            Change::AppendLog(LogLine {
                account,
                at: day_of(now),
                action: LogAction::TokenReuse,
                by: Some(LogActor::Member(owner)),
                detail: SmallText::empty(),
            }),
        ]
    );
    assert_eq!(
        applied.events,
        vec![DerivedEvent {
            kind: EventKind::Revoked,
            account,
            subject: EventSubject::Family(fx.family),
            audience: Audience::AdminsAndMemberDevices(owner),
            index: LogIndex::new(7),
        }]
    );
    assert!(applied.effects.is_empty());
    commit(&mut fx, &applied);

    let revoked = super::support::family_row(&fx, fx.family);
    assert_eq!(revoked.revoked_at, Some(day_of(now)));
    assert_eq!(revoked.reason, Some(RevokeReason::Reuse));
    assert!(fx
        .reg
        .revocation(&RevocationSubject::Family(fx.family))
        .unwrap()
        .is_some());
    let log = log_of(&fx.reg, &account).unwrap();
    assert_eq!(log.len(), 1, "one line in the log");
    assert_eq!(log[0].line.action, LogAction::TokenReuse);
    assert_eq!(log[0].line.by, Some(LogActor::Member(owner)));

    // the member's other family is untouched and still refreshes
    assert_eq!(super::support::family_row(&fx, other_family), other_before);
    let new = next_token(&mut fx);
    let other = run(
        &fx.reg,
        &fx,
        now + 1,
        &token_cmd_of(
            &fx,
            other_device,
            other_family,
            other_token.hash,
            new.hash,
            4,
        ),
    );
    assert_eq!(grant_of(&other).generation, Some(Generation::new(1)));

    // the revoked family never refreshes again: neither the current token nor the old one, and no
    // second reuse is recorded
    for presented in [t3.hash, t1, t2.hash] {
        let new = next_token(&mut fx);
        let again = run(
            &fx.reg,
            &fx,
            now + 60,
            &token_cmd(&fx, fx.family, presented, &new),
        );
        assert_eq!(refusal_of(&again), RefreshRefusal::CredentialsRevoked);
        assert!(
            changes_nothing(&again),
            "no second revocation, no second log line"
        );
    }
}

/// S9B-05 `the_21st_token_back_is_unknown_not_reuse`: the family keeps 20 spent hashes (`USED_HASHES_KEPT`):
/// after 22 rotations the one 21 back is unknown, with no revocation, and the 20th back is a reuse.
#[test]
fn s9b_05_the_21st_token_back_is_unknown_not_reuse() {
    assert_eq!(family::USED_HASHES_KEPT, 20);
    let mut fx = Fixture::personal();
    let mut tokens: Vec<TokenHash> = vec![fx.token.hash];
    for step in 0..22u64 {
        let new = next_token(&mut fx);
        let presented = *tokens.last().unwrap();
        let applied = run(
            &fx.reg,
            &fx,
            NOW + step,
            &token_cmd(&fx, fx.family, presented, &new),
        );
        commit(&mut fx, &applied);
        tokens.push(new.hash);
    }
    // current: tokens[22]; the newest spent: tokens[21]; the 20th spent back: tokens[2]
    let family = super::support::family_row(&fx, fx.family);
    assert_eq!(family.used.len(), 20);
    assert_eq!(family.generation, Generation::new(22));
    let probe = |presented: TokenHash| {
        let new = TestToken::from_bytes([0xee; 32]);
        run(
            &fx.reg,
            &fx,
            NOW + 100,
            &token_cmd(&fx, fx.family, presented, &new),
        )
    };
    let unknown = probe(tokens[1]);
    assert_eq!(
        refusal_of(&unknown),
        RefreshRefusal::Unauthorized,
        "21 back"
    );
    assert!(changes_nothing(&unknown), "no revocation");
    let first = probe(tokens[0]);
    assert_eq!(refusal_of(&first), RefreshRefusal::Unauthorized, "22 back");
    let oldest_kept = probe(tokens[2]);
    assert_eq!(
        refusal_of(&oldest_kept),
        RefreshRefusal::TokenReuse,
        "20 back is still a reuse"
    );
}

// ---- S9B-06 ------------------------------------------------------------------------------------------

/// S9B-06 `a_revoked_family_or_device_or_member_refuses` (old
/// `x_delta_edge_1_a_refresh_that_meets_the_committed_removal_gets_no_credentials_at_all`): a revoked
/// family, a revoked device, a removed or suspended member each refuse `CredentialsRevoked` with no
/// change and no facts of a grant.
#[test]
fn s9b_06_a_revoked_family_or_device_or_member_refuses() {
    let cases = refusals_that_spend_nothing();
    let mut seen = 0;
    for (what, fx, cmd, unix, expected) in cases {
        if expected != RefreshRefusal::CredentialsRevoked
            || what.contains("idle")
            || what.contains("held")
        {
            continue;
        }
        seen += 1;
        let applied = run(&fx.reg, &fx, unix, &cmd);
        assert!(changes_nothing(&applied), "{what}");
        assert!(
            matches!(
                applied.reply,
                RefreshOutcome::Refused(RefreshRefusal::CredentialsRevoked)
            ),
            "{what}"
        );
    }
    assert_eq!(
        seen, 4,
        "a revoked family and device, a suspended and a removed member"
    );
}

// ---- S9B-07, -08 -------------------------------------------------------------------------------------

/// A personal fixture whose family was held once, last used `idle` days ago, in an account whose
/// period ends `period` days from today.
fn idle_fixture(idle: i64, period: Option<i64>) -> Fixture {
    let mut fx = Fixture::personal();
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        row.generation = Generation::new(1);
        row.created_at = day(-idle);
        row.rotated_at = day(-idle);
        row.last_used = day(-idle);
    });
    edit_account(&mut fx, |row| row.period_until = period.map(day));
    fx
}

/// S9B-07 `the_idle_rule` (old `a_family_idle_for_91_days_on_a_paid_drive_still_refreshes`): a family
/// unused for more than 90 days refuses `CredentialsRevoked` once the account's period and its 14
/// days of grace have passed; on a paid account, and within the grace, it still refreshes; each
/// boundary day has its assertion.
#[test]
fn s9b_07_the_idle_rule() {
    let now = at(0, 3_600);
    // (days idle, period until in days from today, still refreshes)
    let table: [(i64, Option<i64>, bool); 9] = [
        (89, None, true),
        (90, None, true),
        (91, None, false),
        (400, Some(10), true),   // paid
        (400, Some(0), true),    // the period's last day
        (400, Some(-14), true),  // day 14 of the grace
        (400, Some(-15), false), // day 15
        (91, Some(-14), true),   // 91 days idle, grace day 14
        (91, Some(-15), false),
    ];
    for (idle, period, refreshes) in table {
        let mut fx = idle_fixture(idle, period);
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            now,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        if refreshes {
            let grant = grant_of(&applied);
            let ends = family_expires_at(day(0), period.map(day)).unwrap();
            assert_eq!(
                grant.family_expires_at,
                Some(ends),
                "idle {idle}, period {period:?}"
            );
        } else {
            assert_eq!(
                refusal_of(&applied),
                RefreshRefusal::CredentialsRevoked,
                "idle {idle}, period {period:?}"
            );
            assert!(changes_nothing(&applied));
        }
    }
}

/// A locked account's families do not run out idle: its refresh is refused for the lock, not for the
/// age (its owner who comes back can still prove it).
#[test]
fn s9b_07_a_locked_account_is_refused_as_locked_not_as_idle() {
    let mut fx = idle_fixture(400, None);
    edit_account(&mut fx, |row| row.state = AccountState::Locked);
    let new = next_token(&mut fx);
    let applied = run(
        &fx.reg,
        &fx,
        at(0, 10),
        &token_cmd(&fx, fx.family, fx.token.hash, &new),
    );
    assert_eq!(refusal_of(&applied), RefreshRefusal::AccountLocked);
}

/// S9B-08 `the_join_deadline` (DRIFT D-4): a family nobody ever presented (`generation == 0`, first
/// token unused) is refused once `created_at + 7 days` has passed, paid or not; one refreshed once, or
/// whose first token was presented, is not subject to it.
#[test]
fn s9b_08_the_join_deadline() {
    let now = at(0, 3_600);
    for paid in [None, Some(400)] {
        for (made, refuses) in [(6, false), (7, false), (8, true), (60, true)] {
            let mut fx = Fixture::personal();
            let family_id = fx.family;
            edit_family(&mut fx, family_id, |row| {
                row.created_at = day(-made);
                row.rotated_at = day(-made);
                row.last_used = day(-made);
            });
            edit_account(&mut fx, |row| row.period_until = paid.map(day));
            let new = next_token(&mut fx);
            let applied = run(
                &fx.reg,
                &fx,
                now,
                &token_cmd(&fx, fx.family, fx.token.hash, &new),
            );
            if refuses {
                assert_eq!(
                    refusal_of(&applied),
                    RefreshRefusal::CredentialsRevoked,
                    "made {made} days ago, paid {paid:?}"
                );
                assert!(changes_nothing(&applied));
            } else {
                assert!(
                    matches!(applied.reply, RefreshOutcome::Granted(_)),
                    "made {made} days ago"
                );
            }
        }
    }
    // held: refreshed once, or its first token was presented
    for held in [true, false] {
        let mut fx = Fixture::personal();
        let family_id = fx.family;
        edit_family(&mut fx, family_id, |row| {
            row.created_at = day(-8);
            row.rotated_at = day(-8);
            row.last_used = day(-8);
            if held {
                row.generation = Generation::new(1);
            } else {
                row.current_used = true;
            }
        });
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            now,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        assert!(
            matches!(applied.reply, RefreshOutcome::Granted(_)),
            "held by {held}"
        );
    }
}

// ---- S9B-09 ------------------------------------------------------------------------------------------

/// S9B-09 `a_pending_device_gets_nothing_and_keeps_its_token` (old
/// `a_family_whose_recovery_lockdown_is_pending_gets_no_credentials_and_keeps_its_token`): a device in
/// its hold is refused `DevicePending` with the exact end of the hold, nothing changes, and its token
/// is presented again after the hold; a pending device with no hold on record says so.
#[test]
fn s9b_09_a_pending_device_gets_nothing_and_keeps_its_token() {
    let mut fx = Fixture::personal();
    let device = fx.device;
    let hold = stamp(at(2, 7_200));
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = Some(hold);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    let applied = run(&fx.reg, &fx, NOW, &cmd);
    assert!(changes_nothing(&applied));
    assert_eq!(
        refusal_of(&applied),
        RefreshRefusal::DevicePending {
            hold_until: Some(hold)
        }
    );
    assert!(refusal_of(&applied).spent_nothing());
    // the hold is over and the device is active: the same token works
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Active;
        row.hold_until = None;
    });
    let granted = run(&fx.reg, &fx, hold.as_secs() + 1, &cmd);
    assert_eq!(grant_of(&granted).generation, Some(Generation::new(1)));

    // a pending device that is waiting for an approval has no hold to name
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = None;
    });
    let waiting = run(&fx.reg, &fx, NOW, &cmd);
    assert_eq!(
        refusal_of(&waiting),
        RefreshRefusal::DevicePending { hold_until: None }
    );
    assert!(changes_nothing(&waiting));
}

// ---- S9B-10, -11, -12, -13 ---------------------------------------------------------------------------

/// S9B-10 `account_state_and_credentials`: a writable account is granted `Writable`; a read-only one
/// (unpaid, the operator's hold, ...) is granted `ReadOnly(why)` for its strictest hold; a deleting
/// account reads but does not write; a locked or archived one is refused `AccountLocked` with no
/// change (the token is kept).
#[test]
fn s9b_10_account_state_and_credentials() {
    use ReadOnlyWhy::{LockdownPending, Moving, Operator, Unknown, Unpaid};
    let cases: Vec<(&str, AccountState, Holds, DriveAccess)> = vec![
        (
            "writable",
            AccountState::Writable,
            holds(&[]),
            DriveAccess::Writable,
        ),
        (
            "unpaid",
            AccountState::ReadOnly,
            holds(&[Unpaid]),
            DriveAccess::ReadOnly(Unpaid),
        ),
        (
            "operator hold",
            AccountState::ReadOnly,
            holds(&[Operator]),
            DriveAccess::ReadOnly(Operator),
        ),
        (
            "moving",
            AccountState::ReadOnly,
            holds(&[Moving]),
            DriveAccess::ReadOnly(Moving),
        ),
        (
            "a pending lockdown",
            AccountState::ReadOnly,
            holds(&[LockdownPending]),
            DriveAccess::ReadOnly(LockdownPending),
        ),
        (
            "unpaid and held by the operator: the strictest",
            AccountState::ReadOnly,
            holds(&[Unpaid, Operator]),
            DriveAccess::ReadOnly(Operator),
        ),
        (
            "unpaid and a pending lockdown: the strictest",
            AccountState::ReadOnly,
            holds(&[Unpaid, LockdownPending]),
            DriveAccess::ReadOnly(LockdownPending),
        ),
        (
            "read-only with no hold on record",
            AccountState::ReadOnly,
            holds(&[]),
            DriveAccess::ReadOnly(Unknown),
        ),
        (
            "deleting",
            AccountState::Deleting,
            holds(&[]),
            DriveAccess::ReadOnly(Unknown),
        ),
        (
            "deleting and unpaid",
            AccountState::Deleting,
            holds(&[Unpaid]),
            DriveAccess::ReadOnly(Unpaid),
        ),
        (
            "writable with a hold on record: the hold wins",
            AccountState::Writable,
            holds(&[Operator]),
            DriveAccess::ReadOnly(Operator),
        ),
    ];
    for (what, state, held, access) in cases {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| {
            row.state = state;
            row.holds = held;
        });
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            NOW,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        let grant = grant_of(&applied);
        assert_eq!(grant.access, access, "{what}");
        assert_eq!(grant.facts.expires_at, stamp(NOW + 12 * 3_600), "{what}");
        assert_eq!(
            applied.changes.len(),
            1,
            "{what}: the token is spent as usual"
        );
    }
    for (what, state, held) in [
        ("locked", AccountState::Locked, holds(&[])),
        ("archived", AccountState::Archived, holds(&[])),
        (
            "a hold that locks the bucket",
            AccountState::ReadOnly,
            holds(&[ReadOnlyWhy::Archived]),
        ),
    ] {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| {
            row.state = state;
            row.holds = held;
        });
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            NOW,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        assert!(changes_nothing(&applied), "{what}");
        assert_eq!(
            refusal_of(&applied),
            RefreshRefusal::AccountLocked,
            "{what}"
        );
    }
}

/// S9B-11 `a_banned_account_reads_until_its_grace_ends` (old `ban_tests`): within the grace the
/// credential reads only (`Banned`, not `ReadOnly(Operator)`) and ends with the first of its
/// lifetime, an hour and the grace; once the grace is over the refresh is refused `AccountBanned`
/// and nothing is spent.
#[test]
fn s9b_11_a_banned_account_reads_until_its_grace_ends() {
    let end = day(2).start().as_secs();
    // (now, policy ttl, expires)
    let cases = [
        (at(1, 3_600), Span::hours(12), at(1, 3_600) + 3_600), // the hour
        (at(1, 3_600), Span::minutes(30), at(1, 3_600) + 1_800), // the policy's own, shorter
        (at(1, 86_400 - 600), Span::hours(12), end),           // ten minutes of grace left
        (at(1, 86_400 - 1), Span::hours(12), end),             // the last second
    ];
    for (now, ttl, expires) in cases {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| {
            row.ban_until = Some(day(2));
            row.policy.core.credential_ttl = ttl;
        });
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            now,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        let grant = grant_of(&applied);
        assert_eq!(grant.access, DriveAccess::Banned, "now {now}");
        assert_eq!(
            grant.facts.expires_at,
            stamp(expires),
            "now {now}, ttl {ttl:?}"
        );
        assert!(
            grant.facts.expires_at.as_secs() <= end,
            "never past the grace"
        );
        assert_eq!(applied.changes.len(), 1, "the token is spent as usual");
    }
    // a read-only account within a ban's grace reads only, too
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| {
        row.ban_until = Some(day(2));
        row.state = AccountState::ReadOnly;
        row.holds = holds(&[ReadOnlyWhy::Operator]);
    });
    let new = next_token(&mut fx);
    let applied = run(
        &fx.reg,
        &fx,
        at(1, 100),
        &token_cmd(&fx, fx.family, fx.token.hash, &new),
    );
    assert_eq!(grant_of(&applied).access, DriveAccess::Banned);

    // the grace is over: at its first second and after
    for now in [end, end + 1, end + 5 * DAY] {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| row.ban_until = Some(day(2)));
        let new = next_token(&mut fx);
        let applied = run(
            &fx.reg,
            &fx,
            now,
            &token_cmd(&fx, fx.family, fx.token.hash, &new),
        );
        assert_eq!(
            refusal_of(&applied),
            RefreshRefusal::AccountBanned { until: day(2) },
            "now {now}"
        );
        assert!(changes_nothing(&applied));
    }
}

/// S9B-12 `client_too_old`: a client below the account's minimum is refused with the minimum, nothing
/// spent; an account with no minimum accepts any.
#[test]
fn s9b_12_client_too_old() {
    let min = ClientVersion::new(2, 0, 0);
    for (client, refused) in [
        (ClientVersion::new(1, 9, 9), true),
        (ClientVersion::new(1, 65_535, 65_535), true),
        (ClientVersion::new(0, 0, 0), true),
        (ClientVersion::new(2, 0, 0), false),
        (ClientVersion::new(2, 0, 1), false),
        (ClientVersion::new(3, 0, 0), false),
    ] {
        let mut fx = Fixture::personal();
        edit_account(&mut fx, |row| row.min_client = Some(min));
        let new = next_token(&mut fx);
        let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        cmd.client = client;
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        if refused {
            assert_eq!(
                refusal_of(&applied),
                RefreshRefusal::ClientTooOld { min },
                "{client}"
            );
            assert!(changes_nothing(&applied));
        } else {
            assert!(
                matches!(applied.reply, RefreshOutcome::Granted(_)),
                "{client}"
            );
        }
    }
    // no minimum: any version
    let mut fx = Fixture::personal();
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.client = ClientVersion::new(0, 0, 1);
    assert!(matches!(
        run(&fx.reg, &fx, NOW, &cmd).reply,
        RefreshOutcome::Granted(_)
    ));
}

fn sso_at(now: u64, ago: u64) -> Option<SsoFacts> {
    Some(SsoFacts {
        provider: super::support::text("acme"),
        auth_time: stamp(now - ago),
    })
}

/// S9B-13 `sso_rule` (section 5.11 "With `sso_required`, a refresh needs one younger than
/// `sso_max_age_s`"): none is `SsoRequired`, an older one `SsoStale` (an attestation from the future
/// too), one within the age is granted and its facts are the credential's; an account that does not
/// require it ignores the attestation; with no maximum age any attestation will do.
#[test]
fn s9b_13_sso_rule() {
    let max = Span::hours(8);
    let required = |fx: &mut Fixture, max_age: Option<Span>| {
        edit_account(fx, |row| {
            row.policy.core.sso_required = true;
            row.policy.core.sso_max_age = max_age;
        });
    };
    // (how long ago the person signed in, refused with)
    for (ago, refused) in [
        (0, None),
        (3_600, None),
        (8 * 3_600, None), // exactly the maximum age: not older
        (8 * 3_600 + 1, Some(RefreshRefusal::SsoStale)),
        (30 * DAY, Some(RefreshRefusal::SsoStale)),
    ] {
        let mut fx = Fixture::personal();
        required(&mut fx, Some(max));
        let new = next_token(&mut fx);
        let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
        cmd.sso = sso_at(NOW, ago);
        let applied = run(&fx.reg, &fx, NOW, &cmd);
        match refused {
            None => {
                let grant = grant_of(&applied);
                assert_eq!(
                    grant.facts.sso, cmd.sso,
                    "the attestation's facts are the credential's"
                );
            }
            Some(refusal) => {
                assert_eq!(refusal_of(&applied), refusal, "signed in {ago} s ago");
                assert!(changes_nothing(&applied));
            }
        }
    }
    // none at all
    let mut fx = Fixture::personal();
    required(&mut fx, Some(max));
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::SsoRequired
    );
    // an attestation from the future is stale
    let mut cmd = cmd;
    cmd.sso = Some(SsoFacts {
        provider: super::support::text("acme"),
        auth_time: stamp(NOW + 10),
    });
    assert_eq!(
        refusal_of(&run(&fx.reg, &fx, NOW, &cmd)),
        RefreshRefusal::SsoStale
    );
    // no maximum age: any attestation, however old
    let mut fx = Fixture::personal();
    required(&mut fx, None);
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.sso = sso_at(NOW, 400 * DAY);
    assert_eq!(grant_of(&run(&fx.reg, &fx, NOW, &cmd)).facts.sso, cmd.sso);
    // not required: the attestation is ignored (neither checked nor copied)
    let mut fx = Fixture::personal();
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.sso = sso_at(NOW, 400 * DAY);
    assert_eq!(grant_of(&run(&fx.reg, &fx, NOW, &cmd)).facts.sso, None);
}

// ---- S9B-18 ------------------------------------------------------------------------------------------

/// S9B-18 `two_identical_refreshes_in_one_batch`: two refreshes with the same token in one batch are
/// both granted (the second is a lost-answer retry of the first), and the first answer's token is
/// then spent. THE RULE IT PINS: the client keeps ONE refresh in flight per family (azlin-session's
/// `SpendOnce`), because two answers cannot both hold the family's token.
#[test]
fn s9b_18_two_identical_refreshes_in_one_batch() {
    let mut fx = Fixture::personal();
    let t1 = fx.token.hash;
    let (t2, t3, t4) = (
        next_token(&mut fx),
        next_token(&mut fx),
        next_token(&mut fx),
    );
    let base = fx.reg.clone();
    let mut batch = Overlay::new(&base);
    let first =
        apply_refresh(&batch, &fx.ctx(7, NOW), &token_cmd(&fx, fx.family, t1, &t2)).unwrap();
    assert_eq!(grant_of(&first).generation, Some(Generation::new(1)));
    batch.push(&first.changes);
    let second_cmd = token_cmd_of(&fx, fx.device, fx.family, t1, t3.hash, 2);
    let second = apply_refresh(&batch, &fx.ctx(8, NOW), &second_cmd).unwrap();
    assert_eq!(
        grant_of(&second).generation,
        Some(Generation::new(2)),
        "the retry of a lost answer"
    );
    batch.push(&second.changes);
    let row = batch.family(&fx.family).unwrap().unwrap();
    assert_eq!(row.current, t3.hash);
    assert_eq!(row.used.as_slice(), [t2.hash, t1]);
    // the first answer's token is spent now
    let third = apply_refresh(
        &batch,
        &fx.ctx(9, NOW),
        &token_cmd(&fx, fx.family, t2.hash, &t4),
    )
    .unwrap();
    assert_eq!(refusal_of(&third), RefreshRefusal::TokenReuse);
    // the base was never touched by the batch's dry run
    assert_eq!(base.family(&fx.family).unwrap().unwrap().current, t1);
}

// ---- S9B-21 to S9B-25 --------------------------------------------------------------------------------

/// S9B-21 `apply_is_deterministic_and_pure`: the same registry, entry and command give the same
/// `Applied` on two copies, the same registry digest after the commit, and applying changes nothing in
/// the registry it reads.
#[test]
fn s9b_21_apply_is_deterministic_and_pure() {
    for scenario in scenarios() {
        let before = registry_digest(&scenario.fx.reg).unwrap();
        let left_view = scenario.fx.reg.clone();
        let right_view = scenario.fx.reg.clone();
        let left = run(&left_view, &scenario.fx, scenario.unix, &scenario.cmd);
        let right = run(&right_view, &scenario.fx, scenario.unix, &scenario.cmd);
        assert_eq!(left, right, "{}", scenario.name);
        assert_eq!(
            registry_digest(&scenario.fx.reg).unwrap(),
            before,
            "{}: the apply wrote",
            scenario.name
        );
        let mut left_reg = left_view;
        let mut right_reg = right_view;
        left_reg.commit(&left.changes).unwrap();
        right_reg.commit(&right.changes).unwrap();
        assert_eq!(
            registry_digest(&left_reg).unwrap(),
            registry_digest(&right_reg).unwrap(),
            "{}",
            scenario.name
        );
        // a refusal that spent nothing leaves the digest where it was
        if left.changes.is_empty() {
            assert_eq!(
                registry_digest(&left_reg).unwrap(),
                before,
                "{}",
                scenario.name
            );
        } else {
            assert_ne!(
                registry_digest(&left_reg).unwrap(),
                before,
                "{}",
                scenario.name
            );
        }
    }
}

/// S9B-22 `a_store_failure_is_an_error_not_a_refusal` (QUALITY rule 4) [M]: `FaultyRead` fails each
/// read of `apply_refresh` in turn, on every path of the apply: the result is
/// `Err(ApplyError::Store(..))` every time, never a refusal, never a grant, never a change; and with
/// no failing read the answer is the baseline.
#[test]
fn s9b_22_a_store_failure_is_an_error_not_a_refusal() {
    for scenario in scenarios() {
        let ctx = scenario.fx.ctx(7, scenario.unix);
        let counting = CountingRead::new(&scenario.fx.reg);
        let baseline = apply_refresh(&counting, &ctx, &scenario.cmd).unwrap();
        let reads = counting.total();
        assert!(reads >= 1, "{}: the apply read nothing", scenario.name);
        for nth in 1..=reads {
            let faulty = FaultyRead::new(&scenario.fx.reg, nth);
            assert_eq!(
                apply_refresh(&faulty, &ctx, &scenario.cmd),
                Err(ApplyError::Store(StoreError::Unavailable)),
                "{}: read {nth} of {reads}",
                scenario.name
            );
        }
        let faulty = FaultyRead::new(&scenario.fx.reg, reads + 1);
        assert_eq!(
            apply_refresh(&faulty, &ctx, &scenario.cmd).unwrap(),
            baseline,
            "{}",
            scenario.name
        );
    }
}

/// S9B-23 `credential_nonces_are_the_commands`: the grant's nonce is the command's; two refreshes with
/// the same nonce are both applied (a duplicate is a proposer's bug: the apply does not hide it), and
/// the nonce is what a revocation names.
#[test]
fn s9b_23_credential_nonces_are_the_commands() {
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        if let RefreshOutcome::Granted(grant) = &applied.reply {
            assert_eq!(grant.facts.nonce, scenario.cmd.nonce, "{}", scenario.name);
        }
    }
    let mut fx = Fixture::personal();
    let t1 = fx.token.hash;
    let (t2, t3) = (next_token(&mut fx), next_token(&mut fx));
    let one = run(
        &fx.reg,
        &fx,
        NOW,
        &token_cmd_of(&fx, fx.device, fx.family, t1, t2.hash, 9),
    );
    commit(&mut fx, &one);
    let two = run(
        &fx.reg,
        &fx,
        NOW + 1,
        &token_cmd_of(&fx, fx.device, fx.family, t2.hash, t3.hash, 9),
    );
    assert_eq!(
        grant_of(&one).facts.nonce,
        grant_of(&two).facts.nonce,
        "both applied, with the same nonce"
    );
    // the nonce of a grant is the subject of a revocation row
    let revoked = RevocationRow {
        subject: RevocationSubject::CredentialNonce(grant_of(&two).facts.nonce),
        at: day(2),
        reason: RevokeReason::Operator,
        prune_after: Some(day(3)),
    };
    fx.reg.seed(&[Change::PutRevocation(revoked.clone())]);
    assert_eq!(
        fx.reg
            .revocation(&RevocationSubject::CredentialNonce(nonce(9)))
            .unwrap(),
        Some(revoked)
    );
}

/// S9B-24 `events`: a reuse emits `Revoked` (to the admins and the member's devices, resolved against
/// the registry); a successful refresh emits no event; a line of the log is written only for a reuse
/// and a re-anchor (not a refresh log: section 5.15).
#[test]
fn s9b_24_events() {
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        let lines: Vec<&LogLine> = applied
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::AppendLog(line) => Some(line),
                _ => None,
            })
            .collect();
        match scenario.name {
            "token_reuse" => {
                assert_eq!(applied.events.len(), 1, "{}", scenario.name);
                assert_eq!(applied.events[0].kind, EventKind::Revoked);
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].action, LogAction::TokenReuse);
            }
            "key_continue" | "key_new_family" => {
                assert!(applied.events.is_empty(), "{}", scenario.name);
                assert_eq!(lines.len(), 1, "{}", scenario.name);
                assert_eq!(lines[0].action, LogAction::TokenReanchored);
            }
            other => {
                assert!(
                    applied.events.is_empty(),
                    "{other}: a refresh emits no event"
                );
                assert!(lines.is_empty(), "{other}: a refresh writes no log line");
                assert!(applied.effects.is_empty(), "{other}");
            }
        }
    }
}

/// S9B-24: the audience of the reuse's event is the admins' and the member's active devices, each
/// once, and nothing else.
#[test]
fn s9b_24_the_audience_of_a_reuse() {
    let mut fx = Fixture::business(2, 2);
    // an ordinary member's device with a family: the family that leaks
    let member = fx.members[0];
    let account = fx.account;
    let member_device = fx.add_device(account, member, DeviceState::Active);
    let (member_family, member_token) = fx.add_family(member_device).unwrap();
    let (t2, t3) = (next_token(&mut fx), next_token(&mut fx));
    let cmd = token_cmd_of(
        &fx,
        member_device,
        member_family,
        member_token.hash,
        t2.hash,
        1,
    );
    let first = run(&fx.reg, &fx, NOW, &cmd);
    commit(&mut fx, &first);
    let second = token_cmd_of(&fx, member_device, member_family, t2.hash, t3.hash, 2);
    let second = run(&fx.reg, &fx, NOW + 1, &second);
    commit(&mut fx, &second);
    let reuse = run(&fx.reg, &fx, NOW + 2, &cmd);
    assert_eq!(refusal_of(&reuse), RefreshRefusal::TokenReuse);
    let event = &reuse.events[0];
    assert_eq!(event.audience, Audience::AdminsAndMemberDevices(member));
    let devices = audience_devices(&fx.reg, &fx.account, &event.audience).unwrap();
    let mut expected: Vec<_> = Vec::new();
    for admin in std::iter::once(fx.owner).chain(fx.admins.clone()) {
        for row in fx.reg.devices_of_member(&fx.account, &admin).unwrap() {
            expected.push(row.device);
        }
    }
    for row in fx.reg.devices_of_member(&fx.account, &member).unwrap() {
        expected.push(row.device);
    }
    expected.sort();
    expected.dedup();
    assert_eq!(devices, expected);
    assert!(
        devices.contains(&member_device),
        "the device whose family leaked learns it"
    );
    // the other member's device is not told
    let other = fx.members[1];
    for row in fx.reg.devices_of_member(&fx.account, &other).unwrap() {
        assert!(!devices.contains(&row.device));
    }
}

/// S9B-25 `no_time_column_is_exact` (R3): every time a refresh writes is a day start, read from the
/// produced changes of every scenario and against the column list: the tables a refresh writes have
/// day-start columns only.
#[test]
fn s9b_25_no_time_column_is_exact() {
    for table in ["reg_family", "reg_revocation", "reg_account_log"] {
        let times: Vec<_> = REGISTRY_COLUMNS
            .iter()
            .filter(|column| column.table == table && column.holds == ColumnKind::Time)
            .collect();
        assert!(!times.is_empty(), "{table} has time columns");
        for column in times {
            assert_eq!(column.time, TimeKind::DayStart, "{table}.{}", column.name);
        }
    }
    let is_day = |day: DayStart| day.start().as_secs().is_multiple_of(DAY);
    let mut written = 0;
    for scenario in scenarios() {
        let applied = run(&scenario.fx.reg, &scenario.fx, scenario.unix, &scenario.cmd);
        for change in &applied.changes {
            written += 1;
            match change {
                Change::PutFamily(row) => {
                    assert!(
                        is_day(row.created_at) && is_day(row.rotated_at) && is_day(row.last_used)
                    );
                    assert!(row.revoked_at.is_none_or(is_day));
                }
                Change::PutRevocation(row) => {
                    assert!(is_day(row.at) && row.prune_after.is_none_or(is_day));
                }
                Change::AppendLog(line) => assert!(is_day(line.at)),
                other => panic!("{}: a refresh writes no {other:?}", scenario.name),
            }
        }
    }
    assert!(written >= 8, "{written} changes were checked");
    // and the exact time of the entry is in no row: the day of the entry is, never its second
    assert_ne!(SCENARIO_NOW % DAY, 0);
    assert_eq!(day_of(SCENARIO_NOW), day(2));
    assert_eq!(TODAY % DAY, 0);
}

// ---- a model of the family ---------------------------------------------------------------------------

/// What the model says a presented token comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    Granted,
    Unauthorized,
    Revoked,
    Reuse,
}

/// The family as the rules of the brief say it, written again here without `family::classify`: the
/// current hash, the spent hashes (oldest first, at most 20) and whether the family is revoked.
struct Model {
    current: TokenHash,
    used: Vec<TokenHash>,
    revoked: bool,
}

impl Model {
    fn trim(&mut self) {
        while self.used.len() > 20 {
            self.used.remove(0);
        }
    }

    /// The token `presented` asks for `new`: what the answer is, and the family afterwards.
    fn present(&mut self, presented: TokenHash, new: TokenHash) -> Expect {
        if self.revoked {
            return Expect::Revoked;
        }
        if presented == self.current {
            self.used.push(self.current);
            self.current = new;
            self.trim();
            return Expect::Granted;
        }
        if self.used.last() == Some(&presented) {
            // a lost answer asked again: the lost token is spent, the caller's stays the newest
            let newest = self.used.pop();
            self.used.push(self.current);
            self.used.extend(newest);
            self.current = new;
            self.trim();
            return Expect::Granted;
        }
        if self.used.contains(&presented) {
            self.revoked = true;
            return Expect::Reuse;
        }
        Expect::Unauthorized
    }
}

/// S9B-03 (the property): random sessions of tokens (the current one, a lost answer asked again, any
/// earlier token, a stranger's) and of the device key never disagree with the model of the family,
/// and the registry's row is the model's after every entry. Seeded: a failing seed replays.
#[test]
fn s9b_03_random_sessions_match_a_model_of_the_family() {
    let mut checked = 0;
    for seed in 0..250u64 {
        let mut rng = SeededRng::new(0x9b00 + seed);
        let mut fx = Fixture::personal();
        let key = key_of(0x40);
        let device = fx.device;
        give_device_key(&mut fx, device, &key);
        let mut family = fx.family;
        let mut model = Model {
            current: fx.token.hash,
            used: Vec::new(),
            revoked: false,
        };
        let mut issued: Vec<TokenHash> = vec![fx.token.hash];
        // the first entry spends the first token, so that the family is held (no join deadline)
        let mut days = 0u64;
        for step in 0..40u64 {
            if step > 0 && days < 6 {
                days += rng.below(2);
            }
            let unix = at(days, 3_600 + step);
            let new = next_token(&mut fx);
            let choice = if step == 0 { 0 } else { rng.below(8) };
            let (applied, expect) = match choice {
                6 => {
                    let drawn = next_family(&mut fx);
                    let proof = super::support::device_proof(&fx, device, &key, step as u8);
                    let cmd = key_cmd(&fx, device, proof, &new, drawn);
                    let applied = run(&fx.reg, &fx, unix, &cmd);
                    if model.revoked {
                        family = drawn;
                        model = Model {
                            current: new.hash,
                            used: Vec::new(),
                            revoked: false,
                        };
                    } else {
                        model.used.push(model.current);
                        model.current = new.hash;
                        model.trim();
                    }
                    (applied, Expect::Granted)
                }
                _ => {
                    let presented = match choice {
                        0..=2 => model.current,
                        3 => model.used.last().copied().unwrap_or(model.current),
                        4 | 5 => issued[rng.below(issued.len() as u64) as usize],
                        _ => next_token(&mut fx).hash,
                    };
                    let cmd = token_cmd(&fx, family, presented, &new);
                    let applied = run(&fx.reg, &fx, unix, &cmd);
                    let expect = model.present(presented, new.hash);
                    (applied, expect)
                }
            };
            match (expect, &applied.reply) {
                (Expect::Granted, RefreshOutcome::Granted(grant)) => {
                    assert_eq!(grant.facts.family, Some(family), "seed {seed} step {step}");
                    issued.push(new.hash);
                }
                (Expect::Unauthorized, RefreshOutcome::Refused(RefreshRefusal::Unauthorized)) => {
                    assert!(changes_nothing(&applied), "seed {seed} step {step}");
                }
                (Expect::Revoked, RefreshOutcome::Refused(RefreshRefusal::CredentialsRevoked)) => {
                    assert!(changes_nothing(&applied), "seed {seed} step {step}");
                }
                (Expect::Reuse, RefreshOutcome::Refused(RefreshRefusal::TokenReuse)) => {
                    assert!(!applied.changes.is_empty(), "seed {seed} step {step}");
                }
                (expect, reply) => panic!(
                    "seed {seed} step {step}: the model says {expect:?}, the apply {reply:?}"
                ),
            }
            commit(&mut fx, &applied);
            let row = super::support::family_row(&fx, family);
            assert_eq!(row.current, model.current, "seed {seed} step {step}");
            assert_eq!(
                row.used.as_slice(),
                model.used.as_slice(),
                "seed {seed} step {step}"
            );
            assert_eq!(
                row.revoked_at.is_some(),
                model.revoked,
                "seed {seed} step {step}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 250 * 40);
}

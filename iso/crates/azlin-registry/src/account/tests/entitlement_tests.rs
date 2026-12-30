//! S9D-01 to S9D-05, S9D-07, S9D-17 and S9D-18: the entitlement path.

use azlin_cluster_map::map::FreeAccount;
use azlin_contract::ReadOnlyWhy;
use azlin_creds::SeedSigner;
use azlin_keys::Span;
use azlin_regbase::{
    AccountKind, AnchorSet, ClientVersion, DayStart, EntitlementState, Features, KeyWindow,
    LogIndex, MetaGroupId, PolicyEpoch, RegionId, RegionSet, SealedBlob, SignedBytes, SmallText,
};
use azlin_seams::ByteCount;

use super::support::{
    account_id, at, ctx_at, day, done, facts, holds_of, op_facts, paper_of, policy_of, row_of,
    signed, FakeDefaults, FnVerifier, Paper, World,
};
use crate::account::entitlement::open_free;
use crate::account::{
    apply_entitlement, AccountOutcome, AccountRefusal, AccountWrite, DeleteFacts, Detail,
    EntitlementError, EntitlementPut, OperatorAction,
};
use crate::apply::{ApplyCtx, Sure};
use crate::columns::REGISTRY_COLUMNS;
use crate::digest::{account_digest, registry_digest};
use crate::rows::{AccountDoor, AccountRow, AccountState, Holds, LogAction, LogLine};
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::testkit::{filler_seal_key, filler_signer, from_map, signing_key};

fn small(word: &str) -> SmallText {
    SmallText::new(word).unwrap()
}

/// S9D-01 `a_valid_entitlement_creates_and_updates_the_account`: the first put makes the account
/// (state writable, the group of the entry, the defaults of its kind, epoch 0, the facts, the signed
/// bytes verbatim); a later put with a higher version updates exactly the plan facts.
#[test]
fn s9d_01_a_valid_entitlement_creates_and_updates_the_account() {
    let account = account_id(1);
    let mut world = World::new();
    let mut first = facts(account, 1);
    first.kind = AccountKind::Team;
    first.seats = 5;
    first.quota = ByteCount::gib(100);
    first.retention = Span::days(60);
    first.features = Features::new(vec![small("team"), small("audit")]).unwrap();
    first.regions_allowed = RegionSet::new(vec![RegionId::new(2), RegionId::new(1)]).unwrap();
    first.period_until = Some(day(100));

    let signed_first = world.ver.teach("v1", first.clone());
    let ctx = ApplyCtx::new(
        MetaGroupId::new(7),
        LogIndex::new(1),
        at(0, 0),
        Sure::Agreed,
    );
    let cmd = EntitlementPut {
        account,
        signed: signed_first.clone(),
    };
    let applied = apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap();
    assert_eq!(
        applied.reply,
        done(
            account,
            AccountWrite::Created,
            AccountState::Writable,
            Holds::empty()
        )
    );
    world.reg.commit(&applied.changes).unwrap();
    let expected = AccountRow {
        account,
        kind: AccountKind::Team,
        meta_group: MetaGroupId::new(7),
        region: None,
        state: AccountState::Writable,
        holds: Holds::empty(),
        ban_until: None,
        links_disabled: false,
        door: AccountDoor::Open,
        opaque_setup: None,
        entitlement: Some(signed_first),
        entitlement_version: 1,
        period_until: Some(day(100)),
        quota: ByteCount::gib(100),
        held: None,
        seats: 5,
        retention: Span::days(60),
        regions_allowed: first.regions_allowed.clone(),
        features: first.features.clone(),
        operator_seq: 0,
        step_due: Some(day(114)),
        policy: policy_of(AccountKind::Team),
        policy_epoch: PolicyEpoch::ZERO,
        genesis_hash: None,
        audit_pub: None,
        escrow_pub: None,
        min_client: None,
    };
    assert_eq!(world.account(&account), expected);

    // a later put with a higher version updates exactly the plan facts
    let mut second = facts(account, 2);
    second.kind = AccountKind::Team;
    second.seats = 8;
    second.quota = ByteCount::gib(250);
    second.retention = Span::days(90);
    second.features = Features::new(vec![small("team"), small("sso")]).unwrap();
    second.regions_allowed = RegionSet::new(vec![RegionId::new(3)]).unwrap();
    second.period_until = Some(day(130));
    assert_eq!(
        world.put("v2", second.clone(), at(10, 0)),
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    let mut expected = expected;
    expected.entitlement = Some(signed("v2"));
    expected.entitlement_version = 2;
    expected.seats = 8;
    expected.quota = ByteCount::gib(250);
    expected.retention = Span::days(90);
    expected.features = second.features.clone();
    expected.regions_allowed = second.regions_allowed.clone();
    expected.period_until = Some(day(130));
    expected.step_due = Some(day(144));
    assert_eq!(world.account(&account), expected);
}

/// The verifier is given the group's replicated anchors and the leader's stamp of the put, once per
/// put, and nothing else decides what it sees.
#[test]
fn s9d_01_the_verifier_gets_the_groups_anchors_and_the_leaders_stamp() {
    let account = account_id(1);
    let mut world = World::new();
    let anchors = AnchorSet {
        from: from_map(42),
        ..AnchorSet::default()
    };
    world.reg.seed(&[Change::PutAnchors(anchors.clone())]);
    world.put("v1", facts(account, 1), at(5, 77));
    world.put("v2", facts(account, 2), at(6, 88));
    let calls = world.ver.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0], (anchors.clone(), at(5, 77)));
    assert_eq!(calls[1], (anchors, at(6, 88)));
}

/// An account that exists with no entitlement yet (another unit made it) takes its first one, also at
/// version 0.
#[test]
fn s9d_01_an_account_with_no_entitlement_takes_its_first() {
    let account = account_id(1);
    let mut world = World::with_account(&row_of(account, AccountKind::Personal));
    let outcome = world.put("v0", facts(account, 0), at(0, 0));
    assert_eq!(
        outcome,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    let row = world.account(&account);
    assert_eq!(row.entitlement, Some(signed("v0")));
    assert_eq!(row.entitlement_version, 0);
    assert_eq!(row.period_until, Some(day(100)));
}

/// S9D-02 `a_bad_entitlement_changes_nothing` [M]: every verifier error is `forbidden`, with no change;
/// facts for another account are `wrong_account`; a day more than one day ahead is
/// `issued_in_the_future` (tomorrow is fine).
#[test]
fn s9d_02_a_bad_entitlement_changes_nothing() {
    let account = account_id(1);
    let mut world = World::with_account(&row_of(account, AccountKind::Personal));
    world.put("v1", facts(account, 1), at(0, 0));
    let before = registry_digest(&world.reg).unwrap();
    let applied_with = |world: &mut World, signed, now| {
        let ctx = ctx_at(99, now);
        let cmd = EntitlementPut { account, signed };
        apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap()
    };
    for error in [
        EntitlementError::BadSignature,
        EntitlementError::UnknownKey,
        EntitlementError::KeyWindow,
        EntitlementError::Malformed,
    ] {
        let signed = world.ver.refuse(&format!("bad {error:?}"), error);
        let applied = applied_with(&mut world, signed, at(1, 0));
        assert_eq!(
            applied.reply,
            AccountOutcome::Refused(AccountRefusal::BadEntitlement),
            "{error:?}"
        );
        assert!(
            applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty()
        );
    }
    // a revoked key is its own refusal, an alarm, and changes nothing
    let signed_revoked = world.ver.refuse("revoked", EntitlementError::KeyRevoked);
    let revoked = applied_with(&mut world, signed_revoked, at(1, 0));
    assert_eq!(
        revoked.reply,
        AccountOutcome::Refused(AccountRefusal::KeyRevoked)
    );
    assert!(revoked.changes.is_empty() && revoked.events.is_empty() && revoked.effects.is_empty());
    // bytes the verifier does not know are no entitlement either
    let unknown = applied_with(&mut world, signed("never taught"), at(1, 0));
    assert_eq!(
        unknown.reply,
        AccountOutcome::Refused(AccountRefusal::BadEntitlement)
    );
    // facts that name another account
    let signed_other = world.ver.teach("other", facts(account_id(2), 2));
    let wrong = applied_with(&mut world, signed_other, at(1, 0));
    assert_eq!(
        wrong.reply,
        AccountOutcome::Refused(AccountRefusal::WrongAccount)
    );
    assert!(wrong.changes.is_empty());
    // the verifier's own `not yet issued` is the same refusal as the registry's check
    let signed_late = world.ver.refuse("late", EntitlementError::NotYetIssued);
    let late = applied_with(&mut world, signed_late, at(1, 0));
    assert_eq!(
        late.reply,
        AccountOutcome::Refused(AccountRefusal::IssuedInTheFuture)
    );
    // the day: today is day 10; tomorrow is accepted, the day after is not
    let mut tomorrow = facts(account, 5);
    tomorrow.issued_at = day(11);
    let signed_tomorrow = world.ver.teach("tomorrow", tomorrow);
    let mut after = facts(account, 6);
    after.issued_at = day(12);
    let signed_after = world.ver.teach("after", after);
    let refused = applied_with(&mut world, signed_after, at(10, 3_600));
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::IssuedInTheFuture)
    );
    assert!(refused.changes.is_empty());
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
    let accepted = applied_with(&mut world, signed_tomorrow, at(10, 3_600));
    assert!(matches!(accepted.reply, AccountOutcome::Done(_)));
    assert!(!accepted.changes.is_empty());
}

/// A bad entitlement does not make an account either.
#[test]
fn s9d_02_a_bad_entitlement_makes_no_account() {
    let account = account_id(1);
    let world = World::new();
    let before = registry_digest(&world.reg).unwrap();
    let signed = world.ver.refuse("bad", EntitlementError::BadSignature);
    let ctx = ctx_at(1, at(0, 0));
    let cmd = EntitlementPut { account, signed };
    let applied = apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap();
    assert_eq!(
        applied.reply,
        AccountOutcome::Refused(AccountRefusal::BadEntitlement)
    );
    assert!(applied.changes.is_empty());
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
}

/// The registry keeps no verdict: an exact repeat of bytes that verified before is verified again,
/// and a key revoked meanwhile makes it a refusal, not a repeat.
#[test]
fn s9d_02_a_repeat_is_verified_again_after_a_revocation() {
    let account = account_id(1);
    let mut world = World::new();
    let entitlement = facts(account, 1);
    let verifier = FnVerifier(
        move |signed: &azlin_regbase::SignedBytes,
              _: &AnchorSet,
              now: azlin_regbase::LeaderTime| {
            if signed.as_bytes() != b"v1" {
                Err(EntitlementError::Malformed)
            } else if now < at(10, 0) {
                Ok(entitlement.clone())
            } else {
                Err(EntitlementError::KeyRevoked)
            }
        },
    );
    let cmd = EntitlementPut {
        account,
        signed: signed("v1"),
    };
    let first = apply_entitlement(
        &world.reg,
        &verifier,
        &FakeDefaults,
        &ctx_at(1, at(1, 0)),
        &cmd,
    )
    .unwrap();
    assert!(matches!(first.reply, AccountOutcome::Done(_)));
    world.reg.commit(&first.changes).unwrap();
    // the same bytes again, before the revocation: a repeat that changes nothing
    let repeat = apply_entitlement(
        &world.reg,
        &verifier,
        &FakeDefaults,
        &ctx_at(2, at(2, 0)),
        &cmd,
    )
    .unwrap();
    assert_eq!(
        repeat.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert!(repeat.changes.is_empty());
    // after the revocation the same bytes are refused
    let refused = apply_entitlement(
        &world.reg,
        &verifier,
        &FakeDefaults,
        &ctx_at(3, at(11, 0)),
        &cmd,
    )
    .unwrap();
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::KeyRevoked)
    );
    assert!(refused.changes.is_empty());
}

/// Coordinator note 0C, X-D-11: the registry hands the verifier the group's REPLICATED anchors with the
/// `revoked_from` they carry. A verifier that applies azlin-creds' rule (an entitlement issued at or
/// after the `revoked_from` of its key is refused) accepts what the key signed before the revocation
/// and refuses what it signed after it, and the refusal is the alarm word.
#[test]
fn s9d_02_a_revoked_key_reaches_the_verifier_through_the_anchors() {
    let account = account_id(1);
    let public = filler_signer(0x61);
    let key = public.id();
    let mut world = World::new();
    let anchors = AnchorSet {
        payments: vec![KeyWindow {
            public,
            not_before: at(0, 0),
            not_after: None,
            revoked_from: Some(at(10, 0)),
        }],
        from: from_map(3),
        ..AnchorSet::default()
    };
    world.reg.seed(&[Change::PutAnchors(anchors)]);
    // the rule of azlin-creds' verify_entitlement, as a double over the anchors it is given
    let verifier = FnVerifier(
        move |signed: &azlin_regbase::SignedBytes,
              anchors: &AnchorSet,
              _now: azlin_regbase::LeaderTime| {
            let issued = match signed.as_bytes() {
                b"before" => 5,
                b"after" => 11,
                _ => return Err(EntitlementError::Malformed),
            };
            let mut f = facts(account, 1);
            f.issued_at = day(issued);
            let Some(window) = anchors.payments.iter().find(|w| w.id() == key) else {
                return Err(EntitlementError::UnknownKey);
            };
            match window.revoked_from {
                Some(from) if f.issued_at.start() >= from => Err(EntitlementError::KeyRevoked),
                _ => Ok(f),
            }
        },
    );
    let put = |tag: &str| {
        let cmd = EntitlementPut {
            account,
            signed: signed(tag),
        };
        apply_entitlement(
            &world.reg,
            &verifier,
            &FakeDefaults,
            &ctx_at(1, at(20, 0)),
            &cmd,
        )
        .unwrap()
    };
    // signed before the revocation: accepted (a retired key is not a revoked one)
    assert!(matches!(put("before").reply, AccountOutcome::Done(_)));
    // dated at or after it: refused with the alarm word, nothing changes
    let forged = put("after");
    assert_eq!(
        forged.reply,
        AccountOutcome::Refused(AccountRefusal::KeyRevoked)
    );
    assert!(forged.changes.is_empty());
}

/// S9D-03 `the_higher_version_wins` [M]: a lower version is `Stale` (with what the registry holds), the
/// same version and bytes is a repeat, the same version with other bytes is a conflict, a higher
/// version is applied.
#[test]
fn s9d_03_the_higher_version_wins() {
    let account = account_id(1);
    let mut world = World::new();
    let mut v5 = facts(account, 5);
    v5.seats = 5;
    world.put("v5", v5.clone(), at(0, 0));
    let held = world.account(&account);

    // lower: stale, with the version the registry holds, and no change
    let mut v4 = facts(account, 4);
    v4.seats = 4;
    let lower = world.put_applied("v4", v4, at(1, 0));
    assert_eq!(lower.reply, AccountOutcome::Stale { current: 5 });
    assert!(lower.changes.is_empty() && lower.events.is_empty());
    assert_eq!(world.account(&account), held);

    // equal and identical: a repeat, no change
    let repeat = world.put_signed(account, signed("v5"), at(1, 0));
    assert_eq!(
        repeat.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert!(repeat.changes.is_empty());

    // equal with other bytes: a conflict, no change
    let mut other = v5.clone();
    other.seats = 6;
    let conflict = world.put_applied("v5 other bytes", other, at(1, 0));
    assert_eq!(
        conflict.reply,
        AccountOutcome::Refused(AccountRefusal::EntitlementConflict)
    );
    assert!(conflict.changes.is_empty());
    assert_eq!(world.account(&account), held);

    // higher: applied
    let mut v6 = facts(account, 6);
    v6.seats = 6;
    let higher = world.put("v6", v6, at(1, 0));
    assert!(matches!(
        higher,
        AccountOutcome::Done(reply) if reply.write == AccountWrite::Updated
    ));
    let row = world.account(&account);
    assert_eq!(row.entitlement_version, 6);
    assert_eq!(row.seats, 6);
}

/// The payments service signs version 7 of Anna's plan, stops before it writes the paper down, and signs
/// version 7 again when it runs again. The random numbers in the second signature are others, so the bytes are
/// others too. She has the plan already, and there is no conflict in that.
#[test]
fn s9d_03_a_second_signature_over_the_same_claims_is_a_repeat() {
    let account = account_id(1);
    let mut world = World::new();
    let payments = SeedSigner::new(signing_key(0x51));
    let sign = |seats: u32, random: u64| {
        let mut paper = facts(account, 7);
        paper.seats = seats;
        (paper_of(&payments, &paper, random), paper)
    };
    let mut put = |(signed, paper): (SignedBytes, Paper)| {
        let signed = world.ver.teach_bytes(signed, paper);
        world.put_signed(account, signed, at(1, 0)).reply
    };
    let (first, second) = (sign(1, 1), sign(1, 2));
    assert_ne!(first.0, second.0, "two signatures");
    let write = |outcome: AccountOutcome| match outcome {
        AccountOutcome::Done(reply) => Some(reply.write),
        AccountOutcome::Stale { .. } | AccountOutcome::Refused(_) => None,
    };
    assert_eq!(write(put(first)), Some(AccountWrite::Created));
    assert_eq!(write(put(second)), Some(AccountWrite::Unchanged));
    // the same version with one seat more is another plan
    assert_eq!(
        put(sign(2, 3)),
        AccountOutcome::Refused(AccountRefusal::EntitlementConflict)
    );
}

/// S9D-03, property: 300 sets of 8 entitlements (versions 1 to 8, the kind never going down with the
/// version), each submitted once or twice in a random order: every order ends with the same row, the
/// row of the highest version.
#[test]
fn s9d_03_every_order_ends_with_the_highest_version() {
    let account = account_id(1);
    let mut rng = crate::testkit::SeededRng::new(0x9d03_0001);
    let entitlements: Vec<Paper> = (1..=8u64)
        .map(|version| {
            let mut f = facts(account, version);
            f.kind = AccountKind::ALL[usize::try_from((version - 1) / 2).unwrap()];
            f.seats = u32::try_from(version * 10).unwrap();
            f.quota = ByteCount::gib(u32::try_from(version).unwrap());
            f.period_until = Some(day(100 + version * 7));
            f
        })
        .collect();
    let mut highest = World::new();
    highest.put("v8", entitlements[7].clone(), at(0, 0));
    let expected = highest.account(&account);
    for set in 0..300 {
        let mut order: Vec<usize> = (0..8).collect();
        for _ in 0..rng.below(6) {
            order.push(usize::try_from(rng.below(8)).unwrap());
        }
        rng.shuffle(&mut order);
        let mut world = World::new();
        for index in order {
            world.put(
                &format!("v{}", index + 1),
                entitlements[index].clone(),
                at(0, 0),
            );
        }
        assert_eq!(world.account(&account), expected, "set {set}");
    }
}

/// S9D-04 `an_entitlement_owns_only_its_columns`: after a put, every column it does not own is as it
/// was; the log gets no line that carries money (every detail is a word of the closed list).
#[test]
fn s9d_04_an_entitlement_owns_only_its_columns() {
    let account = account_id(1);
    let mut row = row_of(account, AccountKind::Personal);
    row.policy = policy_of(AccountKind::Business);
    row.policy_epoch = PolicyEpoch::new(3);
    row.genesis_hash = Some(azlin_seams::Hash48::from_bytes([0x71; 48]));
    row.audit_pub = Some(filler_seal_key(0x72));
    row.escrow_pub = Some(filler_seal_key(0x73));
    row.opaque_setup = Some(SealedBlob::from_slice(&[9; 40]).unwrap());
    row.links_disabled = true;
    row.door = AccountDoor::Closed;
    row.ban_until = Some(day(500));
    row.min_client = Some(ClientVersion::new(1, 2, 3));
    row.operator_seq = 9;
    row.meta_group = MetaGroupId::new(4);
    row.region = Some(RegionId::new(2));
    row.entitlement = Some(signed("v1"));
    row.entitlement_version = 1;
    let mut world = World::with_account(&row);

    let mut update = facts(account, 2);
    update.seats = 12;
    update.quota = ByteCount::gib(500);
    update.retention = Span::days(365);
    update.features = Features::new(vec![small("lock")]).unwrap();
    update.regions_allowed = RegionSet::new(vec![RegionId::new(9)]).unwrap();
    update.period_until = Some(day(200));
    let applied = world.put_applied("v2", update.clone(), at(1, 0));
    assert!(matches!(applied.reply, AccountOutcome::Done(_)));

    let mut expected = row.clone();
    expected.entitlement = Some(signed("v2"));
    expected.entitlement_version = 2;
    expected.seats = 12;
    expected.quota = ByteCount::gib(500);
    expected.retention = Span::days(365);
    expected.features = update.features.clone();
    expected.regions_allowed = update.regions_allowed.clone();
    expected.period_until = Some(day(200));
    let expected = crate::account::settle(&expected, at(1, 0));
    let after = world.account(&account);
    assert_eq!(after, expected);
    for (name, same) in [
        ("policy", after.policy == row.policy),
        ("policy_epoch", after.policy_epoch == row.policy_epoch),
        ("genesis_hash", after.genesis_hash == row.genesis_hash),
        ("audit_pub", after.audit_pub == row.audit_pub),
        ("escrow_pub", after.escrow_pub == row.escrow_pub),
        ("opaque_setup", after.opaque_setup == row.opaque_setup),
        ("links_disabled", after.links_disabled == row.links_disabled),
        ("door", after.door == row.door),
        ("ban_until", after.ban_until == row.ban_until),
        ("min_client", after.min_client == row.min_client),
        ("operator_seq", after.operator_seq == row.operator_seq),
        ("meta_group", after.meta_group == row.meta_group),
        ("region", after.region == row.region),
        ("kind", after.kind == row.kind),
    ] {
        assert!(same, "{name} changed");
    }
    for line in world.log(&account) {
        assert!(closed_detail(&line), "{line:?}");
    }
}

/// Whether a log line's detail is a word of the closed list of this unit.
fn closed_detail(line: &LogLine) -> bool {
    Detail::ALL
        .iter()
        .any(|detail| detail.as_str() == line.detail.as_str())
}

/// S9D-05 `kind_changes`: upward replaces the policy only while the epoch is 0; downward is a
/// conflict; the same kind leaves the policy; a lower version is stale before it is a conflict.
#[test]
fn s9d_05_kind_changes() {
    let account = account_id(1);
    let mut world = World::new();
    world.put("v1", facts(account, 1), at(0, 0));
    assert_eq!(
        world.account(&account).policy,
        policy_of(AccountKind::Personal)
    );

    // up, the epoch is 0: the defaults of the new kind
    let mut up = facts(account, 2);
    up.kind = AccountKind::Family;
    world.put("v2", up, at(1, 0));
    let row = world.account(&account);
    assert_eq!(row.kind, AccountKind::Family);
    assert_eq!(row.policy, policy_of(AccountKind::Family));
    assert_eq!(row.policy_epoch, PolicyEpoch::ZERO);

    // up, an admin set the policy (epoch above 0): the policy is kept
    let mut admin_set = row.clone();
    admin_set.policy_epoch = PolicyEpoch::new(2);
    admin_set.policy = policy_of(AccountKind::Business);
    world.reg.seed(&[Change::PutAccount(admin_set.clone())]);
    let mut up = facts(account, 3);
    up.kind = AccountKind::Team;
    world.put("v3", up, at(2, 0));
    let row = world.account(&account);
    assert_eq!(row.kind, AccountKind::Team);
    assert_eq!(row.policy, admin_set.policy);
    assert_eq!(row.policy_epoch, PolicyEpoch::new(2));

    // down: a refusal of its own, and nothing changes
    let held = world.account(&account);
    let mut down = facts(account, 4);
    down.kind = AccountKind::Personal;
    let refused = world.put_applied("v4", down, at(3, 0));
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::KindGoesDown)
    );
    assert!(refused.changes.is_empty());
    assert_eq!(world.account(&account), held);

    // the same kind: the policy is left
    let mut same = facts(account, 5);
    same.kind = AccountKind::Team;
    same.seats = 77;
    world.put("v5", same, at(4, 0));
    let row = world.account(&account);
    assert_eq!(row.seats, 77);
    assert_eq!(row.policy, held.policy);

    // a lower version with a lower kind is stale, not a conflict
    let mut old = facts(account, 2);
    old.kind = AccountKind::Personal;
    let stale = world.put("v2 again", old, at(5, 0));
    assert_eq!(stale, AccountOutcome::Stale { current: 5 });
}

/// The kinds go up in the plan's order: personal, family, team, business, and each step up is
/// accepted while each step down is not.
#[test]
fn s9d_05_the_order_of_the_kinds() {
    let account = account_id(1);
    let kinds = [
        AccountKind::Personal,
        AccountKind::Family,
        AccountKind::Team,
        AccountKind::Business,
    ];
    for (from, to) in kinds.iter().enumerate().flat_map(|(i, a)| {
        kinds
            .iter()
            .enumerate()
            .map(move |(j, b)| ((i, *a), (j, *b)))
    }) {
        let mut world = World::new();
        let mut first = facts(account, 1);
        first.kind = from.1;
        world.put("v1", first, at(0, 0));
        let mut second = facts(account, 2);
        second.kind = to.1;
        let outcome = world.put("v2", second, at(1, 0));
        if to.0 >= from.0 {
            assert!(
                matches!(outcome, AccountOutcome::Done(_)),
                "{from:?} to {to:?}"
            );
            assert_eq!(world.account(&account).kind, to.1);
        } else {
            assert_eq!(
                outcome,
                AccountOutcome::Refused(AccountRefusal::KindGoesDown),
                "{from:?} to {to:?}"
            );
            assert_eq!(world.account(&account).kind, from.1);
        }
    }
}

/// S9D-07 `payment_lifts_the_lapse_and_only_the_lapse` [M], the plain cases: a payment lifts the
/// lapse, a day after it began and half a year after; each step and each lift is a log line.
#[test]
fn s9d_07_a_payment_lifts_the_lapse() {
    let account = account_id(1);
    // read-only by the tick, then paid
    let mut world = World::new();
    world.put("v1", facts(account, 1), at(0, 0));
    assert_eq!(world.sweep(at(114, 1), 20).stepped, 1);
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Unpaid]))
    );
    let mut paid = facts(account, 2);
    paid.period_until = Some(day(300));
    assert_eq!(
        world.put("v2", paid, at(115, 0)),
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    let row = world.account(&account);
    assert_eq!(row.step_due, Some(day(314)));
    assert_eq!(
        world.lines(&account),
        vec![
            (LogAction::ReadOnly, "unpaid".to_string()),
            (LogAction::Unlocked, "paid".to_string())
        ]
    );

    // nobody has paid for half a year, and then somebody does
    let mut world = World::new();
    world.put("v1", facts(account, 1), at(0, 0));
    assert_eq!(world.sweep(at(300, 0), 20).stepped, 1);
    assert_eq!(world.account(&account).state, AccountState::ReadOnly);
    let mut paid = facts(account, 2);
    paid.period_until = Some(day(500));
    world.put("v2", paid, at(301, 0));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Writable, Holds::empty())
    );
    assert_eq!(
        world.lines(&account),
        vec![
            (LogAction::ReadOnly, "unpaid".to_string()),
            (LogAction::Unlocked, "paid".to_string()),
        ]
    );
}

/// S9D-07, the rest: what a payment does NOT lift: an operator's hold, an archive mark, a deletion, a
/// ban.
#[test]
fn s9d_07_and_only_the_lapse() {
    let account = account_id(1);
    let paid = |version: u64, until: u64| {
        let mut f = facts(account, version);
        f.period_until = Some(day(until));
        f
    };

    // an operator's hold stays: the lapse goes, the hold stays
    let mut world = World::new();
    world.put("v1", paid(1, 100), at(0, 0));
    world.op("lock", op_facts(account, OperatorAction::Lock, 1), at(1, 0));
    world.sweep(at(114, 1), 20);
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Operator, ReadOnlyWhy::Unpaid])
        )
    );
    world.put("v2", paid(2, 300), at(115, 0));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Operator]))
    );

    // an archive mark stays
    let mut world = World::new();
    world.put("v1", paid(1, 100), at(0, 0));
    world.sweep(at(300, 0), 20);
    world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 5),
    );
    assert_eq!(world.account(&account).state, AccountState::Archived);
    world.put("v2", paid(2, 900), at(301, 0));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Archived, holds_of(&[ReadOnlyWhy::Archived]))
    );
    // and nobody reads in the log that the payment has opened it
    assert_eq!(
        world.lines(&account),
        [
            (LogAction::ReadOnly, "unpaid".to_string()),
            (LogAction::Archived, "marked".to_string())
        ]
    );

    // a deletion stays
    let mut world = World::new();
    world.put("v1", paid(1, 100), at(0, 0));
    world.delete(DeleteFacts::Requested { account }, at(5, 0));
    assert_eq!(world.account(&account).state, AccountState::Deleting);
    world.put("v2", paid(2, 900), at(6, 0));
    assert_eq!(world.account(&account).state, AccountState::Deleting);
    world.put("v3", paid(3, 20), at(7, 0));
    assert_eq!(world.account(&account).state, AccountState::Deleting);

    // a ban stays: in its grace the state is unchanged and the ban is there; after it the account is
    // locked whatever the period says
    let mut world = World::new();
    world.put("v1", paid(1, 100), at(0, 0));
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 1),
        at(1, 0),
    );
    world.put("v2", paid(2, 900), at(2, 0));
    let row = world.account(&account);
    assert_eq!(row.ban_until, Some(day(20)));
    assert_eq!(row.state, AccountState::Writable);
    assert_eq!(world.sweep(at(21, 0), 20).stepped, 1);
    world.put("v3", paid(3, 2_000), at(22, 0));
    let row = world.account(&account);
    assert_eq!(row.ban_until, Some(day(20)));
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Locked, holds_of(&[ReadOnlyWhy::Operator]))
    );
}

/// The state word of an entitlement is recorded and read by nobody: a `Lapsed` entitlement with a
/// period ahead leaves the account writable, an `Active` one with a lapsed period does not (the
/// period and the contract's timeline decide).
#[test]
fn s9d_07_the_period_decides_not_the_word() {
    let account = account_id(1);
    let mut world = World::new();
    let mut lapsed_word = facts(account, 1);
    lapsed_word.state = EntitlementState::Lapsed;
    world.put("lapsed word", lapsed_word, at(0, 0));
    assert_eq!(world.account(&account).state, AccountState::Writable);
    let mut active_word = facts(account, 2);
    active_word.period_until = Some(day(10));
    active_word.state = EntitlementState::Active;
    world.put("active word", active_word, at(100, 0));
    assert_eq!(world.account(&account).state, AccountState::ReadOnly);
}

/// An account made already lapsed starts at the state it derives, with the line that says so.
#[test]
fn s9d_07_an_account_made_lapsed() {
    let account = account_id(1);
    let mut world = World::new();
    let mut lapsed = facts(account, 1);
    lapsed.period_until = Some(day(10));
    let outcome = world.put("v1", lapsed, at(300, 0));
    assert_eq!(
        outcome,
        done(
            account,
            AccountWrite::Created,
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid])
        )
    );
    assert_eq!(world.account(&account).step_due, None);
    assert_eq!(
        world.lines(&account),
        vec![(LogAction::ReadOnly, "unpaid".to_string())]
    );
}

/// S9D-17 `account_rows_carry_no_payer` (D37, section 5.15 R3): a put writes the account's two tables
/// and nothing else; a payer marker inside the signed bytes of the double is found only inside the
/// opaque blob; the log's details are words of the closed list.
#[test]
fn s9d_17_account_rows_carry_no_payer() {
    let account = account_id(1);
    let marker = "PAYER-ACME-GMBH-xq93k-EUR-19.99";
    let world = World::new();
    // an account that is already lapsed, so the put writes a log line too
    let mut lapsed = facts(account, 1);
    lapsed.period_until = Some(day(10));
    let signed_bytes = world.ver.teach(marker, lapsed);
    let ctx = ctx_at(1, at(300, 0));
    let cmd = EntitlementPut {
        account,
        signed: signed_bytes,
    };
    let applied = apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap();
    assert!(applied.changes.len() >= 2);
    let mut lines = Vec::new();
    for change in &applied.changes {
        match change {
            Change::PutAccount(row) => {
                assert_eq!(AccountRow::TABLE, "reg_account");
                let bytes = row.entitlement.as_ref().unwrap().as_bytes();
                assert!(bytes
                    .windows(marker.len())
                    .any(|window| window == marker.as_bytes()));
            }
            Change::AppendLog(line) => {
                assert_eq!(LogLine::TABLE, "reg_account_log");
                lines.push(line.clone());
            }
            other => panic!("a put wrote {other:?}"),
        }
    }
    assert!(!lines.is_empty());
    for table in ["reg_account", "reg_account_log"] {
        assert!(REGISTRY_COLUMNS.iter().any(|column| column.table == table));
    }
    for line in &lines {
        assert!(closed_detail(line), "{line:?}");
    }
    // nothing that prints names the payer, an amount or a currency
    let printed = format!("{:?}", applied.changes);
    for word in ["PAYER", "ACME", "xq93k", "EUR", "19.99"] {
        assert!(!printed.contains(word), "{word} in {printed}");
    }
}

/// S9D-18 `an_unknown_feature_is_kept` (section 5.1 principle 6): a feature name the build does not
/// know is kept in the row and is part of the digest; a later entitlement owns the whole set.
#[test]
fn s9d_18_an_unknown_feature_is_kept() {
    let account = account_id(1);
    let mut with = World::new();
    let mut f = facts(account, 1);
    f.features = Features::new(vec![small("team"), small("future_thing")]).unwrap();
    with.put("v1", f, at(0, 0));
    let row = with.account(&account);
    assert!(row.features.contains("future_thing") && row.features.contains("team"));

    let mut without = World::new();
    let mut g = facts(account, 1);
    g.features = Features::new(vec![small("team")]).unwrap();
    without.put("v1", g, at(0, 0));
    assert_ne!(
        account_digest(&with.reg, &account).unwrap(),
        account_digest(&without.reg, &account).unwrap()
    );
    assert_ne!(
        registry_digest(&with.reg).unwrap(),
        registry_digest(&without.reg).unwrap()
    );

    // the entitlement owns the set: the next one replaces it
    let mut next = facts(account, 2);
    next.features = Features::new(vec![small("sso")]).unwrap();
    with.put("v2", next, at(1, 0));
    let row = with.account(&account);
    assert!(row.features.contains("sso") && !row.features.contains("future_thing"));
}

/// The day an entitlement was issued is not a time the registry has to agree with: an entitlement
/// issued long ago (a re-submission after a restore, 2.17) is applied.
#[test]
fn s9d_02_an_old_entitlement_is_applied() {
    let account = account_id(1);
    let mut world = World::new();
    let mut old = facts(account, 1);
    old.issued_at = DayStart::of(azlin_keys::UnixTime::from_secs(86_400 * 30));
    let outcome = world.put("old", old, at(10, 0));
    assert!(matches!(outcome, AccountOutcome::Done(_)));
}

/// The registry came back from a copy, and the payments service sends again what it signed since then. Anna's account
/// was erased meanwhile, and her paper makes no second one.
#[test]
fn a_paper_brings_no_erased_account_back() {
    let anna = account_id(1);
    let mut world = World::new();
    world.erase(anna);
    let gone = AccountOutcome::Refused(AccountRefusal::Erased);
    let applied = world.put_applied("v7", facts(anna, 7), at(1, 0));
    assert_eq!((applied.reply, applied.changes.len()), (gone.clone(), 0));
    assert_eq!(world.reg.account(&anna).unwrap(), None);

    // It is asked before the paper is read, so nobody learns from the answer whether the paper is good.
    let forged = world.ver.refuse("forged", EntitlementError::BadSignature);
    assert_eq!(world.put_signed(anna, forged, at(1, 0)).reply, gone);
    assert_eq!(world.ver.calls().len(), 0);

    let AccountOutcome::Done(done) = world.put("other", facts(account_id(2), 1), at(1, 0)) else {
        panic!("the account of somebody else is not erased");
    };
    assert_eq!(done.write, AccountWrite::Created);
}

/// While the rows of the account still go, step by step, a payment changes none of them.
#[test]
fn a_paper_changes_no_account_whose_rows_still_go() {
    let row = row_of(account_id(1), AccountKind::Team);
    let mut world = World::with_account(&row);
    world.erase(row.account);
    let gone = AccountOutcome::Refused(AccountRefusal::Erased);
    assert_eq!(world.put("v7", facts(row.account, 7), at(1, 0)), gone);
    assert_eq!(world.account(&row.account), row);
}

/// Emil got 5 GB for nothing. Then he pays for a family plan, and the first paper of the payments service has the version 1. RED when a free
/// account has a version of its own: the service knows nothing of it, and what he has paid for would be refused as an old paper.
#[test]
fn whoever_has_a_free_account_can_pay_for_a_bigger_one() {
    let emil = account_id(7);
    let mut world = World::new();
    let ctx = world.ctx(at(0, 5));
    let free = FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    };
    let made = open_free(&world.reg, &FakeDefaults, &ctx, &emil, &free).unwrap();
    let writable = |write| done(emil, write, AccountState::Writable, Holds::empty());
    assert_eq!(made.reply, writable(AccountWrite::Created));
    world.reg.commit(&made.changes).unwrap();
    let row = world.account(&emil);
    assert_eq!((row.kind, row.seats), (AccountKind::Personal, 1));
    assert_eq!(row.quota, ByteCount::new(5_000_000_000));
    assert_eq!(row.policy, policy_of(AccountKind::Personal));

    let mut family = facts(emil, 1);
    family.kind = AccountKind::Family;
    family.seats = 5;
    family.quota = ByteCount::gib(100);
    let paid = world.put("family", family, at(3, 0));
    assert_eq!(paid, writable(AccountWrite::Updated));
    let row = world.account(&emil);
    assert_eq!((row.kind, row.seats), (AccountKind::Family, 5));
    assert_eq!(row.quota, ByteCount::gib(100));
    assert_eq!(row.policy, policy_of(AccountKind::Family));
}

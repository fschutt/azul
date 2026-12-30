//! S9D-19 to S9D-22: determinism and purity, a failed read is an error, the refusals are named in the
//! plan's table, nothing here emits an event.

use std::cell::Cell;
use std::collections::BTreeSet;

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::{AccountId, AccountKind, AnchorSet, KeyWindow, SmallText};

use super::support::{
    account_id, at, ctx_at, day, facts, op_facts, paid_row, row_of, signed_on, with_map_keys,
    FakeDefaults, FakeKeyRevocations, FakeOperator, FakeVerifier, World,
};
use crate::account::{
    apply_delete, apply_entitlement, apply_key_revocation, apply_operator, settle, sweep_accounts,
    AccountOutcome, AccountRefusal, DeleteFacts, Detail, EntitlementError, EntitlementPut,
    KeyRevocationCmd, KeyRevocationFacts, OperatorAction, OperatorError, OperatorRowCmd,
    PolicyDefaults, RevokedKind,
};
use crate::apply::{refusal_defects, Applied, Code, Refusal};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::policy::AccountPolicy;
use crate::rows::{AccountRow, AccountState};
use crate::store::{Change, MemRegistry, Overlay, PageLimit, RegistryRead, RegistryStore};
use crate::testkit::{filler_signer, from_map, CountingRead, FaultyRead, SeededRng};

// ---- S9D-19 ----------------------------------------------------------------------------------

/// A command of the seeded run.
#[derive(Clone, Debug)]
enum Cmd {
    Put {
        tag: String,
        facts: super::support::Paper,
    },
    BadPut {
        tag: String,
        account: AccountId,
    },
    Op {
        tag: String,
        facts: crate::account::OperatorFacts,
    },
    BadOp {
        tag: String,
    },
    Delete(DeleteFacts),
}

/// A command with the account it is about and the leader's stamp it is applied at.
#[derive(Clone, Debug)]
struct Item {
    account: AccountId,
    now: azlin_regbase::LeaderTime,
    cmd: Cmd,
}

/// 300 commands over six accounts, valid and invalid, each account's stamps rising.
fn generate(rng: &mut SeededRng) -> Vec<Item> {
    let accounts: Vec<AccountId> = (1..=6).map(account_id).collect();
    let mut clocks = [0u64; 6];
    let mut items = Vec::new();
    for _ in 0..300 {
        let index = usize::try_from(rng.below(6)).unwrap();
        let account = accounts[index];
        clocks[index] += rng.below(9);
        let now = at(clocks[index], rng.below(86_400));
        let cmd = match rng.below(20) {
            0..=7 => {
                let version = 1 + rng.below(6);
                let variant = rng.below(2);
                let mut f = facts(account, version);
                f.kind = AccountKind::ALL[usize::try_from(rng.below(4)).unwrap()];
                f.seats = u32::try_from(1 + rng.below(30)).unwrap();
                f.period_until = Some(day(rng.below(250)));
                if variant == 1 {
                    f.seats += 1;
                }
                Cmd::Put {
                    tag: format!("put {index} {version} {variant}"),
                    facts: f,
                }
            }
            8 => Cmd::BadPut {
                tag: format!("bad put {index}"),
                account,
            },
            9..=14 => {
                let action = match rng.below(8) {
                    0 => OperatorAction::Lock,
                    1 => OperatorAction::Unlock,
                    2 => OperatorAction::Ban {
                        until: day(clocks[index] + rng.below(40)),
                    },
                    3 => OperatorAction::Unban,
                    4 => OperatorAction::LinksDisabled(rng.below(2) == 0),
                    5 => OperatorAction::ArchiveMark,
                    6 => OperatorAction::ArchiveRelease,
                    _ => OperatorAction::Lock,
                };
                let seq = 1 + rng.below(12);
                Cmd::Op {
                    tag: format!("op {index} {seq} {action:?}"),
                    facts: signed_on(op_facts(account, action, seq), day(clocks[index])),
                }
            }
            15 => Cmd::BadOp {
                tag: format!("bad op {index}"),
            },
            16..=18 => Cmd::Delete(DeleteFacts::Requested { account }),
            _ => Cmd::Delete(DeleteFacts::Cancelled { account }),
        };
        items.push(Item { account, now, cmd });
    }
    items
}

/// Applies one command to a world: twice (the result must not depend on anything but its arguments),
/// commits the first.
fn apply_item(world: &mut World, item: &Item) -> Applied<AccountOutcome> {
    let ctx = world.ctx(item.now);
    let applied = match &item.cmd {
        Cmd::Put { tag, facts } => {
            let signed = world.ver.teach(tag, facts.clone());
            let cmd = EntitlementPut {
                account: item.account,
                signed,
            };
            let first =
                apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap();
            let second =
                apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap();
            assert_eq!(first, second, "an apply is pure");
            first
        }
        Cmd::BadPut { tag, account } => {
            let signed = world.ver.refuse(tag, EntitlementError::BadSignature);
            let cmd = EntitlementPut {
                account: *account,
                signed,
            };
            apply_entitlement(&world.reg, &world.ver, &FakeDefaults, &ctx, &cmd).unwrap()
        }
        Cmd::Op { tag, facts } => {
            let signed = world.ops.teach(tag, *facts);
            let cmd = OperatorRowCmd { signed };
            let first = apply_operator(&world.reg, &world.ops, &ctx, &cmd).unwrap();
            let second = apply_operator(&world.reg, &world.ops, &ctx, &cmd).unwrap();
            assert_eq!(first, second, "an apply is pure");
            first
        }
        Cmd::BadOp { tag } => {
            let signed = world.ops.refuse(tag, OperatorError::BadSignature);
            let cmd = OperatorRowCmd { signed };
            apply_operator(&world.reg, &world.ops, &ctx, &cmd).unwrap()
        }
        Cmd::Delete(facts) => {
            let first = apply_delete(&world.reg, &ctx, facts).unwrap();
            let second = apply_delete(&world.reg, &ctx, facts).unwrap();
            assert_eq!(first, second, "an apply is pure");
            first
        }
    };
    world.reg.commit(&applied.changes).unwrap();
    applied
}

/// S9D-19 `apply_is_deterministic_and_pure`: two registries and 300 seeded commands (entitlements,
/// operator rows, deletes; valid and invalid), the second applied in another order that keeps each
/// account's order, end with the same registry digest; a sweep over both ends the same; every apply
/// is a pure function of its arguments.
#[test]
fn s9d_19_apply_is_deterministic_and_pure() {
    for seed in [0x9d19_0001, 0x9d19_0002, 0x9d19_0003] {
        let mut rng = SeededRng::new(seed);
        let items = generate(&mut rng);
        let mut first = World::new();
        let mut seen = [false; 3];
        for item in &items {
            match apply_item(&mut first, item).reply {
                AccountOutcome::Done(_) => seen[0] = true,
                AccountOutcome::Stale { .. } => seen[1] = true,
                AccountOutcome::Refused(_) => seen[2] = true,
            }
        }
        // valid and invalid commands both happened
        assert_eq!(seen, [true; 3], "done, stale and refused all occur");

        // another order: each account's items in their order, the accounts interleaved at random
        let mut queues: Vec<Vec<&Item>> = (1..=6)
            .map(|n| {
                items
                    .iter()
                    .filter(|item| item.account == account_id(n))
                    .collect()
            })
            .collect();
        for queue in &mut queues {
            queue.reverse();
        }
        let mut second = World::new();
        loop {
            let live: Vec<usize> = (0..6).filter(|i| !queues[*i].is_empty()).collect();
            if live.is_empty() {
                break;
            }
            let pick = live[usize::try_from(rng.below(live.len() as u64)).unwrap()];
            let item = queues[pick].pop().unwrap();
            let _applied = apply_item(&mut second, item);
        }
        assert_eq!(
            registry_digest(&first.reg).unwrap(),
            registry_digest(&second.reg).unwrap(),
            "seed {seed:#x}"
        );

        // the tick, at a stamp after every command, ends the same
        let end = at(2_000, 0);
        first.sweep(end, 1_000);
        second.sweep(end, 1_000);
        assert_eq!(
            registry_digest(&first.reg).unwrap(),
            registry_digest(&second.reg).unwrap()
        );
    }
}

/// The leader's dry run is the same function: applying through a scratch overlay and committing its
/// changes equals applying to the registry.
#[test]
fn s9d_19_a_dry_run_through_an_overlay_is_the_same() {
    let mut rng = SeededRng::new(0x9d19_0010);
    let items = generate(&mut rng);
    let mut direct = World::new();
    let mut staged = World::new();
    for item in &items {
        let _applied = apply_item(&mut direct, item);
        // the same command through an overlay of the staged registry
        let ctx = staged.ctx(item.now);
        let applied = {
            let mut overlay = Overlay::new(&staged.reg);
            let applied = match &item.cmd {
                Cmd::Put { tag, facts } => {
                    let signed = staged.ver.teach(tag, facts.clone());
                    let cmd = EntitlementPut {
                        account: item.account,
                        signed,
                    };
                    apply_entitlement(&overlay, &staged.ver, &FakeDefaults, &ctx, &cmd).unwrap()
                }
                Cmd::BadPut { tag, account } => {
                    let signed = staged.ver.refuse(tag, EntitlementError::BadSignature);
                    let cmd = EntitlementPut {
                        account: *account,
                        signed,
                    };
                    apply_entitlement(&overlay, &staged.ver, &FakeDefaults, &ctx, &cmd).unwrap()
                }
                Cmd::Op { tag, facts } => {
                    let signed = staged.ops.teach(tag, *facts);
                    apply_operator(&overlay, &staged.ops, &ctx, &OperatorRowCmd { signed }).unwrap()
                }
                Cmd::BadOp { tag } => {
                    let signed = staged.ops.refuse(tag, OperatorError::BadSignature);
                    apply_operator(&overlay, &staged.ops, &ctx, &OperatorRowCmd { signed }).unwrap()
                }
                Cmd::Delete(facts) => apply_delete(&overlay, &ctx, facts).unwrap(),
            };
            overlay.push(&applied.changes);
            applied
        };
        staged.reg.commit(&applied.changes).unwrap();
    }
    assert_eq!(
        registry_digest(&direct.reg).unwrap(),
        registry_digest(&staged.reg).unwrap()
    );
}

/// A pass of the tick over a batch is the same function whatever the registry it reads is made of: a
/// scratch overlay and the base give the same pass.
#[test]
fn s9d_19_the_tick_through_an_overlay_is_the_same() {
    let mut world = World::new();
    for n in 1..=30u8 {
        let row = paid_row(
            account_id(n),
            AccountKind::Personal,
            day(100 + u64::from(n)),
        );
        world.reg.seed(&[Change::PutAccount(row)]);
    }
    let ctx = ctx_at(1, at(200, 0));
    let direct = sweep_accounts(&world.reg, &ctx, PageLimit::new(10).unwrap()).unwrap();
    let overlay = Overlay::new(&world.reg);
    let staged = sweep_accounts(&overlay, &ctx, PageLimit::new(10).unwrap()).unwrap();
    assert_eq!(direct, staged);
    assert_eq!(direct.reply.stepped, 10);
}

// ---- S9D-20 ----------------------------------------------------------------------------------

/// What `Err(ApplyError::Store(_))` looks like for a failed read.
fn is_store_failure<T>(result: &Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Store(StoreError::Unavailable)))
}

/// Runs `apply` over a view that fails its n-th read, for every n up to the reads of a clean run: each
/// must be an `Err(Store)`, never a refusal, a stale answer or a reply; the registry is not touched
/// (an apply returns its changes, it writes nothing).
fn every_failed_read_is_an_error<T: std::fmt::Debug>(
    reg: &MemRegistry,
    what: &str,
    apply: impl Fn(&dyn RegistryRead) -> Result<T, ApplyError>,
) {
    // the view the closure gets is a trait object so one closure serves the wrapper types
    let counting = CountingRead::new(reg);
    let clean = apply(&counting);
    assert!(clean.is_ok(), "{what}: the clean run fails: {clean:?}");
    let reads = counting.total();
    assert!(reads >= 1, "{what}: no read");
    let before = registry_digest(reg).unwrap();
    for nth in 1..=reads {
        let faulty = FaultyRead::new(reg, nth);
        let result = apply(&faulty);
        assert!(
            is_store_failure(&result),
            "{what}: read {nth} of {reads} failed and the apply answered {result:?}"
        );
    }
    assert_eq!(registry_digest(reg).unwrap(), before, "{what}");
}

/// S9D-20 `a_store_failure_is_an_error` [M]: a read that fails is an `Err(Store)` in every command, at
/// every read of it.
#[test]
fn s9d_20_a_store_failure_is_an_error() {
    let account = account_id(1);
    let paid = paid_row(account, AccountKind::Personal, day(100));
    let mut with_entitlement = paid.clone();
    with_entitlement.entitlement = Some(super::support::signed("v1"));
    with_entitlement.entitlement_version = 1;
    let verifier = FakeVerifier::new();
    let operator = FakeOperator::new();
    let put = |version: u64, tag: &str| {
        let signed = verifier.teach(tag, facts(account, version));
        EntitlementPut { account, signed }
    };
    let ctx = ctx_at(1, at(1, 0));

    // an entitlement that makes the account, updates it, is stale, is a repeat, is refused
    let empty = MemRegistry::new();
    let create = put(1, "v1");
    every_failed_read_is_an_error(&empty, "put creates", |view| {
        apply_entitlement(&view, &verifier, &FakeDefaults, &ctx, &create)
    });
    let mut holding = MemRegistry::new();
    holding.seed(&[Change::PutAccount(with_entitlement.clone())]);
    let update = put(2, "v2");
    every_failed_read_is_an_error(&holding, "put updates", |view| {
        apply_entitlement(&view, &verifier, &FakeDefaults, &ctx, &update)
    });
    let older = put(0, "v0");
    every_failed_read_is_an_error(&holding, "put is stale", |view| {
        apply_entitlement(&view, &verifier, &FakeDefaults, &ctx, &older)
    });
    let repeat = EntitlementPut {
        account,
        signed: verifier.teach("v1", facts(account, 1)),
    };
    every_failed_read_is_an_error(&holding, "put repeats", |view| {
        apply_entitlement(&view, &verifier, &FakeDefaults, &ctx, &repeat)
    });
    let bad = EntitlementPut {
        account,
        signed: verifier.refuse("bad", EntitlementError::BadSignature),
    };
    every_failed_read_is_an_error(&holding, "put is refused", |view| {
        apply_entitlement(&view, &verifier, &FakeDefaults, &ctx, &bad)
    });

    // every operator action, on an account where it does something, and a refused row
    let mut banned = paid.clone();
    banned.ban_until = Some(day(20));
    let registry_of = |row: &AccountRow| {
        let mut reg = MemRegistry::new();
        reg.seed(&[Change::PutAccount(row.clone())]);
        reg
    };
    let locked = settle(&paid, at(300, 0));
    for (name, action, row, now) in [
        ("lock", OperatorAction::Lock, paid.clone(), at(1, 0)),
        ("unlock", OperatorAction::Unlock, paid.clone(), at(1, 0)),
        (
            "ban",
            OperatorAction::Ban { until: day(20) },
            paid.clone(),
            at(1, 0),
        ),
        ("unban", OperatorAction::Unban, banned.clone(), at(1, 0)),
        (
            "links",
            OperatorAction::LinksDisabled(true),
            paid.clone(),
            at(1, 0),
        ),
        (
            "mark",
            OperatorAction::ArchiveMark,
            locked.clone(),
            at(300, 0),
        ),
        (
            "release",
            OperatorAction::ArchiveRelease,
            locked.clone(),
            at(300, 0),
        ),
    ] {
        let reg = registry_of(&row);
        let signed = operator.teach(name, op_facts(account, action, 1));
        let cmd = OperatorRowCmd { signed };
        let ctx = ctx_at(2, now);
        every_failed_read_is_an_error(&reg, name, |view| {
            apply_operator(&view, &operator, &ctx, &cmd)
        });
    }
    let reg = registry_of(&paid);
    let unsigned = OperatorRowCmd {
        signed: operator.refuse("unsigned", OperatorError::BadSignature),
    };
    every_failed_read_is_an_error(&reg, "operator row is refused", |view| {
        apply_operator(&view, &operator, &ctx, &unsigned)
    });
    let missing = OperatorRowCmd {
        signed: operator.teach("missing", op_facts(account_id(9), OperatorAction::Lock, 1)),
    };
    every_failed_read_is_an_error(&reg, "operator row for no account", |view| {
        apply_operator(&view, &operator, &ctx, &missing)
    });

    // the deletion
    let mut deleting = paid.clone();
    deleting.state = AccountState::Deleting;
    deleting.step_due = Some(day(19));
    let request = DeleteFacts::Requested { account };
    let cancel = DeleteFacts::Cancelled { account };
    let reg = registry_of(&paid);
    every_failed_read_is_an_error(&reg, "delete request", |view| {
        apply_delete(&view, &ctx, &request)
    });
    let reg = registry_of(&deleting);
    every_failed_read_is_an_error(&reg, "delete cancel", |view| {
        apply_delete(&view, &ctx, &cancel)
    });
    every_failed_read_is_an_error(&reg, "delete request repeats", |view| {
        apply_delete(&view, &ctx, &request)
    });
    let reg = MemRegistry::new();
    every_failed_read_is_an_error(&reg, "delete of no account", |view| {
        apply_delete(&view, &ctx, &request)
    });

    // the word about a key: it reads the map keys, and for a payments key the anchors
    let keys = FakeKeyRevocations::default();
    let mut anchored = MemRegistry::new();
    anchored.seed(&[Change::PutAnchors(AnchorSet {
        payments: vec![KeyWindow {
            public: filler_signer(0x61),
            not_before: at(0, 0),
            not_after: None,
            revoked_from: None,
        }],
        from: from_map(5),
        ..AnchorSet::default()
    })]);
    with_map_keys(&mut anchored);
    let revoke = KeyRevocationCmd {
        signed: keys.teach(
            "revoke",
            KeyRevocationFacts {
                of: RevokedKind::Payments,
                key: filler_signer(0x61).id(),
                from: at(1, 0),
            },
        ),
    };
    every_failed_read_is_an_error(&anchored, "key revocation", |view| {
        apply_key_revocation(&view, &keys, &ctx, &revoke)
    });
    let unsigned = KeyRevocationCmd {
        signed: keys.refuse("unsigned", OperatorError::BadSignature),
    };
    every_failed_read_is_an_error(&anchored, "key revocation is refused", |view| {
        apply_key_revocation(&view, &keys, &ctx, &unsigned)
    });

    // the tick: the due list and each account it names
    let mut ticking = MemRegistry::new();
    for n in 1..=5u8 {
        ticking.seed(&[Change::PutAccount(paid_row(
            account_id(n),
            AccountKind::Personal,
            day(100),
        ))]);
    }
    let mut purge = deleting.clone();
    purge.account = account_id(9);
    ticking.seed(&[Change::PutAccount(purge)]);
    let ctx = ctx_at(3, at(140, 0));
    every_failed_read_is_an_error(&ticking, "sweep", |view| {
        sweep_accounts(&view, &ctx, PageLimit::new(3).unwrap())
    });
}

// ---- S9D-21 ----------------------------------------------------------------------------------

/// S9D-21 `refusals_are_named_in_2_5`: each refusal has a status of the table of section 2.5 and a
/// unique word; the words and codes are the brief's; `locked` and `quota_exceeded` are not used (they
/// are the nodes' answers to writes).
#[test]
fn s9d_21_refusals_are_named_in_2_5() {
    let table = [
        (
            AccountRefusal::BadEntitlement,
            Code::Forbidden,
            "bad_entitlement",
        ),
        (AccountRefusal::KeyRevoked, Code::Forbidden, "key_revoked"),
        (AccountRefusal::NoSuchKey, Code::NotFound, "no_such_key"),
        (
            AccountRefusal::WrongAccount,
            Code::BadRequest,
            "wrong_account",
        ),
        (
            AccountRefusal::IssuedInTheFuture,
            Code::BadRequest,
            "issued_in_the_future",
        ),
        (
            AccountRefusal::EntitlementConflict,
            Code::Conflict,
            "entitlement_conflict",
        ),
        (
            AccountRefusal::BadOperatorRow,
            Code::Forbidden,
            "bad_operator_row",
        ),
        (
            AccountRefusal::GraceTooLong,
            Code::BadRequest,
            "grace_too_long",
        ),
        (
            AccountRefusal::BanInThePast,
            Code::BadRequest,
            "ban_in_the_past",
        ),
        (
            AccountRefusal::NoSuchAccount,
            Code::NotFound,
            "no_such_account",
        ),
        (AccountRefusal::NotDeleting, Code::Conflict, "not_deleting"),
        (AccountRefusal::StillPaid, Code::Conflict, "still_paid"),
        (
            AccountRefusal::AccountBanned,
            Code::Conflict,
            "account_banned",
        ),
        (
            AccountRefusal::KindGoesDown,
            Code::Conflict,
            "kind_goes_down",
        ),
        (
            AccountRefusal::InvitationUsed,
            Code::Conflict,
            "invitation_used",
        ),
        (
            AccountRefusal::InvitationOver,
            Code::Conflict,
            "invitation_over",
        ),
        (AccountRefusal::Erased, Code::Conflict, "erased"),
        (AccountRefusal::NotErased, Code::Conflict, "not_erased"),
        (AccountRefusal::NoSuchLink, Code::NotFound, "no_such_link"),
    ];
    assert_eq!(table.len(), AccountRefusal::ALL.len());
    let mut words = BTreeSet::new();
    for (refusal, code, word) in table {
        assert!(AccountRefusal::ALL.contains(&refusal));
        assert_eq!(refusal.code(), code, "{refusal:?}");
        assert_eq!(refusal.reason(), word, "{refusal:?}");
        assert!(refusal_defects(&refusal).is_empty(), "{refusal:?}");
        assert!(refusal.spent_nothing());
        assert!(code.class().is_some());
        assert!(
            ![Code::Locked, Code::QuotaExceeded, Code::Ok].contains(&code),
            "{refusal:?}"
        );
        assert!(words.insert(word), "{word} is used twice");
    }
}

// ---- S9D-22 ----------------------------------------------------------------------------------

/// S9D-22 `events`: an entitlement, a state step, a ban, a lock emit no event and no effect (no row of
/// section 5.13 is about them: a future event kind is S33's decision).
#[test]
fn s9d_22_events() {
    let account = account_id(1);
    let mut world = World::new();
    let mut all: Vec<Applied<AccountOutcome>> = vec![
        world.put_applied("v1", facts(account, 1), at(0, 0)),
        world.put_applied("v2", facts(account, 2), at(1, 0)),
        world.op_applied("lock", op_facts(account, OperatorAction::Lock, 1), at(2, 0)),
        world.op_applied(
            "ban",
            op_facts(account, OperatorAction::Ban { until: day(20) }, 2),
            at(3, 0),
        ),
        world.op_applied(
            "links",
            op_facts(account, OperatorAction::LinksDisabled(true), 3),
            at(4, 0),
        ),
        world.op_applied(
            "unlock",
            op_facts(account, OperatorAction::Unlock, 4),
            at(5, 0),
        ),
    ];
    for (n, now) in [at(21, 0), at(130, 0), at(300, 0)].into_iter().enumerate() {
        let applied = world.sweep_applied(now, 20);
        assert!(
            applied.events.is_empty() && applied.effects.is_empty(),
            "sweep {n}"
        );
    }
    let rest = [
        world.op_applied(
            "unban",
            op_facts(account, OperatorAction::Unban, 5),
            at(301, 0),
        ),
        world.op_applied(
            "mark",
            op_facts(account, OperatorAction::ArchiveMark, 6),
            at(302, 0),
        ),
        world.op_applied(
            "release",
            op_facts(account, OperatorAction::ArchiveRelease, 7),
            at(303, 0),
        ),
        world.delete_applied(DeleteFacts::Requested { account }, at(304, 0)),
        world.delete_applied(DeleteFacts::Cancelled { account }, at(305, 0)),
    ];
    all.extend(rest);
    assert!(all.len() >= 11);
    // a key revocation row emits none either
    let public = filler_signer(0x61);
    let key = public.id();
    world.reg.seed(&[Change::PutAnchors(AnchorSet {
        payments: vec![KeyWindow {
            public,
            not_before: at(0, 0),
            not_after: None,
            revoked_from: None,
        }],
        from: from_map(5),
        ..AnchorSet::default()
    })]);
    let revoked = world.revoke_applied(
        "revoke",
        KeyRevocationFacts {
            of: RevokedKind::Payments,
            key,
            from: at(1, 0),
        },
        at(306, 0),
    );
    assert!(revoked.events.is_empty() && revoked.effects.is_empty());
    for (n, applied) in all.iter().enumerate() {
        assert!(
            applied.events.is_empty(),
            "applied {n}: {:?}",
            applied.events
        );
        assert!(
            applied.effects.is_empty(),
            "applied {n}: {:?}",
            applied.effects
        );
    }
}

// ---- the closed list of the log's words, the policy seam ---------------------------------------------

/// The details of the log lines are one closed list of valid texts: each is empty (`Plain`) or a
/// lower-case snake case word, each is distinct.
#[test]
fn s9d_17_the_log_details_are_a_closed_list_of_words() {
    let mut seen = BTreeSet::new();
    for detail in Detail::ALL {
        let text = SmallText::new(detail.as_str()).unwrap();
        assert!(text.is_empty() == (detail == Detail::Plain), "{detail:?}");
        assert!(detail == Detail::Plain || text.is_word(), "{detail:?}");
        assert!(seen.insert(detail.as_str()), "{detail:?}");
    }
    assert_eq!(seen.len(), Detail::ALL.len());
}

/// The policy defaults are asked for exactly when an account gets a policy from them: at its creation
/// and when its kind goes up while an admin never set the policy.
#[test]
fn s9d_05_the_defaults_are_asked_only_when_they_apply() {
    struct Counting(Cell<usize>);
    impl PolicyDefaults for Counting {
        fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
            self.0.set(self.0.get() + 1);
            super::support::policy_of(kind)
        }
    }
    let account = account_id(1);
    let defaults = Counting(Cell::new(0));
    let verifier = FakeVerifier::new();
    let mut reg = MemRegistry::new();
    let put = |reg: &mut MemRegistry, version: u64, kind: AccountKind, index: u64| {
        let mut f = facts(account, version);
        f.kind = kind;
        let signed = verifier.teach(&format!("v{version}"), f);
        let cmd = EntitlementPut { account, signed };
        let applied =
            apply_entitlement(&*reg, &verifier, &defaults, &ctx_at(index, at(0, 0)), &cmd).unwrap();
        reg.commit(&applied.changes).unwrap();
    };
    put(&mut reg, 1, AccountKind::Personal, 1);
    assert_eq!(defaults.0.get(), 1, "the creation asks");
    put(&mut reg, 2, AccountKind::Personal, 2);
    assert_eq!(defaults.0.get(), 1, "the same kind does not ask");
    put(&mut reg, 3, AccountKind::Family, 3);
    assert_eq!(defaults.0.get(), 2, "a kind that goes up, epoch 0, asks");
    let mut row = reg.account(&account).unwrap().unwrap();
    row.policy_epoch = azlin_regbase::PolicyEpoch::new(1);
    reg.seed(&[Change::PutAccount(row)]);
    put(&mut reg, 4, AccountKind::Team, 4);
    assert_eq!(defaults.0.get(), 2, "an admin's policy is not replaced");
    put(&mut reg, 3, AccountKind::Personal, 5);
    assert_eq!(defaults.0.get(), 2, "a stale put does not ask");
}

/// Every reason of the contract, stored as a hold on a row, settles to a stable row: a fact is kept, a
/// derived reason is derived again, and settling twice is settling once.
#[test]
fn s9d_16_the_holds_are_the_contracts_reasons() {
    let row = row_of(account_id(1), AccountKind::Personal);
    for why in ReadOnlyWhy::ALL {
        let mut held = row.clone();
        held.holds = held.holds.with(why).unwrap();
        // every reason either stays as a fact or is derived again: the result is a valid state
        let settled = settle(&held, at(0, 0));
        assert_eq!(settled, settle(&settled, at(0, 0)));
    }
}

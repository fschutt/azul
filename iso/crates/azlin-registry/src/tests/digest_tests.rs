//! S9A-08 and S9A-09: the state digest. Its format is pinned by a golden; it does not depend on the
//! order the rows were written in; every field of every row is part of it; one account's digest does
//! not move when another account changes.

use std::collections::BTreeSet;

use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, DayStart, MemberId, SmallText, VoterId};
use azlin_seams::hash48;
use azlin_wire::verbs::{Audience, LinkKind};

use crate::digest::{
    account_digest, registry_digest, registry_parts, ACCOUNT_STATE_DOMAIN, REGISTRY_STATE_DOMAIN,
};
use crate::entries::entries_digest;
use crate::policy::PolicyCore;
use crate::rows::{
    AccountRow, AppFacts, DeviceRow, KeyEpochRow, LastGiven, LogAction, LogLine, MemberRow,
    RevocationRow, VoterSet,
};
use crate::share_rows::{example, share_rows_digest, ShareFact, ShareRowOf};
use crate::testkit::{
    filler_signer, first_entry, for_each_field_mutation, from_map, golden_changes, golden_registry,
    Fixture, SeededRng,
};
use crate::{Change, MemRegistry, PageLimit, RegistryRead, RegistryStore};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest of `golden_registry()` as a hex literal: the format is pinned (any change of a field's
/// encoding, of a section, of the domain or of the golden registry changes it, and fails S9A-08).
///
/// The two values are also computed without this crate, by `digest_by_hand.py` beside this file: it puts the
/// parts together from the tables in `canon.rs` and `digest.rs` and hashes them with the SHA-384 of Python.
/// Whoever changes the format changes that program too, and does not copy the values out of the failed test.
const GOLDEN_REGISTRY_DIGEST: &str =
    "09b121a80bc915d7bdc5674c0f0172df91fdab5287136100db4cf7f85e025678aaec6cc692f0f72c06a835d622b611ee";

/// The digest of the golden account (its one account).
const GOLDEN_ACCOUNT_DIGEST: &str =
    "98562ed392c8c8d4a903339a31663558e15622f64dd062bb8f94f5566b1f3f149c10ef76ec4567e0727b213e35f6e15f";

/// S9A-08 `state_digest_golden`: the digest of the golden registry equals a hex literal, and it is the hash of
/// its parts under the domain `azlin-registry-state-v1`.
#[test]
fn s9a_08_state_digest_golden() {
    let registry = golden_registry();
    let digest = registry_digest(&registry).unwrap();
    let parts = registry_parts(&registry).unwrap();
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    assert_eq!(REGISTRY_STATE_DOMAIN, "azlin-registry-state-v1");
    assert_eq!(digest, hash48(REGISTRY_STATE_DOMAIN, &parts));

    let account = registry
        .accounts_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0)
        .account;
    assert_eq!(ACCOUNT_STATE_DOMAIN, "azlin-account-state-v1");
    assert_eq!(
        (
            hex(digest.as_bytes()),
            hex(account_digest(&registry, &account).unwrap().as_bytes())
        ),
        (
            GOLDEN_REGISTRY_DIGEST.to_string(),
            GOLDEN_ACCOUNT_DIGEST.to_string()
        ),
        "the golden digests changed (registry, account)"
    );
    // an empty registry has a digest too, and it is not the golden one
    let empty = registry_digest(&MemRegistry::new()).unwrap();
    assert_ne!(empty, digest);
    // the domains separate the two digests: an account digest is not a registry digest
    assert_ne!(ACCOUNT_STATE_DOMAIN, REGISTRY_STATE_DOMAIN);
}

/// The digests of the rows beside an account stand behind the one of its own tables, each behind its number. An account without such rows has
/// nothing there, so the golden values say nothing about the numbers. Here the account has an entry in its team log and a link.
#[test]
fn the_rows_beside_an_account_stand_behind_their_numbers() {
    let mut registry = golden_registry();
    let account = AccountId::from_bytes([0x11; 16]);
    let link = example::link(
        example::none_set(Audience::Anyone),
        LinkKind::File,
        example::parts(Vec::new()),
    );
    registry
        .commit(&[
            Change::AddEntry(first_entry(account)),
            Change::PutShareRow(ShareRowOf {
                account,
                fact: ShareFact::Link(link),
            }),
        ])
        .unwrap();
    let own = account_digest(&registry, &account).unwrap();
    let entries = entries_digest(&registry, &account).unwrap().unwrap();
    let shares = share_rows_digest(&registry, &account).unwrap().unwrap();
    let parts = registry_parts(&registry).unwrap();
    let expected: [&[u8]; 8] = [
        &[1],
        account.as_bytes(),
        own.as_bytes(),
        &[3],
        entries.as_bytes(),
        &[6],
        shares.as_bytes(),
        &[0],
    ];
    assert_eq!(parts[..expected.len()], expected);
}

/// S9A-09 `digest_is_insertion_order_independent_and_field_sensitive`: the same rows put in 20 seeded
/// random orders give one digest.
#[test]
fn s9a_09_digest_is_insertion_order_independent() {
    let expected = registry_digest(&golden_registry()).unwrap();
    let mut rng = SeededRng::new(9);
    let all = golden_changes();
    // the log lines of an account keep their order (it is part of the state); the rest is shuffled
    let (logs, others): (Vec<Change>, Vec<Change>) = all
        .into_iter()
        .partition(|c| matches!(c, Change::AppendLog(_)));
    for round in 0..20 {
        let mut shuffled = others.clone();
        rng.shuffle(&mut shuffled);
        let mut registry = MemRegistry::new();
        // the logs go in at a random point among the others
        let cut = rng.below(shuffled.len() as u64 + 1) as usize;
        let tail = shuffled.split_off(cut);
        registry.commit(&shuffled).unwrap();
        registry.commit(&logs).unwrap();
        registry.commit(&tail).unwrap();
        assert_eq!(
            registry_digest(&registry).unwrap(),
            expected,
            "order {round}"
        );
    }
    // one row at a time, each in its own commit, is the same state
    let mut one_by_one = MemRegistry::new();
    for change in golden_changes() {
        one_by_one.commit(std::slice::from_ref(&change)).unwrap();
    }
    assert_eq!(registry_digest(&one_by_one).unwrap(), expected);
    // the order of a log IS part of the state
    let mut reversed = MemRegistry::new();
    let mut changes = golden_changes();
    changes.reverse();
    reversed.commit(&changes).unwrap();
    assert_ne!(
        registry_digest(&reversed).unwrap(),
        expected,
        "the log lines were appended in the other order"
    );
}

/// Every field of every row, and of the nested policy and app facts, changes the digest when it
/// changes; every column of the registry's tables names a field that was exercised.
#[test]
fn s9a_09_digest_is_field_sensitive() {
    let golden = golden_registry();
    let base = registry_digest(&golden).unwrap();
    let mut seen: BTreeSet<(&'static str, &'static str)> = BTreeSet::new();
    let mut count = 0;
    for_each_field_mutation(&golden, |table, field, mutated| {
        let digest = registry_digest(&mutated).unwrap();
        if field == "account" && table == "reg_member" {
            // DRIFT X-DELTA-W1S9A-18: a member row is keyed by (account, member): with another account
            // it is ANOTHER row, under an account that has no account row here, and a row of an account
            // that does not exist is outside the registry digest (S9i's invariants refuse such a row).
            // A device is keyed by its own id: with another account it MOVES, and its old
            // account's digest changes.
            assert_eq!(
                digest, base,
                "{table}.{field}: an orphan row is outside the digest"
            );
        } else {
            assert_ne!(
                digest, base,
                "{table}.{field}: a field that is no part of the digest"
            );
        }
        seen.insert((table, field));
        count += 1;
    })
    .unwrap();
    assert!(count >= 100, "only {count} mutations ran");

    let expected: Vec<(&str, &str, &[&str])> = vec![
        ("reg_account", "", AccountRow::FIELDS),
        ("reg_member", "", MemberRow::FIELDS),
        ("reg_device", "", DeviceRow::FIELDS),
        ("reg_revocation", "", RevocationRow::FIELDS),
        ("reg_key_epoch", "", KeyEpochRow::FIELDS),
        ("reg_account", "policy.core", PolicyCore::FIELDS),
        ("reg_member", "app", AppFacts::FIELDS),
        ("reg_device", "last_given", LastGiven::FIELDS),
    ];
    for (table, _nested, fields) in expected {
        for field in fields {
            assert!(
                seen.contains(&(table, *field)),
                "{table}.{field} was not mutated"
            );
        }
    }
    // the columns of the tables line up with the mutated fields
    for (table, columns) in [
        ("reg_account", AccountRow::COLUMN_FIELDS),
        ("reg_member", MemberRow::COLUMN_FIELDS),
        ("reg_device", DeviceRow::COLUMN_FIELDS),
        ("reg_revocation", RevocationRow::COLUMN_FIELDS),
        ("reg_key_epoch", KeyEpochRow::COLUMN_FIELDS),
    ] {
        for (column, field) in columns {
            assert!(
                seen.contains(&(table, *field)),
                "{table}.{column} (field {field}) is not in the digest"
            );
        }
    }

    // the log lines: each field of a line changes the digest
    let account = golden
        .accounts_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0)
        .account;
    let line = LogLine {
        account,
        at: DayStart::of(UnixTime::from_secs(1_800_000_000)),
        action: LogAction::Ban,
        by: None,
        detail: SmallText::new("x").unwrap(),
    };
    let with_line = |line: &LogLine| {
        let mut registry = golden.clone();
        registry.seed(&[Change::AppendLog(line.clone())]);
        registry_digest(&registry).unwrap()
    };
    let base_line = with_line(&line);
    assert_ne!(base_line, base, "a new line is part of the digest");
    for (field, changed) in line.field_mutations() {
        if field == "account" {
            continue;
        }
        assert_ne!(with_line(&changed), base_line, "LogLine.{field}");
    }
    let other_account_line = LogLine {
        account: AccountId::from_bytes([0x66; 16]),
        ..line.clone()
    };
    assert_ne!(with_line(&other_account_line), base_line, "LogLine.account");

    // the replicated key state: anchors and voters
    let mut registry = golden.clone();
    registry.seed(&[Change::PutVoters(
        VoterSet::new(vec![VoterId::new(9)]).unwrap(),
    )]);
    assert_ne!(registry_digest(&registry).unwrap(), base);
    let edits: [fn(&mut crate::base::AnchorSet); 7] = [
        |a| a.from = from_map(7),
        |a| a.payments[0].public = filler_signer(0),
        |a| a.operator[0].not_after = None,
        |a| a.identity[0].0 = crate::base::MetaGroupId::new(4),
        |a| a.identity[0].1.not_before = UnixTime::from_secs(5),
        |a| a.payments[0].revoked_from = Some(UnixTime::from_secs(5)),
        |a| a.operator[0].revoked_from = None,
    ];
    for edit in edits {
        let mut anchors = golden.anchors().unwrap();
        edit(&mut anchors);
        let mut registry = golden.clone();
        registry.seed(&[Change::PutAnchors(anchors)]);
        assert_ne!(registry_digest(&registry).unwrap(), base);
    }
    // a removed row is a change too
    let mut registry = golden.clone();
    let revocation = golden
        .revocations_page(None, PageLimit::ONE)
        .unwrap()
        .remove(0);
    registry.seed(&[Change::DeleteRevocation(revocation.subject)]);
    assert_ne!(registry_digest(&registry).unwrap(), base);
}

/// The digest of account A does not change when account B changes (and the registry digest does).
#[test]
fn s9a_09_account_digest_is_isolated() {
    let mut fixture = Fixture::business(1, 2);
    let a = fixture.account;
    // a second account B with a member and a device
    let b = AccountId::from_bytes([0xb0; 16]);
    let owner_b = MemberId::from_bytes([0xb1; 16]);
    let changes = vec![
        Change::PutAccount(fixture.account_row(b, crate::base::AccountKind::Family)),
        Change::PutMember(fixture.member_row(
            b,
            owner_b,
            crate::base::AccountRole::Owner,
            crate::MemberState::Active,
        )),
    ];
    fixture.reg.seed(&changes);
    fixture.add_device(b, owner_b, crate::DeviceState::Active);
    let digest_a = account_digest(&fixture.reg, &a).unwrap();
    let digest_b = account_digest(&fixture.reg, &b).unwrap();
    let registry = registry_digest(&fixture.reg).unwrap();
    assert_ne!(digest_a, digest_b);

    // change B in every way a row can change: A's digest stays, B's and the registry's move
    let mut edited = fixture.reg.clone();
    let mut row_b = edited.account(&b).unwrap().unwrap();
    row_b.seats += 1;
    edited.seed(&[Change::PutAccount(row_b)]);
    let new_device = fixture.device_row(
        b,
        owner_b,
        crate::base::DeviceId::from_bytes([0xb2; 16]),
        crate::DeviceState::Active,
    );
    edited.seed(&[Change::PutDevice(new_device)]);
    edited.seed(&[Change::AppendLog(LogLine {
        account: b,
        at: DayStart::of(UnixTime::from_secs(1_800_000_000)),
        action: LogAction::BanLocked,
        by: None,
        detail: SmallText::empty(),
    })]);
    assert_eq!(
        account_digest(&edited, &a).unwrap(),
        digest_a,
        "A did not change"
    );
    assert_ne!(account_digest(&edited, &b).unwrap(), digest_b);
    assert_ne!(registry_digest(&edited).unwrap(), registry);
    // and the other way round
    let mut edited = fixture.reg.clone();
    let mut row_a = edited.account(&a).unwrap().unwrap();
    row_a.links_disabled = true;
    edited.seed(&[Change::PutAccount(row_a)]);
    assert_eq!(account_digest(&edited, &b).unwrap(), digest_b);
    assert_ne!(account_digest(&edited, &a).unwrap(), digest_a);
    // an account that does not exist has a digest that no existing account has
    let absent = account_digest(&fixture.reg, &AccountId::from_bytes([0xee; 16])).unwrap();
    assert_ne!(absent, digest_a);
    assert_ne!(absent, digest_b);
    assert_eq!(
        absent,
        account_digest(&MemRegistry::new(), &AccountId::from_bytes([0xee; 16])).unwrap()
    );
    // the digest reads through a registry view: an overlay digests like a committed store
    let mut overlay = crate::Overlay::new(&fixture.reg);
    let mut row_a = fixture.reg.account(&a).unwrap().unwrap();
    row_a.seats += 5;
    overlay.push(&[Change::PutAccount(row_a.clone())]);
    let mut committed = fixture.reg.clone();
    committed.seed(&[Change::PutAccount(row_a)]);
    assert_eq!(
        registry_digest(&overlay).unwrap(),
        registry_digest(&committed).unwrap()
    );
}

//! The rows of the paid plans that wait for the first who shows their secret.

use azlin_regbase::{AccountId, DayStart, LogIndex, MetaGroupId, SignedBytes};
use azlin_seams::Hash48;

use crate::account::{sweep_invitations, InvitationSweep};
use crate::apply::{ApplyCtx, Sure};
use crate::digest::registry_digest;
use crate::rows::InvitationRow;
use crate::store::{Overlay, PageLimit, RegistryRead, RegistryStore};
use crate::testkit::{for_each_field_mutation, golden_registry};
use crate::{Change, MemRegistry, StoreError};

fn day(n: u64) -> DayStart {
    DayStart::of(azlin_keys::UnixTime::from_secs(1_800_000_000 + n * 86_400))
}

fn hash(n: u8) -> Hash48 {
    Hash48::from_bytes([n; 48])
}

/// Invitation `n`, which nobody has used and which is over from day `until` on.
fn open(n: u8, until: u64) -> InvitationRow {
    InvitationRow {
        secret_hash: hash(n),
        signed: SignedBytes::new(vec![n; 9]).unwrap(),
        used_by: None,
        over_from: day(until),
    }
}

fn registry(rows: &[InvitationRow]) -> MemRegistry {
    let mut registry = MemRegistry::new();
    let changes: Vec<Change> = rows.iter().cloned().map(Change::PutInvitation).collect();
    registry.commit(&changes).unwrap();
    registry
}

fn sweep(registry: &mut MemRegistry, today: DayStart, most: usize) -> InvitationSweep {
    let ctx = ApplyCtx::new(
        MetaGroupId::FIRST,
        LogIndex::new(1),
        today.start(),
        Sure::Agreed,
    );
    let swept = sweep_invitations(registry, &ctx, PageLimit::new(most).unwrap()).unwrap();
    registry.commit(&swept.changes).unwrap();
    swept.reply
}

/// Somebody who tries a used secret a second time hears that it was used, up to the last day. So the row
/// stays until then, and goes away on the day on which the paper is over.
#[test]
fn a_used_invitation_stays_until_its_last_day_is_over() {
    let mut row = open(1, 5);
    row.used_by = Some(AccountId::from_bytes([3; 16]));
    let mut registry = registry(&[row.clone()]);
    let none = InvitationSweep {
        gone: 0,
        more: false,
    };
    assert_eq!(sweep(&mut registry, day(4), 10), none);
    assert_eq!(registry.invitation(&hash(1)), Ok(Some(row)));
    assert_eq!(sweep(&mut registry, day(5), 10).gone, 1);
    assert_eq!(registry.invitation(&hash(1)), Ok(None));
}

#[test]
fn the_oldest_go_first_and_never_more_than_the_limit() {
    let mut registry = registry(&[open(1, 3), open(2, 2), open(3, 9), open(4, 2)]);
    let two = PageLimit::new(2).unwrap();
    let over = registry.invitations_over(day(4), two);
    assert_eq!(over, Ok(vec![hash(2), hash(4)]));
    let full = InvitationSweep {
        gone: 2,
        more: true,
    };
    assert_eq!(sweep(&mut registry, day(4), 2), full);
    let rest = InvitationSweep {
        gone: 1,
        more: false,
    };
    assert_eq!(sweep(&mut registry, day(4), 2), rest);
    let left = registry.invitations_page(None, PageLimit::MAX).unwrap();
    assert_eq!(left, vec![open(3, 9)]);
}

/// The first entry of a team log and an order behind it in the same batch: the second one sees that the
/// secret was used, although no transaction has ended yet.
#[test]
fn an_order_sees_what_the_one_before_it_did_to_an_invitation() {
    let base = registry(&[open(1, 3), open(2, 2), open(5, 4)]);
    let mut used = open(1, 3);
    used.used_by = Some(AccountId::from_bytes([3; 16]));
    let changes = [
        Change::PutInvitation(used.clone()),
        Change::DeleteInvitation(hash(2)),
        Change::PutInvitation(open(3, 1)),
    ];
    let mut over = Overlay::new(&base);
    over.push(&changes);
    assert_eq!(over.invitation(&hash(1)), Ok(Some(used)));
    assert_eq!(over.invitation(&hash(2)), Ok(None));
    assert_eq!(over.invitation(&hash(5)), Ok(Some(open(5, 4))));

    let mut written = base.clone();
    written.commit(&changes).unwrap();
    for limit in [1, 2, 10] {
        let limit = PageLimit::new(limit).unwrap();
        for after in [None, Some(hash(1)), Some(hash(3))] {
            let page = over.invitations_page(after.as_ref(), limit);
            assert_eq!(page, written.invitations_page(after.as_ref(), limit));
        }
        for n in 0..6 {
            let list = over.invitations_over(day(n), limit);
            assert_eq!(list, written.invitations_over(day(n), limit));
        }
    }
    let nothing: Result<Vec<Hash48>, StoreError> = Ok(Vec::new());
    assert_eq!(over.invitations_over(day(0), PageLimit::MAX), nothing);
}

/// Two servers that disagree about who used an invitation have to notice it.
#[test]
fn every_field_of_an_invitation_is_in_the_digest_of_the_registry() {
    let mut registry = golden_registry();
    let without = registry_digest(&registry).unwrap();
    registry
        .commit(&[Change::PutInvitation(open(1, 3))])
        .unwrap();
    let base = registry_digest(&registry).unwrap();
    assert_ne!(base, without);
    let mut fields = Vec::new();
    for_each_field_mutation(&registry, |table, field, changed| {
        if table == "reg_invitation" {
            assert_ne!(registry_digest(&changed).unwrap(), base, "{field}");
            fields.push(field);
        }
    })
    .unwrap();
    assert_eq!(fields, InvitationRow::FIELDS);
}

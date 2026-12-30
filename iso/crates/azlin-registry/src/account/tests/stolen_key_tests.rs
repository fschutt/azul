//! What a plan is worth that was signed with a stolen key of the payments service.
//!
//! The operator revokes the key from some second on. From then on no paper of it is taken any more. These
//! tests are about the paper that is in the row of an account already.

use azlin_cluster_map::fixture::{even, grid, map_key, vouched};
use azlin_cluster_map::map::Rule;
use azlin_cluster_map::sign::MapMemory;
use azlin_creds::{SeedSigner, Signer};
use azlin_regbase::{AccountKind, AnchorSet, KeyWindow, LeaderTime};

use super::support::{account_id, at, day, facts, paper_of, Paper, World};
use crate::account::{AccountOutcome, AccountRefusal, AccountWrite};
use crate::cluster_rows::{RevokedKeys, TakenMap};
use crate::store::Change;
use crate::testkit::{from_map, signing_key};

/// The key that is stolen, and the one that the service has after it.
fn keys() -> (SeedSigner, SeedSigner) {
    let key = |n| SeedSigner::new(signing_key(n));
    (key(0x51), key(0x52))
}

/// The keys of a map in which `old` is revoked from `since` on.
fn anchors(old: &SeedSigner, new: &SeedSigner, since: Option<LeaderTime>) -> AnchorSet {
    let window = |key: &SeedSigner, revoked_from| KeyWindow {
        public: key.public(),
        not_before: at(0, 0),
        not_after: None,
        revoked_from,
    };
    AnchorSet {
        payments: vec![window(old, since), window(new, None)],
        from: from_map(5),
        ..AnchorSet::default()
    }
}

/// Anna's paper `version`, signed by `key` on day `issued`.
fn put(world: &mut World, key: &SeedSigner, issued: u64, mut paper: Paper) -> AccountOutcome {
    paper.issued_at = day(issued);
    let signed = paper_of(key, &paper, issued);
    let signed = world.ver.teach_bytes(signed, paper.clone());
    world.put_signed(paper.whom, signed, at(issued, 0)).reply
}

fn written(outcome: AccountOutcome) -> Option<AccountWrite> {
    match outcome {
        AccountOutcome::Done(reply) => Some(reply.write),
        AccountOutcome::Stale { .. } | AccountOutcome::Refused(_) => None,
    }
}

/// Anna has an honest plan with version 7. The thief signs another one for her on day 10. The operator
/// revokes the key from the afternoon of day 10 on.
fn after_the_theft(change: impl FnOnce(&mut Paper)) -> (World, SeedSigner) {
    let (old, new) = keys();
    let mut world = World::new();
    let trusted = anchors(&old, &new, None);
    world.reg.seed(&[Change::PutAnchors(trusted)]);
    let account = account_id(1);
    let honest = put(&mut world, &old, 1, facts(account, 7));
    assert_eq!(written(honest), Some(AccountWrite::Created));
    let mut forged = facts(account, 8);
    change(&mut forged);
    assert_eq!(
        written(put(&mut world, &old, 10, forged)),
        Some(AccountWrite::Updated)
    );
    let revoked = anchors(&old, &new, Some(at(10, 50_000)));
    world.reg.seed(&[Change::PutAnchors(revoked)]);
    (world, new)
}

/// Whatever the thief wrote into the paper, the next honest one counts: also one with a lower version, with
/// the same version, and one for a smaller kind of account.
#[test]
fn after_a_stolen_payments_key_the_next_honest_paper_counts() {
    let account = account_id(1);
    let forgeries: [fn(&mut Paper); 3] = [
        |paper| paper.version = u64::MAX,
        |paper| paper.kind = AccountKind::Business,
        |paper| paper.seats = 1_000,
    ];
    for forge in forgeries {
        let (mut world, new) = after_the_theft(forge);
        // until then she keeps what she has
        let kept = world.account(&account);
        world.sweep(at(11, 0), 20);
        assert_eq!(world.account(&account), kept);

        let honest = facts(account, 8);
        assert_eq!(
            written(put(&mut world, &new, 12, honest.clone())),
            Some(AccountWrite::Updated)
        );
        let row = world.account(&account);
        assert_eq!(
            (row.kind, row.seats, row.entitlement_version),
            (honest.kind, honest.seats, 8)
        );
        // and this one holds an older one back again
        assert_eq!(
            put(&mut world, &new, 13, facts(account, 7)),
            AccountOutcome::Stale { current: 8 }
        );
    }
}

/// The key was stolen on day 10. What the service signed with it on day 9 is honest, and its version still
/// holds an older paper back.
#[test]
fn a_paper_from_the_day_before_the_theft_keeps_its_version() {
    let (old, new) = keys();
    let account = account_id(1);
    let mut world = World::new();
    let mut team = facts(account, 7);
    team.kind = AccountKind::Team;
    assert!(written(put(&mut world, &old, 9, team)).is_some());
    let revoked = anchors(&old, &new, Some(at(10, 0)));
    world.reg.seed(&[Change::PutAnchors(revoked)]);
    assert_eq!(
        put(&mut world, &new, 12, facts(account, 6)),
        AccountOutcome::Stale { current: 7 }
    );
    assert_eq!(
        put(&mut world, &new, 12, facts(account, 8)),
        AccountOutcome::Refused(AccountRefusal::KindGoesDown)
    );
}

/// The next signed map does not name the stolen key any more. The list beside the map still has it.
#[test]
fn a_stolen_key_that_no_map_names_any_more_is_still_a_stolen_one() {
    let (mut world, new) = after_the_theft(|paper| paper.version = u64::MAX);
    let (old, _) = keys();
    let mut revoked = RevokedKeys::default();
    revoked.learn(&anchors(&old, &new, Some(at(10, 50_000))));
    let mut named = anchors(&old, &new, None);
    named.payments.remove(0);
    let map = grid(1, 4, 1, Rule::ONE_SERVER, even);
    let row = map_key(1).sign(&map).expect("a signature");
    world.reg.seed(&[
        Change::PutAnchors(named),
        Change::PutTakenMap(TakenMap {
            memory: MapMemory::of(&row, &map),
            revoked,
        }),
    ]);
    let honest = facts(account_id(1), 8);
    assert_eq!(
        written(put(&mut world, &new, 12, honest)),
        Some(AccountWrite::Updated)
    );
}

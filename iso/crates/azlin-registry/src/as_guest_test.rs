//! In which spaces of other accounts somebody is a guest, in the store and in the dry run before it.

use azlin_guest_proof::testkit::Company;
use azlin_spaces::{Deletes, Grant, GrantRole, GrantState, Payer, Source};

use super::*;
use crate::dispatch::guests::tests::{alices, as_guest, doras, Bed, BOB, DORA, FRED};
use crate::store::{Change, Overlay, RegistryRead, RegistryStore};

fn folder(n: u16) -> SpaceId {
    let mut id = [0x77; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    SpaceId::from_bytes(id)
}

fn grant(of: &Company, n: u16, grantee: Grantee, state: GrantState) -> Change {
    let grant = Grant {
        grantee,
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(azlin_seams::ChainSeq::new(2)),
        state,
        added_at: of.now(),
        removed_at: match state {
            GrantState::Active => None,
            GrantState::Revoked => Some(of.now()),
        },
    };
    Change::PutSpaceRow(SpaceRowOf {
        account: of.account(),
        fact: SpaceFact::Grant(folder(n), grant),
    })
}

fn page(
    rows: &impl RegistryRead,
    who: Grantee,
    after: Option<SpaceId>,
    limit: PageLimit,
) -> Vec<SpaceId> {
    let Grantee::External { account, member } = who else {
        panic!("not somebody of another account");
    };
    rows.spaces_as_guest(&account, &member, after.as_ref(), limit)
        .expect("the store answers")
}

/// Dora is a guest in every second one of 2,600 folders, which are more than two of the largest pages. In one step she is taken out of a third of
/// them and let into some others. The leader sees the same before the commit as everybody after it.
#[test]
fn the_dry_run_finds_the_spaces_of_after_the_commit() {
    let (ours, theirs) = (alices(), doras());
    let dora = as_guest(&theirs, DORA);
    let mut bed = Bed::new(&[&ours, &theirs]);
    let all = 0..2_600_u16;
    for n in all.clone() {
        bed.has_folder(&ours, folder(n));
    }
    let active = GrantState::Active;
    let before: Vec<Change> = all
        .clone()
        .step_by(2)
        .map(|n| grant(&ours, n, dora, active))
        .collect();
    bed.fx.reg.seed(&before);

    let ended = all.clone().step_by(3);
    let ended = ended.map(|n| grant(&ours, n, dora, GrantState::Revoked));
    let begun = all.clone().filter(|n| n % 3 == 1);
    let begun = begun.map(|n| grant(&ours, n, dora, active));
    let step: Vec<Change> = ended.chain(begun).collect();
    let mut after = bed.fx.reg.clone();
    after.commit(&step).expect("a good step");
    let mut dry = Overlay::new(&bed.fx.reg);
    dry.push(&step);

    let expected: Vec<SpaceId> = all
        .filter(|n| n % 3 == 1 || (n % 2 == 0 && n % 3 != 0))
        .map(folder)
        .collect();
    let whole = |rows: &dyn Fn(Option<SpaceId>) -> Vec<SpaceId>| {
        let mut found: Vec<SpaceId> = Vec::new();
        loop {
            let page = rows(found.last().copied());
            if page.is_empty() {
                break found;
            }
            found.extend(page);
        }
    };
    assert_eq!(
        whole(&|from| page(&after, dora, from, PageLimit::MAX)),
        expected
    );
    assert_eq!(
        whole(&|from| page(&dry, dora, from, PageLimit::MAX)),
        expected
    );
    for limit in [1, 2, 7, 999] {
        let limit = PageLimit::new(limit).expect("more than none");
        for from in [None, Some(0), Some(1), Some(998), Some(2_595), Some(9_999)] {
            let from = from.map(folder);
            assert_eq!(
                page(&dry, dora, from, limit),
                page(&after, dora, from, limit),
                "{from:?}, {limit:?}"
            );
        }
    }
}

/// People whose numbers lie on both sides of hers, and the same number in another account.
#[test]
fn nobody_finds_the_spaces_of_somebody_else() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = Bed::new(&[&ours, &theirs]);
    let state = GrantState::Active;
    let inside = Grantee::Member(azlin_guest_proof::testkit::member(BOB));
    let rows = [
        (1, as_guest(&theirs, DORA)),
        (2, as_guest(&theirs, FRED)),
        (3, as_guest(&theirs, DORA - 1)),
        (4, as_guest(&ours, DORA)),
        (5, inside),
    ];
    for (n, who) in rows {
        bed.has_folder(&ours, folder(n));
        bed.fx.reg.seed(&[grant(&ours, n, who, state)]);
    }
    for (n, who) in &rows[..4] {
        let found = page(&bed.fx.reg, *who, None, PageLimit::MAX);
        assert_eq!(found, [folder(*n)], "{who:?}");
    }
    // Bob has a right in a space of his own account, so he is no guest there
    let bob = page(&bed.fx.reg, as_guest(&ours, BOB), None, PageLimit::MAX);
    assert_eq!(bob, []);
}

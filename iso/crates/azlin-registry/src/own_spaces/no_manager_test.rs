//! Which spaces of Alice's company nobody takes care of, with the logs of two companies as their servers keep them.

use azlin_creds::{Scope, Scopes};
use azlin_guest_proof::testkit::{group, invitation, member, Company};
use azlin_seams::ChainSeq;
use azlin_spaces::{Deletes, GrantRole, GrantState, Payer, Source};
use azlin_teamlog::{AppName, AppSpec, Op, Role};
use azlin_wire::limits::SPACES_MOST;
use azlin_wire::verbs::SpaceIs;

use super::*;
use crate::check::{Known, Reach};
use crate::dispatch::guests::tests::{
    alices, as_guest, doras, Bed, ALICE, BOB, CARL, DIARY, DORA, ERIN, EUROPE, PHOTOS,
};
use crate::testkit::FaultyRead;

/// Everybody in "europe" takes care of it.
const CONTRACTS: SpaceId = SpaceId::from_bytes([0x53; 16]);

/// Alice's company with three folders. Bob takes care of the photos, and Carl and Dora of the other company write there. The diary is
/// Erin's alone. Carl is in "sales", so he is the only one in "europe".
fn folders(ours: &Company, theirs: &Company) -> Bed {
    let mut bed = Bed::new(&[ours, theirs]);
    for space in [PHOTOS, DIARY, CONTRACTS] {
        bed.has_folder(ours, space);
    }
    bed.has_rows(ours, ALICE);
    let person = |n| Grantee::Member(member(n));
    for (space, who, role) in [
        (PHOTOS, person(BOB), GrantRole::Manager),
        (PHOTOS, person(CARL), GrantRole::Editor),
        (PHOTOS, as_guest(theirs, DORA), GrantRole::Editor),
        (DIARY, person(ERIN), GrantRole::Manager),
        (CONTRACTS, Grantee::Group(group(EUROPE)), GrantRole::Manager),
    ] {
        gives(&mut bed, ours, (space, who), role, GrantState::Active);
    }
    bed
}

fn gives(
    bed: &mut Bed,
    ours: &Company,
    (space, grantee): (SpaceId, Grantee),
    role: GrantRole,
    state: GrantState,
) {
    let grant = Grant {
        grantee,
        role,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state,
        added_at: bed.now,
        removed_at: match state {
            GrantState::Active => None,
            GrantState::Revoked => Some(bed.now),
        },
    };
    bed.fact(ours, SpaceFact::Grant(space, grant));
}

fn asks(bed: &Bed, known: &Known, without: Option<u8>, after: Option<SpaceId>) -> WithoutManager {
    let asker = Asker::Known(Box::new(known.clone()));
    let without = without.map(member);
    let rows = &bed.fx.reg;
    without_manager(rows, &bed.teams, &asker, without, after, bed.now).expect("the store answers")
}

/// What Alice hears. It fits into one part.
fn alice_hears(bed: &Bed, ours: &Company, without: Option<u8>) -> Vec<(SpaceId, Others)> {
    match asks(bed, &bed.credential(ours, ALICE), without, None) {
        WithoutManager::Part {
            spaces,
            rest: SpacesRest::End,
        } => spaces.iter().map(|one| (one.space, one.others)).collect(),
        other => panic!("no whole list: {other:?}"),
    }
}

/// Erin leaves the company. Alice asks before that, and finds the diary that nobody else can open. Then Erin has left and nobody has done
/// anything about it, and the diary is still found.
#[test]
fn a_folder_without_a_manager_is_found_before_and_after_she_leaves() {
    let (mut ours, theirs) = (alices(), doras());
    let mut bed = folders(&ours, &theirs);
    assert_eq!(alice_hears(&bed, &ours, None), []);

    let diary = (DIARY, Others::Nobody);
    let photos = (PHOTOS, Others::SomebodyIsIn);
    assert_eq!(alice_hears(&bed, &ours, Some(ERIN)), [diary]);
    assert_eq!(alice_hears(&bed, &ours, Some(BOB)), [photos]);
    // The whole group has the role, and Carl is the only one in it.
    let contracts = (CONTRACTS, Others::Nobody);
    assert_eq!(alice_hears(&bed, &ours, Some(CARL)), [contracts]);
    // A question changes who is there for nobody.
    assert_eq!(alice_hears(&bed, &ours, None), []);

    let member = member(ERIN);
    ours.adds(ALICE, &[], Op::MemberRemove { member });
    bed.reads(&ours);
    assert_eq!(alice_hears(&bed, &ours, None), [diary]);
    assert_eq!(alice_hears(&bed, &ours, Some(BOB)), [photos, diary]);
}

/// Bob is suspended. He can take care of nothing until he is back.
#[test]
fn who_is_suspended_takes_care_of_nothing() {
    let (mut ours, theirs) = (alices(), doras());
    let mut bed = folders(&ours, &theirs);
    let member = member(BOB);
    ours.adds(ALICE, &[], Op::MemberSuspend { member });
    bed.reads(&ours);
    let photos = (PHOTOS, Others::SomebodyIsIn);
    assert_eq!(alice_hears(&bed, &ours, None), [photos]);
}

/// Carl is out of the photos, so only Dora is left beside Bob. She can open them as long as her own company has her. Also as their manager she is not the one
/// who takes care of them: Alice can name somebody of the own company, and hears that she should.
#[test]
fn a_guest_can_open_a_space_and_does_not_take_care_of_it() {
    let (ours, mut theirs) = (alices(), doras());
    let mut bed = folders(&ours, &theirs);
    let carl = (PHOTOS, Grantee::Member(member(CARL)));
    let (editor, manager) = (GrantRole::Editor, GrantRole::Manager);
    gives(&mut bed, &ours, carl, editor, GrantState::Revoked);
    let without_bob = |bed: &Bed| alice_hears(bed, &ours, Some(BOB));
    assert_eq!(without_bob(&bed), [(PHOTOS, Others::SomebodyIsIn)]);

    let dora = (PHOTOS, as_guest(&theirs, DORA));
    gives(&mut bed, &ours, dora, manager, GrantState::Active);
    assert_eq!(without_bob(&bed), [(PHOTOS, Others::SomebodyIsIn)]);

    let member = member(DORA);
    theirs.adds(ALICE, &[], Op::MemberRemove { member });
    bed.reads(&theirs);
    assert_eq!(without_bob(&bed), [(PHOTOS, Others::Nobody)]);
}

/// A program that sorts the photos manages them beside Bob, and it reads the diary too. Nobody can ask a program to let somebody in, and it opens
/// a file for nobody. So Alice hears of both folders as if it were not there.
#[test]
fn a_program_takes_care_of_nothing_and_opens_nothing_for_anybody() {
    const SORTER: u8 = 9;
    let (mut ours, theirs) = (alices(), doras());
    let program = AppSpec {
        scopes: [AppName::new("photos").expect("a short name")].into(),
        expires_at: None,
    };
    let Op::MemberInvite {
        member: its_number,
        role,
        invite_hash,
        groups,
        ..
    } = invitation(SORTER, Role::Member, [].into())
    else {
        panic!("an invitation");
    };
    let invitation = Op::MemberInvite {
        member: its_number,
        kind: MemberKind::App,
        role,
        invite_hash,
        groups,
        app: Some(program),
    };
    ours.adds(ALICE, &[], invitation);
    ours.adds(SORTER, &[ALICE], ours.join(SORTER, SORTER));
    let mut bed = folders(&ours, &theirs);
    let sorter = Grantee::Member(its_number);
    let active = GrantState::Active;
    gives(
        &mut bed,
        &ours,
        (PHOTOS, sorter),
        GrantRole::Manager,
        active,
    );
    gives(&mut bed, &ours, (DIARY, sorter), GrantRole::Viewer, active);

    let photos = (PHOTOS, Others::SomebodyIsIn);
    let diary = (DIARY, Others::Nobody);
    assert_eq!(alice_hears(&bed, &ours, Some(BOB)), [photos]);
    assert_eq!(alice_hears(&bed, &ours, Some(ERIN)), [diary]);
}

/// Bob takes care of the photos and is no administrator. The list says something about the whole company, so he does not hear it.
#[test]
fn only_an_owner_or_an_administrator_hears_it() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = folders(&ours, &theirs);
    bed.has_rows(&ours, BOB);
    bed.has_rows(&theirs, DORA);
    let bob = bed.credential(&ours, BOB);
    assert_eq!(asks(&bed, &bob, None, None), WithoutManager::NoRole);
    let dora = bed.credential(&theirs, DORA);
    assert_eq!(asks(&bed, &dora, None, None), WithoutManager::NoRole);

    // Somebody who is coming back with the paper of the owner has no device yet.
    let smaller = WithoutManager::MayNot(May::Smaller);
    let mut back = bed.credential(&ours, ALICE);
    back.who.device = None;
    back.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    assert_eq!(asks(&bed, &back, None, None), smaller);
    for asker in [Asker::Stranger, Asker::OtherNode] {
        let said = without_manager(&bed.fx.reg, &bed.teams, &asker, None, None, bed.now);
        assert_eq!(said, Ok(smaller.clone()));
    }
}

/// Each row that cannot be read is an error, wherever it stands on the way. An administrator who hears a shorter list lets Erin go, and the diary
/// is lost.
#[test]
fn a_store_that_cannot_read_gives_no_shorter_list() {
    let (ours, theirs) = (alices(), doras());
    let bed = folders(&ours, &theirs);
    let alice = Asker::Known(Box::new(bed.credential(&ours, ALICE)));
    // Then Dora is looked up too.
    let without = Some(member(BOB));
    let asks =
        |rows: &dyn RegistryRead| without_manager(rows, &bed.teams, &alice, without, None, bed.now);
    let whole = asks(&bed.fx.reg).expect("it answers");
    let mut failed = 0;
    for nth in 1.. {
        match asks(&FaultyRead::new(&bed.fx.reg, nth)) {
            Err(_) => failed += 1,
            Ok(said) => {
                assert_eq!(
                    said, whole,
                    "read {nth} failed, and the list is another one"
                );
                break;
            }
        }
    }
    assert!(failed > 5, "only {failed} reads");
}

/// 1,001 folders in which nobody is any more. The last one is archived.
#[test]
fn a_long_list_comes_in_parts() {
    let ours = alices();
    let mut bed = Bed::new(&[&ours]);
    bed.has_rows(&ours, ALICE);
    let most = u16::try_from(SPACES_MOST).expect("a small number");
    let folder = |n: u16| {
        let mut id = [0x30; 16];
        id[..2].copy_from_slice(&n.to_be_bytes());
        SpaceId::from_bytes(id)
    };
    for n in 0..=most {
        bed.has_folder(&ours, folder(n));
    }
    bed.is_archived(&ours, folder(most));
    let alice = bed.credential(&ours, ALICE);
    let WithoutManager::Part { spaces, rest } = asks(&bed, &alice, None, None) else {
        panic!("Alice may ask");
    };
    let SpacesRest::More { after } = rest else {
        panic!("there is one more");
    };
    assert_eq!(spaces.len(), usize::from(most));
    let last = spaces.last().map(|one| one.space);
    assert_eq!(last, Some(folder(most - 1)));
    assert!(folder(most - 1) <= after && after < folder(most));
    let one = UnmanagedSpace {
        space: folder(most),
        state: SpaceIs::Archived { since: bed.now },
        others: Others::Nobody,
    };
    let the_last_part = WithoutManager::Part {
        spaces: vec![one],
        rest: SpacesRest::End,
    };
    assert_eq!(asks(&bed, &alice, None, Some(after)), the_last_part);
}

/// Every folder but the diary has a manager. The server stops after each folder, so two of the three answers name none.
#[test]
fn an_answer_without_a_folder_is_not_the_end() {
    let (ours, theirs) = (alices(), doras());
    let bed = folders(&ours, &theirs);
    let alice = Asker::Known(Box::new(bed.credential(&ours, ALICE)));
    let most = PartMost {
        found: 1_000,
        looked_at: 1,
    };
    let (mut parts, mut after) = (Vec::new(), None);
    loop {
        let walk = Walk::behind(after, most);
        let (rows, without) = (&bed.fx.reg, Some(member(ERIN)));
        let part = part_without(rows, &bed.teams, &alice, without, walk, bed.now);
        let Ok(WithoutManager::Part { spaces, rest }) = part else {
            panic!("Alice may ask");
        };
        parts.push(spaces.iter().map(|one| one.space).collect::<Vec<_>>());
        match rest {
            SpacesRest::More { after: next } => after = Some(next),
            SpacesRest::End => break,
        }
    }
    let mut all = [PHOTOS, DIARY, CONTRACTS];
    all.sort();
    let wanted = all.map(|space| {
        if space == DIARY {
            vec![space]
        } else {
            Vec::new()
        }
    });
    assert_eq!(parts, wanted);
}

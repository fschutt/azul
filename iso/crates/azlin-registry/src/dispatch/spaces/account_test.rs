//! What the log of a team says to the rules of a space.

use azlin_keys::{DirectoryError, StrongKey};
use azlin_policy::{ExternalSharing, Policy, PolicyPatch};
use azlin_seams::{ChainSeq, DeviceDirectory, Hash32, VerifyAt};
use azlin_spaces::{AccountView, Grantee};
use azlin_teamlog::{Op, PolicyScope, PublicKeys};

use super::super::bed::*;
use super::*;

fn account<'a>(bed: &'a Bed, signer: u8, now: u64) -> Account<'a> {
    let team = &bed.team.state;
    match Account::new(team, &device(signer), RootSpace::NotYet, at(now)) {
        Ok(account) => account,
        Err(NoTeam) => panic!("the log has entries"),
    }
}

#[test]
fn whoever_left_the_team_is_no_member_and_gets_no_key() {
    let mut bed = Bed::before();
    let there = |bed: &Bed| {
        let account = account(bed, ALICE, 3_000);
        (
            account.is_member(member(BOB)),
            account.gets_keys(&person(BOB)),
            account.groups_of(member(BOB)),
        )
    };
    assert_eq!(there(&bed), (true, true, vec![group(SALES)]));
    let before = bed.team.place();
    bed.team.leaves(BOB, 2_000);
    assert_eq!(there(&bed), (false, false, Vec::new()));
    let account = account(&bed, ALICE, 3_000);
    let out = account.taken_out_after(before);
    let [out] = out.as_slice() else {
        panic!("one removal: {out:?}");
    };
    assert_eq!(out.at, bed.team.place());
    assert!(out.had.contains(&person(BOB)) && out.had.contains(&team_of(SALES)));
    assert_eq!(account.taken_out_after(bed.team.place()), Vec::new());
}

/// A new key is never made without a word to somebody of whom this log knows nothing.
#[test]
fn a_grantee_that_the_log_does_not_know_is_not_left_out() {
    let bed = Bed::before();
    let account = account(&bed, ALICE, 3_000);
    let guest = Grantee::External {
        account: AccountId::from_bytes([0xbb; 16]),
        member: member(BOB),
    };
    for to in [guest, Grantee::Capability(Hash32::from_bytes([1; 32]))] {
        assert!(account.gets_keys(&to), "{to:?}");
    }
    assert!(!account.gets_keys(&team_of(33)), "there is no such group");
}

/// The policy of the account allows guests, the one of "sales" does not. Bob is in "sales" and Dave is not.
#[test]
fn the_strictest_policy_counts_for_the_signer() {
    let mut bed = Bed::before();
    let loose = Policy::defaults(AccountKind::Team).external_sharing;
    assert_ne!(
        loose,
        ExternalSharing::SameWorkspaceOnly,
        "the test needs a policy that a group can tighten"
    );
    let patch = PolicyPatch {
        external_sharing: Some(ExternalSharing::SameWorkspaceOnly),
        ..PolicyPatch::none()
    };
    let tighter = Op::PolicySet {
        scope: PolicyScope::Group(group(SALES)),
        patch,
    };
    bed.team.adds(ALICE, &[], tighter, 1_500);
    let of = |signer| account(&bed, signer, 3_000).policy().external_sharing;
    assert_eq!(
        (of(BOB), of(DAVE)),
        (ExternalSharing::SameWorkspaceOnly, loose)
    );
}

/// An administrator lets in a second laptop for Bob, so it has to wait. Until then it signs nothing.
#[test]
fn a_device_signs_only_while_it_counts() {
    let mut bed = Bed::before();
    let second = DeviceId::from_bytes([0x99; 16]);
    let keys = PublicKeys::of_strong([0; 32], vec![0; 1_665], vec![0x99; PublicKeys::STRONG_LEN]);
    let add = Op::DeviceAdd {
        member: member(BOB),
        device: second,
        keys: keys.expect("the bundle has the right length"),
    };
    bed.team.adds(ALICE, &[], add, 2_000);
    let hold = match bed.team.state.device(&second).expect("the device").state {
        DeviceState::Pending { hold_until } => hold_until.as_secs(),
        other => panic!("no hold: {other:?}"),
    };
    let key =
        |bed: &Bed, now| account(bed, ALICE, now).strong_key(&second, VerifyAt::Time(at(now)));
    let bundle = StrongKey::Bundle(vec![0x99; PublicKeys::STRONG_LEN]);
    assert_eq!(key(&bed, hold - 1), Err(DirectoryError::NotYetActive));
    assert_eq!(key(&bed, hold), Ok(bundle));
    bed.team
        .adds(ALICE, &[], Op::DeviceRemove { device: second }, hold);
    assert_eq!(key(&bed, hold + 1), Err(DirectoryError::Revoked));
    let account = account(&bed, ALICE, 3_000);
    let unknown = account.strong_key(&device(77), VerifyAt::Now);
    assert_eq!(unknown, Err(DirectoryError::Unknown));
    let which_log = account.strong_key(&device(ALICE), VerifyAt::ChainSeq(ChainSeq::MIN));
    assert_eq!(which_log, Err(DirectoryError::Unavailable));
}

/// A credential counts for hours. Whoever left the team is out at once.
#[test]
fn a_removed_person_or_device_is_not_there() {
    let mut bed = Bed::before();
    let now = at(3_000);
    assert!(is_there(&asks(BOB), &bed.team.state, now));
    let with_a_strangers_laptop = Asker {
        with: With::Device(device(CAROL)),
        ..asks(BOB)
    };
    assert!(!is_there(&with_a_strangers_laptop, &bed.team.state, now));
    let elsewhere = Asker {
        account: AccountId::from_bytes([0xbb; 16]),
        ..asks(BOB)
    };
    assert!(!is_there(&elsewhere, &bed.team.state, now));
    bed.team.adds(
        ALICE,
        &[],
        Op::DeviceRemove {
            device: device(CAROL),
        },
        2_000,
    );
    assert!(!is_there(&asks(CAROL), &bed.team.state, now));
    bed.team.leaves(BOB, 2_000);
    assert!(!is_there(&asks(BOB), &bed.team.state, now));
    let as_an_app = Asker {
        with: With::App,
        ..asks(BOB)
    };
    assert!(!is_there(&as_an_app, &bed.team.state, now));
    assert!(is_there(&asks(ALICE), &bed.team.state, now));
}

//! What is in the folder of somebody who was invited. No server is asked.

use azlin_client::{enroll::InvitedAs, first::AzlinText};
use azlin_seams::AccountId;
use azlin_teamlog::InviteSecret;
use azlin_wire::{
    claimed::Claimed,
    refuse::{Conflict, Lost},
};
use azul_storage::footprint::Allow;

use super::*;
use crate::{devices::folder::Stage, state::StateDir};

const BOB: MemberId = MemberId::from_bytes([7; 16]);

fn address() -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = "01".repeat(16);
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

/// The line that Bob gets. Each invitation has a secret of its own.
fn line(secret: u8) -> PersonAddress {
    let address = address();
    let invitation = Invitation {
        account: AccountId::from_bytes(*address.account.bytes()),
        member: BOB,
        role: InvitedAs::Member,
        company: None,
        secret: InviteSecret([secret; 32]),
    };
    invitation.line(address.storage).unwrap()
}

/// A state folder of its own for each test. The secrets lie in a file of it.
fn state(test: &str) -> StateDir {
    let name = format!("azlin-coming-{test}-{}", std::process::id());
    let state = StateDir::open(&std::env::temp_dir().join(name)).unwrap();
    state.allowing_plain_secrets(Allow::PlainSecrets)
}

/// Bob has read his words to Anna in the evening, and in the morning he pastes what she has sent. RED when the program has other keys then: her text
/// would let somebody in who is not there any more.
#[test]
fn the_keys_of_the_evening_are_the_keys_of_the_morning() {
    let state = state("morning");
    let folder = AccountFolder::of(&state);
    let evening = PersonComing::begin(&folder, &line(1)).unwrap();
    let (shown, paper) = (evening.shown().unwrap(), evening.paper());
    drop(evening);

    let morning = PersonComing::goes_on(&folder).unwrap();
    assert_eq!(morning.shown().unwrap(), shown);
    assert_eq!(morning.paper(), paper);
    assert_eq!(morning.asks().member, BOB);
    let again = PersonComing::begin(&folder, &line(1)).unwrap();
    assert_eq!(again.shown().unwrap(), shown);
    std::fs::remove_dir_all(state.path()).unwrap();
}

/// Anna has taken the first invitation back and sent another one. RED when the program answers the second line with the keys and the secret of the
/// first one, and when it throws those away without a question: Bob may be in by them.
#[test]
fn another_invitation_does_not_take_the_place_of_the_first_one() {
    let state = state("another");
    let folder = AccountFolder::of(&state);
    let first = PersonComing::begin(&folder, &line(1)).unwrap();
    let why = PersonComing::begin(&folder, &line(2)).unwrap_err();
    assert_eq!(why, Fault::Invitation(NotByInvitation::Another));
    let still = PersonComing::goes_on(&folder).unwrap();
    assert_eq!(still.shown().unwrap(), first.shown().unwrap());
    std::fs::remove_dir_all(state.path()).unwrap();
}

/// RED when an invitation covers an account that is on this computer, and when there is one to go on with in an empty folder.
#[test]
fn an_invitation_needs_a_folder_of_its_own() {
    let state = state("taken");
    let folder = AccountFolder::of(&state);
    assert_eq!(
        PersonComing::goes_on(&folder).unwrap_err(),
        Fault::NoAccount
    );
    let own = OwnDevice::draw(&mut OsEntropy).unwrap();
    folder.is_in(address(), (&own, BOB), Vec::new()).unwrap();
    for refused in [
        PersonComing::begin(&folder, &line(1)),
        PersonComing::goes_on(&folder),
    ] {
        assert_eq!(refused.unwrap_err(), Fault::HasAccount);
    }
    let record = folder.record().unwrap().unwrap();
    assert_eq!(record.stage, Stage::In);
    std::fs::remove_dir_all(state.path()).unwrap();
}

/// The text for Bob names the place behind the last entry of the log. RED when Bob hears "the storage refused it" and does not learn what to do.
#[test]
fn a_text_from_before_a_change_is_called_too_old() {
    let conflict = Conflict {
        with: Lost::NoObject,
    };
    let refused = NotDone::Refused(Claimed::of(conflict.into()));
    let too_old = Fault::Invitation(NotByInvitation::TooOld);
    assert_eq!(not_taken(refused, || NotByInvitation::TooOld), too_old);
    // Nobody knows what became of these, so her text may still be good.
    for why in [NotDone::Unknown(azlin_client::Lost::Odd), NotDone::Stopped] {
        assert_eq!(
            not_taken(why.clone(), || panic!("nobody asks for it")),
            Fault::NoAnswer(why)
        );
    }
}

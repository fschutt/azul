//! A device that knows no space yet asks which ones its person has, and an admin asks which ones nobody manages when somebody leaves.

mod common;

use std::sync::Arc;

use azlin_client::{Client, Lost, NotDone, Spaces};
use azlin_contract::native::Verb;
use azlin_seams::{MemberId, SpaceId};
use azlin_wire::{
    body::Body,
    refuse::{Forbidden, RetryAfter, WhyForbidden, WhyWait},
    values::{List, Setting, Wait},
    verbs::{
        Others, OwnSpace, OwnSpaces, Rest, SpaceIs, SpaceList, SpaceListAnswer, UnmanagedSpace,
        UnmanagedSpaces, WhichSpaces,
    },
};
use azul_testroom::Room;
use common::{
    device::settings,
    person::ACCOUNT,
    storage::{Fate, Storage},
    LIMITS,
};

/// A part of the list with these spaces.
fn part(spaces: &[u8], rest: Rest) -> Fate {
    let spaces = OwnSpaces {
        spaces: List::new(own(spaces)).unwrap(),
    };
    Fate::says_with(SpaceListAnswer { rest }, &spaces.write().unwrap())
}

fn own(spaces: &[u8]) -> Vec<OwnSpace> {
    let own = |number: &u8| OwnSpace {
        space: space(*number),
        account: ACCOUNT,
        state: SpaceIs::InUse,
    };
    spaces.iter().map(own).collect()
}

fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

/// The same with spaces that have no manager.
fn unmanaged_part(spaces: &[u8], rest: Rest) -> Fate {
    let spaces = UnmanagedSpaces {
        spaces: List::new(unmanaged(spaces)).unwrap(),
    };
    Fate::says_with(SpaceListAnswer { rest }, &spaces.write().unwrap())
}

fn unmanaged(spaces: &[u8]) -> Vec<UnmanagedSpace> {
    let unmanaged = |number: &u8| UnmanagedSpace {
        space: space(*number),
        state: SpaceIs::InUse,
        others: Others::Nobody,
    };
    spaces.iter().map(unmanaged).collect()
}

/// A device of somebody who has an account, and two servers that answer like this, one answer after the other.
async fn device(fates: impl IntoIterator<Item = Fate>) -> (Storage, Room, Client) {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    for fate in fates {
        storage.state().fate(Verb::SpaceList, fate);
    }
    (storage, folder, client)
}

/// What a device hears from two servers that answer like this, one answer after the other, and which server was asked each time.
async fn hears(
    fates: impl IntoIterator<Item = Fate>,
) -> (Result<Vec<OwnSpace>, NotDone>, Vec<usize>) {
    let (storage, _folder, client) = device(fates).await;
    let told = match client.spaces().await {
        Spaces::All(all) => Ok(all.to_show().clone()),
        Spaces::NotKnown(why) => Err(why),
    };
    client.stop().await;
    let state = storage.state();
    let asked = state
        .asked
        .iter()
        .filter(|(_, verb)| *verb == Verb::SpaceList);
    (told, asked.map(|(node, _)| *node).collect())
}

/// The first thousand spaces came, and then no server answers any more. Anna would think that the others are gone. When only one server does
/// not answer, another one goes on where the first has stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_broke_off_is_not_the_whole_list() {
    let nobody = (0..LIMITS.attempts).map(|_| Fate::QuestionLost);
    let (told, _) = hears([part(&[1, 2], Rest::More)].into_iter().chain(nobody)).await;
    assert_eq!(told, Err(NotDone::NoAnswer(Lost::Cut)));

    let one_is_gone = [
        part(&[1, 2], Rest::More),
        Fate::QuestionLost,
        part(&[3], Rest::End),
    ];
    let (told, asked) = hears(one_is_gone).await;
    assert_eq!(told, Ok(own(&[1, 2, 3])));
    assert_ne!(asked[1], asked[2], "the one that did not answer");
}

/// A server that cannot read its own table says "later". Another one is asked, and only its empty list is one.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_cannot_say_it_is_no_empty_list() {
    let later = || {
        let (wait, why) = (Wait::new(5).unwrap(), WhyWait::Node);
        Fate::Refused(RetryAfter { wait, why }.into())
    };
    let (told, asked) = hears([later(), part(&[], Rest::End)]).await;
    assert_eq!(told, Ok(Vec::new()));
    assert_ne!(asked[0], asked[1]);

    let (told, _) = hears((0..LIMITS.attempts).map(|_| later())).await;
    assert!(matches!(told, Err(NotDone::Later { .. })), "{told:?}");

    let no = Forbidden {
        why: WhyForbidden::Role,
    };
    let (told, _) = hears([Fate::Refused(no.into())]).await;
    assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
}

/// A part that begins again before the end of the last one, one with nothing in it although more is to come, and bytes that are no list. Each time
/// another server is asked, and not for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_that_does_not_go_on_is_asked_at_another_server() {
    let no_list = || Fate::says_with(SpaceListAnswer { rest: Rest::End }, b"no list");
    for odd in [part(&[2, 3], Rest::End), part(&[], Rest::More), no_list()] {
        let answers = [part(&[1, 2], Rest::More), odd, part(&[3], Rest::End)];
        let (told, asked) = hears(answers).await;
        assert_eq!(told, Ok(own(&[1, 2, 3])));
        assert_ne!(asked[1], asked[2]);
    }
    let (told, asked) = hears((0..9).map(|_| no_list())).await;
    assert_eq!(told, Err(NotDone::NoAnswer(Lost::Odd)));
    assert_eq!(asked.len(), 3);
}

/// Bob leaves the company, and only he manages two folders. The first server stops after one of them, and the next one tells the same part again. The
/// admin sees both folders, and each question was about the company without Bob.
#[tokio::test(flavor = "multi_thread")]
async fn both_folders_that_only_bob_manages_are_found() {
    let bob = MemberId::from_bytes([3; 16]);
    let answers = [
        unmanaged_part(&[1], Rest::More),
        unmanaged_part(&[1], Rest::End),
        unmanaged_part(&[2], Rest::End),
    ];
    let (storage, _folder, client) = device(answers).await;
    let told = client.spaces_without_manager(Some(bob)).await;
    client.stop().await;
    let Spaces::All(all) = told else {
        panic!("{told:?}");
    };
    assert_eq!(all.to_show(), &unmanaged(&[1, 2]));
    let without = Setting::Is(bob);
    let asked = |after| SpaceList {
        which: WhichSpaces::WithoutManager { without },
        after,
    };
    let behind_the_first = asked(Setting::Is(space(1)));
    assert_eq!(
        storage.state().lists,
        [
            asked(Setting::Unset),
            behind_the_first.clone(),
            behind_the_first
        ]
    );
}

/// The list broke off, or the servers answer with the folders of the admin herself. After that nobody may think that Bob can go.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_whole_list_nobody_says_that_bob_can_go() {
    let nobody = (0..LIMITS.attempts).map(|_| Fate::QuestionLost);
    let broke_off = [unmanaged_part(&[1], Rest::More)];
    let (_storage, _folder, client) = device(broke_off.into_iter().chain(nobody)).await;
    let told = client.spaces_without_manager(None).await;
    client.stop().await;
    assert_eq!(told, Spaces::NotKnown(NotDone::NoAnswer(Lost::Cut)));

    let the_other_list = (0..9).map(|_| part(&[1], Rest::End));
    let (_storage, _folder, client) = device(the_other_list).await;
    let told = client.spaces_without_manager(None).await;
    client.stop().await;
    assert_eq!(told, Spaces::NotKnown(NotDone::NoAnswer(Lost::Odd)));
}

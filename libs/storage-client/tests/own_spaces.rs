//! A device that knows no space yet asks which ones its person has.

mod common;

use std::sync::Arc;

use azlin_client::{Client, Lost, NotDone, Spaces};
use azlin_contract::native::Verb;
use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    refuse::{Forbidden, RetryAfter, WhyForbidden, WhyWait},
    values::{List, Wait},
    verbs::{OwnSpace, OwnSpaces, Rest, SpaceIs, SpaceListAnswer},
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
    let own = |space: &u8| OwnSpace {
        space: SpaceId::from_bytes([*space; 16]),
        account: ACCOUNT,
        state: SpaceIs::InUse,
    };
    spaces.iter().map(own).collect()
}

/// What a device hears from two servers that answer like this, one answer after the other, and which server was asked each time.
async fn hears(
    fates: impl IntoIterator<Item = Fate>,
) -> (Result<Vec<OwnSpace>, NotDone>, Vec<usize>) {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    for fate in fates {
        storage.state().fate(Verb::SpaceList, fate);
    }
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

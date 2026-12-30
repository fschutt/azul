//! A program follows what changes, over a sleep and a crash, against a storage in the same process.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{Client, Following, Heard, NotDone, Out};
use azlin_contract::native::Verb;
use azlin_seams::SpaceId;
use azlin_wire::{
    ids::HeadNumber,
    refuse::{Forbidden, ProofSent, Revoked, WhatRevoked, WhyForbidden},
    verbs::{Ended, KeysAt, Level, News},
};
use azul_testroom::Room;
use common::{
    damage,
    device::settings,
    person::{ACCOUNT, DEVICE},
    storage::{news, Fate, Storage, Tell},
    OTHER_SPACE, SPACE,
};

fn changed(space: SpaceId, number: u64) -> News {
    News::HeadChanged {
        space,
        number: HeadNumber::new(number).unwrap(),
    }
}

fn revoked(what: WhatRevoked) -> Fate {
    let proof = ProofSent::NotHere;
    Fate::Refused(Revoked { what, proof }.into())
}

/// A program on a computer. When it is dropped it is gone, and its folder stays.
struct Program {
    client: Arc<Client>,
    following: Following,
}

impl Program {
    async fn start(storage: &Storage, folder: &Room) -> Program {
        let client = Client::start(settings(storage, folder)).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));
        let client = Arc::new(client);
        let spaces = [(SPACE, Level::Sync), (OTHER_SPACE, Level::Live)];
        let following = client.follow(ACCOUNT, spaces).await.unwrap();
        Program { client, following }
    }

    async fn hears(&mut self) -> Heard {
        let next = tokio::time::timeout(Duration::from_secs(60), self.following.next());
        next.await.expect("in time")
    }

    /// Hears one thing and works it off.
    async fn takes(&mut self) -> Heard {
        let heard = self.hears().await;
        self.following.taken().await.unwrap();
        heard
    }

    /// The computer goes to sleep or loses its power. What was heard and not taken is gone with it.
    async fn ends(self) {
        drop(self.following);
        self.client.stop().await;
    }
}

/// The place that the device named when it opened this line. None: it had none.
fn named(storage: &Storage, line: usize) -> Option<u64> {
    let state = storage.state();
    match state.lines[line].asked.cursor.as_slice() {
        [] => None,
        [place] => Some(place.index.get()),
        more => panic!("one group: {more:?}"),
    }
}

/// While the device slept, two spaces changed and the member list of one. After it wakes up it names the place up to which it had
/// taken everything, and hears of all three.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_slept_misses_no_change() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let before = vec![
        Tell::News(news(3, changed(SPACE, 4))),
        Tell::News(news(5, changed(OTHER_SPACE, 1))),
    ];
    let meanwhile = [
        changed(SPACE, 5),
        News::SpaceLog { space: OTHER_SPACE },
        changed(OTHER_SPACE, 2),
    ];
    storage.state().scripts.push_back(before);

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    assert_eq!(program.takes().await, Heard::News(changed(SPACE, 4)));
    assert_eq!(program.takes().await, Heard::News(changed(OTHER_SPACE, 1)));
    program.ends().await;

    let told = (6..).zip(meanwhile.clone());
    let told = told.map(|(place, what)| Tell::News(news(place, what)));
    storage.state().scripts.push_back(told.collect());
    let mut program = Program::start(&storage, &folder).await;
    for what in meanwhile {
        assert_eq!(program.takes().await, Heard::News(what));
    }
    assert_eq!((named(&storage, 0), named(&storage, 1)), (None, Some(5)));
}

/// While the laptop slept, somebody sealed it a key of the space, and somebody else waits for a key of the account. The program hears of both, each with
/// its place, because what it has to do is not the same. RED when the client swallows one of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_hears_that_a_key_came_and_that_somebody_waits_for_one() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let words = [
        News::KeyArrived {
            at: KeysAt::Space { space: SPACE },
        },
        News::KeyAwaited {
            at: KeysAt::Account { account: ACCOUNT },
        },
    ];
    let told = (3..).zip(words.clone());
    let told = told.map(|(place, what)| Tell::News(news(place, what)));
    storage.state().scripts.push_back(told.collect());

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    for word in words {
        assert_eq!(program.takes().await, Heard::News(word));
    }
}

/// The program has heard of a change, and the power goes before the files are written. The place on the disk is the one before the
/// change, so the program hears of it again. RED when the place is written when the change is heard.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_between_hearing_and_taking_loses_no_change() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let told = |place, number| Tell::News(news(place, changed(SPACE, number)));
    let scripts = [vec![told(3, 4), told(4, 5)], vec![told(4, 5)]];
    storage.state().scripts.extend(scripts);

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    assert_eq!(program.takes().await, Heard::News(changed(SPACE, 4)));
    assert_eq!(program.hears().await, Heard::News(changed(SPACE, 5)));
    program.ends().await;

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::News(changed(SPACE, 5)));
    assert_eq!(named(&storage, 1), Some(3));
}

/// A program that could not write a file does not say `taken`. It hears the same change again, also when it asks for the next one, and
/// no later change goes over it.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_was_not_taken_comes_again_before_the_next_one() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let told = |place, number| Tell::News(news(place, changed(SPACE, number)));
    storage
        .state()
        .scripts
        .push_back(vec![told(3, 4), told(4, 5)]);

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    for _ in 0..3 {
        assert_eq!(program.hears().await, Heard::News(changed(SPACE, 4)));
    }
    program.following.taken().await.unwrap();
    assert_eq!(program.takes().await, Heard::News(changed(SPACE, 5)));
}

/// Anna is taken out while her device listens. It hears that, the server ends the line, and the next question is refused. From then
/// on the program hears that it is over, and no server is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_person_hears_that_it_is_over() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let what = Ended::Device { device: DEVICE };
    let last = News::Revoked { what };
    {
        let mut state = storage.state();
        state
            .scripts
            .push_back(vec![Tell::News(news(3, last.clone())), Tell::End]);
        state.fate(Verb::Watch, Fate::AsAlways);
        state.fate(Verb::Watch, revoked(WhatRevoked::Member));
    }

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    assert_eq!(program.takes().await, Heard::News(last));
    for _ in 0..3 {
        assert_eq!(program.hears().await, Heard::TakenOut(Out::Person));
    }
    assert_eq!(storage.state().count(Verb::Watch), 2);
}

/// A credential that is too old takes nobody out: the device gets a new one, and the next try goes to a server.
#[tokio::test(flavor = "multi_thread")]
async fn a_credential_that_is_too_old_is_not_the_end() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let why = WhyForbidden::Expired;
    let too_old = Fate::Refused(Forbidden { why }.into());
    storage.state().fate(Verb::Watch, too_old);
    let mut program = Program::start(&storage, &folder).await;
    let stands = program.hears().await;
    assert!(
        matches!(stands, Heard::StandsStill(NotDone::Refused(_))),
        "{stands:?}"
    );
    assert_eq!(program.hears().await, Heard::ReadAgain);
    assert_eq!(storage.state().count(Verb::Watch), 2);
}

/// The file with the place is damaged. The program does not go on from a place that nobody can read, and does not take it for "no
/// change" either.
#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_cannot_be_read_is_read_everything_again() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let first = vec![Tell::News(news(3, changed(SPACE, 4)))];
    storage.state().scripts.push_back(first);
    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    assert_eq!(program.takes().await, Heard::News(changed(SPACE, 4)));
    program.ends().await;
    damage(folder.path(), "told-");

    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.hears().await, Heard::ReadAgain);
    assert_eq!(named(&storage, 1), None);
}

/// A program that was stopped hears that, and does not try for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_ends_the_waiting() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let mut program = Program::start(&storage, &folder).await;
    assert_eq!(program.takes().await, Heard::ReadAgain);
    let client = Arc::clone(&program.client);
    let (heard, ()) = tokio::join!(program.hears(), async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        client.stop().await;
    });
    assert_eq!(heard, Heard::Stopped);
}

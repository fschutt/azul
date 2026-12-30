//! A visit to a link: which connection it takes, and who the server hears of on it.

mod common;

use std::sync::Arc;

use azlin_client::{AsksOnAVisit, Client, NoLink, NotDone, Visitor, VisitsAs};
use azlin_content::pack::pack_name;
use azlin_contract::native::Verb;
use azlin_regbase::{DropId, RequestId};
use azlin_wire::{
    question::Answered,
    values::{ObjectLength, Setting},
    verbs::{
        AskedLink, Dropped, LinkLogin, LinkLoginAnswer, LinkOpened, LinkResolve, LinkResolveAnswer,
        LinkStep, LoginOutcome, LoginStep, MayLose, Pieces, RequestUpload, RequestUploadAnswer,
    },
};
use azul_testroom::Room;
use bytes::Bytes;
use common::{
    device::settings,
    storage::{Fate, Storage},
};

fn asked() -> AskedLink {
    AskedLink::Id {
        link: "aaaaaaaaaaab".parse().unwrap(),
    }
}

fn open() -> LinkResolve {
    LinkResolve {
        asked: asked(),
        step: LinkStep::Open,
        device: Setting::Unset,
    }
}

fn first_guess() -> LinkLogin {
    LinkLogin {
        asked: asked(),
        step: LoginStep::First,
    }
}

/// What the server says to this question of a visit.
async fn hears<Q: AsksOnAVisit>(visitor: &Visitor, question: Q) -> Answered<Q::Answer>
where
    Q::Answer: Send,
{
    let (said, _) = visitor.ask(question, Bytes::new()).await.unwrap();
    said.to_check()
}

/// A link has a password, and only the members of the team open it. The server knows the member by his credential, and that the password was
/// right by the connection. So both questions go over the same one. The connection on which the program works already is another one.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_shows_who_he_is_and_the_password_on_one_connection() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client.ping().await.unwrap();
    let before = storage.state().made.len();

    let visitor = client.visit(VisitsAs::Person).await.unwrap();
    assert_eq!(storage.person().was_asked(), 2);
    let right = LinkLoginAnswer {
        outcome: LoginOutcome::Right,
    };
    let paused = LinkResolveAnswer {
        outcome: LinkOpened::Paused,
    };
    {
        let mut state = storage.state();
        state.fate(Verb::LinkLogin, Fate::says(right.clone()));
        state.fate(Verb::LinkResolve, Fate::says(paused.clone()));
    }
    let said = hears(&visitor, first_guess()).await;
    assert_eq!(said, Answered::Done(right));
    let said = hears(&visitor, open()).await;
    assert_eq!(said, Answered::Done(paused));

    let state = storage.state();
    assert_eq!(state.made.len(), before + 1);
    let asked = |verb| {
        let found = state.asked.iter().find(|(_, asked)| *asked == verb);
        found.map(|(node, _)| *node)
    };
    assert_eq!(asked(Verb::LinkLogin), asked(Verb::LinkResolve));
}

/// Somebody opens a link that he got by mail. The server does not hear who he is, although his program is signed in.
#[tokio::test(flavor = "multi_thread")]
async fn a_visit_as_nobody_does_not_say_who_it_is() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let _visitor = client.visit(VisitsAs::Nobody).await.unwrap();
    assert_eq!(storage.person().was_asked(), 0);
}

/// Nobody is signed in, and the program asks for a visit as the person. It hears that, and is not taken for a stranger.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_sign_in_there_is_no_visit_as_a_person() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    match client.visit(VisitsAs::Person).await {
        Err(NotDone::NoNode(NoLink::NoCredential)) => {}
        Err(why) => panic!("{why:?}"),
        Ok(_) => panic!("a visit as nobody"),
    }
    assert_eq!(storage.state().count(Verb::Hello), 0);
}

/// He sends a file back through the link. The first server that he asks does not answer, so the next one gets the same file with the same id.
/// None of them hears who he is.
#[tokio::test(flavor = "multi_thread")]
async fn a_visitor_sends_a_file_back_and_stays_unknown() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let sealed = Bytes::from_static(b"a sealed file");
    let ask = RequestUpload {
        request: RequestId::from_bytes([1; 16]),
        drop: DropId::from_bytes([2; 16]),
        length: ObjectLength::new(sealed.len() as u64).unwrap(),
        hash: pack_name(&sealed),
        sender: Setting::Unset,
        first: Setting::Unset,
    };
    let may_lose = MayLose::OneServer;
    let outcome = Dropped::Now {
        pieces: Pieces::Home { may_lose },
    };
    {
        let mut state = storage.state();
        state.fate(Verb::RequestUpload, Fate::QuestionLost);
        let says = Fate::says(RequestUploadAnswer { outcome });
        state.fate(Verb::RequestUpload, says);
    }
    let said = client.upload_as_nobody(ask, sealed).await.unwrap();
    assert_eq!(*said.to_show(), outcome);
    assert_eq!(storage.state().count(Verb::RequestUpload), 2);
    assert_eq!(storage.person().was_asked(), 0);
    client.stop().await;
}

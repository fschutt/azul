//! An order that goes on after its first answer, until azctl knows how it ended.

use std::collections::VecDeque;
use std::sync::Mutex as StdMutex;

use azinit::contract::orders::StoreNo;
use azlin_client::{Lost, NoLink};
use azlin_orders::send::{Command, Input, Known, Reached};
use azlin_orders::{answer_line, Act, Number, OrderSet as _, Sealed};
use azlin_proto::placement::fixture;

use super::super::bed::{keys, NUMBER};
use super::*;

const FAST: Patience = Patience {
    most: Duration::from_millis(300),
    pause: Duration::from_millis(1),
};

/// What the storage does with the next order.
enum Next {
    Says(Ended<StoreDone, StoreNo>),
    /// The order arrives, and the answer does not come back.
    AnswerLost,
    NoWayIn,
}

/// A storage that answers what the test wrote down. After the last line it says that the order goes on.
#[derive(Clone)]
struct Storage(Arc<StdMutex<Inside>>);

struct Inside {
    script: VecDeque<Next>,
    had: Vec<&'static str>,
}

const TICKET: Ticket = Ticket::new(7);
const GOES_ON: Next = Next::Says(Ended::Done(StoreDone::GoesOn(TICKET)));

impl Storage {
    fn new(script: impl IntoIterator<Item = Next>) -> Storage {
        Storage(Arc::new(StdMutex::new(Inside {
            script: script.into_iter().collect(),
            had: Vec::new(),
        })))
    }

    async fn snapshot(&self) -> anyhow::Result<StoreDone> {
        let mut desk = AtDesk {
            way: self.clone(),
            key: fixture::map_key(1),
            known: Known {
                server: NUMBER,
                last: Number::NONE,
                changed: Number::NONE,
            },
            name: "fra1-s2".to_string(),
        };
        carry_out(&mut desk, StoreOrder::Snapshot, Vec::new(), FAST).await
    }

    fn had(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().had.clone()
    }
}

impl Way for Storage {
    type Error = NotDone;

    fn start(&self, _: Command, input: Input<'_>) -> Reached<NotDone> {
        let mut inside = self.0.lock().unwrap();
        let next = inside.script.pop_front().unwrap_or(GOES_ON);
        if matches!(next, Next::NoWayIn) {
            return Reached::NotStarted(NotDone::NoNode(NoLink::Silent));
        }
        let sealed = Sealed::read(&mut &*input.first).ok().unwrap();
        let (checked, _) = sealed.check_with(&keys()).unwrap();
        let head = checked.head().unwrap();
        let Act::Own(order) = checked.act::<StoreOrder>(&head).unwrap() else {
            panic!("azctl gives the storage only orders of its own");
        };
        if let StoreOrder::HowItEnded(ticket) = order {
            assert_eq!(ticket, TICKET);
        }
        inside.had.push(order.word());
        match next {
            Next::Says(ended) => Reached::Ran {
                code: 0,
                printed: answer_line(&ended).unwrap().into_bytes(),
            },
            Next::AnswerLost | Next::NoWayIn => Reached::Broke(NotDone::Unknown(Lost::Ended)),
        }
    }
}

#[tokio::test]
async fn azctl_asks_until_a_long_order_has_ended() {
    // twice the way breaks while the server works, once it has no time, and that says nothing about the order
    let storage = Storage::new([
        GOES_ON,
        GOES_ON,
        Next::Says(Ended::Refused(Refusal::Busy)),
        Next::NoWayIn,
        Next::AnswerLost,
        Next::Says(Ended::Done(StoreDone::SnapshotMade)),
    ]);
    assert_eq!(storage.snapshot().await.unwrap(), StoreDone::SnapshotMade);
    let had = storage.had();
    assert_eq!(had[0], "snapshot");
    assert!(
        had[1..].iter().all(|word| *word == "how-it-ended"),
        "{had:?}"
    );
}

#[tokio::test]
async fn the_no_of_a_long_order_is_a_no() {
    let why = "the leader changed".to_string();
    let no = Next::Says(Ended::No(StoreNo::NotNow { why }));
    let why = Storage::new([GOES_ON, no]).snapshot().await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::REFUSED);
    assert!(why.to_string().contains("the leader changed"), "{why}");
}

/// The question has a number and a signature of its own, so the server can refuse it while the order goes on.
#[tokio::test]
async fn a_refused_question_says_nothing_about_the_order() {
    for refusal in [Refusal::DiskFailed, Refusal::NotSigned] {
        let refused = Next::Says(Ended::Refused(refusal));
        let why = Storage::new([GOES_ON, refused]).snapshot().await;
        let why = why.unwrap_err();
        assert_eq!(out::kind_of(&why), out::UNREACHABLE);
        let said = why.to_string();
        assert!(said.contains("nobody knows how it ended"), "{said}");
        assert!(!said.contains("Nothing was changed"), "{said}");
    }
}

/// The server started again in the middle. "Nothing was changed" would be wrong, because a part of it may be done.
#[tokio::test]
async fn a_server_that_forgot_the_order_leaves_it_open_what_became_of_it() {
    let gone = Next::Says(Ended::Done(StoreDone::NoSuchTicket));
    let why = Storage::new([GOES_ON, gone]).snapshot().await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::UNREACHABLE);
    assert!(why.to_string().contains("nobody knows"), "{why}");
}

#[tokio::test]
async fn azctl_does_not_wait_for_ever() {
    let storage = Storage::new([]);
    let why = storage.snapshot().await.unwrap_err();
    assert!(why.to_string().contains("goes on by itself"), "{why}");
    let snapshots = storage.had().into_iter().filter(|word| *word == "snapshot");
    assert_eq!(snapshots.count(), 1);
}

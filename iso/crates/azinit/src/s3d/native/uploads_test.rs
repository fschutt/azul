//! What becomes of uploads that nobody comes for any more.

use azlin_proto::contract4::native::Status;
use azlin_wire::refuse::{Missing, NotFound, Refusal};
use azlin_wire::verbs::PackCommitAnswer;
use tokio::time::{sleep, timeout};

use super::super::test_bed::*;
use super::super::verbs::Rules;
use super::*;

const LONG: Duration = Duration::from_secs(20);

fn no_upload() -> Refusal {
    let what = Missing::Upload;
    NotFound { what }.into()
}

/// How often the metadata group was told to end an upload.
fn ended(bed: &Bed) -> usize {
    let entries = bed.desk.entries();
    entries
        .iter()
        .filter(|kind| **kind == "SessionAbort")
        .count()
}

fn sweeps(keep: Keep) -> Bed {
    let sweep = Duration::from_millis(10);
    let rules = Rules::STANDARD;
    Bed::with(Rules {
        keep,
        sweep,
        ..rules
    })
}

/// RED when nobody ends them: each holds a part of the quota for a week.
#[tokio::test]
async fn an_upload_without_a_commit_is_given_up() {
    let bed = sweeps(Keep {
        open: Duration::ZERO,
        done: Duration::ZERO,
    });
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    bed.store(&alice, HERS, &pack(1_000)).await;
    assert_eq!(ended(&bed), 0);

    let clears = tokio::spawn(bed.verbs.clone().clear_away());
    let gone = async {
        while ended(&bed) == 0 {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(LONG, gone).await.expect("nobody gave it up");
    let ask = commit(HERS, upload, name_of(&bytes));
    let got = bed.ask(&alice, ask, b"").await;
    assert_eq!(got.refused(), no_upload());
    // the other one has its name, and there is nothing to end
    assert_eq!(ended(&bed), 1);

    // without the verbs there is nothing to clear away
    drop(bed);
    timeout(LONG, clears).await.expect("it goes on").unwrap();
}

/// RED when the sweep does not look at the age of an upload.
#[tokio::test]
async fn an_upload_that_is_new_stays() {
    let bed = sweeps(Rules::STANDARD.keep);
    let alice = bed.alice().await;
    tokio::spawn(bed.verbs.clone().clear_away());
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    sleep(Duration::from_millis(200)).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    let first = bed.ask(&alice, ask.clone(), b"").await;
    let first = first.done::<PackCommitAnswer>();
    sleep(Duration::from_millis(200)).await;
    let again = bed.ask(&alice, ask, b"").await;
    assert_eq!(again.done::<PackCommitAnswer>().time, first.time);
    assert_eq!(ended(&bed), 0);
}

/// The node stops. RED when an upload stays open behind it, or when it takes one that nobody will end.
#[tokio::test]
async fn a_node_that_stops_gives_up_what_is_open() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let (name, _) = bed.store(&alice, HERS, &pack(900)).await;
    bed.verbs.close().await;
    assert_eq!(ended(&bed), 1);
    let ask = commit(HERS, upload, name_of(&bytes));
    let got = bed.ask(&alice, ask, b"").await;
    assert_eq!(got.refused(), no_upload());

    // a body that was on its way when the node began to stop
    let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
    assert_eq!(got.status(), Status::Overloaded);
    assert_eq!(ended(&bed), 2);
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.status(), Status::Ok);
}

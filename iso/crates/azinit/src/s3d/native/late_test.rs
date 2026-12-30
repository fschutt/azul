//! The store says nothing for a long time. What a client hears then, and what becomes of its question.

use azlin_creds::AppPerms;
use azlin_seams::Epoch;
use azlin_wire::head::Header;
use azlin_wire::ids::ObjectName;
use azlin_wire::refuse::{Missing, NotFound, Refusal, WhyWait};
use azlin_wire::values::{List, WhyNotKnown};
use azlin_wire::verbs::{
    Caller, Condition, Deleted, Deletions, Expected, HeadGet, HeadGetAnswer, HeadNow, HeadSet,
    HeadSetAnswer, Newest, ObjectDelete, ObjectDeleteAnswer, ObjectDeleteBody, PackCancel,
    PackCommit, PackCommitAnswer,
};

use super::session::Guest;
use super::test_bed::*;
use super::verbs::Rules;

fn set(expected: Expected) -> HeadSet {
    HeadSet {
        space: HERS,
        expected,
        key_epoch: Epoch::new(1).unwrap(),
    }
}

fn get() -> HeadGet {
    HeadGet {
        space: HERS,
        newest: Newest::Never,
    }
}

async fn head(bed: &Bed, alice: &Guest) -> (HeadNow, Vec<u8>) {
    let got = bed.ask(alice, get(), b"").await;
    (got.done::<HeadGetAnswer>().head, got.body)
}

fn silent(bed: &Bed, kind: &'static str) {
    bed.desk.around().fault = Some(Fault::Silent(kind));
}

/// The bytes of a head do not get to the disks in time. The client hears that nothing was done, and that holds: when
/// the store speaks again, the node gives the bytes up. RED when the work goes on to its commit. The device then has
/// built its change on the old head once more, and both are there.
#[tokio::test]
async fn a_head_of_which_the_client_heard_that_it_does_not_count_never_counts() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    silent(&bed, "SessionOpen");
    let got = bed.ask_late(&alice, set(Expected::Never), b"one").await;
    assert_eq!(got.waits(), WhyWait::TooFew);

    bed.desk.speak();
    bed.desk.last_entry("SessionAbort").await;
    assert!(!bed.desk.entries().contains(&"Commit"));
    let (now, _) = head(&bed, &alice).await;
    assert!(matches!(now, HeadNow::Never { .. }), "{now:?}");
    let got = bed.ask(&alice, set(Expected::Never), b"two").await;
    got.done::<HeadSetAnswer>();
}

/// The commit is with the group, and its answer does not come in time. RED when the client hears "nothing was done".
#[tokio::test]
async fn a_head_that_was_handed_to_the_group_may_count() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    silent(&bed, "Commit");
    let got = bed.ask_late(&alice, set(Expected::Never), b"one").await;
    assert_eq!(got.waits(), WhyWait::Node);
    bed.desk.speak();
    bed.desk.last_entry("Commit").await;
    assert_eq!(head(&bed, &alice).await.1, b"one");
}

/// RED when a question that only reads waits as long as the store does, or hears that something may have been done.
#[tokio::test]
async fn a_question_that_reads_hears_in_time_that_nothing_was_done() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    silent(&bed, ROW);
    let got = bed.ask_late(&alice, get(), b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    let ask = super::test_bed::get(&name, 0, azlin_wire::verbs::HowMuch::ToTheEnd);
    let got = bed.ask_late(&alice, ask, b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
}

/// The account was made a moment ago, and the control database says nothing. RED when `hello` waits as long as that
/// one does, or when the client hears that its credential does not hold: a device throws it away then.
#[tokio::test]
async fn a_hello_hears_in_time_that_this_node_cannot_tell() {
    let bed = Bed::new();
    let row = bed.desk.around().accounts.remove(&ALICE.to_string());
    let alice = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let (guest, exporter) = bed.stranger();
    let shown = alice.shows(exporter).encode().unwrap();
    silent(&bed, CONTROL);
    let got = bed.ask_late(&guest, hello(Caller::Known), &shown).await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    assert!(guest.session().is_none());

    bed.desk.speak();
    bed.desk.around().late.extend(row);
    bed.guest(&alice).await;
}

/// A pack does not get to the disks in time. The client sends it to another node, and here it takes no room and no
/// place among the uploads of the device any more. RED when the pieces stay without anybody who could name them.
#[tokio::test]
async fn a_pack_of_which_the_client_heard_nothing_is_given_up() {
    let bed = Bed::with(Rules {
        uploads_per_device: 1,
        ..Rules::STANDARD
    });
    let alice = bed.alice().await;
    // the second one is so long that the node does not even take all of its bytes
    for length in [1_000, 1_000_000] {
        let bytes = pack(length);
        let held = bed.desk.holds(&ALICE).all();
        silent(&bed, "SessionOpen");
        let got = bed.ask_late(&alice, bed.put(HERS, &bytes), &bytes).await;
        assert_eq!(got.waits(), WhyWait::TooFew, "{length}");
        bed.desk.speak();
        bed.desk.last_entry("SessionAbort").await;
        // the task ends a moment after its last entry
        while bed.desk.around().turns < 8 {
            tokio::task::yield_now().await;
        }
        assert_eq!(bed.desk.holds(&ALICE).all(), held);
        let upload = bed.upload(&alice, HERS, &bytes).await;
        let ask = commit(HERS, upload, name_of(&bytes));
        bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
        let gone = delete(&bed, &alice, &name_of(&bytes)).await;
        assert_eq!(gone, Deleted::Gone);
    }
}

async fn delete(bed: &Bed, alice: &Guest, name: &ObjectName) -> Deleted {
    let names = List::new(vec![name.clone()]).unwrap();
    let body = ObjectDeleteBody { names }.encode().unwrap();
    let got = bed.ask(alice, ObjectDelete { space: HERS }, &body).await;
    outcome(&got)
}

fn outcome(got: &Got) -> Deleted {
    got.done::<ObjectDeleteAnswer>();
    let told = Deletions::decode(&got.body).unwrap();
    told.outcomes.into_vec().remove(0)
}

/// The answer to a commit does not come in time. The client asks for the same again and gets the answer of the first
/// one. RED when it hears "nothing was done", or when the second one is another commit.
#[tokio::test]
async fn a_commit_that_is_asked_again_gets_the_first_answer() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    silent(&bed, "Commit");
    let got = bed.ask_late(&alice, ask.clone(), b"").await;
    assert_eq!(got.waits(), WhyWait::Node);
    bed.desk.speak();
    let got = bed.ask(&alice, ask, b"").await;
    got.done::<PackCommitAnswer>();
    let entries = bed.desk.entries();
    assert_eq!(entries.iter().filter(|kind| **kind == "Commit").count(), 1);
}

/// The time runs out while the node still looks for the version that the pack is to replace. RED when the commit goes
/// on behind the back of the client, or when the upload cannot get another name after that.
#[tokio::test]
async fn a_commit_that_was_not_asked_for_leaves_the_upload_as_it_was() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.part(&alice, "config", &pack(900)).await;
    let version = got.done::<PackCommitAnswer>().version;
    let bytes = pack(1_000);
    let got = bed.ask(&alice, bed.put_part(HERS, &bytes), &bytes).await;
    let upload = got.done::<azlin_wire::verbs::PackPutAnswer>().upload;
    let before = bed.desk.entries();
    let ask = PackCommit {
        condition: Condition::Replaces { version },
        ..commit(HERS, upload, part("config"))
    };
    silent(&bed, ROW);
    let got = bed.ask_late(&alice, ask, b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    bed.desk.speak();
    // another name shows that the first one was never asked for; it waits until the first commit has ended
    let ask = commit(HERS, upload, part("index"));
    bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
    let since = bed.desk.entries().split_off(before.len());
    assert_eq!(since, ["Commit"]);
}

/// A cancel does not end in time, once for an upload without a commit and once for one whose commit got lost. The client
/// hears that it may have been done, and asks for a commit after all. RED when the cancel stops where the client stops
/// waiting: the upload is open again then, and the commit counts although some of its pieces may be given up already.
#[tokio::test]
async fn a_cancel_that_nobody_waits_for_still_ends_the_upload() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    for lost_commit in [false, true] {
        let bytes = pack(1_000);
        let upload = bed.upload(&alice, HERS, &bytes).await;
        let ask = commit(HERS, upload, name_of(&bytes));
        if lost_commit {
            bed.desk.around().fault = Some(Fault::LostBefore("Commit"));
            let got = bed.ask(&alice, ask.clone(), b"").await;
            assert_eq!(got.waits(), WhyWait::Node);
        }
        silent(&bed, "SessionAbort");
        let got = bed.ask_late(&alice, PackCancel { upload }, b"").await;
        assert_eq!(got.waits(), WhyWait::Node);

        // the group speaks again while the commit waits for the end of the cancel
        let speaks = async {
            tokio::task::yield_now().await;
            bed.desk.speak();
        };
        let (got, ()) = tokio::join!(bed.ask(&alice, ask, b""), speaks);
        let what = Missing::Upload;
        let over = Refusal::from(NotFound { what });
        assert_eq!(got.refused(), over, "{lost_commit}");
    }
}

/// RED when a delete waits as long as the group does, or says "gone" or "not there" of what nobody knows.
#[tokio::test]
async fn a_delete_without_an_answer_is_not_known() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (name, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    silent(&bed, "Delete");
    let names = List::new(vec![name.clone()]).unwrap();
    let body = ObjectDeleteBody { names }.encode().unwrap();
    let ask = ObjectDelete { space: HERS };
    let got = bed.ask_late(&alice, ask, &body).await;
    let why = WhyNotKnown::NoAnswer;
    assert_eq!(outcome(&got), Deleted::NotKnown { why });
    bed.desk.speak();
    assert_eq!(delete(&bed, &alice, &name).await, Deleted::Gone);
}

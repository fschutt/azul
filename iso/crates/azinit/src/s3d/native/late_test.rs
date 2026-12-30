//! The store says nothing for a long time. What a client hears then, and what becomes of its question.

use azlin_creds::AppPerms;
use azlin_proto::contract4::native::Status;
use azlin_wire::head::Header;
use azlin_wire::ids::Again;
use azlin_wire::refuse::{Missing, NotFound, Refusal, WhyWait};
use azlin_wire::verbs::{
    Caller, HeadGet, Newest, ObjectDelete, PackCancel, PackCommitAnswer, PackPutAnswer,
};

use super::test_bed::*;
use super::verbs::Rules;

fn get() -> HeadGet {
    HeadGet {
        space: HERS,
        newest: Newest::Never,
    }
}

fn silent(bed: &Bed, kind: &'static str) {
    bed.desk.around().fault = Some(Fault::Silent(kind));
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
    }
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
    assert_eq!(got.done::<PackCommitAnswer>().again, Again::Already);
    let entries = bed.desk.entries();
    assert_eq!(entries.iter().filter(|kind| **kind == "Commit").count(), 1);
}

/// A device asks for one name, and then for another one while the first answer is still on its way. The second question waits
/// for the first, and its time runs out there. RED when it is asked for behind the back of the client: the upload would have
/// two names, or the wrong one.
#[tokio::test]
async fn a_commit_that_was_not_asked_for_is_never_made() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let got = bed.ask(&alice, bed.put_part(HERS, &bytes), &bytes).await;
    let upload = got.done::<PackPutAnswer>().upload;
    let ask = |name| commit(HERS, upload, part(name));
    silent(&bed, "Commit");
    let got = bed.ask_late(&alice, ask("config"), b"").await;
    assert_eq!(got.waits(), WhyWait::Node);
    tokio::time::pause();
    let got = bed.ask(&alice, ask("index"), b"").await;
    tokio::time::resume();
    assert_eq!(got.waits(), WhyWait::TooFew);

    bed.desk.speak();
    let got = bed.ask(&alice, ask("config"), b"").await;
    got.done::<PackCommitAnswer>();
    assert_eq!(bed.read(&alice, &part("config")).await.body, bytes);
    let got = bed.read(&alice, &part("index")).await;
    assert_eq!(got.status(), Status::NotFound);
    let entries = bed.desk.entries();
    assert_eq!(entries.iter().filter(|kind| **kind == "Commit").count(), 1);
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

/// RED when a delete waits as long as the group does, or when the device hears that nothing was done: the order is with the
/// group, and it may count a second later.
#[tokio::test]
async fn an_order_without_an_answer_may_have_been_done() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    silent(&bed, "Registry");
    let order = record().encode().unwrap();
    let ask = ObjectDelete { space: HERS };
    let got = bed.ask_late(&alice, ask, &order).await;
    assert_eq!(got.waits(), WhyWait::Node);
    bed.desk.speak();
}

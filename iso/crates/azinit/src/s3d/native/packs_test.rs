//! Packs on their way in.

use std::iter::repeat;

use azlin_creds::AppPerms;
use azlin_proto::contract4::native::Status;
use azlin_regbase::SpaceId;
use azlin_seams::ByteCount;
use azlin_wire::head::Header as _;
use azlin_wire::ids::{MapEpoch, MapHash, MapMark};
use azlin_wire::refuse::{
    BadRequest, Conflict, Lost, MapStale, NotFound, NotSealed, QuotaExceeded, QuotaLine, Refusal,
    RetryAfter, WhyBad, WhyNotSealed, WhyWait,
};
use azlin_wire::values::{Amount, Count, ObjectLength};
use azlin_wire::verbs::{After, ObjectGetAnswer, ObjectList, Objects, WhichObjects};

use super::super::between::Gone;
use super::super::session::Guest;
use super::super::test_bed::*;
use super::super::verbs::Rules;
use super::*;

/// What the node sees of a pack with old records of a conversation: its mark, and after it as much as it looks at.
fn records() -> Vec<u8> {
    [&b"azlin-records-1\n"[..], &azlin_proto::random_vec(9_000)].concat()
}

fn no_upload() -> Refusal {
    let what = Missing::Upload;
    NotFound { what }.into()
}

fn conflict(with: Lost) -> Refusal {
    Conflict { with }.into()
}

/// RED when the check comes after the write, or not at all: what a program forgot to seal then lies on the disks,
/// and whoever runs the node can read it.
#[tokio::test]
async fn a_pack_that_is_not_sealed_is_refused_before_a_shard() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let body = 5_000;
    let text: Vec<u8> = repeat(*b"Dear diary, ").take(600).flatten().collect();
    let behind = |body| [&header(body)[..], &text[..5_000 + TRAILER]].concat();
    let rows = [
        // a file as it is
        (text.clone(), WhyNotSealed::BadMagic),
        // the same file behind a header that is right
        (behind(body), WhyNotSealed::NotRandom),
        // a header that says more than there is
        (behind(body + 900), WhyNotSealed::Sizes),
        (pack(10), WhyNotSealed::Sizes),
    ];
    for (bytes, why) in rows {
        let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
        assert_eq!(got.refused(), NotSealed { why }.into());
    }
    // as old records of a conversation, a file and a pack of files are refused too: a node could never read them as records
    for bytes in [text, pack(5_000)] {
        let ask = PackPut {
            class: ObjectClass::Records,
            ..bed.put(HERS, &bytes)
        };
        let got = bed.ask(&alice, ask, &bytes).await;
        let why = WhyNotSealed::BadMagic;
        assert_eq!(got.refused(), NotSealed { why }.into());
    }
    let entries = bed.desk.entries();
    assert!(entries.is_empty(), "something was written: {entries:?}");
}

/// A node reads a pack with records whole when it takes the place of the rows. RED when one that is too long for that is stored: the log can then
/// never be tidied up with it, and the account pays for it.
#[tokio::test]
async fn a_pack_of_records_that_is_too_long_is_refused() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let ask = |length: u64| PackPut {
        class: ObjectClass::Records,
        length: ObjectLength::new(length).unwrap(),
        ..bed.put(HERS, &records())
    };
    let most = RECORD_PACK_MAX.get();
    let field = "length";
    let got = bed.ask(&alice, ask(most + 1), &records()).await;
    assert_eq!(got.refused(), Refusal::from(Bad::OverLimit { field }));
    assert!(bed.desk.entries().is_empty());
}

/// RED when a pack is there before its commit, or when a byte of it is another one after it.
#[tokio::test]
async fn a_pack_is_there_after_its_commit_and_not_before() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(200_000);
    let name = name_of(&bytes);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let what = Missing::Object;
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.refused(), NotFound { what }.into());

    let ask = commit(HERS, upload, name.clone());
    let told = bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
    assert_eq!(told.time.as_secs(), NOW);
    let got = bed.read(&alice, &name).await;
    assert!(got.whole);
    assert_eq!(got.body, bytes);
    assert!(got.longest <= PIECE, "{}", got.longest);
    let read = got.done::<ObjectGetAnswer>();
    assert_eq!(read.hash, azlin_content::pack::pack_name(&bytes));
    assert_eq!(read.whole.get(), bytes.len() as u64);
}

/// RED when the hash of the header is believed: a pack that was changed on its way then has the name of the right
/// one, for good.
#[tokio::test]
async fn other_bytes_than_the_header_says_are_given_up() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (right, other) = (pack(9_000), pack(9_000));
    let got = bed.ask(&alice, bed.put(HERS, &right), &other).await;
    let why = WhyBad::Body;
    assert_eq!(got.refused(), BadRequest { why }.into());
    assert_eq!(bed.desk.entries(), ["SessionOpen", "SessionAbort"]);
}

/// RED when a part is kept, or when its session stays open: it holds the quota of the account for a week.
#[tokio::test]
async fn a_body_that_breaks_off_leaves_nothing() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(20_000);
    let wrong = Broke::Wrong(Bad::CutOff);
    let gone = Broke::Gone(Gone::Left);
    // it broke off before the node knew whether it is sealed
    for broke in [wrong, gone] {
        let (got, _) = bed
            .ask_after(&alice, bed.put(HERS, &bytes), &bytes[..3_000], Some(broke))
            .await;
        assert_eq!(got.began(), broke == wrong);
    }
    assert!(bed.desk.entries().is_empty());
    for broke in [wrong, gone] {
        let (got, _) = bed
            .ask_after(&alice, bed.put(HERS, &bytes), &bytes[..9_000], Some(broke))
            .await;
        assert_eq!(got.began(), broke == wrong);
        let last = bed.desk.entries().pop();
        assert_eq!(last, Some("SessionAbort"), "{broke:?}");
    }
}

/// So many disks take nothing that a pack finds fewer than 5 of them, or nobody leads the group. The client hears
/// that nothing was done, and the same upload counts later. RED when it hears "it may have been done".
#[tokio::test]
async fn a_pack_that_finds_too_few_disks_or_no_leader_is_not_done() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    bed.desk.around().fault = Some(Fault::NoLeaderFor("Commit"));
    let got = bed.ask(&alice, ask.clone(), b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    bed.desk.around().fault = None;
    bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();

    bed.desk.fill_disks(8);
    let bytes = pack(2_000);
    let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    let last = bed.desk.entries().pop();
    assert_eq!(last, Some("SessionAbort"), "the bytes keep their room");
}

/// The client did not hear whether its commit counted, and asks once more. RED when the condition is judged again:
/// "there is one already" is the client's own.
#[tokio::test]
async fn a_commit_whose_answer_got_lost_counts_once() {
    for fault in [Fault::LostBefore("Commit"), Fault::LostAfter("Commit")] {
        let bed = Bed::new();
        let alice = bed.alice().await;
        let (bytes, name) = (pack(1_000), part("index/0"));
        let sent = bed.ask(&alice, bed.put_part(HERS, &bytes), &bytes).await;
        let upload = sent.done::<PackPutAnswer>().upload;
        let ask = commit(HERS, upload, name.clone());
        bed.desk.around().fault = Some(fault);
        let got = bed.ask(&alice, ask.clone(), b"").await;
        assert_eq!(got.waits(), WhyWait::Node, "{fault:?}");

        // it may stand there already, so the upload cannot get another name
        let other = commit(HERS, upload, part("index/1"));
        let got = bed.ask(&alice, other, b"").await;
        assert_eq!(got.refused(), no_upload(), "{fault:?}");

        let got = bed.ask(&alice, ask.clone(), b"").await;
        let told = got.done::<PackCommitAnswer>();
        assert_eq!(bed.read(&alice, &name).await.body, bytes);
        // and whoever loses this answer too hears that it is there since then
        let got = bed.ask(&alice, ask, b"").await;
        let once_more = got.done::<PackCommitAnswer>();
        let since = (once_more.again, once_more.time);
        assert_eq!(since, (Again::Already, told.time), "{fault:?}");
    }
}

async fn cancelled(bed: &Bed, guest: &Guest, upload: UploadId) -> Cancelled {
    let got = bed.ask(guest, PackCancel { upload }, b"").await;
    got.done::<PackCancelAnswer>().outcome
}

/// RED when `pack_cancel` says "gone" of something that is there, or the other way round.
#[tokio::test]
async fn cancel_says_what_became_of_an_upload() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let none = UploadId::from_bytes([9; 16]);
    assert_eq!(cancelled(&bed, &alice, none).await, Cancelled::NotThere);

    // nobody asked for its commit
    let bytes = pack(1_000);
    let ask = |upload| commit(HERS, upload, name_of(&bytes));
    let upload = bed.upload(&alice, HERS, &bytes).await;
    assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::Now);
    assert_eq!(bed.desk.entries(), ["SessionOpen", "SessionAbort"]);
    assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::NotThere);
    let got = bed.ask(&alice, ask(upload), b"").await;
    assert_eq!(got.refused(), no_upload());

    // its commit got lost on the way there
    let upload = bed.upload(&alice, HERS, &bytes).await;
    bed.desk.around().fault = Some(Fault::LostBefore("Commit"));
    bed.ask(&alice, ask(upload), b"").await;
    assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::Now);
    let got = bed.ask(&alice, ask(upload), b"").await;
    assert_eq!(got.refused(), no_upload());
    let got = bed.read(&alice, &name_of(&bytes)).await;
    assert_eq!(got.status(), Status::NotFound);

    // it counted, and the answer got lost
    let upload = bed.upload(&alice, HERS, &bytes).await;
    bed.desk.around().fault = Some(Fault::LostAfter("Commit"));
    bed.ask(&alice, ask(upload), b"").await;
    for _ in 0..2 {
        assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::Committed);
    }
    let got = bed.read(&alice, &name_of(&bytes)).await;
    assert_eq!(got.body, bytes);
}

/// The metadata group does not answer when somebody cancels. RED when that is taken for "gone".
#[tokio::test]
async fn a_cancel_without_an_answer_is_asked_again() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    bed.desk.around().fault = Some(Fault::LostAfter("Commit"));
    bed.ask(&alice, ask, b"").await;
    bed.desk.around().fault = Some(Fault::LostBefore("SessionAbort"));
    let got = bed.ask(&alice, PackCancel { upload }, b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
    assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::Committed);
}

/// Nobody has heard whether a commit counted, and the group cannot end the upload now. RED when the client hears "it is cancelled": the commit can
/// still come through, and then the file is there that he has cancelled.
#[tokio::test]
async fn an_upload_that_nobody_could_end_is_not_cancelled() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    bed.desk.around().fault = Some(Fault::LostBefore("Commit"));
    bed.ask(&alice, ask, b"").await;
    bed.desk.around().fault = Some(Fault::NotDone("SessionAbort"));
    let got = bed.ask(&alice, PackCancel { upload }, b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
    assert_eq!(cancelled(&bed, &alice, upload).await, Cancelled::Now);
}

/// An object never changes: whoever has read it once has read it for good. RED when a second upload puts other bytes under a
/// name, and when the same bytes count as a mistake: a device that lost its answer sends them once more.
#[tokio::test]
async fn a_name_has_its_bytes_for_good() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (bytes, other) = (pack(500), pack(500));
    let first = bed.part(&alice, "index/0001", &bytes).await;
    let first = first.done::<PackCommitAnswer>();
    assert_eq!(first.again, Again::Now);

    bed.desk.around().now = NOW + 60;
    let same = bed.part(&alice, "index/0001", &bytes).await;
    let same = same.done::<PackCommitAnswer>();
    assert_eq!((same.again, same.time), (Again::Already, first.time));

    let hash = azlin_content::pack::pack_name(&bytes);
    let got = bed.part(&alice, "index/0001", &other).await;
    assert_eq!(got.refused(), conflict(Lost::OtherBytes { hash }));
    let name = part("index/0001");
    assert_eq!(bed.read(&alice, &name).await.body, bytes);

    // somebody deleted it, and it can come back: until then the name stays taken
    bed.hide(&name);
    let got = bed.part(&alice, "index/0001", &bytes).await;
    assert_eq!(got.refused(), conflict(Lost::NoObject));
    assert_eq!(bed.read(&alice, &name).await.status(), Status::NotFound);
}

/// RED when the id of an upload is enough: whoever guesses or overhears one then gives the bytes of another device
/// a name, or throws them away.
#[tokio::test]
async fn an_upload_belongs_to_the_one_who_sent_it() {
    let bed = Bed::new();
    let all = AppPerms::READ.union(AppPerms::WRITE);
    let another = SpaceId::from_bytes([3; 16]);
    let alice = bed.authority.app(ALICE, &[(HERS, all), (another, all)]);
    let alice = bed.guest(&alice).await;
    // somebody else in the same account, with the same rights
    let member = bed.alice().await;
    let bytes = pack(1_000);
    let upload = bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, upload, name_of(&bytes));
    let got = bed.ask(&member, ask.clone(), b"").await;
    assert_eq!(got.refused(), no_upload());
    assert_eq!(cancelled(&bed, &member, upload).await, Cancelled::NotThere);

    let elsewhere = commit(another, upload, name_of(&bytes));
    let got = bed.ask(&alice, elsewhere, b"").await;
    assert_eq!(got.refused(), no_upload());
    // and the name of a pack is the one that its bytes have
    let wrong = commit(HERS, upload, name_of(&pack(1_000)));
    let got = bed.ask(&alice, wrong, b"").await;
    let why = WhyBad::NotAllowed;
    assert_eq!(got.refused(), BadRequest { why }.into());
    bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
}

/// An entry of the log gets room in an account that is full, and a file does not. RED when the class counts only
/// for the room: whoever says "an entry" then stores a file there.
#[tokio::test]
async fn an_upload_becomes_what_it_was_sent_as() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let refused: Refusal = BadRequest {
        why: WhyBad::NotAllowed,
    }
    .into();
    let bytes = pack(1_000);
    let (file, entry) = (name_of(&bytes), part("log/1"));
    for (sent_as, right, wrong) in [
        (bed.put_part(HERS, &bytes), &entry, &file),
        (bed.put(HERS, &bytes), &file, &entry),
    ] {
        let sent = bed.ask(&alice, sent_as, &bytes).await;
        let upload = sent.done::<PackPutAnswer>().upload;
        let got = bed
            .ask(&alice, commit(HERS, upload, wrong.clone()), b"")
            .await;
        assert_eq!(got.refused(), refused, "{wrong:?}");
        let got = bed
            .ask(&alice, commit(HERS, upload, right.clone()), b"")
            .await;
        got.done::<PackCommitAnswer>();
    }
}

/// A file that a stranger sends into a request has its name from the request, which counts it and shows it in the list. RED when a member can bring one
/// as a pack: it stands in no list, and the stranger who has the same name for his file later hears for ever that he has to wait.
#[tokio::test]
async fn a_file_of_a_request_comes_only_through_the_request() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let refused: Refusal = BadRequest {
        why: WhyBad::NotAllowed,
    }
    .into();
    let bytes = pack(1_000);
    let entries = bed.desk.entries();
    let ask = PackPut {
        class: ObjectClass::Drop,
        ..bed.put(HERS, &bytes)
    };
    let got = bed.ask(&alice, ask, &bytes).await;
    assert_eq!(got.refused(), refused);
    assert_eq!(bed.desk.entries(), entries);

    let name = ObjectName::Drop {
        request: RequestId::from_bytes([1; 16]),
        drop: DropId::from_bytes([2; 16]),
    };
    for sent_as in [bed.put(HERS, &bytes), bed.put_part(HERS, &bytes)] {
        let sent = bed.ask(&alice, sent_as, &bytes).await;
        let upload = sent.done::<PackPutAnswer>().upload;
        let ask = commit(HERS, upload, name.clone());
        let got = bed.ask(&alice, ask, b"").await;
        assert_eq!(got.refused(), refused);
    }
}

/// RED when the uploads of a device are not counted, or when an ended one still counts.
#[tokio::test]
async fn a_device_has_so_many_uploads_open() {
    let bed = Bed::with(Rules {
        uploads_per_device: 2,
        ..Rules::STANDARD
    });
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let first = bed.upload(&alice, HERS, &bytes).await;
    let second = bed.upload(&alice, HERS, &bytes).await;
    let before = bed.desk.entries();
    let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
    let Refusal::RetryAfter(RetryAfter { why, .. }) = got.refused() else {
        panic!("{got:?}");
    };
    assert_eq!(why, WhyWait::Uploads);
    assert_eq!(bed.desk.entries(), before, "something was written");

    cancelled(&bed, &alice, first).await;
    bed.upload(&alice, HERS, &bytes).await;
    let ask = commit(HERS, second, name_of(&bytes));
    bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
    bed.upload(&alice, HERS, &bytes).await;
}

/// RED when only the size of the one pack is compared, or when what is being sent at the same time does not count.
#[tokio::test]
async fn an_account_holds_no_more_than_it_paid_for() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let quota = |bytes| {
        let quota = ByteCount::new(bytes);
        bed.desk.change(&ALICE, |row| row.quota = quota);
    };
    let full = |used, limit| -> Refusal {
        let (line, used, limit) = (QuotaLine::Storage, Amount::of(used), Amount::of(limit));
        QuotaExceeded { line, used, limit }.into()
    };
    quota(10_000);
    let bytes = pack(20_000);
    let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
    assert_eq!(got.refused(), full(0, 10_000));
    assert!(bed.desk.entries().is_empty());

    // 6,127 bytes are open and nobody committed them yet: the leader knows of them
    let one = pack(6_000);
    let upload = bed.upload(&alice, HERS, &one).await;
    let two = pack(6_000);
    let got = bed.ask(&alice, bed.put(HERS, &two), &two).await;
    assert_eq!(got.status(), Status::QuotaExceeded);
    let ask = commit(HERS, upload, name_of(&one));
    bed.ask(&alice, ask, b"").await.done::<PackCommitAnswer>();
    let got = bed.ask(&alice, bed.put(HERS, &two), &two).await;
    assert_eq!(got.refused(), full(one.len() as u64, 10_000));

    quota(20_000);
    bed.store(&alice, HERS, &two).await;
}

/// The device chose this server by a map that is not the newest one. RED when nobody compares the numbers, or only them.
#[tokio::test]
async fn whoever_goes_by_an_old_map_hears_of_the_new_one() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let old = bed.put(HERS, &bytes);
    // a newer one, and one that has the same number and says something else
    let hash = MapHash::of("another map with the number 3");
    let another = MapMark::new(MapEpoch::new(3).unwrap(), hash).unwrap();
    for map in [map_number(4), another] {
        bed.desk.around().map = Some(map);
        let got = bed.ask(&alice, old.clone(), &bytes).await;
        assert_eq!(got.refused(), MapStale { map }.into());
    }
    assert!(bed.desk.entries().is_empty());
    // this node has not heard of the map of the device yet, and it can take the pack all the same
    bed.desk.around().map = Some(map_number(2));
    let got = bed.ask(&alice, old, &bytes).await;
    assert_eq!(got.status(), Status::Ok);
}

/// All places for bodies are taken. RED when a body waits without a limit, or gets a place that is not there.
#[tokio::test]
async fn a_node_that_is_busy_says_so_before_it_writes() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let bytes = pack(1_000);
    let (name, _) = bed.store(&alice, HERS, &bytes).await;
    assert_eq!(bed.desk.around().turns, 8, "a place was not given back");
    bed.desk.around().turns = 0;
    let before = bed.desk.entries();
    let got = bed.ask(&alice, bed.put(HERS, &bytes), &bytes).await;
    assert_eq!(got.status(), Status::Overloaded);
    assert_eq!(bed.desk.entries(), before);
    let got = bed.read(&alice, &name).await;
    assert_eq!(got.status(), Status::Overloaded);
}

/// A pack with the old messages of a conversation has the name of a pack. RED when it is listed among the files: a device that
/// builds its index anew would take the messages for a file.
#[tokio::test]
async fn a_pack_of_records_is_no_pack_of_files() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let (file, _) = bed.store(&alice, HERS, &pack(1_000)).await;
    let bytes = records();
    let ask = PackPut {
        class: ObjectClass::Records,
        ..bed.put(HERS, &bytes)
    };
    let upload = bed.ask(&alice, ask, &bytes).await;
    let upload = upload.done::<PackPutAnswer>().upload;
    let records = name_of(&bytes);
    let got = bed
        .ask(&alice, commit(HERS, upload, records.clone()), b"")
        .await;
    got.done::<PackCommitAnswer>();
    for (class, wanted) in [(ObjectClass::Pack, file), (ObjectClass::Records, records)] {
        let ask = ObjectList {
            space: HERS,
            class,
            which: WhichObjects::There,
            after: After::Start,
            most: Count::new(10).unwrap(),
        };
        let got = bed.ask(&alice, ask, b"").await;
        let objects = Objects::decode(&got.body).unwrap().objects.into_vec();
        let names: Vec<ObjectName> = objects.into_iter().map(|object| object.name).collect();
        assert_eq!(names, [wanted], "{class:?}");
    }
}

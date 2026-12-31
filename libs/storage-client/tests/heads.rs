//! The head of a space: what a device takes, what it merges, what it refuses, and that a lost
//! answer makes no second one. The devices here are whole ones, with the program on top of the
//! client that keeps a list of files.

mod common;

use std::{num::NonZeroU64, sync::Arc, time::Duration};

use azlin_chain::{LogEnd, RestoreRefusal, VerifiedRestore};
use azlin_client::{
    BadHead, Base, Client, ClientSettings, Common, Found, HeadStep, Limits, Lost, Moved, Named,
    NewHead, NoNotice, NotDone, NotReady, Ours, Refusal, Survivor, Unsure,
};
use azlin_cluster_map::fixture::{map_key, map_key_of, root};
use azlin_contract::native::{Status, Verb};
use azlin_known::Why;
use azlin_regbase::LeaderTime;
use azlin_seams::{Epoch, RestoreEpoch, SpaceId, Span, VerifyError};
use azlin_space_log::{
    self as log,
    testkit::{at, place},
    Before, Contradiction, Deletions, EndOfList, EntryNumber, EntryRef, KeyChange, Kind, Position,
    Sealed, Unknown, UpTo, WhichList,
};
use azlin_sync_node::HeadValue;
use azlin_wire::{
    head::Header,
    ids::{Again, HeadNumber, ObjectName, RepositoryName},
    refuse::{
        Conflict, Forbidden, HowEnded, Lost as LostTo, MapStale, RetryAfter, WhyForbidden, WhyWait,
    },
    values::Wait,
    verbs::{HeadSetAnswer, MayLose, Pieces, SignedRestore},
};
use azul_testroom::Room;
use common::{
    bytes_of_folder, damage,
    device::{settings, Device, Shared, GUESTS},
    group::{earlier, first_entry, later},
    storage::{some_map, Fate, Head, Storage},
    LIMITS, OTHER_SPACE, SPACE,
};

const ANNA: u8 = 1;
const BOB: u8 = 2;
const CARL: u8 = 3;
const DORA: u8 = 4;

/// The head as the storage has it now.
fn head(storage: &Storage) -> Head {
    storage.state().heads[&SPACE].clone()
}

fn entry_of(head: &Head) -> EntryRef {
    EntryRef::from_head_value(head.value.as_bytes()).unwrap()
}

fn value(entry: &EntryRef) -> HeadValue {
    HeadValue::new(entry.to_head_value())
}

fn number(number: u64) -> EntryNumber {
    EntryNumber::new(number).unwrap()
}

/// Looks, and expects this answer and no other byte in the folder of the client.
async fn hears(device: &Device, notice: Option<&VerifiedRestore>, expected: HeadStep) {
    // The first question of a new client brings the map, and that one is written down.
    device.client.ping().await.unwrap();
    let (before, files) = (bytes_of_folder(device.folder.path()), device.files());
    assert_eq!(device.look(notice).await, expected);
    assert_eq!(bytes_of_folder(device.folder.path()), before);
    assert_eq!(device.files(), files);
}

fn refused(why: impl Into<Refusal>) -> HeadStep {
    HeadStep::Refused(why.into())
}

/// Anna puts so many files into the space, each with an entry of its own: `1.txt`, `2.txt`.
/// Gives the head after each of them.
async fn anna_with(storage: &Storage, shared: &Shared, files: usize) -> (Device, Vec<Head>) {
    let anna = Device::new(storage, shared, ANNA).await;
    let mut heads = Vec::new();
    for file in 1..=files {
        anna.add(&format!("{file}.txt"));
        anna.sync(None).await.unwrap();
        heads.push(head(storage));
    }
    (anna, heads)
}

/// A laptop has worked without a network, and a desktop meanwhile too. One comes while the other is
/// open, and afterwards both files are in both lists.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_without_ours_in_its_history_is_merged_and_never_taken() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (desktop, _) = anna_with(&storage, &shared, 1).await;
    let laptop = Device::new(&storage, &shared, BOB).await;
    laptop.sync(None).await.unwrap();

    laptop.add("laptop.txt");
    desktop.add("desktop.txt");
    desktop.sync(None).await.unwrap();
    match laptop.look(None).await {
        HeadStep::Merge { theirs, .. } => assert_eq!(theirs.entry().entry().number(), number(2)),
        other => panic!("{other:?}"),
    }
    laptop.sync(None).await.unwrap();
    desktop.sync(None).await.unwrap();
    let both = ["1.txt", "desktop.txt", "laptop.txt"];
    assert_eq!(laptop.files(), both);
    assert_eq!(desktop.files(), both);
}

/// The same when the laptop had made its entry already and was switched off before it was sent.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_was_made_and_not_sent_is_merged_after_a_restart() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (desktop, _) = anna_with(&storage, &shared, 1).await;
    let laptop = Device::new(&storage, &shared, BOB).await;
    laptop.sync(None).await.unwrap();
    laptop.add("laptop.txt");
    let HeadStep::Ahead { theirs, .. } = laptop.look(None).await else {
        panic!("the laptop has new work, and nobody else has");
    };
    let entry = laptop.make_entry(theirs.base()).await.unwrap();
    desktop.add("desktop.txt");
    desktop.sync(None).await.unwrap();

    let laptop = laptop.restarted(&storage).await;
    // The entry from before the restart does not fit any more, and nothing takes its place.
    let moved = laptop
        .client
        .move_head(theirs.base(), &laptop.head_of(&entry), None, &laptop.log())
        .await
        .unwrap();
    assert!(
        matches!(moved, Moved::No(HeadStep::Merge { .. })),
        "{moved:?}"
    );
    laptop.sync(None).await.unwrap();
    assert_eq!(laptop.files(), ["1.txt", "desktop.txt", "laptop.txt"]);
}

/// The question gets lost, or the answer, or the node cannot say what became of it. Each time there
/// is one new head and not two.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_is_not_a_second_head() {
    let node_waits = RetryAfter {
        wait: Wait::new(5).unwrap(),
        why: WhyWait::Node,
    };
    for fates in [
        vec![Fate::AnswerLost],
        vec![Fate::QuestionLost],
        vec![Fate::QuestionLost, Fate::QuestionLost, Fate::AnswerLost],
        vec![Fate::Refused(node_waits.into())],
    ] {
        let what = format!("{fates:?}");
        let (storage, shared) = (Storage::start(1), Shared::default());
        let (anna, _) = anna_with(&storage, &shared, 1).await;
        for fate in fates {
            storage.state().fate(Verb::HeadSet, fate);
        }
        anna.add("2.txt");
        let step = anna.sync(None).await.unwrap();
        assert!(matches!(step, HeadStep::Same(_)), "{what}: {step:?}");
        assert_eq!(storage.state().moves, 2, "{what}");
        assert_eq!(head(&storage).number.get(), 2, "{what}");
    }
}

/// Two of three servers are gone. The device hears that too few are there, for a look and for a new
/// head. As soon as one is back the same entry becomes the head, once.
#[tokio::test(flavor = "multi_thread")]
async fn too_few_servers_is_said_as_such() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    let base = ahead(&anna).await;
    let entry = anna.make_entry(&base).await.unwrap();
    let log = anna.log();
    let too_few = RetryAfter {
        wait: Wait::new(5).unwrap(),
        why: WhyWait::TooFew,
    };
    for verb in [Verb::HeadGet, Verb::HeadSet] {
        for _ in 0..LIMITS.attempts {
            let fate = Fate::Refused(too_few.clone().into());
            storage.state().fate(verb, fate);
        }
    }
    let looked = anna.client.look(SPACE, None, &log).await;
    let looks = storage.state().count(Verb::HeadGet);
    let moved = anna
        .client
        .move_head(&base, &anna.head_of(&entry), None, &log)
        .await;
    for why in [looked.unwrap_err(), moved.unwrap_err()] {
        assert!(matches!(why, NotDone::Later { .. }), "{why:?}");
        assert_eq!(
            why.to_string(),
            "too few storage servers are there now; it goes on when one is back"
        );
    }
    let looks_after = storage.state().count(Verb::HeadGet);
    assert_eq!(looks_after, looks, "it has looked for what was not done");
    assert_eq!(storage.state().moves, 1);

    let moved = anna
        .client
        .move_head(&base, &anna.head_of(&entry), None, &log)
        .await;
    assert!(matches!(moved, Ok(Moved::Yes(_))), "{moved:?}");
    assert_eq!(storage.state().moves, 2);
}

/// No answer comes to a look. A look changes nothing, so the device does not say that something may
/// have been done.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_without_an_answer_has_done_nothing() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    for _ in 0..LIMITS.attempts {
        storage.state().fate(Verb::HeadGet, Fate::QuestionLost);
    }
    let looked = anna.client.look(SPACE, None, &anna.log()).await;
    assert_eq!(looked, Err(NotDone::NoAnswer(Lost::Cut)));
}

/// Work of a device that nobody else has, on top of what the storage has. That may be nothing.
async fn ahead(device: &Device) -> Base {
    match device.look(None).await {
        HeadStep::Ahead { theirs, .. } => theirs.base().clone(),
        HeadStep::NoneYet(base) => base,
        other => panic!("new work, and nobody else has any: {other:?}"),
    }
}

/// The device sends its work, and hears nothing of it: this happens to the question, and no answer
/// comes to the look after it.
async fn sent_and_not_heard(storage: &Storage, device: &Device, fate: Fate) {
    let base = ahead(device).await;
    let entry = device.make_entry(&base).await.unwrap();
    {
        let mut state = storage.state();
        state.fate(Verb::HeadSet, fate);
        for _ in 0..LIMITS.attempts {
            state.fate(Verb::HeadGet, Fate::QuestionLost);
        }
    }
    let log = device.log();
    let moved = device
        .client
        .move_head(&base, &device.head_of(&entry), None, &log)
        .await;
    assert!(matches!(moved, Err(NotDone::Unknown(_))), "{moved:?}");
}

/// Anna adds `2.txt`, and the answer gets lost. She thinks better of it and deletes the file, and only
/// then the storage can be reached again. It has her entry with the file. A client that takes that for
/// the work of somebody else brings the file back.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_was_deleted_after_a_lost_answer_stays_deleted() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    sent_and_not_heard(&storage, &anna, Fate::AnswerLost).await;
    assert_eq!(storage.state().moves, 2, "it has arrived");
    anna.remove("2.txt");

    let anna = anna.restarted(&storage).await;
    anna.sync(None).await.unwrap();
    assert_eq!(anna.files(), ["1.txt"]);
    assert_eq!(storage.state().moves, 3);
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    assert_eq!(bob.files(), ["1.txt"]);
}

/// The same, and Bob has gone on from her entry meanwhile. Now the two have to be merged, and the step
/// says from where: from the entry that has `2.txt`. So the program sees that she has deleted it.
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_after_a_lost_answer_begins_at_the_entry_that_arrived() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    sent_and_not_heard(&storage, &anna, Fate::AnswerLost).await;
    let hers = entry_of(&head(&storage));
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    bob.add("bob.txt");
    bob.sync(None).await.unwrap();

    anna.remove("2.txt");
    match anna.look(None).await {
        HeadStep::Merge {
            after: Some(after),
            theirs,
            ..
        } => {
            assert_eq!(after.entry(), &hers);
            assert_eq!(theirs.entry().entry(), &entry_of(&head(&storage)));
        }
        other => panic!("{other:?}"),
    }
}

/// Anna's entry with `2.txt` is stuck on the way. The storage still shows the old head, so after she
/// has deleted `1.txt` another entry of hers goes out, on top of the same one. Right before it the
/// first one arrives.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_that_arrives_late_is_not_taken_for_a_strangers() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    sent_and_not_heard(&storage, &anna, Fate::Late).await;
    assert_eq!(storage.state().moves, 1, "it has not arrived yet");
    anna.remove("1.txt");
    anna.sync(None).await.unwrap();
    assert_eq!(anna.files(), ["2.txt"]);
    assert_eq!(storage.state().moves, 3);
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    assert_eq!(bob.files(), ["2.txt"]);
}

/// Anna has sent `2.txt` and has heard that it is there. Then the data of her program comes back from an
/// older backup, and the folder of the client stays as it is. The program has never had `2.txt` now. A
/// client that takes her new work for work after that entry deletes the file for everybody.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_from_a_backup_has_deleted_nothing() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 1).await;
    let of_the_backup = anna.ours();
    anna.add("2.txt");
    anna.sync(None).await.unwrap();

    anna.remove("2.txt");
    anna.set_ours(of_the_backup);
    anna.add("3.txt");
    match anna.look(None).await {
        HeadStep::Merge {
            after: Some(after), ..
        } => assert_eq!(after.entry(), &entry_of(&heads[0])),
        other => panic!("{other:?}"),
    }
    anna.sync(None).await.unwrap();
    assert_eq!(anna.files(), ["1.txt", "2.txt", "3.txt"]);
}

/// The same with an entry that is still stuck on the way when the program looks. The look has seen that
/// the program goes by the first entry, so the one that arrives later is a stranger's to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_from_a_backup_forgets_what_was_sent() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 1).await;
    let of_the_backup = anna.ours();
    anna.add("2.txt");
    sent_and_not_heard(&storage, &anna, Fate::Late).await;
    anna.remove("2.txt");
    anna.set_ours(of_the_backup);
    assert!(matches!(anna.look(None).await, HeadStep::Same(_)));

    // Right before Bob's entry hers arrives.
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    bob.add("bob.txt");
    bob.sync(None).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "2.txt", "bob.txt"]);
    anna.add("3.txt");
    match anna.look(None).await {
        HeadStep::Merge {
            after: Some(after), ..
        } => assert_eq!(after.entry(), &entry_of(&heads[0])),
        other => panic!("{other:?}"),
    }
}

/// Anna's first entry with `1.txt` has arrived, and once she has heard of it and once not. She takes the
/// space off her computer, adds it again, and puts a file there before the program has looked. It has no
/// `1.txt`, and nobody has deleted that one. A client that still goes by what it has sent sends a list
/// without it.
#[tokio::test(flavor = "multi_thread")]
async fn a_space_that_is_added_again_deletes_nothing() {
    for is_heard in [true, false] {
        let (storage, shared) = (Storage::start(1), Shared::default());
        let anna = Device::new(&storage, &shared, ANNA).await;
        anna.add("1.txt");
        if is_heard {
            anna.sync(None).await.unwrap();
        } else {
            sent_and_not_heard(&storage, &anna, Fate::AnswerLost).await;
        }
        assert_eq!(storage.state().moves, 1);

        anna.begins_anew().await;
        anna.add("new.txt");
        anna.sync(None).await.unwrap();
        let bob = Device::new(&storage, &shared, BOB).await;
        bob.sync(None).await.unwrap();
        for device in [&anna, &bob] {
            assert_eq!(device.files(), ["1.txt", "new.txt"], "{is_heard}");
        }
    }
}

/// Anna's entry with `2.txt` is stuck on the way, and she deletes the file again. Her files are those of
/// the old head now, and the storage still shows that one. A client that calls this the same is done with
/// it, and then the entry arrives and brings the file to everybody.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_was_taken_back_on_the_way_stays_away() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    sent_and_not_heard(&storage, &anna, Fate::Late).await;
    anna.remove("2.txt");
    anna.sync(None).await.unwrap();
    // Hers with the file, which arrives now, and the one after it without the file.
    assert_eq!(storage.state().moves, 3);
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    for device in [&anna, &bob] {
        assert_eq!(device.files(), ["1.txt"]);
        assert!(matches!(device.look(None).await, HeadStep::Same(_)));
    }
}

/// Anna adds `2.txt`, Bob deletes it, and she puts it back. Her files are the same as in the entry that
/// she sent before. That one has arrived long ago, and the file is new all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_put_back_is_new_work() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 2).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    bob.remove("2.txt");
    bob.sync(None).await.unwrap();
    anna.sync(None).await.unwrap();
    assert_eq!(anna.files(), ["1.txt"]);

    anna.add("2.txt");
    let step = anna.look(None).await;
    assert!(matches!(step, HeadStep::Ahead { .. }), "{step:?}");
    for device in [&anna, &bob] {
        device.sync(None).await.unwrap();
        assert_eq!(device.files(), ["1.txt", "2.txt"]);
    }
}

/// The first attempt arrives late, and after it the space gets a new key. The node says "that is an old
/// key" to the second attempt. A program that believed it would make the same work a second time. That
/// holds inside one call, and also when the first call has given up and the program calls again.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_that_arrived_before_the_key_changed_is_there() {
    for looks_that_get_lost in [0, LIMITS.attempts] {
        let (storage, shared) = (Storage::start(1), Shared::default());
        let (anna, _) = anna_with(&storage, &shared, 1).await;
        anna.add("2.txt");
        let base = ahead(&anna).await;
        let entry = anna.make_entry(&base).await.unwrap();
        let old_key = Conflict {
            with: LostTo::KeyEpoch {
                epoch: Epoch::new(2).unwrap(),
            },
        };
        {
            let mut state = storage.state();
            state.fate(Verb::HeadSet, Fate::Late);
            state.fate(Verb::HeadSet, Fate::Refused(old_key.into()));
            for _ in 0..looks_that_get_lost {
                state.fate(Verb::HeadGet, Fate::QuestionLost);
            }
        }
        let log = anna.log();
        let mut moved = anna
            .client
            .move_head(&base, &anna.head_of(&entry), None, &log)
            .await;
        if looks_that_get_lost > 0 {
            assert!(matches!(moved, Err(NotDone::Unknown(_))), "{moved:?}");
            moved = anna
                .client
                .move_head(&base, &anna.head_of(&entry), None, &log)
                .await;
        }
        assert!(matches!(moved, Ok(Moved::Yes(_))), "{moved:?}");
        assert_eq!(storage.state().moves, 2);
    }
}

/// The answer gets lost, and what the device finds out after it does not say whether the entry has
/// arrived: once the storage shows an old head, and once the node wants a newer map and has none that
/// is good. "It is not the head" and "it never left" would both be a guess.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_lost_answer_nobody_says_that_nothing_was_done() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    anna.add("3.txt");
    let base = ahead(&anna).await;
    let entry = anna.make_entry(&base).await.unwrap();
    let log = anna.log();
    storage.state().fate(Verb::HeadSet, Fate::QuestionLost);
    storage.state().heads.insert(SPACE, heads[0].clone());
    let moved = anna
        .client
        .move_head(&base, &anna.head_of(&entry), None, &log)
        .await;
    assert_eq!(moved, Ok(Moved::NotKnown(refused(BadHead::Rollback))));

    let map = some_map(2);
    {
        let mut state = storage.state();
        state.heads.insert(SPACE, heads[1].clone());
        state.map = Some((map, b"no map".to_vec()));
        state.fate(Verb::HeadSet, Fate::QuestionLost);
        state.fate(Verb::HeadSet, Fate::Refused(MapStale { map }.into()));
    }
    let moved = anna
        .client
        .move_head(&base, &anna.head_of(&entry), None, &log)
        .await;
    assert_eq!(moved, Err(NotDone::Unknown(Lost::Cut)));
}

/// The node says each time that the entry is the head now, under a number that it cannot have. The
/// head itself stays where it was. The device does not go on asking for ever.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_cannot_be_true_is_not_waited_out() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    let base = ahead(&anna).await;
    let entry = anna.make_entry(&base).await.unwrap();
    for _ in 0..4 * LIMITS.attempts {
        let answer = HeadSetAnswer {
            again: Again::Now,
            number: HeadNumber::new(9).unwrap(),
            hash: value(&entry).hash(),
            time: LeaderTime::from_secs(1_800_000_000),
            pieces: Pieces::Home {
                may_lose: MayLose::NoServer,
            },
        };
        storage.state().fate(Verb::HeadSet, Fate::says(answer));
    }
    let before = storage.state().count(Verb::HeadSet);
    let log = anna.log();
    let moved = anna
        .client
        .move_head(&base, &anna.head_of(&entry), None, &log)
        .await;
    assert_eq!(moved, Err(NotDone::Unknown(Lost::Odd)));
    let sent = storage.state().count(Verb::HeadSet) - before;
    assert_eq!(sent, LIMITS.attempts as usize);
}

/// The new head has arrived, and the program died before it could write that down. Until it starts
/// again somebody else has gone on from there. Its work is in the history, so there is nothing to
/// merge and nothing to send.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_has_arrived_is_recognised_after_a_crash() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    let HeadStep::Ahead { theirs, .. } = anna.look(None).await else {
        panic!("new work, and nobody else has any");
    };
    let entry = anna.make_entry(theirs.base()).await.unwrap();
    let moved = anna
        .client
        .move_head(theirs.base(), &anna.head_of(&entry), None, &anna.log())
        .await
        .unwrap();
    assert!(matches!(moved, Moved::Yes(_)), "{moved:?}");
    assert!(
        matches!(anna.ours(), Some(Ours::Unsent { .. })),
        "nobody wrote down that it is there"
    );

    let anna = anna.restarted(&storage).await;
    assert!(matches!(anna.look(None).await, HeadStep::Same(_)));
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    bob.add("bob.txt");
    bob.sync(None).await.unwrap();
    let step = anna.look(None).await;
    assert!(matches!(step, HeadStep::Forward { .. }), "{step:?}");
    anna.sync(None).await.unwrap();
    assert_eq!(anna.files(), ["1.txt", "2.txt", "bob.txt"]);
    assert_eq!(storage.state().moves, 3);
}

/// Nobody makes a head out of work that this device has not written down, and none on a base that is
/// not the one of the entry.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_that_does_not_fit_is_not_sent() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    let HeadStep::Ahead { theirs, .. } = anna.look(None).await else {
        panic!("new work, and nobody else has any");
    };
    let base = theirs.base();
    let mut body = anna.body(base);
    body.number = number(7);
    let gap = anna.store_entry(&body).await.unwrap();
    let send = |entry: EntryRef| {
        let (client, log, new) = (&anna.client, anna.log(), anna.head_of(&entry));
        async move { client.move_head(base, &new, None, &log).await.unwrap() }
    };
    let moved = send(gap).await;
    let numbers = log::Refusal::Numbers {
        before: 1,
        number: number(7),
    };
    assert_eq!(moved, Moved::NotSent(NotReady::Entry(numbers)));

    let entry = anna.make_entry(base).await.unwrap();
    let ours = anna.ours();
    anna.set_ours(base.entry().cloned().map(Ours::At));
    assert_eq!(send(entry).await, Moved::NotSent(NotReady::NotOurs));
    assert_eq!(
        storage.state().count(Verb::HeadSet),
        1,
        "only the first file"
    );
    anna.set_ours(ours);

    // The storage cannot open the entry, so it goes by the names beside it.
    let new = anna.head_of(&entry);
    let another = |number: usize| Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse(&format!("list/{number}")).unwrap(),
        },
        ..new.needs[0].clone()
    };
    let lists = [
        (vec![], vec![], NotReady::EntryNotNamed),
        (vec![another(1)], vec![], NotReady::EntryNotNamed),
        (
            new.needs.clone(),
            new.needs.clone(),
            NotReady::NeededAndFreed,
        ),
        (
            new.needs.clone(),
            (0..1026).map(another).collect(),
            NotReady::TooManyNames { count: 1026 },
        ),
    ];
    for (needs, freed, why) in lists {
        let new = NewHead {
            entry,
            needs,
            freed,
        };
        let moved = anna.client.move_head(base, &new, None, &anna.log()).await;
        assert_eq!(moved, Ok(Moved::NotSent(why)));
    }
    assert_eq!(storage.state().count(Verb::HeadSet), 1);
    assert!(matches!(send(entry).await, Moved::Yes(_)));
}

/// The storage lost its newest data, or somebody plays an old answer back.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_head_is_refused_after_a_restart() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 3).await;
    let anna = anna.restarted(&storage).await;
    storage.state().heads.insert(SPACE, heads[1].clone());
    hears(&anna, None, refused(BadHead::Rollback)).await;
    // Another entry under the number that this device knows.
    storage.state().show(SPACE, 3, heads[1].value.clone(), 0);
    hears(&anna, None, refused(BadHead::TwoHeads)).await;
    storage.state().heads.insert(SPACE, heads[2].clone());
    assert!(matches!(anna.look(None).await, HeadStep::Same(_)));
}

/// Bob's phone tells his new laptop that the space is at head 3. A server that hides the last work shows head 2. The laptop has never seen a
/// head, and it knows better.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_refuses_a_head_older_than_the_one_it_was_told_of() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 3).await;
    let newest = anna.client.newest_seen(SPACE).await.unwrap();
    let bob = Device::new(&storage, &shared, BOB).await;
    let bob = bob.restarted_without_folder(&storage).await;
    let newest = newest.expect("Anna has seen a head");
    bob.client.join_noted(SPACE, None, newest).await.unwrap();
    assert_eq!(bob.client.newest_seen(SPACE).await.unwrap(), Some(newest));

    storage.state().heads.insert(SPACE, heads[1].clone());
    hears(&bob, None, refused(BadHead::Rollback)).await;
    // Other files under the number that he was told of, and no head at all.
    storage.state().show(SPACE, 3, heads[1].value.clone(), 0);
    hears(&bob, None, refused(BadHead::TwoHeads)).await;
    storage.state().heads.clear();
    hears(&bob, None, refused(BadHead::Vanished)).await;
    storage.state().heads.insert(SPACE, heads[2].clone());
    assert!(matches!(bob.look(None).await, HeadStep::Forward { .. }));
}

/// The device has work that was not sent. An old head looks like something that it could go on
/// from, and it would throw away what the others did since.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_head_is_a_rollback_and_not_ahead() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    anna.add("3.txt");
    storage.state().heads.insert(SPACE, heads[0].clone());
    hears(&anna, None, refused(BadHead::Rollback)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_head_where_there_was_one_is_an_alarm() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    storage.state().heads.clear();
    hears(&anna, None, refused(BadHead::Vanished)).await;
    // The folder of the client is lost, and the program still has its files. Nothing is taken for
    // new by itself, and when the person says so, the files still speak against it.
    let anna = anna.restarted_without_folder(&storage).await;
    hears(&anna, None, HeadStep::NotKnown(Unsure::NeverJoined)).await;
    anna.client.join(SPACE, None).await.unwrap();
    hears(&anna, None, refused(BadHead::Vanished)).await;
    // For somebody who is here for the first time it is an empty space.
    let bob = Device::new(&storage, &shared, BOB).await;
    assert!(matches!(bob.look(None).await, HeadStep::NoneYet(_)));
}

/// The note of what this device has seen is damaged. That is not the same as having seen nothing:
/// a device that began anew would take every older state.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_note_is_no_new_beginning() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    damage(anna.folder.path(), "seen-");
    let unreadable = HeadStep::NotKnown(Unsure::Memory(Why::Unreadable));
    hears(&anna, None, unreadable.clone()).await;
    assert!(
        anna.client.join(SPACE, None).await.is_err(),
        "it has begun anew"
    );
    hears(&anna, None, unreadable).await;
}

/// The storage was set back to a copy that has the first file only. With the signed notice of it
/// the device goes on from there, and the second file, which only it has now, is offered again.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_restore_is_the_one_exception_and_keeps_what_only_we_have() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let unannounced = BadHead::UnannouncedRestore {
        restores: RestoreEpoch::new(1),
    };
    hears(&anna, None, refused(unannounced)).await;

    // The signature is good, and it is about another entry than the one that the storage shows.
    let other = announced(&storage, &anna, SPACE, end_of(&heads[1])).await;
    let not_that = log::Refusal::NotTheRestored {
        epoch: RestoreEpoch::new(1),
        set_back_to: UpTo::Entry(entry_of(&heads[1]).point),
        shown: number(1),
    };
    hears(&anna, Some(&other), refused(not_that)).await;

    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    match anna.look(Some(&notice)).await {
        HeadStep::Restored {
            epoch,
            common: Common::Entry { entry, deletions },
            theirs: Survivor::Head(theirs),
            ..
        } => {
            assert_eq!(epoch, RestoreEpoch::new(1));
            assert_eq!(entry.entry(), &entry_of(&heads[0]));
            assert_eq!(deletions, Deletions::Offered);
            assert_eq!(theirs.entry().entry(), &entry_of(&heads[0]));
        }
        other => panic!("{other:?}"),
    }
    anna.sync(Some(&notice)).await.unwrap();
    assert_eq!(anna.files(), ["1.txt", "2.txt"]);
    let now = head(&storage);
    assert_eq!((now.number.get(), now.restores), (4, RestoreEpoch::new(1)));

    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(Some(&notice)).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "2.txt"]);
}

/// What a storage does after a restore: the old entry gets the number after the highest that was
/// ever given out.
fn set_back(storage: &Storage, to: &Head) {
    set_back_with(storage, to, 1);
}

/// The same with the number of the restore.
fn set_back_with(storage: &Storage, to: &Head, restore: u64) {
    let next = head(storage).number.get() + 1;
    let mut state = storage.state();
    state.restores.insert(SPACE, RestoreEpoch::new(restore));
    state.show(SPACE, next, to.value.clone(), restore);
}

/// What the signed notice of a restore says about the space, when this was the head in the copy.
fn end_of(head: &Head) -> LogEnd {
    let point = entry_of(head).point;
    LogEnd::Entry {
        number: NonZeroU64::new(point.number.get()).unwrap(),
        hash: point.hash,
    }
}

/// The operator announces the restore, and the client of this device fetches the notice and checks it.
async fn announced(
    storage: &Storage,
    device: &Device,
    space: SpaceId,
    end: LogEnd,
) -> VerifiedRestore {
    announced_with(storage, device, space, end, 1).await
}

/// The same with the number of the restore.
async fn announced_with(
    storage: &Storage,
    device: &Device,
    space: SpaceId,
    end: LogEnd,
    restore: u64,
) -> VerifiedRestore {
    storage.announce(&[map_key(0)], restore, space, end);
    let number = RestoreEpoch::new(restore);
    match device.client.restore_record(space, number).await.unwrap() {
        Found::Here(notice) => notice,
        Found::NotThere => panic!("there is none"),
    }
}

/// The copy is from before the first file. The space has no head, and what the device has goes
/// there again.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_to_nothing_deletes_nothing() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    storage.state().heads.clear();
    storage.state().restores.insert(SPACE, RestoreEpoch::new(1));
    // The storage says so, and nobody has signed it.
    let unannounced = BadHead::UnannouncedRestore {
        restores: RestoreEpoch::new(1),
    };
    hears(&anna, None, refused(unannounced)).await;
    // In this copy there was a file, so the storage has to show a head.
    let with_a_file = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    hears(&anna, Some(&with_a_file), refused(BadHead::Vanished)).await;

    let notice = announced(&storage, &anna, SPACE, LogEnd::Empty).await;
    let step = anna.look(Some(&notice)).await;
    assert!(
        matches!(
            step,
            HeadStep::Restored {
                theirs: Survivor::Nothing(_),
                ..
            }
        ),
        "{step:?}"
    );
    anna.sync(Some(&notice)).await.unwrap();
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(Some(&notice)).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "2.txt"]);
}

/// A server would like to go back to an older state and has no signature for it. It makes a key of its
/// own, or it changes something in a notice that is signed.
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_the_operator_did_not_sign_like_this_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    let (number, end) = (RestoreEpoch::new(1), end_of(&heads[0]));
    let ask = || anna.client.restore_record(SPACE, number);
    assert!(matches!(ask().await, Ok(Found::NotThere)));

    // It says that it is the first map key, like the real one, and the root has not vouched for it.
    storage.announce(&[map_key_of(&root(), 0, 9)], 1, SPACE, end);
    let refused = |why| NoNotice::Refused(RestoreRefusal::BadSignature(why));
    assert_eq!(ask().await.unwrap_err(), refused(VerifyError::BadKey));

    storage.announce(&[map_key(0)], 1, SPACE, end);
    let signed = storage.state().notices[&(SPACE, number)].clone();
    let mut changed = SignedRestore::decode(&signed).unwrap();
    changed.time = LeaderTime::from_secs(changed.time.as_secs() + 1);
    let at = (SPACE, number);
    storage
        .state()
        .notices
        .insert(at, changed.encode().unwrap());
    assert_eq!(ask().await.unwrap_err(), refused(VerifyError::BadSignature));

    // The notice of the next restore, under the number of this one.
    storage.announce(&[map_key(0)], 2, SPACE, end);
    let next = storage.state().notices[&(SPACE, RestoreEpoch::new(2))].clone();
    storage.state().notices.insert(at, next);
    let odd = NoNotice::NotDone(NotDone::NoAnswer(Lost::Odd));
    assert_eq!(ask().await.unwrap_err(), odd);

    storage.state().notices.insert(at, signed);
    assert!(matches!(ask().await, Ok(Found::Here(_))));
}

/// The operator has replaced the map key, and this device still has the map from before. The notice by
/// the new key is a reason to fetch the new map. From then on the old key sets nobody back.
#[tokio::test(flavor = "multi_thread")]
async fn a_notice_counts_by_the_newest_map_key_alone() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    let end = end_of(&heads[0]);
    let ask = || anna.client.restore_record(SPACE, RestoreEpoch::new(1));
    storage.publish_map_by(&map_key(1), 2);
    storage.announce(&[map_key(1)], 1, SPACE, end);
    assert!(matches!(ask().await, Ok(Found::Here(_))));

    // The operator has signed an old notice again. The first signature does not count here any more,
    // and the second does.
    storage.announce(&[map_key(0), map_key(1)], 1, SPACE, end);
    assert!(matches!(ask().await, Ok(Found::Here(_))));
    storage.announce(&[map_key(0)], 1, SPACE, end);
    let why = RestoreRefusal::BadSignature(VerifyError::BadKey);
    assert_eq!(ask().await.unwrap_err(), NoNotice::Refused(why));
}

/// The storage was set back once, and somebody makes a space after that. Nothing of it was ever lost,
/// so its count of restores is 0, and that is no lie of the server.
#[tokio::test(flavor = "multi_thread")]
async fn a_space_from_after_a_restore_is_not_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    let mut devices = Vec::new();
    for person in [ANNA, BOB] {
        let mut device = Device::new(&storage, &shared, person).await;
        device.space = OTHER_SPACE;
        device
            .client
            .join(OTHER_SPACE, Some(&notice))
            .await
            .unwrap();
        devices.push(device);
    }
    devices[0].add("new.txt");
    for device in &devices {
        device.sync(Some(&notice)).await.unwrap();
        assert_eq!(device.files(), ["new.txt"]);
    }
    let restores = storage.state().heads[&OTHER_SPACE].restores;
    assert_eq!(restores, RestoreEpoch::new(0));
}

/// The account is full, so the next file is refused. The person deletes one to make room, and that is
/// an entry and a head.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_account_takes_no_file_and_still_deletes() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 2).await;
    storage.state().full = true;
    let pack = shared.seals.seal(SPACE, b"a film");
    match anna.client.store(SPACE, pack).await.unwrap_err() {
        NotDone::Refused(why) => assert_eq!(why.to_show().status(), Status::QuotaExceeded),
        other => panic!("{other:?}"),
    }
    anna.remove("1.txt");
    anna.sync(None).await.unwrap();
    assert_eq!(storage.state().moves, 3);
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    assert_eq!(bob.files(), ["2.txt"]);
}

/// The program is closed while it is still sending again what the storage lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_stays_open_until_it_is_healed() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    let mut anna = anna;
    for _ in 0..2 {
        let step = anna.look(Some(&notice)).await;
        assert!(matches!(step, HeadStep::Restored { .. }), "{step:?}");
        anna = anna.restarted(&storage).await;
    }
    anna.sync(Some(&notice)).await.unwrap();
    let anna = anna.restarted(&storage).await;
    let step = anna.look(Some(&notice)).await;
    assert!(matches!(step, HeadStep::Same(_)), "{step:?}");
}

/// The folder of the client is gone, and the files of the program are not. The device begins again
/// with the notice of a restore that took its last file out of the storage. That is no second
/// history: it hears of the restore, and offers the file again.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_is_no_alarm_after_the_folder_was_lost() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    let ours = anna.ours().unwrap();
    let mut anna = anna.restarted_without_folder(&storage).await;
    anna.client.join(SPACE, Some(&notice)).await.unwrap();
    let number = RestoreEpoch::new(1);
    for _ in 0..2 {
        match anna.look(Some(&notice)).await {
            HeadStep::Restored {
                epoch,
                common: Common::Entry { entry, .. },
                ours: still,
                theirs: Survivor::Head(theirs),
            } => {
                assert_eq!((epoch, still), (number, ours.clone()));
                assert_eq!(entry.entry(), &entry_of(&heads[0]));
                assert_eq!(theirs.entry().entry(), &entry_of(&heads[0]));
            }
            other => panic!("{other:?}"),
        }
        // Whoever says too early that it is done hears of it again: the files say something else.
        anna.client.healed(SPACE, number).await.unwrap();
        anna = anna.restarted(&storage).await;
    }
    anna.sync(Some(&notice)).await.unwrap();
    let step = anna.look(Some(&notice)).await;
    assert!(matches!(step, HeadStep::Same(_)), "{step:?}");
    assert_eq!(anna.files(), ["1.txt", "2.txt"]);
}

/// The same with a copy from before the first file: there is no head at all. When the storage loses
/// what was made after the restore, the notice explains nothing any more.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_to_nothing_is_no_alarm_after_the_folder_was_lost() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 2).await;
    storage.state().heads.clear();
    storage.state().restores.insert(SPACE, RestoreEpoch::new(1));
    let notice = announced(&storage, &anna, SPACE, LogEnd::Empty).await;
    let anna = anna.restarted_without_folder(&storage).await;
    anna.client.join(SPACE, Some(&notice)).await.unwrap();
    let step = anna.look(Some(&notice)).await;
    assert!(
        matches!(
            step,
            HeadStep::Restored {
                theirs: Survivor::Nothing(_),
                ..
            }
        ),
        "{step:?}"
    );
    anna.sync(Some(&notice)).await.unwrap();
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(Some(&notice)).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "2.txt"]);

    storage.state().heads.clear();
    let anna = anna.restarted_without_folder(&storage).await;
    anna.client.join(SPACE, Some(&notice)).await.unwrap();
    hears(&anna, Some(&notice), refused(BadHead::Vanished)).await;
}

/// A restore explains what is missing from before it, and no more. The storage loses an entry that
/// was made after the restore, and another history goes on in its place.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_does_not_explain_what_is_lost_after_it() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let after_the_restore = head(&storage);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    anna.sync(Some(&notice)).await.unwrap();

    storage.state().heads.insert(SPACE, after_the_restore);
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(Some(&notice)).await.unwrap();
    for file in ["b.txt", "c.txt"] {
        bob.add(file);
        bob.sync(Some(&notice)).await.unwrap();
    }
    assert_eq!(head(&storage).number.get(), 5);
    let other = HeadStep::Refused(Refusal::OtherHistory);
    hears(&anna, Some(&notice), other).await;
}

/// Bob and a hacked server use a true restore. The copy ends with entry 3, and the history that they
/// show goes on from entry 1. Its newest entry looks right by itself. A device that has less than the
/// copy sees it on the way back, and so does one that has more.
#[tokio::test(flavor = "multi_thread")]
async fn a_history_that_leaves_out_the_copy_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 4).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    storage.state().heads.insert(SPACE, heads[0].clone());
    let HeadStep::Forward { theirs } = bob.look(None).await else {
        panic!("there is a first file");
    };
    storage.state().heads.insert(SPACE, heads[1].clone());
    carl.sync(None).await.unwrap();
    storage.state().heads.insert(SPACE, heads[3].clone());
    set_back(&storage, &heads[2]);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[2])).await;

    let restore = RestoreEpoch::new(1);
    let mut body = bob.body(theirs.base());
    body.number = number(6);
    body.restore_epoch = restore;
    let on_the_first = bob.store_entry(&body).await.unwrap();
    body.number = number(7);
    body.before = Before::After(on_the_first);
    let newest = bob.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 7, value(&newest), 1);
    let leaves_out = log::Refusal::NotOnTheRestored {
        number: number(6),
        epoch: restore,
        set_back_to: UpTo::Entry(entry_of(&heads[2]).point),
    };
    for device in [&anna, &carl] {
        hears(device, Some(&notice), refused(leaves_out)).await;
    }
}

/// Expects a restore with this number, that this head has the newest entry that the device and the
/// storage both have, and that the program may offer deletions or not.
fn is_restored(step: &HeadStep, restore: u64, both_have: &Head, may_delete: Deletions) {
    match step {
        HeadStep::Restored {
            epoch,
            common: Common::Entry { entry, deletions },
            ..
        } => {
            assert_eq!(*epoch, RestoreEpoch::new(restore));
            assert_eq!(entry.entry(), &entry_of(both_have));
            assert_eq!(*deletions, may_delete);
        }
        other => panic!("{other:?}"),
    }
}

/// The storage does not have this entry any more, and neither does the program of the device.
fn is_gone(storage: &Storage, device: &Device, entry: &EntryRef) {
    let name = RepositoryName::parse(&entry.object()).unwrap();
    let at = (SPACE, ObjectName::Repository { name });
    storage.state().objects.remove(&at).expect("it was there");
    device.cannot_read(None);
}

/// Anna's laptop was off during two restores. The first one lost her last entries, and the second one
/// brought a copy that is newer than that. The notice of the second does not say why hers are gone,
/// so the client asks for the first one too.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_off_during_two_restores_hears_of_both() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 3).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    set_back(&storage, &heads[0]);
    let first = announced(&storage, &bob, SPACE, end_of(&heads[0])).await;
    bob.sync(Some(&first)).await.unwrap();
    bob.add("bob.txt");
    bob.sync(Some(&first)).await.unwrap();
    let after_the_first = head(&storage);
    set_back_with(&storage, &after_the_first, 2);
    let end = end_of(&after_the_first);
    let second = announced_with(&storage, &bob, SPACE, end, 2).await;

    // A server that hides the first notice gets an alarm, and nothing is taken.
    let of_the_first = (SPACE, RestoreEpoch::new(1));
    let hidden = storage.state().notices.remove(&of_the_first).unwrap();
    let other = HeadStep::Refused(Refusal::OtherHistory);
    hears(&anna, Some(&second), other).await;
    storage.state().notices.insert(of_the_first, hidden);

    // The entry between the two is gone, as after a prune. With both notices nobody needs it.
    is_gone(&storage, &anna, &entry_of(&heads[1]));
    let step = anna.look(Some(&second)).await;
    is_restored(&step, 2, &heads[0], Deletions::Offered);
    anna.sync(Some(&second)).await.unwrap();
    assert_eq!(anna.files(), ["1.txt", "2.txt", "3.txt", "bob.txt"]);
}

/// The first restore loses `2.txt`, and Bob comes into the space after it. The third one brings a
/// better copy, with `2.txt` in it. Bob never had that file. A client that says "you both had it"
/// makes his program delete it, so what counts is how far the first restore went.
#[tokio::test(flavor = "multi_thread")]
async fn a_better_copy_has_files_that_this_device_never_had() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 2).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    set_back(&storage, &heads[0]);
    let first = announced(&storage, &bob, SPACE, end_of(&heads[0])).await;
    bob.sync(Some(&first)).await.unwrap();
    bob.add("bob.txt");
    bob.sync(Some(&first)).await.unwrap();
    let after_the_first = head(&storage);
    set_back_with(&storage, &after_the_first, 2);
    let end = end_of(&after_the_first);
    let second = announced_with(&storage, &bob, SPACE, end, 2).await;
    bob.sync(Some(&second)).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "bob.txt"]);

    set_back_with(&storage, &heads[1], 3);
    let third = announced_with(&storage, &bob, SPACE, end_of(&heads[1]), 3).await;
    let step = bob.look(Some(&third)).await;
    is_restored(&step, 3, &heads[0], Deletions::NotOffered);
    bob.sync(Some(&third)).await.unwrap();
    assert_eq!(bob.files(), ["1.txt", "2.txt", "bob.txt"]);
}

/// The restore lost nothing that Carl has: his last entry is in the history. The entry itself was
/// deleted by a prune, and he does not need it to know that.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_does_not_ask_for_an_entry_that_a_prune_took() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 1).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    carl.sync(None).await.unwrap();
    anna.add("2.txt");
    anna.sync(None).await.unwrap();
    let copy = head(&storage);
    set_back(&storage, &copy);
    let notice = announced(&storage, &carl, SPACE, end_of(&copy)).await;
    is_gone(&storage, &carl, &entry_of(&heads[0]));
    let step = carl.look(Some(&notice)).await;
    assert!(
        matches!(
            step,
            HeadStep::Restored {
                common: Common::Ours,
                ..
            }
        ),
        "{step:?}"
    );
}

/// A guest's account has taken an old laptop out of its team log at place 12. The guest's new laptop
/// names that place in entry 2, so everybody in the space knows. The storage is set back to entry 3,
/// and the old laptop tries again with a client that sends everything. Carl was ahead of the copy, and
/// he still knows of place 12.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_does_not_let_the_old_device_of_a_guest_back_in() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    carl.sync(None).await.unwrap();
    let new_laptop = Device::of_a_guest(&storage, &shared, 4, 12).await;
    new_laptop.sync(None).await.unwrap();
    new_laptop.add("guest.txt");
    new_laptop.sync(None).await.unwrap();
    let mut heads = Vec::new();
    for file in ["3.txt", "4.txt"] {
        anna.sync(None).await.unwrap();
        anna.add(file);
        anna.sync(None).await.unwrap();
        heads.push(head(&storage));
    }
    carl.sync(None).await.unwrap();

    set_back(&storage, &heads[0]);
    let notice = announced(&storage, &carl, SPACE, end_of(&heads[0])).await;
    carl.sync(Some(&notice)).await.unwrap();
    assert_eq!(head(&storage).number.get(), 6);
    let old_laptop = Device::of_a_guest(&storage, &shared, 5, 11).await;
    old_laptop.sync(Some(&notice)).await.unwrap();
    let HeadStep::Same(base) = old_laptop.look(Some(&notice)).await else {
        panic!("it has taken it a moment ago");
    };
    old_laptop.add("old.txt");
    let entry = old_laptop.make_entry(&base).await.unwrap();
    let fell = log::Refusal::GuestFell {
        number: number(7),
        named: place(GUESTS, 11),
        before: place(GUESTS, 12),
    };
    // Its own client does not send that. A hacked one does.
    let (log, new) = (old_laptop.log(), old_laptop.head_of(&entry));
    let sent = old_laptop
        .client
        .move_head(&base, &new, Some(&notice), &log);
    let not_sent = Moved::NotSent(NotReady::Entry(fell));
    assert_eq!(sent.await, Ok(not_sent));
    storage.state().show(SPACE, 7, value(&entry), 1);
    hears(&carl, Some(&notice), refused(fell)).await;
}

/// A hacked server shows Carl an entry 4 of Bob that takes `2.txt` away, and all others another entry 4.
/// The operator sets the storage back to the one of the others. By its number Carl had an entry 4 too.
/// A client that calls this an ordinary restore makes his program offer the deletion again, and the
/// file is gone for everybody.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_shown_another_history_hears_that_and_not_only_of_the_restore() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 3).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    bob.sync(None).await.unwrap();
    carl.sync(None).await.unwrap();
    let HeadStep::Same(base) = bob.look(None).await else {
        panic!("he has taken it a moment ago");
    };
    bob.remove("2.txt");
    let false_one = bob.make_entry(&base).await.unwrap();
    storage.state().show(SPACE, 4, value(&false_one), 0);
    carl.sync(None).await.unwrap();
    carl.add("carl.txt");
    carl.sync(None).await.unwrap();
    assert_eq!(carl.files(), ["1.txt", "3.txt", "carl.txt"]);

    storage.state().heads.insert(SPACE, heads[2].clone());
    anna.add("4.txt");
    anna.sync(None).await.unwrap();
    let copy = head(&storage);
    set_back(&storage, &copy);
    let notice = announced(&storage, &carl, SPACE, end_of(&copy)).await;
    match carl.look(Some(&notice)).await {
        HeadStep::OnAnotherHistory {
            epoch,
            set_back_to,
            common: Some(common),
            ours,
            theirs,
        } => {
            assert_eq!(epoch, RestoreEpoch::new(1));
            assert_eq!(set_back_to, entry_of(&copy).point);
            assert_eq!(common.entry(), &entry_of(&heads[2]));
            assert_eq!(Some(ours), carl.ours());
            assert_eq!(theirs.entry().entry(), &entry_of(&copy));
        }
        other => panic!("{other:?}"),
    }
    // It is written down that the restore was accepted. The files say all the same where they stand.
    let step = carl.look(Some(&notice)).await;
    assert!(
        matches!(step, HeadStep::OnAnotherHistory { .. }),
        "{step:?}"
    );

    carl.sync(Some(&notice)).await.unwrap();
    let step = carl.look(Some(&notice)).await;
    assert!(matches!(step, HeadStep::Restored { .. }), "{step:?}");
    carl.sync(Some(&notice)).await.unwrap();
    anna.sync(Some(&notice)).await.unwrap();
    let all = ["1.txt", "2.txt", "3.txt", "4.txt", "carl.txt"];
    assert_eq!(carl.files(), all);
    assert_eq!(anna.files(), all);
}

/// Bob comes into the space at entry 3, and then the storage is set back to entry 2. He has never
/// taken that one, and still it is what both have: his client has read back once when he came.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_came_before_a_restore_knows_what_both_have() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 3).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    set_back(&storage, &heads[1]);
    let notice = announced(&storage, &bob, SPACE, end_of(&heads[1])).await;
    let step = bob.look(Some(&notice)).await;
    is_restored(&step, 1, &heads[1], Deletions::Offered);
}

/// The same, and for the first entry no answer comes. A person waits for the list of files, so the
/// client gives it out without that entry. What it has read by then stands in its note.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_does_not_wait_for_an_old_entry() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 3).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.hangs_at(entry_of(&heads[0]));
    let folder = Room::new("client");
    let hasty = ClientSettings {
        limits: Limits {
            answer: Duration::from_secs(3),
            ..LIMITS
        },
        ..settings(&storage, &folder)
    };
    let client = Client::start(hasty).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client.join(SPACE, None).await.unwrap();
    let log = bob.log();
    let look = client.look(SPACE, None, &log);
    let looked = tokio::time::timeout(Duration::from_secs(60), look).await;
    let step = looked.expect("it still waits").unwrap();
    let HeadStep::Forward { theirs } = step else {
        panic!("{step:?}");
    };
    assert_eq!(theirs.entry().entry(), &entry_of(&heads[2]));

    bob.set_ours(theirs.base().entry().cloned().map(Ours::At));
    set_back(&storage, &heads[1]);
    let notice = announced(&storage, &bob, SPACE, end_of(&heads[1])).await;
    let step = client.look(SPACE, Some(&notice), &log).await.unwrap();
    is_restored(&step, 1, &heads[1], Deletions::Offered);
}

/// The storage is set back while a device makes its entry. The entry is not sent, because it stands
/// on one that may be lost. The device looks again, and its work goes on top of the copy.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_from_before_a_restore_is_made_again() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    anna.add("3.txt");
    let HeadStep::Ahead { theirs, .. } = anna.look(None).await else {
        panic!("new work, and nobody else has any");
    };
    let old = anna.make_entry(theirs.base()).await.unwrap();
    set_back(&storage, &heads[0]);
    let notice = announced(&storage, &anna, SPACE, end_of(&heads[0])).await;
    let sent = storage.state().count(Verb::HeadSet);
    let moved = anna
        .client
        .move_head(
            theirs.base(),
            &anna.head_of(&old),
            Some(&notice),
            &anna.log(),
        )
        .await
        .unwrap();
    assert_eq!(moved, Moved::NotSent(NotReady::OtherBase));
    assert_eq!(storage.state().count(Verb::HeadSet), sent);

    anna.sync(Some(&notice)).await.unwrap();
    assert_eq!(anna.files(), ["1.txt", "2.txt", "3.txt"]);
    assert_eq!(head(&storage).number.get(), 4);
}

/// An entry on the way back cannot be read now. Whether the work of this device is in the history is
/// not known then, and "take theirs" would be a guess.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_history_is_not_forward() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    let mut heads = Vec::new();
    for file in ["2.txt", "3.txt"] {
        anna.add(file);
        anna.sync(None).await.unwrap();
        heads.push(head(&storage));
    }
    let second = entry_of(&heads[0]);
    let unsure = |why| {
        HeadStep::NotKnown(Unsure::Entry {
            number: number(2),
            why,
        })
    };
    bob.cannot_read(Some(second));
    hears(&bob, None, unsure(Unknown::NotRead(Why::Unreadable))).await;
    bob.cannot_read(None);
    // The storage has lost it.
    let name = RepositoryName::parse(&second.object()).unwrap();
    let at = (SPACE, ObjectName::Repository { name });
    let lost = storage.state().objects.remove(&at).expect("it was there");
    hears(&bob, None, unsure(Unknown::Missing)).await;
    storage.state().objects.insert(at, lost);
    assert!(matches!(bob.look(None).await, HeadStep::Forward { .. }));
}

/// Bob has left the space and still has its key, so everybody can open what he writes. He and a
/// server put up a head without a file.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_to_an_entry_of_no_member_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    let stranger = Device::of_a_stranger(&storage, &shared, CARL).await;
    shared.team.change(|people| people.take_out(&bob.who, 1));

    let HeadStep::Forward { theirs } = bob.look(None).await else {
        panic!("there is a first file");
    };
    let mut body = bob.body(theirs.base());
    body.position = at(1, 0);
    let entry = bob.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 2, value(&entry), 0);
    let no_right = log::Refusal::NoRight {
        member: body.author.member,
        device: body.author.device,
        at: body.position,
    };
    hears(&anna, None, refused(no_right)).await;

    // Somebody of whom nobody in the space has heard.
    let body = stranger.body(theirs.base());
    let entry = stranger.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 2, value(&entry), 0);
    let nobody = Unknown::Author {
        member: body.author.member,
        device: body.author.device,
    };
    let unsure = Unsure::Entry {
        number: number(2),
        why: nobody,
    };
    hears(&anna, None, HeadStep::NotKnown(unsure)).await;
}

/// Eve may write in the space. Her entry names place 9 of the member list, and the list ends at place 4. An honest author can have read
/// further than this device, so Anna's laptop waits for the next signed head of the list. That one still ends at place 4, and then nobody
/// waits any longer.
#[tokio::test(flavor = "multi_thread")]
async fn a_made_up_place_of_a_list_stops_nobody_for_long() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let eve = Device::new(&storage, &shared, BOB).await;
    let HeadStep::Forward { theirs } = eve.look(None).await else {
        panic!("there is a first file");
    };
    let mut body = eve.body(theirs.base());
    body.position = at(9, 0);
    let entry = eve.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 2, value(&entry), 0);

    let now = anna.client.time().await.unwrap().unwrap().time().as_secs();
    let list_ends = |signed_at: u64| {
        shared.team.change(|people| {
            people.read_only_to(at(4, 0));
            let end = EndOfList {
                last: at(4, 0).space_chain,
                signed_at: LeaderTime::from_secs(signed_at),
            };
            people.ends(WhichList::Members, end);
        });
    };
    let place = body.position.space_chain;
    let not_read_yet = Unknown::NotReadYet {
        entry: entry.point,
        list: WhichList::Members,
        place,
    };
    let waits = HeadStep::NotKnown(Unsure::Entry {
        number: number(2),
        why: not_read_yet,
    });
    // The second time the laptop knows since when it has the entry, and the head of the list is still an older one.
    list_ends(now - 60);
    for _ in 0..2 {
        hears(&anna, None, waits.clone()).await;
    }
    list_ends(now + 3600);
    let invented = log::Refusal::NoSuchPlace {
        number: number(2),
        member: body.author.member,
        device: body.author.device,
        list: WhichList::Members,
        place,
    };
    hears(&anna, None, refused(invented)).await;
}

/// Bob signs an entry and names the place up to which he has read the member list. Gives the entry, and how the look calls it while the place is
/// not read.
async fn bob_names(place: Position, storage: &Storage, bob: &Device) -> (EntryRef, HeadStep) {
    let HeadStep::Forward { theirs } = bob.look(None).await else {
        panic!("there is a first file");
    };
    let mut body = bob.body(theirs.base());
    body.position = place;
    let entry = bob.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 2, value(&entry), 0);
    let why = Unknown::NotReadYet {
        entry: entry.point,
        list: WhichList::Members,
        place: place.space_chain,
    };
    let number = entry.number();
    (entry, HeadStep::NotKnown(Unsure::Entry { number, why }))
}

/// Bob has read the member list up to place 41, and Anna's laptop up to 40. Whether he may write stands in what she has not read. So the laptop says
/// what is missing, and takes his entry when it has read the list on.
#[tokio::test(flavor = "multi_thread")]
async fn an_entry_waits_until_its_place_is_read() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    let (_, not_read) = bob_names(at(41, 0), &storage, &bob).await;
    shared.team.change(|people| people.read_only_to(at(40, 0)));
    hears(&anna, None, not_read).await;
    shared.team.change(|people| people.read_only_to(at(41, 0)));
    assert!(matches!(anna.look(None).await, HeadStep::Forward { .. }));
}

/// Eve may write in the space. She names place 9,000 of a member list that has 40. No server sees that, because the entry is sealed, and if the laptops
/// waited for that place, nobody could work any more. A head of the list from before the laptop had the entry says nothing. A later one that ends at
/// place 41 says that there is no place 9,000. RED when the client does not note since when it has the entry.
#[tokio::test(flavor = "multi_thread")]
async fn an_invented_place_stops_nobody_for_ever() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let eve = Device::new(&storage, &shared, BOB).await;
    let (entry, not_read) = bob_names(at(9_000, 0), &storage, &eve).await;
    let ends = |number, signed_at| {
        let last = at(number, 0);
        shared.team.change(|people| {
            people.read_only_to(last);
            let last = last.space_chain;
            people.ends(WhichList::Members, EndOfList { last, signed_at });
        });
    };
    ends(40, earlier(Span::hours(1)));
    hears(&anna, None, not_read.clone()).await;
    hears(&anna, None, not_read).await;
    ends(41, later(Span::hours(1)));
    let author = eve.who.author();
    let invented = log::Refusal::NoSuchPlace {
        number: entry.number(),
        member: author.member,
        device: author.device,
        list: WhichList::Members,
        place: at(9_000, 0).space_chain,
    };
    hears(&anna, None, refused(invented)).await;
}

/// "The storage was restored" would excuse every older state. So nobody is believed that who does
/// not show the signed notice, also not by a device that has seen nothing yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_higher_restore_epoch_without_an_announcement_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    set_back(&storage, &heads[0]);
    let elsewhere = announced(&storage, &anna, OTHER_SPACE, end_of(&heads[0])).await;
    let new = Device::new(&storage, &shared, BOB).await;
    let unannounced = BadHead::UnannouncedRestore {
        restores: RestoreEpoch::new(1),
    };
    for device in [&anna, &new] {
        hears(device, None, refused(unannounced)).await;
        hears(device, Some(&elsewhere), refused(unannounced)).await;
    }
}

/// The entry is real, and the one behind it is hidden. The number inside it gives that away, also to
/// a device that has seen nothing yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_to_an_older_entry_under_a_new_number_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    storage.state().show(SPACE, 3, heads[0].value.clone(), 0);
    let new = Device::new(&storage, &shared, BOB).await;
    let numbers = Contradiction::Number {
        head: number(3),
        entry: number(1),
    };
    for device in [&anna, &new] {
        hears(device, None, refused(log::Refusal::Contradiction(numbers))).await;
    }
}

/// Anna writes in two spaces. A server shows an entry of one in the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_to_an_entry_of_another_space_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 1).await;
    let HeadStep::Same(base) = anna.look(None).await else {
        panic!("it was sent a moment ago");
    };
    let mut body = anna.body(&base);
    body.space = OTHER_SPACE;
    let entry = anna.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 2, value(&entry), 0);
    let other = log::Refusal::OtherSpace {
        asked: SPACE,
        entry: OTHER_SPACE,
    };
    hears(&anna, None, refused(other)).await;
}

/// Two entries follow the first one, both real. The server shows one of them to one device and goes
/// on from the other for the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_history_that_was_split_in_two_is_refused() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    storage.state().heads.insert(SPACE, heads[0].clone());
    bob.sync(None).await.unwrap();
    for file in ["b.txt", "c.txt"] {
        bob.add(file);
        bob.sync(None).await.unwrap();
    }
    assert_eq!(head(&storage).number.get(), 3);
    hears(&anna, None, HeadStep::Refused(Refusal::OtherHistory)).await;
}

/// A member was removed and the space has a new key. A device that comes back with work under the
/// old one hears that, and sends the same work under the new one.
#[tokio::test(flavor = "multi_thread")]
async fn work_under_an_old_key_is_made_again_under_the_new_one() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 1).await;
    anna.add("2.txt");
    let HeadStep::Ahead { theirs, .. } = anna.look(None).await else {
        panic!("new work, and nobody else has any");
    };
    let old = anna.make_entry(theirs.base()).await.unwrap();
    let change = new_key_after(&heads[0]);
    storage.state().key = change.epoch;
    shared.team.change(|people| people.new_key(change));
    let moved = anna
        .client
        .move_head(theirs.base(), &anna.head_of(&old), None, &anna.log())
        .await
        .unwrap();
    assert_eq!(moved, Moved::OldKey { now: change.epoch });
    assert_eq!(storage.state().moves, 1);

    anna.reads(&change);
    anna.sync(None).await.unwrap();
    assert_eq!(storage.state().moves, 2);
    assert_eq!(anna.files(), ["1.txt", "2.txt"]);
}

/// The second key of the space. The manager who made it had read the log up to this head.
fn new_key_after(head: &Head) -> KeyChange {
    KeyChange {
        epoch: Epoch::new(2).unwrap(),
        at: at(2, 0),
        after: UpTo::Entry(entry_of(head).point),
    }
}

/// Bob was taken out of the space, and a server that works with him shows Carl an entry of his that
/// takes `1.txt` away. Carl has not heard of the removal yet, and the file goes. Then the new key of
/// the space comes, and Anna puts `anna.txt` into the space with it. Gives Carl's device, which knows
/// the new key by then, and the head with the first file.
async fn carl_with_a_false_entry(storage: &Storage, shared: &Shared) -> (Device, Head) {
    let (anna, heads) = anna_with(storage, shared, 1).await;
    let first = heads[0].clone();
    let bob = Device::new(storage, shared, BOB).await;
    let carl = Device::new(storage, shared, CARL).await;
    carl.sync(None).await.unwrap();
    let HeadStep::Forward { theirs } = bob.look(None).await else {
        panic!("there is a first file");
    };
    bob.sync(None).await.unwrap();
    bob.remove("1.txt");
    bob.add("nothing here.txt");
    let false_one = bob.make_entry(theirs.base()).await.unwrap();
    storage.state().show(SPACE, 2, value(&false_one), 0);
    carl.sync(None).await.unwrap();
    assert_eq!(carl.files(), ["nothing here.txt"]);

    storage.state().heads.insert(SPACE, first.clone());
    let change = new_key_after(&first);
    storage.state().key = change.epoch;
    shared.team.change(|people| {
        people.take_out(&bob.who, 1);
        people.new_key(change);
    });
    anna.reads(&change);
    anna.add("anna.txt");
    anna.sync(None).await.unwrap();
    carl.reads(&change);
    (carl, first)
}

/// Expects that Carl hears of the false entry, and that the entry with the first file is the newest
/// one that he and the storage both have.
fn is_false(step: &HeadStep, first: &Head) {
    match step {
        HeadStep::OursFell {
            why,
            common: Some(common),
            ..
        } => {
            assert!(
                matches!(why, log::Refusal::NoRightAtTheNewKey { .. }),
                "{why}"
            );
            assert_eq!(common.entry(), &entry_of(first));
        }
        other => panic!("{other:?}"),
    }
}

/// With the new key it comes out what became of Bob: the file is back, and what Carl did meanwhile is
/// in the space too.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_a_false_entry_took_away_comes_back() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (carl, first) = carl_with_a_false_entry(&storage, &shared).await;
    carl.add("carl.txt");
    is_false(&carl.look(None).await, &first);
    carl.sync(None).await.unwrap();
    assert_eq!(carl.files(), ["1.txt", "anna.txt", "carl.txt"]);
    assert_eq!(head(&storage).number.get(), 3);
}

/// Bob takes `1.txt` away and makes entry 4. That is a checkpoint, and its list has Anna's entry 2 and
/// this entry 3. So Carl's computer, which stands on entry 2, takes it without a look at entry 3. Then
/// Carl hears that Bob was taken out of the space before, and the storage shows entry 2 again.
async fn takes_a_list_of_bob(
    (storage, shared): (&Storage, &Shared),
    (bob, carl): (&Device, &Device),
    [first, second]: &[Head; 2],
    third: &EntryRef,
) {
    let HeadStep::Same(base) = bob.look(None).await else {
        panic!("he has taken it a moment ago");
    };
    bob.remove("1.txt");
    bob.store_list().await.unwrap();
    let mut body = bob.body(&base);
    body.number = number(4);
    body.before = Before::After(*third);
    body.kind = Kind::Checkpoint {
        start: entry_of(first),
        listed: vec![entry_of(second).hash(), third.hash()],
        origins: Sealed::of(b"which entry brought which version"),
    };
    let list = bob.store_entry(&body).await.unwrap();
    storage.state().show(SPACE, 4, value(&list), 0);
    carl.sync(None).await.unwrap();

    let change = new_key_after(second);
    storage.state().key = change.epoch;
    shared.team.change(|people| {
        people.take_out(&bob.who, 1);
        people.new_key(change);
    });
    carl.reads(&change);
    storage.state().heads.insert(SPACE, second.clone());
}

/// Anna has added `b.txt` with entry 3, and Carl's computer has the file from Bob's entry 4. That one
/// falls, and the server hides Anna's. A program that leaves out all that came with Bob's entry takes
/// `b.txt` away here, and nobody ever hears of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_an_entry_that_the_storage_hides_stays() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    let heads: [Head; 2] = heads.try_into().unwrap();
    let bob = Device::new(&storage, &shared, BOB).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    carl.sync(None).await.unwrap();
    anna.add("b.txt");
    anna.sync(None).await.unwrap();
    let hidden = entry_of(&head(&storage));
    bob.sync(None).await.unwrap();
    takes_a_list_of_bob((&storage, &shared), (&bob, &carl), &heads, &hidden).await;
    assert_eq!(carl.files(), ["2.txt", "b.txt"]);

    // Whoever gives Anna's entry out says himself that the storage has lost it.
    hears(&carl, None, refused(BadHead::Rollback)).await;
    let is_not_shown = |step: HeadStep, reason: Unknown| match step {
        HeadStep::NotShown {
            entry,
            why,
            common: Some(common),
            ours,
            ..
        } => {
            assert_eq!(entry, hidden.point);
            assert_eq!(why, log::NotTaken::from(reason));
            assert_eq!(common.entry(), &entry_of(&heads[1]));
            assert_eq!(Some(ours), carl.ours());
        }
        other => panic!("{other:?}"),
    };
    carl.cannot_read(Some(hidden));
    is_not_shown(carl.look(None).await, Unknown::NotRead(Why::Unreadable));
    // The new head is written down by now. The files say all the same where they stand.
    is_gone(&storage, &carl, &hidden);
    is_not_shown(carl.look(None).await, Unknown::Missing);

    carl.sync(None).await.unwrap();
    let dora = Device::new(&storage, &shared, DORA).await;
    dora.sync(None).await.unwrap();
    for device in [&carl, &dora] {
        assert_eq!(device.files(), ["1.txt", "2.txt", "b.txt"]);
    }
}

/// Bob names an entry of another space as the one before his. That is none of this space for sure, so
/// nothing is missing, and Carl's computer goes on as after any other false entry.
#[tokio::test(flavor = "multi_thread")]
async fn rubbish_that_a_false_entry_names_is_not_missing() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 2).await;
    let heads: [Head; 2] = heads.try_into().unwrap();
    let bob = Device::new(&storage, &shared, BOB).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    bob.sync(None).await.unwrap();
    carl.sync(None).await.unwrap();
    let HeadStep::Same(base) = bob.look(None).await else {
        panic!("he has taken it a moment ago");
    };
    let mut body = bob.body(&base);
    body.space = OTHER_SPACE;
    let rubbish = bob.store_entry(&body).await.unwrap();
    takes_a_list_of_bob((&storage, &shared), (&bob, &carl), &heads, &rubbish).await;
    assert_eq!(carl.files(), ["2.txt"]);

    is_false(&carl.look(None).await, &heads[1]);
    carl.sync(None).await.unwrap();
    assert_eq!(carl.files(), ["1.txt", "2.txt"]);
}

/// Carl has Anna's entries 2 and 3, and on top of them a false one of Bob. Then the server shows entry 1
/// again. That Bob's entry is gone is no alarm, and it is no reason why Anna's are gone too.
#[tokio::test(flavor = "multi_thread")]
async fn a_false_entry_does_not_hide_that_good_ones_are_gone() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 3).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    let carl = Device::new(&storage, &shared, CARL).await;
    carl.sync(None).await.unwrap();
    bob.sync(None).await.unwrap();
    let HeadStep::Same(base) = bob.look(None).await else {
        panic!("he has taken it a moment ago");
    };
    bob.remove("1.txt");
    let false_one = bob.make_entry(&base).await.unwrap();
    storage.state().show(SPACE, 4, value(&false_one), 0);
    carl.sync(None).await.unwrap();
    assert_eq!(carl.files(), ["2.txt", "3.txt"]);

    // Whoever made the key had read the log up to entry 1. Anna is still in the space.
    let change = new_key_after(&heads[0]);
    storage.state().key = change.epoch;
    shared.team.change(|people| {
        people.take_out(&bob.who, 1);
        people.new_key(change);
    });
    carl.reads(&change);
    storage.state().heads.insert(SPACE, heads[0].clone());
    hears(&carl, None, refused(BadHead::Rollback)).await;
    // With Anna's entries nothing is missing.
    storage.state().heads.insert(SPACE, heads[2].clone());
    is_false(&carl.look(None).await, &heads[2]);
}

/// The storage was restored too before Carl looks. The copy has another entry 2 than the one that he
/// was shown, so first he hears that. With the restore alone his program would offer again what it
/// "changed", and `1.txt` would be gone for everybody.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_does_not_hide_a_false_entry() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (carl, first) = carl_with_a_false_entry(&storage, &shared).await;
    let copy = head(&storage);
    set_back(&storage, &copy);
    let notice = announced(&storage, &carl, SPACE, end_of(&copy)).await;
    match carl.look(Some(&notice)).await {
        HeadStep::OnAnotherHistory {
            set_back_to,
            common: Some(common),
            ..
        } => {
            assert_eq!(set_back_to, entry_of(&copy).point);
            assert_eq!(common.entry(), &entry_of(&first));
        }
        other => panic!("{other:?}"),
    }
    carl.sync(Some(&notice)).await.unwrap();
    let step = carl.look(Some(&notice)).await;
    assert!(matches!(step, HeadStep::Restored { .. }), "{step:?}");
    carl.sync(Some(&notice)).await.unwrap();
    let step = carl.look(Some(&notice)).await;
    assert!(matches!(step, HeadStep::Same(_)), "{step:?}");
    for file in ["1.txt", "anna.txt"] {
        assert!(
            carl.files().iter().any(|there| there == file),
            "{file} is not there"
        );
    }
}

/// Bob's right ended while his laptop was closed. What he wrote there meanwhile is his, and it stays
/// where it is. Nothing is tried a second time.
#[tokio::test(flavor = "multi_thread")]
async fn unsent_work_of_a_removed_person_stays_on_the_device() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_, heads) = anna_with(&storage, &shared, 1).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    bob.sync(None).await.unwrap();
    bob.add("bob.txt");
    let ended = Forbidden {
        why: WhyForbidden::Ended {
            how: HowEnded::ByEntry {
                place: first_entry(),
            },
        },
    };
    storage
        .state()
        .fate(Verb::HeadSet, Fate::Refused(ended.into()));
    assert_eq!(bob.sync(None).await.unwrap_err(), NotDone::NoRightAnyMore);
    assert_eq!(
        storage.state().count(Verb::HeadSet),
        2,
        "one of Anna and one of Bob"
    );
    assert_eq!(head(&storage).value, heads[0].value);

    let bob = bob.restarted(&storage).await;
    assert_eq!(bob.files(), ["1.txt", "bob.txt"]);
    match bob.ours() {
        Some(Ours::Unsent {
            after: Some(after), ..
        }) => {
            assert_eq!(after.entry(), &entry_of(&heads[0]));
        }
        other => panic!("{other:?}"),
    }
}

/// A node has not come as far as another one that this device has asked before.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_node_is_no_alarm() {
    let (storage, shared) = (Storage::start(3), Shared::default());
    let (anna, _) = anna_with(&storage, &shared, 2).await;
    let asked = storage.state().asked.last().unwrap().0;
    {
        let mut state = storage.state();
        state.leader = (asked + 1) % 3;
        state.late.insert(asked);
    }
    assert!(matches!(anna.look(None).await, HeadStep::Same(_)));
}

/// One of three nodes was taken over. It shows an old head and says that it leads. Nobody follows it,
/// and it does not hold the device up either: the two others are asked, and from then on one of them.
#[tokio::test(flavor = "multi_thread")]
async fn one_node_that_lies_does_not_hold_a_device_up() {
    let (storage, shared) = (Storage::start(3), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    let liar = storage.state().asked.last().unwrap().0;
    {
        let mut state = storage.state();
        state.leader = liar;
        state.lies.insert(liar, heads[0].clone());
    }
    let asked = || {
        let state = storage.state();
        let of_the_liar = |asked: &&(usize, Verb)| **asked == (liar, Verb::HeadGet);
        state.asked.iter().filter(of_the_liar).count()
    };
    let before = asked();
    for _ in 0..2 {
        let step = anna.look(None).await;
        assert!(matches!(step, HeadStep::Same(_)), "{step:?}");
        assert_eq!(asked(), before + 1);
    }
}

/// One node was taken over, and it has shown Bob an entry 2 that nobody else has. The next node that he
/// asks has the true one, and the liar still says that all is well. Bob's own note is from the liar, so
/// he cannot know who is right. A client that takes the one good answer never tells him.
#[tokio::test(flavor = "multi_thread")]
async fn one_node_that_lies_does_not_hide_itself() {
    for nodes in [2, 3] {
        let (storage, shared) = (Storage::start(nodes), Shared::default());
        let (_anna, heads) = anna_with(&storage, &shared, 2).await;
        let bob = Device::new(&storage, &shared, BOB).await;
        storage.state().heads.insert(SPACE, heads[0].clone());
        bob.sync(None).await.unwrap();
        bob.add("bob.txt");
        bob.sync(None).await.unwrap();
        {
            let mut state = storage.state();
            let of_the_liar = state.heads[&SPACE].clone();
            assert_eq!(of_the_liar.number, heads[1].number);
            state.heads.insert(SPACE, heads[1].clone());
            let asked_next = state.asked.last().unwrap().0;
            state.leader = asked_next;
            state.lies.insert((asked_next + 1) % nodes, of_the_liar);
        }
        let step = bob.look(None).await;
        assert_eq!(step, refused(BadHead::TwoHeads), "of {nodes} nodes");
    }
}

/// The leading node shows an old head, and the other one says that this device may not ask. That is no
/// answer about the head, so the alarm stays.
#[tokio::test(flavor = "multi_thread")]
async fn the_no_of_another_node_does_not_replace_an_alarm() {
    let (storage, shared) = (Storage::start(2), Shared::default());
    let (anna, heads) = anna_with(&storage, &shared, 2).await;
    {
        let mut state = storage.state();
        state.leader = state.asked.last().unwrap().0;
        state.heads.insert(SPACE, heads[0].clone());
        state.fate(Verb::HeadGet, Fate::AsAlways);
        let no = Forbidden {
            why: WhyForbidden::Role,
        };
        state.fate(Verb::HeadGet, Fate::Refused(no.into()));
    }
    let before = storage.state().count(Verb::HeadGet);
    assert_eq!(anna.look(None).await, refused(BadHead::Rollback));
    assert_eq!(storage.state().count(Verb::HeadGet) - before, 2);
}

/// The member list of the space names entry 2, and the storage shows entry 1. Bob hears that, and not
/// "there is nothing new". There is no other node, so nobody is asked a second time.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_behind_the_member_list_is_not_known() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let (_anna, heads) = anna_with(&storage, &shared, 2).await;
    let change = new_key_after(&heads[1]);
    shared.team.change(|people| people.new_key(change));
    let bob = Device::new(&storage, &shared, BOB).await;
    storage.state().heads.insert(SPACE, heads[0].clone());
    let before = storage.state().count(Verb::HeadGet);
    let behind = Unsure::Behind {
        shown: number(1),
        named: number(2),
    };
    hears(&bob, None, HeadStep::NotKnown(behind)).await;
    let asked = storage.state().count(Verb::HeadGet) - before;
    assert_eq!(asked, 1);
    storage.state().heads.insert(SPACE, heads[1].clone());
    assert!(matches!(bob.look(None).await, HeadStep::Forward { .. }));
}

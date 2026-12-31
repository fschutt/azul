//! What a server gives out again of what the metadata group signed, and how many questions one signature answers. The keys
//! are the real ones of a server that has made its first credential key.

use std::sync::atomic::Ordering;

use azlin_chain::{LogRecordEnd, SpaceLog};
use azlin_regbase::{LogName, Place, RecordNumber, RecordPlace};
use azlin_registry::rows::{KeyEpochRow, KeyKind};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use tempfile::TempDir;
use tokio::sync::Notify;

use super::super::keyholder::bed::Bed;
use super::*;

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);
/// When the first head was signed.
const NOW: u64 = 1_760_000_000;

/// The signatures of a server, and its folder.
async fn signs() -> (GroupSigns, TempDir) {
    let bed = Bed::founded().await;
    (GroupSigns::new(bed.keys), bed.dir)
}

fn got<T>(read: Read<T>) -> T {
    match read {
        Read::Known(known) => known,
        Read::NotThere => panic!("it is not there"),
        Read::NotKnown(why) => panic!("not known: {why:?}"),
    }
}

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

fn place(entry: u64) -> Place {
    Place {
        seq: ChainSeq::new(entry),
        hash: Hash48::from_bytes([5; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

/// The head of a space whose member list has this many entries.
fn space(entries: u64, seconds: u64) -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
        space: SPACE,
        place: place(entries),
        times: Hash48::from_bytes([5; 48]),
        log: SpaceLog::Never {
            restores: RestoreEpoch::ZERO,
        },
        signed: at(seconds),
    }
}

fn team(entries: u64, seconds: u64) -> TeamHead {
    TeamHead {
        account: ACCOUNT,
        place: place(entries),
        state: Hash48::from_bytes([6; 48]),
        times: Hash48::from_bytes([5; 48]),
        signed: at(seconds),
    }
}

/// The table of a space with so many logs.
fn table(logs: u8, seconds: u64) -> SignedEnds {
    let ends = (0..logs).map(|log| LogRecordEnd {
        log: LogName::from_bytes([log; 16]),
        end: RecordPlace {
            number: RecordNumber::new(1).unwrap(),
            running: Hash48::from_bytes([7; 48]),
        },
    });
    SignedEnds {
        account: ACCOUNT,
        space: SPACE,
        at: at(seconds),
        ends: ends.collect(),
    }
}

/// RED when each question gets a signature of its own: an account gets only so many in an hour, so a guest could ask until
/// its owner gets none.
#[tokio::test]
async fn a_young_head_is_given_out_again() {
    let (signs, _folder) = signs().await;
    let old = YOUNG.as_secs();
    for (asked, says) in [(0, 0), (1, 0), (old - 1, 0), (old, old), (old + 1, old)] {
        let of_space = signs.space_head(space(3, NOW + asked)).await;
        let of_space = got(of_space);
        assert_eq!(*of_space.told(), space(3, NOW + says), "after {asked}");
        let of_team = signs.team_head(team(3, NOW + asked)).await;
        let of_team = got(of_team);
        assert_eq!(*of_team.told(), team(3, NOW + says), "after {asked}");
        let of_logs = signs.log_ends(table(2, NOW + asked)).await;
        let of_logs = got(of_logs);
        assert_eq!(*of_logs.told(), table(2, NOW + says), "after {asked}");
    }
}

/// RED when a list that has moved gets the head of before: a device then misses the last change, and the server has signed
/// that there is none.
#[tokio::test]
async fn a_list_that_has_moved_gets_a_new_head() {
    let (signs, _folder) = signs().await;
    for entries in [3, 4, 3] {
        let head = space(entries, NOW);
        let signed = got(signs.space_head(head).await);
        assert_eq!(*signed.told(), head);
        let head = team(entries, NOW);
        let signed = got(signs.team_head(head).await);
        assert_eq!(*signed.told(), head);
        let head = table(u8::try_from(entries).unwrap(), NOW);
        let signed = got(signs.log_ends(head.clone()).await);
        assert_eq!(*signed.told(), head);
    }
}

/// The clock of the server ran an hour ahead and was set back. RED when the head of that hour is given out until its time
/// has come: no device takes a head from the future.
#[tokio::test]
async fn a_head_from_the_future_is_not_given_out() {
    let bed = Bed::founded().await;
    let signs = GroupSigns::new(bed.keys.clone());
    for seconds in [NOW + 3_600, NOW] {
        // the keys look at the same clock
        bed.time.store(seconds, Ordering::SeqCst);
        let head = space(3, seconds);
        let signed = got(signs.space_head(head).await);
        assert_eq!(*signed.told(), head);
    }
}

/// A guest asks for the table of a space with thousands of logs again and again. RED in two directions: when each question gets a
/// signature of its own, because the owner then gets none after some minutes, and when the memory keeps tables of any length, because
/// 2,000 of the longest have more than three gigabytes.
#[tokio::test]
async fn long_tables_are_kept_as_far_as_there_is_room() {
    let (mut signs, _folder) = signs().await;
    signs.ends = Kept::new(300);
    let of_space = |number: u8, logs: u8| SignedEnds {
        space: SpaceId::from_bytes([number; 16]),
        ..table(logs, NOW)
    };
    let first = of_space(1, 200);
    let second = of_space(2, 100);
    let signed = [
        got(signs.log_ends(first.clone()).await),
        got(signs.log_ends(second.clone()).await),
    ];
    for (table, signed) in [&first, &second].into_iter().zip(signed) {
        let again = SignedEnds {
            at: at(NOW + 1),
            ..table.clone()
        };
        assert_eq!(got(signs.log_ends(again).await), signed);
    }
    let _third = got(signs.log_ends(of_space(3, 1)).await);
    let logs = |signs: &GroupSigns| -> usize {
        let kept = held(&signs.ends.heads);
        kept.values().map(|(says, _)| says.weight()).sum()
    };
    assert!(logs(&signs) <= 300, "{} logs", logs(&signs));
    assert_eq!(got(signs.log_ends(first.clone()).await).told(), &first);
    assert!(logs(&signs) <= 300, "{} logs", logs(&signs));
}

/// A key of the group was stolen, and the operator takes it back. RED when this server goes on giving out for three minutes what the
/// key has signed: a device that has read the newest map takes none of it.
#[tokio::test]
async fn nothing_that_a_key_signed_is_given_out_after_it_was_taken_back() {
    let mut bed = Bed::founded().await;
    let signs = GroupSigns::new(bed.keys.clone());
    bed.time.store(NOW, Ordering::SeqCst);
    let _signed = got(signs.space_head(space(3, NOW)).await);
    let _signed = got(signs.team_head(team(3, NOW)).await);
    let _signed = got(signs.log_ends(table(2, NOW)).await);

    let of_credentials = |row: &KeyEpochRow| row.kind == KeyKind::Credential;
    let key = bed.key_rows().into_iter().find(of_credentials).unwrap();
    bed.revoke(key.epoch, at(NOW));
    let head = signs.space_head(space(3, NOW)).await;
    assert!(matches!(head, Read::NotKnown(_)), "{head:?}");
    let head = signs.team_head(team(3, NOW)).await;
    assert!(matches!(head, Read::NotKnown(_)), "{head:?}");
    let table = signs.log_ends(table(2, NOW)).await;
    assert!(matches!(table, Read::NotKnown(_)), "{table:?}");
}

fn question(number: u8) -> TimeQuestion {
    TimeQuestion::from_bytes([number; TimeQuestion::LEN])
}

async fn clock() -> Read<LeaderTime> {
    Read::Known(at(NOW))
}

/// Whoever asks while a signature is made shares the next one. RED when each gets one of his own, and when somebody gets the
/// way of another question: his device then takes no answer of this server.
#[tokio::test]
async fn one_signature_gives_the_time_to_all_who_wait() {
    let (signs, _folder) = signs().await;
    let (asked, goes_on) = (Notify::new(), Notify::new());
    let slow = || async {
        asked.notify_one();
        goes_on.notified().await;
        clock().await
    };
    let first = signs.time(question(1), slow);
    let others = async {
        asked.notified().await;
        let one = signs.time(question(2), clock);
        let two = signs.time(question(3), clock);
        // both have put their question down before the first signature is there
        let end = async {
            tokio::task::yield_now().await;
            goes_on.notify_one();
        };
        let (one, two, ()) = tokio::join!(one, two, end);
        (one, two)
    };
    let (first, (one, two)) = tokio::join!(first, others);
    let first = got(first);
    let both = vec![got(one), got(two)];
    assert_ne!(first.time, both[0].time);
    for (answers, questions) in [
        (vec![first], vec![question(1)]),
        (both, vec![question(2), question(3)]),
    ] {
        let time = answers[0].time.clone();
        assert_eq!(time.told().time, at(NOW));
        let tree = TimeQuestions::new(&questions).unwrap();
        assert_eq!(tree.answers(&time).unwrap(), answers);
    }
}

/// Somebody waits for his turn, and his question takes too long and is dropped. RED when the ones after him wait for a
/// signature that nobody makes: this server then gives nobody the time until it is started again.
#[tokio::test]
async fn whoever_stops_waiting_holds_up_nobody() {
    let (signs, _folder) = signs().await;
    let (asked, goes_on) = (Notify::new(), Notify::new());
    let slow = || async {
        asked.notify_one();
        goes_on.notified().await;
        clock().await
    };
    let first = signs.time(question(1), slow);
    let others = async {
        asked.notified().await;
        tokio::select! {
            biased;
            _ = signs.time(question(2), clock) => panic!("he has no turn yet"),
            () = tokio::task::yield_now() => {}
        }
        let end = async {
            tokio::task::yield_now().await;
            goes_on.notify_one();
        };
        tokio::join!(signs.time(question(3), clock), end).0
    };
    let both = async { tokio::join!(first, others) };
    let both = tokio::time::timeout(Duration::from_secs(60), both).await;
    let (first, third) = both.expect("somebody waits for ever");
    got(first);
    let third = got(third);
    // nobody carries the question of the one who left
    let tree = TimeQuestions::new([&question(3)]).unwrap();
    assert_eq!(tree.answers(&third.time).unwrap(), [third.clone()]);
}

/// 10,000 questions wait and all of them were dropped. RED when their places stay taken for ever.
#[tokio::test]
async fn the_places_of_those_who_left_are_free() {
    let (signs, _folder) = signs().await;
    for _ in 0..QUESTIONS_MOST {
        let (answer, _) = oneshot::channel();
        let question = question(9);
        held(&signs.waiting).push(Asks { question, answer });
    }
    got(signs.time(question(1), clock).await);
}

/// RED when a server without a leader takes its own clock.
#[tokio::test]
async fn without_the_clock_of_the_leader_nobody_gets_the_time() {
    let (signs, _folder) = signs().await;
    let nobody = || async { Read::NotKnown(Why::NoAnswer) };
    let answer = signs.time(question(1), nobody).await;
    assert_eq!(answer, Read::NotKnown(Why::NoAnswer));
}

/// The server that votes for nothing has no key of the group.
#[tokio::test]
async fn a_server_without_the_key_says_that_it_does_not_know() {
    let bed = Bed::new();
    let signs = GroupSigns::new(bed.keys);
    let answer = signs.space_head(space(3, NOW)).await;
    assert_eq!(answer, Read::NotKnown(Why::NoAnswer));
    let answer = signs.time(question(1), clock).await;
    assert_eq!(answer, Read::NotKnown(Why::NoAnswer));
}

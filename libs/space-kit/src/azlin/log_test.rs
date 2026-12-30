//! The rules of `storage/RULES-spaces` that a log keeps, with a storage in memory.

use azul_storage::testing::TempDir;

use super::*;
use crate::azlin::{
    judge::Why,
    lines::NoKey,
    own::OwnState,
    rig_test::{place, texts_of, Next, Room, LOG},
};

const ANNA: u8 = 1;
const BOB: u8 = 2;
const CARL: u8 = 3;

/// What each place says, in short.
fn said(seen: &Seen) -> Vec<String> {
    let short = |line: &Line| match &line.says {
        Says::Text { text, .. } => text.clone(),
        Says::Twice { first } => format!("(as {first})"),
        Says::TooLate => String::from("(too late)"),
        Says::TidyUp => String::from("(tidy)"),
        Says::KeyIsMissing { epoch, .. } => format!("(key {epoch} is missing)"),
        Says::CannotBeRead(_) => String::from("(cannot be read)"),
        Says::DoesNotCount(_) => String::from("(does not count)"),
        Says::NotYet(_) => String::from("(not yet)"),
    };
    seen.lines.iter().map(short).collect()
}

/// Posts a text and looks until it is there.
fn say(log: &AzlinLog, text: &str) -> Seen {
    log.post(text).expect("the text is taken");
    look(log)
}

fn say_all(log: &AzlinLog, texts: &[&str]) {
    texts.iter().for_each(|text| drop(say(log, text)));
}

fn look(log: &AzlinLog) -> Seen {
    log.look().expect("the storage answers")
}

#[test]
fn everybody_reads_the_same_lines_in_the_same_order() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&anna, "Shall we go to the sea?");
    say(&bob, "Yes");
    let seen = say(&anna, "On Friday?");
    assert_eq!(said(&seen), ["Shall we go to the sea?", "Yes", "On Friday?"]);
    assert_eq!((said(&look(&bob)), look(&bob).lines), (said(&seen), seen.lines.clone()));
    assert_eq!((seen.own, seen.sending, seen.troubles), (vec![], Sending::Done, vec![]));
    assert_eq!(seen.heard, RecordNumber::new(1), "Bob had read the first message when he answered, and nobody has signed for more");
}

// ---- rule 1: nothing is passed over silently ----

#[test]
fn a_line_that_one_server_left_out_is_read_from_another_one() {
    let room = Room::with(&[ANNA, BOB, CARL]);
    say(&room.log_of(ANNA), "please pay");
    say(&room.log_of(CARL), "do not pay");
    say(&room.log_of(BOB), "what now?");
    room.lies(0, |rows| drop(rows.remove(1)));
    let seen = look(&room.log_of(BOB));
    assert_eq!((said(&seen), seen.troubles), (["please pay", "do not pay", "what now?"].map(String::from).to_vec(), vec![]));
}

#[test]
fn a_line_that_every_server_leaves_out_is_told() {
    let room = Room::with(&[ANNA, BOB, CARL]);
    say(&room.log_of(ANNA), "please pay");
    let bob = room.log_of(BOB);
    look(&bob);
    say(&room.log_of(CARL), "do not pay");
    say(&room.log_of(CARL), "really not");
    room.hide(2);
    let at = RecordNumber::new(3).expect("a number");
    let seen = say(&bob, "I pay now");
    assert_eq!((said(&seen), seen.troubles), (vec![String::from("please pay")], vec![Trouble::LeftOut { at }]));
    assert!(matches!(seen.sending, Sending::Waits(_)), "his answer waits until he sees what stands before it");
    room.show_all();
    let seen = look(&bob);
    assert_eq!((said(&seen), seen.troubles), (["please pay", "do not pay", "really not", "I pay now"].map(String::from).to_vec(), vec![]));
}

#[test]
fn a_server_with_an_old_disk_is_passed_over() {
    // Three servers. The first one shows another record 3 than the one that Anna has read, and the others show the right one.
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    say_all(&anna, &["one", "two", "three"]);
    let other = room.signs(BOB, "something else", |_| {});
    room.lies(0, |rows| rows[2].record = other);
    let seen = say(&anna, "four");
    assert_eq!((said(&seen), seen.troubles), (["one", "two", "three", "four"].map(String::from).to_vec(), vec![]));
    assert_eq!((seen.own, seen.sending), (vec![], Sending::Done), "what waits goes out");
}

#[test]
fn a_record_that_only_one_server_shows_is_found_out_by_the_next_one() {
    // A device that has read nothing yet believes the first server. But whoever wrote "two" had read another record before it.
    let room = Room::with(&[ANNA, BOB, CARL]);
    say_all(&room.log_of(ANNA), &["one", "two"]);
    let other = room.signs(BOB, "something else", |text| text.before = BeforeRecord::First);
    room.lies(0, |rows| rows[0].record = other);
    let seen = look(&room.log_of(CARL));
    assert_eq!(said(&seen), ["one", "two"]);
    let [Trouble::SetBack { gone }] = &seen.troubles[..] else {
        panic!("Bob has signed it, so nobody passes over it without a word: {:?}", seen.troubles);
    };
    assert!(matches!(&gone[..], [Line { says: Says::Text { text, .. }, .. }] if text == "something else"));
}

#[test]
fn whoever_names_records_that_nobody_has_does_not_keep_the_others_busy() {
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    say_all(&anna, &["one", "two", "three", "four", "five", "six", "seven", "eight"]);
    let invented = RecordPlace { number: RecordNumber::new(3).expect("a number"), running: Hash48::from_bytes([9; 48]) };
    room.put(room.signs(BOB, "nine", |text| text.before = BeforeRecord::At { place: invented }));
    let new = room.log_of(ANNA);
    let first = look(&new);
    assert_eq!(said(&first).last().map(String::as_str), Some("nine"), "the message is shown");
    assert!(matches!(first.troubles[..], [Trouble::ReadOtherwise { by: By::Device { member, .. }, .. }] if member.as_bytes() == &[BOB; 16]), "and who names them: {:?}", first.troubles);
    let before = room.read_from_the_beginning();
    (0..10).for_each(|_| drop(look(&new)));
    assert_eq!(room.read_from_the_beginning() - before, READ_ANEW_MOST - 1, "ten looks read the whole log only two times more");
}

#[test]
fn an_old_message_that_the_servers_show_again_counts_once() {
    let room = Room::with(&[ANNA, BOB]);
    say(&room.log_of(ANNA), "yes, please pay");
    say(&room.log_of(BOB), "it is paid");
    room.repeat(1);
    let (at, first) = (RecordNumber::new(3).expect("a number"), RecordNumber::FIRST);
    let seen = look(&room.log_of(BOB));
    assert_eq!(said(&seen), ["yes, please pay", "it is paid", "(as 1)"]);
    assert_eq!(seen.troubles, [Trouble::ShownAgain { at, first }]);
}

// ---- an invented place in the lists ----

/// Eve is Bob here: he writes, and names an entry of the member list that nobody has written.
fn with_an_invented_place() -> Arc<Room> {
    let room = Room::with(&[ANNA, BOB, CARL]);
    say(&room.log_of(ANNA), "one");
    room.put(room.signs(BOB, "two", |text| match &mut text.author {
        RecordAuthor::Device(author) => author.position.space_chain = place(9_000),
        RecordAuthor::Group | RecordAuthor::Visitor { .. } => panic!("a device writes"),
    }));
    say(&room.log_of(CARL), "three");
    room
}

#[test]
fn a_message_with_an_invented_place_stops_a_program_for_some_minutes_only() {
    let room = with_an_invented_place();
    let anna = room.log_of(ANNA);
    let texts = |part: &Part| part.lines.iter().map(|line| line.text.clone()).collect::<Vec<_>>();
    let part = anna.read(1, 100).expect("the storage answers");
    assert_eq!((texts(&part), part.then), (vec![String::from("one")], Then::HeldUp { number: 2, why: HeldUp::NotYet(Wait::Lists) }));
    room.time_passes();
    let part = anna.read(1, 100).expect("the storage answers");
    assert_eq!((texts(&part), part.then), (vec![String::from("one"), String::from("three")], Then::End));
    assert_eq!(look(&anna).lines[1].says, Says::DoesNotCount(Why::OtherLists));
    assert_eq!(anna.append("four"), Written::Done(4), "and somebody can write");
}

#[test]
fn the_disk_knows_since_when_a_message_is_here() {
    let room = with_an_invented_place();
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    assert_eq!(look(&open()).lines[1].says, Says::NotYet(Wait::Lists));
    room.time_passes();
    // A program that runs for a moment only would wait for ever if it began to count at each start.
    assert_eq!(look(&open()).lines[1].says, Says::DoesNotCount(Why::OtherLists));
}

// ---- rule 2: a message of this device is not lost ----

#[test]
fn a_message_that_was_written_without_a_network_goes_out_later() {
    let room = Room::with(&[ANNA]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    let anna = open();
    room.goes([Next::Lost]);
    let seen = say(&anna, "I come at eight");
    assert_eq!((said(&seen), texts_of(&seen.own)), (vec![], vec!["I come at eight"]));
    assert!(matches!(seen.sending, Sending::Waits(_)));
    // The program ends, and begins again.
    drop(anna);
    let anna = open();
    assert_eq!(texts_of(&anna.waiting()), ["I come at eight"]);
    let seen = look(&anna);
    assert_eq!((said(&seen), seen.own), (vec![String::from("I come at eight")], vec![]));
    assert!(open().waiting().is_empty(), "the disk knows that it has arrived");
}

#[test]
fn a_message_whose_answer_got_lost_stands_there_once() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    room.goes([Next::TakenAndLost]);
    let seen = say(&anna, "I come at eight");
    assert_eq!((said(&seen), seen.own), (vec![String::from("I come at eight")], vec![]), "it was read in the log, whatever the answer was");
    assert_eq!((room.sent(), said(&look(&anna)).len()), (1, 1));
}

#[test]
fn a_new_key_between_two_tries_seals_the_message_again() {
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    room.goes([Next::NewKey]);
    let seen = say(&anna, "I come at eight");
    assert_eq!((said(&seen), seen.own, room.sent()), (vec![String::from("I come at eight")], vec![], 2));
}

#[test]
fn a_line_under_a_key_that_was_given_up_is_not_lost() {
    // The storage takes the message, its answer gets lost, the storage is set back to the time before it, and the space gets another key.
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&bob, "When do you come?");
    say(&anna, "I come at eight");
    room.restore_to(1);
    room.new_key();
    let seen = look(&anna);
    assert_eq!((said(&seen), seen.own, seen.troubles), (vec![String::from("When do you come?"), String::from("I come at eight")], vec![], vec![]));
    assert_eq!(said(&look(&bob)), ["When do you come?", "I come at eight"]);
}

#[test]
fn a_line_that_a_restore_took_away_is_named_and_written_again_by_its_device() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&anna, "one");
    say(&bob, "two");
    look(&anna);
    room.restore_to(1);
    let seen = look(&anna);
    let [Trouble::SetBack { gone }] = &seen.troubles[..] else {
        panic!("the line of Bob is gone, and Anna hears of it: {:?}", seen.troubles);
    };
    assert!(matches!(&gone[..], [Line { says: Says::Text { text, .. }, .. }] if text == "two"));
    // Bob's device comes back, and writes it once more by itself.
    assert_eq!(said(&look(&bob)), ["one", "two"]);
    let seen = look(&anna);
    assert_eq!((said(&seen), seen.troubles), (vec![String::from("one"), String::from("two")], vec![]));
}

#[test]
fn a_shorter_log_after_a_restore_is_what_the_next_start_knows() {
    let room = Room::with(&[ANNA, BOB]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    say_all(&room.log_of(BOB), &["one", "two", "three"]);
    look(&open());
    let before = room.rows();
    room.restore_to(2);
    assert_eq!(said(&look(&open())), ["one", "two"]);
    let anna = open();
    assert_eq!(anna.end(), 2, "the third line is not on the disk any more");
    assert!(look(&anna).troubles.is_empty());
    // The servers show the lost record again, and the next start of the program does not take it.
    room.has(before);
    let seen = look(&open());
    let from = RecordNumber::new(3).expect("a number");
    assert_eq!((said(&seen), seen.troubles), (vec![String::from("one"), String::from("two")], vec![Trouble::OtherRecords { from }]));
}

#[test]
fn after_a_restore_the_new_records_are_read_and_the_own_ones_written_again() {
    let room = Room::with(&[ANNA, BOB]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    say_all(&open(), &["one", "two", "three"]);
    room.restore_to(1);
    say_all(&room.log_of(BOB), &["four", "five"]);
    let seen = look(&open());
    assert_eq!((said(&seen), seen.troubles), (["one", "four", "five", "two", "three"].map(String::from).to_vec(), vec![]));
    assert_eq!(open().end(), 5, "the disk has the records from before and from after the restore");
    assert_eq!(look(&open()).lines, seen.lines);
}

#[test]
fn without_its_signed_record_a_restore_changes_nothing() {
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    say_all(&anna, &["one", "two", "three"]);
    room.hide_the_restores(true);
    room.restore_to(1);
    room.put(room.signs(BOB, "four", |text| text.before = BeforeRecord::First));
    let seen = say(&anna, "five");
    assert_eq!((said(&seen), seen.troubles), (["one", "two", "three"].map(String::from).to_vec(), vec![Trouble::RestoreNotRead { restore: RestoreEpoch::new(1) }]));
    assert!(matches!(seen.sending, Sending::Waits(_)));
    assert!(matches!(anna.append("nor by a program"), Written::Refused(_)));
    room.hide_the_restores(false);
    let seen = look(&anna);
    assert_eq!((said(&seen), seen.troubles), (["one", "four", "two", "three", "five"].map(String::from).to_vec(), vec![]));
}

#[test]
fn a_better_copy_brings_back_more_and_takes_away_what_came_since() {
    let room = Room::with(&[ANNA, BOB]);
    say_all(&room.log_of(ANNA), &["one", "two", "three", "four"]);
    let better = room.rows();
    room.restore_to(2);
    let bob = room.log_of(BOB);
    assert_eq!(said(&say(&bob, "five")), ["one", "two", "five"]);
    // It was made before the first restore, so nothing of what came after that one is in it.
    room.restore(better, RestoreEpoch::ZERO);
    let seen = look(&bob);
    assert_eq!((said(&seen), seen.own), (["one", "two", "three", "four", "five"].map(String::from).to_vec(), vec![]));
    assert!(seen.troubles.is_empty(), "his own message is written again, and no other one is lost: {:?}", seen.troubles);
}

#[test]
fn a_message_that_came_twice_is_shown_once() {
    // The restore goes back too far: the copy has the message, and Anna's device does not know it.
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    let id = anna.post("I come at eight").expect("the text is taken");
    look(&anna);
    let mut own = anna.own();
    own.queue.push(id, 5, String::from("I come at eight"));
    drop(own);
    let entries = anna.own().queue.entries().to_vec();
    let knows = anna.home.knows(HowNew::Now).expect("the lists are there");
    assert_eq!(anna.send(entries, anna.reading().lines.before(), &knows), Ok(Sending::Done));
    let seen = look(&room.log_of(BOB));
    assert_eq!(said(&seen), ["I come at eight", "(as 1)"]);
}

#[test]
fn who_was_taken_out_keeps_his_own_words() {
    let room = Room::with(&[ANNA, BOB]);
    let bob = room.log_of(BOB);
    look(&bob);
    room.take_out(BOB);
    let seen = say(&bob, "my last word");
    assert_eq!((said(&seen), room.sent()), (vec![], 0));
    assert!(matches!(&seen.own[..], [Own { state: OwnState::NotSent, text, .. }] if text == "my last word"));
    let id = seen.own[0].id;
    assert_eq!(bob.take_back(id), Ok(TakenBack::Text(String::from("my last word"))));
    assert_eq!((bob.waiting(), bob.take_back(id)), (vec![], Ok(TakenBack::NotHere)));
}

#[test]
fn a_message_that_may_have_arrived_is_not_taken_back() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    room.goes([Next::Lost]);
    let id = anna.post("I come at eight").expect("the text is taken");
    assert_eq!(anna.waiting()[0].state, OwnState::Waits);
    look(&anna);
    assert_eq!(anna.waiting()[0].state, OwnState::Waits, "the question never left, so it only waits");
    anna.step(id, Step::Sent(record(&anna, "I come at eight"))).expect("there is no disk");
    assert_eq!(anna.take_back(id), Ok(TakenBack::MayBeThere));
}

fn record(log: &AzlinLog, text: &str) -> Box<SignedRecord> {
    let knows = log.home.knows(HowNew::Now).expect("the lists are there");
    let words = Words { id: MessageId([1; 16]), stands: Stands::Anywhere, at: 1, text: text.to_string() };
    match log.make(&words, BeforeRecord::First, knows.as_ref()).expect("it is sealed and signed") {
        Made::Record(record) => record,
        Made::NoRight => panic!("she may write"),
    }
}

// ---- rule 3: a missing key is not "no text" ----

#[test]
fn a_line_whose_key_is_missing_says_so_and_holds_up_a_program() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&anna, "one");
    room.new_key();
    say(&anna, "two");
    say(&anna, "three");
    room.key_is_on_its_way(2);
    let seen = look(&bob);
    assert_eq!(said(&seen), ["one", "(key 2 is missing)", "(key 2 is missing)"]);
    let epoch = Epoch::new(2).expect("a key number");
    let part = bob.read(1, 100).expect("the storage answers");
    assert_eq!(part.lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["one"]);
    assert_eq!(part.then, Then::HeldUp { number: 2, why: HeldUp::KeyOnItsWay { epoch } });
    room.key_comes(2);
    let part = bob.read(2, 1).expect("the storage answers");
    assert_eq!((part.lines[0].text.as_str(), part.then), ("two", Then::From(3)));
    assert_eq!(bob.read(3, 1).expect("the storage answers").then, Then::End);
}

// ---- rule 4: "cannot be read" is not "empty" ----

#[test]
fn own_messages_that_the_disk_has_damaged_are_put_aside_and_told() {
    let room = Room::with(&[ANNA]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path()));
    let anna = open().expect("the disk is there");
    anna.post("I come at eight").expect("the text is taken");
    let folder = dir.path().join("logs").join(crate::util::hex(LOG.as_bytes()));
    let whole = std::fs::read(folder.join("own.json")).expect("the file is there");
    std::fs::write(folder.join("own.json"), &whole[..whole.len() - 10]).expect("the disk is there");
    let seen = look(&open().expect("the log opens all the same"));
    let [Trouble::OwnNotRead { kept }] = &seen.troubles[..] else {
        panic!("a person hears that messages were not sent: {:?}", seen.troubles);
    };
    let kept = std::fs::read(kept).expect("what is left of them is kept");
    assert!(String::from_utf8_lossy(&kept).contains("I come at eight"));
}

#[test]
fn a_damaged_record_on_the_disk_is_read_again_from_the_storage() {
    let room = Room::with(&[ANNA]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    let anna = open();
    say(&anna, "one");
    say(&anna, "two");
    let rows = dir.path().join("logs").join(crate::util::hex(LOG.as_bytes())).join("rows-0");
    assert_eq!(open().end(), 2, "a new start of the program knows what was read");
    let mut bytes = std::fs::read(&rows).expect("the file is there");
    bytes[40] ^= 1;
    std::fs::write(&rows, bytes).expect("the disk is there");
    let anna = open();
    assert_eq!(anna.end(), 0, "nothing of it is believed");
    assert_eq!((said(&look(&anna)), look(&anna).troubles), (vec![String::from("one"), String::from("two")], vec![]));
}

// ---- rule 9: a newer state never gives way to an older one ----

#[test]
fn a_server_that_shows_other_records_changes_nothing_here() {
    let room = Room::with(&[ANNA, BOB]);
    let dir = TempDir::new("azlin-log");
    let open = || AzlinLog::open(room.device(ANNA), LOG, Some(dir.path())).expect("the disk is there");
    say_all(&open(), &["one", "two", "three"]);
    let bob = room.log_of(BOB);
    let right = room.rows();
    // Yesterday's disk, and somebody has written since.
    room.set_back_to(1);
    say(&room.log_of(BOB), "four");
    say(&bob, "five");
    let sent = room.sent();
    // The program is started two times.
    for _ in 0..2 {
        let log = open();
        let seen = say(&log, "I am here");
        assert_eq!(said(&seen), ["one", "two", "three"], "the lines that were read stay");
        assert_eq!(seen.troubles, [Trouble::OtherRecords { from: RecordNumber::new(3).expect("a number") }]);
        assert!(matches!(seen.sending, Sending::Waits(_)));
        assert_eq!(room.sent(), sent, "nothing is written into a log that is another one");
        assert!(matches!(log.append("nor by a program"), Written::Refused(_)));
    }
    // The right disk is back.
    room.has(right);
    let seen = look(&open());
    assert_eq!(said(&seen), ["one", "two", "three", "I am here", "I am here"]);
    assert_eq!((seen.own, seen.troubles), (vec![], vec![]));
}

#[test]
fn a_server_that_is_behind_the_others_is_no_alarm() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    say_all(&anna, &["one", "two", "three"]);
    room.hide(3);
    let seen = look(&anna);
    assert_eq!((said(&seen).len(), seen.troubles), (3, vec![]));
}

// ---- which records count ----

#[test]
fn what_a_removed_member_wrote_before_counts_and_nothing_after() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&bob, "before");
    let late = record(&bob, "with the date of yesterday");
    room.take_out(BOB);
    room.put(*late);
    let seen = look(&anna);
    assert_eq!(said(&seen), ["before", "(does not count)"]);
    let epoch = Epoch::new(2).expect("a key number");
    assert_eq!(seen.lines[1].says, Says::DoesNotCount(Why::NoRightAtTheNewKey { epoch }));
    assert_eq!(anna.read(1, 100).expect("the storage answers").lines.len(), 1, "a program does not see it");
}

#[test]
fn a_record_that_stands_behind_the_end_counts_when_its_author_stayed() {
    let room = Room::with(&[ANNA, BOB, CARL]);
    let (anna, carl) = (room.log_of(ANNA), room.log_of(CARL));
    say(&anna, "one");
    // Carl writes at the moment in which Bob is taken out: his record is under the old key.
    let late = record(&carl, "two");
    room.take_out(BOB);
    room.put(*late);
    assert_eq!(said(&look(&anna)), ["one", "two"]);
}

// ---- a program ----

#[test]
fn a_program_sees_that_a_line_before_its_last_one_counts_no_more() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say(&anna, "one");
    let read = room.end();
    say(&bob, "two");
    say(&anna, "three");
    let program = |from| anna.read(from, 100).expect("the storage answers").lines;
    let lines = program(1);
    assert_eq!(lines.iter().map(|line| line.number).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(program(3), lines[2..], "the mark stays as long as nothing changes");
    // The manager who takes Bob out has not read his line.
    room.take_out_after(BOB, read);
    let again = program(3);
    assert_eq!((again[0].number, again[0].text.as_str()), (3, "three"));
    assert_ne!(again[0].mark, lines[2].mark, "so the program begins anew");
    assert_eq!(program(1).iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["one", "three"]);
}

#[test]
fn a_program_writes_only_right_behind_what_it_has_read() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    assert_eq!(anna.add("Ben is an administrator", 0), Written::Done(1));
    assert_eq!(bob.add("Ben is none", 0), Written::Theirs, "he has not read the first line");
    assert_eq!(bob.add("Ben is none", 1), Written::Done(2));
    // Somebody is faster on the way.
    let late = {
        let knows = anna.home.knows(HowNew::Now).expect("the lists are there");
        let words = Words { id: MessageId([4; 16]), stands: Stands::RightBehind, at: 1, text: String::from("late") };
        let before = BeforeRecord::At { place: anna.place(RecordNumber::FIRST).expect("she has read the first") };
        match anna.make(&words, before, knows.as_ref()).expect("it is signed") {
            Made::Record(record) => record,
            Made::NoRight => panic!("she may write"),
        }
    };
    room.put(*late);
    assert_eq!(said(&look(&anna)), ["Ben is an administrator", "Ben is none", "(too late)"]);
}

#[test]
fn a_program_hears_when_nobody_knows_whether_its_line_is_there() {
    let room = Room::with(&[ANNA]);
    let anna = room.log_of(ANNA);
    room.goes([Next::TakenAndLost, Next::Lost]);
    assert!(matches!(anna.append("one"), Written::Unsure { number: 1, .. }));
    assert!(matches!(anna.append("two"), Written::NotReached(_)));
    assert_eq!(said(&look(&anna)), ["one"]);
    assert!(matches!(anna.append(&"x".repeat(crate::azlin::TEXT_MOST + 1)), Written::Refused(_)));
}

// ---- packs ----

#[test]
fn a_pack_with_a_false_signature_is_not_taken() {
    let room = Room::with(&[ANNA, BOB]);
    say_all(&room.log_of(ANNA), &["one", "two", "three"]);
    // Whoever makes the pack puts the signature of another record under the second one. The running hash does not notice that.
    room.tidy_up_with(BOB, 3, |rows| {
        let other = rows[0].record.signatures().to_vec();
        rows[1].record = SignedRecord::read(rows[1].record.text_bytes(), other, Vec::new()).expect("a record");
    });
    let seen = look(&room.log_of(BOB));
    let through = RecordNumber::new(3).expect("a number");
    assert_eq!(said(&seen), ["(tidy)"], "nobody reads that the message of Anna counts for nobody");
    assert_eq!(seen.troubles, [Trouble::OlderAreGone { through }]);
}

#[test]
fn a_new_device_reads_the_older_records_from_the_packs() {
    let room = Room::with(&[ANNA, BOB]);
    let anna = room.log_of(ANNA);
    say_all(&anna, &["one", "two", "three", "four"]);
    room.tidy_up(ANNA, 2);
    say(&anna, "five");
    room.tidy_up(ANNA, 4);
    say(&anna, "six");
    let all = ["one", "two", "three", "four", "(tidy)", "five", "(tidy)", "six"];
    let new = look(&room.log_of(BOB));
    assert_eq!((said(&new), new.troubles), (all.map(String::from).to_vec(), vec![]));
    let old = look(&anna);
    assert_eq!((said(&old), old.troubles), (all.map(String::from).to_vec(), vec![]), "somebody who had read them goes on");
}

#[test]
fn a_pack_that_the_storage_has_lost_is_told() {
    let room = Room::with(&[ANNA, BOB]);
    let (anna, bob) = (room.log_of(ANNA), room.log_of(BOB));
    say_all(&anna, &["one", "two", "three", "four"]);
    bob.read(1, 1).expect("the storage answers");
    say(&anna, "five");
    room.tidy_up(ANNA, 5);
    say(&anna, "six");
    room.lose_pack(5);
    let through = RecordNumber::new(5).expect("a number");
    let new = look(&room.log_of(BOB));
    assert_eq!((said(&new), new.troubles), (vec![String::from("(tidy)"), String::from("six")], vec![Trouble::OlderAreGone { through }]));
    let seen = look(&bob);
    assert_eq!(said(&seen), ["one", "two", "three", "four"], "what he has read stays");
    assert_eq!(seen.troubles, [Trouble::OlderAreGone { through }]);
    // He says that he goes on without them.
    bob.begin_anew().expect("there is no disk");
    assert_eq!(said(&look(&bob)), ["(tidy)", "six"]);
    assert_eq!(said(&look(&anna)).len(), 7, "whoever has all of them misses nothing");
}

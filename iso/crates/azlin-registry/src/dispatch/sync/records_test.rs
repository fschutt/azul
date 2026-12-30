//! The logs: the place of a message, the pack that takes the place of old ones, and that no message gets lost on the way.

use azlin_content::pack::pack_name;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, Again, LogName, Named, RecordNumber, RecordPlace};
use azlin_seams::{Epoch, Hash48, RestoreEpoch, Span};
use azlin_sync_node::{
    write_pack, BeforeRecord, LogId, LoggedRecord, Order, RecordAuthor, SignedRecord, TidyUp, What,
    WhichLog,
};
use azlin_wire::limits::LOG_ENDS_MOST;
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{Deleted, NeededBy, Ordered, Rest};

use super::bed::{in_order, read_again, signed, signed_again, Bed, Who, With, SPACE};
use super::read::LogRead;
use super::records::{page, PackRead};
use super::refused::{BadRecord, NoSync, NotHis};
use super::shares::LOGS_OF_ALL;
use super::{Appended, LogAppend, OrderWay};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::sync_rows::{
    AccountUses, ObjectChange, ObjectMove, SpaceSync, SyncFact, SyncPart, SyncRow, SyncRowKey,
};
use crate::testkit::filler_signer;
use Who::{Anna, Bob, Carol, Mallory};

pub(super) const CHAT: LogName = LogName::from_bytes([0x61; 16]);
const NAMED: WhichLog = WhichLog::Named { log: CHAT };
const THE_LOG: LogId = LogId {
    space: SPACE,
    log: NAMED,
};
const HOUR: Span = Span::hours(1);

const BAD_PACK: NoSync = NoSync::Record(BadRecord::Pack);
const NO_SUCH_PLACE: NoSync = NoSync::Record(BadRecord::NoSuchPlace);

fn number(n: u64) -> RecordNumber {
    RecordNumber::new(n).expect("a number from 1 on")
}

/// A pack with records of the conversation, and the word about it.
#[derive(Clone)]
pub(super) struct Packed {
    pub bytes: Vec<u8>,
    pub word: TidyUp,
}

impl Packed {
    /// These records, all in their order, as an honest laptop packs them.
    pub fn of(records: &[LoggedRecord]) -> Packed {
        let bytes = write_pack(BeforeRecord::First, records).expect("no record is missing");
        let word = TidyUp {
            pack: pack_name(&bytes),
            from: BeforeRecord::First,
            through: records.last().expect("one record").place(),
            count: records.len() as u64,
            instead_of: None,
        };
        Packed { bytes, word }
    }

    /// What the server finds in it. `older` is the last record of the pack that it takes the place of.
    fn read(&self, older: Option<u64>) -> Option<PackRead> {
        PackRead::of(&self.word, THE_LOG, &self.bytes, older.map(number))
    }
}

impl Bed {
    /// A conversation of Anna and Bob with so many messages, one in an hour.
    fn talks(&mut self, messages: u64) {
        for n in 1..=messages {
            let who = if n % 2 == 0 { Bob } else { Anna };
            self.says(who, CHAT, format!("message {n}").as_bytes());
            self.later(HOUR);
        }
    }

    /// Bob's laptop sends the pack and says what is in it.
    pub(super) fn puts_away(
        &mut self,
        pack: &Packed,
        older: Option<u64>,
    ) -> Result<Appended, NoSync> {
        self.sends_pack(&pack.bytes);
        self.tidies(Bob, CHAT, pack.word, pack.read(older))
    }

    /// The numbers of the records that the registry still has itself.
    fn rows_in(&self, log: WhichLog) -> Vec<u64> {
        let account = &self.account.account;
        let rows = page(
            &self.reg,
            account,
            self.space.space,
            log,
            RecordNumber::FIRST,
            PageLimit::MAX,
        );
        let rows = rows.expect("rows that fit").into_iter();
        rows.map(|row| row.place.number.get()).collect()
    }

    /// The numbers of the records that somebody reads from here on.
    fn numbers(&self, from: u64) -> Vec<u64> {
        match self.reads(NAMED, from) {
            LogRead::Records { records, rest } => {
                assert_eq!(rest, Rest::End);
                let records = records.records.into_vec().into_iter();
                records.map(|logged| logged.number.get()).collect()
            }
            LogRead::InPacks { through } => panic!("up to {through:?} they are in a pack"),
        }
    }

    pub(super) fn has_fact(&mut self, fact: SyncFact) {
        let account = self.account.account;
        self.commits(&[Change::PutSyncRow(SyncRow { account, fact })]);
    }
}

fn in_a_pack(through: u64) -> LogRead {
    LogRead::InPacks {
        through: number(through),
    }
}

// ---- the place of a message ----

/// The first message gets the number 1, and every one the next. The running hash says what stood before it.
#[test]
fn a_message_gets_the_next_number_and_a_hash_over_all_before_it() {
    let mut bed = Bed::new();
    let mut running = Hash48::ZERO;
    for (n, who) in (1..=3).zip([Anna, Bob, Anna]) {
        let append = bed.message(who, CHAT, format!("message {n}").as_bytes());
        running = read_again(&append.record).running(&running);
        let appended = bed.appends(append).expect("a message that fits");
        let place = RecordPlace {
            number: number(n),
            running,
        };
        assert_eq!((appended.place, appended.time), (place, bed.now));
        bed.later(HOUR);
    }
    let logged = bed.logged(CHAT);
    let last = logged.last().expect("three records");
    assert_eq!((logged.len(), last.running), (3, running));
    // another conversation has its own numbers
    let other = LogName::from_bytes([0x62; 16]);
    assert_eq!(bed.says(Anna, other, b"hello").number, RecordNumber::FIRST);
}

/// Anna's laptop heard no answer and sends the message again. Meanwhile Bob has written.
#[test]
fn a_message_that_comes_twice_stands_there_once() {
    let mut bed = Bed::new();
    let hello = bed.message(Anna, CHAT, b"hello");
    let first = bed.appends(hello.clone()).expect("a message that fits");
    bed.later(HOUR);
    bed.says(Bob, CHAT, b"good morning");
    bed.later(HOUR);
    let again = bed.appends(hello).expect("the same answer");
    let expected = Appended {
        again: Again::Already,
        ..first
    };
    assert_eq!(again, expected);
    assert_eq!(bed.numbers(1), [1, 2]);
}

/// A signature has a random part. The same message, signed twice, has two forms and is one message, for the registry and for everybody who
/// reads: the running hash is over the text.
#[test]
fn the_same_text_signed_twice_has_one_running_hash() {
    let mut bed = Bed::new();
    let hello = bed.message(Anna, CHAT, b"hello");
    let other = LogAppend {
        record: signed_again(&hello.record),
        ..hello.clone()
    };
    let (one, two) = (read_again(&hello.record), read_again(&other.record));
    assert_ne!(one.signatures(), two.signatures());
    assert_eq!(one.running(&Hash48::ZERO), two.running(&Hash48::ZERO));

    let first = bed.appends(hello).expect("a message that fits");
    let again = bed.appends(other).expect("the same message");
    assert_eq!((again.again, again.place), (Again::Already, first.place));
    let logged = bed.logged(CHAT);
    let signatures: Vec<&[u8]> = logged.iter().map(|one| one.record.signatures()).collect();
    assert_eq!(signatures, [one.signatures()], "the first form stays");
}

/// Two people write at the same time. Both had read message 1, and both messages count. A place that the log never had is another matter: the record
/// was written for another log, or before the storage came back out of a copy.
#[test]
fn a_message_names_a_place_that_the_log_has() {
    let mut bed = Bed::new();
    bed.says(Anna, CHAT, b"lunch?");
    let (one, two) = (
        bed.message(Anna, CHAT, b"at one"),
        bed.message(Bob, CHAT, b"at two"),
    );
    bed.appends(one).expect("a message that fits");
    let appended = bed.appends(two).expect("he had read the first one");
    assert_eq!(appended.place.number, number(3));

    let mut other = Bed::new();
    other.says(Bob, CHAT, b"in another space, or on another day");
    let stranger = other.message(Anna, CHAT, b"yes");
    assert_eq!(bed.appends(stranger), Err(NO_SUCH_PLACE));
    let mut later = Bed::new();
    later.talks(7);
    let too_far = later.message(Anna, CHAT, b"yes");
    assert_eq!(bed.appends(too_far), Err(NO_SUCH_PLACE));
    assert_eq!(bed.numbers(1), [1, 2, 3]);
}

/// Mallory was taken out and the space got its next key. A message under the old key can still be read by her.
#[test]
fn a_message_under_the_old_key_is_refused() {
    let mut bed = Bed::new();
    let old = bed.message(Bob, CHAT, b"she must not read this");
    let newest = Epoch::new(2).expect("a number from 1 on");
    let space = bed.space.clone();
    bed.has_space(azlin_spaces::SpaceRow {
        key_epoch: newest,
        ..space
    });
    assert_eq!(bed.appends(old), Err(NoSync::OtherKey { newest }));
    bed.says(Bob, CHAT, b"and this one goes");
}

#[test]
fn a_space_has_as_many_logs_as_a_new_key_can_name() {
    let mut bed = Bed::new();
    bed.says(Anna, CHAT, b"hello");
    let full = SpaceSync {
        logs: LOG_ENDS_MOST,
        ..SpaceSync::EMPTY
    };
    bed.has_fact(SyncFact::Now(bed.space.space, full));
    let one_more = bed.message(Anna, LogName::from_bytes([0x62; 16]), b"hello");
    assert_eq!(bed.appends(one_more), Err(NoSync::TooManyLogs));
    bed.says(Bob, CHAT, b"the old ones go on");
}

/// Somebody fills all logs with messages, so that nobody can stop his order to erase the files.
#[test]
fn a_full_log_still_takes_a_stop() {
    let mut bed = Bed::new();
    let file = bed.sends_pack(b"the letters");
    let names = in_order(&[file.clone()]);
    bed.tells(Anna, With::Finger, OrderWay::Lock, Order::Erase { names })
        .expect("she may");
    let full = LOGS_OF_ALL;
    bed.has_fact(SyncFact::Account(AccountUses {
        bytes: full,
        spaces: 1,
    }));

    let message = bed.message(Bob, CHAT, b"one more");
    let (used, most) = (full, full);
    assert_eq!(bed.appends(message), Err(NoSync::LogsFull { used, most }));
    let BeforeRecord::At { place: order } = bed.end_of(WhichLog::Orders) else {
        panic!("the order to erase stands there");
    };
    let stopped = bed.tells(Anna, With::Device, OrderWay::Lock, Order::Stop { order });
    assert_eq!(stopped, Ok(vec![Ordered::Now]));
    assert!(bed.is_served(&file));
}

// ---- after a restore of the whole storage ----

/// What was written after the copy is lost, and some devices have read it. The next message has the next place, and a number above all of them.
#[test]
fn after_a_restore_a_log_goes_on_far_above_its_last_number() {
    let at = |restore, place| RecordNumber::at(RestoreEpoch::new(restore), place);
    let mut bed = Bed::new();
    bed.talks(2);
    bed.comes_back_by(7);
    for place in [3, 4] {
        let next = bed.says(Bob, CHAT, b"after the first one").number;
        assert_eq!(Some(next), at(7, place));
    }
    // Two more, and nobody wrote in between.
    bed.comes_back_by(8);
    bed.comes_back_by(9);
    let next = bed.says(Bob, CHAT, b"after the third one").number;
    assert_eq!(Some(next), at(9, 5));
    let other = LogName::from_bytes([0x62; 16]);
    let first = bed.says(Anna, other, b"a new conversation").number;
    assert_eq!(Some(first), at(9, 1));

    // A pack has the messages from before and after, and the log can be read on behind it.
    let all = bed.logged(CHAT);
    let numbers: Vec<Option<RecordNumber>> = all.iter().map(|one| Some(one.seq)).collect();
    assert_eq!(numbers, [at(0, 1), at(0, 2), at(7, 3), at(7, 4), at(9, 5)]);
    bed.puts_away(&Packed::of(&all), None)
        .expect("a pack that has them");
    let through = at(9, 5).expect("a place");
    assert_eq!(bed.reads(NAMED, 1), LogRead::InPacks { through });
    let behind = through.next().expect("a place").get();
    assert_eq!(bed.numbers(behind), [behind], "the word about the pack");
}

/// Without that a device could take a message of the lost days for the one that got its number later. A registry with an older restore than the log
/// names is damaged, and it says so.
#[test]
fn a_log_does_not_go_back_behind_a_restore() {
    let mut bed = Bed::new();
    bed.comes_back_by(9);
    bed.talks(1);
    bed.comes_back_by(7);
    let message = bed.message(Anna, CHAT, b"hello");
    assert!(bed.breaks_off(message));
}

// ---- a pack takes the place of old messages ----

#[test]
fn old_messages_are_read_out_of_their_pack_and_leave_the_registry_later() {
    let mut bed = Bed::new();
    bed.talks(6);
    let all = bed.logged(CHAT);
    let pack = Packed::of(&all[..4]);
    let done = bed.puts_away(&pack, None).expect("a pack that has them");
    assert_eq!(done.place.number, number(7), "the word is a record itself");
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(4));
    assert_eq!(bed.reads(NAMED, 4), in_a_pack(4));
    assert_eq!(bed.numbers(5), [5, 6, 7]);

    // The rows stay as long as a deleted file does: until then the pack can turn out to be damaged.
    bed.later(Span::days(29));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [1, 2, 3, 4, 5, 6, 7]);
    bed.later(Span::days(1));
    assert_eq!(bed.works_in_steps_of(3).records, 4);
    assert_eq!(bed.rows_in(NAMED), [5, 6, 7]);
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(4));
    assert_eq!(bed.numbers(5), [5, 6, 7]);

    // What the pack has back out of it is what stood there: the text, the time, the number and the signature.
    let back = pack
        .word
        .open(THE_LOG, &pack.bytes)
        .expect("the pack that was sent");
    assert_eq!(back, all[..4]);
}

/// Somebody who may write files wants a message to be gone, and sends a pack in which it is missing or changed.
#[test]
fn a_pack_with_other_records_takes_no_message_away() {
    let mut bed = Bed::new();
    bed.talks(5);
    let all = bed.logged(CHAT);
    let honest = Packed::of(&all);
    let with = |change: &dyn Fn(&mut Vec<LoggedRecord>)| {
        let mut records = all.clone();
        change(&mut records);
        Packed::of(&records)
    };
    let another_signature = with(&|records| {
        let record = &records[2].record;
        let mut signatures = record.signatures().to_vec();
        signatures[0] ^= 1;
        let changed = SignedRecord::read(record.text_bytes(), signatures, Vec::new());
        records[2].record = changed.expect("a record");
    });
    let another_time = with(&|records| {
        records[2].at = records[3].at;
    });
    // Both have the right texts, so the pack itself fits to its word. Only the registry knows who signed and when.
    for (what, pack) in [
        ("another signature", &another_signature),
        ("another time", &another_time),
    ] {
        assert!(pack.read(None).is_some(), "{what}");
        assert_eq!(bed.puts_away(pack, None), Err(BAD_PACK), "{what}");
    }

    // The last message is missing, and the word says that it is the end of the pack.
    let short = Packed::of(&all[..4]);
    let lie = Packed {
        word: TidyUp {
            through: honest.word.through,
            count: 5,
            ..short.word
        },
        ..short
    };
    assert_eq!(lie.read(None), None);
    assert_eq!(bed.puts_away(&lie, None), Err(BAD_PACK));

    // What the server found is what counts, also when it is about another pack.
    let found = Packed::of(&all[..4]).read(None);
    let moved = bed.tidies(Bob, CHAT, honest.word, found);
    assert_eq!(moved, Err(BAD_PACK));

    assert_eq!(bed.numbers(1), [1, 2, 3, 4, 5]);
    bed.puts_away(&honest, None).expect("a pack that has them");
}

/// "All messages up to number 5 are in this pack", and there is no pack, or it has none.
#[test]
fn an_empty_pack_takes_no_message_away() {
    let mut bed = Bed::new();
    bed.talks(5);
    let pack = Packed::of(&bed.logged(CHAT));
    let bytes = b"azlin-records-1\n".to_vec();
    let empty = Packed {
        word: TidyUp {
            pack: pack_name(&bytes),
            ..pack.word
        },
        bytes,
    };
    assert_eq!(empty.read(None), None);
    assert_eq!(bed.puts_away(&empty, None), Err(BAD_PACK));

    // The right pack, and nobody has sent it.
    let found = pack.read(None);
    let missing = bed.tidies(Bob, CHAT, pack.word, found);
    assert!(
        matches!(missing, Err(NoSync::MissingObjects(_))),
        "{missing:?}"
    );
    assert_eq!(bed.numbers(1), [1, 2, 3, 4, 5]);
}

/// A pack begins where the last one ended. One that leaves out what lies between would hide it.
#[test]
fn a_second_pack_begins_behind_the_first_one() {
    let mut bed = Bed::new();
    bed.talks(6);
    let all = bed.logged(CHAT);
    bed.puts_away(&Packed::of(&all[..2]), None)
        .expect("a pack that has them");

    let behind = |from: usize| {
        let place = all[from - 1].place();
        let from_there = BeforeRecord::At { place };
        let records = &all[from..];
        let bytes = write_pack(from_there, records).expect("no record is missing");
        let word = TidyUp {
            pack: pack_name(&bytes),
            from: from_there,
            through: all[5].place(),
            count: records.len() as u64,
            instead_of: None,
        };
        Packed { bytes, word }
    };
    assert_eq!(bed.puts_away(&behind(3), None), Err(BAD_PACK));
    assert_eq!(bed.puts_away(&Packed::of(&all), None), Err(BAD_PACK));
    bed.puts_away(&behind(2), None).expect("the next records");
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(6));
}

/// Many small packs become one. The older one is needed no more, and can be deleted as any other pack.
#[test]
fn a_larger_pack_takes_the_place_of_the_older_one() {
    let mut bed = Bed::new();
    bed.talks(6);
    let all = bed.logged(CHAT);
    let small = Packed::of(&all[..2]);
    bed.puts_away(&small, None).expect("a pack that has them");
    let of = |pack: &Packed| {
        let name = crate::sync_rows::pack_object(&pack.word.pack);
        let hash = pack.word.pack;
        Named { name, hash }
    };
    bed.later(Span::days(20));
    let needed = Deleted::StillNeeded {
        by: NeededBy::Record,
    };
    assert_eq!(bed.deletes(Bob, &[of(&small)]), Ok(vec![needed]));

    let large = Packed::of(&all);
    let large = Packed {
        word: TidyUp {
            instead_of: Some(small.word.pack),
            ..large.word
        },
        ..large
    };
    // The registry compares also the part that both have. Its own rows of it can be gone already.
    assert_eq!(bed.puts_away(&large, None), Err(BAD_PACK));
    bed.puts_away(&large, Some(2)).expect("the larger one");
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(6));
    let gone = bed.deletes(Bob, &[of(&small), of(&large)]);
    let mut gone = gone.expect("he may");
    gone.sort_unstable_by_key(|one| *one != Deleted::Gone);
    assert_eq!(gone, [Deleted::Gone, needed]);

    bed.later(Span::days(40));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [7, 8]);
    assert!(bed.has_bytes(&of(&large)));
}

/// Bob's laptop makes the first pack larger, and then begins a new one. RED when the records of the first pack stay in the registry for ever, because the
/// newest pack does not have them.
#[test]
fn records_of_an_older_pack_leave_the_registry_too() {
    let mut bed = Bed::new();
    bed.talks(6);
    let all = bed.logged(CHAT);
    let first = Packed::of(&all[..2]);
    bed.puts_away(&first, None).expect("a pack that has them");
    let larger = Packed::of(&all[..4]);
    let larger = Packed {
        word: TidyUp {
            instead_of: Some(first.word.pack),
            ..larger.word
        },
        ..larger
    };
    bed.puts_away(&larger, Some(2)).expect("the larger one");
    let place = all[3].place();
    let from = BeforeRecord::At { place };
    let bytes = write_pack(from, &all[4..]).expect("no record is missing");
    let word = TidyUp {
        pack: pack_name(&bytes),
        from,
        through: all[5].place(),
        count: 2,
        instead_of: None,
    };
    bed.puts_away(&Packed { bytes, word }, None)
        .expect("the next records");
    bed.later(Span::days(20));
    let hash = first.word.pack;
    let name = crate::sync_rows::pack_object(&hash);
    let gone = bed.deletes(Bob, &[Named { name, hash }]);
    assert_eq!(gone, Ok(vec![Deleted::Gone]));

    bed.later(Span::days(40));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [7, 8, 9], "only the words about packs");
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(6));
    // Only the newest row about a pack is needed for the next one.
    let row = |first| bed.row(SyncPart::Packed(NAMED, number(first)));
    assert_eq!((row(1), row(3)), (None, None));
    assert!(row(5).is_some());
}

/// A visitor of a link writes comments, and Carol reads. Neither says where the messages of the others are.
#[test]
fn only_whoever_writes_files_tidies_up() {
    let mut bed = Bed::new();
    bed.talks(3);
    let pack = Packed::of(&bed.logged(CHAT));
    bed.sends_pack(&pack.bytes);
    for (who, why) in [(Carol, NotHis::Role), (Mallory, NotHis::Stranger)] {
        let refused = bed.tidies(who, CHAT, pack.word, pack.read(None));
        assert_eq!(refused, Err(NoSync::NotHis(why)), "{who:?}");
    }

    let of_a_visitor = |bed: &Bed, what| {
        let mut text = bed.text(Anna, NAMED, what);
        text.author = RecordAuthor::Visitor {
            link: PublicLinkId::from_bytes([1; 8]).expect("the first four bits are zero"),
            signer: filler_signer(9),
        };
        signed(text, &[9; 64], With::Device)
    };
    let tidy = LogAppend {
        record: of_a_visitor(&bed, What::TidyUp(pack.word)),
        ask: wire::LogAppend {
            space: bed.space.space,
            log: CHAT,
            kind: wire::LogEntryKind::TidyUp,
        },
        account: bed.account.account,
        pack: pack.read(None),
    };
    assert_eq!(bed.appends(tidy), Err(NoSync::NotHis(NotHis::Role)));
    let sealed = b"a nice picture".to_vec();
    let comment = LogAppend {
        record: of_a_visitor(&bed, What::Message { sealed }),
        ..bed.message(Anna, CHAT, b"in its place")
    };
    bed.appends(comment).expect("he may write a comment");
    assert_eq!(bed.numbers(1), [1, 2, 3, 4]);
}

/// The disks lost the pack before the rows were gone. The registry has the only copy then, so it shows its own rows and keeps them.
#[test]
fn messages_whose_pack_is_not_there_come_from_the_registry() {
    let mut bed = Bed::new();
    bed.talks(4);
    let pack = Packed::of(&bed.logged(CHAT));
    bed.puts_away(&pack, None).expect("a pack that has them");
    let at = bed.at(&crate::sync_rows::pack_object(&pack.word.pack));
    let was = bed.reg.object(&at).expect("a registry that answers");
    let lost = ObjectChange {
        at,
        was: was.expect("the pack"),
        to: ObjectMove::Purge,
    };
    bed.commits(&[Change::ChangeObject(lost)]);

    assert_eq!(bed.numbers(1), [1, 2, 3, 4, 5]);
    bed.later(Span::days(400));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [1, 2, 3, 4, 5]);
    assert_eq!(bed.numbers(1), [1, 2, 3, 4, 5]);
}

/// A court orders that a conversation goes. Its pack is erased, and the rows of the registry must not outlive it for weeks.
#[test]
fn erasing_a_pack_with_messages_takes_them_out_of_the_registry_too() {
    let mut bed = Bed::new();
    bed.talks(4);
    let pack = Packed::of(&bed.logged(CHAT));
    bed.puts_away(&pack, None).expect("a pack that has them");
    let hash = pack.word.pack;
    let name = crate::sync_rows::pack_object(&hash);
    let names = vec![Named { name, hash }];
    let erase = Order::Erase { names };
    bed.tells(Anna, With::Finger, OrderWay::Lock, erase)
        .expect("she may");
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(4), "nobody reads them");

    bed.later(Span::hours(48));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [5]);
    assert_eq!(bed.reads(NAMED, 1), in_a_pack(4));
    bed.says(Bob, CHAT, b"the conversation goes on");
}

/// Old messages leave the registry, and with them the word that a text stood there. Somebody who sends one of them again names an old place.
#[test]
fn an_old_message_does_not_come_in_a_second_time() {
    let mut bed = Bed::new();
    bed.talks(2);
    let old = bed.message(Anna, CHAT, b"I agree");
    bed.appends(old.clone()).expect("a message that fits");
    bed.talks(2);
    let pack = Packed::of(&bed.logged(CHAT)[..4]);
    let behind_the_pack = {
        let mut text = bed.text(Bob, NAMED, hello());
        text.before = BeforeRecord::At {
            place: pack.word.through,
        };
        signed(text, &[2; 64], With::Device)
    };
    bed.puts_away(&pack, None).expect("a pack that has them");
    bed.later(Span::days(30));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [5, 6]);

    assert_eq!(bed.appends(old), Err(NO_SUCH_PLACE));
    // The last one in the pack can still be named: everything behind it is there, so a second one would be found.
    let late = LogAppend {
        record: behind_the_pack,
        ..bed.message(Bob, CHAT, b"in its place")
    };
    bed.appends(late).expect("he had read the pack");
}

fn hello() -> What {
    What::Message {
        sealed: b"hello".to_vec(),
    }
}

// ---- what the bytes cost ----

/// All logs of an account together have a limit. What a pack has counts no more from the word on, although its rows stay for a while.
#[test]
fn the_bytes_of_the_logs_are_counted_and_given_back() {
    let mut bed = Bed::new();
    let used = |bed: &Bed| {
        let account: &AccountId = &bed.account.account;
        let row = bed.reg.sync_row(account, &SyncRowKey::Account);
        match row.expect("a registry that answers").map(|row| row.fact) {
            Some(SyncFact::Account(logs)) => logs.bytes,
            None => azlin_seams::ByteCount::ZERO,
            Some(other) => panic!("another row: {other:?}"),
        }
    };
    // The records behind this one.
    let rows = |bed: &Bed, packed: u64| {
        let account = &bed.account.account;
        let space = bed.space.space;
        let rows = page(
            &bed.reg,
            account,
            space,
            NAMED,
            RecordNumber::FIRST,
            PageLimit::MAX,
        );
        let rows = rows.expect("rows that fit").into_iter();
        let rows = rows.filter(|row| row.place.number.get() > packed);
        rows.fold(azlin_seams::ByteCount::ZERO, |sum, row| {
            sum.saturating_add(row.size())
        })
    };
    bed.talks(5);
    assert!(used(&bed) > azlin_seams::ByteCount::ZERO);
    assert_eq!(used(&bed), rows(&bed, 0));
    let logged = bed.logged(CHAT);
    bed.puts_away(&Packed::of(&logged[..1]), None)
        .expect("a pack that has the first one");
    assert_eq!(bed.rows_in(NAMED), [1, 2, 3, 4, 5, 6]);
    assert_eq!(used(&bed), rows(&bed, 1));
    bed.later(Span::days(30));
    bed.works();
    assert_eq!(bed.rows_in(NAMED), [2, 3, 4, 5, 6]);
    assert_eq!(used(&bed), rows(&bed, 1));
    // An order is no message. It costs the account no room, and needs none.
    let before = used(&bed);
    let file = bed.sends_pack(b"a letter");
    bed.later(Span::days(14));
    bed.deletes(Bob, &[file]).expect("he may");
    assert!(bed.row(SyncPart::LogEnd(WhichLog::Orders)).is_some());
    assert_eq!(used(&bed), before);
}

//! The logs of a space. Which place a message gets, and whose signature counts, is decided by the registry and has its tests there
//! (`azlin_registry::dispatch::sync`). Here is which order the node makes of a message, what it finds in a pack, and what a device reads.

use azlin_chain::{Home, Position};
use azlin_content::pack::pack_name;
use azlin_proto::contract4::native::Status;
use azlin_regbase::{AccountKind, LeaderTime, MemberId, RecordPlace, SignerId, SpaceId};
use azlin_registry::check::May;
use azlin_registry::dispatch::sync::records::bytes_of;
use azlin_registry::sync_rows::{EndsRow, LogEndRow, RecordRow, SyncFact, SyncRow};
use azlin_registry::testkit::Fixture;
use azlin_registry::{AccountRow, AccountState, Change};
use azlin_seams::{Epoch, Hash48, Stamp};
use azlin_sync_node::{
    write_pack, BeforeRecord, DeviceAuthor, LoggedRecord, RecordAuthor, RecordText,
};
use azlin_wire::ids::{Again, RecordNumber};
use azlin_wire::refuse::{Missing, NotFound};
use azlin_wire::values::{List, RecordBytes, RecordCount, Signatures};
use azlin_wire::verbs::{LogEntryKind, ObjectClass, PackPut, PackPutAnswer, Records, Rest};

use super::super::session::Guest;
use super::super::test_bed::*;
use super::*;

const CHAT: LogName = LogName::from_bytes([0x61; 16]);
const NAMED: WhichLog = WhichLog::Named { log: CHAT };
const THE_LOG: LogId = LogId {
    space: HERS,
    log: NAMED,
};

/// What Alice's laptop writes into the log of a space. The node reads what kind of thing it is. Who signed it is looked at by the registry.
pub(in crate::s3d::native) fn text(space: SpaceId, log: WhichLog, what: What) -> RecordText {
    let place = log_place(1);
    RecordText {
        space,
        log,
        author: RecordAuthor::Device(DeviceAuthor {
            home: Home::Here,
            member: MemberId::from_bytes([1; 16]),
            device: LAPTOP,
            signer: SignerId::from_bytes([1; 48]),
            position: Position {
                space_chain: place,
                team_log: place,
            },
            key_epoch: Epoch::new(1).unwrap(),
        }),
        before: BeforeRecord::First,
        what,
    }
}

pub(in crate::s3d::native) fn signed(text: RecordText) -> SignedRecord {
    SignedRecord::new(text, vec![1; 8], vec![]).unwrap()
}

/// The record as it goes over the network.
pub(in crate::s3d::native) fn sent(record: &SignedRecord) -> Record {
    Record {
        text: RecordBytes::new(record.text_bytes().to_vec()).unwrap(),
        signatures: Signatures::new(record.signatures().to_vec()).unwrap(),
        passkeys: List::new(vec![]).unwrap(),
    }
}

fn message(log: WhichLog, sealed: &[u8]) -> SignedRecord {
    let sealed = sealed.to_vec();
    signed(text(HERS, log, What::Message { sealed }))
}

/// So many messages of one log, as somebody has read them.
fn conversation(log: WhichLog, count: u64) -> Vec<LoggedRecord> {
    let mut running = Hash48::ZERO;
    let logged = (1..=count).map(|n| {
        let record = message(log, format!("message {n}").as_bytes());
        running = record.running(&running);
        LoggedRecord {
            seq: RecordNumber::new(n).unwrap(),
            at: Stamp::from_secs(NOW + n),
            running,
            record,
        }
    });
    logged.collect()
}

const fn adds(kind: LogEntryKind) -> LogAppend {
    LogAppend {
        space: HERS,
        log: CHAT,
        kind,
    }
}

/// The group took a record and gave it this place.
fn taken(number: u64) -> SyncReply {
    SyncReply::Appended(Appended {
        again: Again::Now,
        place: RecordPlace {
            number: RecordNumber::new(number).unwrap(),
            running: Hash48::from_bytes([9; 48]),
        },
        time: LeaderTime::from_secs(NOW),
    })
}

// ---- log_append ----

/// RED when the order says another account or space than those of the right, or when the device gets another place than the group gave.
#[tokio::test]
async fn a_message_becomes_an_order_for_its_space() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let record = sent(&message(NAMED, b"sealed"));
    let ask = || adds(LogEntryKind::Message);
    bed.desk.will_say(taken(7));
    let got = bed.ask(&laptop, ask(), &record.encode().unwrap()).await;
    let got = got.done::<LogAppendAnswer>();
    assert_eq!((got.number.get(), got.time.as_secs()), (7, NOW));
    assert_eq!(got.running, Hash48::from_bytes([9; 48]));
    assert_eq!(got.again, Again::Now);
    let order = SyncCmd::LogAppend(Append {
        account: ALICE,
        ask: ask(),
        record,
        pack: None,
    });
    assert_eq!(bed.desk.sync_orders(), [order]);
}

/// The word that `records` stand in `pack` now.
fn word(pack: &[u8], records: &[LoggedRecord]) -> TidyUp {
    TidyUp {
        pack: pack_name(pack),
        from: BeforeRecord::First,
        through: records.last().unwrap().place(),
        count: records.len() as u64,
        instead_of: None,
    }
}

/// Alice's laptop stores a pack with records.
async fn stores(bed: &Bed, laptop: &Guest, pack: &[u8]) {
    let put = PackPut {
        class: ObjectClass::Records,
        ..bed.put(HERS, pack)
    };
    let upload = bed.ask(laptop, put, pack).await;
    let upload = upload.done::<PackPutAnswer>().upload;
    let got = bed
        .ask(laptop, commit(HERS, upload, name_of(pack)), b"")
        .await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
}

async fn tidies_up(bed: &Bed, laptop: &Guest, tidy: TidyUp) -> Got {
    let record = sent(&signed(text(HERS, NAMED, What::TidyUp(tidy))));
    let ask = adds(LogEntryKind::TidyUp);
    bed.ask(laptop, ask, &record.encode().unwrap()).await
}

/// The group cannot read a pack, so the order says what is in it. RED when it says something else, or when a pack with records cannot be stored.
#[tokio::test]
async fn the_node_sums_up_a_pack_for_the_group() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let records = conversation(NAMED, 3);
    let pack = write_pack(BeforeRecord::First, &records).unwrap();
    stores(&bed, &laptop, &pack).await;
    let tidy = word(&pack, &records);
    bed.desk.will_say(taken(4));
    let got = tidies_up(&bed, &laptop, tidy).await;
    assert_eq!(got.done::<LogAppendAnswer>().number.get(), 4);

    let orders = bed.desk.sync_orders();
    let [SyncCmd::LogAppend(Append {
        pack: Some(read), ..
    })] = orders.as_slice()
    else {
        panic!("{orders:?}");
    };
    assert_eq!(Some(*read), PackRead::of(&tidy, THE_LOG, &pack, None));
}

/// The records leave the registry because of such a word. RED when the group hears of a pack that nobody has, that lacks a message, or that has the
/// messages of another conversation.
#[tokio::test]
async fn a_pack_that_is_not_what_was_said_orders_nothing() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let records = conversation(NAMED, 3);
    let pack = write_pack(BeforeRecord::First, &records).unwrap();
    let got = tidies_up(&bed, &laptop, word(&pack, &records)).await;
    let what = Missing::Object;
    assert_eq!(got.refused(), NotFound { what }.into());

    stores(&bed, &laptop, &pack).await;
    let one_less = word(&pack, &records[..2]);
    let got = tidies_up(&bed, &laptop, one_less).await;
    assert_eq!(got.status(), Status::BadRequest, "one message too many");

    let log = LogName::from_bytes([0x62; 16]);
    let plans = conversation(WhichLog::Named { log }, 3);
    let of_plans = write_pack(BeforeRecord::First, &plans).unwrap();
    stores(&bed, &laptop, &of_plans).await;
    let got = tidies_up(&bed, &laptop, word(&of_plans, &plans)).await;
    assert_eq!(got.status(), Status::BadRequest, "another conversation");

    // A message that says of itself that it is about a pack.
    let hello = sent(&message(NAMED, b"hello")).encode().unwrap();
    let got = bed.ask(&laptop, adds(LogEntryKind::TidyUp), &hello).await;
    assert_eq!(got.status(), Status::BadRequest);
    assert!(bed.desk.sync_orders().is_empty());
}

// ---- log_get ----

fn records_from(of: RecordsOf, from: u64) -> LogGet {
    LogGet {
        space: HERS,
        what: LogWanted::Records {
            of,
            from: RecordNumber::new(from).unwrap(),
            most: RecordCount::new(100).unwrap(),
        },
    }
}

/// Everything that somebody can ask about the logs of the space.
fn questions() -> [LogGet; 6] {
    let about = |what| LogGet { space: HERS, what };
    let key_epoch = Epoch::new(1).unwrap();
    [
        records_from(RecordsOf::Named { log: CHAT }, 1),
        records_from(RecordsOf::Comments { log: CHAT }, 1),
        records_from(RecordsOf::Orders, 1),
        about(LogWanted::Ends),
        about(LogWanted::SignedEnds { key_epoch }),
        about(LogWanted::GuestsOfKey { key_epoch }),
    ]
}

/// This server has read a conversation with three messages.
fn has_read(bed: &Bed, state: AccountState) {
    let row = Fixture::new().account_row(ALICE, AccountKind::Team);
    let mut rows = vec![Change::PutAccount(AccountRow { state, ..row })];
    let mut puts = |fact| {
        rows.push(Change::PutSyncRow(SyncRow {
            account: ALICE,
            fact,
        }));
    };
    for logged in conversation(NAMED, 3) {
        let time = LeaderTime::from_secs(logged.at.as_secs());
        let end = LogEndRow {
            log: NAMED,
            end: logged.place(),
            time,
            packed: None,
            gone: None,
        };
        let record = RecordRow {
            log: NAMED,
            place: logged.place(),
            time,
            record: bytes_of(&logged.record).unwrap(),
        };
        puts(SyncFact::Record(HERS, record));
        puts(SyncFact::LogEnd(HERS, end));
    }
    bed.desk.around().registry.seed(&rows);
}

#[tokio::test]
async fn a_device_reads_a_log_on_from_where_it_stopped() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    has_read(&bed, AccountState::Writable);
    let ask = records_from(RecordsOf::Named { log: CHAT }, 2);
    let got = bed.ask(&laptop, ask, b"").await;
    let page = got.done::<LogGetAnswer>().page;
    assert_eq!(page, LogPage::Records { rest: Rest::End });
    let records = Records::decode(&got.body).unwrap().records.into_vec();
    let numbers: Vec<u64> = records.iter().map(|record| record.number.get()).collect();
    assert_eq!(numbers, [2, 3]);
    let second = sent(&message(NAMED, b"message 2"));
    assert_eq!(records[0].record, second);
}

/// A device that makes a new key signs this table. RED when a log is missing in it, or when it is of another moment or another space.
#[tokio::test]
async fn the_ends_of_all_logs_come_with_a_signature() {
    use azlin_wire::body::Body as _;
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    has_read(&bed, AccountState::Writable);
    let what = LogWanted::Ends;
    let got = bed.ask(&laptop, LogGet { space: HERS, what }, b"").await;
    assert_eq!(got.done::<LogGetAnswer>().page, LogPage::Ends);
    let table = azlin_chain::Signed::<SignedEnds>::decode(&got.body).unwrap();
    let last = conversation(NAMED, 3).pop().unwrap().place();
    let right = SignedEnds {
        account: ALICE,
        space: HERS,
        at: LeaderTime::from_secs(NOW),
        ends: vec![LogRecordEnd {
            log: CHAT,
            end: last,
        }],
    };
    assert_eq!(*table.told(), right);
}

/// The entry of a key names the hashes of its tables, so each one comes back byte for byte. RED when a key gives the table of another one, or when "there is none"
/// is said about the wrong one of the two.
#[tokio::test]
async fn the_tables_of_a_key_come_back_as_they_were_sent() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    has_read(&bed, AccountState::Writable);
    let key = |number| Epoch::new(number).unwrap();
    let row = |number, ends: Option<&[u8]>, guests: Option<&[u8]>| {
        let row = EndsRow {
            key_epoch: key(number),
            ends: ends.map(<[u8]>::to_vec),
            guests: guests.map(<[u8]>::to_vec),
        };
        Change::PutSyncRow(SyncRow {
            account: ALICE,
            fact: SyncFact::Ends(HERS, row),
        })
    };
    let rows = [
        row(2, Some(b"ends of key 2"), Some(b"guests of key 2")),
        row(3, Some(b"ends of key 3"), None),
        row(4, None, Some(b"guests of key 4")),
    ];
    bed.desk.around().registry.seed(&rows);
    let none = (LogPage::NoEnds, LogPage::NoGuests);
    let both = (LogPage::Ends, LogPage::Guests);
    let keys: [(u32, _, &[u8], &[u8]); 4] = [
        (1, none, b"", b""),
        (2, both, b"ends of key 2", b"guests of key 2"),
        (3, (both.0, none.1), b"ends of key 3", b""),
        (4, (none.0, both.1), b"", b"guests of key 4"),
    ];
    for (number, (ends, guests), bytes_of_ends, bytes_of_guests) in keys {
        let key_epoch = key(number);
        let asked = [
            (LogWanted::SignedEnds { key_epoch }, ends, bytes_of_ends),
            (
                LogWanted::GuestsOfKey { key_epoch },
                guests,
                bytes_of_guests,
            ),
        ];
        for (what, page, body) in asked {
            let got = bed.ask(&laptop, LogGet { space: HERS, what }, b"").await;
            assert_eq!(got.done::<LogGetAnswer>().page, page, "key {number}");
            assert_eq!(got.body, body, "key {number}");
        }
    }
}

/// Her credential is good for another hour. RED when somebody who was taken out a second ago still reads one message, or how far a log goes.
#[tokio::test]
async fn whoever_was_taken_out_reads_no_log() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    has_read(&bed, AccountState::Writable);
    for ask in questions() {
        let what = format!("{ask:?}");
        let got = bed.ask(&laptop, ask, b"").await;
        assert_eq!(got.status(), Status::Ok, "{what}");
    }
    let member = laptop.session().unwrap().known.who.member;
    for may in [May::Never, May::Smaller, May::Ended] {
        bed.desk.around().rights.insert(member, may.clone());
        for ask in questions() {
            let what = format!("{may:?}, {ask:?}");
            let got = bed.ask(&laptop, ask, b"").await;
            assert_ne!(got.status(), Status::Ok, "{what}");
            assert!(got.body.is_empty(), "{what}");
        }
    }
}

/// An account that is locked gives out nothing, and a server that cannot read its rows does not say that nobody has written.
#[tokio::test]
async fn a_locked_account_and_rows_that_cannot_be_read_show_no_log() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let named = records_from(RecordsOf::Named { log: CHAT }, 1);
    has_read(&bed, AccountState::Locked);
    let got = bed.ask(&laptop, named, b"").await;
    assert_eq!(got.status(), Status::Forbidden);
    assert!(got.body.is_empty());

    has_read(&bed, AccountState::Writable);
    bed.desk.around().fault = Some(Fault::NoRows);
    for ask in questions() {
        let what = format!("{ask:?}");
        let got = bed.ask(&laptop, ask, b"").await;
        assert_eq!(got.status(), Status::RetryAfter, "{what}");
    }
}

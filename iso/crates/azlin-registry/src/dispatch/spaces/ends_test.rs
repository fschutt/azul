//! A new key names where each log of the space ended.

use azlin_chain::{LogRecordEnd, Position};
use azlin_guest_proof::testkit::Servers;
use azlin_regbase::{KeyEpoch, Place, RecordNumber};
use azlin_seams::Hash48;
use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, HistoryMode, RekeyReason, TableName};
use azlin_sync_node::{BeforeRecord, RecordText, SignedRecord, What};
use azlin_teamlog::{Op, Which, Wipe};

use super::super::bed::*;
use super::super::{Added, Sent};
use super::*;
use crate::dispatch::sync::records::bytes_of;
use crate::sync_rows::{LogEndRow, RecordRow, SyncRow};

/// Two conversations.
const CHAT: LogName = LogName::from_bytes([0xc1; 16]);
const PLANS: LogName = LogName::from_bytes([0xc2; 16]);

fn place(number: u64) -> RecordPlace {
    let mut running = [0; 48];
    running[..8].copy_from_slice(&number.to_be_bytes());
    RecordPlace {
        number: RecordNumber::new(number).expect("a number from 1 on"),
        running: Hash48::from_bytes(running),
    }
}

/// The row of the key with which these servers sign.
fn key_row(servers: &Servers, state: KeyState) -> Change {
    Change::PutKeyEpoch(KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        public: servers.key().clone(),
        cert: None,
        not_before: at(0),
        not_after: at(u64::from(u32::MAX)),
        state,
        failure: None,
        sealed: Vec::new(),
    })
}

/// Alice, Bob and Carol write in the space.
fn three_writers() -> Bed {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.commits(&[key_row(&Servers::default(), KeyState::Active)]);
    for n in [BOB, CAROL] {
        bed.lets_in(person(n), GrantRole::Editor);
    }
    bed
}

/// The laptop of `n` writes the record with this number into a conversation.
fn writes(bed: &mut Bed, n: u8, log: LogName, number: u64) {
    let log = WhichLog::Named { log };
    let list = bed.list();
    let head = list.chain_head().expect("a first entry");
    let text = RecordText {
        space: SPACE,
        log,
        author: RecordAuthor::Device(DeviceAuthor {
            home: Home::Here,
            member: member(n),
            device: device(n),
            signer: keys(n).signer().id(),
            position: Position {
                space_chain: Place {
                    seq: head.seq,
                    hash: head.hash,
                    restores: list.chain().epoch(),
                },
                team_log: bed.team_place(),
            },
            key_epoch: list.key_epoch().expect("a first key"),
        }),
        before: BeforeRecord::First,
        what: What::Message {
            sealed: vec![n; 40],
        },
    };
    let record = SignedRecord::new(text, vec![1; 8], Vec::new()).expect("a record");
    let (place, time) = (place(number), at(bed.now));
    let put = |fact| {
        let account = account();
        Change::PutSyncRow(SyncRow { account, fact })
    };
    bed.commits(&[
        put(SyncFact::Record(
            SPACE,
            RecordRow {
                log,
                place,
                time,
                record: bytes_of(&record).expect("a short record"),
            },
        )),
        put(SyncFact::LogEnd(
            SPACE,
            LogEndRow {
                log,
                end: place,
                time,
                packed: None,
                gone: None,
            },
        )),
    ]);
}

/// The table as the group signs it.
fn table(bed: &Bed, space: SpaceId, ends: &[(LogName, u64)]) -> Signed<SignedEnds> {
    let row = |(log, number): &(LogName, u64)| LogRecordEnd {
        log: *log,
        end: place(*number),
    };
    Servers::default().sign(SignedEnds {
        account: account(),
        space,
        at: at(bed.now),
        ends: ends.iter().map(row).collect(),
    })
}

fn bytes(table: &Signed<SignedEnds>) -> Vec<u8> {
    Body::write(table).expect("a short table")
}

/// Alice makes key `number`. `named` is the table that her entry names, and `beside` the one that travels with it.
fn makes_a_key(
    bed: &mut Bed,
    number: u32,
    named: Option<&Signed<SignedEnds>>,
    beside: Option<&Signed<SignedEnds>>,
) -> Result<Added, Refused> {
    let op = SpaceOp::Rekey {
        epoch: epoch(number),
        key_id: id_of_key(number),
        reason: RekeyReason::Manual,
        after: UpTo::Nothing,
        ends: named.map(|table| TableName::of(&bytes(table))),
        guests: None,
    };
    let mut sent = sent(&op, bed.entry(ALICE, op.clone()), bed.keys_of(number));
    sent.change.ends = beside.map_or(Setting::Unset, |table| Setting::Is(table.clone()));
    bed.gives(&sent)
}

fn wrong(logs: &[LogName]) -> Result<Added, Refused> {
    let logs = List::new(logs.to_vec()).expect("a few logs");
    Err(Refused::Ends(LogNames { logs }))
}

/// Carol writes record 2 while Alice's laptop makes the key without her. Its table ends the conversation with record 1, and by it her message would
/// count for nobody.
#[test]
fn a_new_key_names_the_last_record_of_whoever_left() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    writes(&mut bed, CAROL, CHAT, 2);
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert_eq!(said, wrong(&[CHAT]));
    assert_eq!(bed.list().key_epoch(), Some(epoch(1)));

    let new = table(&bed, SPACE, &[(CHAT, 2)]);
    let said = makes_a_key(&mut bed, 2, Some(&new), Some(&new));
    assert!(said.is_ok(), "{said:?}");
    // Everybody who reads the conversation later gets the table as it came: its hash stands in the entry.
    let kept = read::kept_ends(&bed.reg, &account(), &SPACE, epoch(2));
    assert_eq!(kept, Ok(Some(bytes(&new))));
}

/// Bob stays. What he writes while the key is made counts by his own right, so it does not hold the key up.
#[test]
fn whoever_stays_does_not_hold_up_a_new_key() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    writes(&mut bed, BOB, CHAT, 2);
    writes(&mut bed, BOB, PLANS, 1);
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert!(said.is_ok(), "{said:?}");
}

/// Somebody signs a table from weeks ago again. The group does not read the whole conversation because of it: it asks for a new one.
#[test]
fn a_table_that_is_far_behind_is_a_wrong_one() {
    let mut bed = three_writers();
    let far = 2 + u64::try_from(read::BEHIND_MOST).expect("a small number");
    for number in 1..=far {
        writes(&mut bed, BOB, CHAT, number);
    }
    bed.does(ALICE, revoke(person(CAROL)), Vec::new());
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert_eq!(said, wrong(&[CHAT]));
    let newer = table(&bed, SPACE, &[(CHAT, 2)]);
    let said = makes_a_key(&mut bed, 2, Some(&newer), Some(&newer));
    assert!(said.is_ok(), "{said:?}");
}

/// Bob's laptop was stolen and is out. The thief wrote with it a second ago. Bob himself stays.
#[test]
fn a_record_of_a_device_that_is_out_does_not_slip_behind_the_table() {
    let mut bed = three_writers();
    writes(&mut bed, ALICE, CHAT, 1);
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    writes(&mut bed, BOB, CHAT, 2);
    let out = Op::DeviceRemove {
        which: Which::One {
            device: device(BOB),
        },
        wipe: Wipe::Keep,
    };
    bed.team_adds(ALICE, &[], out);
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert_eq!(said, wrong(&[CHAT]));
}

/// An entry without a table says "nobody has written since the last key", and the last table still counts then.
#[test]
fn a_key_without_a_table_comes_only_when_nobody_wrote() {
    let mut bed = three_writers();
    let said = makes_a_key(&mut bed, 2, None, None);
    assert!(said.is_ok(), "there is no conversation yet: {said:?}");
    writes(&mut bed, BOB, CHAT, 1);
    assert_eq!(makes_a_key(&mut bed, 3, None, None), wrong(&[CHAT]));
    let first = table(&bed, SPACE, &[(CHAT, 1)]);
    let said = makes_a_key(&mut bed, 3, Some(&first), Some(&first));
    assert!(said.is_ok(), "{said:?}");
    let said = makes_a_key(&mut bed, 4, None, None);
    assert!(said.is_ok(), "nobody wrote since key 3: {said:?}");
    writes(&mut bed, BOB, CHAT, 2);
    writes(&mut bed, BOB, PLANS, 1);
    assert_eq!(makes_a_key(&mut bed, 5, None, None), wrong(&[CHAT, PLANS]));
}

/// The entry stands for ever, and every device asks for the table that it names. So it does not come without it, and not with another one.
#[test]
fn the_table_beside_a_key_is_the_one_that_its_entry_names() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let right = table(&bed, SPACE, &[(CHAT, 1)]);
    let mut later = right.told().clone();
    later.at = at(bed.now - 60);
    let other = Servers::default().sign(later);
    let no_entry = || Err(Refused::List(ListSays::NoEntry));
    for (named, beside, what) in [
        (Some(&right), None, "it did not come"),
        (None, Some(&right), "the entry names none"),
        (Some(&right), Some(&other), "another one came"),
    ] {
        assert_eq!(
            makes_a_key(&mut bed, 2, named, beside),
            no_entry(),
            "{what}"
        );
    }
    // The hash is right in these, and the table is not one of this space.
    let elsewhere = table(&bed, OTHER_SPACE, &[(CHAT, 1)]);
    let said = makes_a_key(&mut bed, 2, Some(&elsewhere), Some(&elsewhere));
    assert_eq!(said, no_entry());
    let invented = table(&bed, SPACE, &[(CHAT, 1), (PLANS, 5)]);
    let said = makes_a_key(&mut bed, 2, Some(&invented), Some(&invented));
    assert_eq!(said, wrong(&[PLANS]), "nobody has ever written there");
}

/// Each of these tables is right in every row. A thief has the laptop of a manager and would like to have an entry that no device can check.
#[test]
fn a_table_that_the_group_has_not_signed_does_not_come_in() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let right = table(&bed, SPACE, &[(CHAT, 1)]);
    let mut earlier = right.told().clone();
    earlier.at = at(bed.now - 60);
    let set = right.signatures().to_vec();
    let moved = Signed::new(earlier, right.signer(), set).expect("a table in order");
    let bare = Signed::new(right.told().clone(), right.signer(), Vec::new());
    let bare = bare.expect("a table in order");
    for (table, what) in [(&moved, "another time"), (&bare, "no signature")] {
        let said = makes_a_key(&mut bed, 2, Some(table), Some(table));
        assert_eq!(said, Err(Refused::List(ListSays::NoEntry)), "{what}");
    }
    let by_nobody = Servers::new(9).sign(right.told().clone());
    let said = makes_a_key(&mut bed, 2, Some(&by_nobody), Some(&by_nobody));
    assert_eq!(said, wrong(&[CHAT]), "nobody knows this key");

    // Somebody else has the key of the group by now, and it was taken back.
    bed.commits(&[key_row(&Servers::default(), KeyState::Revoked)]);
    let said = makes_a_key(&mut bed, 2, Some(&right), Some(&right));
    assert_eq!(said, wrong(&[CHAT]));
    // The month is over, and the key before counts for what it has signed.
    bed.commits(&[key_row(&Servers::default(), KeyState::Previous)]);
    let said = makes_a_key(&mut bed, 2, Some(&right), Some(&right));
    assert!(said.is_ok(), "{said:?}");
}

/// Nobody has written since, so the table is right in every row. It counts for ten minutes all the same, because whoever reads the entry later cannot see
/// why it is so old.
#[test]
fn a_table_of_eleven_minutes_ago_is_asked_for_again() {
    let mut bed = three_writers();
    let nothing = table(&bed, SPACE, &[]);
    bed.now += 11 * 60;
    let said = makes_a_key(&mut bed, 2, Some(&nothing), Some(&nothing));
    assert!(matches!(said, Err(Refused::ReadOn(_))), "{said:?}");

    writes(&mut bed, BOB, CHAT, 1);
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    bed.now += 11 * 60;
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert_eq!(said, wrong(&[CHAT]));
    let new = table(&bed, SPACE, &[(CHAT, 1)]);
    bed.now += 10 * 60;
    let said = makes_a_key(&mut bed, 2, Some(&new), Some(&new));
    assert!(said.is_ok(), "{said:?}");
}

/// The clock of the server that signs the table can run a few seconds ahead of the one that takes the entry. A table of an hour later is another matter: the
/// servers do not know the time, or a device has written it.
#[test]
fn a_server_whose_clock_runs_a_little_ahead_signs_a_good_table() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let from_later = |bed: &mut Bed, seconds: u64| {
        bed.now += seconds;
        let table = table(bed, SPACE, &[(CHAT, 1)]);
        bed.now -= seconds;
        table
    };
    let much = from_later(&mut bed, 3_600);
    let said = makes_a_key(&mut bed, 2, Some(&much), Some(&much));
    assert_eq!(said, Err(Refused::TimeNotAgreed(TimeNotAgreed)));
    let little = from_later(&mut bed, 3);
    let said = makes_a_key(&mut bed, 2, Some(&little), Some(&little));
    assert!(said.is_ok(), "{said:?}");
}

/// The table counts always. A manager can name the end of a conversation that began in the second in which the table was made, and no other one.
#[test]
fn an_end_is_added_only_where_the_table_has_none() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let old = table(&bed, SPACE, &[(CHAT, 1)]);
    writes(&mut bed, BOB, CHAT, 2);
    writes(&mut bed, BOB, PLANS, 1);
    let said = makes_a_key(&mut bed, 2, Some(&old), Some(&old));
    assert!(said.is_ok(), "{said:?}");
    let add = |log, end| SpaceOp::LogEndAdd {
        epoch: epoch(2),
        log,
        end,
    };
    let other_hash = RecordPlace {
        running: Hash48::from_bytes([9; 48]),
        ..place(1)
    };
    for (op, what) in [
        (add(CHAT, place(2)), "the table has it"),
        (add(PLANS, place(2)), "there is no record 2"),
        (add(PLANS, other_hash), "it is another record"),
        (
            add(LogName::from_bytes([0xc3; 16]), place(1)),
            "no such log",
        ),
    ] {
        let said = bed.is_refused(ALICE, op, Vec::new());
        assert_eq!(said, Refused::List(ListSays::NoEntry), "{what}");
    }
    bed.does(ALICE, add(PLANS, place(1)), Vec::new());
}

/// A server that cannot read a table says so. "There is none" would let a key come without it.
#[test]
fn a_table_that_cannot_be_read_is_no_missing_one() {
    let mut bed = three_writers();
    writes(&mut bed, BOB, CHAT, 1);
    let row = EndsRow {
        key_epoch: epoch(1),
        ends: Some(vec![1, 2, 3]),
        guests: None,
    };
    let broken = read::keep_tables(account(), SPACE, row);
    bed.commits(&[broken.expect("a row with a table")]);
    let said = gone_on(&bed.reg, &bed.list(), epoch(2));
    assert!(matches!(said, Err(StoreError::Corrupt(_))), "{said:?}");
}

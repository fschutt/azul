//! The bytes of an entry of a member list (planning/architecture.md section 5.9, section 2.5): one entry with
//! each of the ten orders, written down by hand, and what a reader does with everything else.
//!
//! The bytes here were put together from RFC 8949 and the numbers in `codec.rs`, and not with the writer. So a
//! writer that swaps two fields is noticed, also when the reader swaps them back.

mod common;

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use azlin_regbase::{LogName, RecordNumber, SealPublic, SignerPublic};
use azlin_seams::sim::Rng;
use azlin_seams::{Hash32, RestoreEpoch};
use azlin_space_log::{EntryNumber, LogPoint};
use azlin_spaces::{
    read_entry, write_entry, EntryFault, EntryText, FileRequest, GrantRole, GrantTo, Grantee,
    HistoryDays, HistoryMode, Keep, LockDays, LockRule, Payer, Place, RecordPlace, RekeyReason,
    SpaceKind, SpaceOp, SpaceOpName, TableName, UpTo, ENTRY_LIMITS,
};
use azul_crypto::registry::SUITE_STRONG_1024;
use common::*;

/// Bytes in hexadecimal; spaces are for the eye.
fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).expect("a hexadecimal digit"))
        .collect();
    digits
        .chunks(2)
        .map(|pair| (pair[0] * 16 + pair[1]) as u8)
        .collect()
}

/// The same byte `n` times, in hexadecimal.
fn times(n: usize, byte: u8) -> String {
    format!("{byte:02x}").repeat(n)
}

/// An id of 16 bytes: the head `50` and the bytes.
fn id(byte: u8) -> String {
    format!("50 {}", times(16, byte))
}

/// A hash or a key id of 32 bytes.
fn b32(byte: u8) -> String {
    format!("5820 {}", times(32, byte))
}

/// A hash of 48 bytes.
fn b48(byte: u8) -> String {
    format!("5830 {}", times(48, byte))
}

/// An entry: number 3 of the space 1, after the entry with the hash 09.., after one restore, signed by the
/// device 1, whose person had read the team log up to entry 57. `a7` is a map with seven pairs.
fn entry_with(order: &str) -> Vec<u8> {
    hex(&format!(
        "a7 01 {} 02 03 03 {} 04 01 05 {} 06 a3 01 1839 02 {} 03 01 07 {order}",
        id(1),
        b48(9),
        id(1),
        b48(7),
    ))
}

fn text_with(op: SpaceOp) -> EntryText {
    EntryText {
        space: space(1),
        seq: seq(3),
        prev: hash_of_fill(9),
        epoch: RestoreEpoch::new(1),
        signer: device(1),
        team: Place {
            seq: seq(57),
            hash: hash_of_fill(7),
            restores: RestoreEpoch::new(1),
        },
        op,
    }
}

/// The orders with their bytes. Each kind of order is there, and each way that a part of it can be.
fn orders() -> Vec<(SpaceOp, String)> {
    let table = TableName {
        hash: hash_of_fill(0x0A),
        length: bytes(4_096),
    };
    let seal = SealPublic::new(SUITE_STRONG_1024, vec![5; 1_665]).expect("the length of the suite");
    let writer =
        SignerPublic::new(SUITE_STRONG_1024, &[6; 2_624]).expect("the length of the suite");
    let inbox = |writer, expires| FileRequest {
        request: request(1),
        key: seal.clone(),
        writer,
        expires,
        most_files: NonZeroU32::new(100).expect("not 0"),
        most_bytes: FileRequest::START_SIZE,
    };
    let days = |n| LockDays::new(n).expect("a number of days");
    let lock = |rule| SpaceOp::Keep(Keep::NewObjects { rule });
    let grant = |to, role, cap_bytes, payer| SpaceOp::Grant {
        to,
        role,
        cap_bytes,
        payer,
    };
    vec![
        // [1, shared, full, the member 5, the key id]
        (
            create_op(SpaceKind::Shared, HistoryMode::Full, 5, 1),
            format!("85 01 02 01 {} {}", id(5), b32(0x41)),
        ),
        (
            create_op(SpaceKind::SystemAudit, HistoryMode::Forward, 5, 1),
            format!("85 01 07 02 {} {}", id(5), b32(0x41)),
        ),
        // [2, to whom, the role, the cap, who pays]
        (
            grant(
                GrantTo::Member(member(5)),
                GrantRole::Editor,
                None,
                Payer::Owner,
            ),
            format!("85 02 82 01 {} 81 02 81 01 01", id(5)),
        ),
        (
            grant(
                GrantTo::ClearingApp(member(5)),
                GrantRole::Manager,
                None,
                Payer::Owner,
            ),
            format!("85 02 82 02 {} 81 01 81 01 01", id(5)),
        ),
        (
            grant(
                GrantTo::Guest {
                    account: azlin_seams::AccountId::from_bytes([2; 16]),
                    member: member(6),
                    first_entry: hash_of_fill(0x0B),
                    log: Place {
                        seq: seq(5),
                        hash: hash_of_fill(0x0C),
                        restores: RestoreEpoch::ZERO,
                    },
                },
                GrantRole::Viewer,
                Some(bytes(500)),
                Payer::Grantee,
            ),
            format!(
                "85 02 85 03 {} {} {} a3 01 05 02 {} 03 00 81 03 82 02 1901f4 02",
                id(2),
                id(6),
                b48(0x0B),
                b48(0x0C),
            ),
        ),
        (
            grant(
                GrantTo::Group(group(4)),
                GrantRole::Viewer,
                None,
                Payer::Owner,
            ),
            format!("85 02 82 04 {} 81 03 81 01 01", id(4)),
        ),
        (
            grant(
                GrantTo::Capability(Hash32::from_bytes([8; 32])),
                GrantRole::Uploader {
                    request: request(1),
                },
                None,
                Payer::Owner,
            ),
            format!("85 02 82 05 {} 82 04 {} 81 01 01", b32(8), id(0x71)),
        ),
        // [3, whose grant]
        (revoke_op(m(5)), format!("82 03 82 01 {}", id(5))),
        (
            revoke_op(Grantee::External {
                account: azlin_seams::AccountId::from_bytes([2; 16]),
                member: member(6),
            }),
            format!("82 03 83 02 {} {}", id(2), id(6)),
        ),
        (revoke_op(g(4)), format!("82 03 82 03 {}", id(4))),
        (
            revoke_op(Grantee::Capability(Hash32::from_bytes([8; 32]))),
            format!("82 03 82 04 {}", b32(8)),
        ),
        // [4, the number of the key, its id, why, the entry of the log, the ends, the guests]
        (
            SpaceOp::Rekey {
                epoch: epoch(2),
                key_id: key(2),
                reason: RekeyReason::Removal,
                after: UpTo::Entry(LogPoint {
                    number: EntryNumber::new(100).expect("not 0"),
                    hash: hash_of_fill(1),
                }),
                ends: Some(table),
                guests: None,
            },
            format!(
                "87 04 02 {} 03 83 02 1864 {} 82 02 a2 01 {} 02 191000 81 01",
                b32(0x42),
                b48(1),
                b48(0x0A),
            ),
        ),
        (
            SpaceOp::Rekey {
                epoch: epoch(2),
                key_id: key(2),
                reason: RekeyReason::Joiner,
                after: UpTo::Nothing,
                ends: None,
                guests: Some(table),
            },
            format!(
                "87 04 02 {} 02 81 01 81 01 82 02 a2 01 {} 02 191000",
                b32(0x42),
                b48(0x0A),
            ),
        ),
        // [5, forward]
        (history_op(HistoryMode::Forward), "82 05 02".to_string()),
        // [6, [1, 30 days]] and [6, [2, the lock]]
        (
            SpaceOp::Keep(Keep::History {
                days: HistoryDays::new(30).expect("a number of days"),
            }),
            "82 06 82 01 181e".to_string(),
        ),
        (lock(LockRule::None), "82 06 82 02 81 01".to_string()),
        (
            lock(LockRule::Governance { days: days(30) }),
            "82 06 82 02 82 02 181e".to_string(),
        ),
        (
            lock(LockRule::Compliance { days: days(3_650) }),
            "82 06 82 02 82 03 190e42".to_string(),
        ),
        // [7, the request]: 1,667 bytes of the key, 100 files, 1 GiB
        (
            SpaceOp::RequestSet(inbox(None, None)),
            format!(
                "82 07 a6 01 {} 02 590683 0003 {} 03 81 01 04 81 01 05 1864 06 1a40000000",
                id(0x71),
                times(1_665, 5),
            ),
        ),
        (
            SpaceOp::RequestSet(inbox(Some(writer), Some(at(0x6900_0000)))),
            format!(
                "82 07 a6 01 {} 02 590683 0003 {} 03 82 02 590a42 0003 {} 04 82 02 1a69000000 \
                 05 1864 06 1a40000000",
                id(0x71),
                times(1_665, 5),
                times(2_624, 6),
            ),
        ),
        // [8, the request]
        (
            SpaceOp::RequestEnd {
                request: request(1),
            },
            format!("82 08 {}", id(0x71)),
        ),
        // [9, the number of the key, the log, {1: the record, 2: the hash over all until there}]
        (
            SpaceOp::LogEndAdd {
                epoch: epoch(2),
                log: LogName::from_bytes([0x33; 16]),
                end: RecordPlace {
                    number: RecordNumber::new(12).expect("not 0"),
                    running: hash_of_fill(0x0D),
                },
            },
            format!("84 09 02 {} a2 01 0c 02 {}", id(0x33), b48(0x0D)),
        ),
        // [10, the entry]
        (
            SpaceOp::Stop {
                entry: Place {
                    seq: seq(2),
                    hash: hash_of_fill(0x0E),
                    restores: RestoreEpoch::new(1),
                },
            },
            format!("82 0a a3 01 02 02 {} 03 01", b48(0x0E)),
        ),
    ]
}

/// Why these bytes are no entry.
fn fault(order: &str) -> EntryFault {
    match read_entry(&entry_with(order)) {
        Err(why) => why,
        Ok(text) => panic!("{order} was read as {:?}", text.op),
    }
}

#[test]
fn an_entry_with_each_order_has_the_bytes_that_were_written_down() {
    let mut seen = Vec::new();
    for (op, order) in orders() {
        let (name, bytes, text) = (op.name(), entry_with(&order), text_with(op));
        assert_eq!(write_entry(&text), Ok(bytes.clone()), "{name}");
        assert_eq!(read_entry(&bytes), Ok(text), "{name}");
        seen.push(name);
    }
    for name in SpaceOpName::ALL {
        assert!(seen.contains(name), "{name} has no bytes here");
    }
}

/// An entry with something that the reader does not know says more than what the person would be shown. One
/// with something missing says less.
#[test]
fn an_entry_with_a_field_more_or_less_is_refused() {
    let whole = entry_with("82 05 02");
    assert!(read_entry(&whole).is_ok());
    // The map says eight pairs, and there is an eighth one: `08: 0`.
    let mut more = whole.clone();
    more[0] = 0xA8;
    more.extend([0x08, 0x00]);
    assert!(matches!(read_entry(&more), Err(EntryFault::NoEntry(_))));
    // Six pairs, without the order.
    let mut less = whole.clone();
    less[0] = 0xA6;
    less.truncate(whole.len() - 4);
    assert!(matches!(read_entry(&less), Err(EntryFault::NoEntry(_))));
    // A part more and a part less in an order, an order that nobody knows, and a number of an order without
    // its parts.
    for order in ["83 05 02 00", "81 05", "82 0b 02", "05", "80"] {
        assert!(matches!(fault(order), EntryFault::NoEntry(_)), "{order}");
    }
    // Bytes after the entry, and an entry that stops too early.
    let mut longer = whole.clone();
    longer.push(0);
    assert!(read_entry(&longer).is_err());
    for end in 0..whole.len() {
        assert!(read_entry(&whole[..end]).is_err(), "the first {end} bytes");
    }
}

/// Two forms of one entry would have two hashes, and a signature that holds for one of them only.
#[test]
fn a_second_form_of_the_same_entry_is_refused() {
    // The number 2 in two bytes, and a list without its length.
    for order in ["82 05 1802", "9f 05 02 ff"] {
        assert!(
            matches!(fault(order), EntryFault::NotInTheCodec(_)),
            "{order}"
        );
    }
}

#[test]
fn a_value_outside_of_its_limits_is_refused() {
    let zeros = b48(0);
    let rekey = |epoch: &str, after: &str, ends: &str| {
        format!("87 04 {epoch} {} 03 {after} {ends} 81 01", b32(0x42))
    };
    assert!(read_entry(&entry_with(&rekey("02", "81 01", "81 01"))).is_ok());
    let request = |files: &str, bytes: &str, key: usize| {
        format!(
            "82 07 a6 01 {} 02 59{key:04x} 0003 {} 03 81 01 04 81 01 05 {files} 06 {bytes}",
            id(0x71),
            times(key - 2, 5),
        )
    };
    assert!(read_entry(&entry_with(&request("01", "01", 1_667))).is_ok());
    for order in [
        // 13 days of history and 3,651, a lock of no day.
        "82 06 82 01 0d".to_string(),
        "82 06 82 01 190e43".to_string(),
        "82 06 82 02 82 02 00".to_string(),
        "82 06 82 02 82 03 190e43".to_string(),
        // No files, no bytes, and a key with a byte less.
        request("00", "01", 1_667),
        request("01", "00", 1_667),
        request("01", "01", 1_666),
        // The key 0, the entry 0, a table without a byte, and hashes that name nothing.
        rekey("00", "81 01", "81 01"),
        rekey("02", &format!("83 02 00 {}", b48(1)), "81 01"),
        rekey("02", "81 01", &format!("82 02 a2 01 {} 02 00", b48(1))),
        rekey("02", "81 01", &format!("82 02 a2 01 {zeros} 02 01")),
        rekey("02", &format!("83 02 01 {zeros}"), "81 01"),
        format!("82 0a a3 01 02 02 {zeros} 03 01"),
        format!("84 09 02 {} a2 01 00 02 {}", id(0x33), b48(1)),
        // An id with 15 bytes.
        format!("82 08 4f {}", times(15, 0x71)),
    ] {
        assert!(matches!(fault(&order), EntryFault::NoEntry(_)), "{order}");
    }
}

#[test]
fn bytes_that_are_longer_than_an_entry_are_not_even_read() {
    let most = ENTRY_LIMITS.max_input as usize;
    assert_eq!(read_entry(&vec![0; most + 1]), Err(EntryFault::TooLong));
    assert!(matches!(
        read_entry(&vec![0; most]),
        Err(EntryFault::NotInTheCodec(_))
    ));
}

/// Random bytes, and right entries with a few bytes changed. The reader never panics, and whatever it takes it
/// writes back byte for byte. For the long run set `ENTRY_CODEC_SECONDS=60`.
#[test]
fn whatever_the_reader_takes_has_one_form() {
    let right: Vec<Vec<u8>> = orders()
        .iter()
        .map(|(_, order)| entry_with(order))
        .collect();
    let seconds = std::env::var("ENTRY_CODEC_SECONDS").map(|text| text.parse::<u64>());
    let seconds = match seconds {
        Ok(seconds) => seconds.expect("a number of seconds"),
        Err(_not_set) => 2,
    };
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut rng = Rng::new(17);
    let (mut taken, mut refused) = (0u64, 0u64);
    while Instant::now() < end {
        for _ in 0..200 {
            let bytes = if rng.chance(1, 8) {
                let length = rng.below(300).unwrap_or(0) as usize;
                rng.bytes(length)
            } else {
                let mut bytes = rng.pick(&right).expect("there are orders").clone();
                for _ in 0..=rng.below(3).unwrap_or(0) {
                    let place = rng.below(bytes.len() as u64).unwrap_or(0) as usize;
                    bytes[place] = rng.next_u64() as u8;
                }
                bytes
            };
            match read_entry(&bytes) {
                Ok(text) => {
                    taken += 1;
                    assert_eq!(write_entry(&text), Ok(bytes));
                }
                Err(_why) => refused += 1,
            }
        }
    }
    // Most changed bytes lie in a hash or in a key, so both happen all the time.
    assert!(
        taken > 100 && refused > 100,
        "{taken} taken, {refused} refused"
    );
}

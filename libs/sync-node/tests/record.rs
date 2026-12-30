//! The bytes of a record of a log. The expected ones are written here by hand from the description of the format:
//! a map has the numbers of its fields from 1 on, a choice is a list with the number of the case first. So a
//! change of the code cannot change what an old signature stands for without a red test.
//!
//! Implements planning/architecture.md section 5.13 (every record carries its author and a signature) and
//! section 2.5 (limits, and one domain string for each signed structure).

mod common;

use azlin_chain::Home;
use azlin_content::{PackId, PackName};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    new_key_suite, Named, NotRead, ObjectName, PasskeyDocument, PasskeyId, PasskeyProof,
    PasskeySignature, RecordPlace, SignerId, SignerPublic,
};
use azlin_seams::{hash48, Epoch, Hash48, MemberId};
use azlin_sync_node::{
    running, BeforeRecord, DeviceAuthor, HoldOn, LockKind, LogId, NoRecord, Order, RecordAuthor,
    RecordText, SignedRecord, TidyUp, What, WhichLog, HOLD_WHY_MOST, LOG_RECORD_V2,
    ORDER_NAMES_MOST, RECORD_MAX, RECORD_SIGNATURES_MAX,
};
use common::*;

/// `count` times the byte `fill`, as hex digits.
fn hex_of(fill: u8, count: usize) -> String {
    format!("{fill:02x}").repeat(count)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn orders() -> LogId {
    LogId {
        space: space(1),
        log: WhichLog::Orders,
    }
}

fn record_place(number: u64, fill: u8) -> RecordPlace {
    RecordPlace {
        number: seq(number),
        running: hash_of_fill(fill),
    }
}

fn pack(n: u8) -> Named {
    Named {
        name: ObjectName::Pack {
            id: PackId::from_bytes([n; 16]),
        },
        hash: PackName::from_bytes([n; 32]),
    }
}

fn of_order(order: Order) -> RecordText {
    text(orders(), 1, BeforeRecord::First, What::Order(order))
}

/// Both ways: these are the bytes of the text, and the text is what stands in them.
fn is(text: &RecordText, expected: &str) {
    let bytes = text.to_bytes().expect("a text that is allowed");
    assert_eq!(hex(&bytes), expected);
    assert_eq!(RecordText::read(&bytes).as_ref(), Ok(text));
}

/// The part before the author: the space with sixteen bytes 01, and the log.
fn head_of(log: &str) -> String {
    format!("a5 01 50{} 02 {log}", hex_of(1, 16)).replace(' ', "")
}

/// `common::author(1)`: home, member, device, key, the places 7 and 9 of the two lists, and the first key of the space.
fn author_one() -> String {
    format!(
        "87 01 8101 50{one} 50{one} 5830{key} \
         a2 01 a3 01 07 02 5830{members} 03 00 02 a3 01 09 02 5830{team} 03 00 01",
        one = hex_of(1, 16),
        key = hex_of(1, 48),
        members = hex_of(0xC1, 48),
        team = hex_of(0xC2, 48),
    )
}

fn whole(log: &str, author: &str, before: &str, what: &str) -> String {
    format!("{}03 {author} 04 {before} 05 {what}", head_of(log)).replace(' ', "")
}

const NAMED_LOG: &str = "82 01 50 02020202020202020202020202020202";

#[test]
fn a_message_of_a_device_has_these_bytes() {
    let first = text(log_id(1, 2), 1, BeforeRecord::First, message(b"hello"));
    is(
        &first,
        &whole(NAMED_LOG, &author_one(), "8101", "82 01 45 68656c6c6f"),
    );
    // After record 300, by a guest: he brings the place of his own team log along.
    let place = record_place(300, 0xAA);
    let guest = RecordText {
        author: RecordAuthor::Device(DeviceAuthor {
            home: Home::Elsewhere {
                account: account(5),
                log: list_place(24, 0xC5),
            },
            member: MemberId::from_bytes([6; 16]),
            device: device(7),
            signer: SignerId::from_bytes([8; 48]),
            position: azlin_chain::Position {
                space_chain: list_place(7, 0xC1),
                team_log: list_place(9, 0xC2),
            },
            key_epoch: Epoch::new(24).expect("not zero"),
        }),
        ..text(
            log_id(1, 2),
            1,
            BeforeRecord::At { place },
            message(b"hello"),
        )
    };
    let author = format!(
        "87 01 83 02 50{account} a3 01 1818 02 5830{log} 03 00 50{member} 50{device} 5830{key} \
         a2 01 a3 01 07 02 5830{members} 03 00 02 a3 01 09 02 5830{team} 03 00 1818",
        account = hex_of(5, 16),
        log = hex_of(0xC5, 48),
        member = hex_of(6, 16),
        device = hex_of(7, 16),
        key = hex_of(8, 48),
        members = hex_of(0xC1, 48),
        team = hex_of(0xC2, 48),
    );
    let before = format!("82 02 a2 01 19012c 02 5830{}", hex_of(0xAA, 48));
    is(
        &guest,
        &whole(NAMED_LOG, &author, &before, "82 01 45 68656c6c6f"),
    );
}

#[test]
fn a_message_of_a_visitor_and_of_the_metadata_group_have_these_bytes() {
    let suite = new_key_suite();
    // A key of the right length that is no key. The length of the keys of suite 3: 32 and 2,592 bytes.
    let signer = SignerPublic::new(suite, &[9; 2_624]).expect("the length of the suite");
    let link = PublicLinkId::from_bytes([1; 8]).expect("60 bits");
    let visitor = RecordText {
        author: RecordAuthor::Visitor { link, signer },
        ..text(log_id(1, 2), 1, BeforeRecord::First, message(b"nice"))
    };
    let author = format!(
        "83 03 48{link} 590a42 {suite:04x}{key}",
        link = hex_of(1, 8),
        suite = suite.0,
        key = hex_of(9, 2_624),
    );
    is(
        &visitor,
        &whole(NAMED_LOG, &author, "8101", "82 01 44 6e696365"),
    );
    let group = RecordText {
        author: RecordAuthor::Group,
        ..text(log_id(1, 2), 1, BeforeRecord::First, message(b"nice"))
    };
    is(
        &group,
        &whole(NAMED_LOG, "8102", "8101", "82 01 44 6e696365"),
    );
}

#[test]
fn the_word_about_a_pack_has_these_bytes() {
    let first = TidyUp {
        pack: PackName::from_bytes([3; 32]),
        from: BeforeRecord::First,
        through: record_place(20, 0xBB),
        count: 20,
        instead_of: None,
    };
    let of = |tidy| text(log_id(1, 2), 1, BeforeRecord::First, What::TidyUp(tidy));
    let expected = format!(
        "86 02 5820{pack} 8101 a2 01 14 02 5830{hash} 14 8101",
        pack = hex_of(3, 32),
        hash = hex_of(0xBB, 48)
    );
    is(
        &of(first),
        &whole(NAMED_LOG, &author_one(), "8101", &expected),
    );
    let next = TidyUp {
        from: BeforeRecord::At {
            place: record_place(5, 0xDD),
        },
        count: 15,
        instead_of: Some(PackName::from_bytes([4; 32])),
        ..first
    };
    let expected = format!(
        "86 02 5820{pack} 82 02 a2 01 05 02 5830{from} a2 01 14 02 5830{hash} 0f 82 02 5820{old}",
        pack = hex_of(3, 32),
        from = hex_of(0xDD, 48),
        hash = hex_of(0xBB, 48),
        old = hex_of(4, 32),
    );
    is(
        &of(next),
        &whole(NAMED_LOG, &author_one(), "8101", &expected),
    );
}

#[test]
fn each_order_has_these_bytes() {
    let names = vec![pack(3), pack(4)];
    let list = format!(
        "82 a2 01 82 01 50{a} 02 5820{ah} a2 01 82 01 50{b} 02 5820{bh}",
        a = hex_of(3, 16),
        ah = hex_of(3, 32),
        b = hex_of(4, 16),
        bh = hex_of(4, 32),
    );
    let place = record_place(20, 0xBB);
    let at_place = format!("a2 01 14 02 5830{}", hex_of(0xBB, 48));
    let until = at(1_800_000_000);
    let lock = |kind| Order::Lock {
        names: names.clone(),
        kind,
        until,
    };
    let hold = |on| Order::Hold {
        on,
        why: b"why".to_vec(),
    };
    for (order, expected) in [
        (
            Order::Delete {
                names: names.clone(),
            },
            format!("82 01 {list}"),
        ),
        (
            Order::Back {
                names: names.clone(),
            },
            format!("82 02 {list}"),
        ),
        (
            lock(LockKind::Governance),
            format!("84 03 {list} 01 1a6b49d200"),
        ),
        (
            lock(LockKind::Compliance),
            format!("84 03 {list} 02 1a6b49d200"),
        ),
        (
            Order::Erase {
                names: names.clone(),
            },
            format!("82 04 {list}"),
        ),
        (hold(HoldOn::Space), "83 05 8101 43776879".to_string()),
        (
            hold(HoldOn::Objects {
                names: names.clone(),
            }),
            format!("83 05 82 02 {list} 43776879"),
        ),
        (Order::HoldEnd { hold: place }, format!("82 06 {at_place}")),
        (Order::Stop { order: place }, format!("82 07 {at_place}")),
    ] {
        is(
            &of_order(order),
            &whole("8102", &author_one(), "8101", &format!("82 03 {expected}")),
        );
    }
}

/// What a device signs begins with the name of the structure, so its signature stands for nothing else. A passkey
/// signs a hash under the same name, and the running hash has a name of its own.
#[test]
fn the_names_in_front_of_the_hashes_and_the_signature() {
    let record = signed(text(
        log_id(1, 2),
        1,
        BeforeRecord::First,
        message(b"hello"),
    ));
    assert_eq!(LOG_RECORD_V2.as_str(), "azlin-log-record-v2");
    assert_eq!(
        record.signed_bytes(),
        [&b"azlin-log-record-v2\0"[..], record.text_bytes()].concat()
    );
    assert_eq!(
        record.hash_for_a_person(),
        hash48("azlin-log-record-v2", &[record.text_bytes()])
    );
    let first = record.running(&Hash48::ZERO);
    assert_eq!(
        first,
        hash48("azlin-log-run-v1", &[&[0u8; 48][..], record.text_bytes()])
    );
    assert_eq!(
        running(&first, b"next"),
        hash48("azlin-log-run-v1", &[&first.as_bytes()[..], b"next"])
    );
}

/// A device can sign the same message twice, and both signatures are right. If they stood in the running hash,
/// two servers with the two copies would show two histories.
#[test]
fn the_same_text_signed_twice_has_one_running_hash() {
    let record = signed(text(
        log_id(1, 2),
        1,
        BeforeRecord::First,
        message(b"hello"),
    ));
    let again = SignedRecord::read(record.text_bytes(), vec![1; 32], Vec::new()).expect("a record");
    assert_ne!(record.signatures(), again.signatures());
    assert_eq!(
        record.running(&hash_of_fill(1)),
        again.running(&hash_of_fill(1))
    );
}

// ---------------------------------------------------------------------------------------------
// What is no record
// ---------------------------------------------------------------------------------------------

#[test]
fn record_over_64_kib_is_too_large() {
    assert_eq!(RECORD_MAX.get(), 65_536);
    let of = |len| text(log_id(1, 2), 1, BeforeRecord::First, message(&vec![5; len]));
    let exact = of(65_536);
    let bytes = exact.to_bytes().expect("exactly 64 KiB");
    assert_eq!(RecordText::read(&bytes), Ok(exact));
    assert_eq!(of(65_537).to_bytes(), Err(NoRecord::TooLong));
    // The same from somebody who writes the bytes by hand. The sealed bytes are the last thing in the text, and
    // their length stands before them.
    let head = bytes.len() - 65_536 - 5;
    assert_eq!(bytes[head..head + 5], [0x5a, 0, 1, 0, 0]);
    let mut longer = bytes;
    longer[head + 4] = 1;
    longer.push(5);
    assert_eq!(RecordText::read(&longer), Err(NoRecord::Unreadable));
    // The signatures have a limit of their own.
    let most = RECORD_SIGNATURES_MAX.get() as usize;
    let with = |len| SignedRecord::new(of(5), vec![0; len], Vec::new()).map(drop);
    assert_eq!(with(most), Ok(()));
    assert_eq!(with(most + 1), Err(NoRecord::TooLong));
}

/// Each of these texts has a mistake. Nobody can sign it with our code, and when somebody writes it by hand,
/// nobody reads it.
#[test]
fn a_text_that_breaks_a_rule_can_be_neither_written_nor_read() {
    let good = text(log_id(1, 2), 1, BeforeRecord::First, message(b"x"));
    let visitor = |what: What, log: LogId| RecordText {
        author: RecordAuthor::Visitor {
            link: PublicLinkId::from_bytes([1; 8]).expect("60 bits"),
            signer: SignerPublic::new(new_key_suite(), &[9; 2_624]).expect("its length"),
        },
        ..text(log, 1, BeforeRecord::First, what)
    };
    let delete = |names| What::Order(Order::Delete { names });
    let tidy = TidyUp {
        pack: PackName::from_bytes([3; 32]),
        from: BeforeRecord::At {
            place: record_place(10, 1),
        },
        through: record_place(20, 2),
        count: 10,
        instead_of: None,
    };
    let of_tidy = |tidy| text(log_id(1, 2), 1, BeforeRecord::First, What::TidyUp(tidy));
    assert!(of_tidy(tidy).to_bytes().is_ok(), "ten records, 11 to 20");
    let many: Vec<Named> = (0..=ORDER_NAMES_MOST)
        .map(|n| {
            let mut id = [0; 16];
            id[..8].copy_from_slice(&(n as u64).to_be_bytes());
            Named {
                name: ObjectName::Pack {
                    id: PackId::from_bytes(id),
                },
                hash: PackName::from_bytes([1; 32]),
            }
        })
        .collect();
    let most = delete(many[..ORDER_NAMES_MOST].to_vec());
    assert!(text(orders(), 1, BeforeRecord::First, most)
        .to_bytes()
        .is_ok());

    for (what, wrong, why) in [
        (
            "an order in a conversation",
            RecordText {
                what: delete(vec![pack(3)]),
                ..good.clone()
            },
            NoRecord::WrongLog,
        ),
        (
            "a message in the log of orders",
            text(orders(), 1, BeforeRecord::First, message(b"x")),
            NoRecord::WrongLog,
        ),
        (
            "the orders in a pack",
            text(orders(), 1, BeforeRecord::First, What::TidyUp(tidy)),
            NoRecord::WrongLog,
        ),
        (
            "a visitor who deletes",
            visitor(delete(vec![pack(3)]), orders()),
            NoRecord::WrongAuthor,
        ),
        (
            "a visitor who puts a conversation into a pack",
            visitor(What::TidyUp(tidy), log_id(1, 2)),
            NoRecord::WrongAuthor,
        ),
        (
            "the metadata group deletes",
            RecordText {
                author: RecordAuthor::Group,
                ..of_order(Order::Delete {
                    names: vec![pack(3)],
                })
            },
            NoRecord::WrongAuthor,
        ),
        (
            "an empty message",
            RecordText {
                what: message(b""),
                ..good.clone()
            },
            NoRecord::Empty,
        ),
        (
            "an order about no object",
            of_order(Order::Erase { names: Vec::new() }),
            NoRecord::Names,
        ),
        (
            "an object twice",
            of_order(Order::Erase {
                names: vec![pack(3), pack(3)],
            }),
            NoRecord::Names,
        ),
        (
            "not in the order of the names",
            of_order(Order::Erase {
                names: vec![pack(4), pack(3)],
            }),
            NoRecord::Names,
        ),
        (
            "a hold on no object",
            of_order(Order::Hold {
                on: HoldOn::Objects { names: Vec::new() },
                why: b"x".to_vec(),
            }),
            NoRecord::Names,
        ),
        (
            "a hold without a reason",
            of_order(Order::Hold {
                on: HoldOn::Space,
                why: Vec::new(),
            }),
            NoRecord::Empty,
        ),
        (
            "a reason that is too long",
            of_order(Order::Hold {
                on: HoldOn::Space,
                why: vec![1; HOLD_WHY_MOST.get() as usize + 1],
            }),
            NoRecord::TooLong,
        ),
        (
            "more records than places",
            of_tidy(TidyUp { count: 11, ..tidy }),
            NoRecord::Stretch,
        ),
        (
            "a record that is left out",
            of_tidy(TidyUp { count: 9, ..tidy }),
            NoRecord::Stretch,
        ),
        (
            "a stretch that goes back behind a restore",
            of_tidy(TidyUp {
                from: BeforeRecord::At {
                    place: RecordPlace {
                        number: after_restore(7, 10),
                        running: hash_of_fill(1),
                    },
                },
                ..tidy
            }),
            NoRecord::Stretch,
        ),
        (
            "a pack without a record",
            of_tidy(TidyUp { count: 0, ..tidy }),
            NoRecord::Stretch,
        ),
        (
            "a stretch that ends before it begins",
            of_tidy(TidyUp {
                through: record_place(9, 2),
                count: 1,
                ..tidy
            }),
            NoRecord::Stretch,
        ),
        (
            "a pack in place of itself",
            of_tidy(TidyUp {
                instead_of: Some(tidy.pack),
                ..tidy
            }),
            NoRecord::Stretch,
        ),
    ] {
        assert_eq!(wrong.to_bytes(), Err(why), "{what}");
        let by_hand = azlin_cbor::encode(
            &azlin_regbase::Written::to_value(&wrong),
            &azlin_cbor::Limits::OBJECT,
        );
        let by_hand = by_hand.expect("without the rules");
        assert_eq!(RecordText::read(&by_hand), Err(why), "{what}");
    }
    // One name too many. Such a list is not even read to its end.
    let too_many = text(orders(), 1, BeforeRecord::First, delete(many));
    assert_eq!(too_many.to_bytes(), Err(NoRecord::Names));
    let by_hand = azlin_cbor::encode(
        &azlin_regbase::Written::to_value(&too_many),
        &azlin_cbor::Limits::OBJECT,
    );
    assert_eq!(
        RecordText::read(&by_hand.expect("without the rules")),
        Err(NoRecord::Field(NotRead::OverLimit))
    );
}

/// The bytes of a record from a server: cut off, one more, another case, a field missing.
#[test]
fn bytes_that_are_no_record_are_refused() {
    let good = whole(NAMED_LOG, &author_one(), "8101", "82 01 45 68656c6c6f");
    let bytes = |digits: &str| -> Vec<u8> {
        let digits = digits.replace(' ', "");
        (0..digits.len() / 2)
            .map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).expect("hex"))
            .collect()
    };
    let fields = |why| Err(NoRecord::Field(why));
    assert!(RecordText::read(&bytes(&good)).is_ok());
    for end in 0..good.len() / 2 {
        assert_eq!(
            RecordText::read(&bytes(&good)[..end]),
            Err(NoRecord::Unreadable),
            "cut at {end}"
        );
    }
    assert_eq!(
        RecordText::read(&bytes(&format!("{good}00"))),
        Err(NoRecord::Unreadable)
    );
    let author = author_one();
    for (what, digits, why) in [
        (
            "a kind of log that nobody knows",
            whole("8103", &author, "8101", "82 01 41 01"),
            NotRead::UnknownCase,
        ),
        (
            "an author that nobody knows",
            whole(NAMED_LOG, "8104", "8101", "82 01 41 01"),
            NotRead::UnknownCase,
        ),
        (
            "an order that nobody knows",
            whole("8102", &author, "8101", "82 03 81 08"),
            NotRead::UnknownCase,
        ),
        (
            "a group with one part more",
            whole(NAMED_LOG, "820200", "8101", "82 01 41 01"),
            NotRead::Fields,
        ),
        (
            "a place with a hash of zeros",
            whole(
                NAMED_LOG,
                &author,
                &format!("82 02 a2 01 01 02 5830{}", hex_of(0, 48)),
                "82 01 41 01",
            ),
            NotRead::NotAllowed,
        ),
        (
            "the record with the number 0",
            whole(
                NAMED_LOG,
                &author,
                &format!("82 02 a2 01 00 02 5830{}", hex_of(1, 48)),
                "82 01 41 01",
            ),
            NotRead::OverLimit,
        ),
        (
            "a space with fifteen bytes",
            format!("a5 01 4f{} 02 {}", hex_of(1, 15), &good[2 * 20..]),
            NotRead::OverLimit,
        ),
    ] {
        assert_eq!(RecordText::read(&bytes(&digits)), fields(why), "{what}");
    }
    // The last field is not there.
    let short = good.replacen("a5", "a4", 1);
    let without = &short[..short.len() - 2 * 9];
    assert_eq!(RecordText::read(&bytes(without)), fields(NotRead::Fields));
}

/// Only an order has proofs of a person beside it, and no more than two: his who orders, and his who agrees.
#[test]
fn proofs_of_a_person_stand_only_beside_an_order() {
    let proof = PasskeyProof {
        passkey: PasskeyId::new(vec![1]).expect("one byte"),
        client_data: PasskeyDocument::new(vec![2]).expect("one byte"),
        authenticator_data: PasskeyDocument::new(vec![3]).expect("one byte"),
        signature: PasskeySignature::new(vec![4]).expect("one byte"),
    };
    let order = of_order(Order::Stop {
        order: record_place(1, 1),
    });
    let with = |text: &RecordText, count| {
        SignedRecord::new(text.clone(), Vec::new(), vec![proof.clone(); count]).map(drop)
    };
    assert_eq!(with(&order, 2), Ok(()));
    assert_eq!(with(&order, 3), Err(NoRecord::Passkeys));
    let said = text(log_id(1, 2), 1, BeforeRecord::First, message(b"x"));
    assert_eq!(with(&said, 0), Ok(()));
    assert_eq!(with(&said, 1), Err(NoRecord::Passkeys));
}

//! The bytes of an entry (`codec.rs`), written down by hand once. They stand here as hexadecimal digits, from the
//! text of the plan and not from the program: when a number of the format moves, the test is red and not the old
//! entries unreadable.
//!
//! A row has short names for the long parts, so that a person can read it: `id:02` is an id of sixteen bytes 2,
//! `hash:0c` a hash of 48 bytes 12, and `keys:`, `sign:`, `seal:`, `name:` and `passkey:` are the keys that
//! `kit.rs` makes from this byte. Example: `82 07 id:02` is a list of two, the number 7 and the id of a member:
//! `member_suspend` of the member 2.

use std::collections::BTreeSet;

use azlin_policy::PolicyPatch;
use azlin_regbase::Way;
use azlin_seams::sim::Rng;
use azlin_seams::{ByteCount, ChainSeq, MemberKind, RestoreEpoch};

use super::kit::{
    account, at, delegate_key, device, group, hash, key, keys, member, passkey_key, seal_key,
    secret_hash, ways_op,
};
use super::ops_tests::one_of_every_op;
use crate::codec::{entry_bytes, read_entry, EntryCodec, Part, SentEntry, TooLong, MOST_BYTES};
use crate::decode::{canonical_of, DecodedEntry, EntryDecoder, NotAnEntry};
use crate::hash::entry_hash;
use crate::members::AppSpec;
use crate::ops::{AppName, NameOf, Op, PolicyScope, Which, Wipe};
use crate::proposal::{Signer, PREIMAGE_MAX};
use crate::roles::Role;

/// A string of bytes with its head, as RFC 8949 writes it: the length in the shortest form.
fn byte_string(bytes: &[u8]) -> Vec<u8> {
    let mut out = match (u8::try_from(bytes.len()), u16::try_from(bytes.len())) {
        (Ok(short), _) if short < 24 => vec![0x40 | short],
        (Ok(one), _) => vec![0x58, one],
        (Err(_), Ok(two)) => [vec![0x59], two.to_be_bytes().to_vec()].concat(),
        (Err(_), Err(_)) => panic!("no part of a test is that long"),
    };
    out.extend_from_slice(bytes);
    out
}

/// The bytes that this text says, see the head of the file.
fn bytes(text: &str) -> Vec<u8> {
    let number = |digits: &str| u8::from_str_radix(digits, 16).expect("two digits");
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        let Some((kind, digits)) = word.split_once(':') else {
            assert_eq!(word.len(), 2, "{word} in {text}");
            out.push(number(word));
            continue;
        };
        let n = number(digits);
        out.extend(byte_string(&match kind {
            "id" => vec![n; 16],
            "hash" => vec![n; 48],
            "key" => vec![n; 32],
            "keys" => keys(n).columns().to_bytes(),
            "sign" => [&[0u8, 3][..], delegate_key(n).keys()].concat(),
            "seal" => [&[0u8, 3][..], seal_key(n).keys()].concat(),
            "name" => key(n).as_bytes().to_vec(),
            "passkey" => passkey_key(n).as_bytes().to_vec(),
            other => panic!("{other} is no name of a part"),
        }));
    }
    out
}

/// The signed bytes of an entry with this signer and this order: the entry 5 of the account, behind an entry with
/// the hash of nines, claimed for the second 1,000, before any restore. It names nobody.
fn entry_text(signer: &str, op: &str) -> Vec<u8> {
    let account = byte_string(account().as_bytes());
    [
        b"azlin-team-log-v1\0".to_vec(),
        bytes("a8 01"),
        account,
        bytes("02 05 03 hash:09 04 19 03 e8 05 00 06"),
        bytes(signer),
        bytes("07"),
        bytes(op),
        bytes("08 81 01"),
    ]
    .concat()
}

fn entry_with(signer: Signer, op: Op) -> DecodedEntry {
    DecodedEntry {
        account: account(),
        seq: ChainSeq::new(5),
        prev: hash(9),
        at: at(1_000),
        epoch: RestoreEpoch::ZERO,
        signer,
        op,
        names: None,
    }
}

/// What a reader finds in these signed bytes.
fn read(signed: &[u8]) -> Result<DecodedEntry, NotAnEntry> {
    EntryCodec.decode(canonical_of(signed).ok_or(NotAnEntry)?)
}

const PHONE: &str = "82 01 id:01";

fn holds(signer: Signer, signer_text: &str, op: Op, op_text: &str) {
    let what = format!("{op_text} by {signer_text}");
    let entry = entry_with(signer, op);
    let signed = entry_text(signer_text, op_text);
    assert_eq!(entry_bytes(&entry), Ok(signed.clone()), "written: {what}");
    assert_eq!(read(&signed), Ok(entry), "read: {what}");
}

/// All rules of a team, in the order of their numbers.
const RULES_OF_A_TEAM: &str = "b0 \
    01 19 a8 c0  02 02  03 0a  04 01  05 f4  06 81 01  07 1a 00 03 f4 80  08 02  09 01 \
    0a ac 01 02 02 85 01 02 03 04 05 03 81 01 04 f4 05 f4 06 f4 07 f4 08 f5 09 f5 0a f5 0b f5 0c f5 \
    0b a4 01 f5 02 81 01 03 1a ff ff ff ff 04 1b ff ff ff ff ff ff ff ff \
    0c f5  0d 01  0e 01  0f 02  10 83 00 00 00";

/// A change of the rules that changes none.
const NO_RULE: &str = "b0 \
    01 81 01  02 81 01  03 81 01  04 81 01  05 81 01  06 81 01  07 81 01  08 81 01  09 81 01 \
    0a ac 01 81 01 02 81 01 03 81 01 04 81 01 05 81 01 06 81 01 07 81 01 08 81 01 09 81 01 0a 81 01 \
          0b 81 01 0c 81 01 \
    0b a4 01 81 01 02 81 01 03 81 01 04 81 01 \
    0c 81 01  0d 81 01  0e 81 01  0f 81 01  10 81 01";

/// One order of each kind: the ones of `one_of_every_op`, in the same order.
fn text_of_every_op() -> Vec<String> {
    let mut rows = vec![format!(
        "88 01 id:01 id:01 keys:65 keys:01 50 aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa aa {RULES_OF_A_TEAM} \
         key:4e"
    )];
    let texts = [
        "85 02 id:01 id:02 keys:02 81 01",
        "83 03 82 01 id:02 01",
        "87 04 id:02 01 05 hash:02 80 81 01",
        "86 05 id:02 id:03 keys:04 keys:05 58 20 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 \
         07 07 07 07 07 07 07 07 07 07 07 07 07 07 07 07",
        "84 06 id:02 02 81 01",
        "82 07 id:02",
        "82 08 id:02",
        "83 09 id:02 f5",
        "83 0a id:01 81 01",
        "84 0b id:01 id:02 f5",
        "83 0c id:01 id:02",
        "83 0d 81 01 NO_RULE",
        "83 0e seal:01 80",
        "82 0f seal:02",
        "82 10 02",
        "83 11 id:02 01",
        "84 12 sign:01 81 07 82 02 05",
        "85 13 01 01 1a 40 00 00 00 03",
        "83 14 65 6e 6f 74 65 73 41 01",
        "83 15 id:01 03",
        "82 16 id:01",
        "84 17 id:01 01 82 02 09",
        "85 18 18 id:01 id:02 02 81 01",
        "83 18 19 id:04 name:04",
        "83 18 1a id:02 a2 01 02 02 keys:05",
        "83 18 1b id:01 a2 01 01 02 seal:06",
        "83 18 1c id:02 82 a2 01 42 50 02 02 passkey:02 a2 01 42 50 03 02 passkey:03",
        "84 18 1d id:02 01 82 a3 01 01 02 sign:07 03 seal:07 a3 01 02 02 sign:08 03 seal:08",
        "82 18 1e a3 01 0c 02 hash:0c 03 00",
        "81 18 1f",
        "82 18 20 id:02",
    ];
    rows.extend(texts.map(|text| text.replace("NO_RULE", NO_RULE)));
    // The number 33, and the signed bytes of an order: the one of the row "82 07 id:02".
    let order = byte_string(&entry_text(PHONE, "82 07 id:02"));
    let order: Vec<String> = order.iter().map(|byte| format!("{byte:02x}")).collect();
    rows.push(format!("82 18 21 {}", order.join(" ")));
    rows.push("82 18 22 82 02 id:02".to_owned());
    rows
}

#[test]
fn every_order_has_these_bytes() {
    let ops = one_of_every_op();
    let texts = text_of_every_op();
    assert_eq!(ops.len(), texts.len());
    for (op, text) in ops.into_iter().zip(&texts) {
        holds(Signer::Device(device(1)), PHONE, op, text);
    }
}

/// The parts that `one_of_every_op` leaves out or has once only.
#[test]
fn the_other_cases_of_an_order_have_these_bytes() {
    let phone = || Signer::Device(device(1));
    let notes = AppName::new("notes").expect("a name");
    let rows = [
        (
            Op::DeviceAdd {
                member: member(1),
                device: device(2),
                keys: keys(2),
                note: Some(hash(6)),
            },
            "85 02 id:01 id:02 keys:02 82 02 hash:06",
        ),
        (
            Op::DeviceRemove {
                which: Which::AllBut {
                    member: member(1),
                    device: device(2),
                },
                wipe: Wipe::Erase,
            },
            "83 03 83 02 id:01 id:02 02",
        ),
        (
            Op::DeviceRemove {
                which: Which::All { member: member(1) },
                wipe: Wipe::Keep,
            },
            "83 03 82 03 id:01 01",
        ),
        (
            Op::MemberInvite {
                member: member(2),
                kind: MemberKind::App,
                role: Role::Guest,
                invite_hash: secret_hash(3),
                groups: BTreeSet::from([group(2), group(1)]),
                app: Some(AppSpec {
                    scopes: BTreeSet::from([notes]),
                    expires_at: Some(at(24)),
                }),
            },
            "87 04 id:02 02 06 hash:03 82 id:01 id:02 82 02 a2 01 81 65 6e 6f 74 65 73 02 82 02 18 18",
        ),
        (
            Op::PolicySet {
                scope: PolicyScope::Group(group(4)),
                patch: PolicyPatch::none(),
            },
            "83 0d 82 02 id:04 NO_RULE",
        ),
        (ways_op(2, 3, &[(Way::Code, 7)]), "84 18 1d id:02 03 81 a3 01 01 02 sign:07 03 seal:07"),
        (
            Op::Rename {
                who: NameOf::Member { member: member(2) },
            },
            "82 18 22 82 01 id:02",
        ),
    ];
    for (op, text) in rows {
        holds(phone(), PHONE, op, &text.replace("NO_RULE", NO_RULE));
    }
}

#[test]
fn everybody_who_can_sign_has_these_bytes() {
    let suspend = || Op::MemberSuspend { member: member(2) };
    let paper = |way| Signer::Recovery {
        member: member(3),
        way,
    };
    for (signer, text) in [
        (Signer::Device(device(1)), "82 01 id:01"),
        (Signer::DelegateKey(key(4)), "82 02 name:04"),
        (Signer::PaymentsKey, "81 03"),
        (paper(Way::Code), "83 04 id:03 01"),
        (paper(Way::Contacts), "83 04 id:03 02"),
    ] {
        holds(signer, text, suspend(), "82 07 id:02");
    }
}

/// The list of what a delegate key may sign names each order by the number that the order itself has.
#[test]
fn the_name_of_an_order_has_the_number_of_the_order() {
    for op in one_of_every_op() {
        let whole = op.put();
        let number = whole.as_array().and_then(<[_]>::first);
        assert_eq!(number, Some(&op.name().put()), "{}", op.name());
    }
}

/// Each row: what is wrong, the order as it is read, and the same order with this one thing wrong. The first text
/// shows that the second one is refused for its fault and not for a slip of the pen in this file.
#[test]
fn an_order_in_another_form_is_no_entry() {
    let rows = [
        (
            "an order that nobody knows",
            "82 07 id:02",
            "82 18 ff id:02",
        ),
        ("the order 0", "82 07 id:02", "82 00 id:02"),
        ("one part more", "82 07 id:02", "83 07 id:02 id:02"),
        ("one part less", "83 09 id:02 f5", "82 09 id:02"),
        (
            "a number written longer than it is",
            "82 07 id:02",
            "82 18 07 id:02",
        ),
        (
            "an id that is one byte short",
            "82 07 50 02 02 02 02 02 02 02 02 02 02 02 02 02 02 02 02",
            "82 07 4f 02 02 02 02 02 02 02 02 02 02 02 02 02 02 02",
        ),
        (
            "an id as a text",
            "82 07 50 61 61 61 61 61 61 61 61 61 61 61 61 61 61 61 61",
            "82 07 70 61 61 61 61 61 61 61 61 61 61 61 61 61 61 61 61",
        ),
        ("a yes that is a number", "83 09 id:02 f5", "83 09 id:02 01"),
        (
            "null for a value that is missing",
            "83 0a id:01 81 01",
            "83 0a id:01 f6",
        ),
        (
            "a missing value with a value",
            "83 0a id:01 81 01",
            "83 0a id:01 82 01 id:02",
        ),
        (
            "a value without its value",
            "83 0a id:01 82 02 id:02",
            "83 0a id:01 81 02",
        ),
        (
            "a third case of a value that may be missing",
            "83 0a id:01 82 02 id:02",
            "83 0a id:01 82 03 id:02",
        ),
        (
            "a role that nobody knows",
            "84 06 id:02 06 81 01",
            "84 06 id:02 07 81 01",
        ),
        (
            "a third word for the files",
            "83 03 82 01 id:02 02",
            "83 03 82 01 id:02 03",
        ),
        ("a quorum of nobody", "82 10 01", "82 10 00"),
        ("a quorum of nine", "82 10 08", "82 10 09"),
        (
            "the key number 0",
            "83 18 1b id:01 a2 01 01 02 seal:06",
            "83 18 1b id:01 a2 01 00 02 seal:06",
        ),
        (
            "a struct with a hole",
            "83 18 1b id:01 a2 01 01 02 seal:06",
            "83 18 1b id:01 a2 01 01 03 seal:06",
        ),
        (
            "a struct in another order",
            "82 18 1e a3 01 0c 02 hash:0c 03 00",
            "82 18 1e a3 02 hash:0c 01 0c 03 00",
        ),
        (
            "a stop of no entry",
            "82 18 1e a3 01 0c 02 hash:0c 03 00",
            "82 18 1e a3 01 0c 02 hash:00 03 00",
        ),
        (
            "groups in falling order",
            "87 04 id:02 01 05 hash:02 82 id:01 id:02 81 01",
            "87 04 id:02 01 05 hash:02 82 id:02 id:01 81 01",
        ),
        (
            "one group twice",
            "87 04 id:02 01 05 hash:02 82 id:01 id:02 81 01",
            "87 04 id:02 01 05 hash:02 82 id:01 id:01 81 01",
        ),
        (
            "orders of a delegate in falling order",
            "84 12 sign:01 82 07 08 81 01",
            "84 12 sign:01 82 08 07 81 01",
        ),
        (
            "an order of a delegate that nobody knows",
            "84 12 sign:01 81 18 1f 81 01",
            "84 12 sign:01 81 18 ff 81 01",
        ),
        (
            "one passkey twice",
            "83 18 1c id:02 82 a2 01 42 50 02 02 passkey:02 a2 01 42 50 03 02 passkey:03",
            "83 18 1c id:02 82 a2 01 42 50 02 02 passkey:02 a2 01 42 50 02 02 passkey:03",
        ),
        (
            "a passkey without an id",
            "83 18 1c id:02 81 a2 01 42 50 02 02 passkey:02",
            "83 18 1c id:02 81 a2 01 40 02 passkey:02",
        ),
        (
            "a passkey whose key is none",
            "83 18 1c id:02 81 a2 01 42 50 02 02 passkey:02",
            "83 18 1c id:02 81 a2 01 42 50 02 02 hash:02",
        ),
        (
            "no way back at all",
            "84 18 1d id:02 01 81 a3 01 01 02 sign:07 03 seal:07",
            "84 18 1d id:02 01 80",
        ),
        (
            "one way back twice",
            "84 18 1d id:02 01 82 a3 01 01 02 sign:07 03 seal:07 a3 01 02 02 sign:08 03 seal:08",
            "84 18 1d id:02 01 82 a3 01 01 02 sign:07 03 seal:07 a3 01 01 02 sign:08 03 seal:08",
        ),
        (
            "a third way back",
            "84 18 1d id:02 01 81 a3 01 02 02 sign:07 03 seal:07",
            "84 18 1d id:02 01 81 a3 01 03 02 sign:07 03 seal:07",
        ),
        (
            "a key that signs where one that opens belongs",
            "82 0f seal:02",
            "82 0f sign:02",
        ),
        (
            "a name with a large letter",
            "83 14 65 6e 6f 74 65 73 41 01",
            "83 14 65 4e 6f 74 65 73 41 01",
        ),
        (
            "a list with an open end",
            "83 14 65 6e 6f 74 65 73 41 01",
            "9f 14 65 6e 6f 74 65 73 41 01 ff",
        ),
        (
            "an amount as a broken number",
            "85 13 01 01 01 03",
            "85 13 01 01 f9 3c 00 03",
        ),
        (
            "more seats than the number holds",
            "85 13 01 01 01 1a ff ff ff ff",
            "85 13 01 01 01 1b 00 00 00 01 00 00 00 00",
        ),
    ];
    for (what, good, bad) in rows {
        assert!(
            read(&entry_text(PHONE, good)).is_ok(),
            "the good text beside: {what}"
        );
        assert_eq!(read(&entry_text(PHONE, bad)), Err(NotAnEntry), "{what}");
    }
}

#[test]
fn a_signer_in_another_form_is_no_entry() {
    for (what, bad) in [
        ("a signer that nobody knows", "82 05 id:01"),
        ("the key of the payments service with a number", "82 03 01"),
        ("a paper without a person", "82 04 01"),
        ("a third way back", "83 04 id:03 03"),
        ("a device as a delegate key", "82 02 id:01"),
        ("a bare id", "id:01"),
    ] {
        assert_eq!(
            read(&entry_text(bad, "82 07 id:02")),
            Err(NotAnEntry),
            "{what}"
        );
    }
}

/// The list of the passkeys and the lists of numbers end where the format says it. A list that is one longer is no
/// entry, so nobody has to compute with it.
#[test]
fn a_list_that_is_too_long_is_no_entry() {
    let passkeys = |count: u8| {
        let rows: Vec<String> = (1..=count)
            .map(|n| format!("a2 01 42 50 {n:02x} 02 passkey:{n:02x}"))
            .collect();
        format!("83 18 1c id:02 {:02x} {}", 0x80 + count, rows.join(" "))
    };
    // A list of 16 to 23 parts has its length in the first byte as well.
    assert!(read(&entry_text(PHONE, &passkeys(16))).is_ok());
    assert_eq!(read(&entry_text(PHONE, &passkeys(17))), Err(NotAnEntry));
}

/// The name of a group is sealed and travels beside the entry. Its hash is the last field of what is signed.
#[test]
fn the_hash_of_the_names_is_the_last_field() {
    let mut entry = entry_with(
        Signer::Device(device(1)),
        Op::GroupRename { group: group(1) },
    );
    let mut signed = entry_text(PHONE, "82 16 id:01");
    assert_eq!(entry_bytes(&entry), Ok(signed.clone()), "without names");
    entry.names = Some(hash(7));
    signed.truncate(signed.len() - bytes("81 01").len());
    signed.extend(bytes("82 02 hash:07"));
    assert_eq!(entry_bytes(&entry), Ok(signed.clone()));
    assert_eq!(read(&signed), Ok(entry));
}

/// What stands around the order: no field more, none less, none twice, and the bytes end with it.
#[test]
fn the_frame_of_an_entry_has_one_form() {
    let good = entry_text(PHONE, "82 07 id:02");
    assert!(read(&good).is_ok());
    let frame = b"azlin-team-log-v1\0".len();
    let changed = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut signed = good.clone();
        change(&mut signed);
        read(&signed)
    };
    assert_eq!(good[frame], 0xa8, "a map with eight keys");
    // Where the order begins, and where the hash of the names begins.
    let names = good.len() - bytes("08 81 01").len();
    let order = names - bytes("07 82 07 id:02").len();
    let ninth = |signed: &mut Vec<u8>| {
        signed[frame] = 0xa9;
        signed.extend([0x09, 0x00]);
    };
    assert_eq!(changed(&ninth), Err(NotAnEntry), "a ninth field");
    let without_order = |signed: &mut Vec<u8>| {
        signed[frame] = 0xa7;
        signed.drain(order..names);
    };
    assert_eq!(changed(&without_order), Err(NotAnEntry), "no order");
    let without_names = |signed: &mut Vec<u8>| {
        signed[frame] = 0xa7;
        signed.truncate(names);
    };
    assert_eq!(
        changed(&without_names),
        Err(NotAnEntry),
        "no field of names"
    );
    let twice = |signed: &mut Vec<u8>| {
        signed[frame] = 0xa9;
        signed.splice(names..names, bytes("07 82 07 id:02"));
    };
    assert_eq!(changed(&twice), Err(NotAnEntry), "two orders");
    assert_eq!(
        changed(&|signed| signed.push(0)),
        Err(NotAnEntry),
        "a byte behind it"
    );
    for end in 0..good.len() {
        assert_eq!(read(&good[..end]), Err(NotAnEntry), "only {end} bytes");
    }
    let other = [&b"azlin-space-log-v1\0"[..], &good[frame..]].concat();
    assert_eq!(read(&other), Err(NotAnEntry), "the name of another format");
}

/// Whatever a server sends: either it is no entry, or it is the one form of the entry that a device reads from it.
/// An entry with two forms would have two hashes, and two devices would have two logs with the same orders.
#[test]
fn bytes_that_are_read_are_the_bytes_that_are_written() {
    let mut rng = Rng::new(0x5EED_C0DE);
    let mut read_again = 0u32;
    for op in one_of_every_op() {
        let name = op.name();
        let signed = entry_bytes(&entry_with(Signer::Device(device(1)), op)).expect("short");
        let frame = b"azlin-team-log-v1\0".len();
        for _ in 0..200 {
            let mut changed = signed.clone();
            // The keys fill most of a long entry, and the form is at its two ends.
            let near = (changed.len() - frame).min(160);
            let reach = [near, changed.len() - frame][rng.next_u64() as usize % 2];
            let place = frame + rng.next_u64() as usize % reach;
            changed[place] ^= 1 << (rng.next_u64() % 8);
            if let Ok(entry) = read(&changed) {
                read_again += 1;
                assert_eq!(entry_bytes(&entry), Ok(changed), "{name}, byte {place}");
            }
        }
    }
    // A changed id or hash is another entry, so a good part of the changes is read.
    assert!(
        read_again > 500,
        "only {read_again} of the changed entries are read"
    );
}

/// An entry of 64 KiB is written and read, one byte more is not.
#[test]
fn an_entry_ends_at_its_limit() {
    assert_eq!(ByteCount::new(u64::from(MOST_BYTES)), PREIMAGE_MAX);
    let with_body = |len: usize| {
        let name = AppName::new("notes").expect("a name");
        let body = vec![0; len];
        entry_with(Signer::Device(device(1)), Op::App { name, body })
    };
    let around = entry_bytes(&with_body(60_000)).expect("short").len() - 60_000;
    let most = PREIMAGE_MAX.get() as usize - around;
    let signed = entry_bytes(&with_body(most)).expect("exactly the limit");
    assert_eq!(ByteCount::of_len(signed.len()), PREIMAGE_MAX);
    assert_eq!(read(&signed), Ok(with_body(most)));
    assert_eq!(entry_bytes(&with_body(most + 1)), Err(TooLong));
}

/// The reader makes the entry from the signed bytes alone. What travels beside them is kept as it came, for the
/// check that is next.
#[test]
fn a_sent_entry_says_what_its_signed_bytes_say() {
    let mut entry = entry_with(Signer::PaymentsKey, Op::AccountDelete);
    entry.names = Some(hash(4));
    let signed = entry_bytes(&entry).expect("short");
    let sent = SentEntry {
        entry: signed.clone(),
        signatures: vec![1, 2],
        cosigners: Vec::new(),
        passkeys: Vec::new(),
        names: Some(vec![3]),
    };
    let raw = read_entry(sent.clone()).expect("an entry");
    assert_eq!(raw.account, account());
    assert_eq!((raw.seq, raw.prev), (ChainSeq::new(5), hash(9)));
    assert_eq!((raw.at, raw.epoch), (at(1_000), RestoreEpoch::ZERO));
    assert_eq!(
        (raw.signer, raw.op),
        (Signer::PaymentsKey, Op::AccountDelete)
    );
    assert_eq!(raw.hash, entry_hash(&signed));
    assert_eq!((raw.preimage, raw.sig), (signed, vec![1, 2]));
    assert_eq!((raw.names, raw.sealed), (Some(hash(4)), Some(vec![3])));
    let without_a_name = SentEntry {
        entry: canonical_of(&sent.entry).expect("signed bytes").to_vec(),
        ..sent
    };
    assert_eq!(read_entry(without_a_name).err(), Some(NotAnEntry));
}

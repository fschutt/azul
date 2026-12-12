use super::*;

use crate::algs::{BLAKE3_256, SHA256, SHA384, SHA512};
use crate::testkit::FakeHasher;

fn hid(n: u8) -> HashId {
    HashId {
        alg: SHA384,
        digest: vec![n; 48],
    }
}

fn oref(n: u8, index: u32) -> OpRef {
    OpRef {
        pack: hid(n),
        index,
    }
}

fn create_op(title: &str) -> Op {
    Op::Create {
        title: title.to_string(),
        body: String::from("it crashes"),
        number: Some(412),
        nonce: vec![1, 2, 3],
        pull: None,
    }
}

fn pack(ops: Vec<Op>) -> Pack {
    Pack {
        kind: EntityKind::Issue,
        entity: None,
        author: String::from("import:github.com:1001"),
        lamport: 1_700_000_000_000,
        parents: Vec::new(),
        ops,
        source: None,
    }
}

fn anchor() -> Anchor {
    Anchor {
        commit: String::from("a1b2c3d"),
        path: String::from("src/main.rs"),
        side: Side::New,
        start_line: Some(10),
        end_line: Some(12),
        context: vec![String::from("fn main() {"), String::from("    run();")],
    }
}

/// One op of every kind.
fn every_op() -> Vec<Op> {
    vec![
        Op::Create {
            title: String::from("Window flickers"),
            body: String::from("on resize"),
            number: Some(7),
            nonce: vec![9, 9],
            pull: Some(PullInfo {
                base: String::from("main"),
                head: String::from("fix"),
                head_sha: Some(String::from("deadbeef")),
                draft: true,
            }),
        },
        Op::Comment {
            body: String::from("same here"),
            reply_to: Some(oref(3, 1)),
        },
        Op::Edit {
            target: Target::Body,
            text: String::from("edited"),
        },
        Op::Edit {
            target: Target::Op(oref(4, 0)),
            text: String::from("edited comment"),
        },
        Op::Delete {
            target: Target::Op(oref(5, 2)),
        },
        Op::SetTitle(String::from("New title")),
        Op::SetState {
            state: ItemState::Closed,
            reason: Some(String::from("completed")),
        },
        Op::SetState {
            state: ItemState::Merged,
            reason: None,
        },
        Op::Label {
            name: String::from("bug"),
            add: true,
        },
        Op::Assignee {
            who: String::from("import:github.com:5"),
            add: false,
        },
        Op::Milestone(Some(String::from("v1"))),
        Op::Milestone(None),
        Op::React {
            target: Target::Body,
            content: String::from("+1"),
            add: true,
        },
        Op::Review {
            state: ReviewState::ChangesRequested,
            body: String::from("please fix"),
            commit: Some(String::from("abc123")),
        },
        Op::Thread {
            anchor: anchor(),
            body: String::from("why?"),
        },
        Op::Resolve {
            thread: oref(6, 0),
            resolved: true,
        },
        Op::Link {
            kind: LinkKind::Closes,
            to: String::from("#12"),
            add: true,
        },
        Op::Attach {
            name: String::from("log.txt"),
            mime: String::from("text/plain"),
            size: 1234,
            digest: Some(hid(8)),
            url: Some(String::from("https://example.test/log.txt")),
        },
        Op::Lock {
            locked: true,
            reason: Some(String::from("heated")),
        },
        Op::Draft(false),
        Op::Head(String::from("0123abcd")),
        Op::Number(99),
        Op::Branches {
            base: String::from("main"),
            head: String::from("topic"),
        },
    ]
}

#[test]
fn every_op_survives_a_round_trip() {
    let mut p = pack(every_op());
    p.entity = Some(hid(1));
    p.parents = vec![hid(2), hid(3)];
    p.source = Some(Source {
        forge: String::from("github"),
        host: String::from("github.com"),
        remote_id: String::from("IC_kwDOA"),
        updated_at: 1_700_000_123_456,
    });
    let bytes = p.encode().unwrap();
    let back = Pack::decode(&bytes).unwrap();
    assert_eq!(back, p);
}

#[test]
fn every_op_has_its_own_code() {
    let mut codes: Vec<u64> = every_op().iter().map(Op::code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes, (1..=20).collect::<Vec<u64>>());
}

#[test]
fn the_same_pack_is_the_same_bytes() {
    let mut a = pack(vec![create_op("T")]);
    a.parents = vec![hid(9), hid(2), hid(5)];
    let mut b = a.clone();
    b.parents = vec![hid(5), hid(9), hid(2), hid(2)];
    assert_eq!(a.encode().unwrap(), b.encode().unwrap());
}

#[test]
fn the_order_of_ops_is_kept() {
    let a = pack(vec![
        Op::SetTitle(String::from("one")),
        Op::SetTitle(String::from("two")),
    ]);
    let back = Pack::decode(&a.encode().unwrap()).unwrap();
    assert_eq!(back.ops, a.ops);
    let mut swapped = a.clone();
    swapped.ops.reverse();
    assert_ne!(a.encode().unwrap(), swapped.encode().unwrap());
}

#[test]
fn a_pack_with_a_different_field_is_a_different_pack() {
    let a = pack(vec![create_op("T")]);
    let mut b = a.clone();
    b.lamport += 1;
    let h = FakeHasher::new();
    let ia = seal(a, &h, None).unwrap().id;
    let ib = seal(b, &h, None).unwrap().id;
    assert_ne!(ia, ib);
}

fn raw_pack(
    format: u64,
    extra_pack_keys: &[(u64, Value)],
    ops: Vec<Value>,
    crit: &[u64],
) -> Vec<u8> {
    let mut b = IntMapBuilder::new()
        .put(1, Value::Uint(format))
        .put(2, Value::Uint(1))
        .put(4, Value::Text(String::from("someone")))
        .put(5, Value::Uint(5))
        .put(6, Value::Array(Vec::new()))
        .put(7, Value::Array(ops));
    for (k, v) in extra_pack_keys {
        b = b.put(*k, v.clone());
    }
    if !crit.is_empty() {
        b = b.crit(crit);
    }
    encode(&b.build().unwrap(), &Limits::OBJECT).unwrap()
}

fn raw_op(code: u64, extra: &[(u64, Value)], crit: &[u64]) -> Value {
    let mut b = IntMapBuilder::new().put(1, Value::Uint(code));
    for (k, v) in extra {
        b = b.put(*k, v.clone());
    }
    if !crit.is_empty() {
        b = b.crit(crit);
    }
    b.build().unwrap()
}

#[test]
fn garbage_is_refused_with_a_code_not_a_panic() {
    for bytes in [
        &b""[..],
        &b"\xff"[..],
        &b"{\"json\": true}"[..],
        &[0x18, 0x01][..],
    ] {
        let err = Pack::decode(bytes).unwrap_err();
        assert!(matches!(err, OpsError::Decode(_)), "{err:?}");
        assert_eq!(err.code(), "ops-decode");
    }
}

#[test]
fn a_format_number_this_build_does_not_read_is_refused() {
    let bytes = raw_pack(
        2,
        &[],
        vec![raw_op(C_NUMBER, &[(2, Value::Uint(1))], &[])],
        &[],
    );
    assert_eq!(Pack::decode(&bytes).unwrap_err(), OpsError::Format(2));
}

#[test]
fn a_pack_without_ops_or_author_is_refused() {
    let none = pack(Vec::new());
    assert_eq!(none.encode().unwrap_err(), OpsError::Empty("ops"));
    let mut nobody = pack(vec![Op::Number(1)]);
    nobody.author.clear();
    assert_eq!(nobody.encode().unwrap_err(), OpsError::Empty("author"));
    let bytes = raw_pack(1, &[], Vec::new(), &[]);
    assert_eq!(Pack::decode(&bytes).unwrap_err(), OpsError::Empty("ops"));
}

#[test]
fn an_unknown_op_is_kept_and_written_again_byte_for_byte() {
    let ops = vec![
        raw_op(C_NUMBER, &[(2, Value::Uint(3))], &[]),
        raw_op(
            99,
            &[
                (2, Value::Text(String::from("future"))),
                (7, Value::Bool(true)),
            ],
            &[],
        ),
    ];
    let bytes = raw_pack(1, &[], ops, &[]);
    let p = Pack::decode(&bytes).unwrap();
    assert!(matches!(p.ops.get(1), Some(Op::Unknown { code: 99, .. })));
    assert_eq!(p.encode().unwrap(), bytes);
}

#[test]
fn an_unknown_key_that_is_not_critical_is_ignored() {
    let ops = vec![raw_op(
        C_NUMBER,
        &[
            (2, Value::Uint(3)),
            (40, Value::Text(String::from("later"))),
        ],
        &[],
    )];
    let bytes = raw_pack(1, &[(30, Value::Uint(1))], ops, &[]);
    let p = Pack::decode(&bytes).unwrap();
    assert_eq!(p.ops, vec![Op::Number(3)]);
}

#[test]
fn an_unknown_critical_key_refuses_the_pack_with_its_number() {
    let ops = vec![raw_op(
        C_NUMBER,
        &[(2, Value::Uint(3)), (40, Value::Uint(1))],
        &[40],
    )];
    let bytes = raw_pack(1, &[], ops, &[]);
    assert_eq!(
        Pack::decode(&bytes).unwrap_err(),
        OpsError::Shape(ShapeError::CritUnknown(40))
    );
    let bytes = raw_pack(
        1,
        &[(31, Value::Uint(1))],
        vec![raw_op(C_NUMBER, &[(2, Value::Uint(3))], &[])],
        &[31],
    );
    assert_eq!(
        Pack::decode(&bytes).unwrap_err(),
        OpsError::Shape(ShapeError::CritUnknown(31))
    );
}

#[test]
fn an_unknown_state_code_is_refused() {
    let ops = vec![raw_op(C_SET_STATE, &[(2, Value::Uint(9))], &[])];
    let bytes = raw_pack(1, &[], ops, &[]);
    assert_eq!(
        Pack::decode(&bytes).unwrap_err(),
        OpsError::BadCode {
            what: "state",
            code: 9
        }
    );
}

#[test]
fn a_wrong_type_is_a_shape_error() {
    let ops = vec![raw_op(C_SET_TITLE, &[(2, Value::Uint(5))], &[])];
    let bytes = raw_pack(1, &[], ops, &[]);
    assert_eq!(
        Pack::decode(&bytes).unwrap_err(),
        OpsError::Shape(ShapeError::WrongType(2))
    );
}

#[test]
fn a_hash_that_is_not_a_pair_is_refused() {
    let ops = vec![raw_op(
        C_EDIT,
        &[
            (2, Value::Array(vec![Value::Uint(33)])),
            (3, Value::Text(String::new())),
        ],
        &[],
    )];
    let bytes = raw_pack(1, &[], ops, &[]);
    assert_eq!(Pack::decode(&bytes).unwrap_err(), OpsError::BadHash);
}

#[test]
fn a_new_pack_gets_a_sha384_id_by_default() {
    let h = FakeHasher::new();
    let s = seal(pack(vec![create_op("T")]), &h, None).unwrap();
    assert_eq!(s.id.alg, SHA384);
    assert_eq!(s.id.digest.len(), 48);
    assert!(s.id.well_formed());
    assert_eq!(h.digest(SHA384, &s.bytes), Some(s.id.digest.clone()));
}

#[test]
fn a_hash_that_is_not_for_ids_is_refused_for_a_new_pack() {
    let h = FakeHasher::new();
    let err = seal(pack(vec![create_op("T")]), &h, Some(SHA256)).unwrap_err();
    assert_eq!(err, OpsError::HashNotForIds(SHA256));
    let err = seal(pack(vec![create_op("T")]), &h, Some(BLAKE3_256)).unwrap_err();
    assert_eq!(err, OpsError::HashNotForIds(BLAKE3_256));
    let ok = seal(pack(vec![create_op("T")]), &h, Some(SHA512)).unwrap();
    assert_eq!(ok.id.digest.len(), 64);
}

#[test]
fn a_hasher_that_lacks_the_hash_is_a_diagnostic() {
    let h = FakeHasher::only(&[SHA512]);
    let err = seal(pack(vec![create_op("T")]), &h, None).unwrap_err();
    assert_eq!(err, OpsError::HashUnknown(SHA384));
    assert_eq!(err.code(), "ops-hash-unknown");
}

#[test]
fn a_pack_file_is_checked_against_its_id() {
    let h = FakeHasher::new();
    let s = seal(pack(vec![create_op("aaaa")]), &h, None).unwrap();
    let opened = open(&s.bytes, &s.id, &h).unwrap();
    assert!(opened.verified);
    assert_eq!(opened.sealed, s);

    // Same length, still valid CBOR, other content.
    let mut tampered = s.bytes.clone();
    let at = tampered.windows(4).position(|w| w == b"aaaa").unwrap();
    for b in tampered.iter_mut().skip(at).take(4) {
        *b = b'b';
    }
    assert!(Pack::decode(&tampered).is_ok());
    assert_eq!(
        open(&tampered, &s.id, &h).unwrap_err(),
        OpsError::IdMismatch
    );
}

#[test]
fn a_pack_whose_hash_this_build_cannot_compute_is_kept_not_verified() {
    let h = FakeHasher::new();
    let s = seal(pack(vec![create_op("T")]), &h, None).unwrap();
    let nothing = FakeHasher::only(&[]);
    let opened = open(&s.bytes, &s.id, &nothing).unwrap();
    assert!(!opened.verified);
    assert_eq!(opened.sealed.pack, s.pack);
    assert_eq!(opened.sealed.id, s.id);
}

#[test]
fn an_id_has_a_text_form_that_reads_back() {
    let id = HashId {
        alg: SHA384,
        digest: (0..48).collect(),
    };
    let text = id_text(&id);
    assert!(text.starts_with("33."));
    assert_eq!(text.len(), 3 + 96);
    assert_eq!(parse_id_text(&text), Some(id.clone()));
    assert_eq!(parse_pack_file_name(&pack_file_name(&id)), Some(id.clone()));
    assert_eq!(short_id(&id), "00010");
    assert_eq!(shard_name(&id), "00");
    assert_eq!(shard_of(&id), 0);
}

#[test]
fn odd_id_text_is_none_not_a_panic() {
    for text in [
        "", "33", "33.", ".ab", "x.ab", "33.abc", "33.zz", "33.AB", "70000.ab", "-1.ab", "33.ab.cd",
    ] {
        assert_eq!(parse_id_text(text), None, "{text:?}");
    }
    assert_eq!(parse_pack_file_name("33.ab"), None);
    assert_eq!(parse_pack_file_name("33.ab.cbor.bak"), None);
    let long = format!("33.{}", "ab".repeat(MAX_DIGEST_BYTES + 1));
    assert_eq!(parse_id_text(&long), None);
}

#[test]
fn the_shard_is_the_first_byte() {
    let id = HashId {
        alg: SHA384,
        digest: vec![0xa3, 0xf9, 0xc0],
    };
    assert_eq!(shard_of(&id), 0xa3);
    assert_eq!(shard_name(&id), "a3");
    assert_eq!(short_id(&id), "a3f9c");
    let empty = HashId {
        alg: SHA384,
        digest: Vec::new(),
    };
    assert_eq!(shard_of(&empty), 0);
}

#[test]
fn the_clock_is_past_what_was_seen_and_not_behind_the_wall_clock() {
    assert_eq!(next_lamport(100, 50), 101);
    assert_eq!(next_lamport(100, 500), 500);
    assert_eq!(next_lamport(0, 0), 1);
    assert_eq!(next_lamport(u64::MAX, 5), u64::MAX);
}

#[test]
fn a_long_text_is_cut_and_the_cut_is_said() {
    let long = "x".repeat(MAX_TITLE_LEN + 50);
    let p = pack(vec![Op::SetTitle(long)]);
    match p.encode().unwrap_err() {
        OpsError::TooLarge { what, limit, seen } => {
            assert_eq!(what, "title");
            assert_eq!(limit, MAX_TITLE_LEN as u64);
            assert_eq!(seen, (MAX_TITLE_LEN + 50) as u64);
        }
        other => panic!("{other:?}"),
    }
    let (capped, notes) = p.capped();
    assert_eq!(notes.0.len(), 1);
    assert!(capped.encode().is_ok());
    assert!(matches!(capped.ops.first(), Some(Op::SetTitle(t)) if t.len() == MAX_TITLE_LEN));
}

#[test]
fn a_cut_never_splits_a_character() {
    // Two-byte characters: the cut at an odd byte count must back up.
    let long = format!("a{}", "é".repeat(MAX_TITLE_LEN));
    let (capped, notes) = pack(vec![Op::SetTitle(long)]).capped();
    assert_eq!(notes.0.len(), 1);
    match capped.ops.first() {
        Some(Op::SetTitle(t)) => {
            assert_eq!(t.len(), MAX_TITLE_LEN - 1);
            assert!(t.starts_with('a'));
            assert!(t.chars().skip(1).all(|c| c == 'é'));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn too_many_ops_are_cut_with_a_note() {
    let ops = vec![Op::Number(1); MAX_OPS_PER_PACK + 3];
    let p = pack(ops);
    assert!(matches!(
        p.encode().unwrap_err(),
        OpsError::TooLarge { what: "ops", .. }
    ));
    let (capped, notes) = p.capped();
    assert_eq!(capped.ops.len(), MAX_OPS_PER_PACK);
    assert_eq!(notes.0.len(), 1);
}

#[test]
fn a_long_anchor_context_is_cut() {
    let mut a = anchor();
    a.context = (0..MAX_CONTEXT_LINES + 5)
        .map(|i| format!("line {i}"))
        .collect();
    a.context.insert(0, "y".repeat(MAX_CONTEXT_LINE_LEN + 1));
    let (capped, notes) = pack(vec![Op::Thread {
        anchor: a,
        body: String::new(),
    }])
    .capped();
    assert_eq!(notes.0.len(), 2);
    assert!(capped.check().is_ok());
}

#[test]
fn a_body_of_a_megabyte_still_fits() {
    let body = "b".repeat(MAX_BODY_LEN);
    let p = pack(vec![Op::Comment {
        body,
        reply_to: None,
    }]);
    let back = Pack::decode(&p.encode().unwrap()).unwrap();
    assert_eq!(back, p);
}

#[test]
fn the_error_codes_are_distinct_and_the_messages_are_not_empty() {
    let errors = [
        OpsError::Decode(DecodeError::Truncated),
        OpsError::Shape(ShapeError::Missing(1)),
        OpsError::Map(MapError::DuplicateKey),
        OpsError::Encode(EncodeError::InputTooLarge),
        OpsError::Format(2),
        OpsError::BadCode {
            what: "state",
            code: 9,
        },
        OpsError::TooLarge {
            what: "title",
            limit: 1,
            seen: 2,
        },
        OpsError::Empty("ops"),
        OpsError::BadHash,
        OpsError::HashNotForIds(SHA256),
        OpsError::HashUnknown(SHA256),
        OpsError::IdMismatch,
    ];
    let mut codes: Vec<&str> = errors.iter().map(OpsError::code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), errors.len());
    assert!(errors.iter().all(|e| !e.to_string().is_empty()));
}

#[test]
fn the_fake_hasher_has_the_right_lengths_and_tells_inputs_apart() {
    let h = FakeHasher::new();
    for (alg, len) in [(SHA256, 32), (SHA384, 48), (SHA512, 64)] {
        let a = h.digest(alg, b"one").unwrap();
        let b = h.digest(alg, b"two").unwrap();
        assert_eq!(a.len(), len);
        assert_ne!(a, b);
        assert_eq!(a, h.digest(alg, b"one").unwrap());
    }
    assert_ne!(
        h.digest(SHA256, b"x").unwrap(),
        h.digest(SHA384, b"x").unwrap()[..32].to_vec()
    );
    assert_eq!(h.digest(BLAKE3_256, b"x"), None);
}

//! Contract 4's tables (planning/architecture.md 2.5, 4.1, 5.12): the constants of `azlin_contract::{native,
//! dbtokens, links, signed}` against themselves and against the golden tables in `fixtures/c4/*.json`, and
//! the digest of the fixtures.
//!
//! The fixtures are written from the constants (`AZ_BLESS=1 cargo test -p azlin-contract c4`), so a
//! constant that changes without its fixture fails here, and the fixture changes the digest the services
//! pin (`iso/AZUL_CONTRACT`). That the constants are what the plan's own tables say is azlin-proto's
//! `contract4` doc-table tests' job: the plan is a file of the private repository.

use std::collections::BTreeSet;
use std::path::PathBuf;

use azlin_contract::dbtokens::{
    access, Access, Auth, Database, DbDescriptor, DescriptorDocument, DescriptorType, Grant,
    NodeToken, Principal, Roots, TokenScope, Writer, ACCESS, DB_TABLE, MAX_FALLBACKS,
};
use azlin_contract::links::{
    LinkAudience, LinkGroup, LinkKind, LinkNotify, LinkRights, Strength, LINK_OPTIONS,
};
use azlin_contract::native::{
    FrameError, LimitId, LimitValue, RequestFrame, RequestPrefix, ResponseFrame, ResponsePrefix,
    Status, StatusClass, Verb, VerbRange, FEATURES_KNOWN, FLAGS_KNOWN, FLAG_ZERO_RTT, FREED_VERBS,
    REQUEST_HEADER_MAX_BYTES, REQUEST_LAYOUT, REQUEST_PREFIX_BYTES, RESERVED_RANGE,
    RESPONSE_LAYOUT, RESPONSE_PREFIX_BYTES, RETRY_ATTEMPTS,
};
use azlin_contract::signed::{DomainSource, SignedDomain, SIGNED_DOMAINS};
use azlin_contract::{digest_of, fixture, fixtures_digest, CONTRACT_VERSION, FIXTURES};
use serde_json::Value;

// ---- the writer of the fixtures --------------------------------------------------------------------

enum J {
    Str(String),
    Num(u64),
    Arr(Vec<J>),
    Obj(Vec<(&'static str, J)>),
}

fn s(text: &str) -> J {
    J::Str(text.to_string())
}

fn render(j: &J, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth + 1);
    let end = "  ".repeat(depth);
    match j {
        J::Str(t) => out.push_str(&serde_json::to_string(t).expect("a string")),
        J::Num(n) => out.push_str(&n.to_string()),
        J::Arr(items) if items.iter().all(|i| matches!(i, J::Str(_) | J::Num(_))) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                render(item, depth + 1, out);
            }
            out.push(']');
        }
        J::Arr(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad);
                render(item, depth + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&end);
            out.push(']');
        }
        J::Obj(fields) => {
            out.push_str("{\n");
            for (i, (name, value)) in fields.iter().enumerate() {
                out.push_str(&pad);
                out.push_str(&serde_json::to_string(name).expect("a name"));
                out.push_str(": ");
                render(value, depth + 1, out);
                out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
            }
            out.push_str(&end);
            out.push('}');
        }
    }
}

fn blessing() -> bool {
    std::env::var("AZ_BLESS").is_ok_and(|v| v == "1")
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

fn table(name: &str, header: &[&str], rows: Vec<Vec<String>>) -> J {
    J::Obj(vec![
        ("name", s(name)),
        ("header", J::Arr(header.iter().map(|h| s(h)).collect())),
        (
            "rows",
            J::Arr(
                rows.into_iter()
                    .map(|r| J::Arr(r.into_iter().map(J::Str).collect()))
                    .collect(),
            ),
        ),
    ])
}

/// A family's fixture: written when blessing, else held byte for byte to the one compiled into the crate.
/// `extra` are further top-level keys (`documents`, `frames`).
fn check(family: &str, section: &str, tables: Vec<J>, extra: Vec<(&'static str, J)>) {
    let mut fields = vec![
        ("contract", J::Num(4)),
        ("family", s(family)),
        ("section", s(section)),
        ("tables", J::Arr(tables)),
    ];
    fields.extend(extra);
    let mut text = String::new();
    render(&J::Obj(fields), 0, &mut text);
    text.push('\n');
    let file = format!("c4/{family}.json");
    if blessing() {
        let path = fixtures_dir().join(&file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("creates c4/");
        std::fs::write(&path, text).expect("writes the fixture");
        return;
    }
    let committed = fixture(&file).unwrap_or_else(|| panic!("{file} is not in FIXTURES"));
    if committed != text {
        let first = committed
            .lines()
            .zip(text.lines())
            .position(|(a, b)| a != b)
            .map_or_else(|| "the lengths".to_string(), |i| format!("line {}", i + 1));
        panic!(
            "{file} is not what the constants say (first difference: {first}): the contract changed; \
             AZ_BLESS=1 cargo test -p azlin-contract c4 writes it, and the pin and the digest move with it"
        );
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|i| (*i).to_string()).collect()
}

// ---- 2.5: the protocol ---------------------------------------------------------------------------

#[test]
fn the_verbs_are_numbered_by_range_and_position_and_found_by_both_number_and_name() {
    assert_eq!(Verb::ALL.len(), 59);
    let mut per_range: Vec<(u8, u16)> = Vec::new();
    for v in Verb::ALL {
        assert_eq!(Verb::from_number(v.number()), Some(*v), "{}", v.name());
        assert_eq!(Verb::from_name(v.name()), Some(*v), "{}", v.name());
        assert_eq!(
            u8::try_from(v.number() >> 8),
            Ok(v.range().number()),
            "{}: the range",
            v.name()
        );
        let position = v.number() & 0xff;
        assert_ne!(
            position,
            0,
            "{}: position 0 is no verb, an all-zero frame is none",
            v.name()
        );
        // A range's row is counted 1, 2, 3 ... in order. Only a number whose verb went is left out.
        let last = per_range
            .iter()
            .filter(|(r, _)| *r == v.range().number())
            .map(|(_, position)| *position)
            .max()
            .unwrap_or(0);
        let start = u16::from(v.range().number()) << 8;
        for left_out in last + 1..position {
            assert!(
                FREED_VERBS.contains(&(start | left_out)),
                "{}: nobody had the number {:#06x} before it",
                v.name(),
                start | left_out
            );
        }
        assert!(position > last, "{}: the positions rise", v.name());
        per_range.push((v.range().number(), position));
    }
    let numbers: BTreeSet<u16> = Verb::ALL.iter().map(|v| v.number()).collect();
    let names: BTreeSet<&str> = Verb::ALL.iter().map(|v| v.name()).collect();
    assert_eq!(numbers.len(), Verb::ALL.len(), "two verbs share a number");
    assert_eq!(names.len(), Verb::ALL.len(), "two verbs share a name");
    // the ranges: in order, 0x06 reserved, and the rows of the verbs follow the ranges
    let ranges: Vec<u8> = VerbRange::ALL.iter().map(|r| r.number()).collect();
    assert_eq!(ranges, [0, 1, 2, 3, 4, 5, 7]);
    assert!(!ranges.contains(&RESERVED_RANGE));
    assert!(
        Verb::ALL.windows(2).all(|w| w[0].number() < w[1].number()),
        "the verbs are in the plan's order"
    );
    for n in [
        0x0000u16, 0x000f, 0x010b, 0x020f, 0x030d, 0x0406, 0x0505, 0x0600, 0x0601, 0x0704, 0x0801,
        0xffff,
    ] {
        assert_eq!(Verb::from_number(n), None, "{n:#06x}");
    }
    // A number that was free again would let an old program be understood as something else.
    for n in FREED_VERBS {
        assert_eq!(Verb::from_number(*n), None, "{n:#06x} had a verb once");
    }
    assert_eq!(FREED_VERBS, [0x0007, 0x0009, 0x0404]);
    assert_eq!(Verb::from_name("Hello"), None);
    assert_eq!(Verb::from_name(""), None);
    // the sentences the plan makes about verbs
    assert!(Verb::ShardPut.allows_zero_rtt() && !Verb::HeadSet.allows_zero_rtt());
}

/// A write that stood here would be reported as "nothing happened" when its answer gets lost. So whoever adds a verb to these says it twice.
#[test]
fn the_verbs_that_only_read_are_these() {
    let reads: Vec<Verb> = Verb::ALL
        .iter()
        .copied()
        .filter(|verb| verb.only_reads())
        .collect();
    let names: Vec<&str> = reads.iter().map(|verb| verb.name()).collect();
    assert_eq!(
        names,
        [
            "ping",
            "map_get",
            "price_list",
            "restore_get",
            "object_get",
            "object_locate",
            "object_list",
            "head_get",
            "head_list",
            "space_key_get",
            "log_get",
            "space_chain_get",
            "space_list",
            "link_list",
            "inbox_list",
            "team_log_get",
            "member_get",
            "object_verify",
            "lock_get",
            "replica_status",
        ]
    );
}

#[test]
fn the_statuses_are_numbered_by_position_and_every_one_has_a_class_but_ok() {
    assert_eq!(Status::ALL.len(), 16);
    for (i, st) in Status::ALL.iter().enumerate() {
        assert_eq!(
            usize::from(st.number()),
            i,
            "{}: the number is the position",
            st.name()
        );
        assert_eq!(Status::from_number(st.number()), Some(*st));
        assert_eq!(Status::from_name(st.name()), Some(*st));
        assert_eq!(
            st.class().is_none(),
            *st == Status::Ok,
            "{}: only ok has no class",
            st.name()
        );
    }
    assert_eq!(Status::from_number(16), None);
    assert_eq!(Status::from_name("OK"), None);
    assert_eq!(StatusClass::NAMES, ["fatal", "retry", "elsewhere", "after"]);
    // every limit's refusal is a status the client can act on
    for id in LimitId::ALL {
        if let Some(st) = id.at_limit() {
            assert!(
                st.class().is_some(),
                "{}: refused with {}",
                id.doc_label(),
                st.name()
            );
        }
    }
    assert_eq!(RETRY_ATTEMPTS, 5);
}

#[test]
fn the_limits_have_distinct_names_and_the_defaults_the_plan_lists() {
    assert_eq!(LimitId::ALL.len(), 11);
    let wire: BTreeSet<&str> = LimitId::ALL.iter().map(|l| l.wire_name()).collect();
    let labels: BTreeSet<&str> = LimitId::ALL.iter().map(|l| l.doc_label()).collect();
    assert_eq!(wire.len(), 11);
    assert_eq!(labels.len(), 11);
    assert_eq!(
        LimitId::ConnectionsPerNode.default_value(),
        LimitValue::Count(100_000)
    );
    assert_eq!(
        LimitId::RequestHeader.default_value(),
        LimitValue::Bytes(16 * 1024)
    );
    assert_eq!(
        LimitId::LogAppendRecord.default_value(),
        LimitValue::Bytes(64 * 1024)
    );
    assert_eq!(
        LimitId::UncompactedLogBytesPerAccount.default_value(),
        LimitValue::Bytes(2 << 30)
    );
    assert_eq!(
        LimitId::BytesInFlightPerConnection.default_value(),
        LimitValue::PathBound {
            max_bytes: 64 << 20
        }
    );
    assert_eq!(
        LimitId::QueuedEventsPerWatcher.default_value(),
        LimitValue::OnePerSpaceKind
    );
}

#[test]
fn the_frame_constants_are_the_plans_layouts() {
    assert_eq!(REQUEST_PREFIX_BYTES, 2 + 2 + 4);
    assert_eq!(RESPONSE_PREFIX_BYTES, 2 + 4);
    // Bit 0 said once that a question may be sent again. Every question may, so the bit says nothing and is refused.
    assert_eq!((FLAGS_KNOWN, FLAG_ZERO_RTT), (0x0002, 0x0002));
    assert!(REQUEST_LAYOUT.starts_with("u16 verb | u16 flags | u32 header length"));
    assert!(RESPONSE_LAYOUT.starts_with("u16 status | u32 header length"));
}

fn native_tables() -> Vec<J> {
    let verbs = Verb::ALL
        .iter()
        .map(|v| {
            vec![
                format!("0x{:04x}", v.number()),
                v.name().to_string(),
                format!("0x{:02x} {}", v.range().number(), v.range().name()),
                (v.number() & 0xff).to_string(),
            ]
        })
        .collect();
    let statuses = Status::ALL
        .iter()
        .map(|st| {
            vec![
                st.number().to_string(),
                st.name().to_string(),
                st.class().map_or("-", |c| c.name()).to_string(),
            ]
        })
        .collect();
    let limits = LimitId::ALL
        .iter()
        .map(|id| {
            let default = match id.default_value() {
                LimitValue::Count(n) => format!("count {n}"),
                LimitValue::Bytes(n) => format!("bytes {n}"),
                LimitValue::PathBound { max_bytes } => {
                    format!("path-bound, at most bytes {max_bytes}")
                }
                LimitValue::OnePerSpaceKind => "one per (space, kind)".to_string(),
            };
            vec![
                id.wire_name().to_string(),
                id.doc_label().to_string(),
                default,
                id.at_limit().map_or("-", |st| st.name()).to_string(),
            ]
        })
        .collect();
    vec![
        table("verbs", &["number", "name", "range", "position"], verbs),
        table("statuses", &["number", "name", "class"], statuses),
        table(
            "limits",
            &["name", "label", "default", "at_the_limit"],
            limits,
        ),
        table(
            "flags",
            &["bit", "name"],
            vec![vec![format!("0x{FLAG_ZERO_RTT:04x}"), "zero_rtt".into()]],
        ),
        table(
            "framing",
            &["frame", "layout", "byte order", "prefix bytes"],
            vec![
                vec![
                    "request".into(),
                    REQUEST_LAYOUT.into(),
                    "big-endian".into(),
                    REQUEST_PREFIX_BYTES.to_string(),
                ],
                vec![
                    "response".into(),
                    RESPONSE_LAYOUT.into(),
                    "big-endian".into(),
                    RESPONSE_PREFIX_BYTES.to_string(),
                ],
            ],
        ),
        table(
            "features",
            &["name"],
            FEATURES_KNOWN
                .iter()
                .map(|f| vec![(*f).to_string()])
                .collect(),
        ),
        table(
            "retries",
            &["attempts", "backoff"],
            vec![vec![RETRY_ATTEMPTS.to_string(), "jittered".into()]],
        ),
    ]
}

#[test]
fn the_native_protocol_fixture_is_what_the_constants_say() {
    check(
        "native_protocol",
        "2.5",
        native_tables(),
        vec![("frames", frames())],
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// A golden request: its name, the hex the plan's layout gives, the verb, the flags, the header and the body.
type RequestCase = (
    &'static str,
    &'static str,
    Verb,
    u16,
    &'static [u8],
    &'static [u8],
);
/// A golden response: its name, the hex, the status, the header and the body.
type ResponseCase = (
    &'static str,
    &'static str,
    Status,
    &'static [u8],
    &'static [u8],
);

/// The golden frames: the plan's layout assembled BY HAND (the expected hex is written out, not computed),
/// each read back to its parts; and the frames that are refused, each with its error and its status.
fn frames() -> J {
    // (name, expected hex, verb, flags, header, body)
    let requests: [RequestCase; 3] = [
        ("hello", "0001000000000001a0", Verb::Hello, 0, &[0xa0], &[]),
        (
            "pack_put",
            "0101000000000004a10261786162",
            Verb::PackPut,
            0,
            &[0xa1, 0x02, 0x61, 0x78],
            b"ab",
        ),
        (
            "shard_put_zero_rtt",
            "0102000200000001a078",
            Verb::ShardPut,
            FLAG_ZERO_RTT,
            &[0xa0],
            b"x",
        ),
    ];
    let responses: [ResponseCase; 2] = [
        ("ok_empty", "000000000001a0", Status::Ok, &[0xa0], &[]),
        (
            "conflict",
            "000100000001a07a",
            Status::Conflict,
            &[0xa0],
            b"z",
        ),
    ];
    let mut out = Vec::new();
    let mut entry = |name: &str,
                     direction: &str,
                     bytes: &[u8],
                     error: Option<&'static str>,
                     status: Option<Status>| {
        let mut fields = vec![
            ("name", s(name)),
            ("direction", s(direction)),
            ("hex", J::Str(hex(bytes))),
        ];
        if let Some(e) = error {
            fields.push(("error", s(e)));
        }
        if let Some(st) = status {
            fields.push(("answer", s(st.name())));
        }
        out.push(J::Obj(fields));
    };
    for (name, want, verb, flags, header, body) in requests {
        let bytes = RequestFrame::join(verb, flags, header, body).expect("joins");
        assert_eq!(hex(&bytes), want, "{name}: the layout of the plan");
        let frame = RequestFrame::split(&bytes).expect("splits");
        assert_eq!(
            (
                frame.prefix.verb,
                frame.prefix.flags,
                frame.header,
                frame.body
            ),
            (verb, flags, header, body),
            "{name}"
        );
        assert_eq!(frame.prefix.zero_rtt(), flags & FLAG_ZERO_RTT != 0);
        entry(name, "request", &bytes, None, None);
    }
    for (name, want, status, header, body) in responses {
        let bytes = ResponseFrame::join(status, header, body).expect("joins");
        assert_eq!(hex(&bytes), want, "{name}: the layout of the plan");
        let frame = ResponseFrame::split(&bytes).expect("splits");
        assert_eq!(
            (frame.prefix.status, frame.header, frame.body),
            (status, header, body),
            "{name}"
        );
        entry(name, "response", &bytes, None, None);
    }
    let refused_requests: [(&str, &str, &str, Status); 10] = [
        (
            "verb_zero",
            "0000000000000001a0",
            "unknown_verb",
            Status::UnsupportedVerb,
        ),
        (
            "reserved_range",
            "0601000000000001a0",
            "unknown_verb",
            Status::UnsupportedVerb,
        ),
        (
            "past_the_end_of_a_row",
            "01ff000000000001a0",
            "unknown_verb",
            Status::UnsupportedVerb,
        ),
        (
            "number_of_a_verb_that_went",
            "0007000000000001a0",
            "unknown_verb",
            Status::UnsupportedVerb,
        ),
        (
            "reserved_flag_bit",
            "0001000400000001a0",
            "reserved_flags",
            Status::BadRequest,
        ),
        (
            "the_flag_that_every_question_has",
            "0101000100000001a0",
            "reserved_flags",
            Status::BadRequest,
        ),
        (
            "zero_rtt_on_pack_put",
            "0101000200000001a0",
            "zero_rtt_not_allowed",
            Status::BadRequest,
        ),
        (
            "header_over_the_limit",
            "0001000000004001",
            "header_too_long",
            Status::BadRequest,
        ),
        (
            "prefix_cut_short",
            "00010000000000",
            "truncated",
            Status::BadRequest,
        ),
        (
            "header_cut_short",
            "0001000000000005a0",
            "truncated",
            Status::BadRequest,
        ),
    ];
    for (name, bytes_hex, error, status) in refused_requests {
        let bytes = unhex(bytes_hex);
        let err = RequestFrame::split(&bytes).expect_err(name);
        assert_eq!((err.kind(), err.status()), (error, status), "{name}");
        entry(name, "request", &bytes, Some(error), Some(status));
    }
    let refused_responses: [(&str, &str, &str); 3] = [
        ("status_past_the_table", "001000000001a0", "unknown_status"),
        ("header_over_the_limit", "000000004001", "header_too_long"),
        ("prefix_cut_short", "00010000", "truncated"),
    ];
    for (name, bytes_hex, error) in refused_responses {
        let bytes = unhex(bytes_hex);
        let err = ResponseFrame::split(&bytes).expect_err(name);
        assert_eq!(err.kind(), error, "{name}");
        entry(name, "response", &bytes, Some(error), Some(err.status()));
    }
    J::Arr(out)
}

#[test]
fn the_frame_prefixes_hold_at_their_edges() {
    // exactly the header limit is a frame, one more is not (the plan: request header 16 KiB, `bad_request`)
    let at = REQUEST_HEADER_MAX_BYTES as u32;
    let ok = RequestPrefix {
        verb: Verb::Ping,
        flags: 0,
        header_len: at,
    };
    assert_eq!(RequestPrefix::parse(&ok.to_bytes()), Ok(ok));
    let over = RequestPrefix {
        verb: Verb::Ping,
        flags: 0,
        header_len: at + 1,
    };
    assert_eq!(
        RequestPrefix::parse(&over.to_bytes()),
        Err(FrameError::HeaderTooLong(at + 1))
    );
    let response = ResponsePrefix {
        status: Status::Ok,
        header_len: at,
    };
    assert_eq!(ResponsePrefix::parse(&response.to_bytes()), Ok(response));
    assert_eq!(
        ResponsePrefix::parse(
            &ResponsePrefix {
                status: Status::Ok,
                header_len: at + 1
            }
            .to_bytes()
        ),
        Err(FrameError::HeaderTooLong(at + 1))
    );
    // every verb round-trips through its prefix; every status through its prefix; every undefined flag bit is refused
    for v in Verb::ALL {
        let flags = if v.allows_zero_rtt() { FLAGS_KNOWN } else { 0 };
        let p = RequestPrefix {
            verb: *v,
            flags,
            header_len: 1,
        };
        assert_eq!(RequestPrefix::parse(&p.to_bytes()), Ok(p), "{}", v.name());
        assert_eq!(
            RequestPrefix::parse(
                &RequestPrefix {
                    flags: FLAG_ZERO_RTT,
                    ..p
                }
                .to_bytes()
            )
            .is_ok(),
            v.allows_zero_rtt(),
            "{}: 0-RTT only where a repeat is harmless",
            v.name()
        );
    }
    for st in Status::ALL {
        let p = ResponsePrefix {
            status: *st,
            header_len: 0,
        };
        assert_eq!(ResponsePrefix::parse(&p.to_bytes()), Ok(p), "{}", st.name());
    }
    for bit in (0..16).filter(|bit| *bit != 1) {
        let bytes = [
            0,
            1,
            (1u16 << bit >> 8) as u8,
            (1u16 << bit) as u8,
            0,
            0,
            0,
            1,
        ];
        assert_eq!(
            RequestPrefix::parse(&bytes),
            Err(FrameError::ReservedFlags(1 << bit)),
            "bit {bit}"
        );
    }
    // a frame whose header runs past its bytes
    assert_eq!(
        RequestFrame::split(&[0, 1, 0, 0, 0, 0, 0, 2, 0xa0]),
        Err(FrameError::Truncated)
    );
    // flags that the plan forbids cannot be joined either
    assert!(RequestFrame::join(Verb::PackPut, FLAG_ZERO_RTT, &[0xa0], &[]).is_err());
    assert!(RequestFrame::join(Verb::Ping, 0x8000, &[0xa0], &[]).is_err());
    let big = vec![0u8; REQUEST_HEADER_MAX_BYTES as usize + 1];
    assert!(RequestFrame::join(Verb::Ping, 0, &big, &[]).is_err());
}

// ---- 4.1 and 4.2: the databases and their tokens -----------------------------------------------------

#[test]
fn the_token_matrix_follows_the_enum_order_and_the_rule_of_4_1() {
    assert_eq!(ACCESS.len(), Principal::ALL.len());
    for (i, p) in Principal::ALL.iter().enumerate() {
        assert_eq!(*p as usize, i, "{p:?}");
    }
    for row in ACCESS {
        assert_eq!(row.len(), Database::ALL.len());
    }
    for (i, d) in Database::ALL.iter().enumerate() {
        assert_eq!(*d as usize, i, "{}", d.name());
    }
    // "No node ever holds a token that writes operator or payment data."
    for db in [
        Database::Ctl,
        Database::Rel,
        Database::Ops,
        Database::Accounts,
        Database::Biz,
    ] {
        for p in [Principal::Node, Principal::Watcher, Principal::HealthProber] {
            assert_ne!(
                access(p, db).token(),
                TokenScope::ReadWrite,
                "{p:?} writes {}",
                db.name()
            );
        }
    }
    // "The payments service never writes operator data."
    for db in [
        Database::Ctl,
        Database::Rel,
        Database::Ops,
        Database::Fleet,
        Database::Tele,
        Database::Bulk,
    ] {
        assert_ne!(
            access(Principal::Payments, db).token(),
            TokenScope::ReadWrite,
            "{}",
            db.name()
        );
    }
    // payer and drive stay in separate databases, each the payments service's alone to write
    for db in [Database::Accounts, Database::Biz] {
        assert_eq!(access(Principal::Payments, db), Access::ReadWrite);
        assert_eq!(access(Principal::AzCtl, db), Access::ReadOnly);
    }
    // "The one token a server holds before approval is the `fleet` token"
    for db in Database::ALL {
        let want = if *db == Database::Fleet {
            TokenScope::ReadWrite
        } else {
            TokenScope::None
        };
        assert_eq!(
            access(Principal::NewServer, *db).token(),
            want,
            "{}",
            db.name()
        );
    }
    // one row per database, and a node token that is a write exactly where the nodes are the writers
    for row in DB_TABLE {
        assert_eq!(DB_TABLE.iter().filter(|r| r.db == row.db).count(), 1);
        let node_writes = access(Principal::Node, row.db).token() == TokenScope::ReadWrite;
        assert_eq!(
            node_writes,
            row.writer == Writer::Nodes,
            "{}",
            row.db.name()
        );
        assert_eq!(
            row.node_token == NodeToken::ReadWriteOwnRows,
            node_writes,
            "{}",
            row.db.name()
        );
    }
}

fn document(entry: impl Fn(&str) -> String) -> String {
    let body: Vec<String> = Database::ALL
        .iter()
        .map(|d| format!("\"{}\": {}", d.name(), entry(d.name())))
        .collect();
    format!("{{{}}}", body.join(", "))
}

fn libsql(name: &str) -> String {
    format!(
        "{{\"type\": \"libsql\", \"url\": \"libsql://{name}.example.net\", \"access\": \"read\", \"auth\": {{\"bearer\": \"sealed-{name}\"}}, \"roots\": \"turso\", \"fallback\": [{{\"url\": \"libsql://{name}-b.example.net\", \"auth\": {{\"bearer\": \"sealed-{name}-b\"}}, \"roots\": \"turso\"}}]}}"
    )
}

fn parse(json: &str) -> Result<std::collections::BTreeMap<Database, DbDescriptor>, &'static str> {
    match serde_json::from_str::<DescriptorDocument>(json) {
        Ok(doc) => doc.validate().map_err(|e| e.kind()),
        Err(_) => Err("json"),
    }
}

const MIXED_CTL: &str = "{\"type\": \"sqld\", \"url\": \"https://db.example.net:8080\", \"access\": \"read\", \"auth\": {\"basic\": {\"user\": \"u\", \"password\": \"sealed-p\"}}, \"roots\": {\"pinned_hash\": \"ab\"}}";
const MIXED_REL: &str =
    "{\"type\": \"node-local\", \"url\": \"file:/var/lib/azlin/rel.db\", \"access\": \"read\"}";

fn mixed() -> String {
    document(|name| match name {
        "ctl" => MIXED_CTL.to_string(),
        "rel" => MIXED_REL.to_string(),
        other => libsql(other),
    })
}

#[test]
fn a_document_of_eight_descriptors_reads_and_each_part_is_typed() {
    let read = parse(&document(libsql)).expect("reads");
    assert_eq!(read.len(), 8);
    let ctl = &read[&Database::Ctl];
    assert_eq!(ctl.kind, DescriptorType::Libsql);
    assert_eq!(ctl.url, "libsql://ctl.example.net");
    assert_eq!(ctl.roots, Some(Roots::Turso));
    assert_eq!(ctl.access, Grant::Read);
    let [older] = ctl.fallback.as_slice() else {
        panic!("one fallback: {:?}", ctl.fallback);
    };
    assert_eq!(older.url, "libsql://ctl-b.example.net");
    // the token of the new address does not open the old database
    assert_eq!(older.auth, Auth::Bearer("sealed-ctl-b".into()));
    let read = parse(&mixed()).expect("reads");
    assert_eq!(read[&Database::Ctl].kind, DescriptorType::Sqld);
    assert_eq!(
        read[&Database::Ctl].roots,
        Some(Roots::PinnedHash("ab".into()))
    );
    assert_eq!(read[&Database::Rel].kind, DescriptorType::NodeLocal);
    assert!(read[&Database::Rel].auth.is_none() && read[&Database::Rel].fallback.is_empty());
}

#[test]
fn a_document_that_is_not_all_eight_typed_descriptors_is_refused() {
    let one = |db: &str, with: &str| {
        document(|name| {
            if name == db {
                with.to_string()
            } else {
                libsql(name)
            }
        })
    };
    let seven: Vec<String> = Database::ALL[..7]
        .iter()
        .map(|d| format!("\"{}\": {}", d.name(), libsql(d.name())))
        .collect();
    assert_eq!(
        parse(&format!("{{{}}}", seven.join(", "))),
        Err("missing_database")
    );
    assert_eq!(
        parse(&document(libsql).replace("\"bulk\"", "\"zzz\"")),
        Err("unknown_database")
    );
    // a name twice (serde's map would keep the last)
    let twice = document(libsql).replacen(
        "{\"ctl\":",
        "{\"ctl\": {\"type\": \"libsql\", \"url\": \"libsql://x\", \"access\": \"read\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\"}, \"ctl\":",
        1,
    );
    assert_eq!(parse(&twice), Err("json"));
    for bad in ["not json", "[]", "{\"ctl\": 1}"] {
        assert_eq!(parse(bad), Err("json"), "{bad}");
    }
    let libsql_with = |url: &str| {
        format!("{{\"type\": \"libsql\", \"url\": \"{url}\", \"access\": \"read\", \"auth\": {{\"bearer\": \"t\"}}, \"roots\": \"system\"}}")
    };
    let extra = "{\"type\": \"libsql\", \"url\": \"libsql://a\", \"access\": \"read\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\", \"extra\": 1}";
    assert_eq!(parse(&one("ctl", extra)), Err("json"));
    let postgres = "{\"type\": \"postgres\", \"url\": \"libsql://a\", \"access\": \"read\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\"}";
    assert_eq!(parse(&one("ctl", postgres)), Err("json"));
    for url in ["http://a", "libsql://", "https://", "ftp://a", "a", ""] {
        assert_eq!(
            parse(&one("ctl", &libsql_with(url))),
            Err("bad_url"),
            "{url}"
        );
    }
    assert_eq!(
        parse(&one(
            "ctl",
            "{\"type\": \"node-local\", \"url\": \"libsql://a\", \"access\": \"read\"}"
        )),
        Err("bad_url")
    );
    assert_eq!(
        parse(&one(
            "ctl",
            "{\"type\": \"node-local\", \"url\": \"file:\", \"access\": \"read\"}"
        )),
        Err("bad_url")
    );
    assert_eq!(
        parse(&one(
            "ctl",
            "{\"type\": \"libsql\", \"url\": \"libsql://a\", \"access\": \"read\", \"roots\": \"system\"}"
        )),
        Err("auth_roots")
    );
    assert_eq!(
        parse(&one(
            "ctl",
            "{\"type\": \"libsql\", \"url\": \"libsql://a\", \"access\": \"read\", \"auth\": {\"bearer\": \"t\"}}"
        )),
        Err("auth_roots")
    );
    assert_eq!(
        parse(&one(
            "ctl",
            "{\"type\": \"node-local\", \"url\": \"file:/x\", \"access\": \"read\", \"roots\": \"system\"}"
        )),
        Err("auth_roots")
    );
    assert_eq!(
        parse(&one("ctl", "{\"type\": \"libsql\", \"url\": \"libsql://a\", \"access\": \"read\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\", \"fallback\": [{\"url\": \"http://b\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\"}]}")),
        Err("bad_fallback")
    );
}

/// A server's own list: the five databases that it opens, with the access of the plan.
fn of_a_server(entry: impl Fn(&str, &str) -> Option<String>) -> String {
    let body: Vec<String> = Database::ALL
        .iter()
        .filter_map(|db| {
            let access = match access(Principal::Node, *db).token() {
                TokenScope::None => "",
                TokenScope::ReadOnly => "read",
                TokenScope::ReadWrite => "write",
            };
            entry(db.name(), access).map(|text| format!("\"{}\": {text}", db.name()))
        })
        .collect();
    format!("{{{}}}", body.join(", "))
}

fn with_access(name: &str, access: &str) -> String {
    libsql(name).replace("\"access\": \"read\"", &format!("\"access\": \"{access}\""))
}

fn planned(name: &str, access: &str) -> Option<String> {
    (!access.is_empty()).then(|| with_access(name, access))
}

#[test]
fn a_server_takes_the_databases_that_it_opens_and_no_other() {
    let read = |json: &str| {
        serde_json::from_str::<DescriptorDocument>(json)
            .expect("the form of a document")
            .for_holder(Principal::Node)
            .map_err(|e| e.kind())
    };
    let own = read(&of_a_server(planned)).expect("the plan's five");
    let names: Vec<&str> = own.keys().map(|db| db.name()).collect();
    assert_eq!(names, ["ctl", "rel", "fleet", "tele", "bulk"]);
    assert_eq!(own[&Database::Fleet].access, Grant::Write);

    let more = of_a_server(|name, access| match name {
        "accounts" => Some(with_access(name, "read")),
        _ => planned(name, access),
    });
    assert_eq!(read(&more), Err("not_for_holder"));
    let less = of_a_server(|name, access| match name {
        "fleet" => None,
        _ => planned(name, access),
    });
    assert_eq!(read(&less), Err("missing_database"));
    // `ctl` holds the keys of the servers: a list that lets one of them write there is wrong, not generous
    let writes = of_a_server(|name, access| match name {
        "ctl" => Some(with_access(name, "write")),
        _ => planned(name, access),
    });
    assert_eq!(read(&writes), Err("wrong_access"));
}

#[test]
fn the_older_addresses_are_few_and_a_file_on_the_server_has_none() {
    let older = |count: usize| {
        let one = "{\"url\": \"libsql://b\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\"}";
        format!("\"fallback\": [{}]", vec![one; count].join(", "))
    };
    let ctl = |fields: &str| {
        document(|name| match name {
            "ctl" => format!("{{\"access\": \"read\", {fields}}}"),
            _ => libsql(name),
        })
    };
    let remote = "\"type\": \"libsql\", \"url\": \"libsql://a\", \"auth\": {\"bearer\": \"t\"}, \"roots\": \"system\"";
    let most = ctl(&format!("{remote}, {}", older(MAX_FALLBACKS)));
    assert_eq!(parse(&most).map(|_| ()), Ok(()));
    let over = ctl(&format!("{remote}, {}", older(MAX_FALLBACKS + 1)));
    assert_eq!(parse(&over), Err("bad_fallback"));
    let file = "\"type\": \"node-local\", \"url\": \"file:/x\"";
    assert_eq!(
        parse(&ctl(&format!("{file}, {}", older(1)))),
        Err("bad_fallback")
    );
}

#[test]
fn a_document_that_was_written_reads_the_same_again() {
    for json in [document(libsql), mixed()] {
        let first: DescriptorDocument = serde_json::from_str(&json).expect("reads");
        let written = serde_json::to_string(&first).expect("writes");
        assert_eq!(
            serde_json::from_str::<DescriptorDocument>(&written).expect("reads"),
            first
        );
    }
}

#[test]
fn the_db_tokens_fixture_is_what_the_constants_say() {
    let databases = DB_TABLE
        .iter()
        .map(|r| {
            vec![
                r.db.name().to_string(),
                r.writer.name().to_string(),
                r.node_token.name().to_string(),
            ]
        })
        .collect();
    let mut header = vec!["holder"];
    header.extend(Database::ALL.iter().map(|d| d.name()));
    let tokens = Principal::ALL
        .iter()
        .map(|p| {
            let mut row = vec![p.doc_label().to_string()];
            row.extend(
                Database::ALL
                    .iter()
                    .map(|d| access(*p, *d).label().to_string()),
            );
            row
        })
        .collect();
    let missing: Vec<String> = Database::ALL[..7]
        .iter()
        .map(|d| format!("\"{}\": {}", d.name(), libsql(d.name())))
        .collect();
    let no_auth = document(|name| {
        if name == "ctl" {
            "{\"type\": \"libsql\", \"url\": \"libsql://a\", \"access\": \"read\", \"roots\": \"system\"}".to_string()
        } else {
            libsql(name)
        }
    });
    let cases: Vec<(&'static str, String, Option<&'static str>)> = vec![
        ("eight_libsql_connections", document(libsql), None),
        ("mixed_types", mixed(), None),
        (
            "a_database_missing",
            format!("{{{}}}", missing.join(", ")),
            Some("missing_database"),
        ),
        (
            "an_unknown_database",
            document(libsql).replace("\"bulk\"", "\"zzz\""),
            Some("unknown_database"),
        ),
        ("a_connection_without_auth", no_auth, Some("auth_roots")),
    ];
    for (name, json, error) in &cases {
        assert_eq!(parse(json).map(|_| ()).err(), *error, "{name}");
    }
    let documents = cases
        .into_iter()
        .map(|(name, json, error)| {
            let mut fields = vec![("name", s(name)), ("json", J::Str(json))];
            if let Some(e) = error {
                fields.push(("error", s(e)));
            }
            J::Obj(fields)
        })
        .collect();
    check(
        "db_tokens",
        "4.1",
        vec![
            table(
                "databases",
                &["database", "writer", "node_token"],
                databases,
            ),
            table("tokens", &header, tokens),
        ],
        vec![("documents", J::Arr(documents))],
    );
}

// ---- 5.12: the link options -----------------------------------------------------------------------

#[test]
fn the_link_options_are_distinct_and_the_enumerations_agree_with_the_strengths() {
    let mut names: Vec<&str> = LINK_OPTIONS
        .iter()
        .flat_map(|r| r.options.iter().copied())
        .collect();
    assert_eq!(names.len(), 25, "the plan's rows hold 25 backticked names");
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 25, "an option twice");
    assert_eq!(LINK_OPTIONS.len(), 21);
    for r in LINK_OPTIONS {
        assert!(!r.options.is_empty() && !r.strength.is_empty());
        assert!(!r.choice || r.options.len() == 2, "a choice has two values");
    }
    // groups appear in the plan's order, each group's rows together
    let mut order: Vec<LinkGroup> = Vec::new();
    for r in LINK_OPTIONS {
        if order.last() != Some(&r.group) {
            assert!(
                !order.contains(&r.group),
                "{}: its rows are not together",
                r.group.name()
            );
            order.push(r.group);
        }
    }
    assert_eq!(order, LinkGroup::ALL);
    // audience: five values, two strengths, the plan's split
    assert_eq!(
        LinkAudience::NAMES,
        ["anyone", "signed_in", "members", "people", "approval"]
    );
    assert_eq!(LinkAudience::Anyone.strength(), Strength::Key);
    assert_eq!(LinkAudience::SignedIn.strength(), Strength::Server);
    let audience = LINK_OPTIONS
        .iter()
        .find(|r| r.options == ["audience"])
        .expect("audience");
    for a in LinkAudience::ALL {
        assert!(audience.strength.contains(&a.strength()), "{}", a.name());
    }
    assert_eq!(
        LinkKind::NAMES,
        [
            "file",
            "selection",
            "folder_snapshot",
            "folder_live",
            "version"
        ]
    );
    assert_eq!(LinkRights::NAMES, ["download", "preview_only"]);
    assert_eq!(LinkNotify::NAMES, ["never", "first_open", "every_open"]);
    assert_eq!(Strength::NAMES, ["key", "server", "app"]);
}

#[test]
fn the_link_options_fixture_is_what_the_constants_say() {
    let options = LINK_OPTIONS
        .iter()
        .map(|r| {
            vec![
                r.group.name().to_string(),
                r.options.join(", "),
                if r.choice { "choice" } else { "each" }.to_string(),
                r.strength
                    .iter()
                    .map(|x| x.name())
                    .collect::<Vec<_>>()
                    .join(" + "),
            ]
        })
        .collect();
    let enumerated = |option: &str, names: &[&str]| vec![option.to_string(), names.join(", ")];
    let values = vec![
        enumerated("audience", LinkAudience::NAMES),
        enumerated("kind", LinkKind::NAMES),
        enumerated("rights", LinkRights::NAMES),
        enumerated("notify", LinkNotify::NAMES),
    ];
    let audiences = LinkAudience::ALL
        .iter()
        .map(|a| vec![a.name().to_string(), a.strength().name().to_string()])
        .collect();
    check(
        "link_options",
        "5.12",
        vec![
            table(
                "strengths",
                &["name"],
                Strength::NAMES.iter().map(|n| strings(&[*n])).collect(),
            ),
            table(
                "groups",
                &["name"],
                LinkGroup::NAMES.iter().map(|n| strings(&[*n])).collect(),
            ),
            table(
                "options",
                &["group", "options", "kind", "strength"],
                options,
            ),
            table("values", &["option", "values"], values),
            table("audience_strengths", &["audience", "strength"], audiences),
        ],
        Vec::new(),
    );
}

// ---- 2.5: the signed structures -------------------------------------------------------------------

#[test]
fn the_domain_strings_are_distinct_versioned_and_in_the_order_of_their_sources() {
    let domains: BTreeSet<&str> = SIGNED_DOMAINS.iter().map(|d| d.domain).collect();
    assert_eq!(domains.len(), SIGNED_DOMAINS.len(), "a domain twice");
    for d in SIGNED_DOMAINS {
        assert!(d.domain.starts_with("azlin-"), "{}", d.domain);
        let version = d.domain.rsplit('-').next().expect("a suffix");
        assert!(
            version.len() >= 2
                && version.starts_with('v')
                && version[1..].bytes().all(|b| b.is_ascii_digit()),
            "{}: a domain ends in its version",
            d.domain
        );
        assert!(
            d.domain
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{}",
            d.domain
        );
    }
    let place = |d: &SignedDomain| match d.source {
        DomainSource::Plan => 0,
        DomainSource::Proposed => 1,
        DomainSource::Program => 2,
    };
    assert!(
        SIGNED_DOMAINS.is_sorted_by_key(place),
        "first the plan's, then the proposals, then those of programs outside of azlin/1"
    );
    let plan = SIGNED_DOMAINS.iter().filter(|d| place(d) == 0).count();
    assert_eq!(plan, 9, "2.5 lists nine");
}

/// Every `Domain::new("azlin-..")` in the text of a program, with comments left out.
fn domains_in(text: &str) -> Vec<String> {
    let code: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let code = code.join("\n");
    code.split("Domain::new(")
        .skip(1)
        .filter_map(|behind| behind.trim_start().strip_prefix("\"azlin-"))
        .filter_map(|name| name.split('"').next())
        .map(|name| format!("azlin-{name}"))
        .collect()
}

#[test]
fn a_domain_in_the_text_of_a_program_is_found() {
    let text = "// Domain::new(\"azlin-a-v1\")\nconst B: Domain = Domain::new(\n    \"azlin-b-v1\",\n);\nDomain::new(name)";
    assert_eq!(domains_in(text), ["azlin-b-v1"]);
}

/// The sources below `folder`, without the tests and without what a build wrote.
fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    let entries = std::fs::read_dir(folder)
        .unwrap_or_else(|why| panic!("{} cannot be read: {why}", folder.display()));
    for entry in entries {
        let entry = entry.expect("an entry of a folder");
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().expect("the kind of an entry");
        let is_test = name == "tests" || name.ends_with("tests.rs") || name.ends_with("_test.rs");
        if is_test || name == "target" || name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            sources(&entry.path(), found);
        } else if name.ends_with(".rs") {
            found.push(entry.path());
        }
    }
}

/// The programs of the repository: the name and the text of each source file.
fn programs() -> Vec<(std::path::PathBuf, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for folder in ["libs", "iso/crates", "apps"] {
        sources(&root.join(folder), &mut files);
    }
    // A simulation of the storage, whose signatures never leave its own process.
    files.retain(|file| !file.starts_with(root.join("libs/sim")));
    files
        .into_iter()
        .map(|file| {
            let text = std::fs::read_to_string(&file)
                .unwrap_or_else(|why| panic!("{} cannot be read: {why}", file.display()));
            (file, text)
        })
        .collect()
}

/// Two structures with one domain would take each other's signatures. Whoever signs something new writes it into the list and sees the others.
#[test]
fn every_domain_that_a_program_signs_with_is_in_the_list() {
    let listed: BTreeSet<&str> = SIGNED_DOMAINS.iter().map(|d| d.domain).collect();
    let (mut found, mut missing) = (BTreeSet::new(), Vec::new());
    for (file, text) in programs() {
        for domain in domains_in(&text) {
            if !listed.contains(domain.as_str()) {
                missing.push(format!("{domain} in {}", file.display()));
            }
            found.insert(domain);
        }
    }
    assert!(
        missing.is_empty(),
        "signed.rs does not have these: {missing:#?}"
    );
    assert!(
        found.contains("azlin-hello-v1") && found.contains("azlin-team-log-v1"),
        "the search went past the sources: it found {found:?}"
    );
}

/// Names of the same form that no signature is made with. A program that signs without the type `Domain` writes
/// its name as a plain text, and the text alone does not say whether it is a signature. So each name stands either
/// in `SIGNED_DOMAINS` or here, with what it is for.
const NOT_SIGNED: &[(&str, &str)] = &[
    // The first bytes of a hash.
    (
        "azlin-account-entries-v1",
        "hash: the newest entries of an account in the registry",
    ),
    ("azlin-account-state-v1", "hash: the state of an account"),
    ("azlin-account-v1", "hash: the number of an account"),
    (
        "azlin-audit-pre-v1",
        "hash: the lines from before the operator's log was a chain",
    ),
    ("azlin-books-v1", "hash: a line of the books"),
    ("azlin-bucket-v1", "hash: the number of a bucket"),
    (
        "azlin-canary-v1",
        "hash: the bytes of an object that a server writes to test itself",
    ),
    ("azlin-chunk-v1", "hash with a key: the id of a chunk"),
    ("azlin-hash48-v1", "hash: `hash48` of azlin-seams"),
    ("azlin-invitation-v1", "hash: the secret of an invitation"),
    ("azlin-link-device-v1", "hash: a device that opened a link"),
    ("azlin-link-state-v1", "hash: the state of a link"),
    (
        "azlin-list-times-v1",
        "hash: the times of the entries of a list",
    ),
    (
        "azlin-operator-card-mark-v1",
        "hash: the short mark of a card",
    ),
    (
        "azlin-log-run-v1",
        "hash: everything in a log up to one record",
    ),
    ("azlin-operator-id-v1", "hash: the id of a storage operator"),
    ("azlin-paper-v1", "hash: a member assertion that is shown"),
    ("azlin-pg-v1", "hash: where a chunk is placed"),
    ("azlin-registry-state-v1", "hash: the state of the registry"),
    ("azlin-signer-id-v1", "hash: the id of a signing key"),
    (
        "azlin-box-id-v1",
        "hash: the id of the key that a server's secrets are sealed to, in the map",
    ),
    (
        "azlin-space-entry-hash-v1",
        "hash: an entry of the log of a space",
    ),
    (
        "azlin-space-log-sealed-v1",
        "hash: the sealed bytes that an entry of the log of a space names",
    ),
    (
        "azlin-space-path-v1",
        "hash: the path of a file, as an entry of the log of a space names it",
    ),
    (
        "azlin-space-taken-v1",
        "hash: what a change takes away, which a person confirms with a passkey",
    ),
    ("azlin-space-version-v1", "hash: a version of a file"),
    ("azlin-spaces-capability-v1", "hash: a capability"),
    ("azlin-spaces-entry-v1", "hash: an entry of a space chain"),
    (
        "azlin-account-move-v1",
        "hash: the rows of an account that moves to another group",
    ),
    (
        "azlin-account-space-rows-v1",
        "hash: the rows of the spaces of an account",
    ),
    (
        "azlin-account-move-part-v1",
        "hash: a part of the rows of an account that moves",
    ),
    (
        "azlin-spaces-state-v2",
        "hash: the state of the list of the members of a space",
    ),
    ("azlin-sync-head-state-v1", "hash: the state of a head"),
    ("azlin-sync-head-value-v1", "hash: the value of a head"),
    ("azlin-tax-journal-v1", "hash: a sale in euros"),
    ("azlin-tax-journal-v2", "hash: a sale in another currency"),
    ("azlin-teamlog-entry-v1", "hash: an entry of a team log"),
    ("azlin-team-names-v1", "hash: the sealed names of an entry"),
    ("azlin-teamlog-invite-v1", "hash: an invitation"),
    ("azlin-teamlog-state-v1", "hash: the state of a team"),
    (
        "azlin-upload-of-v1",
        "hash: the mark of who began an upload",
    ),
    ("azlin-voucher-v1", "hash: the code of a voucher"),
    // A key that is derived, or a code with a secret that both sides have.
    (
        "azlin-block-secret-v1",
        "key: the secret of a block for a day",
    ),
    ("azlin-claim-v1", "key: the seal of a sign-up"),
    (
        "azlin-join-v1",
        "code: the beginning of a join code in node.json",
    ),
    (
        "azlin-recovery-findable-v1",
        "key: the lookup key of a recovery code",
    ),
    (
        "azlin-recovery-lockdown-v1",
        "key: the key of a recovery code",
    ),
    ("azlin-secret-v1", "key: the secret of an access key"),
    ("azlin-token-v1", "code: the end of a session token"),
    // What a sealed text is bound to.
    ("azlin-claim-v2", "seal: a sign-up"),
    (
        "azlin-group-key-seal-v1",
        "seal: a key of a metadata group on its disk",
    ),
    (
        "azlin-offsite-v1",
        "seal: a file of a copy in another place",
    ),
    (
        "azlin-link-own-v1",
        "seal: the keys of a link, for whoever manages it",
    ),
    ("azlin-team-names-seal-v1", "seal: the names in a team log"),
    ("azlin-workspace-copy-v1", "seal: the copy of a workspace"),
    // The first line or the first bytes of a file.
    ("azlin-account-dump-v3", "file: an account, written out"),
    (
        "azlin-account-dump-hash-v1",
        "hash: all rows of an account, written out",
    ),
    (
        "azlin-approvers-v1",
        "file: the phones that may approve; signed as azlin-approvers-sig-v1",
    ),
    ("azlin-archive-v1", "file: the archive of a storage"),
    (
        "azlin-proof-v1",
        "file: the proof that a release is in the public log",
    ),
    (
        "azlin-release-v1",
        "file: a line of the public log of the releases",
    ),
    ("azlin-sealed-v1", "file: a sealed copy in another place"),
    (
        "azlin-share-v1",
        "file: a part of a key that several people hold",
    ),
    ("azlin-turso-export-v2", "file: a copy of a database"),
    (
        "azlin-teamlog-row-name-v1",
        "hash: the name by which a row of the tree over a team is sorted",
    ),
    (
        "azlin-teamlog-row-v1",
        "hash: what a row of the tree over a team says",
    ),
    (
        "azlin-journal-v2",
        "hash: over the journal of who was erased or taken out",
    ),
    (
        "azlin-link-message-v1",
        "hash: the mark by which a message to a link is known again",
    ),
    (
        "azlin-registry-log-mark-v1",
        "hash: the running hash over the entries of an account",
    ),
    (
        "azlin-account-share-rows-v1",
        "hash: over the rows of links and file requests of an account",
    ),
    (
        "azlin-account-sync-rows-v1",
        "hash: over the rows of the spaces of an account",
    ),
    (
        "azlin-erase-rows-v1",
        "hash: the rows about erased accounts",
    ),
    (
        "azlin-account-team-rows-v1",
        "hash: over the rows of the team of an account",
    ),
    (
        "azlin-endpoints-token-v1",
        "seal: the token of a database in the signed list of addresses",
    ),
    (
        "azlin-squares-v1",
        "hash: the squares that two devices compare",
    ),
    (
        "azlin-escalate-entry-v1",
        "hash: an entry in a test of the rights",
    ),
    (
        "azlin-guest-proof-testkit-v1",
        "hash: the numbers of a test",
    ),
    (
        "azlin-guest-proof-testkit-draw-v1",
        "hash: the keys of a test",
    ),
    (
        "azlin-space-table-v1",
        "hash: a table beside an entry of a member list",
    ),
    (
        "azlin-new-account-kept-v1",
        "hash: over the keys of a new account that a device keeps",
    ),
    (
        "azlin-new-person-kept-v1",
        "hash: over the keys of an invited person that a device keeps",
    ),
    (
        "azlin-answer-compared-v1",
        "hash: the answer of an invited person whose six words were compared",
    ),
    (
        "azlin-device-note-v1",
        "hash: the sealed note for a new device",
    ),
    (
        "azlin-own-device-kept-v1",
        "hash: over the keys that a device keeps of itself",
    ),
];

/// `text` without its test modules. A module ends with the first brace at the start of a line.
fn without_test_modules(text: &str) -> String {
    let mut code = String::new();
    let (mut after_cfg, mut inside) = (false, false);
    for line in text.lines() {
        if inside {
            inside = line != "}";
            continue;
        }
        if after_cfg && line.starts_with("mod ") && line.ends_with('{') {
            inside = true;
        } else {
            code.push_str(line);
            code.push('\n');
        }
        // `#[cfg(test)]`, and `#[cfg(all(test, feature = ".."))]`.
        after_cfg = line.starts_with("#[cfg(test)") || line.starts_with("#[cfg(all(test,");
    }
    code
}

/// Every text of a program that begins with a name of the form `azlin-..-v1`, with comments and test modules
/// left out.
fn names_in(text: &str) -> Vec<String> {
    let part_of_a_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    without_test_modules(text)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split("\"azlin-").skip(1))
        .filter_map(|behind| {
            let end = behind
                .find(|c: char| !part_of_a_name(c))
                .unwrap_or(behind.len());
            let name = &behind[..end];
            let version = name.rsplit_once("-v")?.1;
            let versioned = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
            versioned.then(|| format!("azlin-{name}"))
        })
        .collect()
}

#[test]
fn a_name_in_the_text_of_a_program_is_found() {
    let text = "// \"azlin-a-v1\"\nconst B: &[u8] = b\"azlin-b-v1\\0\";\nf(\"azlin-c-v12 \", \"azlin-c-v1-long\", \"azlin-c\");\n\
                #[cfg(all(test, unix))]\nmod tests {\n    const D: &str = \"azlin-d-v1\";\n}\nconst E: &str = \"azlin-e-v1\";\n";
    assert_eq!(names_in(text), ["azlin-b-v1", "azlin-c-v12", "azlin-e-v1"]);
}

/// A hash and a signature with one name would be taken for each other, and so would two signatures.
#[test]
fn every_versioned_name_of_a_program_is_signed_or_is_not() {
    let signed: BTreeSet<&str> = SIGNED_DOMAINS.iter().map(|d| d.domain).collect();
    let other: BTreeSet<&str> = NOT_SIGNED.iter().map(|(name, _)| *name).collect();
    assert_eq!(other.len(), NOT_SIGNED.len(), "a name twice");
    let both: Vec<&&str> = signed.intersection(&other).collect();
    assert!(both.is_empty(), "in both lists: {both:?}");
    let (mut found, mut missing) = (BTreeSet::new(), BTreeSet::new());
    for (file, text) in programs() {
        // The list itself.
        if file.ends_with("contract/src/signed.rs") {
            continue;
        }
        for name in names_in(&text) {
            if !signed.contains(name.as_str()) && !other.contains(name.as_str()) {
                missing.insert(format!("{name} in {}", file.display()));
            }
            found.insert(name);
        }
    }
    assert!(
        missing.is_empty(),
        "a name that is signed belongs into SIGNED_DOMAINS (signed.rs), every other one into NOT_SIGNED above: {missing:#?}"
    );
    assert!(
        found.contains("azlin-map-v1") && found.contains("azlin-hash48-v1"),
        "the search went past the sources: it found {found:?}"
    );
}

// ---- 2.5: a message has one name ------------------------------------------------------------------

/// Names that a message had before and that nobody uses for anything else.
const GONE: &[&str] = &[
    "head_cas",
    "head_history",
    "space_keys_get",
    "grant_add",
    "grant_remove",
    "audit_config",
    "log_read",
];

/// Names that a message had before and that a signed entry of a space still has (`libs/spaces/src/ops.rs`). The
/// message `space_key_rotate` brings the entry `space_rekey`.
const ENTRIES: &[&str] = &["space_rekey", "space_history"];

/// The crates that make and read the two entries.
const ABOUT_ENTRIES: &[&str] = &["libs/keys/", "libs/space-log/", "libs/spaces/"];

/// Ordinary words that were a message before, with the type of each. They count only where a message is meant.
const WORDS: &[(&str, &str)] = &[
    ("map", "Map"),
    ("prices", "Prices"),
    ("refresh", "Refresh"),
    ("lockdown", "Lockdown"),
    ("locate", "Locate"),
    ("delete", "Delete"),
    ("cancel", "Cancel"),
    ("verify", "Verify"),
    ("legal_hold", "LegalHold"),
    ("is_member", "IsMember"),
];

/// The code that speaks the protocol. Here a word in quotes or backticks is a message.
const SPEAKERS: &[&str] = &[
    "iso/crates/azinit/src/s3d/native/",
    "libs/contract/",
    "libs/storage-client/",
    "libs/wire/",
];

/// Words in quotes there that are no message: a scope of the idempotency keys, and the name of a file.
const NO_MESSAGE: &[(&str, &str)] = &[
    ("libs/contract/src/idempotency.rs", "\"lockdown\""),
    ("libs/storage-client/src/disk.rs", "\"map\""),
    ("libs/storage-client/tests/map.rs", "\"map\""),
];

/// Whether `text` has `name` as a whole word.
fn has_word(text: &str, name: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(part) && !text[at + name.len()..].starts_with(part))
}

/// The part of `text` where `space_rekey` would be the message and not the entry.
fn without_entries(path: &str, text: &str) -> String {
    if ABOUT_ENTRIES.iter().any(|place| path.starts_with(place)) {
        return String::new();
    }
    if path == "planning/architecture.md" {
        // 2.5 has the messages, 5 has the entries.
        let messages = text.split("\n### 2.5 ").nth(1);
        let messages = messages.and_then(|behind| behind.split("\n### ").next());
        return messages.unwrap_or(text).to_string();
    }
    // The description of a message says which entry it brings.
    text.replace("the entry `space_rekey`", "")
        .replace("the entry `space_history`", "")
}

/// The former names of messages that `text` still has. `path` says what is meant in it.
fn old_names_in(path: &str, text: &str) -> Vec<String> {
    let mut old: Vec<String> = GONE
        .iter()
        .filter(|name| has_word(text, name))
        .map(|name| (*name).to_string())
        .collect();
    for name in ENTRIES {
        if has_word(text, name) && has_word(&without_entries(path, text), name) {
            old.push((*name).to_string());
        }
    }
    if SPEAKERS.iter().any(|place| path.starts_with(place)) {
        for (word, kind) in WORDS {
            for of in ["Verb", "Question", "verbs"] {
                let named = format!("{of}::{kind}");
                if has_word(text, &named) {
                    old.push(named);
                }
            }
            for named in [format!("`{word}`"), format!("\"{word}\"")] {
                if text.contains(&named) && !NO_MESSAGE.contains(&(path, named.as_str())) {
                    old.push(named);
                }
            }
        }
    }
    old
}

/// RED when a place is no longer looked at, or when an ordinary word counts as a message.
#[test]
fn an_old_name_of_a_message_is_found() {
    let one = |path: &str, text: &str| old_names_in(path, text).join(" ");
    let plan = "planning/architecture.md";
    let client = "libs/storage-client/src/heads.rs";
    assert_eq!(one(plan, "the head by `head_cas`"), "head_cas");
    assert_eq!(one("apps/x/src/a.rs", "fn grant_add() {}"), "grant_add");
    assert_eq!(one(client, "fn two_head_cas_at_once() {}"), "");
    // `space_rekey` is the entry in 5.5 of the plan and in the description of a message, else the message
    let chapters = |messages: &str| format!("\n### 2.5 A\n{messages}\n### 5.5 B\n`space_rekey`\n");
    assert_eq!(one(plan, &chapters("`space_key_rotate`")), "");
    assert_eq!(one(plan, &chapters("`space_rekey`")), "space_rekey");
    assert_eq!(one("libs/spaces/src/ops.rs", "\"space_rekey\""), "");
    assert_eq!(one(client, "with the entry `space_rekey`"), "");
    assert_eq!(one(client, "sends `space_rekey`"), "space_rekey");
    // ordinary words
    assert_eq!(one("libs/teamlog/src/a.rs", "`is_member`"), "");
    assert_eq!(one(client, "after a `delete`"), "`delete`");
    assert_eq!(one(client, "Question::Map(ask)"), "Question::Map");
    assert_eq!(one(client, "//! use a::verbs::Cancel;"), "verbs::Cancel");
    assert_eq!(one(client, "Question::MapGet(ask), map, cancel()"), "");
    assert_eq!(one("libs/storage-client/src/disk.rs", "\"map\""), "");
    assert_eq!(one("libs/storage-client/src/disk.rs", "`map`"), "`map`");
}

/// The sources and the documents below `folder`, tests included, without what a build wrote.
fn texts(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    let entries = std::fs::read_dir(folder)
        .unwrap_or_else(|why| panic!("{} cannot be read: {why}", folder.display()));
    for entry in entries {
        let entry = entry.expect("an entry of a folder");
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().expect("the kind of an entry");
        if name == "target" || name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            texts(&entry.path(), found);
        } else if kind.is_file() && (name.ends_with(".rs") || name.ends_with(".md")) {
            found.push(entry.path());
        }
    }
}

/// A reader who finds `head_cas` in one place and `head_set` in another looks for two messages.
#[test]
fn no_message_is_called_by_its_old_name() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for folder in ["libs", "iso", "apps", "planning"] {
        texts(&root.join(folder), &mut files);
    }
    let (mut old, mut seen) = (Vec::new(), 0_usize);
    for file in files {
        let path = file.strip_prefix(&root).expect("a file of the repository");
        let path = path.to_string_lossy().replace('\\', "/");
        // the lists above
        if path == "libs/contract/tests/c4.rs" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        seen += usize::from(has_word(&text, "head_set"));
        for name in old_names_in(&path, &text) {
            old.push(format!("{name} in {path}"));
        }
    }
    assert!(old.is_empty(), "native.rs has the new names: {old:#?}");
    assert!(seen > 5, "the search went past the sources: {seen} files");
}

#[test]
fn the_signed_domains_fixture_is_what_the_constants_say() {
    let rows = SIGNED_DOMAINS
        .iter()
        .map(|d| {
            vec![
                d.domain.to_string(),
                d.structure.to_string(),
                match d.source {
                    DomainSource::Plan => "plan",
                    DomainSource::Proposed => "proposed",
                    DomainSource::Program => "program",
                }
                .to_string(),
            ]
        })
        .collect();
    check(
        "signed_domains",
        "2.5",
        vec![table("domains", &["domain", "structure", "source"], rows)],
        Vec::new(),
    );
}

// ---- the fixtures and their digest ----------------------------------------------------------------

fn c4() -> Vec<(&'static str, Value)> {
    FIXTURES
        .iter()
        .filter(|(name, _)| name.starts_with("c4/"))
        .map(|(name, text)| {
            (
                *name,
                serde_json::from_str(text).expect("a c4 fixture is JSON"),
            )
        })
        .collect()
}

#[test]
fn this_is_contract_four_and_every_c4_fixture_is_listed_and_shaped_alike() {
    assert_eq!(CONTRACT_VERSION, 4);
    let listed: Vec<&str> = c4().iter().map(|(n, _)| *n).collect();
    assert_eq!(
        listed,
        [
            "c4/db_tokens.json",
            "c4/link_options.json",
            "c4/native_protocol.json",
            "c4/signed_domains.json"
        ]
    );
    assert_eq!(
        fixture("c4/native_protocol.json"),
        FIXTURES
            .iter()
            .find(|(n, _)| *n == "c4/native_protocol.json")
            .map(|(_, t)| *t)
    );
    assert_eq!(fixture("c4/none.json"), None);
    for (name, doc) in c4() {
        let family = name.trim_start_matches("c4/").trim_end_matches(".json");
        assert_eq!(doc["family"], family, "{name}");
        assert_eq!(doc["contract"], 4, "{name}");
        assert!(doc["section"].is_string(), "{name}");
        for t in doc["tables"].as_array().expect("tables") {
            let width = t["header"].as_array().expect("header").len();
            assert!(width > 0);
            let rows = t["rows"].as_array().expect("rows");
            assert!(!rows.is_empty(), "{name}: {} has no rows", t["name"]);
            for row in rows {
                assert_eq!(
                    row.as_array().expect("row").len(),
                    width,
                    "{name}: {}",
                    t["name"]
                );
            }
        }
    }
}

/// C5: the digest moves with every byte of every fixture, and with their names.
#[test]
fn the_digest_changes_when_any_golden_byte_changes() {
    let base = fixtures_digest();
    assert_eq!(digest_of(FIXTURES), base);
    for (i, (name, text)) in FIXTURES.iter().enumerate() {
        let (name, text) = (*name, *text);
        if !name.starts_with("c4/") {
            continue;
        }
        // flip one character of the file (the first digit or letter after the first quote)
        let mut bytes = text.as_bytes().to_vec();
        let spot = bytes
            .iter()
            .position(|b| b.is_ascii_alphanumeric())
            .expect("a character");
        bytes[spot] = if bytes[spot] == b'0' { b'1' } else { b'0' };
        let changed = String::from_utf8(bytes).expect("ascii");
        let mut copy: Vec<(&str, &str)> = FIXTURES.to_vec();
        copy[i] = (name, changed.as_str());
        assert_ne!(
            digest_of(&copy),
            base,
            "{name}: a changed byte left the digest alone"
        );
        let mut renamed: Vec<(&str, &str)> = FIXTURES.to_vec();
        renamed[i] = ("c4/other.json", text);
        assert_ne!(digest_of(&renamed), base, "{name}: renamed");
        let mut dropped = FIXTURES.to_vec();
        dropped.remove(i);
        assert_ne!(digest_of(&dropped), base, "{name}: dropped");
    }
    // line endings as git may check them out on Windows do not change it
    let crlf: Vec<(String, String)> = FIXTURES
        .iter()
        .map(|(n, t)| ((*n).to_string(), t.replace('\n', "\r\n")))
        .collect();
    let borrowed: Vec<(&str, &str)> = crlf.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    assert_eq!(digest_of(&borrowed), base);
}

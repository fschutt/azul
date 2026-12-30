//! `iso/docs/NATIVE-PROTOCOL.md`: the native protocol `azlin/1` as the contract says it, generated from the
//! tables of `azlin_contract::native` (planning/architecture.md 2.5; build unit S5). It is a VIEW of the
//! contract: a test regenerates it and fails when the file differs (`AZ_BLESS=1 cargo test -p azlin-proto
//! native_protocol` writes it), and the doc-table tests hold the tables it is built from to the plan.

use azlin_contract::native::{
    FrameError, LimitId, LimitValue, RequestFrame, ResponseFrame, Status, Verb, VerbRange,
    FEATURES_KNOWN, FLAG_ZERO_RTT, FREED_VERBS, REQUEST_LAYOUT, REQUEST_PREFIX_BYTES,
    RESERVED_RANGE, RESPONSE_LAYOUT, RESPONSE_PREFIX_BYTES, RETRY_ATTEMPTS, ZERO_RTT_VERBS,
};
use azlin_contract::signed::{DomainSource, SIGNED_DOMAINS};

use crate::units::ByteSize;

/// The path of the document under the repository root.
pub const PATH: &str = "iso/docs/NATIVE-PROTOCOL.md";

fn size(n: u64) -> String {
    ByteSize::new(n).iec()
}

fn names(verbs: &[Verb]) -> String {
    verbs
        .iter()
        .map(|v| format!("`{}`", v.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn frame_hex(frame: Result<Vec<u8>, FrameError>) -> String {
    match frame {
        Ok(bytes) => hex(&bytes),
        Err(e) => format!("(not a frame: {e})"),
    }
}

/// The golden frames of the document: the name of each and its bytes, built by the contract's own `join`.
/// The test holds them to the strings assembled by hand from the plan's layout.
#[must_use]
pub fn golden_frames() -> Vec<(&'static str, String)> {
    vec![
        (
            "request `hello`, no flags, the empty header `a0`, no body",
            frame_hex(RequestFrame::join(Verb::Hello, 0, &[0xa0], &[])),
        ),
        (
            "request `pack_put`, no flags, the header `{2: \"x\"}`, the body `ab`",
            frame_hex(RequestFrame::join(
                Verb::PackPut,
                0,
                &[0xa1, 0x02, 0x61, 0x78],
                b"ab",
            )),
        ),
        (
            "request `shard_put`, 0-RTT, the empty header, the body `x`",
            frame_hex(RequestFrame::join(
                Verb::ShardPut,
                FLAG_ZERO_RTT,
                &[0xa0],
                b"x",
            )),
        ),
        (
            "response `conflict`, the empty header, the body `z`",
            frame_hex(ResponseFrame::join(Status::Conflict, &[0xa0], b"z")),
        ),
    ]
}

/// The document's text.
#[must_use]
pub fn render() -> String {
    let mut out = String::new();
    let mut line = |text: &str| {
        out.push_str(text);
        out.push('\n');
    };
    line("# The native protocol `azlin/1` (contract 4)");
    line("");
    line("This file is a VIEW of the contract, generated from `azlin-contract`'s `native` and `signed` tables by");
    line("`azlin_proto::contract4::native_doc` and checked by a test that regenerates it (`AZ_BLESS=1 cargo test -p");
    line("azlin-proto native_protocol` rewrites it): do not edit it by hand. The authority is");
    line("`planning/architecture.md` section 2.5; the doc-table tests of `azlin-proto` hold the tables below to that");
    line("section, row by row. Where the plan leaves a wire detail open the rule below is the proposal that the code");
    line("implements, with the id of its row in `notes/audits/closeout-2026-11/delta/W1S5.tsv`.");
    line("");
    line("## One operation per stream");
    line("");
    line("One operation per bidirectional QUIC stream: a small binary header, then the raw body. No HTTP, no HPACK, no");
    line("second flow-control layer. All integers are big-endian (X-DELTA-W1S5-3).");
    line("");
    line(&format!(
        "- request: `{REQUEST_LAYOUT}` ({REQUEST_PREFIX_BYTES} fixed bytes before the header);"
    ));
    line(&format!(
        "- response: `{RESPONSE_LAYOUT}` ({RESPONSE_PREFIX_BYTES} fixed bytes before the header);"
    ));
    line("- the body is everything after the header, up to the end of the stream.");
    line("");
    line("Golden frames (hex; `fixtures/c4/native_protocol.json` of `azlin-contract` holds these and the refused ones,");
    line("each with the status a node answers):");
    line("");
    line("| Frame | Bytes |");
    line("|---|---|");
    for (what, bytes) in golden_frames() {
        line(&format!("| {what} | `{bytes}` |"));
    }
    line("");
    line("**Flags** (a request's `u16 flags`):");
    line("");
    line("| Bit | Mask | Meaning |");
    line("|---|---|---|");
    line(&format!("| 1 | `0x{FLAG_ZERO_RTT:04x}` | 0-RTT allowed |"));
    line("");
    line("Every other bit is reserved: a request that sets one is answered `bad_request`. The 0-RTT flag is allowed");
    line(&format!(
        "only on {} (a shard is named by (pack id, position) and verified by its BLAKE3 hash, so a repeated write is",
        names(ZERO_RTT_VERBS)
    ));
    line("harmless). For now a node refuses it there too, because data in 0-RTT goes out before the node has proven who it is.");
    line("");
    line("A frame that is not one is refused, and the status a node answers is part of the contract:");
    line("");
    line("| Refusal | What | Answer |");
    line("|---|---|---|");
    for e in [
        FrameError::UnknownVerb(0),
        FrameError::ReservedFlags(0x0004),
        FrameError::ZeroRttNotAllowed(Verb::PackPut),
        FrameError::HeaderTooLong(16_385),
        FrameError::Truncated,
        FrameError::UnknownStatus(16),
    ] {
        line(&format!(
            "| `{}` | {} | `{}` |",
            e.kind(),
            e,
            e.status().name()
        ));
    }
    line("");
    line("## The header");
    line("");
    line("The header is deterministic CBOR (RFC 8949 section 4.2): a map with the numbers of its fields as keys, from 1.");
    line("**A header with a key that its verb does not have is refused** with `bad_request`, and so is one that is not");
    line("written in the one shortest way. A side sends a new field only after both sides named its feature in `hello`.");
    line("The fields of each verb and of each refusal (the map epoch that `map_stale` names, the other servers that");
    line("`overloaded` lists, the delay that `retry_after` gives) are the types of the crate `azlin-wire` (`libs/wire`).");
    line("");
    line("## Verbs");
    line("");
    line("The only verb table. A verb's number is its range (the high byte) and its position in the range's row of the");
    line("plan's table, counted from 1: 0 is never a verb, so an all-zero frame is no verb (X-DELTA-W1S5-1). A number");
    line(&format!(
        "that is not in the table, the reserved range `0x{RESERVED_RANGE:02x}` included, is answered `unsupported_verb`."
    ));
    line("");
    line(&format!(
        "The numbers {} had a verb once and get none again: an old program that still sends one is refused, and never",
        FREED_VERBS
            .iter()
            .map(|n| format!("`0x{n:04x}`"))
            .collect::<Vec<_>>()
            .join(" and ")
    ));
    line("understood as something else.");
    line("");
    line("| Number | Verb | Range |");
    line("|---|---|---|");
    for v in Verb::ALL {
        line(&format!(
            "| `0x{:04x}` | `{}` | `0x{:02x}` {} |",
            v.number(),
            v.name(),
            v.range().number(),
            v.range().name()
        ));
    }
    line("");
    line(&format!(
        "Ranges: {}; `0x{RESERVED_RANGE:02x}` is reserved.",
        VerbRange::ALL
            .iter()
            .map(|r| format!("`0x{:02x}` {}", r.number(), r.name()))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    line("");
    line("## Status codes");
    line("");
    line("Each status has one class (planning/architecture.md 1.4 rule 10): **fatal** (show the problem, do not");
    line("repeat), **retry** (repeat at once, after the fix the code names), **elsewhere** (repeat on another node),");
    line("**after** (repeat after the delay the answer gives). A status's number is its position in the plan's table,");
    line("counted from 0 (X-DELTA-W1S5-2).");
    line("");
    line("| Number | Status | Class |");
    line("|---|---|---|");
    for st in Status::ALL {
        line(&format!(
            "| {} | `{}` | {} |",
            st.number(),
            st.name(),
            st.class().map_or("-", |c| c.name())
        ));
    }
    line("");
    line(&format!(
        "Retries are bounded: {RETRY_ATTEMPTS} attempts (**est.**), with jittered backoff; then the error surfaces. A lost"
    ));
    line("connection or a timeout counts as **elsewhere**: every write can be sent twice. The second time the answer says that");
    line("it is there already, with the same values.");
    line("");
    line("## Limits");
    line("");
    line("`hello` returns them; the values come from the signed `node_config` and are read at start (1.4 rule 4).");
    line("");
    line("| Limit | `hello` name | Default (**est.**) | At the limit |");
    line("|---|---|---|---|");
    for id in LimitId::ALL {
        let default = match id.default_value() {
            LimitValue::Count(n) => n.to_string(),
            LimitValue::Bytes(n) => size(n),
            LimitValue::PathBound { max_bytes } => {
                format!(
                    "the path's bandwidth-delay product, at most {}",
                    size(max_bytes)
                )
            }
            LimitValue::OnePerSpaceKind => "one per (space, kind)".to_string(),
        };
        line(&format!(
            "| {} | `{}` | {} | {} |",
            id.doc_label(),
            id.wire_name(),
            default,
            id.at_limit()
                .map_or("-".to_string(), |st| format!("`{}`", st.name()))
        ));
    }
    line("");
    line("## `hello` features");
    line("");
    line(&format!(
        "`hello` returns `features` ({}, ...: an open list, a client ignores a name it does not know) and `limits`.",
        FEATURES_KNOWN
            .iter()
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    line("");
    line("## Signed structures");
    line("");
    line("Each has its own domain string; a signature is made over the domain string, a zero byte and the structure's");
    line("deterministic bytes (the construction is `azlin-keys`'s). The rows of our other programs are here so that a name is");
    line("taken once. In some rows, such as `azlin-receipt-v1`, a line end or nothing stands in place of the zero byte.");
    line("");
    line("| Domain | Structure | Source |");
    line("|---|---|---|");
    for d in SIGNED_DOMAINS {
        line(&format!(
            "| `{}` | {} | {} |",
            d.domain,
            d.structure,
            match d.source {
                DomainSource::Plan => "planning/architecture.md 2.5",
                DomainSource::Proposed => "proposed (X-DELTA-W1S5-9)",
                DomainSource::Program => "a program of ours, not azlin/1",
            }
        ));
    }
    line("");
    line("## What is not here");
    line("");
    line("The CBOR codec is `azlin-cbor`'s. The formats of section 5 (keys and envelopes, content, the team log, spaces,");
    line("links, sync, the registry) are the crates of their units; X-DELTA-W1S5-20 says where each lives. This file holds");
    line("only what section 2.5 tables: the frame, the verbs, the statuses, the limits and the signed domains.");
    out
}

#[cfg(test)]
#[path = "tests/native_doc_tests.rs"]
mod tests;

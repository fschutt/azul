//! `iso/docs/NATIVE-PROTOCOL.md`: the native protocol `azlin/1` as the contract says it, generated from the
//! tables of `azlin_contract::native` (planning/architecture.md 2.5; build unit S5). It is a VIEW of the
//! contract: a test regenerates it and fails when the file differs (`AZ_BLESS=1 cargo test -p azlin-proto
//! native_protocol` writes it), and the doc-table tests hold the tables it is built from to the plan.

use azlin_contract::native::{
    LimitId, LimitValue, Status, Verb, VerbRange, FEATURES_KNOWN, FLAG_IDEMPOTENT, FLAG_ZERO_RTT,
    KEY_CRIT, READ_BEFORE_REPEAT, REQUEST_LAYOUT, REQUEST_PREFIX_BYTES, RESERVED_RANGE,
    RESPONSE_LAYOUT, RESPONSE_PREFIX_BYTES, RETRY_ATTEMPTS, ZERO_RTT_VERBS,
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
    line("**Flags** (a request's `u16 flags`):");
    line("");
    line("| Bit | Mask | Meaning |");
    line("|---|---|---|");
    line(&format!("| 0 | `0x{FLAG_IDEMPOTENT:04x}` | idempotent |"));
    line(&format!("| 1 | `0x{FLAG_ZERO_RTT:04x}` | 0-RTT allowed |"));
    line("");
    line("Every other bit is reserved: a request that sets one is answered `bad_request`. The 0-RTT flag is allowed");
    line(&format!(
        "only on {} (a shard is named by (pack id, position) and verified by its BLAKE3 hash, so a repeated write is",
        names(ZERO_RTT_VERBS)
    ));
    line("harmless).");
    line("");
    line("## The header and `crit`");
    line("");
    line("The header is deterministic CBOR (RFC 8949 section 4.2): a map with unsigned-integer keys, read by");
    line("`azlin-cbor`. **Unknown header keys are ignored.** Key 0 (`crit`) lists the keys the receiver must");
    line(&format!(
        "understand, or refuse: a request whose `crit` (key {KEY_CRIT}) names a key the receiver does not understand is"
    ));
    line("refused `bad_request`. The keys of each verb's header, and of an error answer (the map epoch `map_stale`");
    line("names, the alternatives `overloaded` lists, the delay `retry_after` gives), are the verb's unit's: the plan");
    line("lists none (X-DELTA-W1S5-4).");
    line("");
    line("## Verbs");
    line("");
    line("The only verb table. A verb's number is its range (the high byte) and its position in the range's row of the");
    line("plan's table, counted from 1: 0 is never a verb, so an all-zero frame is no verb (X-DELTA-W1S5-1). A number");
    line(&format!(
        "that is not in the table, the reserved range `0x{RESERVED_RANGE:02x}` included, is answered `unsupported_verb`."
    ));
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
    line("connection or a timeout counts as **elsewhere** for verbs flagged idempotent; for the verbs");
    line(&format!(
        "{} the client first reads whether the write landed.",
        names(READ_BEFORE_REPEAT)
    ));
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
    line("deterministic bytes (the construction is `azlin-keys`'s). Plus the map, delegation and seed-list formats,");
    line("which the plan names without fields or a domain (X-DELTA-W1S5-5).");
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
            }
        ));
    }
    out
}

#[cfg(test)]
#[path = "tests/native_doc_tests.rs"]
mod tests;

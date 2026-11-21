//! The doc-table tests of the protocol (planning/architecture.md 2.5, its tables in planning/tables.md; build
//! unit S5, "Keeping the build on this plan" rule 1): the plan's verb table, status table and limits table,
//! and the sentences that name verbs, features and the frame, held to `azlin_contract::native` row by row. A
//! table edit in the plan, or a constant that drifts, fails one of them (`AZ_PLAN` names a copy of tables.md
//! with a row edited, `AZ_PLAN_TEXT` a copy of architecture.md with a sentence edited).

use azlin_contract::native::*;
use azlin_contract::signed::{DomainSource, SIGNED_DOMAINS};

use crate::contract4::harness::{
    plain, plan, plan_tables, section, section_tables, squash, table_with, ticks,
};

fn s25(plan: &str) -> &str {
    section(plan, "### 2.5 ")
}

/// The tables of 2.5, from tables.md.
fn t25() -> String {
    section_tables(&plan_tables(), "2.5")
}

/// C2: every verb of the plan's verb table is in the enum with the number its range and position give, and
/// the enum has no other (the plan: "the only verb table; numbers per range").
#[test]
fn the_verbs_and_their_numbers_are_the_plans_verb_table() {
    let table = table_with(&t25(), "Range");
    assert_eq!(table.header, ["Range", "Verbs"]);
    let mut expected: Vec<(String, u16)> = Vec::new();
    let mut ranges_in_plan: Vec<u8> = Vec::new();
    for row in &table.rows {
        let mut parts = row[0].split_whitespace();
        let range = u8::from_str_radix(parts.next().expect("a range").trim_start_matches("0x"), 16)
            .expect("a hex range");
        let word = parts.next().unwrap_or("");
        let verbs = ticks(&row[1]);
        ranges_in_plan.push(range);
        if verbs.is_empty() {
            assert_eq!(
                range, RESERVED_RANGE,
                "{row:?}: a range without verbs is the reserved one"
            );
            assert_eq!(plain(&row[1]), "reserved");
            continue;
        }
        let known = VerbRange::ALL
            .iter()
            .find(|r| r.number() == range)
            .unwrap_or_else(|| panic!("the plan has a range 0x{range:02x} the code lacks"));
        assert_eq!(known.name(), word, "the name of range 0x{range:02x}");
        for (i, verb) in verbs.iter().enumerate() {
            let position = u16::try_from(i).expect("a small row") + 1;
            expected.push((verb.clone(), (u16::from(range) << 8) | position));
        }
    }
    let code: Vec<(String, u16)> = Verb::ALL
        .iter()
        .map(|v| (v.name().to_string(), v.number()))
        .collect();
    assert_eq!(code, expected, "the verb enum and the plan's table differ");
    let mut code_ranges: Vec<u8> = VerbRange::ALL.iter().map(|r| r.number()).collect();
    code_ranges.push(RESERVED_RANGE);
    code_ranges.sort_unstable();
    ranges_in_plan.sort_unstable();
    assert_eq!(code_ranges, ranges_in_plan, "the ranges differ");
}

/// C3: the status table: the names in reading order, each with its class; the number is the position.
#[test]
fn the_statuses_and_their_classes_are_the_plans_status_table() {
    let table = table_with(&t25(), "Status");
    assert_eq!(table.header, ["Status", "Class", "The client"]);
    let mut expected: Vec<(String, Option<String>)> = Vec::new();
    for row in &table.rows {
        let class = match row[1].as_str() {
            "-" => None,
            c => Some(c.to_string()),
        };
        for name in ticks(&row[0]) {
            expected.push((name, class.clone()));
        }
    }
    let code: Vec<(String, Option<String>)> = Status::ALL
        .iter()
        .map(|s| {
            (
                s.name().to_string(),
                s.class().map(|c| c.name().to_string()),
            )
        })
        .collect();
    assert_eq!(
        code, expected,
        "the status enum and the plan's table differ"
    );
    // the four classes, as the plan's bullets name them
    let plan = plan();
    let classes: Vec<&str> = s25(&plan)
        .lines()
        .filter_map(|l| l.strip_prefix("- **"))
        .filter_map(|l| l.split_once("**"))
        .map(|(name, _)| name)
        .filter(|name| StatusClass::parse(name).is_some())
        .collect();
    assert_eq!(classes, ["fatal", "retry", "elsewhere", "after"]);
    assert_eq!(StatusClass::NAMES, classes.as_slice());
}

fn size(text: &str) -> u64 {
    let (n, unit) = text.trim().split_once(' ').expect("a number and a unit");
    let n: u64 = n.replace(',', "").parse().expect("a number");
    match unit {
        "KiB" => n << 10,
        "MiB" => n << 20,
        "GiB" => n << 30,
        other => panic!("a unit {other:?} the plan's limits table did not have"),
    }
}

fn limit_default(text: &str) -> LimitValue {
    let t = text.trim();
    if let Some(max) = t.strip_prefix("the path's bandwidth-delay product, at most ") {
        LimitValue::PathBound {
            max_bytes: size(max),
        }
    } else if t == "one per (space, kind)" {
        LimitValue::OnePerSpaceKind
    } else if t.contains(' ') {
        LimitValue::Bytes(size(t))
    } else {
        LimitValue::Count(t.replace(',', "").parse().expect("a count"))
    }
}

/// C3: the limits table: every row's default and the status at the limit are the code's, row for row.
#[test]
fn the_limits_and_their_defaults_are_the_plans_limits_table() {
    let table = table_with(&t25(), "Limit");
    assert_eq!(
        table.rows.len(),
        LimitId::ALL.len(),
        "the plan's rows and the code's limits"
    );
    for row in &table.rows {
        let label = plain(&row[0]);
        let id = LimitId::ALL
            .iter()
            .find(|id| id.doc_label() == label)
            .unwrap_or_else(|| panic!("the plan has a limit {label:?} the code lacks"));
        assert_eq!(
            id.default_value(),
            limit_default(&row[1]),
            "{label}: the default"
        );
        let at_limit = ticks(&row[2])
            .first()
            .map(|t| Status::from_name(t).expect("a status"));
        assert_eq!(id.at_limit(), at_limit, "{label}: the status at the limit");
    }
    let labels: Vec<&str> = LimitId::ALL.iter().map(|i| i.doc_label()).collect();
    let in_plan: Vec<String> = table.rows.iter().map(|r| plain(&r[0])).collect();
    assert_eq!(labels, in_plan, "the limits are in the plan's order");
}

/// 2.5's sentences that name verbs, features and the frame: the features of `hello`, the retry bound, the
/// verbs whose write is read before it is repeated, the verb that may carry 0-RTT, the two frames, the
/// flag bits and the key of `crit`.
#[test]
fn the_sentences_of_the_protocol_section_that_the_code_holds() {
    let plan = plan();
    let sec = s25(&plan);
    let flat = squash(sec);
    let hello_at = flat
        .find("`hello` returns `features` (")
        .expect("the plan's sentence about hello");
    let hello = &flat[hello_at..];
    let hello = &hello[..hello
        .find(") and `limits`")
        .expect("the end of the features list")];
    let named: Vec<String> = ticks(hello)
        .into_iter()
        .filter(|t| t != "hello" && t != "features")
        .collect();
    assert_eq!(named, FEATURES_KNOWN, "the features of hello");
    assert!(
        flat.contains("Retries are bounded: five attempts (est.), with jittered backoff."),
        "the retry bound moved"
    );
    assert_eq!(RETRY_ATTEMPTS, 5);
    let reads_at = flat
        .find("For the others (`head_cas`")
        .expect("the verbs whose write is read before it is repeated");
    let reads = &flat[reads_at..];
    let reads = &reads[..reads.find(')').expect("the end of the list")];
    let verbs: Vec<Verb> = ticks(reads)
        .iter()
        .map(|n| Verb::from_name(n).expect("a verb"))
        .collect();
    assert_eq!(verbs, READ_BEFORE_REPEAT);
    assert!(
        sec.lines().any(|l| l
            .trim_end()
            .ends_with("That is what makes 0-RTT safe for shard writes.")),
        "the sentence that names the verbs 0-RTT is safe for moved"
    );
    assert_eq!(ZERO_RTT_VERBS, [Verb::ShardPut]);
    let frame = |label: &str| -> String {
        let line = sec
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("- A {label} is `")))
            .unwrap_or_else(|| panic!("the plan's {label} frame"));
        ticks(line).first().cloned().unwrap_or_default()
    };
    assert_eq!(frame("request"), REQUEST_LAYOUT);
    assert_eq!(frame("response"), RESPONSE_LAYOUT);
    // the flag bits: exactly the two the code defines, in the plan's order
    let flags_line = sec
        .lines()
        .map(squash)
        .find(|l| l.starts_with("- The flag bits are:"))
        .expect("the plan's flag bits");
    let flags: Vec<&str> = flags_line
        .trim_start_matches("- The flag bits are:")
        .trim()
        .trim_end_matches('.')
        .split(',')
        .map(str::trim)
        .collect();
    assert_eq!(flags, ["idempotent", "0-RTT allowed"], "the flag bits");
    assert_eq!(usize::try_from(FLAGS_KNOWN.count_ones()), Ok(flags.len()));
    assert_eq!((FLAG_IDEMPOTENT, FLAG_ZERO_RTT), (0x0001, 0x0002));
    assert!(
        flat.contains(
            "Key 0 (`crit`) lists the keys that the receiver must understand, or else refuse the message."
        ),
        "the sentence about crit moved"
    );
    assert_eq!(KEY_CRIT, 0);
}

/// 2.5: "Signed structures, each with its own domain string": the seven strings of the list, in its order,
/// are the code's `Plan` domains; the ones the code proposes are not in the plan's section yet.
#[test]
fn the_domain_strings_are_the_plans_list() {
    let plan = plan();
    let sec = s25(&plan);
    let at = sec
        .find("**Signed structures**")
        .expect("the plan's list of signed structures");
    let paragraph = sec[at..].split("\n\n").next().expect("a paragraph");
    // the list ends where the paragraph goes on to the map, delegation and seed-list formats
    let list = paragraph.split("plus the map").next().unwrap_or(paragraph);
    let in_plan = ticks(list);
    let code: Vec<&str> = SIGNED_DOMAINS
        .iter()
        .filter(|d| d.source == DomainSource::Plan)
        .map(|d| d.domain)
        .collect();
    assert_eq!(
        in_plan, code,
        "2.5's list of domain strings and the code's differ"
    );
    for d in SIGNED_DOMAINS
        .iter()
        .filter(|d| d.source == DomainSource::Proposed)
    {
        assert!(
            !sec.contains(d.domain),
            "{} is in 2.5 now: mark it `Plan` in azlin-contract's signed.rs",
            d.domain
        );
    }
}

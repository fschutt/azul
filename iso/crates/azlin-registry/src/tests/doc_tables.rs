//! The checks that read the architecture document's own tables: the columns of section 5.3
//! (S9A-01), the status names and classes of section 2.5 (S9A-12, as `every_refusal_maps_to_a_native_
//! status`), the event kinds of section 5.13 (S9A-13), the refusal trait (S9A-24) and the policy
//! fields of section 5.10. A cell changed in the plan or a column changed in the code fails.
//!
//! The plan is found as COMMON-W1R R7 says (`AZLIN_PLAN_MD`, else beside this repository).

use std::collections::BTreeSet;

use crate::apply::{refusal_defects, Class, Code, Refusal};
use crate::columns::REGISTRY_COLUMNS;
use crate::events::EventKind;
use crate::policy::PolicyCore;

use super::support::{
    backticked_words, cells, plan, section, table_block, table_rows, tables, without_parentheses,
};

/// The columns the code has and the plan's tables of section 5.3 do not list, each with its drift
/// register row (`delta/W1S9A.tsv`) or its reason: D-3 (columns and tables the plan does not list),
/// X-DELTA-W1S9A-5 (`step_due`).
const ADDITIONS: &[(&str, &str, &str)] = &[
    ("reg_account", "holds", "D-3"),
    ("reg_account", "held_bytes", "D-3"),
    ("reg_account", "entitlement_version", "D-3"),
    ("reg_account", "period_until", "D-3"),
    ("reg_account", "retention", "D-3"),
    ("reg_account", "regions_allowed", "D-3"),
    ("reg_account", "features", "D-3"),
    ("reg_account", "operator_seq", "D-3"),
    ("reg_account", "step_due", "X-DELTA-W1S9A-5"),
    ("reg_device", "added_seq", "D-3"),
    ("reg_device", "removed_seq", "D-3"),
    // the last refresh of the device: a copied key shows, and a lost answer is no copied key
    ("reg_device", "last_named", "signed refresh"),
    ("reg_device", "last_attempt", "signed refresh"),
    ("reg_device", "last_gave", "signed refresh"),
    ("reg_device", "last_restores", "signed refresh"),
    ("reg_device", "last_lost", "signed refresh"),
    ("reg_device", "last_lost_on", "signed refresh"),
    ("reg_device", "twice_on", "signed refresh"),
    ("reg_revocation", "prune_after", "D-3"),
    ("reg_invitation", "secret_hash", "D-3"),
    ("reg_invitation", "signed", "D-3"),
    ("reg_invitation", "used_by", "D-3"),
    ("reg_invitation", "over_from", "D-3"),
    ("reg_account_log", "account_id", "D-3"),
    ("reg_account_log", "at", "D-3"),
    ("reg_account_log", "action", "D-3"),
    ("reg_account_log", "by", "D-3"),
    ("reg_account_log", "detail", "D-3"),
    ("reg_key_epoch", "meta_group", "D-3"),
    ("reg_key_epoch", "kind", "D-3"),
    ("reg_key_epoch", "epoch", "D-3"),
    ("reg_key_epoch", "public", "D-3"),
    ("reg_key_epoch", "cert", "D-3"),
    ("reg_key_epoch", "not_before", "D-3"),
    ("reg_key_epoch", "not_after", "D-3"),
    ("reg_key_epoch", "state", "D-3"),
    ("reg_key_epoch", "failure", "D-3"),
    ("reg_key_epoch", "sealed", "D-3"),
];

/// The columns of the plan's tables of section 5.3: the first-column names of the tables of
/// `reg_account` and `reg_device`, and the names of the paragraphs of `reg_member`, `reg_revocation`,
/// `reg_group`, `reg_group_member` and `reg_group_policy`. The paragraph of `reg_family` is not read: the
/// tokens are gone, every device signs with its key.
fn plan_columns(plan: &str, tables: &str) -> BTreeSet<(String, String)> {
    let sec = section(plan, "### 5.3 ");
    let mut out = BTreeSet::new();

    for (table, heading) in [
        ("reg_account", "### 5.3 table: `reg_account` columns"),
        ("reg_device", "### 5.3 table: `reg_device` columns"),
    ] {
        for row in table_rows(&table_block(tables, heading), "| Column |") {
            for name in backticked_words(&row[0]) {
                out.insert((table.to_string(), name));
            }
        }
    }

    // the paragraph tables: (table, anchor, whether only the first sentence lists columns)
    for (table, anchor, first_sentence) in [
        ("reg_member", "**`reg_member`**", false),
        ("reg_revocation", "**`reg_revocation`**", true),
        ("reg_group", "**`reg_group`**", true),
        ("reg_group_member", "**`reg_group_member`**", true),
        ("reg_group_policy", "**`reg_group_policy`**", true),
    ] {
        let start = sec
            .iter()
            .position(|line| line.starts_with(anchor))
            .unwrap_or_else(|| panic!("no {anchor} in 5.3"));
        let paragraph = sec[start..]
            .iter()
            .take_while(|line| !line.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let stripped = without_parentheses(paragraph.trim_start_matches(anchor));
        let mut text = stripped.trim_start_matches([' ', ':']).to_string();
        if first_sentence {
            if let Some((first, _)) = text.split_once(". ") {
                text = first.to_string();
            }
        }
        // the backticked words
        for name in backticked_words(&text) {
            out.insert((table.to_string(), name));
        }
        // and the comma-separated items that are one plain word (the plan writes `subject`
        // without backticks). Not in a bulleted list: there a plain word is a value ("pending,
        // invited, active" of `state`), and every column is backticked
        let bulleted = sec[start..]
            .get(1)
            .is_some_and(|line| line.starts_with("- "));
        for item in text.split(',').filter(|_| !bulleted) {
            let word = item.trim().trim_matches('`').trim_end_matches('.');
            if !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                out.insert((table.to_string(), word.to_string()));
            }
        }
    }
    out
}

/// S9A-01 `columns_are_exactly_those_of_5_3_with_the_group_tables`: every column of the plan's
/// tables is in `REGISTRY_COLUMNS`, and every other column is a named ADDITION (with its drift
/// row): a column added to the document fails the test, so does one added to the code. Section 5.3
/// lists the three tables of the user groups: 59 columns before them, 75 with them.
#[test]
fn s9a_01_columns_are_exactly_those_of_5_3_with_the_group_tables() {
    let (Some(plan), Some(tables)) = (plan(), tables()) else {
        return;
    };
    let doc = plan_columns(&plan, &tables);
    // the plan's tables, as the parser reads them (a change of the parser is a change of the test)
    for expected in [
        ("reg_account", "account_id"),
        ("reg_account", "quota_bytes"),
        ("reg_account", "seats"),
        ("reg_account", "policy_epoch"),
        ("reg_account", "min_client"),
        ("reg_member", "admin_scope"),
        ("reg_member", "attestation_policy"),
        ("reg_member", "sig_pub"),
        ("reg_device", "key_suite"),
        ("reg_device", "hardware_key"),
        ("reg_device", "wipe_requested_at"),
        ("reg_revocation", "subject"),
        ("reg_revocation", "reason"),
        ("reg_group", "name_sealed"),
        ("reg_group", "log_seq"),
        ("reg_group", "kind"),
        ("reg_group", "ends_at"),
        ("reg_group_member", "role"),
        ("reg_group_member", "expires_at"),
        ("reg_group_policy", "patch"),
    ] {
        assert!(
            doc.contains(&(expected.0.to_string(), expected.1.to_string())),
            "the parser did not find {expected:?} in the plan: {doc:?}"
        );
    }
    assert_eq!(
        doc.len(),
        75,
        "the parser found {} columns: {doc:?}",
        doc.len()
    );

    let code: Vec<(String, String)> = REGISTRY_COLUMNS
        .iter()
        .map(|c| (c.table.to_string(), c.name.to_string()))
        .collect();
    let code_set: BTreeSet<(String, String)> = code.iter().cloned().collect();
    assert_eq!(code.len(), code_set.len(), "a column is listed twice");

    for (table, name) in &doc {
        assert!(
            code_set.contains(&(table.clone(), name.clone())),
            "the plan's column {table}.{name} is missing in REGISTRY_COLUMNS"
        );
    }
    let extra: BTreeSet<(String, String)> = code_set.difference(&doc).cloned().collect();
    let additions: BTreeSet<(String, String)> = ADDITIONS
        .iter()
        .map(|(table, name, _)| (table.to_string(), name.to_string()))
        .collect();
    assert_eq!(
        extra, additions,
        "the columns that are not in the plan must be exactly the ADDITIONS (each has a drift row)"
    );
}

/// The words of the status table of section 2.5 with their classes (`None` for `ok`).
fn plan_statuses(tables: &str) -> Vec<(String, Option<String>)> {
    let sec = table_block(tables, "### 2.5 table: the status codes");
    let mut out = Vec::new();
    for row in table_rows(&sec, "| Status | Class |") {
        let class = match row[1].as_str() {
            "-" => None,
            other => Some(other.to_string()),
        };
        for name in backticked_words(&row[0]) {
            out.push((name, class.clone()));
        }
    }
    out
}

/// A refusal of every status of the contract, as a unit of the registry would write one.
#[derive(Debug)]
struct Dummy(Code);

impl Refusal for Dummy {
    fn code(&self) -> Code {
        self.0
    }

    fn reason(&self) -> &'static str {
        self.0.name()
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// S9A-12 `every_refusal_maps_to_a_native_status`: the status names and classes of section 2.5 are
/// `azlin_contract::native::Status` (the registry defines none of its own), each non-`ok` status can
/// be the code of a well-formed refusal, and `Class` is the contract's `StatusClass`.
#[test]
fn s9a_12_every_refusal_maps_to_a_native_status() {
    let native: Vec<(String, Option<String>)> = Code::ALL
        .iter()
        .map(|code| {
            (
                code.name().to_string(),
                code.class().map(|class| class.name().to_string()),
            )
        })
        .collect();
    if let Some(tables) = tables() {
        let from_plan = plan_statuses(&tables);
        assert_eq!(
            from_plan.len(),
            16,
            "the plan lists sixteen statuses: {from_plan:?}"
        );
        let mut a = from_plan.clone();
        let mut b = native.clone();
        a.sort();
        b.sort();
        assert_eq!(
            a, b,
            "the contract's statuses are the plan's, with the same classes"
        );
    }
    assert_eq!(Code::ALL.len(), 16);
    for code in Code::ALL {
        let refusal = Dummy(*code);
        let defects = refusal_defects(&refusal);
        if *code == Code::Ok {
            assert!(
                !defects.is_empty(),
                "`ok` is no refusal: it must be reported"
            );
        } else {
            assert!(defects.is_empty(), "{code:?}: {defects:?}");
            let class: Class = code.class().expect("a refusal's code has a class");
            assert!(["fatal", "retry", "elsewhere", "after"].contains(&class.name()));
        }
    }
}

/// S9A-13 `event_kinds_are_the_5_13_table`: the kinds of the events table, in order, with the same words. The one that is not in the table is told
/// to no device.
#[test]
fn s9a_13_event_kinds_are_the_5_13_table() {
    let Some(tables) = tables() else { return };
    let sec = table_block(&tables, "### 5.13 table: events and their payloads");
    let rows = table_rows(&sec, "| Event | Payload |");
    let from_plan: Vec<String> = rows
        .iter()
        .flat_map(|row| backticked_words(&row[0]))
        .collect();
    assert_eq!(from_plan.len(), 11, "{from_plan:?}");
    let from_code: Vec<String> = EventKind::VARIANTS
        .iter()
        .filter(|kind| **kind != EventKind::WipeRequested)
        .map(|k| k.as_str().to_string())
        .collect();
    assert_eq!(from_plan, from_code);
    // and each kind round-trips through its word
    for kind in EventKind::VARIANTS {
        assert_eq!(kind.as_str().parse::<EventKind>(), Ok(*kind));
        assert_eq!(EventKind::from_tag(kind.tag()), Some(*kind));
    }
}

/// S9A-24 `refusal_trait_is_total`: a dummy refusal enum implementing `Refusal` for every status
/// shows `code`, `reason` and `spent_nothing` are the whole interface, and every status but `ok` has
/// a class (the match below lists all of them, with no wildcard arm: a new status of the contract
/// does not compile here until it is placed).
#[test]
fn s9a_24_refusal_trait_is_total() {
    use azlin_contract::native::Status;
    fn class_of(code: Code) -> Option<&'static str> {
        match code {
            Status::Ok => None,
            Status::Conflict | Status::MapStale => Some("retry"),
            Status::Overloaded | Status::Lagging => Some("elsewhere"),
            Status::RetryAfter | Status::NotReady => Some("after"),
            Status::NotFound
            | Status::Forbidden
            | Status::UnsupportedVerb
            | Status::BadRequest
            | Status::NotSealed
            | Status::Revoked
            | Status::QuotaExceeded
            | Status::Locked
            | Status::ClientTooOld => Some("fatal"),
        }
    }
    for code in Code::ALL {
        assert_eq!(
            class_of(*code),
            code.class().map(|class| class.name()),
            "{code:?}"
        );
        let refusal = Dummy(*code);
        // the three methods are the whole interface
        let _: Code = refusal.code();
        let reason: &'static str = refusal.reason();
        let _: bool = refusal.spent_nothing();
        assert!(!reason.is_empty() && reason.is_ascii());
    }
}

/// A refusal that is badly formed is reported, each defect by its own word.
#[test]
fn s9a_24_refusal_defects_name_what_is_wrong() {
    #[derive(Debug)]
    struct Bad(Code, &'static str);
    impl Refusal for Bad {
        fn code(&self) -> Code {
            self.0
        }
        fn reason(&self) -> &'static str {
            self.1
        }
        fn spent_nothing(&self) -> bool {
            false
        }
    }
    assert!(refusal_defects(&Bad(Code::Forbidden, "not_yours")).is_empty());
    assert_eq!(
        refusal_defects(&Bad(Code::Ok, "fine")).len(),
        2,
        "ok is no refusal and has no class"
    );
    assert!(!refusal_defects(&Bad(Code::Forbidden, "")).is_empty());
    assert!(!refusal_defects(&Bad(Code::Forbidden, "Not_Yours")).is_empty());
    assert!(!refusal_defects(&Bad(Code::Forbidden, "not yours")).is_empty());
    assert!(!refusal_defects(&Bad(Code::Forbidden, "_not_yours")).is_empty());
    assert!(!refusal_defects(&Bad(Code::Forbidden, "not__yours")).is_empty());
    assert!(!refusal_defects(&Bad(Code::Forbidden, "not_yours_")).is_empty());
}

/// `policy_core_has_exactly_the_registry_fields` (0R P-S9a-4, replacing S9A-11): the fields of
/// `PolicyCore` are the eleven of the table in declaration order, and each is a row of the table of
/// section 5.10 (the plan spells the seconds fields with a `_s` suffix). A field added without its
/// reader and its row fails; the defaults per kind are azlin-policy's, not tested here.
#[test]
fn s9a_policy_core_has_exactly_the_registry_fields() {
    // field -> the name of its row in 5.10, and the unit that reads it
    let fields: [(&str, &str, &str); 11] = [
        ("credential_ttl", "credential_ttl_s", "S9b"),
        ("device_approval", "device_approval", "S9c"),
        ("max_devices_per_member", "max_devices_per_member", "S9c"),
        (
            "managed_default",
            "managed_default",
            "S9-int glue (member add)",
        ),
        ("sso_required", "sso_required", "S9b"),
        ("sso_max_age", "sso_max_age_s", "S9b"),
        (
            "escrow_open_wait",
            "escrow_open_wait_s",
            "S9-int glue (escrow)",
        ),
        ("audit_level", "audit_level", "S9-int glue (audit)"),
        ("admin_quorum", "admin_quorum", "S9-int glue (quorum)"),
        ("browser_devices", "browser_devices", "S9g"),
        (
            "external_sharing",
            "external_sharing",
            "S9-int glue (links)",
        ),
    ];
    let names: Vec<&str> = fields.iter().map(|(field, _, _)| *field).collect();
    assert_eq!(PolicyCore::FIELDS, names.as_slice());
    let Some(tables) = tables() else { return };
    let sec = table_block(&tables, "### 5.10 table: account policy fields");
    let rows = table_rows(&sec, "| Field |");
    let in_plan: BTreeSet<String> = rows
        .iter()
        .flat_map(|row| backticked_words(&row[0]))
        .collect();
    for (field, row, reader) in fields {
        assert!(
            in_plan.contains(row),
            "{field}: the plan's table has no row `{row}` (read by {reader})"
        );
    }
}

#[test]
fn the_plan_parser_helpers_do_what_they_say() {
    assert_eq!(
        backticked_words("`a_b`, `kind = app`, `C`, plain, `x9`"),
        ["a_b", "x9"]
    );
    assert_eq!(
        without_parentheses("kind (`person`, `app`) and (a (b)) c"),
        "kind  and  c"
    );
    assert_eq!(cells("| `a`, `b` | meaning |"), ["`a`, `b`", "meaning"]);
}

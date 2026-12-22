//! The doc-table test of the link options (planning/architecture.md 5.12, its table in planning/tables.md;
//! build unit S5): the plan's table of options (group, option, values, strength) held to
//! `azlin_contract::links`, row by row.

use std::collections::BTreeSet;

use azlin_contract::links::{
    LinkAudience, LinkGroup, LinkKind, LinkNotify, LinkRights, Strength, LINK_OPTIONS,
};

use crate::contract4::harness::{plan, plan_tables, section, section_tables, table_with, ticks};

/// The strengths a cell names, as words (`key`, `server`, `app`).
fn strengths_of(cell: &str) -> BTreeSet<Strength> {
    cell.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter_map(Strength::parse)
        .collect()
}

/// C4: every row of the plan's table of link options: its group, its option names (and whether they are
/// one choice), its strengths, and the values of the enumerated options.
#[test]
fn the_link_options_are_the_plans_table() {
    let sec = section_tables(&plan_tables(), "5.12");
    let table = table_with(&sec, "Group");
    assert_eq!(table.header, ["Group", "Option", "Values", "Strength"]);
    assert_eq!(
        table.rows.len(),
        LINK_OPTIONS.len(),
        "the plan's rows and the code's"
    );
    let mut group = String::new();
    for (row, code) in table.rows.iter().zip(LINK_OPTIONS) {
        if !row[0].is_empty() {
            group = row[0].clone();
        }
        let label = ticks(&row[1]).join("+");
        assert_eq!(
            LinkGroup::parse(&group),
            Some(code.group),
            "{label}: the group"
        );
        assert_eq!(ticks(&row[1]), code.options, "{label}: the option names");
        assert_eq!(
            row[1].contains(" or "),
            code.choice,
            "{label}: one choice or each its own"
        );
        let want: BTreeSet<Strength> = code.strength.iter().copied().collect();
        assert_eq!(strengths_of(&row[3]), want, "{label}: the strengths");
    }
}

/// The values of the enumerated options, and the strength of each audience.
#[test]
fn the_values_of_the_enumerated_options_and_the_audiences_strengths_are_the_plans() {
    let sec = section_tables(&plan_tables(), "5.12");
    let table = table_with(&sec, "Group");
    let row_of = |option: &str| {
        table
            .rows
            .iter()
            .find(|r| ticks(&r[1]).first().map(String::as_str) == Some(option))
            .unwrap_or_else(|| panic!("the plan has no option {option:?}"))
    };
    let audience = row_of("audience");
    assert_eq!(ticks(&audience[2]), LinkAudience::NAMES, "the audiences");
    let mut seen: Vec<LinkAudience> = Vec::new();
    for part in audience[3].split(';') {
        let strength = strengths_of(part);
        assert_eq!(strength.len(), 1, "{part:?}: one strength per part");
        for name in ticks(part) {
            let a = LinkAudience::parse(&name)
                .unwrap_or_else(|| panic!("an audience {name:?} the code lacks"));
            assert!(strength.contains(&a.strength()), "{name}: its strength");
            seen.push(a);
        }
    }
    seen.sort();
    let mut all = LinkAudience::ALL.to_vec();
    all.sort();
    assert_eq!(
        seen, all,
        "every audience has its strength in the plan's cell"
    );
    assert_eq!(ticks(&row_of("kind")[2]), LinkKind::NAMES, "the kinds");
    assert_eq!(
        ticks(&row_of("download")[1]),
        LinkRights::NAMES,
        "the two values of the rights choice"
    );
    let notify = row_of("notify");
    let phrases: Vec<&str> = notify[2]
        .split(';')
        .next()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .collect();
    let code: Vec<&str> = LinkNotify::ALL.iter().map(|n| n.doc_phrase()).collect();
    assert_eq!(phrases, code, "the notify values");
}

/// The three strengths and what each means are the plan's bullets, in its order.
#[test]
fn the_three_strengths_are_the_plans_bullets() {
    let plan = plan();
    let sec = section(&plan, "### 5.12 ");
    let named: Vec<&str> = sec
        .lines()
        .filter_map(|l| l.strip_prefix("- **"))
        .filter_map(|l| l.split_once("**"))
        .map(|(name, _)| name)
        .filter(|name| Strength::parse(name).is_some())
        .collect();
    assert_eq!(named, Strength::NAMES);
}

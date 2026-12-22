//! The rows of the user groups (planning/architecture.md section 5.3): `reg_group`,
//! `reg_group_member` and `reg_group_policy`, and the rule that no operator database holds a
//! group table (D37: "Azlin learns no directory data").

use std::fs;
use std::path::PathBuf;

use crate::canon::{from_slice, to_vec, Canon};
use crate::columns::{ColumnKind, TimeKind, REGISTRY_COLUMNS};
use crate::rows::{GroupKind, GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow, GroupState};
use crate::testkit::Vary;

/// One row type: its bytes are canonical, every field is a part of them, and every column names
/// a field of the row and the other way round.
fn check_row<T>(name: &str, mutations: &[(&str, T)], fields: &[&str], columns: &[(&str, &str)])
where
    T: Canon + Vary + std::fmt::Debug + PartialEq,
{
    let sample = T::sample();
    let bytes = to_vec(&sample);
    assert_eq!(
        from_slice::<T>(&bytes).unwrap(),
        sample,
        "{name}: round trip"
    );
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(
        from_slice::<T>(&longer).is_err(),
        "{name}: a byte after the end"
    );
    for cut in 0..bytes.len() {
        let prefix = &bytes[..cut];
        assert!(
            from_slice::<T>(prefix).is_err(),
            "{name}: a prefix of {cut}"
        );
    }
    for (field, changed) in mutations {
        assert_ne!(to_vec(changed), bytes, "{name}.{field}: not in the bytes");
    }
    assert_eq!(
        mutations.len(),
        fields.len(),
        "{name}: a mutation per field"
    );
    for field in fields {
        let has = columns.iter().any(|(_, f)| f == field);
        assert!(has, "{name}: field {field} has no column");
    }
    for (column, field) in columns {
        assert!(fields.contains(field), "{name}.{column} names no field");
    }
}

#[test]
fn s9a_group_rows_have_one_encoding_and_every_field_counts() {
    let group = GroupRow::sample();
    check_row(
        "GroupRow",
        &group.field_mutations(),
        GroupRow::FIELDS,
        GroupRow::COLUMN_FIELDS,
    );
    let member = GroupMemberRow::sample();
    check_row(
        "GroupMemberRow",
        &member.field_mutations(),
        GroupMemberRow::FIELDS,
        GroupMemberRow::COLUMN_FIELDS,
    );
    let policy = GroupPolicyRow::sample();
    check_row(
        "GroupPolicyRow",
        &policy.field_mutations(),
        GroupPolicyRow::FIELDS,
        GroupPolicyRow::COLUMN_FIELDS,
    );
}

#[test]
fn s9a_group_words_are_the_plans_and_strict() {
    let kinds: Vec<&str> = GroupKind::VARIANTS.iter().map(|k| k.as_str()).collect();
    assert_eq!(kinds, ["team", "department", "project", "everyone"]);
    let states: Vec<&str> = GroupState::VARIANTS.iter().map(|s| s.as_str()).collect();
    assert_eq!(states, ["active", "archived"]);
    let roles: Vec<&str> = GroupRole::VARIANTS.iter().map(|r| r.as_str()).collect();
    assert_eq!(roles, ["member", "admin", "owner"]);
    // the order of the roles is the order of power
    assert!(GroupRole::Member < GroupRole::Admin && GroupRole::Admin < GroupRole::Owner);
    assert_eq!(
        "project".parse::<GroupKind>().ok(),
        Some(GroupKind::Project)
    );
    assert!("Project".parse::<GroupKind>().is_err());
    assert!("deleted".parse::<GroupState>().is_err());
    assert!(" owner".parse::<GroupRole>().is_err());
    // every tag reads back, and the next one is no tag
    for kind in GroupKind::VARIANTS {
        assert_eq!(GroupKind::from_tag(kind.tag()), Some(*kind));
    }
    assert_eq!(GroupKind::from_tag(4), None);
    assert_eq!(GroupState::from_tag(2), None);
    assert_eq!(GroupRole::from_tag(3), None);
}

#[test]
fn s9a_group_columns_are_listed_once_and_only_the_end_days_are_times() {
    let of = |table: &str| -> Vec<(&'static str, TimeKind, ColumnKind)> {
        REGISTRY_COLUMNS
            .iter()
            .filter(|c| c.table == table)
            .map(|c| (c.name, c.time, c.holds))
            .collect()
    };
    let group = of("reg_group");
    let member = of("reg_group_member");
    let policy = of("reg_group_policy");
    assert_eq!(group.len(), 9);
    assert_eq!(member.len(), 8);
    assert_eq!(policy.len(), 4);
    for (name, time, holds) in group.iter().chain(&member).chain(&policy) {
        let day = name.ends_with("_at");
        assert_eq!(*time == TimeKind::DayStart, day, "{name}");
        assert_eq!(*holds == ColumnKind::Time, day, "{name}");
    }
    let patch = policy.iter().find(|(name, _, _)| *name == "patch");
    assert_eq!(patch.map(|(_, _, holds)| *holds), Some(ColumnKind::Policy));
}

/// The names of the tables a SQL text makes: `create table [if not exists] <name>`.
fn table_names(sql: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in sql.lines() {
        let lower = line.trim_start().to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("create table") else {
            continue;
        };
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("if not exists").unwrap_or(rest);
        let name: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.push(name);
        }
    }
    names
}

#[test]
fn s9a_the_table_reader_finds_a_table_and_only_a_table() {
    let found =
        table_names("CREATE TABLE IF NOT EXISTS reg_group (\n  id blob);\ncreate table x(a);");
    assert_eq!(found, ["reg_group", "x"]);
    let none =
        table_names("-- create table reg_group in a comment\nselect 1;\nalter table y add z;");
    assert!(none.is_empty());
}

/// D37: the operator's databases hold no directory data. The groups of a company are in the team
/// log and the registry, and their names are sealed. No file of `iso/schema` (and none of its
/// migrations) makes a table of groups, of their members or of what the identity provider
/// mirrors.
#[test]
fn s9a_no_operator_schema_makes_a_group_table() {
    let schema = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schema");
    let mut files = Vec::new();
    for dir in [schema.clone(), schema.join("migrations")] {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "sql") {
                files.push(path);
            }
        }
    }
    assert!(
        files.len() >= 8,
        "only {} schema files: {files:?}",
        files.len()
    );
    let mut tables = 0;
    for path in files {
        let sql = fs::read_to_string(&path).unwrap();
        for name in table_names(&sql) {
            tables += 1;
            let bad =
                name.contains("group") || name.starts_with("reg_") || name.starts_with("scim_");
            assert!(!bad, "{} makes the table {name}", path.display());
        }
    }
    assert!(tables >= 30, "only {tables} tables were read");
}

//! The registry harness (`q_registry.rs`) where it needs no SQLite: the schemas it keeps and the
//! identifiers of a filter. `check` itself runs on a real SQLite in azctl's `ctl/q_kit_tests.rs`
//! (azlin-proto has none: the Workers share the crate), with the negative controls.

use super::*;

/// The text of the `drives` table in `schema`: up to the next table.
fn drives(schema: &str) -> &str {
    let from = schema
        .find("create table if not exists drives (")
        .expect("the drives table");
    let to = schema[from..]
        .find("create table if not exists drive_tokens")
        .expect("the table after it")
        + from;
    &schema[from..to]
}

/// The schemas the registry keeps are every version from the oldest to the one the code expects (a bump
/// of `hrana::SCHEMA_VERSION` without the schema it leaves behind fails), the newest is the live
/// `control.sql` and the one before it is the schema of version 2: no `version` and no `mac` on `drives`
/// (ARCH29 9.10.8 (b): the two columns the review's by-hand run saw refused on it).
#[test]
fn the_registry_keeps_every_schema_version_up_to_the_one_the_code_expects() {
    assert_eq!(schemas_are_complete(), Ok(()));
    let versions: Vec<u32> = SCHEMAS.iter().map(|(v, _)| *v).collect();
    assert_eq!(versions.first().copied(), Some(OLDEST));
    assert_eq!(
        versions.last().copied().map(i64::from),
        Some(hrana::SCHEMA_VERSION)
    );
    let (_, older) = SCHEMAS.first().expect("the oldest schema");
    let (_, live) = SCHEMAS.last().expect("the live schema");
    assert_eq!(*live, include_str!("../../../../schema/control.sql"));
    // as the first column of a line: `recovery_mac text` and `ban_mac text` are older and are not `mac`
    let has = |schema: &str, column: &str| drives(schema).contains(&format!("\n  {column}"));
    assert!(has(live, "version integer") && has(live, "mac text"));
    assert!(
        !has(older, "version integer") && !has(older, "mac text"),
        "version 2 had neither column on drives"
    );
}

/// A gap in the kept schemas is a sentence that names the versions and the one the code expects, so the
/// author who bumps the version knows which schema to keep: the newest one missing (a bump without the
/// schema it leaves behind), the oldest one missing, a hole between.
#[test]
fn a_gap_in_the_kept_schemas_is_a_sentence_that_names_the_versions() {
    assert_eq!(schemas_complete(&[2, 3], 3), Ok(()));
    assert_eq!(schemas_complete(&[2, 3, 4], 4), Ok(()));
    for (kept, newest) in [
        (&[2][..], 3),
        (&[3][..], 3),
        (&[2, 4][..], 4),
        (&[2, 3][..], 4),
    ] {
        let why = schemas_complete(kept, newest).expect_err("a gap");
        assert!(
            why.contains(&format!(
                "{:?}",
                kept.iter().map(|v| i64::from(*v)).collect::<Vec<_>>()
            )) && why.contains(&format!("expects {newest}")),
            "{kept:?}/{newest}: {why}"
        );
    }
}

/// A filter's identifiers are read outside its string literals.
#[test]
fn the_identifiers_of_a_filter_are_read_outside_its_strings() {
    assert_eq!(
        identifiers("t.a = 'b c' and d_1 > 2 and e in (?1, ?2)"),
        ["t", "a", "and", "d_1", "and", "e", "in"]
    );
    assert_eq!(identifiers("s = 'it''s' or u"), ["s", "or", "u"]);
    assert!(identifiers("").is_empty());
}

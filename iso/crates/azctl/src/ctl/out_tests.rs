//! ARCH27 RF12 (error kind lists): azctl's error kinds are one table ([`KINDS`]); the doc's table
//! is checked against it, and every kind azctl gives is one of it.

use std::path::Path;

use super::*;

/// The kinds AZCTL-JSON.md's "Error kinds" table lists, in order: the first column of the rows
/// between that heading and the next.
fn doc_kinds(doc: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in doc.lines() {
        if line.starts_with("## ") {
            inside = line.trim() == "## Error kinds";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((kind, _)) = line.strip_prefix("| `").and_then(|r| r.split_once('`')) {
            rows.push(kind.to_string());
        }
    }
    rows
}

/// The pin (ARCH27 RF12): AZCTL-JSON.md's "Error kinds" are [`KINDS`], in their order. The doc's
/// other columns are words for people, so the test prints the rows to add or remove; nothing
/// writes them.
#[test]
fn rf12_pin_error_kinds() {
    // UPDATE_PINS where CI runs fails here too
    azlin_proto::pins::updating();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/AZCTL-JSON.md");
    let doc = std::fs::read_to_string(&path).unwrap();
    let listed = doc_kinds(&doc);
    let kinds: Vec<String> = KINDS.iter().map(|k| k.to_string()).collect();
    assert!(kinds.len() >= 9, "{kinds:?}");
    let add: Vec<String> = kinds
        .iter()
        .filter(|k| !listed.contains(k))
        .map(|k| format!("| `{k}` | (what it means) | (what the GUI says) |"))
        .collect();
    let remove: Vec<&String> = listed.iter().filter(|k| !kinds.contains(k)).collect();
    assert!(
        listed == kinds,
        "{}'s \"Error kinds\" are not azctl's (out.rs KINDS {kinds:?}; the doc {listed:?}). Add\n{}\nremove {remove:?}, in KINDS's order",
        path.display(),
        add.join("\n")
    );
}

/// The doc's table is read row by row, only under its heading; an empty or a wrong one fails.
#[test]
fn rf12_the_doc_s_error_kinds_are_read_from_their_table_only() {
    let doc = "## Before\n| `x` | no |\n## Error kinds\n\n| kind | meaning |\n|---|---|\n| `usage` | a |\n| `failed` | b |\n## After\n| `y` | no |\n";
    assert_eq!(
        doc_kinds(doc),
        vec!["usage".to_string(), "failed".to_string()]
    );
    assert!(doc_kinds("## Error kinds\n").is_empty());
}

/// Every kind is a document's kind as given, and [`classify`] gives only kinds of [`KINDS`].
#[test]
fn rf12_every_error_kind_azctl_gives_is_one_of_kinds() {
    for k in KINDS {
        assert_eq!(classify(&err(k, "x")).kind, k);
    }
    let others = [
        anyhow::anyhow!("plain"),
        anyhow::Error::new(super::super::schema::Mismatch("m".into())),
        anyhow::Error::new(super::super::schema::NotSetUp("n".into())),
        anyhow::Error::new(azlin_proto::hrana::HranaError::Http(401, "no".into())),
        anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::ConnectionRefused)),
    ];
    for e in &others {
        let kind = classify(e).kind;
        assert!(KINDS.contains(&kind), "{kind} is no kind of KINDS");
    }
    let mut unique = KINDS.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), KINDS.len(), "two kinds share a name");
}

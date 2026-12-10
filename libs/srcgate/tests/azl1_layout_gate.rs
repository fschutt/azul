//! Gate: shipped code writes an AZL1 object only through the layout the drive names (CRYPTO-16).
//!
//! An AZL1 object is written in one of two layouts (`azul_storage::crypto::azl1::Layout`). The
//! legacy layout starts with the magic `AZL1`. The AZX layout starts with the 24-byte AZX header
//! and carries the same fields behind it. The drive's writes go through `encrypt_in`,
//! `encrypt_as_in`, `encrypt_stream_in` and `encrypt_stream_as_in` with `azl1::DRIVE_LAYOUT`, so
//! that one constant says what a new object looks like.
//!
//! The functions of the older names (`encrypt`, `encrypt_as`, `encrypt_stream`,
//! `encrypt_stream_as` and `Azl1Writer::new`) write the legacy layout. The tests that pin its bytes
//! call them, and so does a fuzz target. A call of one of them from shipped code, by the path
//! `azl1::..`, is a finding with no allowance. Comments, strings and test items are not read.

use std::path::{Path, PathBuf};

use azul_srcgate::{Allow, Budget, Gate, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
    Root { dir: "examples", min_files: 40 },
];

const LEGACY_WRITER: &str = "azl1-legacy-layout-written";

/// The writers that give the legacy layout, by the name after `azl1::`.
const LEGACY_NAMES: [&str; 4] = ["encrypt", "encrypt_as", "encrypt_stream", "encrypt_stream_as"];

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        LEGACY_WRITER,
        |t| {
            let mut lines = Vec::new();
            for (i, x) in t.iter().enumerate() {
                let path = |at: usize, name: &str| {
                    t.get(at).is_some_and(|y| y.tok.is_ident(name))
                        && t.get(at + 1).is_some_and(|y| y.tok.is_punct(':'))
                        && t.get(at + 2).is_some_and(|y| y.tok.is_punct(':'))
                };
                // `azl1::encrypt_as(`: a call by the module's path.
                if x.tok.is_ident("azl1") && path(i, "azl1") {
                    if let Some(name) = t.get(i + 3).and_then(|y| y.tok.ident()) {
                        let called = t.get(i + 4).is_some_and(|y| y.tok.is_punct('('));
                        if called && LEGACY_NAMES.contains(&name) {
                            lines.push(x.line);
                        }
                    }
                }
                // `Azl1Writer::new(`: the writer of the legacy layout.
                if x.tok.is_ident("Azl1Writer") && path(i, "Azl1Writer") && t.get(i + 3).is_some_and(|y| y.tok.is_ident("new")) {
                    lines.push(x.line);
                }
            }
            lines
        },
        &[
            "let (object, summary) = azl1::encrypt_as(bytes, id, &key, &options, &hint)?;",
            "let summary = azl1::encrypt_stream_as(&mut body, &mut spool, id, &key, &options, &hint)?;",
            "let (sealed, _) = azl1::encrypt(&plain, id, &key, &options)?;",
            "let w = Azl1Writer::new(sink, id, &key, &options)?;",
        ],
        &[
            "let (object, summary) = azl1::encrypt_as_in(azl1::DRIVE_LAYOUT, bytes, id, &key, &options, &hint)?;",
            "let (sealed, _) = azl1::encrypt_in(azl1::DRIVE_LAYOUT, &plain, id, &key, &options)?;",
            "let w = Azl1Writer::new_in(layout, sink, id, &key, &options)?;",
            "let plain = azl1::decrypt(&bytes, &id, &file_key)?;",
            "println!(\"azl1::encrypt(\");",
        ],
    )]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "shipped code writes an AZL1 object through the layout the drive names",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn no_shipped_code_writes_the_legacy_layout_of_an_azl1_object() {
    gate(ROOTS, &[]).run();
}

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!("azul-srcgate-azl1-layout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for (path, text) in files {
        let full = base.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    base
}

const SMALL: &[Root] = &[Root {
    dir: "core/src",
    min_files: 1,
}];

fn check(base: &Path) -> Result<usize, Vec<String>> {
    gate(SMALL, &[]).check(base).map(|hits| hits.len())
}

/// A call of a legacy writer in shipped code is a finding with its line. The same call in a test
/// item, and the call of the layout-taking writer, are none.
#[test]
fn a_planted_legacy_write_is_caught_and_the_same_call_in_a_test_item_is_not() {
    let planted = "pub fn put() {\n    let (o, s) = azl1::encrypt_as(bytes, id, &key, &options, &hint);\n}\n";
    let base = base_with("planted", &[("core/src/lib.rs", "mod url;\n"), ("core/src/url.rs", planted)]);
    let wrong = check(&base).expect_err("a call in shipped code is a finding");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("core/src/url.rs:2"), "{wrong:?}");
    std::fs::write(
        base.join("core/src/url.rs"),
        "// azl1::encrypt(&plain, id, &key, &options)\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = azl1::encrypt(&p, id, &k, &o); }\n}\npub fn put() {\n    let _ = azl1::encrypt_as_in(azl1::DRIVE_LAYOUT, b, id, &k, &o, &h);\n}\n",
    )
    .unwrap();
    assert_eq!(check(&base), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}

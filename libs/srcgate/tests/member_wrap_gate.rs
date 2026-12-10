//! Gate: no program writes a member wrap of file version 1 (CRYPTO-13).
//!
//! The member wrap of the drive key is sealed to a member's suite 3 key (`azlin-crypto`, file version
//! 2). Version 1 (X25519 and XChaCha20-Poly1305, made from the primitives) is READ for as long as a
//! bucket holds such a file, through the legacy opener of `azlin-crypto::compat`, and a device
//! rewraps its own file at its first unlock. It is never written again. Two things could write it:
//!
//! - the legacy sealer `legacy_seal_azlin_member_wrap_v1` of `azlin-crypto::compat`, which is there
//!   so that the tests of the reader can make the files an old program made. Any mention of it
//!   outside a test item and its own definition is a finding.
//! - a `MemberWrap` made by hand with no envelope (`envelope: None`, the mark of version 1), which
//!   `MemberWrap::parse` does for a file it reads. A new site in shipped code is a decision, and a
//!   decision gets a line here with its reason; the counts only go down.
//!
//! The first rule has no allowance at all. Comments and test items are not read.

use std::path::{Path, PathBuf};

use azul_srcgate::{Allow, Budget, Gate, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
    Root { dir: "examples", min_files: 40 },
];

const LEGACY_SEALER: &str = "member-wrap-v1-sealer-called";
const NO_ENVELOPE: &str = "member-wrap-v1-made-by-hand";

/// Where a mark of version 1 is written in shipped code today, and why.
const ALLOWED: &[Allow] = &[Allow::exactly(
    "libs/storage/src/crypto/keys.rs",
    NO_ENVELOPE,
    2,
    "the key file's own record in `to_bytes` (the field is absent in a file of version 2) and the \
     wrap `parse` makes of a file of version 1 that it reads; neither seals anything",
)];

fn rules() -> Vec<Rule> {
    vec![
        // Every mention but the definition: a call by its bare name or by a path, and the `use` that
        // brings it in.
        Rule::new(
            LEGACY_SEALER,
            |t| {
                t.iter()
                    .enumerate()
                    .filter(|(i, x)| {
                        x.tok.is_ident("legacy_seal_azlin_member_wrap_v1")
                            && !i.checked_sub(1).is_some_and(|k| t[k].tok.is_ident("fn"))
                    })
                    .map(|(_, x)| x.line)
                    .collect()
            },
            &[
                "let wrap = legacy_seal_azlin_member_wrap_v1(&to, &binding, key, &mut rng)?;",
                "let wrap = azul_crypto::compat::legacy_seal_azlin_member_wrap_v1(&to, &b, k, rng)?;",
                "use azul_crypto::compat::legacy_seal_azlin_member_wrap_v1;",
            ],
            &[
                "let key = open_azlin_member_wrap_v1(&secret, &binding, &wrap)?;",
                "println!(\"legacy_seal_azlin_member_wrap_v1(\");",
                "pub fn legacy_seal_azlin_member_wrap_v1(to: &[u8; 32]) {}",
            ],
        ),
        Rule::new(
            NO_ENVELOPE,
            |t| {
                t.iter()
                    .enumerate()
                    .filter(|(i, x)| {
                        x.tok.is_ident("envelope")
                            && t.get(i + 1).is_some_and(|n| n.tok.is_punct(':'))
                            && t.get(i + 2).is_some_and(|n| n.tok.is_ident("None"))
                    })
                    .map(|(_, x)| x.line)
                    .collect()
            },
            &[
                "let w = MemberWrap { member, drive_key_id, ephemeral, nonce, sealed, envelope: None };",
                "let w = MemberWrap {\n    envelope : None,\n    ..old\n};",
            ],
            &[
                "let w = MemberWrap { member, drive_key_id, ephemeral, nonce, sealed, envelope: Some(e) };",
                "let e = wrap.envelope.is_none();",
                "println!(\"envelope: None\");",
            ],
        ),
    ]
}

fn gate(roots: &'static [Root], allowed: &'static [Allow]) -> Gate<'static> {
    Gate {
        name: "no program writes a member wrap of file version 1",
        roots,
        rules: rules(),
        budget: Budget(allowed),
        orphans: Orphans::Ignore,
    }
}

#[test]
fn no_shipped_code_writes_a_member_wrap_of_file_version_1() {
    gate(ROOTS, ALLOWED).run();
}

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "azul-srcgate-member-wrap-{name}-{}",
        std::process::id()
    ));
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

const LISTED: &[Allow] = &[Allow::exactly(
    "core/src/url.rs",
    NO_ENVELOPE,
    1,
    "the planted site",
)];

fn check(base: &Path, allowed: &'static [Allow]) -> Result<usize, Vec<String>> {
    gate(SMALL, allowed).check(base).map(|hits| hits.len())
}

/// A call of the legacy sealer in shipped code is a finding with its line, in a test item it is
/// none; a wrap made by hand with no envelope is counted against the list.
#[test]
fn a_planted_v1_writer_is_caught_and_the_same_call_in_a_test_item_is_not() {
    let planted = "pub fn publish(to: &[u8; 32]) {\n    let wrap = legacy_seal_azlin_member_wrap_v1(to, &b, k, &mut rng);\n}\n";
    let base = base_with(
        "planted",
        &[
            ("core/src/lib.rs", "mod url;\n"),
            ("core/src/url.rs", planted),
        ],
    );
    let wrong = check(&base, &[]).expect_err("a call in shipped code is a finding");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("core/src/url.rs:2"), "{wrong:?}");
    // Even a listed site for the other rule does not excuse it.
    assert!(check(&base, LISTED).is_err());

    std::fs::write(
        base.join("core/src/url.rs"),
        "// legacy_seal_azlin_member_wrap_v1(to, &b, k, rng)\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = legacy_seal_azlin_member_wrap_v1(to, &b, k, rng); }\n}\npub fn parse() -> MemberWrap {\n    MemberWrap { member, envelope: None }\n}\n",
    )
    .unwrap();
    assert_eq!(check(&base, LISTED), Ok(1), "the hand-made wrap is the one listed site");
    let wrong = check(&base, &[]).expect_err("an unlisted hand-made wrap is a finding");
    assert!(wrong[0].starts_with("core/src/url.rs:7"), "{wrong:?}");
    let _ = std::fs::remove_dir_all(base);
}

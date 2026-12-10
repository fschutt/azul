//! Gate: no code outside `azlin-crypto` names a primitive crate (the crypto audit of 2026-12-09,
//! section 0.7, rule R2).
//!
//! Every system must be able to exchange its algorithm. That works only if one crate owns the
//! primitives and everything else names a role (`seal_to`, `sign`, `aead_seal`, `kdf`, `hash`).
//! This gate reads the shipped code of the workspace and the dependency tables of its manifests.
//! A primitive crate that is named anywhere else is a finding, unless the allow-list takes it.
//!
//! What counts as naming a crate:
//!
//! * a path that starts with its name (`sha2::Sha256`, `::sha2::Digest`, inside `use` lists too),
//! * `use sha2;` and `extern crate sha2;`,
//! * a dependency key in a manifest (`sha2 = ".."`, `[dependencies.sha2]`, `sha2.workspace = true`)
//!   or a `package = "sha2"` rename.
//!
//! A nested path (`crate::hash::sha2::x`), a local named like a crate, a comment, a string and a
//! test item are no use. The finder reads tokens, it does not parse Rust.
//!
//! The allow-list is `crypto_gate/allow.rs`. Each line has a file, a rule (the crate, or
//! `dep:<crate>` for a manifest), an exact count and the ledger row of the audit that moves the
//! site into `azlin-crypto`. The counts only go down.

use std::path::{Path, PathBuf};

use azul_srcgate::{code, files, hits, self_test, Allow, Budget, Code, Hit, Located, Orphans, Root, Rule};

#[path = "crypto_gate/allow.rs"]
mod allow;

/// The crates that hold a primitive, by the name a path gives them (`-` written as `_`).
static NEEDLES: [&str; 46] = [
    "ed25519_dalek",
    "x25519_dalek",
    "curve25519_dalek",
    "chacha20poly1305",
    "chacha20",
    "poly1305",
    "aes_gcm",
    "aes",
    "cbc",
    "cipher",
    "rc4",
    "sha2",
    "sha3",
    "sha1",
    "sha1_smol",
    "md5",
    "md_5",
    "ripemd",
    "blake3",
    "blake2",
    "hkdf",
    "hmac",
    "argon2",
    "scrypt",
    "pbkdf2",
    "rsa",
    "p256",
    "p384",
    "ecdsa",
    "elliptic_curve",
    "x448",
    "ml_kem",
    "ml_dsa",
    "slh_dsa",
    "ring",
    "aws_lc_rs",
    "crypto_box",
    "crypto_secretbox",
    "age",
    "hpke",
    "salsa20",
    "frodo_kem_rs",
    "pqcrypto_kyber",
    "pqcrypto_dilithium",
    "libcrux_ml_kem",
    "libcrux_ml_dsa",
];

/// Where the gate reads: the shipped code of every package of the workspace.
static ROOTS: [Root; 7] = [
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
    Root { dir: "examples", min_files: 40 },
    Root { dir: "core", min_files: 15 },
    Root { dir: "css", min_files: 15 },
    Root { dir: "layout", min_files: 15 },
    Root { dir: "doc", min_files: 15 },
];

/// Trees read as plain directories. The `dll` package builds most of its modules behind features
/// and generated includes, so the module tree of one build reaches a single file. A plain walk
/// reads every shipped file. Test files (`*_test.rs`, `*_tests.rs`, `tests/`) are left out.
static WALKED: [Root; 1] = [Root { dir: "dll/src", min_files: 100 }];

/// The folders whose manifests are read besides the workspace's own and every `examples/*`.
static PACKAGE_DIRS: [&str; 5] = ["core", "css", "layout", "dll", "doc"];

/// The lines where `needle` starts a path or is imported as a crate.
fn root_uses(t: &[Located], needle: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if !x.tok.is_ident(needle) {
            continue;
        }
        let path_follows = t.get(i + 1).is_some_and(|a| a.tok.is_punct(':')) && t.get(i + 2).is_some_and(|b| b.tok.is_punct(':'));
        let after_colons = i >= 2 && t[i - 1].tok.is_punct(':') && t[i - 2].tok.is_punct(':');
        // `crate::hash::sha2::x` is a module of ours. `::sha2::x` and `use ::sha2::x` are the crate.
        let nested = after_colons && i >= 3 && t[i - 3].tok.ident().is_some_and(|name| name != "use");
        let imported = i >= 1 && t[i - 1].tok.is_ident("use") && t.get(i + 1).is_some_and(|a| a.tok.is_punct(';') || a.tok.is_ident("as"));
        let extern_crate = i >= 2 && t[i - 1].tok.is_ident("crate") && t[i - 2].tok.is_ident("extern");
        if (path_follows && !nested) || imported || extern_crate {
            lines.push(x.line);
        }
    }
    lines
}

fn rules() -> Vec<Rule> {
    NEEDLES
        .iter()
        .copied()
        .map(|needle: &'static str| {
            let path = format!("let value = {needle}::new();");
            let import = format!("use {needle}::Thing;");
            let bare = format!("use {needle};");
            let rooted = format!("let value = ::{needle}::new();");
            let extern_crate = format!("extern crate {needle};");
            let local = format!("let {needle} = 1;");
            let nested = format!("let value = crate::inner::{needle}::new();");
            let module = format!("mod {needle};");
            let text = format!("let message = \"{needle}::new()\";");
            let method = format!("let value = engine.{needle}();");
            Rule::new(
                needle,
                move |t| root_uses(t, needle),
                &[&path, &import, &bare, &rooted, &extern_crate],
                &[&local, &nested, &module, &text, &method],
            )
        })
        .collect()
}

// ---- manifests ----------------------------------------------------------------------------------

/// What a manifest header says about the keys below it.
enum Section {
    /// Not a dependency table.
    Other,
    /// `[dependencies]` and its kin: each key is a dependency.
    Deps,
    /// `[dependencies.name]`: the table is one dependency; its `package` key renames it.
    One(String),
}

fn section_of(header: &str) -> Section {
    let name = header.trim().trim_start_matches('[').trim_end_matches(']').trim();
    for marker in ["dev-dependencies", "build-dependencies", "dependencies"] {
        if name == marker || name.ends_with(&format!(".{marker}")) {
            return Section::Deps;
        }
        let dotted = format!("{marker}.");
        if let Some(at) = name.rfind(&dotted) {
            if at == 0 || name.as_bytes()[at - 1] == b'.' {
                return Section::One(name[at + dotted.len()..].trim_matches('"').to_string());
            }
        }
    }
    Section::Other
}

/// The needle a dependency name is, if it is one.
fn needle_of(name: &str) -> Option<&'static str> {
    let normal = name.trim().trim_matches('"').replace('-', "_");
    NEEDLES.iter().find(|n| **n == normal).copied()
}

/// The primitive crates a manifest names as dependencies: one hit per key and per rename.
fn manifest_hits(rel: &str, text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut section = Section::Other;
    let mut hit = |line: usize, needle: &str, source: &str| {
        out.push(Hit { rel: rel.to_string(), line, rule: format!("dep:{needle}"), text: source.trim().to_string() });
    };
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let code = raw.split('#').next().unwrap_or("").trim();
        if code.starts_with('[') {
            section = section_of(code);
            if let Section::One(name) = &section {
                if let Some(needle) = needle_of(name) {
                    hit(line, needle, raw);
                }
            }
            continue;
        }
        match &section {
            Section::Other => {}
            Section::Deps => {
                let Some((key, value)) = code.split_once('=') else { continue };
                let name = key.trim().split('.').next().unwrap_or("");
                if let Some(needle) = needle_of(name) {
                    hit(line, needle, raw);
                } else if let Some(renamed) = package_of(value) {
                    if let Some(needle) = needle_of(&renamed) {
                        hit(line, needle, raw);
                    }
                }
            }
            Section::One(_) => {
                if let Some((key, value)) = code.split_once('=') {
                    if key.trim() == "package" {
                        if let Some(needle) = needle_of(value.trim().trim_matches('"')) {
                            hit(line, needle, raw);
                        }
                    }
                }
            }
        }
    }
    out
}

/// The `package = ".."` of an inline dependency table.
fn package_of(value: &str) -> Option<String> {
    let at = value.find("package")?;
    let rest = value[at + "package".len()..].trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// Every manifest of the tree under `base`: the workspace's, the five crates', and `examples/*`.
fn manifests(base: &Path) -> Vec<(String, PathBuf)> {
    let mut found = vec![("Cargo.toml".to_string(), base.join("Cargo.toml"))];
    for dir in PACKAGE_DIRS {
        found.push((format!("{dir}/Cargo.toml"), base.join(dir).join("Cargo.toml")));
    }
    for top in ["apps", "libs", "examples"] {
    if let Ok(read) = std::fs::read_dir(base.join(top)) {
        let mut names: Vec<String> = read.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        names.sort();
        for name in names {
            found.push((format!("{top}/{name}/Cargo.toml"), base.join(top).join(&name).join("Cargo.toml")));
        }
    }
    }
    found.retain(|(_, path)| path.is_file());
    found
}

/// Every shipped `.rs` file below `dir`, in path order.
fn walk(base: &Path, dir: &Path, out: &mut Vec<Code>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if path.is_dir() {
            if name != "tests" && name != "target" {
                walk(base, &path, out)?;
            }
        } else if name.ends_with(".rs") && !name.ends_with("_test.rs") && !name.ends_with("_tests.rs") {
            let source = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let text = code(&source);
            out.push(Code { rel, path, source, text });
        }
    }
    Ok(())
}

/// The files of the plainly walked trees that exist below `base`.
fn walked(base: &Path, roots: &[Root]) -> Result<Vec<Code>, Vec<String>> {
    let mut out = Vec::new();
    for root in roots {
        let dir = base.join(root.dir);
        if dir.is_dir() {
            let before = out.len();
            walk(base, &dir, &mut out).map_err(|e| vec![e])?;
            if out.len() - before < root.min_files {
                return Err(vec![format!("{}: {} file(s) read, at least {} expected", root.dir, out.len() - before, root.min_files)]);
            }
        }
    }
    Ok(out)
}

// ---- the gate -----------------------------------------------------------------------------------

/// The whole check against the tree under `base`: the rules' own cases, the code, the manifests,
/// then the allow-list's judgement. The hits when it holds, else every finding.
fn check(base: &Path, roots: &[Root], allowed: &[Allow]) -> Result<Vec<Hit>, Vec<String>> {
    let rules = rules();
    self_test(&rules);
    let mut read = files(base, roots, Orphans::Ignore)?;
    read.extend(walked(base, &WALKED)?);
    let mut found = hits(&read, &rules);
    for (rel, path) in manifests(base) {
        let text = std::fs::read_to_string(&path).map_err(|e| vec![format!("{rel}: {e}")])?;
        found.extend(manifest_hits(&rel, &text));
    }
    let wrong = Budget(allowed).judge(&found);
    if wrong.is_empty() {
        Ok(found)
    } else {
        Err(wrong)
    }
}

#[test]
fn a_primitive_crate_is_named_in_azul_crypto_and_the_counted_allowances_only() {
    if let Err(wrong) = check(&azul_srcgate::workspace(), &ROOTS, &allow::ALLOWED) {
        panic!("a primitive crate is named outside azlin-crypto: {} finding(s):\n{}", wrong.len(), wrong.join("\n"));
    }
}

/// Every allowance names a file that exists, and gives the ledger row that removes it.
#[test]
fn every_allowance_names_a_file_that_exists_and_a_ledger_row() {
    let base = azul_srcgate::workspace();
    for a in &allow::ALLOWED {
        assert!(base.join(a.file.trim_end_matches('/')).exists(), "{} is allowed ({}) and is not there", a.file, a.why);
        let row = a.why.strip_prefix("CRYPTO-").unwrap_or_else(|| panic!("{}: the reason starts with its ledger row: {}", a.file, a.why));
        let id: String = row.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        assert!(!id.is_empty() && a.why[7 + id.len()..].starts_with(':'), "{}: `CRYPTO-n: reason` expected, got {}", a.file, a.why);
    }
}

// ---- the gate on planted trees -----------------------------------------------------------------

/// A tree on disk below a fresh base: (path below the base, text).
fn base_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let base = std::env::temp_dir().join(format!("azul-srcgate-crypto-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for (path, text) in files {
        let full = base.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    base
}

static SMALL: [Root; 1] = [Root { dir: "examples/azul-drive/src", min_files: 1 }];

fn listed(count: usize) -> [Allow; 1] {
    [Allow::exactly("examples/azul-drive/src/opening.rs", "sha2", count, "CRYPTO-37: the planted uses")]
}

#[test]
fn a_planted_use_in_an_unlisted_file_is_caught_and_a_listed_one_is_counted() {
    let planted = [
        "use sha2::{Digest, Sha256};",
        "pub fn id(data: &[u8]) -> Vec<u8> {",
        "    Sha256::digest(data).to_vec()",
        "}",
        "pub fn other(data: &[u8]) -> Vec<u8> {",
        "    ::sha2::Sha512::digest(data).to_vec()",
        "}",
        "",
    ]
    .join("\n");
    let base = base_with("planted", &[("examples/azul-drive/src/lib.rs", "mod opening;\n"), ("examples/azul-drive/src/opening.rs", planted.as_str())]);
    let wrong = check(&base, &SMALL, &[]).expect_err("an unlisted use is a finding");
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong.iter().any(|w| w.starts_with("examples/azul-drive/src/opening.rs:1:")), "{wrong:?}");
    assert!(wrong.iter().any(|w| w.starts_with("examples/azul-drive/src/opening.rs:6:")), "{wrong:?}");
    assert_eq!(check(&base, &SMALL, &listed(2)).map(|found| found.len()), Ok(2));
    // A third use in the listed file is a new site.
    std::fs::write(base.join("examples/azul-drive/src/opening.rs"), format!("{planted}pub fn more() {{\n    let _ = sha2::Sha384::new();\n}}\n")).unwrap();
    let wrong = check(&base, &SMALL, &listed(2)).expect_err("one more use than the list says");
    assert!(wrong.iter().any(|w| w.contains("holds 3 x sha2 where its allowance says 2")), "{wrong:?}");
    // A migrated site leaves a stale count: the list shrinks with the code.
    std::fs::write(base.join("examples/azul-drive/src/opening.rs"), "pub fn id() {}\n").unwrap();
    let wrong = check(&base, &SMALL, &listed(2)).expect_err("fewer uses than the list says");
    assert!(wrong.iter().any(|w| w.contains("holds 0 x sha2 where its allowance says 2")), "{wrong:?}");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_local_a_nested_module_a_comment_a_string_and_a_test_are_no_use() {
    let quiet = [
        "// use sha2::Sha256; the hash comes from azlin-crypto",
        "pub fn a(sha2: &[u8]) -> usize {",
        "    println!(\"sha2::Sha256\");",
        "    crate::hash::sha2::digest(sha2).len()",
        "}",
        "#[cfg(test)]",
        "mod tests {",
        "    fn t() {",
        "        let _ = sha2::Sha256::new();",
        "    }",
        "}",
        "",
    ]
    .join("\n");
    let base = base_with("quiet", &[("examples/azul-drive/src/lib.rs", quiet.as_str())]);
    assert_eq!(check(&base, &SMALL, &[]).map(|found| found.len()), Ok(0));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_primitive_in_a_manifest_is_caught_in_every_spelling() {
    let manifest = [
        "[package]",
        "name = \"ring\"",
        "",
        "[dependencies]",
        "sha2 = \"0.10\"",
        "ed25519-dalek = { version = \"2\", features = [\"std\"] }",
        "hasher = { package = \"blake3\", version = \"1\" }",
        "hmac.workspace = true",
        "sha2-support = \"1\"",
        "",
        "[dev-dependencies]",
        "argon2 = \"0.5\"",
        "",
        "[target.'cfg(unix)'.dependencies]",
        "aes-gcm = \"0.10\"",
        "",
        "[dependencies.ml-kem]",
        "version = \"0.3\"",
        "",
        "[dependencies.other]",
        "package = \"p384\"",
        "",
        "[features]",
        "default = [\"sha2\"]",
    ]
    .join("\n");
    let found: Vec<(usize, String)> = manifest_hits("examples/x/Cargo.toml", &manifest).into_iter().map(|h| (h.line, h.rule)).collect();
    let want: Vec<(usize, &str)> = vec![
        (5, "dep:sha2"),
        (6, "dep:ed25519_dalek"),
        (7, "dep:blake3"),
        (8, "dep:hmac"),
        (12, "dep:argon2"),
        (15, "dep:aes_gcm"),
        (17, "dep:ml_kem"),
        (21, "dep:p384"),
    ];
    assert_eq!(found, want.into_iter().map(|(line, rule)| (line, rule.to_string())).collect::<Vec<_>>());
}

#[test]
fn a_manifest_hit_is_judged_with_the_code_by_the_same_list() {
    let base = base_with(
        "manifest",
        &[
            ("examples/azul-drive/src/lib.rs", "pub fn a() {}\n"),
            ("examples/azul-drive/Cargo.toml", "[dependencies]\nsha2 = \"0.10\"\n[dev-dependencies]\nsha2 = \"0.10\"\n"),
        ],
    );
    let wrong = check(&base, &SMALL, &[]).expect_err("an unlisted dependency is a finding");
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert!(wrong.iter().all(|w| w.contains("(dep:sha2)")), "{wrong:?}");
    let taken = [Allow::exactly("examples/azul-drive/Cargo.toml", "dep:sha2", 2, "CRYPTO-37: the planted dependencies")];
    assert_eq!(check(&base, &SMALL, &taken).map(|found| found.len()), Ok(2));
    let _ = std::fs::remove_dir_all(base);
}

/// The crate itself is the one place that names the primitives, so it needs no counted lines.
#[test]
fn azul_crypto_may_name_every_primitive() {
    let base = base_with(
        "own",
        &[
            ("libs/crypto/src/lib.rs", "pub fn a() {\n    let _ = sha2::Sha256::new();\n}\n"),
            ("libs/crypto/Cargo.toml", "[dependencies]\nsha2 = \"0.10\"\n"),
            ("examples/azul-drive/src/lib.rs", "pub fn a() {}\n"),
        ],
    );
    let roots = [Root { dir: "examples", min_files: 1 }, Root { dir: "libs", min_files: 1 }];
    let own = [Allow::file("libs/crypto/", "CRYPTO-G1: the crate that wraps the primitives")];
    assert_eq!(check(&base, &roots, &own).map(|found| found.len()), Ok(2));
    let _ = std::fs::remove_dir_all(base);
}

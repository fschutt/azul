//! Gate: a secret goes to the disk through the keyring gate and nowhere else (owner's requirement of
//! 2026-12-21: "make sure we don't store anything important unencrypted, the keys must be in the keyring").
//!
//! Where a secret belongs: an entry of the keyring (`azul_storage::keyring`), or, for a private key that a
//! program looks for at a path, `azul_storage::key_file`, which keeps it in the keyring and leaves a reference
//! in the file. Two rules find code that goes another way:
//!
//! - `secret-written-by-hand`: one function takes the text of a secret out of its type (`.expose()`,
//!   `private_pem`, `to_secret_json()`, `to_keyring_secret()`, ...) and writes a file (`fs::write`, `File::create`,
//!   `write_private`, `write_file`, `durable::replace`, an open with `create_new`, ...). Each function that does is
//!   in the list with the reason why the file is right: ciphertext, a file the person asked for, a server without a
//!   keyring.
//! - `secret-type-that-prints`: a type named `Secret`, `SecretText` or `SecretString` that derives `Debug`,
//!   `Serialize` or `Display`, or implements `Display` or `Serialize`. Such a type ends up in a log or in a JSON file
//!   without anybody writing it there. (A `Debug` written by hand that shows no text is fine.)
//!
//! What it cannot see: a secret that is a plain `String` from the start, and one that is handed to another
//! function as text and written there. New code holds a secret in `azul_storage::secret::SecretText` (or in the
//! `Secret` of its crate), whose text comes out through `expose` only. Comments and test items are not read.

use azul_srcgate::{Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

const WRITTEN: &str = "secret-written-by-hand";
const PRINTS: &str = "secret-type-that-prints";

/// What takes the text of a secret out of its type.
const TAKES_OUT: &[&str] = &[
    "expose",
    "private_pem",
    "to_secret_json",
    "to_keyring_secret",
    "to_secret",
    "secret_text",
    "to_private_pem",
];

/// Functions that write a file, by their own name.
const WRITERS: &[&str] = &[
    "write_private",
    "write_private_file",
    "write_file",
    "write_json",
    "write_atomic",
    "replace_cache",
    "replace_cache_private",
    "open_private",
    "create_new",
];

/// Functions that write a file, by the name of their module or type and their own.
const WRITERS_OF: &[(&str, &str)] = &[
    ("fs", "write"),
    ("File", "create"),
    ("durable", "replace"),
    ("durable", "publish"),
];

const SECRET_TYPES: &[&str] = &["Secret", "SecretText", "SecretString"];
const PRINTERS: &[&str] = &["Debug", "Display", "Serialize"];

fn ident(t: &[Located], i: usize) -> Option<&str> {
    t.get(i).and_then(|l| l.tok.ident())
}

fn punct(t: &[Located], i: usize, c: char) -> bool {
    t.get(i).is_some_and(|l| l.tok.is_punct(c))
}

fn writes(t: &[Located], i: usize) -> bool {
    let Some(name) = ident(t, i) else { return false };
    if !punct(t, i + 1, '(') || i > 0 && ident(t, i - 1) == Some("fn") {
        return false;
    }
    let of = (i >= 3 && punct(t, i - 1, ':') && punct(t, i - 2, ':')).then(|| ident(t, i - 3)).flatten();
    WRITERS.contains(&name) || WRITERS_OF.iter().any(|(module, own)| *own == name && of == Some(module))
}

/// The lines of the functions that take a secret out of its type and write a file.
fn written(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if ident(t, i) != Some("fn") || ident(t, i + 1).is_none() {
            i += 1;
            continue;
        }
        let line = t[i].line;
        // the body: from the first `{` outside parentheses and brackets, unless a `;` ends the declaration first
        let (mut at, mut round) = (i + 2, 0_i32);
        while at < t.len() && !(round == 0 && (punct(t, at, '{') || punct(t, at, ';'))) {
            if punct(t, at, '(') || punct(t, at, '[') {
                round += 1;
            } else if punct(t, at, ')') || punct(t, at, ']') {
                round -= 1;
            }
            at += 1;
        }
        if !punct(t, at, '{') {
            i = at.max(i + 1);
            continue;
        }
        let (start, mut depth) = (at, 0_i32);
        while at < t.len() {
            if punct(t, at, '{') {
                depth += 1;
            } else if punct(t, at, '}') {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            at += 1;
        }
        let body = start..at.min(t.len());
        let takes = body.clone().any(|k| ident(t, k).is_some_and(|name| TAKES_OUT.contains(&name)));
        if takes && body.clone().any(|k| writes(t, k)) {
            found.push(line);
        }
        i = at + 1;
    }
    found
}

/// The lines of the secret types that print or serialize themselves.
fn prints(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for i in 0..t.len() {
        if ident(t, i) == Some("struct") && ident(t, i + 1).is_some_and(|name| SECRET_TYPES.contains(&name)) {
            // back over `pub`, `(crate)` and the attributes to the end of the item before
            let mut back = i;
            while back > 0 && !punct(t, back - 1, ';') && !punct(t, back - 1, '}') && i - back < 200 {
                back -= 1;
            }
            let derives = (back..i).any(|k| ident(t, k) == Some("derive"));
            if derives && (back..i).any(|k| ident(t, k).is_some_and(|name| PRINTERS.contains(&name))) {
                found.push(t[i].line);
            }
        }
        let printer = ident(t, i).is_some_and(|name| name == "Display" || name == "Serialize");
        if printer && ident(t, i + 1) == Some("for") && ident(t, i + 2).is_some_and(|name| SECRET_TYPES.contains(&name)) {
            found.push(t[i].line);
        }
    }
    found
}

const ALLOWED: &[Allow] = &[];

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            WRITTEN,
            written,
            &[
                "fn keep(p: &Path, key: &SecretText) { std::fs::write(p, key.expose()); }",
                "fn keep(p: &Path, pair: &KeyPair) { let text = pair.private_pem.clone(); write_private(p, text.as_bytes()); }",
                "fn keep(p: &Path, k: &Identity) -> io::Result<()> { durable::replace(p, k.to_secret_json().as_bytes(), Mode::Private) }",
                "fn keep(p: &Path, key: &Secret) { let mut f = OpenOptions::new().write(true).create_new(true).open(p)?; f.write_all(key.expose().as_bytes()) }",
            ],
            &[
                "fn keep(ring: &dyn KeyringStore, key: &SecretText) { ring.set(\"entry\", key.expose()); }",
                "fn note(p: &Path, name: &str) { std::fs::write(p, name); }",
                "fn a(key: &SecretText) -> usize { key.expose().len() } fn b(p: &Path) { fs::write(p, \"x\"); }",
                "fn keep(ring: &dyn KeyringStore, p: &Path, key: &SecretText) { key_file::create(ring, p, key, &check); }",
            ],
        ),
        Rule::new(
            PRINTS,
            prints,
            &[
                "#[derive(Clone, Debug)] pub struct Secret(String);",
                "#[derive(serde::Serialize)] pub(crate) struct SecretText { text: String }",
                "impl std::fmt::Display for Secret { fn fmt(&self, f: &mut F) -> R { f.write_str(&self.0) } }",
                "impl serde::Serialize for SecretString { fn serialize<S>(&self, s: S) -> R { x } }",
            ],
            &[
                "#[derive(Clone, PartialEq, Eq)] pub struct Secret(String);",
                "impl std::fmt::Debug for Secret { fn fmt(&self, f: &mut F) -> R { f.write_str(\"Secret(..)\") } }",
                "#[derive(Debug)] pub struct SecretInfo { name: String }",
                "#[derive(Debug)] struct Other; pub struct Secret(String);",
            ],
        ),
    ]
}

#[test]
fn a_secret_reaches_the_disk_through_the_keyring_gate_only() {
    Gate {
        name: "a secret reaches the disk through the keyring gate only",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(ALLOWED),
        orphans: Orphans::Ignore,
    }
    .run();
}

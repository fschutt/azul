//! ARCH27 RF10's gate (class K11: secrets reaching text sinks). A field that holds a secret is a
//! [`Secret`](crate::secret::Secret) wherever it is declared: its `Debug` never shows it and it is
//! serialized only through `secret::exposed`. A field holds a secret by its name - a token, a seed,
//! a password or passphrase, a secret, a credential, a private, API, JWS, trans, cash or account key,
//! a key's PEM, issuer keys - or, named `key` or `*_key`, by its raw bytes.
//!
//! The scan reads every struct and struct-like enum variant of the crates, the Workers and AzCtl,
//! outside their tests (`*_tests.rs`, `tests/`, `#[cfg(test)]` modules). A field is flagged when it
//! holds its value in a plain type (`String`, `Vec<u8>`, `[u8; N]`, `Box<str>`, `Zeroizing<..>`; a
//! map's value type counts) and not in a `Secret`. A name that only looks like a secret's (a URL,
//! a hash, a sealed value, a file, an id, a time, a public key) is not one by [`looks_public`]; the
//! few others are in [`NOT_SECRETS`] with why. [`BYPASSES`], secret fields knowingly left plain,
//! is empty and stays empty. A newtype over a secret (`Seed`, `Secret32`, `RecoveryKey`) has no
//! named field and redacts its own `Debug`. `credentials` of `azlin_client::DriveBundle` is a JSON
//! value (no plain type): its struct leaves it out of its `Debug` by hand.
//!
//! `~/tools/state/secret27/gate.py` runs the same rules without cargo.

use std::path::{Path, PathBuf};

/// Parts of a name that make it a secret's.
const SECRET_WORDS: &[&str] = &[
    "token",
    "seed",
    "password",
    "passwd",
    "passphrase",
    "secret",
    "credential",
    "private_key",
    "api_key",
    "apikey",
    "jws_key",
    "trans_key",
    "cash_key",
    "account_key",
    "key_pem",
    "issuer_keys",
];

/// Endings of names that hold no secret, though they name one: where it is (`_url`, `_file`,
/// `_server`), its hash, its sealed (encrypted) form, its id, a time, where it came from.
const NOT_SECRET_SUFFIXES: &[&str] = &[
    "_url", "_urls", "_server", "_sha256", "_hash", "_sealed", "_file", "_files", "_path", "_dir",
    "_id", "_ids", "_kid", "_name", "_names", "_at", "_since", "_until", "_secs", "_days",
    "_source", "_kind", "_label", "_count", "_len", "_rows",
];

/// Beginnings of names that hold no secret: a sealed value, a flag, a list of what is missing, a
/// public key.
const NOT_SECRET_PREFIXES: &[&str] = &["sealed_", "has_", "missing_", "public"];

/// The plain types a secret must not be held in.
const PLAIN: &[&str] = &["String", "Vec<u8>", "[u8;", "Box<str>", "Zeroizing<"];

/// `(file from the repository root, field, why)`: fields whose name reads like a secret's but that
/// hold none. Each must still be found (a stale entry fails the gate).
const NOT_SECRETS: &[(&str, &str, &str)] = &[
    (
        "iso/crates/azlin-proto/src/s3req.rs",
        "next_token",
        "S3's continuation token of a listing",
    ),
    (
        "iso/crates/azlin-proto/src/raft.rs",
        "next_token",
        "a listing's continuation cursor",
    ),
    (
        "iso/crates/azlin-proto/src/acme/mock.rs",
        "token",
        "an ACME challenge token, public by design (it is served or published)",
    ),
    (
        "iso/crates/azinit/src/s3d/cluster/tls.rs",
        "key",
        "the pinned public key of a node's admin certificate",
    ),
    (
        "iso/crates/azinit/src/s3d/pg/plan.rs",
        "key",
        "a fingerprint of a plan's inputs",
    ),
    (
        "iso/crates/azctl/src/ctl/devenv.rs",
        "token",
        "the token server's URL the apps use",
    ),
    (
        "iso/crates/azctl/src/ctl/stack.rs",
        "token",
        "the token server's URL",
    ),
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "token",
        "S3's continuation token of a listing",
    ),
    (
        "iso/crates/azctl/src/ctl/testing/purchase.rs",
        "token",
        "the token server's URL",
    ),
    (
        "iso/crates/azctl/src/ctl/cert_setup.rs",
        "secrets",
        "the secrets' names, each with whether it is set",
    ),
    (
        "iso/crates/azctl/src/ctl/providers/configured.rs",
        "secrets",
        "the names of a provider's secret fields",
    ),
    (
        "apps/azctl/src/model.rs",
        "token",
        "the token server's URL the apps use",
    ),
];

/// Secret fields knowingly left in a plain type: none (ARCH27 "bypass count 0").
const BYPASSES: &[(&str, &str)] = &[];

/// `src` with its comments, string literals and char literals blanked (newlines kept), so braces
/// and colons in them count for nothing and byte offsets stay the source's.
fn clean(src: &[u8]) -> String {
    let mut b = src.to_vec();
    let n = b.len();
    let blank = |b: &mut Vec<u8>, a: usize, z: usize| {
        for c in b.iter_mut().take(z.min(n)).skip(a) {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut i = 0;
    while i < n {
        let c = b[i];
        let next = b.get(i + 1).copied().unwrap_or(0);
        if c == b'/' && next == b'/' {
            let mut j = i;
            while j < n && b[j] != b'\n' {
                j += 1;
            }
            blank(&mut b, i, j);
            i = j;
            continue;
        }
        if c == b'/' && next == b'*' {
            let (mut depth, mut j) = (1, i + 2);
            while j < n && depth > 0 {
                if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            blank(&mut b, i, j);
            i = j;
            continue;
        }
        // raw strings: r"..", r#".."#, br#".."#
        if (c == b'r' || c == b'b') && (i == 0 || !ident(b[i - 1])) {
            let mut j = i;
            if b[j] == b'b' && next == b'r' {
                j += 1;
            }
            if b[j] == b'r' {
                let mut k = j + 1;
                let mut hashes = 0;
                while k < n && b[k] == b'#' {
                    hashes += 1;
                    k += 1;
                }
                if k < n && b[k] == b'"' {
                    let mut end = vec![b'"'];
                    end.extend(std::iter::repeat_n(b'#', hashes));
                    let z = b[k + 1..]
                        .windows(end.len())
                        .position(|w| w == end.as_slice())
                        .map_or(n, |p| k + 1 + p + end.len());
                    blank(&mut b, i, z);
                    i = z;
                    continue;
                }
            }
        }
        if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            blank(&mut b, i, j + 1);
            i = j + 1;
            continue;
        }
        if c == b'\'' {
            if next == b'\\' {
                let mut j = i + 2;
                while j < n && b[j] != b'\'' {
                    j += 1;
                }
                blank(&mut b, i, j + 1);
                i = j + 1;
                continue;
            }
            // one character (of any length in UTF-8) and a quote: a char literal; else a lifetime
            let mut k = i + 2;
            while k < n && (b[k] & 0xC0) == 0x80 {
                k += 1;
            }
            if i + 1 < n && k < n && b[k] == b'\'' {
                blank(&mut b, i, k + 1);
                i = k + 1;
                continue;
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&b).into_owned()
}

/// `s` with its attributes (`#[..]`) blanked.
fn strip_attrs(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' && b.get(i + 1) == Some(&b'[') {
            let (mut depth, mut j) = (0i32, i + 1);
            while j < b.len() {
                match b[j] {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            out.push_str(&" ".repeat(j + 1 - i));
            i = j + 1;
            continue;
        }
        // the cleaned text is ASCII where it matters; keep any other byte's character whole
        let ch = s[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `s` split at its commas outside `<>`, `()` and `[]` (a `->` closes nothing): each part with
/// its offset.
fn split_top(s: &str) -> Vec<(usize, &str)> {
    let b = s.as_bytes();
    let (mut parts, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in b.iter().enumerate() {
        match c {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if !(i > 0 && b[i - 1] == b'-') => depth -= 1,
            b')' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push((start, &s[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push((start, &s[start..]));
    parts
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `pub(crate) name: Type` as `(name, type)` (the type's white space made single).
fn field(part: &str) -> Option<(String, String)> {
    let mut p = part.trim();
    if let Some(rest) = p.strip_prefix("pub") {
        if rest.starts_with(|c: char| c.is_whitespace() || c == '(') {
            p = rest.trim_start();
            if p.starts_with('(') {
                p = p[p.find(')')? + 1..].trim_start();
            }
        }
    }
    let p = p.strip_prefix("r#").unwrap_or(p);
    let name_len = p.find(|c: char| !is_ident(c)).unwrap_or(p.len());
    let name = &p[..name_len];
    if name.is_empty() || !name.starts_with(is_ident_start) {
        return None;
    }
    let rest = p[name_len..].trim_start();
    let ty = rest.strip_prefix(':')?;
    if ty.starts_with(':') {
        return None;
    }
    let ty = ty.split_whitespace().collect::<Vec<_>>().join(" ");
    (!ty.is_empty()).then(|| (name.to_string(), ty))
}

/// Whether `h` names `kw` followed by an identifier (`pub struct Config<T>`).
fn declares(h: &str, kw: &str) -> bool {
    let mut from = 0;
    while let Some(p) = h[from..].find(kw) {
        let at = from + p;
        let before_ok = at == 0 || !h[..at].ends_with(is_ident);
        let after = &h[at + kw.len()..];
        if before_ok
            && after.starts_with(char::is_whitespace)
            && after.trim_start().starts_with(is_ident_start)
        {
            return true;
        }
        from = at + kw.len();
    }
    false
}

/// The module `h` ends with declaring (`#[cfg(test)] mod tests`): its name.
fn mod_name(h: &str) -> Option<&str> {
    let t = h.trim_end();
    let start = t.rfind(|c: char| !is_ident(c)).map_or(0, |i| i + 1);
    let name = &t[start..];
    let before = t[..start].trim_end();
    (!name.is_empty() && before.ends_with("mod") && {
        let kw_at = before.len() - 3;
        kw_at == 0 || !before[..kw_at].ends_with(is_ident)
    })
    .then_some(name)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Struct,
    Enum,
    Variant,
    Test,
    Other,
}

/// One field: its line, name and type.
struct Field {
    line: usize,
    name: String,
    ty: String,
}

/// Every struct and struct-like variant field of `text` (cleaned) outside test modules; the
/// files of its `#[cfg(test)] mod x;` go into `skip`. `orig` is the source (for `#[path]`).
fn fields_of(path: &Path, text: &str, orig: &str, skip: &mut Vec<PathBuf>) -> Vec<Field> {
    let mut out = Vec::new();
    let mut stack: Vec<(Kind, usize)> = Vec::new();
    let mut last = 0;
    for (i, c) in text.char_indices() {
        match c {
            '{' => {
                let header = &text[last..i];
                let h = strip_attrs(header);
                let h = h.trim();
                let parent = stack.last().map(|(k, _)| *k);
                let test_attr = header.replace(' ', "").contains("cfg(test)");
                let last_segment = h.rsplit(',').next().unwrap_or("").trim();
                let kind = if parent == Some(Kind::Test) || (test_attr && mod_name(h).is_some()) {
                    Kind::Test
                } else if declares(h, "struct") {
                    Kind::Struct
                } else if declares(h, "enum") {
                    Kind::Enum
                } else if parent == Some(Kind::Enum)
                    && last_segment.starts_with(|c: char| c.is_ascii_uppercase())
                    && last_segment.chars().all(is_ident)
                {
                    Kind::Variant
                } else {
                    Kind::Other
                };
                stack.push((kind, i + 1));
                last = i + 1;
            }
            '}' => {
                if let Some((kind, start)) = stack.pop() {
                    if matches!(kind, Kind::Struct | Kind::Variant) {
                        let body = strip_attrs(&text[start..i]);
                        for (off, part) in split_top(&body) {
                            if let Some((name, ty)) = field(part) {
                                let lead = part.len() - part.trim_start().len();
                                let at = start + off + lead;
                                let line = text[..at].matches('\n').count() + 1;
                                out.push(Field { line, name, ty });
                            }
                        }
                    }
                }
                last = i + 1;
            }
            ';' => {
                let header = &text[last..i];
                let h = strip_attrs(header);
                if let Some(name) = mod_name(h.trim()) {
                    if header.replace(' ', "").contains("cfg(test)") {
                        let dir = path.parent().unwrap_or(Path::new("."));
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        let base = if matches!(stem, "mod" | "lib" | "main") {
                            dir.to_path_buf()
                        } else {
                            dir.join(stem)
                        };
                        let given = orig.get(last..i).and_then(|a| {
                            let at = a.find("path")?;
                            let q = a[at..].find('"')? + at + 1;
                            let e = a[q..].find('"')? + q;
                            Some(a[q..e].to_string())
                        });
                        match given {
                            Some(p) => skip.push(dir.join(p)),
                            None => {
                                skip.push(base.join(format!("{name}.rs")));
                                skip.push(base.join(name));
                            }
                        }
                    }
                }
                last = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// A name that only looks like a secret's ([`NOT_SECRET_SUFFIXES`], [`NOT_SECRET_PREFIXES`]).
fn looks_public(name: &str) -> bool {
    NOT_SECRET_SUFFIXES.iter().any(|s| name.ends_with(s))
        || NOT_SECRET_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn secret_named(name: &str) -> bool {
    SECRET_WORDS.iter().any(|w| name.contains(w)) && !looks_public(name)
}

/// The type a field holds its values in: a map's value type, else the type itself.
fn held(ty: &str) -> &str {
    for m in ["BTreeMap<", "HashMap<"] {
        if let Some(i) = ty.find(m) {
            let inner = &ty[i + m.len()..];
            let mut depth = 0i32;
            for (k, c) in inner.char_indices() {
                match c {
                    '<' | '(' | '[' => depth += 1,
                    '>' | ')' | ']' => depth -= 1,
                    ',' if depth == 0 => return held(&inner[k + 1..]),
                    _ => {}
                }
            }
        }
    }
    ty
}

fn plain(ty: &str) -> bool {
    let ty = held(ty);
    !ty.contains("Secret<") && PLAIN.iter().any(|p| ty.contains(p))
}

/// A key's raw bytes: `key` or `*_key` held as bytes.
fn raw_key(name: &str, ty: &str) -> bool {
    let ty = held(ty);
    (name == "key" || name.ends_with("_key"))
        && !looks_public(name)
        && !ty.contains("Secret<")
        && (ty.contains("[u8;") || ty.contains("Vec<u8>"))
}

/// Whether `f` holds a secret in a plain type.
fn flagged(f: &Field) -> bool {
    plain(&f.ty) && (secret_named(&f.name) || raw_key(&f.name, &f.ty))
}

/// The `.rs` files under `root` outside `target`, `tests` and `*_tests.rs`.
fn sources(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "target" && name != "tests" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            out.push(p);
        }
    }
}

/// `(file from the repository root, field)` of every flagged field, and every field seen.
fn scan(
    repo: &Path,
) -> (
    Vec<(String, usize, String, String)>,
    Vec<(String, String, String)>,
) {
    let roots = [
        repo.join("iso/crates"),
        repo.join("iso/azworker/token/src"),
        repo.join("iso/azworker/watcher/src"),
        repo.join("apps/azctl/src"),
    ];
    let mut files = Vec::new();
    for r in &roots {
        sources(r, &mut files);
    }
    let mut skip = Vec::new();
    let mut fields = Vec::new();
    for p in &files {
        let orig = std::fs::read(p).unwrap_or_default();
        let text = clean(&orig);
        let orig = String::from_utf8_lossy(&orig);
        fields.push((p.clone(), fields_of(p, &text, &orig, &mut skip)));
    }
    let skipped = |p: &Path| skip.iter().any(|s| p == s || p.starts_with(s));
    let (mut found, mut seen) = (Vec::new(), Vec::new());
    for (p, fs) in fields {
        if skipped(&p) {
            continue;
        }
        let rel = p
            .strip_prefix(repo)
            .unwrap_or(&p)
            .to_string_lossy()
            .replace('\\', "/");
        for f in fs {
            if flagged(&f) {
                found.push((rel.clone(), f.line, f.name.clone(), f.ty.clone()));
            }
            seen.push((rel.clone(), f.name, f.ty));
        }
    }
    (found, seen)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The gate: no field holds a secret in a plain type, outside [`NOT_SECRETS`]; the bypass count is
/// 0; every exception still names a field that exists.
#[test]
fn rf10_no_field_holds_a_secret_outside_a_secret() {
    let repo = repo_root();
    let (found, seen) = scan(&repo);
    // the scan observed the code: thousands of fields, and node.toml's control token as a Secret
    assert!(seen.len() > 2_000, "only {} fields read", seen.len());
    assert!(
        seen.iter()
            .any(|(f, n, t)| f.ends_with("azlin-proto/src/node_toml.rs")
                && n == "control_token"
                && t.contains("Secret<")),
        "node.toml's control token not read as a Secret"
    );
    let mut used = vec![false; NOT_SECRETS.len()];
    let left: Vec<String> = found
        .iter()
        .filter(|(file, _, name, _)| {
            match NOT_SECRETS
                .iter()
                .position(|(f, n, _)| f == file && n == name)
            {
                Some(i) => {
                    used[i] = true;
                    false
                }
                None => true,
            }
        })
        .map(|(file, line, name, ty)| format!("{file}:{line}: {name}: {ty}"))
        .collect();
    assert!(
        left.is_empty(),
        "secrets held in plain types (make each an azlin_proto::Secret, ARCH27 RF10):\n{}",
        left.join("\n")
    );
    let stale: Vec<&(&str, &str, &str)> = NOT_SECRETS
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(e, _)| e)
        .collect();
    assert!(
        stale.is_empty(),
        "NOT_SECRETS names fields that no longer read like a secret's: {stale:?}"
    );
    assert_eq!(BYPASSES.len(), 0, "the bypass count: {BYPASSES:?}");
}

/// The gate's parser on a made-up file: it finds a token, a raw key and a variant's client secret,
/// and nothing in a URL's name, a `Secret`, a test module, a tuple variant or a string literal.
#[test]
fn rf10_the_gate_finds_a_plain_secret_and_nothing_else() {
    let src = r##"
pub struct Config<T: Clone> {
    pub api_token: String,
    /// a "{" in a doc comment and a '{' char: `fn x() { }`
    pub label: &'static str,
    #[serde(default = "nothing")]
    pub token_url: String,
    pub(crate) master_key: [u8; 32],
    pub fine: azlin_proto::Secret<String>,
    pub cb: fn(&str) -> Option<String>,
    issuer_keys: std::collections::BTreeMap<String, Issuer>,
}
pub enum Surface {
    Unit,
    Tuple(String),
    Fields { client_secret: Option<String>, page: String },
}
#[cfg(test)]
mod tests {
    struct Fake { password: String }
}
fn f() { let s = "struct X { token: String }"; let c = '}'; }
"##;
    let mut skip = Vec::new();
    let text = clean(src.as_bytes());
    let fields = fields_of(Path::new("x/src/lib.rs"), &text, src, &mut skip);
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "api_token",
            "label",
            "token_url",
            "master_key",
            "fine",
            "cb",
            "issuer_keys",
            "client_secret",
            "page"
        ],
        "every field of the struct and the variant, none of the test module or the literal"
    );
    let flagged: Vec<(&str, usize)> = fields
        .iter()
        .filter(|f| flagged(f))
        .map(|f| (f.name.as_str(), f.line))
        .collect();
    assert_eq!(
        flagged,
        [("api_token", 3), ("master_key", 8), ("client_secret", 16)]
    );
    // `#[cfg(test)] mod name;` and its `#[path]` are test files
    let src = "#[cfg(test)]\nmod scrub_tests;\n#[cfg(test)]\n#[path = \"t/x.rs\"]\nmod x;\npub mod real;\n";
    let mut skip = Vec::new();
    fields_of(
        Path::new("a/src/m.rs"),
        &clean(src.as_bytes()),
        src,
        &mut skip,
    );
    assert!(
        skip.contains(&PathBuf::from("a/src/m/scrub_tests.rs")),
        "{skip:?}"
    );
    assert!(skip.contains(&PathBuf::from("a/src/t/x.rs")), "{skip:?}");
    assert!(!skip.iter().any(|p| p.ends_with("real.rs")), "{skip:?}");
}

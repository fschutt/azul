//! ARCH27 RF8 acceptance (class K8): in a module converted to the unit types, no public
//! signature or field holds a size or a span as a raw number. A name that says its unit
//! (`*_bytes`, `*_size`, `*_secs`, `*_ms`, `*_millis`, `*_days`, or the unit alone) and a raw
//! integer type is the bug's shape: the next caller passes another unit, or another clock. The
//! converted modules are listed here and only grow; the bypass list is empty and stays so.

/// The modules converted to `crate::units`, by path from `iso/crates/`.
const CONVERTED: &[&str] = &["azlin-proto/src/units.rs", "azinit/src/s3d/offsite.rs"];

/// Signatures a converted module keeps raw, each with its reason. Empty: the gate's bypass count
/// is 0 (ARCH27 RF8 acceptance).
const BYPASS: &[(&str, &str)] = &[];

const SUFFIXES: [&str; 6] = ["_bytes", "_size", "_secs", "_ms", "_millis", "_days"];
const WHOLE: [&str; 6] = ["bytes", "size", "secs", "ms", "millis", "days"];
const RAW: [&str; 14] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

fn says_a_unit(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    WHOLE.contains(&n.as_str()) || SUFFIXES.iter().any(|s| n.ends_with(s))
}

/// Whether a type as written is a raw number: `u64`, `&u64`, `Option<i64>`.
fn raw_type(ty: &str) -> bool {
    let t = ty.trim().trim_start_matches('&').trim();
    let t = t
        .strip_prefix("Option<")
        .and_then(|r| r.strip_suffix('>'))
        .unwrap_or(t)
        .trim();
    RAW.contains(&t)
}

/// The source without its test modules: what `#[cfg(test)]` starts is cut to the file's end
/// (test modules sit at the bottom, or in files of their own).
fn without_tests(src: &str) -> &str {
    src.find("#[cfg(test)]").map_or(src, |i| &src[..i])
}

/// The text up to the bracket that closes the one just before `s` (`open`/`close`); all of `s`
/// when none does.
fn until_close(s: &str, open: char, close: char) -> &str {
    let mut depth = 1usize;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return &s[..i];
            }
        }
    }
    s
}

/// Splits a parameter list at its top-level commas.
fn top_level(list: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0usize);
    for (i, c) in list.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

/// Every raw unit in `src`'s public signatures and fields, as `line: what`.
fn raw_units(src: &str) -> Vec<String> {
    let src = without_tests(src);
    let line_of = |at: usize| src[..at].matches('\n').count() + 1;
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(i) = src[at..].find("pub") {
        let start = at + i;
        at = start + 3;
        // `pub` as a word
        if start > 0
            && src[..start]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let mut rest = &src[start + 3..];
        if rest.starts_with('(') {
            rest = rest.split_once(')').map_or("", |(_, r)| r);
        }
        let rest = rest.trim_start();
        let mut words = rest;
        for kw in ["const ", "async ", "unsafe ", "extern \"C\" "] {
            words = words.strip_prefix(kw).unwrap_or(words).trim_start();
        }
        if let Some(sig) = words.strip_prefix("fn ") {
            let name: String = sig
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let Some(open) = sig.find('(') else { continue };
            let params = until_close(&sig[open + 1..], '(', ')');
            for p in top_level(params) {
                if let Some((n, ty)) = p.split_once(':') {
                    let n = n.trim().trim_start_matches("mut ").trim();
                    if says_a_unit(n) && raw_type(ty) {
                        out.push(format!("{}: fn {name}({})", line_of(start), p.trim()));
                    }
                }
            }
            let after = sig.get(open + 1 + params.len() + 1..).unwrap_or("");
            let ret = after.trim_start().strip_prefix("->").map(|r| {
                let r = r.split(['{', ';']).next().unwrap_or("");
                r.split(" where").next().unwrap_or("")
            });
            if let Some(ret) = ret {
                if says_a_unit(&name) && raw_type(ret) {
                    out.push(format!("{}: fn {name} -> {}", line_of(start), ret.trim()));
                }
            }
            continue;
        }
        // a field: `pub name: Type,`
        let name: String = words
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let Some(ty) = words[name.len()..].trim_start().strip_prefix(':') else {
            continue;
        };
        if ty.starts_with(':') {
            continue; // a path (`pub use a::b`)
        }
        let ty = ty.split([',', '\n', '}']).next().unwrap_or("");
        if says_a_unit(&name) && raw_type(ty) {
            out.push(format!("{}: {name}: {}", line_of(start), ty.trim()));
        }
    }
    out
}

fn read(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The gate itself: every converted module is read, and none holds a raw unit in a public
/// signature or field.
#[test]
fn rf8_no_converted_module_holds_a_raw_size_or_span_in_its_public_api() {
    assert!(BYPASS.is_empty(), "the bypass count is 0: {BYPASS:?}");
    let mut found = Vec::new();
    let mut pub_items = 0usize;
    for rel in CONVERTED {
        let src = read(rel);
        pub_items += without_tests(&src).matches("pub ").count();
        found.extend(raw_units(&src).into_iter().map(|f| format!("{rel}:{f}")));
    }
    assert!(
        pub_items > 20,
        "the gate read the converted modules ({pub_items} pub items)"
    );
    assert!(
        found.is_empty(),
        "raw sizes or spans in the public API of a converted module (use crate::units):\n{}",
        found.join("\n")
    );
}

/// The gate finds what it is there to find: each shape of the bug in a made-up module, and
/// nothing in its typed twin or in a test module.
#[test]
fn rf8_the_gate_finds_a_raw_size_a_raw_span_and_a_raw_field() {
    let bad = "pub fn get(path: &str, max_bytes: usize) -> u8 {}\n\
               pub async fn put(size: u64) {}\n\
               pub(crate) fn lag_secs(now: i64) -> i64 { 0 }\n\
               pub struct S {\n    pub timeout_ms: Option<u64>,\n    pub retention_days: i64,\n}\n";
    let found = raw_units(bad);
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found[0].starts_with("1: fn get(max_bytes"), "{found:?}");
    assert!(
        found.iter().any(|f| f.contains("fn lag_secs -> i64")),
        "{found:?}"
    );
    assert!(
        found.iter().any(|f| f.contains("timeout_ms: Option<u64>")),
        "{found:?}"
    );
    let good = "pub fn get(path: &str, max: ByteSize) -> u8 {}\n\
                pub async fn put(size: ByteSize) {}\n\
                pub fn lag(now: UnixSecs) -> Secs { Secs::ZERO }\n\
                pub fn count(n: u64) -> u64 { n }\n\
                pub use std::time::Duration;\n\
                #[cfg(test)]\nmod tests { pub fn t(size: u64) {} }\n";
    assert_eq!(raw_units(good), Vec::<String>::new());
}

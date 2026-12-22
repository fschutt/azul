//! Pins: values kept in the repository that a test recomputes from the code that uses them (ARCH27
//! RF12). No pin is written by hand or by a replica in another language. Each pin's test (named
//! `rf12_pin_*`) computes the value and compares it with the committed one: a difference fails with
//! the computed value, and with `UPDATE_PINS=1` in the test's environment it writes the computed
//! value in place of the committed one and passes. A pin that guards a rule (the schema's version,
//! a Raft entry's bytes) refuses to be rewritten where the rule says so; its test says why.
//!
//! iso/docs/TESTING.md "Pins" lists every pin and the one command ([`REGENERATE`]). CI only
//! checks: `UPDATE_PINS` in a run where `CI` or `AZ_CI` is set fails every pin test ([`updating`]),
//! so no pin can rewrite itself and pass there.
//!
//! Tests only (the feature `pins`, which the crates turn on in their dev-dependencies): it reads
//! and writes the checkout's files.

#![allow(clippy::panic)]

use std::path::Path;

pub mod gate;
pub mod source;

/// The command that regenerates every pin of the workspace (run in `iso/`).
pub const REGENERATE: &str =
    "UPDATE_PINS=1 cargo test --workspace --features azctl/dev,azinit/dev -- rf12_pin_";

/// Whether this run writes the pins it checks (`UPDATE_PINS=1`). Every pin test asks this first:
/// `UPDATE_PINS` set where CI runs (`CI` or `AZ_CI` set) is refused with a panic, so CI checks.
pub fn updating() -> bool {
    let var = |k: &str| std::env::var(k).ok();
    match mode(
        var("UPDATE_PINS").as_deref(),
        var("CI").as_deref(),
        var("AZ_CI").as_deref(),
    ) {
        Ok(update) => update,
        Err(why) => panic!("{why}"),
    }
}

/// Whether this run is CI's: `CI` or `AZ_CI` is set, and not empty, `false` or `0` (as runners set
/// it). The one reading of the two variables: [`mode`] and the gate kit's `GATE_BASELINE` ask it.
pub fn in_ci(ci: Option<&str>, az_ci: Option<&str>) -> bool {
    let set = |v: Option<&str>| v.is_some_and(|v| !v.is_empty() && v != "false" && v != "0");
    set(ci) || set(az_ci)
}

/// [`updating`]'s rule, from the variables `UPDATE_PINS`, `CI` and `AZ_CI`: whether to write,
/// or why not to run at all. `CI` counts unless empty, `false` or `0` (as runners set it).
pub fn mode(update: Option<&str>, ci: Option<&str>, az_ci: Option<&str>) -> Result<bool, String> {
    let ci_run = in_ci(ci, az_ci);
    match update {
        Some(u) if ci_run => Err(format!(
            "UPDATE_PINS={u} where CI runs (CI or AZ_CI is set): CI only checks the pins. Regenerate them on a checkout ({REGENERATE}) and commit the diff"
        )),
        Some(u) => Ok(u == "1"),
        None => Ok(false),
    }
}

/// What a pin check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pin {
    /// The committed value is the computed one.
    Holds,
    /// It was not, and this run wrote the computed one ([`updating`]).
    Written,
}

/// The first line where `a` and `b` differ (1-based), with both lines.
pub fn first_difference(a: &str, b: &str) -> Option<(usize, String, String)> {
    let (mut la, mut lb) = (a.lines(), b.lines());
    let mut n = 0;
    loop {
        n += 1;
        match (la.next(), lb.next()) {
            (None, None) => {
                // the same lines; only a final line end can differ
                return (a != b).then(|| (n, "(end)".to_string(), "(end)".to_string()));
            }
            (x, y) if x == y => continue,
            (x, y) => {
                return Some((
                    n,
                    x.unwrap_or("(end)").to_string(),
                    y.unwrap_or("(end)").to_string(),
                ))
            }
        }
    }
}

/// File `path` holds exactly `want`, or [`updating`] writes it: [`Pin::Written`]. Otherwise a
/// panic names the first line that differs and the command.
pub fn file(path: &Path, want: &str) -> Pin {
    let update = updating();
    let have = std::fs::read_to_string(path).unwrap_or_default();
    if have == want {
        return Pin::Holds;
    }
    if update {
        if let Err(e) = std::fs::write(path, want) {
            panic!("{}: {e}", path.display());
        }
        eprintln!("UPDATE_PINS: wrote {}", path.display());
        return Pin::Written;
    }
    let (line, committed, generated) =
        first_difference(&have, want).unwrap_or((0, String::new(), String::new()));
    panic!(
        "{} is not what the code makes (line {line}: committed {committed:?}, generated {generated:?}); \
         never edit it by hand, regenerate it: {REGENERATE}",
        path.display()
    );
}

/// The byte range of the value of `const <name>` in Rust source `src`: from after its `=` to the
/// `;` that ends it (outside string literals), trimmed.
fn const_range(src: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let key = format!("const {name}:");
    let at = src.match_indices(&key).map(|(i, _)| i).find(|&i| {
        // `const NAME:`, not `const OTHER_NAME:`
        i == 0 || !src[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_')
    })?;
    let eq = at + src[at..].find('=')?;
    let b = src.as_bytes();
    let (mut i, mut in_str) = (eq + 1, false);
    while i < b.len() {
        match b[i] {
            b'\\' if in_str => i += 1,
            b'"' => in_str = !in_str,
            b';' if !in_str => break,
            _ => {}
        }
        i += 1;
    }
    if i >= b.len() {
        return None;
    }
    let raw = &src[eq + 1..i];
    let start = eq + 1 + (raw.len() - raw.trim_start().len());
    let end = i - (raw.len() - raw.trim_end().len());
    Some(start..end)
}

/// The value of `const <name>` in Rust source `src`, as written (`"…"` for a string).
pub fn const_value<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    const_range(src, name).map(|r| &src[r])
}

/// `src` with the value of `const <name>` replaced by `value` (Rust source).
pub fn with_const(src: &str, name: &str, value: &str) -> Option<String> {
    let r = const_range(src, name)?;
    Some(format!("{}{value}{}", &src[..r.start], &src[r.end..]))
}

/// `const <name>` in the Rust file `path` has the value `want` (as Rust source: `"…"` for a
/// string), or [`updating`] writes it there: [`Pin::Written`]. Otherwise a panic names the
/// committed and the computed value, and the command.
pub fn rust_const(path: &Path, name: &str, want: &str) -> Pin {
    let update = updating();
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let Some(have) = const_value(&src, name) else {
        panic!("{} has no `const {name}: … = …;`", path.display());
    };
    if have == want {
        return Pin::Holds;
    }
    if update {
        let Some(new) = with_const(&src, name, want) else {
            panic!("{}: const {name} not found", path.display());
        };
        if let Err(e) = std::fs::write(path, new) {
            panic!("{}: {e}", path.display());
        }
        eprintln!("UPDATE_PINS: {name} in {} is {want}", path.display());
        return Pin::Written;
    }
    panic!(
        "{name} in {} is {have}, the code makes {want}; never edit it by hand, regenerate it: {REGENERATE}",
        path.display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "/// a doc\npub const OTHER_PIN: &str = \"a;b\";\npub const PIN: &str = \"x\\\";y\";\nconst N: i64 = 7;\n";

    #[test]
    fn a_const_is_found_by_its_whole_name_and_its_value_ends_at_its_own_semicolon() {
        assert_eq!(const_value(SRC, "OTHER_PIN"), Some("\"a;b\""));
        assert_eq!(
            const_value(SRC, "PIN"),
            Some("\"x\\\";y\""),
            "not OTHER_PIN's"
        );
        assert_eq!(const_value(SRC, "N"), Some("7"));
        assert_eq!(const_value(SRC, "MISSING"), None);
    }

    #[test]
    fn a_const_is_rewritten_in_place_and_nothing_else_changes() {
        let new = with_const(SRC, "PIN", "\"z\"").unwrap();
        assert_eq!(
            new,
            "/// a doc\npub const OTHER_PIN: &str = \"a;b\";\npub const PIN: &str = \"z\";\nconst N: i64 = 7;\n"
        );
        assert_eq!(
            with_const(&new, "N", "8").unwrap().lines().last(),
            Some("const N: i64 = 8;")
        );
    }

    /// TESTREVIEW (report 3): with UPDATE_PINS set in CI every pin would rewrite itself and pass.
    /// CI is refused, whatever UPDATE_PINS says; outside it only `1` writes.
    #[test]
    fn rf12_update_pins_is_refused_where_ci_runs() {
        assert_eq!(mode(None, None, None), Ok(false));
        assert_eq!(mode(Some("1"), None, None), Ok(true));
        assert_eq!(mode(Some("yes"), None, None), Ok(false), "only 1 writes");
        assert_eq!(mode(None, Some("true"), None), Ok(false), "CI checks");
        let err = mode(Some("1"), Some("true"), None).unwrap_err();
        assert!(
            err.contains("CI only checks") && err.contains("UPDATE_PINS=1"),
            "{err}"
        );
        assert!(
            mode(Some("0"), Some("1"), None).is_err(),
            "any UPDATE_PINS in CI"
        );
        assert!(mode(Some("1"), None, Some("1")).is_err(), "AZ_CI too");
        assert_eq!(
            mode(Some("1"), Some("false"), None),
            Ok(true),
            "CI=false is no CI"
        );
        assert_eq!(mode(Some("1"), Some(""), None), Ok(true));
    }

    #[test]
    fn the_first_difference_names_its_line() {
        assert_eq!(first_difference("a\nb\n", "a\nb\n"), None);
        assert_eq!(
            first_difference("a\nb\n", "a\nc\n"),
            Some((2, "b".to_string(), "c".to_string()))
        );
        assert_eq!(
            first_difference("a\n", "a\nb\n"),
            Some((2, "(end)".to_string(), "b".to_string()))
        );
        assert!(first_difference("a", "a\n").is_some());
    }
}

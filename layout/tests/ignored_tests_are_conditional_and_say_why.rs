//! A test of the tree is ignored only where a CONDITION says so, and the ignore says why. An
//! unconditional ignore is a decision to stop looking, and a test that does not run checks nothing;
//! a test that is red is fixed in the code or in the test, a dump or a measurement is a tool. But a
//! test that asserts a real law and needs what one machine has and another has not - a Linux
//! desktop's kernel, a Mac's keychain, a network that carries multicast, the vendor's engine, a
//! person's account - is a good test: it is ignored where it cannot run, and runs where it can.
//!
//! The allowed shape is `cfg_attr(<condition>, ignore = "<why>")`, with
//!
//! * a condition that is `miri`, `target_os = "..."` or `feature = "..."` (the platform the test
//!   is for; the cargo feature, off by default, that a person with the thing switches on, as
//!   `cargo test --features real-network-tests`), alone or under `not(..)`, `any(..)`, `all(..)`;
//! * a reason that is a string with a word in it.
//!
//! Forbidden: an ignore with no condition (with a reason or without), a condition of another kind
//! (`windows`, `unix`, `test`, `debug_assertions`: say `target_os = "windows"`), an ignore with no
//! reason or an empty one.
//!
//! The gate reads every `.rs` file of the workspace (`core`, `css`, `layout`, `dll`, `doc`,
//! `webrender`, `examples`, ... but not `target` or `third_party`) and fails by file and line. It
//! reads files, not the crate: it keeps working whatever the layout API does, and a directory or a
//! file it cannot read fails it by name - an unread file is not a file with nothing ignored in it.
//! An attribute is found where a line, trimmed, begins with it (a comment, a doc line and a string
//! that talks about one are none, so this file can say the word in a sentence), and it is read to
//! its closing bracket, over as many lines as it takes (a reason holds brackets and commas).

use std::{
    fs,
    path::{Path, PathBuf},
};

/// A part of the tree with a rule of its own for the same thing: `iso/scripts/ignored-tests.tsv` holds one row for every ignored
/// test of `iso` (what it needs, who runs it), and the gate `g10_every_ignored_test_has_a_row` of azctl compares both ways.
const OWN_RULE: &str = "iso/";

/// The directories that hold no sources of ours.
const SKIPPED_DIRS: &[&str] = &["target", ".git", "node_modules", "third_party"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crate sits in the workspace")
        .to_path_buf()
}

/// Every `.rs` file below `dir`, from the workspace root, `/`-separated. A directory or a file
/// that cannot be read fails the walk by name.
fn rust_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()));
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry
            .file_type()
            .unwrap_or_else(|e| panic!("cannot stat {}: {e}", path.display()));
        if kind.is_dir() {
            if !SKIPPED_DIRS.contains(&name.as_str()) {
                rust_files(root, &path, out);
            }
        } else if name.ends_with(".rs") {
            let relative = path
                .strip_prefix(root)
                .expect("below the root")
                .to_string_lossy()
                .replace('\\', "/");
            out.push(relative);
        }
    }
}

/// The attribute that begins at byte `at` of `source` (at its `#[`), to its closing bracket: strings
/// are skipped, so a reason may hold brackets and commas. The rest of the source when it never closes.
fn attribute_at(source: &str, at: usize) -> &str {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (i, c) in source[at..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &source[at..at + i + 1];
                }
            }
            _ => {}
        }
    }
    &source[at..]
}

/// `text` cut at its commas outside parentheses, brackets and strings.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut from = 0;
    for (i, c) in text.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[from..]);
    parts
}

/// The inside of `name(..)` when `text` is exactly that call.
fn call_inside<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(name)?.trim_start();
    rest.strip_prefix('(')?.strip_suffix(')')
}

/// Whether `text` is a string literal with a word in it (a `\` at the end of a line is no word).
fn is_a_reason(text: &str) -> bool {
    let text = text.trim();
    let Some(inside) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) else {
        return false;
    };
    inside.replace("\\\n", " ").chars().any(char::is_alphanumeric)
}

/// Why `condition` is not one of the allowed ones, when it is not.
fn condition_wrong(condition: &str) -> Option<String> {
    let condition = condition.trim();
    if condition == "miri" {
        return None;
    }
    if let Some(inside) = call_inside(condition, "not") {
        let operands = split_top_level(inside);
        if operands.len() != 1 {
            return Some(format!("`{condition}`: `not` takes one condition"));
        }
        return condition_wrong(operands[0]);
    }
    for combinator in ["any", "all"] {
        if let Some(inside) = call_inside(condition, combinator) {
            for operand in split_top_level(inside) {
                if let Some(why) = condition_wrong(operand) {
                    return Some(why);
                }
            }
            return None;
        }
    }
    if let Some((key, value)) = condition.split_once('=') {
        let (key, value) = (key.trim(), value.trim());
        let named = value.len() > 2 && value.starts_with('"') && value.ends_with('"');
        if (key == "target_os" || key == "feature") && named {
            return None;
        }
    }
    Some(format!(
        "the condition `{condition}` is none of `miri`, `target_os = \"..\"`, `feature = \"..\"` \
         (alone or under `not`, `any`, `all`)"
    ))
}

/// What is wrong with the attribute `attribute` (`#[...]`) when it ignores a test; `Ok(false)` when it
/// ignores none.
fn judged(attribute: &str) -> Result<bool, String> {
    let inside = attribute
        .strip_prefix("#[")
        .map(|rest| rest.strip_suffix(']').unwrap_or(rest))
        .unwrap_or(attribute)
        .trim();
    let word_ends = |text: &str, word: &str| {
        text.strip_prefix(word)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    };
    if word_ends(inside, "ignore") {
        return Err(String::from(
            "an ignore with no condition: give it one (`cfg_attr(not(target_os = \"linux\"), ignore = \"why\")`, \
             `cfg_attr(not(feature = \"real-...\"), ignore = \"why\")`), or fix the test, or remove it",
        ));
    }
    let Some(call) = call_inside(inside, "cfg_attr") else {
        return Ok(false);
    };
    let parts = split_top_level(call);
    let (condition, attributes) = parts.split_first().expect("a split has a first part");
    let mut ignores = false;
    for piece in attributes {
        let piece = piece.trim();
        if !word_ends(piece, "ignore") {
            continue;
        }
        ignores = true;
        let reason = piece["ignore".len()..].trim_start();
        match reason.strip_prefix('=') {
            Some(literal) if is_a_reason(literal) => {}
            _ => {
                return Err(String::from(
                    "an ignore with no reason: `ignore = \"what it needs\"`, a string with a word in it",
                ))
            }
        }
    }
    if !ignores {
        return Ok(false);
    }
    match condition_wrong(condition) {
        Some(why) => Err(why),
        None => Ok(true),
    }
}

/// Every ignore of `source` that is not in order: `(line, why)`.
fn ignores_out_of_order(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut offset = 0;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let trimmed = chunk.trim_start();
        let begins = trimmed.starts_with(&["#[", "ignore"].concat())
            || trimmed.starts_with("#[cfg_attr(");
        if begins {
            let at = offset + (chunk.len() - trimmed.len());
            if let Err(why) = judged(attribute_at(source, at)) {
                found.push((index + 1, why));
            }
        }
        offset += chunk.len();
    }
    found
}

/// Every ignore of the workspace that is not in order: `(file, line, why)`.
fn ignored_tests_found() -> Vec<(String, usize, String)> {
    let root = workspace_root();
    let mut files = Vec::new();
    rust_files(&root, &root, &mut files);
    files.retain(|file| !file.starts_with(OWN_RULE));
    files.sort();
    assert!(
        files.len() > 1000,
        "the scan read {} files: the wrong place ({})",
        files.len(),
        root.display()
    );
    let mut found = Vec::new();
    for file in &files {
        // (bytes, read as lossy text: a source with a byte that is no UTF-8 is still read, not skipped)
        let bytes = fs::read(root.join(file)).unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        let source = String::from_utf8_lossy(&bytes);
        // (the search of the standard library is fast even in a debug build; the lines of a
        // hundred megabytes of sources are not)
        if !source.contains("ignore") {
            continue;
        }
        for (line, why) in ignores_out_of_order(&source) {
            found.push((file.clone(), line, why));
        }
    }
    found
}

#[test]
fn every_ignore_of_the_tree_names_its_condition_and_its_reason() {
    let lines: Vec<String> = ignored_tests_found()
        .iter()
        .map(|(file, line, why)| format!("  {file}:{line}: {why}"))
        .collect();
    assert!(
        lines.is_empty(),
        "tests that are ignored out of order - an ignore says where it holds and why, or the test is \
         fixed, made hermetic or removed (a measurement or a dump is a tool, not a test):\n{}",
        lines.join("\n")
    );
}

/// The unconditional attribute, spelled in two pieces so that this file holds none.
fn plain_ignore(rest: &str) -> String {
    format!("#[{}{rest}", "ignore")
}

/// The shapes that are in order: every platform and feature condition a test is ignored on, with a reason.
#[test]
fn the_allowed_shapes_pass() {
    for allowed in [
        "#[cfg_attr(miri, ignore = \"Miri cannot dlopen\")]",
        "#[cfg_attr(not(target_os = \"linux\"), ignore = \"needs the kernel's modules\")]",
        "#[cfg_attr(target_os = \"macos\", ignore = \"a Mac thing\")]",
        "#[cfg_attr(not(feature = \"real-network-tests\"), ignore = \"needs multicast\")]",
        "#[cfg_attr(feature = \"slow\", ignore = \"takes minutes\")]",
        "#[cfg_attr(any(not(target_os = \"linux\"), not(feature = \"f\")), ignore = \"both\")]",
        "#[cfg_attr(all(target_os = \"macos\", not(feature = \"f\")), ignore = \"a Mac without f\")]",
        "#[cfg_attr(not(target_os = \"linux\"),   ignore  =  \"spaces are no matter\"  )]",
        // a reason may hold brackets, parentheses and commas, and run on over lines
        "#[cfg_attr(miri, ignore = \"a (b) [c], d\")]",
        "#[cfg_attr(\n    not(feature = \"f\"),\n    ignore = \"first \\\n     second ]\"\n)]",
        // an attribute that is no ignore is none of the gate's business
        "#[cfg_attr(feature = \"serde\", derive(Debug))]",
        "#[cfg_attr(windows, inline)]",
        "#[test]",
    ] {
        let source = format!("fn before() {{}}\n    {allowed}\nfn after() {{}}\n");
        assert_eq!(ignores_out_of_order(&source), vec![], "{allowed}");
    }
}

/// The shapes that are not: an ignore with no condition, one of another kind, one with no reason.
#[test]
fn the_forbidden_shapes_fail_each_once() {
    let forbidden = [
        plain_ignore("]"),
        plain_ignore(" = \"why\"]"),
        plain_ignore(" = \"\"]"),
        "#[cfg_attr(miri, ignore)]".to_string(),
        "#[cfg_attr(miri, ignore = \"\")]".to_string(),
        "#[cfg_attr(miri, ignore = \"  \")]".to_string(),
        "#[cfg_attr(miri, ignore = reason)]".to_string(),
        "#[cfg_attr(not(target_os = \"linux\"), ignore(\"why\"))]".to_string(),
        "#[cfg_attr(windows, ignore = \"x\")]".to_string(),
        "#[cfg_attr(unix, ignore = \"x\")]".to_string(),
        "#[cfg_attr(test, ignore = \"x\")]".to_string(),
        "#[cfg_attr(debug_assertions, ignore = \"x\")]".to_string(),
        "#[cfg_attr(target_arch = \"x86_64\", ignore = \"x\")]".to_string(),
        "#[cfg_attr(target_os = linux, ignore = \"x\")]".to_string(),
        "#[cfg_attr(feature = \"\", ignore = \"x\")]".to_string(),
        "#[cfg_attr(any(miri, windows), ignore = \"x\")]".to_string(),
        "#[cfg_attr(not(miri, miri), ignore = \"x\")]".to_string(),
        "#[cfg_attr(not(windows), ignore = \"x\")]".to_string(),
        "#[cfg_attr(\n    windows,\n    ignore = \"x\"\n)]".to_string(),
    ];
    for bad in forbidden {
        let source = format!("fn before() {{}}\n{bad}\nfn after() {{}}\n");
        let found = ignores_out_of_order(&source);
        assert_eq!(found.len(), 1, "{bad}: {found:?}");
        assert_eq!(found[0].0, 2, "{bad}: it is on the second line");
    }
}

/// The reader finds the attribute where it begins a line, and nothing that only talks about one.
#[test]
fn the_reader_finds_the_attribute_and_not_the_talk_about_it() {
    let plain = plain_ignore("]");
    for talk in [
        format!("/// not {plain}"),
        format!("// {plain}"),
        format!("let s = \"{plain}\";"),
        "// #[cfg_attr(windows, ignore = \"x\")]".to_string(),
        "/// `#[cfg_attr(miri, ignore)]` ignores a test under Miri".to_string(),
    ] {
        let source = format!("{talk}\nfn a() {{}}\n");
        assert_eq!(ignores_out_of_order(&source), vec![], "{talk}");
    }
    // on the line it is on, with the indentation of a test module
    let source = format!("mod tests {{\n    #[test]\n    {plain}\n    fn t() {{}}\n}}\n");
    assert_eq!(ignores_out_of_order(&source).len(), 1);
    assert_eq!(ignores_out_of_order(&source)[0].0, 3);
}

/// The text of an attribute is read to its bracket, over lines, past the brackets of its reason.
#[test]
fn an_attribute_is_read_to_its_closing_bracket() {
    let source = "#[cfg_attr(miri, ignore = \"a ] b\")]\nfn t() {}\n";
    assert_eq!(
        attribute_at(source, 0),
        "#[cfg_attr(miri, ignore = \"a ] b\")]"
    );
    let source = "#[cfg_attr(\n  miri,\n  ignore = \"x\"\n)]\nfn t() {}\n";
    assert_eq!(
        attribute_at(source, 0),
        "#[cfg_attr(\n  miri,\n  ignore = \"x\"\n)]"
    );
}

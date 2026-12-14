//! Gate: no shell script of the repository defines a function or an alias named `say` or `afplay`.
//!
//! On a Mac `say` is `/usr/bin/say`, which speaks its arguments aloud, and `afplay` plays a sound file. A script that defines its own `say`
//! to print a line (`say() { echo "PROOF $*"; }`) is harmless on a runner, but when a fragment of it is pasted or run in the shell of a Mac
//! WITHOUT the definition, every `say "..."` line of the fragment is spoken. That happened: twelve lines of a proof script were spoken by the
//! machine of the owner. The helper of a script that prints a line is called `note` (or `log`, `step`); this gate fails when a script of the
//! repository defines either name, so that the mistake cannot come back.
//!
//! What is read: every file of the checkout that is a shell script (extension `.sh`, `.bash` or `.zsh`, or no extension and a `#!` line that
//! names a shell). What counts as a definition: `say() {`, `say () {`, `function say {`, `function say() {`, `alias say=...`, anywhere in a line
//! that is no comment. A CALL of the real program (`say -o file.aiff "text"`, `/usr/bin/say`) is not a definition and is not this gate's business.

use std::path::{Path, PathBuf};

use azul_srcgate::workspace;

/// The names that a shell script must not define: each of them is a program of macOS that makes sound.
const SPEAKERS: &[&str] = &["say", "afplay"];

/// What is said about a finding.
const REASON: &str = "macOS speaks it when a fragment of this script runs in a Mac shell (say is /usr/bin/say, afplay plays a file): name the helper `note`";

/// Folders that hold no sources of ours.
const SKIPPED: &[&str] = &[".git", "node_modules", "third_party"];

/// The largest file read: a script is far smaller.
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// Fewer scripts than this means the walk is broken, not that the repository is clean.
const LEAST_SCRIPTS: usize = 200;

/// A build directory: `target`, and the `target-<platform>` ones a runner keeps beside it.
fn is_build_directory(name: &str) -> bool {
    name == "target" || name.starts_with("target-")
}

/// Every file under `dir`; a link is not followed, so that a cycle cannot make the walk endless.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            if !SKIPPED.contains(&name.as_str()) && !is_build_directory(&name) {
                walk(&entry.path(), out);
            }
        } else if kind.is_file() {
            out.push(entry.path());
        }
    }
}

/// Is this file a shell script? By its extension, or, when it has none, by its first line.
fn is_shell_script(relative: &str, text: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    match name.rsplit_once('.') {
        Some((_, extension)) => matches!(extension, "sh" | "bash" | "zsh"),
        None => {
            let first = text.lines().next().unwrap_or("");
            first.strip_prefix("#!").is_some_and(|line| line.split(|c: char| c == '/' || c.is_whitespace()).any(|word| matches!(word, "sh" | "bash" | "zsh")))
        }
    }
}

/// Does this line define a function or an alias named `name`?
fn defines(line: &str, name: &str) -> bool {
    if line.trim_start().starts_with('#') {
        return false;
    }
    for (at, _) in line.match_indices(name) {
        let before = &line[..at];
        let after = &line[at + name.len()..];
        // a whole name: not the end of a longer one, of a path, of an option or of a dotted name
        if before.chars().next_back().is_some_and(|c| !(c.is_whitespace() || matches!(c, ';' | '&' | '|' | '{' | '('))) {
            continue;
        }
        let word_before = before.trim_end().rsplit(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '{' | '(')).next().unwrap_or("");
        let after_name = after.trim_start();
        // `say() {` and `say () {`
        if let Some(rest) = after_name.strip_prefix('(') {
            if rest.trim_start().starts_with(')') && after.chars().next().is_none_or(|c| c.is_whitespace() || c == '(') {
                return true;
            }
        }
        // `function say {` and `function say() {`
        if word_before == "function" && after.chars().next().is_none_or(|c| c.is_whitespace() || matches!(c, '{' | '(' | ';')) {
            return true;
        }
        // `alias say=...`
        if word_before == "alias" && after.starts_with('=') {
            return true;
        }
    }
    false
}

/// One sentence for each line of `text` (the file `relative`) that defines a speaker. Empty when the file is in order.
fn violations(relative: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        for name in SPEAKERS {
            if defines(line, name) {
                found.push(format!("{relative}:{}: defines `{name}`: {REASON}: {}", index + 1, line.trim()));
            }
        }
    }
    found
}

#[test]
fn no_shell_script_defines_say_or_afplay() {
    let root = workspace();
    let mut files = Vec::new();
    walk(&root, &mut files);
    let (mut scripts, mut found) = (0, Vec::new());
    for path in files {
        let relative = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_TEXT_BYTES) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue; // not text: no script
        };
        if !is_shell_script(&relative, &text) {
            continue;
        }
        scripts += 1;
        found.extend(violations(&relative, &text));
    }
    assert!(scripts >= LEAST_SCRIPTS, "only {scripts} shell scripts were found under {}: the walk is broken", root.display());
    assert!(found.is_empty(), "a shell script defines a name that macOS speaks:\n{}", found.join("\n"));
}

// ---- the rule itself, on planted and clean lines ----

#[test]
fn a_function_or_an_alias_of_either_name_is_found_in_every_way_it_is_written() {
    for planted in [
        "say() { echo \"PROOF $*\"; }",
        "  say(){ echo \"$*\"; }",
        "say () { echo \"$*\"; }",
        "function say { echo \"$*\"; }",
        "function say() { echo \"$*\"; }",
        "setup; say() { :; }",
        "[ -n \"$X\" ] && { say() { :; }; }",
        "alias say='echo'",
        "alias afplay=true",
        "afplay() { :; }",
    ] {
        assert!(SPEAKERS.iter().any(|name| defines(planted, name)), "not found: {planted}");
        assert_eq!(violations("x.sh", planted).len(), 1, "{planted}");
    }
}

#[test]
fn a_call_a_comment_another_name_and_a_variable_are_not_a_definition() {
    for clean in [
        "say \"a line\"",
        "  say -o /tmp/en.aiff \"Please move the label\"",
        "/usr/bin/say \"x\"",
        "# say() { echo; }",
        "note() { echo \"PROOF $*\"; }",
        "says() { :; }",
        "essay() { :; }",
        "my-say() { :; }",
        "./say() { :; }",
        "say=$1",
        "echo say",
        "echo \"the numbers say so\"",
        "afplay sound.wav",
        "unalias say",
    ] {
        assert!(violations("x.sh", clean).is_empty(), "found by mistake: {clean}");
    }
}

#[test]
fn a_shell_script_is_known_by_its_extension_or_by_its_first_line() {
    assert!(is_shell_script("scripts/a.sh", ""));
    assert!(is_shell_script("scripts/a.bash", ""));
    assert!(is_shell_script("a.zsh", ""));
    assert!(is_shell_script("scripts/run", "#!/usr/bin/env bash\necho\n"));
    assert!(is_shell_script("scripts/run", "#!/bin/sh\n"));
    assert!(is_shell_script("scripts/run", "#!/bin/zsh -e\n"));
    assert!(!is_shell_script("scripts/a.py", "#!/usr/bin/env python3\n"));
    assert!(!is_shell_script("scripts/run", "#!/usr/bin/env python3\n"));
    assert!(!is_shell_script("scripts/run", "echo\n"));
    assert!(!is_shell_script("notes.md", "say() { :; }\n"));
}

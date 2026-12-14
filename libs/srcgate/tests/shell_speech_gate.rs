//! Gate: no shell script of the repository defines a function or an alias named `say` or `afplay`, and none runs one of them to make sound.
//!
//! On a Mac `say` is `/usr/bin/say`, which speaks its arguments aloud, and `afplay` plays a sound file. A script that defines its own `say`
//! to print a line (`say() { echo "PROOF $*"; }`) is harmless on a runner, but when a fragment of it is pasted or run in the shell of a Mac
//! WITHOUT the definition, every `say "..."` line of the fragment is spoken. That happened: twelve lines of a proof script were spoken by the
//! machine of the owner. The helper of a script that prints a line is called `note` (or `log`, `step`); this gate fails when a script of the
//! repository defines either name, so that the mistake cannot come back.
//!
//! Two rules, for every file of the checkout that is a shell script (extension `.sh`, `.bash` or `.zsh`, or no extension and a `#!` line that
//! names a shell), in every line that is no comment:
//! 1. A DEFINITION fails: `say() {`, `say () {`, `function say {`, `function say() {`, `alias say=...`.
//! 2. A COMMAND that makes sound fails: a line whose command word is `say` or `afplay` (also after `;`, `&&`, `|`, `if`, `then`, `$(`, behind a
//!    path such as `/usr/bin/say`, behind `sudo` or `env VAR=1`), or an `osascript` command that has the word `speak` or `say` in its
//!    arguments. The one exception is `say ... -o FILE` (or `--output-file`), which writes the speech to a file and makes no sound.
//!
//! The scan is simple, line by line, and does not catch: a command word made of a variable (`$SAY "hi"`) or built by `eval`, `xargs say`, a
//! speaker inside a double-quoted `"$(say hi)"`, a speaker started by another program (`ssh mac say hi`), `-o` glued to its file (`-ofile`). It
//! can flag, by mistake, a line of a heredoc or of a multi-line string that starts with the word `say` (its text is scanned like code); such a
//! line is reworded or the text is written with `note`.

use std::path::{Path, PathBuf};

use azul_srcgate::workspace;

/// The names that a shell script must not define: each of them is a program of macOS that makes sound.
static SPEAKERS: &[&str] = &["say", "afplay"];

/// What is said about a definition.
static REASON: &str = "macOS speaks it when a fragment of this script runs in a Mac shell (say is /usr/bin/say, afplay plays a file): name the helper `note`";

/// What is said about a command that makes sound.
static CALL_REASON: &str = "this makes sound on a Mac; write the speech to a file with `say -o FILE`, or print the line with `note`";

/// Words that come before the command word of a command and are not it: `if say ...`, `sudo say ...`, `env FOO=1 say ...`.
static SKIP_WORDS: &[&str] = &["if", "then", "else", "elif", "do", "while", "until", "!", "time", "exec", "sudo", "command", "nohup", "env"];

/// Folders that hold no sources of ours.
static SKIPPED: &[&str] = &[".git", "node_modules", "third_party"];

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

/// The words of each simple command of a line, quotes taken off. A command ends at `;`, `&`, `|`, `(`, `)`, `{`, `}` or a backtick outside
/// quotes, so that `a && say x` and `x=$(say hi)` have a command that starts with `say`. A `#` at the start of a word begins a comment.
fn commands(line: &str) -> Vec<Vec<String>> {
    let (mut out, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let (mut in_word, mut quote) = (false, None);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' {
                word.extend(chars.next());
            } else {
                word.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                in_word = true;
            }
            '\\' => {
                word.extend(chars.next());
                in_word = true;
            }
            '#' if !in_word => break,
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            ';' | '&' | '|' | '(' | ')' | '{' | '}' | '`' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
                if !words.is_empty() {
                    out.push(std::mem::take(&mut words));
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    if !words.is_empty() {
        out.push(words);
    }
    out
}

/// The program a command starts, without its folder, and its arguments: the first word that is no assignment (`VAR=1`) and no word of
/// [`SKIP_WORDS`].
fn program(words: &[String]) -> Option<(&str, &[String])> {
    let at = words.iter().position(|w| {
        let assignment = w.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'));
        !assignment && !SKIP_WORDS.contains(&w.as_str())
    })?;
    let first = words[at].as_str();
    Some((first.rsplit('/').next().unwrap_or(first), &words[at + 1..]))
}

/// The program that a command of this line starts and that makes sound, if there is one: `say` unless it writes a file with `-o FILE`,
/// `afplay`, and `osascript` with `speak` or `say` in its arguments.
fn speaks(line: &str) -> Option<&'static str> {
    for words in commands(line) {
        let Some((name, args)) = program(&words) else { continue };
        match name {
            "say" if !args.iter().any(|a| a == "-o" || a.starts_with("--output-file")) => return Some("say"),
            "afplay" => return Some("afplay"),
            "osascript" if args.iter().any(|a| a.split(|c: char| !c.is_alphanumeric()).any(|w| w == "speak" || w == "say")) => return Some("osascript"),
            _ => {}
        }
    }
    None
}

/// One sentence for each line of `text` (the file `relative`) that defines a speaker or runs one that makes sound. Empty when the file is in
/// order. A line that defines one is said once, as a definition.
fn violations(relative: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let at = index + 1;
        let defined: Vec<&&str> = SPEAKERS.iter().filter(|name| defines(line, name)).collect();
        for name in &defined {
            found.push(format!("{relative}:{at}: defines `{name}`: {REASON}: {}", line.trim()));
        }
        if defined.is_empty() {
            if let Some(name) = speaks(line) {
                found.push(format!("{relative}:{at}: runs `{name}`: {CALL_REASON}: {}", line.trim()));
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
    assert!(found.is_empty(), "a shell script defines or runs what macOS speaks or plays:\n{}", found.join("\n"));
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
fn a_comment_another_name_a_variable_and_the_word_in_a_text_are_no_definition_and_no_command() {
    for clean in [
        "# say() { echo; }",
        "note() { echo \"PROOF $*\"; }",
        "says() { :; }",
        "essay() { :; }",
        "my-say() { :; }",
        "say=$1",
        "echo say",
        "echo \"the numbers say so\"",
        "unalias say",
    ] {
        assert!(violations("x.sh", clean).is_empty(), "found by mistake: {clean}");
    }
}

#[test]
fn a_command_that_speaks_or_plays_fails_unless_it_writes_a_file() {
    // flagged: the command word is say or afplay, wherever a command can start in a line
    for planted in [
        "say \"hello\"",
        "  say hello",
        "afplay x.wav",
        "/usr/bin/say \"hello\"",
        "echo ready; say \"hello\"",
        "make && afplay done.wav",
        "cat list | say",
        "if say \"hello\"; then :; fi",
        "x=$(say \"hello\")",
        "sudo say \"hello\"",
        "env LANG=C say \"hello\"",
        "LANG=C say \"hello\"",
        "say -v Anna \"hallo\"",
        "say -v '?'",
        "osascript -e 'say \"hello\"'",
        "osascript -e \"tell application \\\"Speech\\\" to speak \\\"hi\\\"\"",
    ] {
        let found = violations("x.sh", planted);
        assert_eq!(found.len(), 1, "not flagged: {planted}");
        assert!(found[0].contains("x.sh:1: runs `") && found[0].contains("makes sound"), "{}", found[0]);
    }
    // passes: a file is written, a comment, text after the first word, another program, another word
    for clean in [
        "say -o x.aiff \"hello\"",
        "  say -v Anna -o /tmp/de.aiff \"Bitte\"",
        "say --output-file=x.aiff \"hello\"",
        "if say -v Anna -o /tmp/de.aiff \"hallo\"; then :; fi",
        "/usr/bin/say -o x.aiff \"hello\"",
        "# say \"hi\"",
        "echo hi # say \"hi\"",
        "echo \"say hello\"",
        "echo 'afplay x.wav; say hi'",
        "printf '%s\\n' \"run: say hello\"",
        "grep -q say file",
        "osascript -e 'tell application \"Simulator\" to activate'",
        "osascript -e 'tell app \"System Events\" to set dark mode to true'",
        "afplayer x.wav",
        "mysay hello",
        "note \"say hello\"",
    ] {
        assert!(violations("x.sh", clean).is_empty(), "flagged by mistake: {clean}");
    }
    // a definition is said once, as a definition, not a second time as a command
    let found = violations("x.sh", "say() { echo \"$*\"; }");
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("defines `say`"), "{}", found[0]);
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

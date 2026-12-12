//! The examples of the Sync SDK page must read as a good programmer of each language writes them.
//! The checks are mechanical: no comment, a width and a depth limit, a line budget, the import of
//! the sync library, no try block, and one connection for each program. Each test collects every
//! violation of every program, so that one run shows them all.

use super::*;

/// The widest line of an example.
const WIDTH: usize = lang::text::WIDTH;

/// The deepest nesting of an example, in levels of its own indent. With no `use` block and no
/// `Using.Manager`, every language needs the same depth: its frame, a loop and the body of the loop.
fn depth_limit(_lang: &str) -> usize {
    4
}

/// Replaces the inside of every string literal with spaces, so that a marker in a string is not
/// seen as a comment. `quotes` are the characters that open a string in the language.
fn without_strings(src: &str, quotes: &[char]) -> String {
    let mut out = String::with_capacity(src.len());
    let mut open: Option<char> = None;
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        match open {
            Some(q) => {
                if c == '\\' {
                    out.push(' ');
                    if let Some(n) = chars.next() {
                        out.push(if n == '\n' { '\n' } else { ' ' });
                    }
                } else if c == q {
                    open = None;
                    out.push(c);
                } else {
                    out.push(if c == '\n' { '\n' } else { ' ' });
                }
            }
            None if quotes.contains(&c) => {
                open = Some(c);
                out.push(c);
            }
            None => out.push(c),
        }
    }
    out
}

/// The markers that start a comment in a language, and the quotes of its strings.
fn comment_rules(lang: &str) -> (&'static [&'static str], &'static [char]) {
    match lang {
        "python" | "ruby" | "crystal" => (&["#"], &['"', '\'']),
        "lua" => (&["--"], &['"', '\'']),
        "haskell" => (&["--", "{-"], &['"']),
        "ocaml" => (&["(*"], &['"']),
        "fortran" => (&["!"], &['"', '\'']),
        "pascal" => (&["//", "(*"], &['\'']),
        "node" | "java" | "kotlin" | "scala" | "csharp" | "swift" | "go" | "zig" | "d" | "rust" => {
            (&["//", "/*"], &['"'])
        }
        _ => (&["//", "/*"], &['"']),
    }
}

/// The comments of a program: the lines that carry one.
fn comments(lang: &str, program: &str) -> Vec<String> {
    let (markers, quotes) = comment_rules(lang);
    let plain = without_strings(program, quotes);
    let mut found = Vec::new();
    for (n, (line, shown)) in plain.lines().zip(program.lines()).enumerate() {
        let mut hit = markers.iter().any(|m| line.contains(m));
        if lang == "pascal" && line.contains('{') && !line.contains("{$") {
            hit = true;
        }
        if lang == "c" || lang.starts_with("cpp") {
            hit = line.contains("//") || line.contains("/*");
        }
        if hit {
            found.push(format!("line {}: {}", n + 1, shown.trim()));
        }
    }
    found
}

/// True for a line that goes on with the statement of the line before: that one ends in an operator,
/// a comma or an open bracket, or this one starts with a closing bracket or an operator.
fn continues(previous: &str, line: &str) -> bool {
    let before = previous.trim_end();
    let now = line.trim_start();
    ["(", ",", "+", "<<", "&&", "||", "\\"].iter().any(|e| before.ends_with(e))
        || [")", ".", "+", "<<", "&&", "||"].iter().any(|s| now.starts_with(s))
}

/// The nesting of a program in levels: the unit is the smallest step of indent it uses. A line
/// that only goes on with the statement before it adds no level.
fn depth(program: &str) -> usize {
    let mut widths: Vec<usize> = Vec::new();
    let mut previous = "";
    for l in program.lines().filter(|l| !l.trim().is_empty()) {
        if !continues(previous, l) {
            widths.push(if l.starts_with('\t') {
                l.chars().take_while(|c| *c == '\t').count() * 8
            } else {
                l.len() - l.trim_start().len()
            });
        }
        previous = l;
    }
    let unit = widths.iter().copied().filter(|w| *w > 0).min().unwrap_or(1);
    widths.iter().map(|w| w / unit).max().unwrap_or(0)
}

/// How many lines a program of each language may have, for the longest use case. The width limit
/// breaks a call over several lines, so a language with long names gets more lines than the others.
fn line_budget(lang: &str) -> usize {
    match lang {
        "c" => 70,
        "pascal" => 66,
        "go" => 64,
        "fortran" => 60,
        "haskell" => 50,
        "ocaml" | "zig" => 44,
        "rust" => 40,
        _ => 36,
    }
}

fn programs() -> Vec<(&'static str, String, String)> {
    let s = embedded().unwrap();
    let mut all = Vec::new();
    for (lang, _ext, list) in &s.rows {
        for (case, program) in s.cases.iter().zip(list) {
            all.push((*lang, case.id.clone(), program.clone()));
        }
    }
    all
}

fn report(what: &str, bad: Vec<String>) {
    assert!(bad.is_empty(), "{what}: {} programs\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn no_example_has_a_comment() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        for c in comments(lang, &program) {
            bad.push(format!("{lang}/{case}: {c}"));
        }
    }
    report("comments in examples", bad);
}

#[test]
fn the_comment_check_sees_a_comment_and_leaves_strings_alone() {
    assert!(comments("python", "x = 1  # note\n").len() == 1);
    assert!(comments("python", "print(\"a # b\")\n").is_empty());
    assert!(comments("c", "int x; // note\n").len() == 1);
    assert!(comments("c", "#include <stdio.h>\nputs(\"//\");\n").is_empty());
    assert!(comments("pascal", "{ note }\n").len() == 1);
    assert!(comments("pascal", "{$mode delphi}\nWriteLn('{x}');\n").is_empty());
    assert!(comments("haskell", "main = pure () -- note\n").len() == 1);
    assert!(comments("fortran", "print *, 'a!b'\n").is_empty());
    assert!(comments("fortran", "x = 1 ! note\n").len() == 1);
    assert!(comments("ocaml", "let x = 1 (* note *)\n").len() == 1);
    assert!(comments("lua", "print('--')\n").is_empty());
}

#[test]
fn no_line_is_wider_than_the_limit() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        for (n, line) in program.lines().enumerate() {
            let width = line.replace('\t', "    ").chars().count();
            if width > WIDTH {
                bad.push(format!("{lang}/{case}: line {} has {width} columns", n + 1));
            }
        }
    }
    report("lines wider than the limit", bad);
}

#[test]
fn no_example_nests_deeper_than_the_limit() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let d = depth(&program);
        if d > depth_limit(lang) {
            bad.push(format!("{lang}/{case}: {d} levels"));
        }
    }
    report("examples nested too deep", bad);
}

#[test]
fn every_example_fits_the_line_budget_of_its_language() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let n = program.lines().count();
        if n > line_budget(lang) {
            bad.push(format!("{lang}/{case}: {n} lines, the budget is {}", line_budget(lang)));
        }
    }
    report("examples over the line budget", bad);
}

#[test]
fn no_example_ends_a_line_with_blanks_or_has_a_tab_where_the_language_wants_blanks() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        for (n, line) in program.lines().enumerate() {
            if line.ends_with(' ') || line.ends_with('\t') {
                bad.push(format!("{lang}/{case}: line {} ends with a blank", n + 1));
            }
            if lang != "go" && line.starts_with('\t') {
                bad.push(format!("{lang}/{case}: line {} starts with a tab", n + 1));
            }
        }
    }
    report("blanks", bad);
}

#[test]
fn an_example_connects_once_and_has_no_empty_lines_in_a_row() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let connects = program.matches("storage.azlin.io").count();
        if connects != 1 {
            bad.push(format!("{lang}/{case}: the service is named {connects} times"));
        }
        if program.contains("\n\n\n") {
            bad.push(format!("{lang}/{case}: two empty lines in a row"));
        }
    }
    report("setup noise", bad);
}

/// The line of the program that imports the sync library, as the example shows it. `azul` is the
/// whole UI library and never the name of the SDK.
fn import_line(lang: &str) -> &'static str {
    match lang {
        "python" => "from azlin_sync import ",
        "c" => "#include \"azlin_sync.h\"",
        "cpp03" => "#include \"azlin_sync03.hpp\"",
        "cpp11" => "#include \"azlin_sync11.hpp\"",
        "cpp14" => "#include \"azlin_sync14.hpp\"",
        "cpp17" => "#include \"azlin_sync17.hpp\"",
        "cpp20" => "#include \"azlin_sync20.hpp\"",
        "cpp23" => "#include \"azlin_sync23.hpp\"",
        "rust" => "use azlin_sync::prelude::*;",
        "csharp" => "using AzlinSync;",
        "java" => "import com.azlin.sync.*;",
        "kotlin" => "import com.azlin.sync.*",
        "scala" => "import com.azlin.sync._",
        "swift" => "import AzlinSync",
        "lua" => "local sync = require('azlin_sync')",
        "ruby" => "require 'azlin_sync'",
        "node" => "require('azlin_sync')",
        "ocaml" => "open Azlin_sync",
        "zig" => "@import(\"azlin_sync\")",
        "go" => "\"azlin.io/azlin_sync\"",
        "pascal" => "uses SysUtils, azlin_sync;",
        "fortran" => "  use azlin_sync",
        "haskell" => "import AzlinSync",
        "d" => "import azlin_sync;",
        "crystal" => "require \"azlin_sync\"",
        other => panic!("no import line for {other}"),
    }
}

/// The helper functions of the binding generators that keep the name `azul_...`. They are names of
/// functions, not of the library.
const GENERATOR_HELPERS: &[&str] = &[
    "azul_string_from",
    "azul_string_to",
    "azul_try_get_ok",
    "azul_try_get_err",
];

#[test]
fn every_example_imports_the_sync_library_and_not_the_ui_library() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let want = import_line(lang);
        if !program.lines().any(|l| l.contains(want)) {
            bad.push(format!("{lang}/{case}: no line with `{want}`"));
        }
        let mut text = program.clone();
        for h in GENERATOR_HELPERS {
            text = text.replace(h, "");
        }
        if text.to_lowercase().contains("azul") {
            bad.push(format!("{lang}/{case}: the name `azul` is in the program"));
        }
    }
    report("imports", bad);
}

/// The words of a try block in the language. An example shows the steps that work, and an error
/// ends the program with its message.
fn try_words(lang: &str) -> &'static [&'static str] {
    match lang {
        "python" => &["try:", "except", "finally"],
        "ruby" | "crystal" => &["begin", "rescue", "ensure"],
        "lua" => &["pcall", "xpcall"],
        "node" | "java" | "kotlin" | "csharp" | "scala" | "d" => {
            &["try {", "try (", "try\n", "catch", "finally", "Using"]
        }
        "swift" => &["do {", "catch"],
        "go" => &["recover(", "defer func"],
        "ocaml" => &["match ", "Error err", "try ", "with "],
        "haskell" => &["hPutStrLn", "stderr", "catch", "handle"],
        "pascal" => &["try", "except", "finally"],
        "c" => &["fail(", "TRY(", "stderr"],
        "zig" => &["catch", "errdefer"],
        _ => &[],
    }
}

/// True when `word` stands in `text` as a word of its own: `try` is not in `entry`.
fn has_word(text: &str, word: &str) -> bool {
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        let starts = word.chars().next().is_some_and(is_name);
        let ends = word.chars().next_back().is_some_and(is_name);
        !(starts && before.is_some_and(is_name)) && !(ends && after.is_some_and(is_name))
    })
}

#[test]
fn the_word_check_sees_a_word_and_not_a_part_of_a_name() {
    assert!(has_word("try:\n", "try:"));
    assert!(has_word("x = 1\ntry\n", "try"));
    assert!(!has_word("for entry in list", "try"));
    assert!(!has_word("retry()", "try"));
    assert!(has_word("} catch (Exception e) {", "catch"));
}

#[test]
fn no_example_has_a_try_block() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        for w in try_words(lang) {
            if has_word(&program, w.trim_end()) {
                bad.push(format!("{lang}/{case}: `{}`", w.trim_end()));
            }
        }
    }
    report("try blocks", bad);
}

/// What a program of the language shows for a call that can fail, when it uses one: the smallest
/// syntax that hands the error on, in the languages where an error is a value.
fn error_idiom(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" => &["-> Result<(), SyncError>", ".into_result()?"],
        "go" => &["if err != nil", "panic(err)"],
        "zig" => &["try ", "pub fn main() !void"],
        "ocaml" => &["Result.get_ok"],
        "haskell" => &["runExceptT", "ExceptT"],
        "pascal" => &["AzTryGetOk", "raise Exception.Create"],
        "fortran" => &["error stop"],
        "c" => &["AZ_LET_OK", "return 1"],
        "swift" => &["try "],
        "cpp03" | "cpp11" | "cpp14" | "cpp17" | "cpp20" | "cpp23" => &["unwrap()"],
        _ => &[],
    }
}

#[test]
fn every_example_leaves_a_failed_call_to_its_language() {
    let cases = embedded().unwrap().cases;
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let c = cases.iter().find(|c| c.id == case).unwrap();
        let can_fail = c.steps.iter().any(|s| matches!(s, model::Stmt::Let { call, .. } | model::Stmt::Do { call } if call.fallible));
        if !can_fail {
            continue;
        }
        for needle in error_idiom(lang) {
            if !program.contains(needle) {
                bad.push(format!("{lang}/{case}: `{needle}` is missing"));
            }
        }
    }
    report("error handling that is not the idiom of the language", bad);
}

/// The longest line of each language over all its programs, in columns.
fn longest_lines() -> Vec<(&'static str, usize)> {
    let mut longest: Vec<(&'static str, usize)> = Vec::new();
    for (lang, _case, program) in programs() {
        let widest = program
            .lines()
            .map(|l| l.replace('\t', "    ").chars().count())
            .max()
            .unwrap_or(0);
        match longest.iter_mut().find(|(l, _)| *l == lang) {
            Some(entry) => entry.1 = entry.1.max(widest),
            None => longest.push((lang, widest)),
        }
    }
    longest
}

#[test]
fn the_longest_line_of_each_language_fits_the_box_of_the_page() {
    let longest = longest_lines();
    assert_eq!(longest.len(), lang::LANGS.len(), "a language has no program");
    for (lang, width) in &longest {
        println!("longest line {lang:8} {width}");
    }
    let bad: Vec<String> = longest
        .iter()
        .filter(|(_, w)| *w > WIDTH)
        .map(|(l, w)| format!("{l}: {w} columns"))
        .collect();
    report("languages with a line over the limit", bad);
}

#[test]
fn the_wrapper_noise_of_a_language_stays_out_of_its_examples() {
    let mut bad = Vec::new();
    for (lang, case, program) in programs() {
        let noise: &[&str] = match lang {
            "cpp11" | "cpp14" | "cpp17" | "cpp20" | "cpp23" => {
                &["std::move", "release()", "_r =", "toStdExpected", "sv)", "String("]
            }
            "cpp03" => &["release()", "_r ="],
            "python" | "ruby" | "lua" | "node" => &["Ptr", "ffi", ".raw", "release"],
            "go" => &["unsafe", "Raw()", ".Inner("],
            _ => &[],
        };
        for n in noise {
            if program.contains(n) {
                bad.push(format!("{lang}/{case}: `{n}`"));
            }
        }
    }
    report("wrapper noise", bad);
}

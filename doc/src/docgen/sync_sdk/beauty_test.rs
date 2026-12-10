//! The examples of the Sync SDK page must read as a good programmer of each language writes them.
//! The checks are mechanical: no comment, a width and a depth limit, a line budget, the error
//! handling of the language, and one connection for each program. Each test collects every
//! violation of every program, so that one run shows them all.

use super::*;

/// The widest line of an example.
const WIDTH: usize = lang::text::WIDTH;

/// The deepest nesting of an example, in levels of its own indent. Kotlin closes each handle with
/// a `use` block of its own, and Scala runs its handles in a `Using.Manager`: one level more than
/// the other languages need.
fn depth_limit(lang: &str) -> usize {
    match lang {
        "kotlin" => 6,
        "scala" => 5,
        _ => 4,
    }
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

/// How many lines a program of each language may have, for the longest use case.
fn line_budget(lang: &str) -> usize {
    match lang {
        "c" => 70,
        "pascal" | "fortran" | "go" => 60,
        "haskell" | "ocaml" => 40,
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

/// What a program of the language must show for the way the language reports an error, when the
/// program calls something that can fail.
fn error_idiom(lang: &str) -> &'static [&'static str] {
    match lang {
        "python" => &["try:", "except SyncErrorException"],
        "ruby" => &["begin", "rescue"],
        "lua" => &["pcall"],
        "node" => &["try {", "catch"],
        "rust" => &["-> Result<(), SyncError>", ".into_result()?"],
        "go" => &["if err != nil", "return err"],
        "java" => &["try (", "catch"],
        "kotlin" => &["try {", "catch"],
        "scala" => &["Using", "catch"],
        "csharp" => &["using", "catch"],
        "swift" => &["do {", "try ", "catch"],
        "zig" => &["try ", "defer"],
        "d" => &["try", "catch"],
        "crystal" => &["begin", "rescue"],
        "ocaml" => &["let*", "Error err"],
        "haskell" => &["runExceptT", "either"],
        "pascal" => &["try", "except"],
        "fortran" => &["error stop"],
        "c" => &["AZ_LET_OK", "fail("],
        _ => &["unwrap()"],
    }
}

#[test]
fn every_example_reports_a_failed_call_the_way_its_language_does() {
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

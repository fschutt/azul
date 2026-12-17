use super::*;
use crate::docgen::heading_scale_test::{rule_of, LANDING, WIDGETS};

/// The right column as `doc/templates/index.section.template.html` had it before the column came
/// from this module: the /ui page must stay as it was.
const OLD_COLUMN: &str = r#"        <div class="tab-bar example-toolbar">
          <div class="lang-grid">
            $$LANGUAGE_TABS$$
          </div>
          <div class="install-controls">
            <select class="install-select" onchange="selectInstallVariant(this.value)">
              <!-- One option per documented route of the selected language; populated by JavaScript -->
            </select>
          </div>
        </div>
        <div class="code-panel">
          <div class="install-commands" style="$$INSTALL_DISPLAY$$">
            <!-- Populated by JavaScript -->
          </div>
          <div class="example-code" id="example-code-$$EXAMPLE_ID$$">
            <pre>$$EXAMPLE_CODE$$</pre>
          </div>
        </div>
"#;

#[test]
fn the_column_is_the_one_the_ui_page_always_had() {
    let old = OLD_COLUMN
        .replace("$$LANGUAGE_TABS$$", "TABS")
        .replace("$$INSTALL_DISPLAY$$", "display:none;")
        .replace("$$EXAMPLE_ID$$", "hello-world")
        .replace("$$EXAMPLE_CODE$$", "CODE");
    // The names of the languages stay as they are in every language of the site: the marker of the words says so.
    let new = code_column_html("TABS", "hello-world", "CODE", "display:none;").replace(" data-i18n-en", "");
    assert_eq!(new, old.trim_end_matches('\n'));
}

#[test]
fn the_script_has_the_data_first_and_the_shared_code_after_it() {
    let script = script_html("{\"a\":{}}", "{\"languages\":{}}");
    assert!(script.starts_with("  <script type=\"text/javascript\">\n    var examples = {\"a\":{}};\n"));
    assert!(script.contains("    var installationConfig = {\"languages\":{}};\n\n    var currentLang"));
    assert!(script.ends_with("    document.addEventListener(\"DOMContentLoaded\", updateAllUI);\n  </script>"));
}

#[test]
fn the_script_updates_the_install_lines_of_every_block_not_only_those_of_a_section() {
    let script = script_html("{}", "{}");
    assert!(script.contains("document.querySelectorAll('.install-commands').forEach(updateInstallCommands);"));
    assert!(!script.contains(".feature-section .install-commands"));
}

#[test]
fn a_tab_without_a_program_shows_an_empty_panel_with_no_copy_button() {
    let script = script_html("{}", "{}");
    assert!(script.contains("is-empty"), "the script marks the empty panel");
    assert!(!script.contains("planned"), "the panel says nothing about a plan");
}

#[test]
fn the_json_holds_the_programs_by_language() {
    let example = Example {
        id: "first".to_string(),
        programs: vec![("rust".to_string(), "fn main() {}".to_string())],
    };
    let json = examples_json(&[example]);
    let value: serde_json::Value = serde_json::from_str(&json.replace("<\\/", "</")).unwrap();
    assert_eq!(value["first"]["code_rust"], "fn main() {}");
    assert!(value["first"].get("code_python").is_none(), "no program is made up for another language");
}

#[test]
fn a_closing_tag_in_a_program_cannot_end_the_script() {
    let example = Example {
        id: "x".to_string(),
        programs: vec![("rust".to_string(), "</script><b>".to_string())],
    };
    assert!(!examples_json(&[example]).contains("</"));
}

#[test]
fn the_escape_covers_the_four_characters() {
    assert_eq!(esc("a & <b> \"c\""), "a &amp; &lt;b&gt; &quot;c&quot;");
    assert_eq!(esc("plain"), "plain");
    assert_eq!(esc("&amp;"), "&amp;amp;", "an escaped text is escaped again");
    assert_eq!(esc("Schütt \u{2014} \"x\""), "Schütt \u{2014} &quot;x&quot;");
}

#[test]
fn the_text_escape_covers_three_characters_and_leaves_the_quotes() {
    assert_eq!(escape_text("a & <b> \"c\""), "a &amp; &lt;b&gt; \"c\"");
    assert_eq!(escape_text("plain"), "plain");
    for s in ["", "a", "x < y && y > z", "&lt;"] {
        assert_eq!(esc(s).replace("&quot;", "\""), escape_text(s), "{s}");
    }
}

#[test]
fn the_templates_of_the_ui_page_take_the_script_and_the_column_from_this_module() {
    let page = include_str!("../../templates/index.template.html");
    assert_eq!(page.matches("\n<!-- EXAMPLE_BLOCKS_SCRIPT -->\n").count(), 1, "at the start of its line, as the script has its own indent");
    assert!(!page.contains("var examples") && !page.contains("function updateAllUI"), "the code is in example-blocks.js");
    let section = include_str!("../../templates/index.section.template.html");
    assert_eq!(section.matches("$$EXAMPLE_CODE_COLUMN$$").count(), 1);
    assert!(!section.contains("install-commands") && !section.contains("lang-grid"), "the column is built in code");
}

#[test]
fn a_column_of_commands_has_a_row_and_a_copy_button_for_each_command() {
    let html = commands_column_html(&["AzCtl --cli check".to_string(), "AzCtl --cli map plan".to_string()]);
    assert_eq!(html.matches("class=\"install-step\"").count(), 2);
    assert_eq!(html.matches("class=\"copy-btn\"").count(), 2);
    assert!(html.contains("data-copy=\"AzCtl --cli check\">Copy</button>"));
    assert!(html.contains("<span class=\"command\">AzCtl --cli map plan</span>"));
    assert!(html.starts_with("        <div class=\"code-panel\">"));
    assert!(!html.contains("lang-grid"), "commands have no language tabs");
    assert!(!html.contains("example-code"), "and no code panel");
}

#[test]
fn a_command_cannot_break_out_of_its_row() {
    let html = commands_column_html(&["echo \"a\" <b> & c".to_string()]);
    assert!(html.contains("data-copy=\"echo &quot;a&quot; &lt;b&gt; &amp; c\""));
    assert!(!html.contains("<b>"));
}

#[test]
fn a_column_of_commands_may_carry_a_sample_output_under_its_rows() {
    let html = commands_output_column_html(&["azctl disks".to_string()], "3 disks <b>\nrow\n");
    assert!(html.contains("data-copy=\"azctl disks\">Copy</button>"));
    let rows = html.find("</div>\n          <pre").unwrap();
    assert!(html.find("class=\"install-commands\"").unwrap() < rows);
    assert!(html.contains("<pre class=\"command-output\">3 disks &lt;b&gt;\nrow</pre>"), "{html}");
    assert_eq!(commands_output_column_html(&["azctl disks".to_string()], "  \n"), commands_column_html(&["azctl disks".to_string()]));
    assert!(!commands_column_html(&["azctl disks".to_string()]).contains("command-output"));
}

#[test]
fn a_program_loses_its_empty_lines_at_both_ends_and_keeps_its_final_newline() {
    assert_eq!(tidy("a\nb\n"), "a\nb\n");
    assert_eq!(tidy("\n\na\nb\n"), "a\nb\n");
    assert_eq!(tidy("  \n\t\na\n"), "a\n");
    assert_eq!(tidy("a\nb\n\n\n"), "a\nb\n");
    assert_eq!(tidy("a\nb"), "a\nb");
    assert_eq!(tidy("\n\n"), "");
    assert_eq!(tidy(""), "");
    // an empty line inside, and the indent of the first line, stay
    assert_eq!(tidy("\n    a\n\n    b\n"), "    a\n\n    b\n");
}

#[test]
fn a_program_that_is_already_tidy_is_not_copied() {
    assert!(matches!(tidy("a\nb\n"), Cow::Borrowed(_)));
}

#[test]
fn the_data_of_the_script_and_the_code_box_have_no_empty_line_at_either_end() {
    let examples = vec![Example {
        id: "x".into(),
        programs: vec![
            ("python".into(), "\n\nprint(1)\n\n".into()),
            ("rust".into(), "fn main() {}\n".into()),
        ],
    }];
    let json = examples_json(&examples);
    assert!(json.contains("\"code_python\":\"print(1)\\n\""), "{json}");
    assert!(json.contains("\"code_rust\":\"fn main() {}\\n\""), "{json}");
    let column = code_column_html("TABS", "x", "\n\nprint(1)\n\n", "");
    assert!(column.contains("<pre>print(1)\n</pre>"), "{column}");
}

#[test]
fn the_blank_edge_check_sees_a_first_line_and_a_last_line_without_code() {
    assert_eq!(blank_edge("a\nb\n"), None);
    assert_eq!(blank_edge("a\nb"), None);
    assert_eq!(blank_edge("\na\n"), Some("starts with an empty line"));
    assert_eq!(blank_edge("  \na\n"), Some("starts with an empty line"));
    assert_eq!(blank_edge("a\n\n"), Some("ends with an empty line"));
    assert_eq!(blank_edge("a\n \n"), Some("ends with an empty line"));
    assert_eq!(blank_edge("\n"), Some("starts with an empty line"));
    assert_eq!(blank_edge(""), None);
    assert_eq!(blank_edge("    a\n\n    b\n"), None);
}

#[test]
fn the_code_box_has_no_height_of_its_own() {
    let landing = LANDING;
    let rule = rule_of(landing, ".example-code {");
    assert!(!rule.contains("min-height"), "a code box follows its own content: {rule}");
    assert!(!rule.contains(" height:"), "{rule}");
    let widgets = WIDGETS;
    let rule = rule_of(widgets, ".wg-card .wg-pre {");
    assert!(!rule.contains("min-height") && !rule.contains(" height:"), "{rule}");
    for js in [
        include_str!("../../templates/example-blocks.js"),
        include_str!("../../templates/docs-widgets.js"),
    ] {
        assert!(!js.contains("style.height") && !js.contains("minHeight"), "the script sets a height");
    }
}

#[test]
fn no_band_of_padding_above_the_first_line_of_a_code_box() {
    // The Copy button keeps clear of the code on the right. A band at the top looked like an
    // empty first line.
    let widgets = WIDGETS;
    for rule in widgets.split('}').filter(|r| r.contains(".wg-pre")) {
        assert!(!rule.contains("padding-top"), "a band above the code: {rule}");
    }
    let landing = LANDING;
    let rule = rule_of(landing, ".example-code {");
    assert!(rule.contains("padding: 16px;"), "the box has the same padding on every side: {rule}");
}

#[test]
fn a_screen_is_one_panel_with_a_name_and_no_command_and_no_copy_button() {
    let html = screen_column_html("Backends", &["Backends   shop".to_string(), "  main <libsql>".to_string()]);
    assert_eq!(html.matches("class=\"code-panel\"").count(), 1, "one panel: {html}");
    assert!(html.contains("role=\"region\" aria-label=\"Screen: Backends\""), "{html}");
    assert!(html.contains("Backends   shop\n  main &lt;libsql&gt;"), "the lines keep their spaces and are escaped: {html}");
    assert!(!html.contains("copy-btn") && !html.contains("data-copy") && !html.contains("class=\"command\""), "{html}");
    assert!(html.contains("<div class=\"term-stack\">"), "the panel stands in the stack of the terminal sessions: {html}");
}

/// The widest line of a program on the first page of /ui, in columns: the code box shows this many
/// without a sideways scroll. The Sync SDK page keeps 56 for its narrower box.
const CODE_WIDTH: usize = 64;

/// The languages of the picker on the first page of /ui: the shipped languages, with the C++
/// standards in the place of the one C++ tab.
fn picker_languages() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = crate::docgen::SHIPPED_LANGUAGES.iter().copied().filter(|l| *l != "cpp").collect();
    out.extend(crate::docgen::CPP_DIALECTS);
    out
}

/// One program of the first page: the example, the language, the path as api.json names it and the
/// text of the file, or None when the file is not there.
struct IndexProgram {
    example: String,
    lang: &'static str,
    path: Option<String>,
    text: Option<String>,
}

/// Every program of every example with `show_on_index`, in every language of the picker.
fn index_programs() -> Vec<IndexProgram> {
    let api = crate::docgen::test_support::api();
    let version = api.get_version(api.get_latest_version_str().expect("a version")).expect("the latest version");
    let root = crate::docgen::test_support::manifest_dir().join("..").join("examples");
    let mut out = Vec::new();
    for example in version.examples.iter().filter(|e| e.show_on_index) {
        let paths = example.code.all_paths();
        for lang in picker_languages() {
            let path = paths.iter().find(|(l, _)| l == lang).map(|(_, p)| p.clone());
            let text = path.as_ref().and_then(|p| std::fs::read_to_string(root.join(p)).ok());
            out.push(IndexProgram { example: example.name.clone(), lang, path, text });
        }
    }
    out
}

/// The markers that start a comment in a language and the quotes of its strings.
fn comment_markers(lang: &str) -> (&'static [&'static str], &'static [char]) {
    match lang {
        "python" | "ruby" | "crystal" => (&["#"], &['"', '\'']),
        "lua" => (&["--"], &['"', '\'']),
        "haskell" => (&["--", "{-"], &['"']),
        "ocaml" => (&["(*"], &['"']),
        "fortran" => (&["!"], &['"', '\'']),
        "pascal" => (&["//", "(*", "{"], &['\'']),
        "node" => (&["//", "/*"], &['"', '\'', '`']),
        "go" => (&["//", "/*"], &['"', '`']),
        "d" => (&["//", "/*", "/+"], &['"', '`']),
        _ => (&["//", "/*"], &['"']),
    }
}

/// The lines of a program that carry a comment, as `(line number, text)`. A marker inside a string
/// is no comment. A directive in braces (Pascal `{$mode delphi}`) and a pragma (Haskell `{-# ... #-}`)
/// are no comments either.
fn comment_lines(lang: &str, program: &str) -> Vec<(usize, String)> {
    let (markers, quotes) = comment_markers(lang);
    let escapes = !matches!(lang, "pascal" | "fortran");
    let char_literals = !matches!(lang, "python" | "ruby" | "crystal" | "lua" | "node" | "pascal" | "fortran" | "haskell" | "ocaml");
    let mut found = Vec::new();
    for (n, line) in program.lines().enumerate() {
        let mut open: Option<char> = None;
        let mut plain = String::with_capacity(line.len());
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match open {
                Some(q) if escapes && c == '\\' && q != '`' => {
                    plain.push(' ');
                    if chars.next().is_some() {
                        plain.push(' ');
                    }
                }
                Some(q) if c == q => {
                    open = None;
                    plain.push(c);
                }
                Some(_) => plain.push(' '),
                None if c == '\'' && char_literals => {
                    let rest: Vec<char> = chars.clone().take(10).collect();
                    let skip = if rest.first() == Some(&'\\') {
                        rest.iter().skip(2).position(|x| *x == '\'').map(|p| p + 3)
                    } else if rest.get(1) == Some(&'\'') {
                        Some(2)
                    } else {
                        None
                    };
                    plain.push(if skip.is_some() { ' ' } else { c });
                    for _ in 0..skip.unwrap_or(0) {
                        chars.next();
                        plain.push(' ');
                    }
                }
                None if quotes.contains(&c) => {
                    open = Some(c);
                    plain.push(c);
                }
                None => plain.push(c),
            }
        }
        let hit = markers.iter().any(|m| {
            plain.match_indices(m).any(|(at, _)| {
                let rest = &plain[at..];
                !(rest.starts_with("{$") || rest.starts_with("{-#"))
            })
        });
        if hit {
            found.push((n + 1, line.trim().to_string()));
        }
    }
    found
}

#[test]
fn the_comment_check_sees_a_comment_and_leaves_a_marker_in_a_string_alone() {
    assert_eq!(comment_lines("c", "int x; // note\n").len(), 1);
    assert_eq!(comment_lines("c", "/* note */\n").len(), 1);
    assert!(comment_lines("c", "#include <stdio.h>\nputs(\"//\");\n").is_empty());
    assert_eq!(comment_lines("python", "x = 1  # note\n").len(), 1);
    assert!(comment_lines("python", "css = 'a # b'\nprint(\"#\")\n").is_empty());
    assert!(comment_lines("ruby", "puts \"#{x} #\"\n").is_empty());
    assert_eq!(comment_lines("lua", "x = 1 -- note\n").len(), 1);
    assert!(comment_lines("lua", "print('--')\n").is_empty());
    assert_eq!(comment_lines("haskell", "main = pure () -- note\n").len(), 1);
    assert!(comment_lines("haskell", "{-# LANGUAGE OverloadedStrings #-}\nx = \"--\"\n").is_empty());
    assert_eq!(comment_lines("ocaml", "let x = 1 (* note *)\n").len(), 1);
    assert!(comment_lines("ocaml", "let s = \"(*\"\n").is_empty());
    assert_eq!(comment_lines("fortran", "x = 1 ! note\n").len(), 1);
    assert!(comment_lines("fortran", "print *, 'a!b'\n").is_empty());
    assert_eq!(comment_lines("pascal", "{ note }\n").len(), 1);
    assert_eq!(comment_lines("pascal", "x := 1; // note\n").len(), 1);
    assert!(comment_lines("pascal", "{$mode delphi}\nWriteLn('{x}');\n").is_empty());
    assert_eq!(comment_lines("node", "const x = 1; // note\n").len(), 1);
    assert!(comment_lines("node", "const css = 'a // b';\n").is_empty());
    assert!(comment_lines("go", "x := `a // b`\n").is_empty());
    assert_eq!(comment_lines("c", "char q = '\"'; // note\n").len(), 1);
    assert!(comment_lines("c", "char q = '\"'; char s = '\\'';\n").is_empty());
    assert_eq!(comment_lines("d", "auto x = 1; /+ note +/\n").len(), 1);
    assert_eq!(comment_lines("lua", "--[[ note ]]\n").len(), 1);
}

#[test]
fn every_example_of_the_first_page_has_a_program_in_every_language_of_the_picker() {
    let programs = index_programs();
    assert!(programs.len() >= 25 * 7, "only {} programs", programs.len());
    let mut bad = Vec::new();
    for p in &programs {
        match (&p.path, &p.text) {
            (None, _) => bad.push(format!("{}/{}: api.json names no file", p.lang, p.example)),
            (Some(path), None) => bad.push(format!("{}/{}: {path} is not there", p.lang, p.example)),
            (Some(path), Some(text)) if text.trim().is_empty() => bad.push(format!("{}/{}: {path} is empty", p.lang, p.example)),
            _ => {}
        }
    }
    assert!(bad.is_empty(), "{} programs missing:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn no_program_of_the_first_page_has_a_comment() {
    let mut bad = Vec::new();
    for p in index_programs() {
        for (n, line) in comment_lines(p.lang, p.text.as_deref().unwrap_or("")) {
            bad.push(format!("{}/{}: line {n}: {line}", p.lang, p.example));
        }
    }
    assert!(bad.is_empty(), "{} lines with a comment:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn no_program_of_the_first_page_is_wider_than_the_code_box_or_ends_a_line_with_a_blank() {
    let mut bad = Vec::new();
    for p in index_programs() {
        let text = p.text.as_deref().unwrap_or("");
        for (n, line) in text.lines().enumerate() {
            let width = line.replace('\t', "    ").chars().count();
            if width > CODE_WIDTH {
                bad.push(format!("{}/{}: line {} has {width} columns", p.lang, p.example, n + 1));
            }
            if line.ends_with(' ') || line.ends_with('\t') {
                bad.push(format!("{}/{}: line {} ends with a blank", p.lang, p.example, n + 1));
            }
            if p.lang != "go" && line.starts_with('\t') {
                bad.push(format!("{}/{}: line {} starts with a tab", p.lang, p.example, n + 1));
            }
        }
        if let Some(edge) = blank_edge(text) {
            bad.push(format!("{}/{}: the file {edge}", p.lang, p.example));
        }
    }
    assert!(bad.is_empty(), "{} lines:\n{}", bad.len(), bad.join("\n"));
}

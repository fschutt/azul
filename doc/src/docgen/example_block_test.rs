use super::*;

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
    let new = code_column_html("TABS", "hello-world", "CODE", "display:none;");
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
fn the_script_of_the_commands_copies_the_data_copy_of_the_button() {
    let script = commands_script_html();
    assert!(script.starts_with("<script>") && script.ends_with("</script>"));
    assert!(script.contains("closest('[data-copy]')"));
    assert!(script.contains("navigator.clipboard.writeText(b.getAttribute('data-copy'))"));
    assert!(script.contains("Copied!"));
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

/// The text of the first rule in `css` that starts with `selector`, from the selector to its `}`.
fn rule_of<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css.find(selector).unwrap_or_else(|| panic!("no rule `{selector}`"));
    &css[at..at + css[at..].find('}').unwrap()]
}

#[test]
fn the_code_box_has_no_height_of_its_own() {
    let landing = include_str!("../../templates/ui-landing.css");
    let rule = rule_of(landing, ".example-code {");
    assert!(!rule.contains("min-height"), "a code box follows its own content: {rule}");
    assert!(!rule.contains(" height:"), "{rule}");
    let widgets = include_str!("../../templates/docs-widgets.css");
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
    let widgets = include_str!("../../templates/docs-widgets.css");
    for rule in widgets.split('}').filter(|r| r.contains(".wg-pre")) {
        assert!(!rule.contains("padding-top"), "a band above the code: {rule}");
    }
    let landing = include_str!("../../templates/ui-landing.css");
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

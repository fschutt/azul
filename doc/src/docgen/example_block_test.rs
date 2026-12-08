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
    assert!(matches!(esc("plain"), Cow::Borrowed(_)));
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

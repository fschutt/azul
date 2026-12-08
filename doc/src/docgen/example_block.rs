//! The block of an example, as the first page of /ui draws it.
//!
//! The right column of a block has the language tabs, the install lines and the code with its Copy
//! button. The /ui page and the product pages build that column here and load the same script
//! (`doc/templates/example-blocks.js`), so there is one component and not two that look alike.
//!
//! A language that has no program for an example shows an empty code panel: the frame stays, so
//! the page does not jump when the reader picks another language, and the panel has no Copy button
//! and no text of its own.

use std::borrow::Cow;
use std::collections::BTreeMap;

/// One example with the program of each language.
#[derive(Debug, Clone)]
pub struct Example {
    /// The id of the block: `example-code-<id>` is the element that holds the code.
    pub id: String,
    /// The id of the language in the picker (`rust`, `python`, `cpp23`, ...) and its program.
    pub programs: Vec<(String, String)>,
}

/// The right column of a block: the tabs of the languages (`tabs`, from
/// `docgen::generate_language_tabs_html`), the install lines, and the code. `code_html` is the
/// program that shows before the script runs, already escaped. `install_style` is the style of
/// the install lines: empty to show them, `display:none;` to hide them.
pub fn code_column_html(tabs: &str, id: &str, code_html: &str, install_style: &str) -> String {
    format!(
        r#"        <div class="tab-bar example-toolbar">
          <div class="lang-grid">
            {tabs}
          </div>
          <div class="install-controls">
            <select class="install-select" onchange="selectInstallVariant(this.value)">
              <!-- One option per documented route of the selected language; populated by JavaScript -->
            </select>
          </div>
        </div>
        <div class="code-panel">
          <div class="install-commands" style="{install_style}">
            <!-- Populated by JavaScript -->
          </div>
          <div class="example-code" id="example-code-{id}">
            <pre>{code_html}</pre>
          </div>
        </div>"#
    )
}

/// The script of the example blocks: the data of the page and the code that every page shares.
/// `examples_json` is an object from the id of a block to its programs (`code_<language>`),
/// `installation_json` the routes of the languages.
pub fn script_html(examples_json: &str, installation_json: &str) -> String {
    let body = crate::live_templates::get(
        "example-blocks.js",
        include_str!("../../templates/example-blocks.js"),
    );
    format!(
        "  <script type=\"text/javascript\">\n    var examples = {examples_json};\n    var installationConfig = {installation_json};\n\n{body}  </script>"
    )
}

/// The programs of the examples as the script reads them: `{"<id>": {"code_<language>": "..."}}`.
/// A closing tag in a program cannot end the script.
pub fn examples_json(examples: &[Example]) -> String {
    let mut all: BTreeMap<&str, BTreeMap<String, &str>> = BTreeMap::new();
    for example in examples {
        let entry = all.entry(example.id.as_str()).or_default();
        for (lang, program) in &example.programs {
            entry.insert(format!("code_{lang}"), program.as_str());
        }
    }
    let json = serde_json::to_string(&all).unwrap_or_else(|_| "{}".to_string());
    json.replace("</", "<\\/")
}

/// Text that is safe in the body of an element and in an attribute.
pub fn esc(s: &str) -> Cow<'_, str> {
    if s.contains(['&', '<', '>', '"']) {
        Cow::Owned(
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;"),
        )
    } else {
        Cow::Borrowed(s)
    }
}

#[cfg(test)]
#[path = "example_block_test.rs"]
mod example_block_test;

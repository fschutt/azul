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

/// A program as the page shows it: no empty line before the first line of code, none after the
/// last one, and one newline at the end when the program had one. Every code box of the site
/// gets its text through here, so no box starts or ends with a blank line.
pub fn tidy(text: &str) -> Cow<'_, str> {
    let blank = |l: &&str| l.trim().is_empty();
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|l| !blank(l));
    let Some(first) = first else {
        return Cow::Borrowed("");
    };
    let last = lines.iter().rposition(|l| !blank(l)).unwrap_or(first);
    let mut out = lines[first..=last].join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    if out == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(out)
    }
}

/// What is wrong with the ends of a program text: it starts or ends with an empty line. None when
/// it is as [`tidy`] leaves it. The tests of the generated pages use it on every code box.
pub fn blank_edge(text: &str) -> Option<&'static str> {
    let first = text.split('\n').next().unwrap_or("");
    if !text.is_empty() && first.trim().is_empty() {
        return Some("starts with an empty line");
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    let last = trimmed.rsplit('\n').next().unwrap_or("");
    if !text.is_empty() && last.trim().is_empty() {
        return Some("ends with an empty line");
    }
    None
}

/// The right column of a block: the tabs of the languages (`tabs`, from
/// `docgen::generate_language_tabs_html`), the install lines, and the code. `code_html` is the
/// program that shows before the script runs, already escaped. `install_style` is the style of
/// the install lines: empty to show them, `display:none;` to hide them.
pub fn code_column_html(tabs: &str, id: &str, code_html: &str, install_style: &str) -> String {
    let code_html = tidy(code_html);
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

/// The right column of a block that shows commands and no code: the dark panel of /ui with one
/// row for each command and a Copy button on the row. There are no language tabs. A row keeps its
/// command in `data-copy`, and [`commands_script_html`] copies it, so the column needs none of the
/// script of the example blocks.
pub fn commands_column_html(commands: &[String]) -> String {
    commands_output_column_html(commands, "")
}

/// [`commands_column_html`] with the sample output of the commands under the rows, in the same dark
/// panel. An empty `output` draws no output.
pub fn commands_output_column_html(commands: &[String], output: &str) -> String {
    let mut rows = String::new();
    for command in commands {
        let command = esc(command);
        rows.push_str(&format!(
            "          <div class=\"install-step\"><span class=\"command\">{command}</span>\
             <button class=\"copy-btn\" type=\"button\" data-copy=\"{command}\">Copy</button></div>\n"
        ));
    }
    let output = if output.trim().is_empty() {
        String::new()
    } else {
        format!("          <pre class=\"command-output\">{}</pre>\n", esc(output.trim_end()))
    };
    format!(
        "        <div class=\"code-panel\">\n          <div class=\"install-commands\">\n{rows}          </div>\n{output}        </div>"
    )
}

/// The right column of a block that shows a printed terminal session: the dark panel of /ui, one
/// panel for each command. A line that starts with `$ ` is a command, with a Copy button and without
/// the prompt in the copy. The output lines up to the next command stand in the same panel and keep
/// their spaces, so a table stays a table. An output line before the first command stands in the
/// first panel, above its command. Each panel is a labelled region named after its command, and the
/// panels stand one below the other with a small gap (`.term-stack`). [`commands_script_html`] copies
/// the command.
pub fn terminal_column_html(lines: &[String]) -> String {
    // (the command, the output lines under it); `lead` is the output before the first command
    let mut lead: Vec<&str> = Vec::new();
    let mut sessions: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in lines {
        if let Some(command) = line.strip_prefix("$ ") {
            sessions.push((command, Vec::new()));
        } else if let Some(last) = sessions.last_mut() {
            last.1.push(line);
        } else {
            lead.push(line);
        }
    }
    fn output_row(output: &[&str]) -> String {
        if output.is_empty() {
            return String::new();
        }
        format!(
            "          <div class=\"install-step\"><pre class=\"out\">{}</pre></div>\n",
            esc(&output.join("\n"))
        )
    }
    fn panel(label: &str, rows: &str) -> String {
        format!(
            "        <div class=\"code-panel\" role=\"region\" aria-label=\"{}\">\n          <div class=\"install-commands\">\n{rows}          </div>\n        </div>\n",
            esc(label)
        )
    }
    let mut panels = String::new();
    if sessions.is_empty() {
        panels.push_str(&panel("Terminal output", &output_row(&lead)));
    }
    for (i, (command, output)) in sessions.iter().enumerate() {
        let copy = esc(command);
        let mut rows = String::new();
        if i == 0 {
            rows.push_str(&output_row(&lead));
        }
        rows.push_str(&format!(
            "          <div class=\"install-step\"><span class=\"command\">{copy}</span>\
             <button class=\"copy-btn\" type=\"button\" data-copy=\"{copy}\" aria-label=\"Copy: {copy}\">Copy</button></div>\n"
        ));
        rows.push_str(&output_row(output));
        panels.push_str(&panel(&format!("Command: {command}"), &rows));
    }
    format!("        <div class=\"term-stack\">\n{panels}        </div>")
}

/// The right column of a block that shows a printed screen: what the reader sees in an app, in the dark
/// panel of [`terminal_column_html`], in one piece, with no command and no Copy button. The lines keep
/// their spaces, so a list stays a list, and a line longer than the panel scrolls sideways. The panel is a
/// labelled region named `Screen: <label>`.
pub fn screen_column_html(label: &str, lines: &[String]) -> String {
    format!(
        "        <div class=\"term-stack\">\n        <div class=\"code-panel\" role=\"region\" aria-label=\"Screen: {}\">\n          \
         <div class=\"install-commands\">\n          <div class=\"install-step\"><pre class=\"out\">{}</pre></div>\n          \
         </div>\n        </div>\n        </div>",
        esc(label),
        esc(&lines.join("\n"))
    )
}

/// The script that copies the command of a row of [`commands_column_html`] or
/// [`terminal_column_html`]: a click on a Copy
/// button puts its `data-copy` on the clipboard and says "Copied!" for a moment.
pub fn commands_script_html() -> String {
    "<script>\n(function () {\n  document.addEventListener('click', function (e) {\n    \
     var b = e.target.closest ? e.target.closest('[data-copy]') : null;\n    if (!b) return;\n    \
     var done = function () {\n      var old = b.textContent;\n      b.textContent = 'Copied!';\n      \
     setTimeout(function () { b.textContent = old; }, 1500);\n    };\n    \
     if (navigator.clipboard && navigator.clipboard.writeText) {\n      \
     navigator.clipboard.writeText(b.getAttribute('data-copy')).then(done, function () {});\n    }\n  });\n})();\n</script>"
        .to_string()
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
    let mut all: BTreeMap<&str, BTreeMap<String, Cow<str>>> = BTreeMap::new();
    for example in examples {
        let entry = all.entry(example.id.as_str()).or_default();
        for (lang, program) in &example.programs {
            entry.insert(format!("code_{lang}"), tidy(program));
        }
    }
    let json = serde_json::to_string(&all).unwrap_or_else(|_| "{}".to_string());
    json.replace("</", "<\\/")
}

/// Text that is safe in the body of an element and in an attribute. The one HTML escaper of the site code.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Text that is safe in the body of an element: the quotes stay as they are. Use [`esc`] for an attribute.
pub fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
#[path = "example_block_test.rs"]
mod example_block_test;

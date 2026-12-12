//! The link of the widgets page: `?proglang=rust&theme=flora`.
//!
//! The pure functions of `docs-widgets.js` (what a query asks for, how a state becomes a query)
//! run in node where the machine has it. The lists they validate against are the page's own: the
//! language list (`wg-langs`) and the options of the theme dropdown, which the generator writes
//! from one list, so the script has no second copy.

use std::{
    io::Write as _,
    process::{Command, Stdio},
};

use serde_json::{json, Value};

use super::{
    page::{page, THEMES},
    snippets::Language,
};

const WIDGETS_JS: &str = include_str!("../../../templates/docs-widgets.js");

fn lang(id: &str, name: &str, format: bool) -> Language {
    Language {
        id: id.to_string(),
        name: name.to_string(),
        highlight: id.to_string(),
        dom: true,
        format,
        note: String::new(),
    }
}

fn languages() -> Vec<Language> {
    vec![
        lang("c", "C", false),
        lang("cpp", "C++", false),
        lang("python", "Python", false),
        lang("rust", "Rust", false),
        lang("xml", "XML", true),
        lang("json", "JSON", true),
    ]
}

fn the_page() -> String {
    page(&[], &[], &[], &languages(), &|class| format!("/ui/api/0.2.0#st.{class}"), None)
}

/// What the script validates against, read from the page the way the script reads it: the ids of
/// the language list and the values of the theme options.
fn allowed_of(html: &str) -> Value {
    let start = html.find("id=\"wg-langs\">").expect("the language list") + "id=\"wg-langs\">".len();
    let end = start + html[start..].find("</script>").expect("the list ends");
    let langs: Vec<Value> = serde_json::from_str(&html[start..end]).expect("the list is JSON");
    let select = html.find("<select id=\"wg-theme\">").expect("the theme dropdown");
    let select_end = select + html[select..].find("</select>").expect("the dropdown ends");
    let themes: Vec<String> = html[select..select_end]
        .split("<option value=\"")
        .skip(1)
        .map(|o| o[..o.find('"').unwrap()].to_string())
        .collect();
    json!({
        "proglang": langs.iter().map(|l| l["id"].clone()).collect::<Vec<_>>(),
        "theme": themes,
    })
}

#[test]
fn the_lists_the_script_validates_against_come_from_the_generator_once() {
    let html = the_page();
    let allowed = allowed_of(&html);
    // the languages are the list of the generator, in its order, formats included
    assert_eq!(
        allowed["proglang"],
        json!(["c", "cpp", "python", "rust", "xml", "json"])
    );
    // the themes are the list `THEMES` of the page, and the page opens with the first
    let ids: Vec<&str> = THEMES.iter().map(|(id, _)| *id).collect();
    assert_eq!(allowed["theme"], json!(ids));
    assert!(html.contains(&format!("id=\"wg\" data-style=\"{}\"", THEMES[0].0)));
    assert!(html.contains(&format!("<option value=\"{}\" selected>", THEMES[0].0)));
    // the script reads both lists from the page and keeps none of its own: no theme, no format and no
    // language id is a literal of the script
    assert!(WIDGETS_JS.contains("getElementById('wg-langs')"));
    assert!(WIDGETS_JS.contains("themeSelect.options"));
    for (id, _) in THEMES {
        for quote in ['\'', '"'] {
            assert!(
                !WIDGETS_JS.contains(&format!("{quote}{id}{quote}")),
                "docs-widgets.js has the theme {id} as a literal"
            );
        }
    }
    assert!(!WIDGETS_JS.contains("FORMATS"), "the formats come from the language list");
    for id in ["xml", "json"] {
        assert!(!WIDGETS_JS.contains(&format!("'{id}'")), "the format {id} is no literal of the script");
    }
}

#[test]
fn the_script_reads_the_link_and_writes_every_switch_to_the_address() {
    // the two parameters, read from the query at load
    assert!(WIDGETS_JS.contains("p.get('proglang')") && WIDGETS_JS.contains("p.get('theme')"));
    assert!(WIDGETS_JS.contains("window.location.search"));
    // a switch of the reader replaces the address and adds no entry of history
    assert_eq!(WIDGETS_JS.matches("history.replaceState").count(), 1, "one place writes the address");
    assert!(!WIDGETS_JS.contains("pushState"));
    // the theme dropdown and the picker write to it; nothing writes at load
    assert!(WIDGETS_JS.contains("remember('theme', themeSelect.value)"));
    assert!(WIDGETS_JS.contains("remember('proglang', now)"));
    assert_eq!(WIDGETS_JS.matches("remember(").count(), 3, "the definition and two switches");
    // the old name of the theme parameter still works, and `style` leaves the address when the theme is set
    assert!(WIDGETS_JS.contains("p.get('style')") && WIDGETS_JS.contains("p.delete('style')"));
    // the pure part comes before the first use of the document
    assert!(
        WIDGETS_JS.find("module.exports").unwrap() < WIDGETS_JS.find("document.getElementById").unwrap(),
        "the functions can be loaded without a page"
    );
    // a page without a query is the page of before: the stored choice, then the page's own default
    assert!(WIDGETS_JS.contains("asked.theme || Link.pick(stored, allowed.theme) || root.getAttribute('data-style')"));
}

/// `node`, if the machine has it. `AZ_REQUIRE_NODE=1` turns a missing node into a failure.
fn node() -> Option<()> {
    if Command::new("node").arg("--version").output().is_ok() {
        return Some(());
    }
    assert!(
        std::env::var_os("AZ_REQUIRE_NODE").is_none(),
        "AZ_REQUIRE_NODE is set and node does not start"
    );
    eprintln!("SKIPPED: node is not on this machine; the structure tests above still ran");
    None
}

const HARNESS: &str = r#"
const Link = require(process.env.AZ_JS_FILE);
const cases = JSON.parse(require('fs').readFileSync(0, 'utf8'));
const bad = [];
for (const c of cases) {
  const got = Link[c.fn](...c.args);
  if (JSON.stringify(got) !== JSON.stringify(c.expect)) {
    bad.push(JSON.stringify(c) + ' got ' + JSON.stringify(got));
  }
}
if (bad.length) { console.error(bad.join('\n')); process.exit(1); }
console.log('ok ' + cases.length);
"#;

fn run_cases(cases: &Value) -> Option<String> {
    node()?;
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/docs-widgets.js");
    let mut child = Command::new("node")
        .arg("-e")
        .arg(HARNESS)
        .env("AZ_JS_FILE", file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("node starts");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(cases.to_string().as_bytes())
        .expect("the cases are written");
    let out = child.wait_with_output().expect("node ends");
    assert!(
        out.status.success(),
        "the functions of the script disagree:\n{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[test]
fn the_script_validates_and_parses_the_query_with_the_lists_of_the_page() {
    let allowed = allowed_of(&the_page());
    let read = |search: &str, proglang: Value, theme: Value| {
        json!({"fn": "read", "args": [search, allowed], "expect": {"proglang": proglang, "theme": theme}})
    };
    let cases = json!([
        // a link that names both
        read("?proglang=rust&theme=flora", json!("rust"), json!("flora")),
        read("?theme=flat&proglang=python", json!("python"), json!("flat")),
        // no query: nothing is asked
        read("", Value::Null, Value::Null),
        read("?", Value::Null, Value::Null),
        // a value the page does not offer is ignored, the other one still counts
        read("?proglang=cobol&theme=flat", Value::Null, json!("flat")),
        read("?proglang=c&theme=neon", json!("c"), Value::Null),
        read("?proglang=cobol&theme=neon", Value::Null, Value::Null),
        // the values are exact: no case folding, no empty value, no name of the prototype
        read("?proglang=Rust&theme=FLORA", Value::Null, Value::Null),
        read("?proglang=&theme=", Value::Null, Value::Null),
        read("?proglang=constructor&theme=toString", Value::Null, Value::Null),
        read("?proglang=cpp17", Value::Null, Value::Null),
        // the formats are listed with the languages
        read("?proglang=xml", json!("xml"), Value::Null),
        read("?proglang=json&theme=flora", json!("json"), json!("flora")),
        // the first of a repeated parameter counts
        read("?proglang=rust&proglang=c", json!("rust"), Value::Null),
        // other parameters and an address after the question mark do not matter
        read("?x=1&proglang=c&y=2", json!("c"), Value::Null),
        // the old name of the theme still works; the new name wins, and a bad new name falls back to the old one
        read("?style=flat", Value::Null, json!("flat")),
        read("?theme=flora&style=flat", Value::Null, json!("flora")),
        read("?theme=neon&style=flat", Value::Null, json!("flat")),
        read("?style=neon", Value::Null, Value::Null),
        {"fn": "pick", "args": ["rust", ["c", "rust"]], "expect": "rust"},
        {"fn": "pick", "args": ["go", ["c", "rust"]], "expect": null},
        {"fn": "pick", "args": [null, ["c", "rust"]], "expect": null},
        {"fn": "pick", "args": [3, ["c", "rust"]], "expect": null},
        {"fn": "pick", "args": ["rust", []], "expect": null},
    ]);
    let count = cases.as_array().unwrap().len();
    if let Some(out) = run_cases(&cases) {
        assert_eq!(out, format!("ok {count}"));
    }
}

#[test]
fn a_switch_writes_one_parameter_and_leaves_the_others() {
    let cases = json!([
        {"fn": "write", "args": ["", "proglang", "c"], "expect": "?proglang=c"},
        {"fn": "write", "args": ["", "theme", "flat"], "expect": "?theme=flat"},
        {"fn": "write", "args": ["?theme=flora", "proglang", "c"], "expect": "?theme=flora&proglang=c"},
        {"fn": "write", "args": ["?proglang=rust", "proglang", "python"], "expect": "?proglang=python"},
        {"fn": "write", "args": ["?proglang=rust&theme=flora", "theme", "flat"], "expect": "?proglang=rust&theme=flat"},
        // the old `style` goes when the theme is set, and stays when only the language changes
        {"fn": "write", "args": ["?style=flat", "theme", "flora"], "expect": "?theme=flora"},
        {"fn": "write", "args": ["?style=flat", "proglang", "c"], "expect": "?style=flat&proglang=c"},
        // an unrelated parameter stays, spelled the way the browser spells it
        {"fn": "write", "args": ["?a=b%20c", "theme", "flat"], "expect": "?a=b+c&theme=flat"},
    ]);
    let count = cases.as_array().unwrap().len();
    if let Some(out) = run_cases(&cases) {
        assert_eq!(out, format!("ok {count}"));
    }
}

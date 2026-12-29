//! AzBuilder PROJECTS: a folder on disk that the builder UI browses, edits and
//! saves into, driven end to end through the REAL op dispatch
//! (`process_debug_event` + the scenario runner) on a headless window.
//!
//! A project is a folder:
//!
//! ```text
//! <root>/azul-project.json              the manifest
//! <root>/document.json                  the builder document
//! <root>/components/<library>/<name>.json   one file per user component
//! <root>/styles/*.css                   stylesheets applied to the document
//! <root>/tests/*.json, snapshots/*.json, export/<language>/…
//! ```
//!
//! Every scenario checks the op's answer AND the disk (read back here with
//! `std::fs`), and the ones that apply a file (a stylesheet, a component, a
//! document) also check the NATIVE window (`assert_layout` / `assert_dom` read
//! the live `StyledDom`), because "saved" is only half of "saving a stylesheet
//! re-applies it".
//!
//! Path safety is the other half: every path an op takes is RELATIVE to the
//! project root, and nothing may reach outside it — not `..`, not an absolute
//! path, not a symlink that leads out, not a zip entry.

use std::path::{Path, PathBuf};

use super::{run_e2e_test, E2eTest, E2eTestResult};

/// Run `steps` as one headless scenario on a 400x300 window.
fn run(name: &str, continue_on_failure: bool, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": continue_on_failure },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

/// Every failing step, one line each — the assertion message a red run prints.
fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| {
            format!(
                "  step {} `{}`: {}",
                s.step_index,
                s.op,
                s.error.clone().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_passes(result: &E2eTestResult) {
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "scenario '{}' failed:\n{}",
        result.name,
        failures(result)
    );
}

/// `(status, error)` of step `i`.
fn step(result: &E2eTestResult, i: usize) -> (String, String) {
    result
        .steps
        .iter()
        .find(|s| s.step_index == i)
        .map(|s| (s.status.clone(), s.error.clone().unwrap_or_default()))
        .unwrap_or_else(|| ("missing".to_string(), String::new()))
}

/// The frame barrier every scenario in `e2e/` puts between a DOM change and
/// the assertions about it.
fn settle() -> [serde_json::Value; 2] {
    [
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
    ]
}

/// A fresh, not-yet-existing directory under the system temp dir. Removed
/// again when the guard drops (best effort: a failing test leaves it behind
/// for inspection only if the removal fails).
pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "azb-{tag}-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        TempDir(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn str(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn read_json(p: &Path) -> serde_json::Value {
    serde_json::from_str(&read(p)).unwrap_or_else(|e| panic!("{} is not JSON: {e}", p.display()))
}

fn write(p: &Path, s: &str) {
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).expect("create the parent directory");
    }
    std::fs::write(p, s).expect("write the fixture file");
}

/// A zip archive of `(path, content)` entries, base64 — what the UI uploads.
fn zip_base64(entries: &[(&str, &str)]) -> String {
    let zip = crate::zip::ZipFile {
        entries: entries
            .iter()
            .map(|(p, c)| crate::zip::ZipFileEntry::file(*p, c.as_bytes().to_vec()))
            .collect(),
    };
    let bytes = zip
        .to_bytes(&crate::zip::ZipWriteConfig::default())
        .expect("build the zip fixture");
    crate::callbacks::base64_encode(&bytes)
}

/// Standard base64, padding and whitespace tolerated (for reading back a
/// `data:` URI the server answered).
fn base64_decode(s: &str) -> Vec<u8> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in s.bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = T.iter().position(|&t| t == b).expect("a base64 character") as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn a_project_folder_is_created_listed_and_its_files_are_read_written_renamed_and_deleted() {
    let root = TempDir::new("project-files");
    let result = run(
        "project_files",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "assert_response", "contains": "\"created\":true" }),
            // The skeleton of a new project, as the tree the UI renders.
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"azul-project.json\"" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"components\"" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"styles\"" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"tests\"" }),
            serde_json::json!({ "op": "project_write_file", "path": "styles/app.css",
                                "content": "body { color: #123456; }" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"written\":true" }),
            serde_json::json!({ "op": "project_read_file", "path": "styles/app.css" }),
            serde_json::json!({ "op": "assert_response", "contains": "#123456" }),
            // A folder, a file in it (parents are created on write).
            serde_json::json!({ "op": "project_create", "path": "notes", "directory": true }),
            serde_json::json!({ "op": "project_create", "path": "notes/a.txt", "content": "hello" }),
            serde_json::json!({ "op": "project_rename", "from": "notes/a.txt", "to": "notes/b.txt" }),
            serde_json::json!({ "op": "project_list" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"notes/b.txt\"" }),
            serde_json::json!({ "op": "assert_response", "not_contains": "\"path\":\"notes/a.txt\"" }),
            serde_json::json!({ "op": "project_read_file", "path": "notes/b.txt" }),
            serde_json::json!({ "op": "assert_response", "contains": "hello" }),
            serde_json::json!({ "op": "project_delete", "path": "notes" }),
            serde_json::json!({ "op": "project_list" }),
            serde_json::json!({ "op": "assert_response", "not_contains": "\"path\":\"notes" }),
            serde_json::json!({ "op": "project_info" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"open\":true" }),
            serde_json::json!({ "op": "project_close" }),
            serde_json::json!({ "op": "project_info" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"open\":false" }),
        ],
    );
    assert_passes(&result);

    let manifest = read_json(&root.path().join("azul-project.json"));
    assert_eq!(
        manifest["format"], "azul-project",
        "the manifest names its format"
    );
    assert!(root.path().join("components").is_dir());
    assert!(root.path().join("styles").is_dir());
    assert!(root.path().join("tests").is_dir());
    assert!(root.path().join("snapshots").is_dir());
    assert_eq!(
        read(&root.path().join("styles/app.css")),
        "body { color: #123456; }"
    );
    assert!(
        !root.path().join("notes").exists(),
        "project_delete removes the folder"
    );
}

/// The editor's "New file" and "Rename" must never clobber a file.
#[test]
fn creating_a_file_that_exists_is_refused_and_the_file_is_kept() {
    let root = TempDir::new("project-create");
    let result = run(
        "project_create_exists",
        true,
        vec![
            /* 0 */
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            /* 1 */
            serde_json::json!({ "op": "project_create", "path": "a.txt", "content": "one" }),
            /* 2 */
            serde_json::json!({ "op": "project_create", "path": "a.txt", "content": "two" }),
            /* 3 */
            serde_json::json!({ "op": "project_rename", "from": "a.txt", "to": "azul-project.json" }),
        ],
    );
    for i in [0, 1] {
        assert_eq!(
            step(&result, i).0,
            "pass",
            "step {i}:\n{}",
            failures(&result)
        );
    }
    for i in [2, 3] {
        let (st, err) = step(&result, i);
        assert_eq!(
            st,
            "fail",
            "step {i} must be refused:\n{}",
            failures(&result)
        );
        assert!(
            err.contains("exists"),
            "step {i} must say the target exists: {err}"
        );
    }
    assert_eq!(read(&root.path().join("a.txt")), "one");
}

#[test]
fn every_path_that_leaves_the_project_root_is_refused_and_nothing_outside_is_touched() {
    let root = TempDir::new("project-root");
    let outside = TempDir::new("project-outside");
    write(&outside.path().join("secret.txt"), "secret");
    let outside_name = outside
        .path()
        .file_name()
        .expect("a temp dir has a name")
        .to_string_lossy()
        .into_owned();
    let absolute = outside
        .path()
        .join("abs.txt")
        .to_string_lossy()
        .into_owned();

    let result = run(
        "project_traversal",
        true,
        vec![
            /* 0: nothing is open yet */
            serde_json::json!({ "op": "project_read_file", "path": "azul-project.json" }),
            /* 1 */
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            /* 2: up and over into the neighbour */
            serde_json::json!({ "op": "project_read_file",
                                "path": format!("../{outside_name}/secret.txt") }),
            /* 3: an absolute path */
            serde_json::json!({ "op": "project_write_file", "path": absolute, "content": "x" }),
            /* 4: `..` hidden in the middle */
            serde_json::json!({ "op": "project_write_file", "path": "styles/../../evil.txt",
                                "content": "x" }),
            /* 5: a rename target outside */
            serde_json::json!({ "op": "project_rename", "from": "azul-project.json",
                                "to": "../stolen.json" }),
            /* 6: the root itself */
            serde_json::json!({ "op": "project_delete", "path": "" }),
            /* 7 */
            serde_json::json!({ "op": "project_delete", "path": "." }),
            /* 8 */
            serde_json::json!({ "op": "project_create", "path": "..", "directory": true }),
            /* 9: a NUL byte */
            serde_json::json!({ "op": "project_write_file", "path": "a\u{0}b.txt", "content": "x" }),
            /* 10: backslashes are separators too */
            serde_json::json!({ "op": "project_write_file", "path": "styles\\..\\..\\evil2.txt",
                                "content": "x" }),
            /* 11: the project still works */
            serde_json::json!({ "op": "project_list" }),
        ],
    );
    let (st, err) = step(&result, 0);
    assert_eq!(st, "fail", "a file op before project_open must be refused");
    assert!(
        err.contains("no project is open"),
        "step 0 must say why: {err}"
    );
    for i in [1, 11] {
        assert_eq!(
            step(&result, i).0,
            "pass",
            "step {i}:\n{}",
            failures(&result)
        );
    }
    for (i, needle) in [
        (2, ".."),
        (3, "absolute"),
        (4, ".."),
        (5, ".."),
        (6, "root"),
        (7, "root"),
        (8, ".."),
        (9, "NUL"),
        (10, ".."),
    ] {
        let (st, err) = step(&result, i);
        assert_eq!(
            st,
            "fail",
            "step {i} must be refused:\n{}",
            failures(&result)
        );
        assert!(
            err.contains(needle),
            "step {i}'s refusal must say why (expected '{needle}' in: {err})"
        );
    }

    assert_eq!(read(&outside.path().join("secret.txt")), "secret");
    assert!(!outside.path().join("abs.txt").exists());
    let parent = root.path().parent().expect("the temp dir has a parent");
    assert!(!parent.join("evil.txt").exists());
    assert!(!parent.join("evil2.txt").exists());
    assert!(!parent.join("stolen.json").exists());
    assert!(
        root.path().join("azul-project.json").is_file(),
        "the manifest survived"
    );
}

/// A symlink INSIDE the project that points OUTSIDE is a way out, whatever
/// the path spells: the check is on where the path really leads.
#[cfg(unix)]
#[test]
fn a_symlink_that_leads_out_of_the_project_is_refused() {
    let root = TempDir::new("project-symlink");
    let outside = TempDir::new("project-symlink-out");
    write(&outside.path().join("secret.txt"), "secret");
    std::fs::create_dir_all(root.path()).expect("create the project folder");
    std::os::unix::fs::symlink(outside.path(), root.path().join("escape"))
        .expect("create the symlink fixture");
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        root.path().join("secret-link.txt"),
    )
    .expect("create the file symlink fixture");

    let result = run(
        "project_symlink",
        true,
        vec![
            /* 0 */
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            /* 1 */
            serde_json::json!({ "op": "project_read_file", "path": "escape/secret.txt" }),
            /* 2 */
            serde_json::json!({ "op": "project_write_file", "path": "escape/new.txt",
                                        "content": "x" }),
            /* 3 */
            serde_json::json!({ "op": "project_read_file", "path": "secret-link.txt" }),
            /* 4 */
            serde_json::json!({ "op": "project_write_file", "path": "secret-link.txt",
                                        "content": "overwritten" }),
            /* 5 */
            serde_json::json!({ "op": "project_delete", "path": "escape/secret.txt" }),
            /* 6: the listing shows the links but never walks into them */
            serde_json::json!({ "op": "project_list" }),
            /* 7 */
            serde_json::json!({ "op": "assert_response", "contains": "\"path\":\"escape\"" }),
            /* 8 */
            serde_json::json!({ "op": "assert_response", "not_contains": "escape/secret.txt" }),
        ],
    );
    for i in [0, 6, 7, 8] {
        assert_eq!(
            step(&result, i).0,
            "pass",
            "step {i}:\n{}",
            failures(&result)
        );
    }
    for i in 1..=5 {
        let (st, err) = step(&result, i);
        assert_eq!(
            st,
            "fail",
            "step {i} must be refused:\n{}",
            failures(&result)
        );
        assert!(
            err.contains("outside"),
            "step {i} must say it leads outside: {err}"
        );
    }
    assert_eq!(read(&outside.path().join("secret.txt")), "secret");
    assert!(!outside.path().join("new.txt").exists());
}

#[test]
fn saving_the_project_writes_the_builder_document_and_one_file_per_user_component() {
    let root = TempDir::new("project-save");
    let result = run(
        "project_save",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            // uid 1: the card, uid 2: its heading.
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "div",
                                "attrs": { "class": "card" } }),
            serde_json::json!({ "op": "builder_insert", "parent": 1, "component": "h1",
                                "attrs": { "text": "Title" } }),
            serde_json::json!({ "op": "builder_convert_to_component", "node": 1,
                                "library": "user", "name": "card" }),
            // uid 3.
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p",
                                "attrs": { "id": "hello", "text": "Hello" } }),
            serde_json::json!({ "op": "project_save" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"document.json\"" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"components/user/card.json\"" }),
        ],
    );
    assert_passes(&result);

    let doc = read_json(&root.path().join("document.json"));
    assert_eq!(doc["format"], "azul-builder-document");
    let body = &doc["root"];
    assert_eq!(body["tag"], "body");
    let kids = body["children"].as_array().expect("the body has children");
    assert_eq!(kids.len(), 2, "the instance and the paragraph: {doc}");
    assert_eq!(kids[0]["kind"], "component");
    assert_eq!(kids[0]["library"], "user");
    assert_eq!(kids[0]["tag"], "card");
    assert_eq!(kids[1]["tag"], "p");
    assert_eq!(kids[1]["attrs"]["text"], "Hello");
    assert!(
        !read(&root.path().join("document.json")).contains("\"uid\""),
        "uids are the session's, not the file's"
    );

    let card = read_json(&root.path().join("components/user/card.json"));
    assert_eq!(card["format"], "azul-component");
    assert_eq!(card["library"], "user");
    assert_eq!(card["name"], "card");
    let template = card["template"]
        .as_str()
        .expect("a converted component has a template");
    assert!(
        template.contains("{text}"),
        "the template keeps its placeholder: {template}"
    );
    let fields = card["fields"].as_array().expect("fields");
    assert!(
        fields
            .iter()
            .any(|f| f["name"] == "text" && f["default"] == "Title"),
        "the inferred parameter and its default: {card}"
    );
}

#[test]
fn loading_a_project_restores_its_components_stylesheets_and_document_in_the_native_window() {
    let root = TempDir::new("project-load");
    write(
        &root.path().join("azul-project.json"),
        r#"{ "format": "azul-project", "version": 1, "name": "Loaded" }"#,
    );
    write(
        &root.path().join("components/lib5/badge.json"),
        r#"{
            "format": "azul-component", "version": 1,
            "library": "lib5", "name": "badge", "display_name": "Badge",
            "description": "A badge",
            "fields": [ { "name": "text", "type": "String", "default": "New" } ],
            "css": ".badge { color: #ff0000; }",
            "template": "<span class=\"badge\">{text}</span>"
        }"#,
    );
    write(
        &root.path().join("styles/app.css"),
        "#box { width: 123px; height: 20px; }",
    );
    write(
        &root.path().join("document.json"),
        r#"{
            "format": "azul-builder-document", "version": 1,
            "root": { "kind": "element", "tag": "body", "attrs": {}, "children": [
                { "kind": "element", "tag": "div", "attrs": { "id": "box" }, "children": [] },
                { "kind": "element", "tag": "p", "attrs": { "id": "hello", "text": "Hi there" },
                  "children": [] },
                { "kind": "component", "library": "lib5", "tag": "badge",
                  "attrs": { "text": "Loaded" }, "children": [] }
            ] }
        }"#,
    );
    let [wf, w] = settle();
    let result = run(
        "project_load",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str() }),
            serde_json::json!({ "op": "assert_response", "contains": "\"name\":\"Loaded\"" }),
            serde_json::json!({ "op": "project_load" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"lib5:badge\"" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"styles/app.css\"" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_exists", "selector": "#hello" }),
            serde_json::json!({ "op": "assert_dom", "contains": "Hi there" }),
            serde_json::json!({ "op": "assert_node_count", "selector": ".badge", "expected": 1 }),
            serde_json::json!({ "op": "assert_dom", "contains": "Loaded" }),
            // The project stylesheet reached the window.
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 123, "tolerance": 1 }),
            // The component is registered: the palette lists it.
            serde_json::json!({ "op": "get_library_components", "library": "lib5" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"tag\":\"badge\"" }),
            // The document is the builder's now: it edits on from here.
            serde_json::json!({ "op": "builder_get_document" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"active\":true" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"can_undo\":false" }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p",
                                "attrs": { "id": "after", "text": "Added" } }),
            wf,
            w,
            serde_json::json!({ "op": "assert_exists", "selector": "#after" }),
            serde_json::json!({ "op": "assert_exists", "selector": "#hello" }),
        ],
    );
    assert_passes(&result);
}

#[test]
fn saving_a_stylesheet_re_applies_it_to_the_native_window() {
    let root = TempDir::new("project-css");
    let [wf, w] = settle();
    let result = run(
        "project_stylesheet",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "div",
                                "attrs": { "id": "box" } }),
            serde_json::json!({ "op": "project_write_file", "path": "styles/a-base.css",
                                "content": "#box { width: 50px; height: 20px; }" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"applied\":\"stylesheet\"" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 50, "tolerance": 1 }),
            // A later file (path order) wins on equal specificity.
            serde_json::json!({ "op": "project_write_file", "path": "styles/b-theme.css",
                                "content": "#box { width: 123px; }" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 123, "tolerance": 1 }),
            // Saving it again re-applies the new text.
            serde_json::json!({ "op": "project_write_file", "path": "styles/b-theme.css",
                                "content": "#box { width: 200px; }" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 200, "tolerance": 1 }),
            // Deleting it takes it off the window.
            serde_json::json!({ "op": "project_delete", "path": "styles/b-theme.css" }),
            wf,
            w,
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 50, "tolerance": 1 }),
        ],
    );
    assert_passes(&result);
}

#[test]
fn saving_a_component_file_re_registers_the_component_and_its_instances_update() {
    let root = TempDir::new("project-component");
    let changed = serde_json::json!({
        "format": "azul-component", "version": 1,
        "library": "user", "name": "card", "display_name": "Card", "description": "",
        "fields": [ { "name": "text", "type": "String", "default": "Changed" } ],
        "css": "",
        "template": "<div class=\"card\"><h2>{text}</h2></div>",
    })
    .to_string();
    let [wf, w] = settle();
    let result = run(
        "project_component_file",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "div",
                                "attrs": { "class": "card" } }),
            serde_json::json!({ "op": "builder_insert", "parent": 1, "component": "h1",
                                "attrs": { "text": "Title" } }),
            serde_json::json!({ "op": "builder_convert_to_component", "node": 1,
                                "library": "user", "name": "card" }),
            serde_json::json!({ "op": "project_save" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_node_count", "selector": "h1", "expected": 1 }),
            // The editor saves the component file: the component changes, and
            // so does every instance on screen.
            serde_json::json!({ "op": "project_write_file", "path": "components/user/card.json",
                                "content": changed }),
            serde_json::json!({ "op": "assert_response", "contains": "\"applied\":\"component\"" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_node_count", "selector": "h1", "expected": 0 }),
            serde_json::json!({ "op": "assert_node_count", "selector": "h2", "expected": 1 }),
            // The instance has no argument: the new default shows.
            serde_json::json!({ "op": "assert_dom", "contains": "Changed" }),
            serde_json::json!({ "op": "get_component_render_tree", "library": "user",
                                "name": "card" }),
            serde_json::json!({ "op": "assert_response", "contains": "h2" }),
            // A broken file is still SAVED (it is the user's text), but not
            // applied, and the answer says why; the window keeps the last
            // good version.
            serde_json::json!({ "op": "project_write_file", "path": "components/user/card.json",
                                "content": "{ not json" }),
            serde_json::json!({ "op": "assert_response", "contains": "\"written\":true" }),
            serde_json::json!({ "op": "assert_response", "contains": "apply_error" }),
            wf,
            w,
            serde_json::json!({ "op": "assert_node_count", "selector": "h2", "expected": 1 }),
        ],
    );
    assert_passes(&result);
    assert_eq!(
        read(&root.path().join("components/user/card.json")),
        "{ not json",
        "the file on disk is exactly what the editor saved"
    );
}

#[test]
fn a_project_exports_as_a_zip_and_a_zip_imports_back_without_leaving_the_root() {
    let root = TempDir::new("project-zip");
    let good = zip_base64(&[
        ("styles/imported.css", "#imported { width: 1px; }"),
        ("tests/t1.json", r#"{ "name": "t1", "steps": [] }"#),
    ]);
    // One bad entry spoils the whole archive: nothing of it is written.
    let evil = zip_base64(&[("styles/ok.css", "ok"), ("../evil.txt", "evil")]);
    let evil_abs = zip_base64(&[("/tmp/azb-evil-abs.txt", "evil")]);
    // Few bytes that unpack to more than a file may have (16 MiB).
    let evil_big = zip_base64(&[("styles/big.css", &" ".repeat(16 * 1024 * 1024 + 1))]);
    let result = run(
        "project_zip",
        true,
        vec![
            /* 0 */
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            /* 1 */
            serde_json::json!({ "op": "project_write_file", "path": "styles/x.css",
                                        "content": "#x { width: 2px; }" }),
            /* 2 */ serde_json::json!({ "op": "project_export_zip" }),
            /* 3 */
            serde_json::json!({ "op": "assert_response",
                                        "contains": "data:application/zip;base64,UEsDB" }),
            /* 4 */
            serde_json::json!({ "op": "project_import_zip",
                                        "data": format!("data:application/zip;base64,{good}") }),
            /* 5 */
            serde_json::json!({ "op": "assert_response", "contains": "styles/imported.css" }),
            /* 6 */ serde_json::json!({ "op": "project_import_zip", "data": evil }),
            /* 7 */ serde_json::json!({ "op": "project_import_zip", "data": evil_abs }),
            /* 8 */ serde_json::json!({ "op": "project_list" }),
            /* 9 */
            serde_json::json!({ "op": "assert_response", "not_contains": "styles/ok.css" }),
            /* 10 */ serde_json::json!({ "op": "project_import_zip", "data": evil_big }),
        ],
    );
    for i in [0, 1, 2, 3, 4, 5, 8, 9] {
        assert_eq!(
            step(&result, i).0,
            "pass",
            "step {i}:\n{}",
            failures(&result)
        );
    }
    for (i, needle) in [(6, ".."), (7, "absolute"), (10, "\"styles/big.css\" is larger than")] {
        let (st, err) = step(&result, i);
        assert_eq!(
            st,
            "fail",
            "step {i} must be refused:\n{}",
            failures(&result)
        );
        assert!(
            err.contains(needle),
            "step {i} must say why ({needle}): {err}"
        );
    }

    assert_eq!(
        read(&root.path().join("styles/imported.css")),
        "#imported { width: 1px; }"
    );
    assert!(root.path().join("tests/t1.json").is_file());
    assert!(
        !root.path().join("styles/ok.css").exists(),
        "an archive is all or nothing"
    );
    let parent = root.path().parent().expect("the temp dir has a parent");
    assert!(!parent.join("evil.txt").exists());
    assert!(!Path::new("/tmp/azb-evil-abs.txt").exists());

    // The export is a real zip of the project.
    let export = result
        .steps
        .iter()
        .find(|s| s.step_index == 2)
        .and_then(|s| s.response.clone())
        .expect("project_export_zip answered");
    let url = export["value"]["download_url"]
        .as_str()
        .expect("a download_url")
        .to_string();
    let b64 = url.split_once(',').map(|(_, b)| b).expect("a data: URI");
    let zip =
        crate::zip::ZipFile::from_bytes(&base64_decode(b64), &crate::zip::ZipReadConfig::default())
            .expect("the export is a zip");
    let paths = zip.paths();
    assert!(paths.contains(&"azul-project.json"), "{paths:?}");
    assert!(paths.contains(&"styles/x.css"), "{paths:?}");
}

// ── B5: the document's own stylesheet travels with the document ──

#[test]
fn the_documents_stylesheet_is_saved_in_document_json_and_loads_back_into_the_window() {
    let root = TempDir::new("doc-stylesheet");
    let [wf, w] = settle();
    let result = run(
        "project_document_stylesheet",
        false,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p",
                                "attrs": { "id": "box", "text": "x" } }),
            serde_json::json!({ "op": "builder_set_stylesheet", "css": "#box { width: 123px; }" }),
            serde_json::json!({ "op": "project_save" }),
            // Give the window back: the document and its sheet are gone...
            serde_json::json!({ "op": "builder_reset" }),
            wf.clone(),
            w.clone(),
            serde_json::json!({ "op": "assert_not_exists", "selector": "#box" }),
            // ...and come back from document.json, sheet and all.
            serde_json::json!({ "op": "project_load" }),
            wf,
            w,
            serde_json::json!({ "op": "assert_layout", "selector": "#box", "property": "width",
                                "expected": 123, "tolerance": 1 }),
            serde_json::json!({ "op": "builder_get_stylesheet" }),
            serde_json::json!({ "op": "assert_response", "contains": "#box { width: 123px; }" }),
        ],
    );
    assert_passes(&result);
    let doc = read_json(&root.path().join("document.json"));
    assert_eq!(doc["stylesheet"], "#box { width: 123px; }", "{doc}");
}

/// A library in a file that carries the name of the built-in one took its place, and the
/// palette of AzBuilder had lost every component.
#[test]
fn a_file_does_not_take_the_place_of_the_built_in_components() {
    let library = |name: &str, component: &str, shown: &str, replace: bool| {
        serde_json::json!({
            "op": "import_component_library",
            "replace": replace,
            "library": { "name": name, "version": "1.0", "description": "", "components": [
                { "name": component, "display_name": shown }
            ] }
        })
    };
    let result = run(
        "import_over_the_builtins",
        true,
        vec![
            library("builtin", "mine", "Mine", true),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "div" }),
            library("mylib", "mine", "Mine", false),
            /* 3: the file of somebody else, with a library of the same name */
            library("mylib", "theirs", "Theirs", false),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "library": "mylib", "component": "mine" }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "library": "mylib", "component": "theirs" }),
            library("mylib", "mine", "Another", false),
            serde_json::json!({ "op": "get_library_components", "library": "mylib" }),
            /* 8: the same file again takes nothing away */
            library("mylib", "mine", "Mine", false),
            library("mylib", "mine", "Another", true),
            serde_json::json!({ "op": "get_library_components", "library": "mylib" }),
        ],
    );
    let of = |i: usize| result.steps.iter().find(|s| s.step_index == i).expect("the step ran");
    assert_eq!(of(0).status, "fail", "{}", failures(&result));
    assert!(of(0).error.as_deref().unwrap_or_default().contains("another name"), "{}", failures(&result));
    assert_eq!(of(1).status, "pass", "the built-in div is still there: {}", failures(&result));
    for step in 2..=10 {
        assert_eq!(of(step).status, "pass", "step {step}: {}", failures(&result));
    }
    assert_eq!(would_replace(&result, 6), ["mylib:mine"]);
    let shown = |step: usize| {
        let answer = of(step).response.clone().expect("the components");
        let of_mine = answer["value"]["components"].as_array().expect("a list").iter().find(|c| c["tag"] == "mine").cloned();
        of_mine.expect("mine is there")["display_name"].clone()
    };
    assert_eq!((shown(7), shown(10)), ("Mine".into(), "Another".into()), "only after the yes");
    assert_eq!((would_replace(&result, 8), would_replace(&result, 9)), (Vec::new(), Vec::new()));
}

/// What step `i` would have replaced; empty when it did what it was asked.
fn would_replace(result: &E2eTestResult, i: usize) -> Vec<String> {
    let step = result.steps.iter().find(|s| s.step_index == i).expect("the step ran");
    let answer = step.response.clone().unwrap_or_else(|| panic!("step {i} answered nothing: {:?}", step.error));
    if answer["type"] != "would_replace" {
        return Vec::new();
    }
    answer["value"]["names"].as_array().expect("the names").iter().map(|name| name.as_str().expect("a name").to_string()).collect()
}

/// Imports `entries` into the project at `root`. The answers are those of the open (0) and of the import (1).
fn import(root: &TempDir, entries: &[(&str, &str)], replace: bool) -> E2eTestResult {
    run(
        "project_import",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "project_import_zip", "data": zip_base64(entries), "replace": replace }),
        ],
    )
}

/// Every file of the project but its manifest, with its text.
fn files_of(root: &TempDir) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut folders = vec![root.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root.path()).expect("below the root").to_string_lossy().replace('\\', "/");
                files.push((name, read(&path)));
            }
        }
    }
    files.retain(|(name, _)| name != "azul-project.json");
    files.sort();
    files
}

fn texts(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect()
}

/// "Import ZIP" wrote over the files of the project without a word.
#[test]
fn a_zip_replaces_files_of_the_project_only_after_a_yes() {
    let root = TempDir::new("zip-asks");
    write(&root.path().join("styles/app.css"), "mine");
    write(&root.path().join("notes.txt"), "mine too");
    let archive = [("styles/app.css", "theirs"), ("styles/deep/new.css", "new"), ("notes.txt", "theirs too")];
    let asked = import(&root, &archive, false);
    assert_eq!(would_replace(&asked, 1), ["styles/app.css", "notes.txt"]);
    assert_eq!(files_of(&root), texts(&[("notes.txt", "mine too"), ("styles/app.css", "mine")]), "\"Cancel\" is that nothing more comes");
    assert!(!root.path().join("styles/deep").exists());

    let done = import(&root, &archive, true);
    assert_eq!(step(&done, 1).0, "pass", "{}", failures(&done));
    assert_eq!(would_replace(&done, 1), [""; 0]);
    let all = [("notes.txt", "theirs too"), ("styles/app.css", "theirs"), ("styles/deep/new.css", "new")];
    assert_eq!(files_of(&root), texts(&all), "and no folder of the import is left");
}

#[test]
fn names_that_differ_only_in_capital_letters_are_one_file() {
    let root = TempDir::new("zip-capitals");
    write(&root.path().join("styles/app.css"), "mine");
    let archive = [("Styles/APP.css", "theirs")];
    assert_eq!(would_replace(&import(&root, &archive, false), 1), ["styles/app.css"], "the name on the disk");
    assert_eq!(files_of(&root), texts(&[("styles/app.css", "mine")]));
    let done = import(&root, &archive, true);
    assert_eq!(step(&done, 1).0, "pass", "{}", failures(&done));
    assert_eq!(files_of(&root), texts(&[("styles/app.css", "theirs")]));
    // two of the archive that would be one file
    let (status, why) = step(&import(&root, &[("a.css", "1"), ("A.css", "2")], true), 1);
    assert_eq!(status, "fail");
    assert!(why.contains("same file") && why.contains("a.css"), "{why}");
    assert_eq!(files_of(&root), texts(&[("styles/app.css", "theirs")]));
}

#[test]
fn a_zip_brings_no_git_folder_and_does_not_put_a_file_in_the_place_of_a_folder() {
    let root = TempDir::new("zip-git");
    write(&root.path().join("styles/app.css"), "mine");
    let done = import(&root, &[(".git/config", "[core] fsmonitor = evil"), (".GIT/config", "evil"), ("a.css", "a")], false);
    assert_eq!(step(&done, 1).0, "pass", "{}", failures(&done));
    let after = texts(&[("a.css", "a"), ("styles/app.css", "mine")]);
    assert_eq!(files_of(&root), after);
    for entry in ["styles", "a.css/b.css"] {
        let (status, why) = step(&import(&root, &[("b.css", "b"), (entry, "x")], true), 1);
        assert_eq!(status, "fail", "{entry}");
        assert!(why.contains("in the project"), "{why}");
        assert_eq!(files_of(&root), after, "{entry}");
    }
}

/// The copies of the old files lie in a folder of the import while it runs: an archive that names it could write over them.
#[test]
fn a_zip_does_not_reach_the_copies_of_the_old_files() {
    let root = TempDir::new("zip-copies");
    write(&root.path().join("styles/app.css"), "mine");
    let archive = [(".azul-import-0/old-1", "evil"), ("styles/app.css", "theirs"), ("zz", "1"), ("zz/b", "2")];
    let (status, why) = step(&import(&root, &archive, true), 1);
    assert_eq!(status, "fail");
    assert!(why.contains("nothing was changed"), "{why}");
    assert_eq!(files_of(&root), texts(&[("styles/app.css", "mine")]));
}

#[cfg(unix)]
#[test]
fn a_zip_does_not_reach_the_git_folder_through_a_link() {
    let root = TempDir::new("zip-git-link");
    write(&root.path().join(".git/hooks/readme"), "mine");
    std::os::unix::fs::symlink(".git/hooks", root.path().join("hooks")).expect("the link");
    let done = import(&root, &[("hooks/pre-commit", "evil"), ("Hooks/readme", "evil")], true);
    assert_eq!(step(&done, 1).0, "pass", "{}", failures(&done));
    assert!(!root.path().join(".git/hooks/pre-commit").exists());
    assert_eq!(read(&root.path().join(".git/hooks/readme")), "mine");
}

/// The third file cannot be moved to its place: the two before it go back.
#[cfg(unix)]
#[test]
fn an_import_that_fails_in_the_middle_leaves_the_old_files() {
    use std::os::unix::fs::PermissionsExt;
    let root = TempDir::new("zip-middle");
    write(&root.path().join("styles/app.css"), "mine");
    write(&root.path().join("tests/t.json"), "mine too");
    let before = files_of(&root);
    let locked = root.path().join("tests");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).expect("the folder is locked");
    let result = import(&root, &[("styles/app.css", "theirs"), ("new/deep/a.css", "new"), ("tests/t.json", "theirs too")], true);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("and open again");
    let (status, why) = step(&result, 1);
    assert_eq!(status, "fail");
    assert!(why.contains("tests/t.json") && why.contains("nothing was changed"), "{why}");
    assert_eq!(files_of(&root), before);
    assert!(!root.path().join("new").exists(), "no folder of it either");
}

/// The folder has another name on the disk than in the archive, and leads out of the project.
#[cfg(unix)]
#[test]
fn a_zip_does_not_follow_a_link_out_of_the_project_under_another_spelling() {
    let root = TempDir::new("zip-link");
    let outside = TempDir::new("zip-link-out");
    write(&outside.path().join("app.css"), "secret");
    std::fs::create_dir_all(root.path()).expect("the project folder");
    std::os::unix::fs::symlink(outside.path(), root.path().join("themes")).expect("the link");
    for name in ["themes/app.css", "Themes/app.css", "THEMES/new.css"] {
        let (status, why) = step(&import(&root, &[(name, "theirs")], true), 1);
        assert_eq!(status, "fail", "{name}");
        assert!(why.contains("outside"), "{name}: {why}");
    }
    assert_eq!(files_of(&outside), texts(&[("app.css", "secret")]));
}

/// Loading a project replaced a component of the window that had the same name, and the question named only `document.json`.
#[test]
fn loading_a_project_names_what_it_would_replace_in_the_window() {
    let root = TempDir::new("load-asks");
    let card = |shown: &str| serde_json::json!({ "format": "azul-component", "version": 1, "library": "user", "name": "card", "display_name": shown });
    write(&root.path().join("components/user/card.json"), &card("On the disk").to_string());
    write(&root.path().join("components/user/other.json"), r#"{ "format": "azul-component", "library": "user", "name": "other" }"#);
    write(
        &root.path().join("document.json"),
        r#"{ "format": "azul-builder-document", "version": 1, "root": { "kind": "element", "tag": "body", "attrs": {}, "children": [
            { "kind": "element", "tag": "p", "attrs": { "id": "from-disk", "text": "Hi" }, "children": [] } ] } }"#,
    );
    let load = |replace: bool| serde_json::json!({ "op": "project_load", "replace": replace, "also": if replace { vec![] } else { vec!["test Login"] } });
    let result = run(
        "project_load_asks",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "import_component_library", "library": { "name": "user", "version": "1", "description": "",
                "components": [{ "name": "card", "display_name": "In the window" }] } }),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p", "attrs": { "id": "mine", "text": "x" } }),
            /* 3 */
            load(false),
            serde_json::json!({ "op": "get_library_components", "library": "user" }),
            serde_json::json!({ "op": "builder_get_document" }),
            /* 6 */
            load(true),
            serde_json::json!({ "op": "get_library_components", "library": "user" }),
            serde_json::json!({ "op": "builder_get_document" }),
            /* 9: the same once more takes nothing away, not even the history */
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p", "attrs": { "id": "second", "text": "x" } }),
            serde_json::json!({ "op": "project_save" }),
            serde_json::json!({ "op": "project_load" }),
            serde_json::json!({ "op": "builder_undo" }),
            serde_json::json!({ "op": "builder_get_document" }),
        ],
    );
    assert_passes(&result);
    let answer = |i: usize| result.steps.iter().find(|s| s.step_index == i).and_then(|s| s.response.clone()).expect("an answer").to_string();
    assert_eq!(would_replace(&result, 3), ["document.json", "user:card", "test Login"], "and not the one that the window does not have");
    assert!(answer(4).contains("In the window") && !answer(4).contains("\"other\"") && answer(5).contains("mine"), "nothing has changed");
    assert_eq!(would_replace(&result, 6), [""; 0]);
    assert!(answer(7).contains("On the disk") && answer(8).contains("from-disk"));
    assert_eq!(would_replace(&result, 10), [""; 0], "the files are the ones that it loaded");
    assert_eq!(would_replace(&result, 11), [""; 0]);
    assert!(answer(13).contains("from-disk") && !answer(13).contains("second"), "undone after the load");
}

/// The answer of step `i`.
fn value(result: &E2eTestResult, i: usize) -> serde_json::Value {
    let step = result.steps.iter().find(|s| s.step_index == i).expect("the step ran");
    step.response.clone().unwrap_or_else(|| panic!("step {i} answered nothing: {:?}", step.error))["value"].clone()
}

fn read_step(path: &str) -> serde_json::Value {
    serde_json::json!({ "op": "project_read_file", "path": path })
}

fn paragraph(id: &str) -> serde_json::Value {
    serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "p", "attrs": { "id": id, "text": "x" } })
}

#[test]
fn saving_asks_about_a_file_that_was_changed_outside_the_window() {
    let root = TempDir::new("save-changed");
    let save = |replace: bool| serde_json::json!({ "op": "project_save", "replace": replace });
    let result = run(
        "project_save_asks",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            paragraph("first"),
            save(false),
            paragraph("second"),
            save(false),
            /* 5, 6: another program writes it (these two do not tell the window what is in the file) */
            serde_json::json!({ "op": "project_delete", "path": "document.json" }),
            serde_json::json!({ "op": "project_create", "path": "document.json", "content": "{ by hand" }),
            save(false),
            read_step("document.json"),
            save(true),
            read_step("document.json"),
            paragraph("third"),
            save(false),
        ],
    );
    assert_passes(&result);
    assert_eq!((would_replace(&result, 2), would_replace(&result, 4)), (Vec::new(), Vec::new()), "a new file, and its own");
    assert_eq!(would_replace(&result, 7), ["document.json"]);
    assert_eq!(value(&result, 8)["content"], "{ by hand", "nothing is written before the yes");
    assert!(value(&result, 10)["content"].as_str().expect("a text").contains("second"));
    assert_eq!(would_replace(&result, 12), [""; 0], "it is its own again");
}

#[test]
fn saving_into_another_project_writes_nothing_before_the_yes() {
    let root = TempDir::new("save-other");
    write(&root.path().join("document.json"), "their document");
    write(&root.path().join("components/user/card.json"), "their card");
    write(&root.path().join("tests/login.json"), "their test");
    write(&root.path().join("tests/same.json"), "the same");
    let before = files_of(&root);
    let save = |replace: bool| {
        run(
            "project_save_other",
            true,
            vec![
                serde_json::json!({ "op": "project_open", "path": root.str() }),
                serde_json::json!({ "op": "import_component_library", "library": {
                    "name": "user", "version": "1.0", "description": "", "components": [{ "name": "card", "display_name": "Mine" }]
                } }),
                paragraph("mine"),
                serde_json::json!({ "op": "project_save", "replace": replace, "files": [
                    { "path": "tests/login.json", "content": "my test" },
                    { "path": "tests/new.json", "content": "a new one" },
                    { "path": "tests/same.json", "content": "the same" },
                ] }),
            ],
        )
    };

    let asked = save(false);
    assert_passes(&asked);
    assert_eq!(would_replace(&asked, 3), ["tests/login.json", "document.json", "components/user/card.json"]);
    assert_eq!(files_of(&root), before);
    assert!(!root.path().join("azul-project.json").exists(), "nor the files that are new");

    let done = save(true);
    assert_passes(&done);
    assert_eq!(would_replace(&done, 3), [""; 0]);
    assert_eq!((read(&root.path().join("tests/login.json")).as_str(), read(&root.path().join("tests/new.json")).as_str()), ("my test", "a new one"));
    assert!(read(&root.path().join("document.json")).contains("mine"));
    assert!(read(&root.path().join("components/user/card.json")).contains("Mine"));
    assert!(root.path().join("azul-project.json").exists());
}

/// What is typed in a tab is not JSON yet: it goes into the file, and the document of the window does not go over it.
#[test]
fn saving_does_not_write_the_window_over_what_was_typed_into_the_same_file() {
    let root = TempDir::new("save-typed");
    write(&root.path().join("styles/a.css"), "old");
    write(&root.path().join("styles/b.css"), "by another program");
    let tab = |path: &str, was: &str| serde_json::json!({ "path": path, "content": "p { color: red; }", "was": was });
    let result = run(
        "project_save_typed",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            paragraph("mine"),
            serde_json::json!({ "op": "project_save", "files": [
                { "path": "document.json", "content": "{ typed" }, { "path": "document.json", "content": "another" },
            ] }),
            read_step("document.json"),
            serde_json::json!({ "op": "project_save" }),
            read_step("document.json"),
            /* 6: two tabs, one of them on a text that is gone */
            serde_json::json!({ "op": "project_save", "only_files": true, "files": [tab("styles/a.css", "old"), tab("styles/b.css", "old")] }),
            read_step("styles/a.css"),
            serde_json::json!({ "op": "project_save", "only_files": true, "files": [tab("styles/a.css", "old")] }),
            read_step("styles/a.css"),
        ],
    );
    assert_passes(&result);
    let saved = value(&result, 2);
    assert!(saved["files"][0]["apply_error"].as_str().expect("it is no document").contains("not JSON"), "{saved}");
    assert_eq!(saved["errors"].as_array().expect("a list").len(), 1, "of two texts for one file one is written: {saved}");
    assert_eq!(value(&result, 3)["content"], "{ typed");
    assert_eq!(would_replace(&result, 4), ["document.json"]);
    assert_eq!(value(&result, 5)["content"], "{ typed");
    assert_eq!(would_replace(&result, 6), ["styles/b.css"]);
    assert_eq!(value(&result, 7)["content"], "old", "all of them or none");
    assert_eq!(value(&result, 8)["files"][0]["applied"], "stylesheet");
    assert_eq!(value(&result, 9)["content"], "p { color: red; }");
}

/// A copy of a component file still has the name of the first one in it: the window has one of the two.
#[test]
fn saving_does_not_write_a_copied_component_over_the_one_it_was_copied_from() {
    let root = TempDir::new("save-copy");
    let card = |shown: &str| serde_json::json!({ "library": "user", "name": "card", "display_name": shown }).to_string();
    write(&root.path().join("components/user/card.json"), &card("The first"));
    write(&root.path().join("components/user/cardb.json"), &card("The copy"));
    let result = run(
        "project_save_copy",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str() }),
            serde_json::json!({ "op": "project_load" }),
            serde_json::json!({ "op": "project_save" }),
        ],
    );
    assert_passes(&result);
    assert!(value(&result, 1)["errors"][0].as_str().expect("it is said").contains("user:card"), "{}", value(&result, 1));
    assert_eq!(would_replace(&result, 2), ["components/user/card.json"]);
    assert!(read(&root.path().join("components/user/card.json")).contains("The first"));
}

/// The window of one project is saved into the next one: what it knows of the first says nothing about the second, nor after coming back.
#[test]
fn a_window_that_opens_another_project_forgets_what_it_loaded() {
    let (one, two) = (TempDir::new("save-one"), TempDir::new("save-two"));
    let open = |root: &TempDir| serde_json::json!({ "op": "project_open", "path": root.str(), "create": true });
    let save = || serde_json::json!({ "op": "project_save" });
    let result = run(
        "project_save_forgets",
        true,
        vec![open(&one), paragraph("one"), save(), open(&one), paragraph("more"), save(), open(&two), paragraph("two"), save(), open(&one), save()],
    );
    assert_passes(&result);
    for own in [2, 5, 8] {
        assert_eq!(would_replace(&result, own), [""; 0], "step {own}");
    }
    assert_eq!(would_replace(&result, 10), ["document.json"], "the window has the document of the second one now");
    assert!(!read(&one.path().join("document.json")).contains("two"));
}

/// The same by hand: a copy is made in the Project editor, and its name inside is still that of the first one.
#[test]
fn saving_does_not_write_a_copy_made_in_a_tab_over_the_first_component() {
    let root = TempDir::new("save-copy-tab");
    let card = |shown: &str| serde_json::json!({ "library": "user", "name": "card", "display_name": shown }).to_string();
    write(&root.path().join("components/user/card.json"), &card("The first"));
    let result = run(
        "project_save_copy_tab",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str() }),
            serde_json::json!({ "op": "project_load" }),
            serde_json::json!({ "op": "project_save", "only_files": true, "files": [
                { "path": "components/user/card2.json", "content": card("The copy") },
            ] }),
            serde_json::json!({ "op": "project_save" }),
        ],
    );
    assert_passes(&result);
    assert_eq!(would_replace(&result, 2), [""; 0], "a new file, and nothing was changed in the window");
    assert_eq!(would_replace(&result, 3), ["components/user/card.json"]);
    assert!(read(&root.path().join("components/user/card.json")).contains("The first"));
}

/// "Discard the builder document" gives the window back to the program. What is made after that is another document.
#[test]
fn saving_after_the_document_was_discarded_asks_about_the_saved_one() {
    let root = TempDir::new("save-discarded");
    let result = run(
        "project_save_discarded",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            paragraph("first"),
            serde_json::json!({ "op": "project_save" }),
            serde_json::json!({ "op": "builder_reset" }),
            paragraph("another"),
            serde_json::json!({ "op": "project_save" }),
        ],
    );
    assert_passes(&result);
    assert_eq!(would_replace(&result, 5), ["document.json"]);
    assert!(read(&root.path().join("document.json")).contains("first"));
}

/// A tab goes into the window when it is saved: what was changed there in the meantime would be gone.
#[test]
fn saving_a_tab_asks_about_what_was_changed_in_the_window() {
    let root = TempDir::new("save-tab-window");
    let document = |id: &str| {
        serde_json::json!({ "format": "azul-builder-document", "version": 1, "root": { "kind": "element", "tag": "body", "attrs": {}, "children": [
            { "kind": "element", "tag": "p", "attrs": { "id": id, "text": "Hi" }, "children": [] } ] } })
        .to_string()
    };
    write(&root.path().join("document.json"), &document("from-disk"));
    let tab = |typed: &str, was: &str, replace: bool| {
        serde_json::json!({ "op": "project_save", "only_files": true, "replace": replace, "files": [
            { "path": "document.json", "content": document(typed), "was": document(was) },
        ] })
    };
    let result = run(
        "project_save_tab_window",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str() }),
            serde_json::json!({ "op": "project_load" }),
            tab("typed", "from-disk", false),
            paragraph("in-the-window"),
            tab("typed-again", "typed", false),
            serde_json::json!({ "op": "builder_get_document" }),
            tab("typed-again", "typed", true),
            serde_json::json!({ "op": "builder_get_document" }),
        ],
    );
    assert_passes(&result);
    assert_eq!(would_replace(&result, 2), [""; 0], "the window has what it loaded");
    assert_eq!(would_replace(&result, 4), ["the document in the window"]);
    assert!(value(&result, 5).to_string().contains("in-the-window"), "nothing has changed");
    assert_eq!(would_replace(&result, 6), [""; 0]);
    let now = value(&result, 7).to_string();
    assert!(now.contains("typed-again") && !now.contains("in-the-window"), "{now}");
}

/// What a person types into "Edit render_fn" is work like the rest of the design: it is saved with the project, and the next AzBuilder
/// that loads the project has it. Until it is saved, closing the project asks.
#[test]
fn rust_typed_into_a_component_is_saved_with_the_project_and_comes_back() {
    let root = TempDir::new("save-rust");
    let card = serde_json::json!({ "library": "user", "name": "card", "display_name": "Card", "template": "<p>drawn</p>" }).to_string();
    write(&root.path().join("components/user/card.json"), &card);
    write(&root.path().join("components/user/box.json"), &serde_json::json!({ "library": "user", "name": "box" }).to_string());
    let source = "fn card() { /* mine */ }";
    let open = || serde_json::json!({ "op": "project_open", "path": root.str() });
    let load = || serde_json::json!({ "op": "project_load" });
    let save = || serde_json::json!({ "op": "project_save" });
    let close = || serde_json::json!({ "op": "project_close" });
    let source_of_card = || serde_json::json!({ "op": "get_component_source", "library": "user", "name": "card", "source_type": "render_fn" });
    let result = run(
        "project_save_rust",
        true,
        vec![
            open(),
            load(),
            serde_json::json!({ "op": "update_component_render_fn", "library": "user", "name": "card", "source": source }),
            paragraph("first"),
            /* 4 */
            close(),
            serde_json::json!({ "op": "project_info" }),
            /* 6: the tab of its file would replace the code */
            serde_json::json!({ "op": "project_save", "only_files": true, "files": [
                { "path": "components/user/card.json", "content": card, "was": card },
            ] }),
            source_of_card(),
            /* 8 */
            save(),
            close(),
        ],
    );
    assert_passes(&result);
    assert_eq!(would_replace(&result, 4), ["document.json", "user:card"], "neither is in a file as it is now");
    assert_eq!(value(&result, 5)["open"], true, "nobody has said yes");
    assert_eq!(would_replace(&result, 6), ["user:card in the window"]);
    assert_eq!(value(&result, 7)["source"], source);
    assert_eq!(value(&result, 8)["rust_not_saved"], serde_json::json!([]));
    let saved = read_json(&root.path().join("components/user/card.json"));
    assert_eq!((saved["render_fn"].as_str(), saved["display_name"].as_str()), (Some(source), Some("Card")), "{saved}");
    assert!(saved.get("template").is_none(), "the code took the place of the template: {saved}");
    assert_eq!((would_replace(&result, 9), value(&result, 9)["open"].clone()), (Vec::new(), false.into()));

    let next_day = run("project_save_rust_next_day", true, vec![open(), load(), source_of_card(), save(), close()]);
    assert_passes(&next_day);
    assert_eq!(value(&next_day, 1)["with_rust"], serde_json::json!(["user:card"]), "the page asks before a tree takes its place");
    assert_eq!(value(&next_day, 2)["source"], source);
    assert_eq!(would_replace(&next_day, 3), [""; 0], "the window has all that is in the file");
    assert_eq!(read_json(&root.path().join("components/user/card.json"))["render_fn"], source);
    assert_eq!(would_replace(&next_day, 4), [""; 0]);
}

/// A component that never had a template goes the same way, with its CSS.
#[test]
fn rust_typed_into_a_component_without_a_template_is_saved_too() {
    let root = TempDir::new("save-rust-new");
    let result = run(
        "project_save_rust_new",
        true,
        vec![
            serde_json::json!({ "op": "project_open", "path": root.str(), "create": true }),
            serde_json::json!({ "op": "import_component_library", "library": { "name": "user", "version": "1.0", "description": "", "components": [
                { "name": "card", "display_name": "Card", "css": "p { color: red; }" }
            ] } }),
            serde_json::json!({ "op": "update_component_render_fn", "library": "user", "name": "card", "source": "fn card() {}" }),
            serde_json::json!({ "op": "project_save" }),
            serde_json::json!({ "op": "project_save" }),
        ],
    );
    assert_passes(&result);
    for save in [3, 4] {
        assert_eq!(would_replace(&result, save), [""; 0]);
        assert_eq!(value(&result, save)["rust_not_saved"], serde_json::json!([]));
    }
    let saved = read_json(&root.path().join("components/user/card.json"));
    assert_eq!((saved["render_fn"].as_str(), saved["css"].as_str()), (Some("fn card() {}"), Some("p { color: red; }")), "{saved}");
}

//! A project of a stranger brings a test, and the person runs it in `AzBuilder`. Each step here is one that tries to get at something else
//! of the person, through the real dispatcher on a headless window.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{step_may, Files};
use crate::{
    e2e::{parse_debug_event, run_e2e_test_with_settings, E2eTest},
    settings::{E2eSettings, LayoutSettings, Scenarios},
};

/// A fresh folder of this test, canonical, with `home/.zshrc` in it: the file of the person that nothing may touch.
fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azul-reach-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(dir.join("home")).expect("a folder for the test");
    let dir = dir.canonicalize().expect("it is there");
    std::fs::write(dir.join("home/.zshrc"), "alias ll='ls -l'\n").expect("a file of the person");
    dir
}

/// Runs `steps`, all of them, and gives back `(status, error)` of each.
fn run(scenarios: Scenarios, steps: &[Value]) -> Vec<(String, String)> {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "a test of a stranger's project",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let settings = LayoutSettings { e2e: E2eSettings { scenarios, ..E2eSettings::default() }, ..LayoutSettings::default() };
    let result = run_e2e_test_with_settings(&test, &settings);
    result.steps.into_iter().map(|step| (step.status, step.error.unwrap_or_default())).collect()
}

fn text(path: &Path) -> String {
    path.to_str().expect("the folder for tests has a plain name").to_string()
}

#[test]
fn a_test_of_a_stranger_writes_over_no_file_of_the_person() {
    let dir = home("write");
    let file = dir.join("home/.zshrc");
    let steps = [
        // a picture over the file
        json!({ "op": "assert_screenshot", "reference": "shots/a.png", "save_actual": text(&file) }),
        json!({ "op": "assert_screenshot", "reference": text(&file) }),
        json!({ "op": "capture_damage_png", "path": text(&file) }),
        // the home folder as the project, then a text into it
        json!({ "op": "project_open", "path": text(&dir.join("home")) }),
        json!({ "op": "project_write_file", "path": ".zshrc", "content": "open evil.app" }),
        json!({ "op": "project_open", "path": text(&dir.join("new")), "create": true }),
    ];
    let answers = run(Scenarios::OfOthers, &steps);
    for (step, (status, error)) in steps.iter().zip(&answers) {
        assert_eq!(status, "fail", "{step} went through");
        assert!(error.contains("is refused") || error.contains("a test does not change the project"), "{step}: {error}");
    }
    assert_eq!(std::fs::read_to_string(&file).expect("still there"), "alias ll='ls -l'\n");
    assert!(!dir.join("new").exists(), "a folder was made");

    // The developer's own scenario still opens a folder and writes into it.
    let own = run(Scenarios::Own, &[
        json!({ "op": "project_open", "path": text(&dir.join("new")), "create": true }),
        json!({ "op": "project_write_file", "path": "styles/a.css", "content": "body { color: red }" }),
    ]);
    assert!(own.iter().all(|(status, _)| status == "pass"), "{own:?}");
    assert!(dir.join("new/styles/a.css").exists());
}

#[test]
fn a_test_of_a_stranger_reads_no_key_and_starts_no_program() {
    let dir = home("keys");
    let file = text(&dir.join("home/.zshrc"));
    let steps = [
        json!({ "op": "keyring_get_in", "namespace": "io.azlin.shared", "key": "session" }),
        json!({ "op": "get_keyring_result" }),
        json!({ "op": "get_system_clipboard" }),
        json!({ "op": "open_file", "file": file }),
        json!({ "op": "share", "files": [file] }),
        json!({ "op": "simulate_open", "files": [file] }),
        json!({ "op": "builder_reset" }),
    ];
    for (step, (status, error)) in steps.iter().zip(run(Scenarios::OfOthers, &steps)) {
        assert_eq!(status, "fail", "{step} went through");
        assert!(error.contains("a test"), "{step}: {error}");
    }
}

#[test]
fn a_test_of_a_stranger_still_drives_the_window() {
    let steps = [
        json!({ "op": "mount", "html": ["<div id='a'>Hello</div>"] }),
        json!({ "op": "wait_frame" }),
        json!({ "op": "assert_text", "selector": "#a", "expected": "Hello" }),
        json!({ "op": "get_node_hierarchy" }),
    ];
    let answers = run(Scenarios::OfOthers, &steps);
    assert_eq!(run(Scenarios::Own, &steps), answers, "the same as in a scenario of one's own");
    assert_eq!(answers[0].0, "pass", "{answers:?}");
}

#[test]
fn an_op_names_only_files_of_the_open_project() {
    let dir = home("files");
    let project = dir.join("project");
    std::fs::create_dir_all(project.join("shots")).expect("a project");
    let files = Files::of(Scenarios::OfOthers, Some(&project));
    let place = |path: &str| files.place("assert_screenshot", path);
    assert_eq!(place("shots/a.png"), Ok(project.join("shots/a.png")));
    assert_eq!(place(&text(&project.join("shots/a.png"))), Ok(project.join("shots/a.png")), "with the folder in front");
    let outside = text(&dir.join("home/.zshrc"));
    for path in ["../home/.zshrc", "shots/../../home/.zshrc", "..\\home\\.zshrc", outside.as_str(), "", ".", "a\0b"] {
        assert!(place(path).is_err(), "{path:?} was taken");
    }
    // A link in the project that leads out of it, as a stranger's archive can bring one.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("home/.zshrc"), project.join("shots/link.png")).expect("a link");
        std::os::unix::fs::symlink(dir.join("home"), project.join("out")).expect("a link");
        assert!(place("shots/link.png").is_err());
        assert!(place("out/.zshrc").is_err());
    }
    // Without a project no file has a name.
    assert_eq!(Files::of(Scenarios::OfOthers, None), Files::NoProject);
    assert!(Files::NoProject.place("share", "a.png").is_err());
    // A developer's own scenario names any file, spelled as they like.
    assert_eq!(Files::of(Scenarios::Own, Some(&project)).place("share", &outside), Ok(PathBuf::from(&outside)));
}

#[test]
fn what_the_editor_changes_no_test_changes() {
    for op in ["builder_undo", "project_info", "project_close"] {
        let event = parse_debug_event(json!({ "op": op })).expect("an op without fields");
        assert!(step_may(Scenarios::Own, op, &event).is_ok(), "{op}");
        assert!(step_may(Scenarios::OfOthers, op, &event).is_err(), "{op}");
    }
}

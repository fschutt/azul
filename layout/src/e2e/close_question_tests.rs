use std::sync::PoisonError;

use azul_core::dom::NodeType;
use serde_json::{json, Value};

use super::{run_e2e_test_keeping_runner, Runner};
use crate::e2e::{
    close_question::{save, NotSaved},
    project_tests::TempDir,
    E2eTest,
};

/// The window after `steps`.
fn window(name: &str, steps: Vec<Value>) -> Runner {
    let test: E2eTest = serde_json::from_value(json!({
        "name": name,
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("a scenario");
    let (result, runner) = run_e2e_test_keeping_runner(&test, None);
    assert_eq!(result.status, "pass", "{:#?}", result.steps);
    runner
}

/// The person puts a paragraph with this id into the design.
fn draw(id: &str) -> Value {
    json!({ "op": "builder_insert", "parent": 0, "component": "p", "attrs": { "id": id, "text": "x" } })
}

/// The person closes the window with its close button.
fn close() -> [Value; 3] {
    [json!({ "op": "wait_frame" }), json!({ "op": "close" }), json!({ "op": "wait_frame" })]
}

/// The texts the window shows, in English.
fn texts(runner: &Runner) -> Vec<String> {
    let documents = runner.layout_window.layout_results.values();
    documents
        .flat_map(|result| result.styled_dom.node_data.as_ref())
        .filter_map(|node| match node.get_node_type() {
            NodeType::Text(text) => Some(crate::engine_words::in_english(text.as_ref())),
            _ => None,
        })
        .collect()
}

fn says(runner: &Runner, text: &str) -> bool {
    texts(runner).iter().any(|there| there.contains(text))
}

/// The answer "Save", in this window.
fn save_now(runner: &Runner) -> Result<(), NotSaved> {
    let mut design = runner.layout_window.e2e_scratch.lock().unwrap_or_else(PoisonError::into_inner);
    let components = design.closing.components.clone().expect("an op has reached the window");
    let mut components = components.lock().unwrap_or_else(PoisonError::into_inner);
    save(&mut design, &mut components, None, &runner.layout_window.settings.services.platform)
}

/// A person draws, saves nothing, and presses the close button of the window.
#[test]
fn a_design_that_is_in_no_file_is_not_closed_without_a_question() {
    let runner = window("close_unsaved", [draw("mine")].into_iter().chain(close()).collect());
    assert!(!runner.window_state.flags.close_requested, "the window stays open");
    assert!(says(&runner, "Save your design?"), "{:?}", texts(&runner));
    assert!(says(&runner, "Not saved: document.json"), "{:?}", texts(&runner));
    assert_eq!(save_now(&runner), Err(NotSaved::NoFolder), "nothing says that it was saved");
}

/// The design has not changed on the way: the guard is in no file, and a saved design closes at once.
#[test]
fn a_saved_design_closes_without_a_question() {
    let root = TempDir::new("close-saved");
    let steps = [
        json!({ "op": "project_open", "path": root.str(), "create": true }),
        draw("mine"),
        json!({ "op": "project_save" }),
    ];
    let runner = window("close_saved", steps.into_iter().chain(close()).collect());
    assert!(runner.window_state.flags.close_requested, "{:?}", texts(&runner));
    let saved = std::fs::read_to_string(root.path().join("document.json")).expect("the saved design");
    assert!(saved.contains("mine") && !saved.contains("close-guard"), "{saved}");
}

/// "Save" in the question: the design is in the project, and the question is over.
#[test]
fn save_in_the_question_writes_the_design_into_the_project() {
    let root = TempDir::new("close-save");
    let steps = [json!({ "op": "project_open", "path": root.str(), "create": true }), draw("mine")];
    let runner = window("close_save", steps.into_iter().chain(close()).collect());
    assert!(!runner.window_state.flags.close_requested, "the window stays open");
    assert_eq!(save_now(&runner), Ok(()));
    let saved = std::fs::read_to_string(root.path().join("document.json")).expect("the saved design");
    assert!(saved.contains("mine"), "{saved}");
}

/// Somebody else has written the file since: "Save" in the question does not take their work away.
#[test]
fn save_in_the_question_does_not_write_over_the_work_of_somebody_else() {
    let root = TempDir::new("close-changed");
    let steps = [
        json!({ "op": "project_open", "path": root.str(), "create": true }),
        draw("mine"),
        json!({ "op": "project_save" }),
        draw("mine-too"),
    ];
    let runner = window("close_changed", steps.into_iter().chain(close()).collect());
    let document = root.path().join("document.json");
    std::fs::write(&document, r#"{"theirs": true}"#).expect("their file");
    assert_eq!(save_now(&runner), Err(NotSaved::Different(vec!["document.json".to_string()])));
    assert_eq!(std::fs::read_to_string(&document).expect("their file"), r#"{"theirs": true}"#);
}

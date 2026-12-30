use azul_core::xml::{element::element_tag, ComponentMap};

use super::{
    builder::template_component_def,
    names::{check_library, LibraryName},
    project::upsert_component,
    run_e2e_test, E2eTest, E2eTestResult,
};

/// The steps on a window of its own; a step that is refused does not end the run.
fn run(name: &str, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario is a valid test");
    run_e2e_test(&test)
}

/// What the server said to a step: nothing for one that passed.
fn refusal(result: &E2eTestResult, step: usize) -> &str {
    let step = result.steps.iter().find(|s| s.step_index == step).expect("the step ran");
    match step.status.as_str() {
        "pass" => "",
        _ => step.error.as_deref().unwrap_or("refused"),
    }
}

fn create(name: &str) -> serde_json::Value {
    serde_json::json!({ "op": "create_library", "name": name })
}

fn import(library: &str, component: &str) -> serde_json::Value {
    serde_json::json!({ "op": "import_component_library", "library": {
        "name": library, "version": "1.0", "description": "", "components": [ { "name": component, "display_name": "Shown" } ]
    } })
}

/// A library `svg` took every `<svg:rect>` of a document for a component of its own: the drawing was empty.
#[test]
fn a_prefix_of_elements_is_no_library() {
    let map = ComponentMap::default();
    for prefix in ["svg", "html", "xhtml"] {
        assert_eq!(element_tag(&map, &format!("{prefix}:rect")), "rect", "{prefix} is a prefix in documents");
        assert_eq!(LibraryName::of(prefix), LibraryName::ElementPrefix);
        assert_eq!(LibraryName::of(&prefix.to_ascii_uppercase()), LibraryName::ElementPrefix);
        assert!(check_library(&map, prefix).is_err());
    }
    let result = run("svg_is_no_library", vec![create("svg"), import("svg", "rect"), import("html", "p"), create("svg-icons")]);
    for step in 0..=2 {
        assert!(refusal(&result, step).contains("another name"), "step {step}: {:?}", refusal(&result, step));
    }
    assert_eq!(refusal(&result, 3), "");
}

/// What came in by a file stood in the palette and could not be put into the document.
#[test]
fn a_file_brings_no_name_that_a_document_cannot_have() {
    let result = run(
        "names_of_an_import",
        vec![
            import("a:b", "card"),
            import("my lib", "card"),
            import("mine", "a card"),
            create("my lib"),
            import("mine", "card"),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "library": "mine", "component": "card" }),
        ],
    );
    for step in [0, 1, 3] {
        assert!(refusal(&result, step).contains("library name"), "step {step}: {:?}", refusal(&result, step));
    }
    assert!(refusal(&result, 2).contains("component name"), "{:?}", refusal(&result, 2));
    assert_eq!((refusal(&result, 4), refusal(&result, 5)), ("", ""));
}

/// One of the two was not in the project after a save on a Mac: both have the folder `components/user`.
#[test]
fn a_library_that_differs_only_in_capital_letters_is_refused() {
    let result = run("user_and_User", vec![create("user"), create("User"), import("USER", "card"), import("user", "card")]);
    for step in [1, 2] {
        assert!(refusal(&result, step).contains("same folder"), "step {step}: {:?}", refusal(&result, step));
    }
    assert_eq!((refusal(&result, 0), refusal(&result, 3)), ("", ""));
}

/// One of the two was not in the project after a save on a Mac: both were `components/user/card.json`.
#[test]
fn a_component_that_differs_only_in_capital_letters_is_refused() {
    let component = |name: &str| serde_json::json!({ "op": "create_component", "library": "user", "name": name });
    let two = serde_json::json!({ "op": "import_component_library", "library": {
        "name": "bought", "version": "1.0", "description": "",
        "components": [ { "name": "Row", "display_name": "Row" }, { "name": "row", "display_name": "Row" } ]
    } });
    let result = run(
        "card_and_Card",
        vec![
            create("user"),
            component("Card"),
            component("card"),
            import("user", "CARD"),
            serde_json::json!({ "op": "builder_insert", "parent": 0, "component": "div" }),
            serde_json::json!({ "op": "builder_convert_to_component", "node": 1, "library": "user", "name": "card" }),
            two,
            create("other"),
            serde_json::json!({ "op": "create_component", "library": "other", "name": "card" }),
        ],
    );
    for step in [2, 3, 5, 6] {
        assert!(refusal(&result, step).contains("same file"), "step {step}: {:?}", refusal(&result, step));
    }
    for step in [0, 1, 4, 7, 8] {
        assert_eq!(refusal(&result, step), "", "step {step}");
    }
}

/// A project that was made on Linux has both files. The window has the first one and says why the other is missing.
#[test]
fn a_project_with_two_files_that_a_mac_has_as_one_says_so() {
    let mut map = ComponentMap::default();
    let component = |name: &str| template_component_def("user", name, name, "", "", "<i/>", Vec::new());
    assert_eq!(upsert_component(&mut map, "user", component("Card")), Ok(()));
    let refused = upsert_component(&mut map, "user", component("card")).expect_err("one file for two");
    assert!(refused.contains("same file"), "{refused}");
    assert_eq!(upsert_component(&mut map, "user", component("Card")), Ok(()), "the same component again is no second one");
}

//! The prompt of an empty field goes only while THAT field is edited.
//!
//! The engine paints the `placeholder` attribute of a field that is empty and not being
//! edited. "Being edited" was asked of every node above the field up to the root of the
//! document. A dialog's window is focusable (HTML: `tabindex="-1"`), so a click beside its
//! fields focuses the window, and every prompt in it went at once (owner, 24 December 2026:
//! "de-focusing a text field hides every text fields placeholder"). The same held in any
//! focusable box around fields: a form, a row of a list, a panel.
//!
//! Driven through the real dispatcher on a headless window. What is looked at is the list
//! that both renderers paint, so the answer holds for the CPU's and the GPU's.

use azul_core::{
    dom::{AttributeType, Dom, DomId, NodeType, TabIndex},
    styled_dom::StyledDom,
};
use azul_css::system::DarkLightMode;

use super::run_e2e_test_keeping_runner;
use crate::{
    solver3::display_list::EmitPhase,
    widgets::{
        dialog::Dialog,
        text_area::TextArea,
        text_input::TextInput,
    },
};

/// A focusable box as large as the window with three empty fields, the last of several lines.
/// Everything below the fields is the box itself.
fn form() -> Dom {
    let field = |id: &str, prompt: &str| {
        Dom::create_div().with_id(id.into()).with_child(TextInput::create().with_placeholder(prompt.into()).dom())
    };
    let notes = Dom::create_div()
        .with_id("notes".into())
        .with_child(TextArea::create().with_placeholder("Notes".into()).dom());
    Dom::create_div()
        .with_id("form".into())
        .with_tab_index(TabIndex::NoKeyboardFocus)
        .with_css("width: 600px; height: 500px;")
        .with_child(field("name", "Name"))
        .with_child(field("host", "Host"))
        .with_child(notes)
}

/// The prompts that are painted after `steps`, in the order of the list, and whether a node
/// holds the focus.
fn prompts_after(dom: Dom, mode: DarkLightMode, steps: &[serde_json::Value]) -> (Vec<String>, bool) {
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { font-size: 16px; width: 600px; height: 500px; }",
    );
    let mut dom = Dom::create_body().with_child(dom);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mode = match mode {
        DarkLightMode::Dark => "dark",
        DarkLightMode::Light => "light",
    };
    let mut all = vec![frame(), serde_json::json!({ "op": "set_mode", "mode": mode }), frame()];
    all.extend_from_slice(steps);
    all.push(frame());
    let test: super::E2eTest = serde_json::from_value(serde_json::json!({
        "name": "prompts_of_many_fields",
        "setup": { "window_width": 600, "window_height": 500, "dpi": 96 },
        "steps": all
    }))
    .expect("scenario json");
    let (result, runner) = run_e2e_test_keeping_runner(&test, Some(styled_dom));
    assert_eq!(result.status, "pass", "{:#?}", result.steps);

    let page = runner.layout_window.get_layout_result(&DomId::ROOT_ID).expect("the page is laid out");
    let nodes = page.styled_dom.node_data.as_container();
    let mut painted: Vec<String> = Vec::new();
    let mut last = None;
    for (node, tag) in page.display_list.node_mapping.iter().zip(&page.display_list.layout_node_mapping) {
        let (Some(node), Some((_, EmitPhase::Prompt))) = (*node, *tag) else {
            continue;
        };
        // (A prompt of several faces is several runs of one node.)
        if last == Some(node) {
            continue;
        }
        last = Some(node);
        painted.push(nodes[node].get_placeholder().expect("a prompt is painted from its attribute").to_string());
    }
    let focused = runner.layout_window.focus_manager.get_focused_node().is_some();
    (painted, focused)
}

/// A press on the field in the box `id`.
fn click(id: &str) -> serde_json::Value {
    let field = if id == "notes" { "__azul-native-text-area-container" } else { "__azul-native-text-input-container" };
    serde_json::json!({ "op": "click", "selector": format!("#{id} .{field}") })
}

/// A press on the box below the fields.
fn click_beside() -> serde_json::Value {
    serde_json::json!({ "op": "click", "x": 300.0, "y": 480.0 })
}

fn frame() -> serde_json::Value {
    serde_json::json!({ "op": "wait_frame" })
}

const MODES: [DarkLightMode; 2] = [DarkLightMode::Light, DarkLightMode::Dark];

#[test]
fn a_field_that_loses_the_focus_to_the_box_around_it_leaves_all_prompts_there() {
    for mode in MODES {
        let (at_rest, focused) = prompts_after(form(), mode, &[]);
        assert_eq!(at_rest, ["Name", "Host", "Notes"], "premise: every empty field shows its prompt");
        assert!(!focused, "premise: nothing is focused yet");

        let (while_edited, _) = prompts_after(form(), mode, &[click("name")]);
        assert_eq!(while_edited, ["Host", "Notes"], "the field that is edited hides its own prompt, no other");

        let (after, focused) = prompts_after(form(), mode, &[click("name"), frame(), click_beside()]);
        assert!(focused, "premise: the press beside the fields focuses the box around them");
        assert_eq!(after, ["Name", "Host", "Notes"], "the box is focused, no field is: every prompt shows");
    }
}

#[test]
fn a_field_of_several_lines_hides_only_its_own_prompt() {
    let (while_edited, _) = prompts_after(form(), DarkLightMode::Light, &[click("notes")]);
    assert_eq!(while_edited, ["Name", "Host"]);
    let (after, _) = prompts_after(form(), DarkLightMode::Light, &[click("notes"), frame(), click_beside()]);
    assert_eq!(after, ["Name", "Host", "Notes"]);
}

#[test]
fn a_field_that_was_filled_and_emptied_shows_its_prompt_again() {
    let typed = [click("host"), frame(), serde_json::json!({ "op": "text_input", "text": "x" }), frame()];
    let mut filled = typed.to_vec();
    filled.push(click_beside());
    let (with_a_value, _) = prompts_after(form(), DarkLightMode::Light, &filled);
    assert_eq!(with_a_value, ["Name", "Notes"], "a value hides its own prompt, no other");

    let mut emptied = typed.to_vec();
    emptied.push(serde_json::json!({ "op": "key_down", "key": "Backspace" }));
    emptied.push(frame());
    emptied.push(click_beside());
    let (after, _) = prompts_after(form(), DarkLightMode::Light, &emptied);
    assert_eq!(after, ["Name", "Host", "Notes"], "the value is gone: the prompt is back");
}

#[test]
fn the_focus_on_an_editor_hides_the_prompt_of_the_line_in_it() {
    // An editor with a line that is an editable node of its own: the focus is on the outer
    // one, two nodes above the prompt, and the line is being edited.
    let line = Dom::create_div()
        .with_contenteditable(true)
        .with_attribute(AttributeType::Placeholder("Write".into()))
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(""));
    let editor = Dom::create_div()
        .with_id("editor".into())
        .with_contenteditable(true)
        .with_tab_index(TabIndex::Auto)
        .with_css("width: 600px; height: 200px; padding: 20px;")
        .with_child(Dom::create_div().with_child(line));
    let (at_rest, _) = prompts_after(editor.clone(), DarkLightMode::Light, &[]);
    assert_eq!(at_rest, ["Write"], "premise: the empty line shows its prompt");
    let press = serde_json::json!({ "op": "click", "x": 300.0, "y": 180.0 });
    let (while_edited, focused) = prompts_after(editor, DarkLightMode::Light, &[press]);
    assert!(focused, "premise: the press focuses the editor");
    assert_eq!(while_edited, Vec::<String>::new());
}

/// What makes the dialogs the place where it was seen: their window takes the focus of a
/// press beside its controls.
#[test]
fn the_window_of_a_dialog_is_a_focusable_box_around_its_fields() {
    fn window_of(dom: &Dom) -> Option<&Dom> {
        if matches!(dom.root.get_node_type(), NodeType::TransientWindow(_)) {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(window_of)
    }
    let dialog = Dialog::create(form()).with_modal(true).with_open(true).dom();
    let window = window_of(&dialog).expect("a dialog has a window");
    assert!(window.root.is_focusable());
}

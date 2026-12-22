//! Waves under words, through the real dispatcher on a headless window: they are painted under the marked letters and nowhere else, they change
//! neither the caret nor the text, they survive a rebuild, and a point of the window names the word under it.

use azul_core::{
    callbacks::Update,
    dom::Dom,
    events::{EventFilter, HoverEventFilter},
    refany::RefAny,
    styled_dom::StyledDom,
};
use serde_json::{json, Value};

use super::{runner::run_e2e_test_with_dom, E2eTest, E2eTestResult};
use crate::{
    callbacks::CallbackInfo,
    widgets::{
        rich_text::doc::{RichBlock, RichBlockKind, RichFormats, RichRun, RichTextDoc},
        rich_text_editor::{RichTextEditor, RichTextEditorState, RichTextSpan, RichTextSpanVec},
    },
};

/// "Hallo Welt" with a bold middle, then a list item (its marker is text of the layout and none of the document), then a second paragraph.
fn state() -> RichTextEditorState {
    let bold = RichFormats { bold: true, ..RichFormats::create() };
    let mut state = RichTextEditorState::create(RichTextDoc::from_blocks(vec![
        RichBlock::new(RichBlockKind::Paragraph, vec![RichRun::plain("Hal"), RichRun { formats: bold, ..RichRun::plain("lo We") }, RichRun::plain("lt")]),
        RichBlock::text(RichBlockKind::Bullet(0), "eins zwei"),
        RichBlock::paragraph("drei"),
    ]));
    state.host_id = "editor".into();
    state
}

/// The marks of a press on `#mark`: a word across two formats, the second word of the list item, one block that is not there.
extern "C" fn mark(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(state) = data.downcast_ref::<RichTextEditorState>() else { return Update::DoNothing };
    let span = |block, start, end| RichTextSpan { block, start, end };
    state.set_marks(info, RichTextSpanVec::from_vec(vec![span(0, 0, 5), span(1, 5, 9), span(7, 0, 2)]));
    Update::DoNothing
}

extern "C" fn clear(mut data: RefAny, info: CallbackInfo) -> Update {
    if let Some(state) = data.downcast_ref::<RichTextEditorState>() {
        state.set_marks(info, RichTextSpanVec::from_vec(Vec::new()));
    }
    Update::DoNothing
}

fn page() -> StyledDom {
    let data = RefAny::new(state());
    let button = |id: &str, f: usize| {
        Dom::create_div()
            .with_id(id.into())
            .with_css("width: 60px; height: 20px; background: #cccccc;")
            .with_callback(EventFilter::Hover(HoverEventFilter::LeftMouseUp), data.clone(), f)
    };
    let mut dom = Dom::create_body()
        .with_child(RichTextEditor::create(state()).content_dom())
        .with_child(button("mark", mark as usize))
        .with_child(button("clear", clear as usize));
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 300px; font-family: 'Azul Mock Mono'; font-size: 16px; }",
    );
    StyledDom::create(&mut dom, css)
}

fn run(steps: &[Value]) -> E2eTestResult {
    let mut all = vec![json!({ "op": "wait_frame" })];
    all.extend(steps.iter().cloned());
    let test: E2eTest = serde_json::from_value(json!({
        "name": "text_marks",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_e2e_test_with_dom(&test, Some(page()));
    let failed: Vec<String> =
        result.steps.iter().filter(|s| s.status != "pass").map(|s| format!("{} `{}`: {:?}", s.step_index, s.op, s.error)).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    result
}

/// The answer of step `index` of the ones given to [`run`].
fn answer(result: &E2eTestResult, index: usize) -> Value {
    result.steps[index + 1].response.clone().map_or(Value::Null, |r| serde_json::to_value(r).expect("an answer is JSON"))
}

/// Every `total_items` in an answer.
fn items(v: &Value) -> u64 {
    match v {
        Value::Object(map) => map.get("total_items").and_then(Value::as_u64).unwrap_or_else(|| map.values().map(items).max().unwrap_or(0)),
        Value::Array(list) => list.iter().map(items).max().unwrap_or(0),
        _ => 0,
    }
}

fn spans(v: &Value) -> Vec<(u64, u64)> {
    match v {
        Value::Object(map) => match (map.get("start_byte").and_then(Value::as_u64), map.get("end_byte").and_then(Value::as_u64)) {
            (Some(a), Some(b)) => vec![(a, b)],
            _ => map.values().flat_map(spans).collect(),
        },
        Value::Array(list) => list.iter().flat_map(spans).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn a_wave_is_painted_for_each_mark_and_goes_again() {
    let list = json!({ "op": "get_display_list" });
    let press = |id: &str| json!({ "op": "click", "selector": id });
    let frame = json!({ "op": "wait_frame" });
    let marks = json!({ "op": "get_text_marks", "host": "#editor" });
    let r = run(&[list.clone(), press("#mark"), frame.clone(), list.clone(), marks.clone(), press("#mark"), frame.clone(), list.clone(), press("#clear"), frame, list, marks]);
    let (before, with, again, after) = (items(&answer(&r, 0)), items(&answer(&r, 3)), items(&answer(&r, 7)), items(&answer(&r, 10)));
    assert!(before > 0);
    assert_eq!(with, before + 2, "one wave for the word of two formats, one in the list item");
    assert_eq!((again, after), (with, before));
    assert_eq!(spans(&answer(&r, 4)), [(0, 5), (5, 9)]);
    assert_eq!(spans(&answer(&r, 11)), []);
}

#[test]
fn marks_leave_the_caret_and_the_text_alone() {
    let caret = json!({ "op": "get_document_caret" });
    let r = run(&[
        json!({ "op": "click", "selector": "#editor" }),
        json!({ "op": "wait_frame" }),
        caret.clone(),
        json!({ "op": "set_text_marks", "host": "#editor", "spans": [{ "node": "#editor > p:nth-child(1)", "start_byte": 6, "end_byte": 10 }] }),
        json!({ "op": "wait_frame" }),
        caret,
        json!({ "op": "text_input", "text": "x" }),
        json!({ "op": "wait_frame" }),
        json!({ "op": "get_text_marks", "host": "#editor" }),
    ]);
    assert_eq!(answer(&r, 2), answer(&r, 5));
    assert_eq!(spans(&answer(&r, 8)), [(6, 10)]);
}

#[test]
fn a_point_names_the_place_in_the_text_and_moves_nothing() {
    // the mock font is 0.6 em wide; the host has a padding of 14 px and text of 14 px
    let at = |x: f64, y: f64| json!({ "op": "get_document_position_at", "position": { "x": x, "y": y } });
    let r = run(&[at(14.0 + 8.4 * 4.2, 20.0), at(390.0, 290.0), json!({ "op": "get_document_caret" })]);
    let byte = |v: &Value| -> Option<u64> {
        fn find(v: &Value) -> Option<u64> {
            match v {
                Value::Object(m) => m.get("text_byte").and_then(Value::as_u64).or_else(|| m.values().find_map(find)),
                _ => None,
            }
        }
        find(v)
    };
    assert_eq!(byte(&answer(&r, 0)), Some(4), "{}", answer(&r, 0));
    assert_eq!(byte(&answer(&r, 2)), None, "the caret moved");
}

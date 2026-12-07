//! A terminal view measures the advance of its face in a scratch layout of a probe text. Where that
//! layout runs before the face is loaded (the first render of a view whose family no earlier pass
//! loaded, and a layout window with no fonts at all), it answers about one pixel for the whole
//! probe text. Taken as the advance, a fortieth of a pixel a column, it put every run of a row on
//! the first column: the picture of the widgets page showed a prompt, a command and its output
//! on top of each other. The view now keeps its guess (0.6 em a column) until a measure is a face's.

use azul_core::{dom::Dom, geom::LogicalSize, resources::RendererResources, styled_dom::StyledDom};
use rust_fontconfig::FcFontCache;

use crate::{
    callbacks::ExternalSystemCallbacks,
    widgets::terminal_view::{fixtures, TERMINAL_FONT_SIZE},
    window::LayoutWindow,
    window_state::FullWindowState,
};

/// The x of the box of each text of the terminal sample, in the order the DOM holds them: the
/// first row has two runs, "~ " (two columns) and "$ ls".
fn lay_out_sample() -> Vec<(String, f32)> {
    let dom = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_div()
            .with_css("position: relative; width: 500px; height: 200px;")
            .with_child(fixtures::sample().dom()),
    );
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(640.0, 480.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    let mut texts = Vec::new();
    for lr in lw.layout_results.values() {
        for (node, indexes) in &lr.layout_tree.dom_to_layout {
            let data = &lr.styled_dom.node_data.as_container()[node];
            if let azul_core::dom::NodeType::Text(t) = data.get_node_type() {
                let at = indexes
                    .first()
                    .and_then(|i| lr.calculated_positions.get(i.index()))
                    .expect("the text is placed");
                texts.push((t.as_ref().as_str().to_string(), at.x));
            }
        }
    }
    texts
}

#[test]
fn the_runs_of_a_row_stand_on_their_columns_when_no_face_could_be_measured() {
    let texts = lay_out_sample();
    let x_of = |text: &str| {
        texts
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("no text {text:?} in {texts:?}"))
            .1
    };
    // "$ ls" is the third column: two cells of 0.6 em from the first.
    let column = TERMINAL_FONT_SIZE * 0.6;
    assert!((x_of("~ ") - 0.0).abs() < 0.5, "{texts:?}");
    assert!((x_of("$ ls") - 2.0 * column).abs() < 0.5, "{texts:?}");
}

//! The `user-select` an app chooses for its windows (`AppConfig::user_select`), and the colour of a selection in a
//! window with and without the keyboard.

use std::sync::Arc;

use azul_core::{
    dom::{Dom, NodeId},
    resources::AppConfig,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    props::{basic::ColorU, property::CssPropertyType, style::text::StyleUserSelect},
    system::defaults,
};
use rust_fontconfig::FcFontCache;

use crate::{solver3::getters, window::LayoutWindow};

fn window() -> LayoutWindow {
    LayoutWindow::new(FcFontCache::default()).expect("a window")
}

fn frame_window() -> LayoutWindow {
    let mut window = window();
    window.set_app_user_select(&AppConfig::create().with_user_select(StyleUserSelect::None));
    window
}

fn can(dom: &StyledDom, node: usize) -> bool {
    getters::is_text_selectable(dom, NodeId::new(node), &StyledNodeState::default())
}

/// `body > p > "Save"`, `p.text > "a letter"`, an editable box with `"typed"`.
fn page() -> Dom {
    Dom::create_body()
        .with_child(Dom::create_p_with_text("Save"))
        .with_child(Dom::create_p_with_text("a letter").with_css("user-select: text;"))
        .with_child(Dom::create_div().with_contenteditable(true).with_child(Dom::create_p_with_text("typed")))
}

/// Without the choice everything can be selected, as in a browser; with it only what says so and what one types.
#[test]
fn the_choice_of_the_app_reaches_the_document_of_every_window() {
    let browser = window().style_user_dom(page());
    assert!((0..browser.node_data.len()).all(|node| can(&browser, node)), "the default is a browser's");

    let app = frame_window().style_user_dom(page());
    assert!(!can(&app, 0) && !can(&app, 1) && !can(&app, 2), "the interface");
    assert!(can(&app, 3) && can(&app, 4), "content that says so");
    assert!(can(&app, 5) && can(&app, 6) && can(&app, 7), "what a person types");
}

/// The document's own word on its root beats the choice of the app.
#[test]
fn a_document_that_says_text_is_text() {
    let page = Dom::create_body().with_css("user-select: text;").with_child(Dom::create_p_with_text("letter"));
    let dom = frame_window().style_user_dom(page);
    assert!((0..dom.node_data.len()).all(|node| can(&dom, node)));
}

/// The choice is one inherited value and nothing else: every other property of every node is what it was.
#[test]
fn the_choice_changes_no_other_property() {
    let styled = || Dom::create_body().with_css("font-size: 1.5em; font-weight: bolder;").with_child(page());
    let (plain, chosen) = (window().style_user_dom(styled()), frame_window().style_user_dom(styled()));
    let state = StyledNodeState::default();
    let value = |dom: &StyledDom, node: usize, ty: CssPropertyType| {
        let id = NodeId::new(node);
        let data = &dom.node_data.as_container()[id];
        dom.css_property_cache.ptr.get_property(data, &id, &state, &ty).cloned()
    };
    for node in 0..plain.node_data.len() {
        for ty in CssPropertyType::ALL.iter().filter(|ty| **ty != CssPropertyType::UserSelect) {
            assert_eq!(value(&plain, node, *ty), value(&chosen, node, *ty), "node {node}, {ty:?}");
        }
        let id = NodeId::new(node);
        assert_eq!(
            getters::get_element_font_size(&plain, id, &state),
            getters::get_element_font_size(&chosen, id, &state),
            "node {node}"
        );
    }
}

/// A selection in a window without the keyboard has the system's other colour, and neither is the colour of a row.
#[test]
fn a_selection_follows_the_keyboard_of_its_window() {
    let style = Arc::new(defaults::macos_modern_light());
    let mut window = window();
    window.system_style = Some(Arc::clone(&style));
    let paint = |window: &LayoutWindow| {
        let dom = window.style_user_dom(Dom::create_body().with_child(Dom::create_p_with_text("words")));
        getters::get_selection_style(&dom, Some(NodeId::new(1)), Some(&style))
    };
    window.current_window_state.window_focused = true;
    window.current_window_state.flags.has_focus = true;
    assert_eq!(paint(&window).bg_color, ColorU::new_rgb(0xB3, 0xD7, 0xFF));
    window.current_window_state.window_focused = false;
    assert_eq!(paint(&window).bg_color, ColorU::new_rgb(0xDC, 0xDC, 0xDC));
}

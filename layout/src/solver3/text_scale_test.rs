//! The system's text size in the layout: what `SystemStyle::preferences.text_scale` does to the
//! sizes of text, and what it must not do (scale an inherited size twice, scale a box that is
//! sized in px, change a window that has no preference).
//!
//! Neither phone applied the setting at all: the largest iOS size and the largest Android font
//! scale gave the same picture as the default (QA runs 46094960851, 46089359452: 0.046 % and 0 %
//! of the pixels differed).

// a test builds the preferences one option at a time, as a user's settings screen does
#![allow(clippy::field_reassign_with_default)]

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::{
    accessibility::{AccessibilityPreferences, MAX_TEXT_SCALE},
    dynamic_selector::DynamicSelectorContext,
};

use super::*;
use crate::text3::cache::{LineHeight, Spacing};

/// The window the text is laid out in.
fn viewport() -> PhysicalSize {
    PhysicalSize::new(800.0, 600.0)
}

/// `<body>` with one `<div>` child, cascaded against `css`, in a window whose user chose
/// `scale` (`None`: a document no window adopted, `Some(1.0)`: a window without a preference).
fn document(css: &str, scale: Option<f32>) -> StyledDom {
    let mut dom = Dom::create_body().with_children(vec![Dom::create_div()].into());
    let mut styled = StyledDom::create(&mut dom, azul_css::parser2::new_from_str(css).0);
    if let Some(scale) = scale {
        styled.set_dynamic_selector_context(context_with_text_scale(scale));
    }
    styled
}

fn context_with_text_scale(scale: f32) -> DynamicSelectorContext {
    let mut preferences = AccessibilityPreferences::default();
    preferences.set_text_scale(scale);
    DynamicSelectorContext {
        preferences,
        ..DynamicSelectorContext::default()
    }
}

fn font_size(styled: &StyledDom, id: usize) -> f32 {
    let id = NodeId::new(id);
    get_element_font_size(styled, id, &styled.get_styled_node_state(&id))
}

/// A window the user gave no text size preference lays out as it always did.
#[test]
fn no_preference_changes_nothing() {
    let css = "body { font-size: 20px; } div { font-size: 1.5em; }";
    for scale in [None, Some(1.0)] {
        let styled = document(css, scale);
        assert_eq!(font_size(&styled, 0), 20.0, "{scale:?}");
        assert_eq!(font_size(&styled, 1), 30.0, "{scale:?}");
        assert!(!document_has_text_scale(&styled), "{scale:?}");
        assert_eq!(get_text_scale(&styled), 1.0, "{scale:?}");
    }
    // unset font sizes are the default one
    let styled = document("", Some(1.0));
    assert_eq!(font_size(&styled, 0), DEFAULT_FONT_SIZE);
}

/// The size the page wrote in px is multiplied, and the size that is inherited is the scaled
/// parent's: the child must not be scaled a second time.
#[test]
fn an_absolute_size_is_scaled_once_and_an_inherited_one_follows_its_parent() {
    let styled = document("body { font-size: 20px; }", Some(2.0));
    assert!(document_has_text_scale(&styled));
    assert_eq!(font_size(&styled, 0), 40.0, "20px at a scale of 2");
    assert_eq!(font_size(&styled, 1), 40.0, "inherited: the parent's scaled size, not 80");
    let child = NodeId::new(1);
    let state = styled.get_styled_node_state(&child);
    assert_eq!(get_parent_font_size(&styled, child, &state), 40.0);
    assert_eq!(get_root_font_size(&styled, &state), 40.0);
}

#[test]
fn em_and_rem_lengths_follow_the_scaled_font_sizes() {
    let styled = document(
        "body { font-size: 20px; } div { font-size: 1.5em; }",
        Some(2.0),
    );
    assert_eq!(font_size(&styled, 1), 60.0, "1.5em of the scaled 40px parent");

    let styled = document("body { font-size: 20px; } div { font-size: 2rem; }", Some(2.0));
    assert_eq!(font_size(&styled, 1), 80.0, "2rem of the scaled 40px root");

    // the em the layout resolves a length in (`padding-left: 1em`) is the scaled size
    let styled = document("body { font-size: 20px; } div { padding-left: 1em; }", Some(1.5));
    assert_eq!(font_size(&styled, 1), 30.0, "the em of the child: 20px at a scale of 1.5");
}

/// A `VirtualView`'s content is laid out under the same window preference as its host and multiplies the sizes it
/// resolves by the user's text scale: what the host hands it is the size its cascade has, never the scaled one (a
/// table's rows at a text scale of 2 held 52 px text in rows made for 26 px).
#[test]
fn a_hosted_view_takes_its_hosts_text_size_once() {
    let host = document("body { font-size: 20px; }", Some(2.0));
    assert_eq!(font_size(&host, 0), 40.0, "the host's own text at a scale of 2");
    let inherited = crate::window::LayoutWindow::inherited_values_of_host(&host, NodeId::new(0));
    // the hosted DOM sits in the same window: the same preference
    let hosted = StyledDom::create_from_dom_inheriting(
        Dom::create_p_with_text("hosted"),
        Some(context_with_text_scale(2.0)),
        &[],
        inherited,
    );
    assert_eq!(font_size(&hosted, 0), 40.0, "the hosted root is as large as its host's text, not twice that");
    assert_eq!(font_size(&hosted, 1), 40.0, "and so is its text");

    // no preference: nothing changes
    let plain = document("body { font-size: 20px; }", Some(1.0));
    let inherited = crate::window::LayoutWindow::inherited_values_of_host(&plain, NodeId::new(0));
    let hosted = StyledDom::create_from_dom_inheriting(
        Dom::create_p_with_text("hosted"),
        Some(context_with_text_scale(1.0)),
        &[],
        inherited,
    );
    assert_eq!(font_size(&hosted, 1), 20.0, "no text scale: the host's size");
}

/// The px grids (a code view, a terminal) pin the text scale on their host (`--azul-text-scale-max: 1`) and on the root of the DOM they host: the app
/// gives them the font size it wants, in px, and the grid's rows and columns are laid out for exactly that. What the host hands its hosted DOM is the size
/// its cascade has, and under a cap of 1 that size carries no scale, so nothing may be taken out of it (a seed divided by the WINDOW's scale instead of the
/// host's own would hand over half of it at a scale of 2); the hosted root, which pins the scale as well, draws its text at that size at every window scale.
#[test]
fn a_hosted_view_of_a_pinned_host_keeps_the_size_its_host_was_given() {
    let pin = azul_css::parser2::new_from_str("p { --azul-text-scale-max: 1; }").0;
    for scale in [1.0_f32, 1.3, 2.0, 3.1] {
        // the host: 26px under a cap of 1, in a window whose user chose `scale`
        let host = document("body { font-size: 26px; --azul-text-scale-max: 1; }", Some(scale));
        assert_eq!(font_size(&host, 0), 26.0, "the pinned host at a window scale of {scale}: no growth");
        let inherited = crate::window::LayoutWindow::inherited_values_of_host(&host, NodeId::new(0));
        let hosted = StyledDom::create_from_dom_inheriting(
            Dom::create_p_with_text("hosted"),
            Some(context_with_text_scale(scale)),
            std::slice::from_ref(&pin),
            inherited,
        );
        assert_eq!(font_size(&hosted, 0), 26.0, "the hosted root that pins the scale too, at a window scale of {scale}: the size its host was given");
        assert_eq!(font_size(&hosted, 1), 26.0, "and so is its text, at a window scale of {scale}");
    }
}

/// The content of `host`'s `VirtualView` at `node` as the window styles it: the host's values and its cap of the text size handed over.
fn hosted_in(host: &StyledDom, node: usize, mut content: Dom, scale: f32) -> StyledDom {
    use crate::window::LayoutWindow;

    let node = NodeId::new(node);
    LayoutWindow::carry_text_scale_cap(&mut content, LayoutWindow::text_scale_cap_of_host(host, node));
    StyledDom::create_from_dom_inheriting(
        content,
        Some(context_with_text_scale(scale)),
        &[],
        LayoutWindow::inherited_values_of_host(host, node),
    )
}

/// The cap a host is under crosses the border of its `VirtualView`: the content is a document of its own that sees no ancestor, so the window
/// hands it the cap with the host's values. A rail capped at 2 in a window at 3.0 holds the content's text at 2, the sizes it declares as well
/// as the one it inherits (the seed of E4 took the host's scale off, which was right for the font size it inherits and left the content's own
/// px sizes at the window's 3.0: 60 px for 20 px).
#[test]
fn a_hosted_view_is_under_its_hosts_cap_of_the_text_scale() {
    use crate::window::LayoutWindow;

    let host = two_boxes("div { font-size: 20px; } #rail { --azul-text-scale-max: 2; }", 3.0);
    assert_eq!(font_size(&host, 1), 40.0, "the rail's own text: 20px at a cap of 2");
    assert_eq!(LayoutWindow::text_scale_cap_of_host(&host, NodeId::new(1)), Some(2.0));
    assert_eq!(LayoutWindow::text_scale_cap_of_host(&host, NodeId::new(2)), None, "the page beside the rail is under none");

    let hosted = hosted_in(&host, 1, Dom::create_p_with_text("hosted"), 3.0);
    assert_eq!(font_size(&hosted, 0), 40.0, "the inherited size: the host's, once");
    assert_eq!(font_size(&hosted, 1), 40.0, "and its text");
    let hosted = hosted_in(&host, 1, Dom::create_div().with_css("font-size: 10px;"), 3.0);
    assert_eq!(font_size(&hosted, 0), 20.0, "a size the content declares: 10px at a cap of 2");

    // the page is under no cap: the window's 3.0 for the host and for the content
    let hosted = hosted_in(&host, 2, Dom::create_div().with_css("font-size: 10px;"), 3.0);
    assert_eq!(font_size(&hosted, 0), 30.0, "no cap: 10px at the window's 3.0");

    // a cap the content declares itself beats the one it inherits
    let hosted = hosted_in(&host, 1, Dom::create_div().with_css("font-size: 10px; --azul-text-scale-max: 1;"), 3.0);
    assert_eq!(font_size(&hosted, 0), 10.0, "the content's own cap of 1");
}

#[test]
fn the_default_size_scales_with_the_setting() {
    for (scale, expected) in [(0.85_f32, 13.6_f32), (1.3, 20.8), (2.0, 32.0)] {
        let styled = document("", Some(scale));
        let got = font_size(&styled, 0);
        assert!((got - expected).abs() < 0.01, "16px at {scale} is {expected}: got {got}");
    }
}

#[test]
fn a_scale_beyond_the_range_is_capped_and_never_crashes() {
    let styled = document("body { font-size: 10px; }", Some(1e9));
    assert_eq!(font_size(&styled, 0), 10.0 * MAX_TEXT_SCALE);
    let mut preferences = AccessibilityPreferences::default();
    preferences.text_scale = azul_css::OptionF32::Some(f32::NAN);
    let mut styled = document("body { font-size: 10px; }", None);
    styled.set_dynamic_selector_context(DynamicSelectorContext {
        preferences,
        ..DynamicSelectorContext::default()
    });
    assert_eq!(font_size(&styled, 0), 10.0, "a scale that is not a number is no scale");
}

/// The style the text shaper reads (`font_size_px`) goes through the same resolution as the
/// layout's em lengths: one size, in both.
#[test]
fn the_style_of_a_text_run_carries_the_scaled_size() {
    let styled = document("body { font-size: 20px; } div { font-size: 1.5em; }", Some(2.0));
    for (id, expected) in [(0_usize, 40.0_f32), (1, 60.0)] {
        let node = NodeId::new(id);
        let style = get_style_properties(&styled, node, None, viewport());
        assert_eq!(style.font_size_px, expected, "node {id}");
        assert_eq!(style.font_size_px, font_size(&styled, id), "node {id}: one resolution");
    }
    // and unscaled, the fast path answers as before
    let plain = document("body { font-size: 20px; } div { font-size: 1.5em; }", None);
    assert_eq!(get_style_properties(&plain, NodeId::new(1), None, viewport()).font_size_px, 30.0);
}

/// A line height in px, and the spacings of a run of text, are lengths of TEXT: they grow with
/// it, or two scaled lines would lie on top of each other.
#[test]
fn absolute_line_heights_and_spacings_scale_with_the_text() {
    let css = "div { line-height: 24px; letter-spacing: 1px; word-spacing: 3px; }";
    let styled = document(css, Some(2.0));
    let child = NodeId::new(1);
    let state = styled.get_styled_node_state(&child);
    let font = get_element_font_size(&styled, child, &state);
    match get_used_line_height(&styled, child, &state, font, viewport()) {
        LineHeight::Px(px) => assert!((px - 48.0).abs() < 1e-3, "24px at a scale of 2: {px}"),
        LineHeight::Normal => panic!("a declared line height is not `normal`"),
    }
    let style = get_style_properties(&styled, child, None, viewport());
    assert_eq!(style.letter_spacing, Spacing::PxF(2.0));
    assert_eq!(style.word_spacing, Spacing::PxF(6.0));

    // a number is times the (scaled) font size, `normal` stays `normal`
    let styled = document("div { line-height: 1.5; }", Some(2.0));
    let font = get_element_font_size(&styled, child, &state);
    match get_used_line_height(&styled, child, &state, font, viewport()) {
        LineHeight::Px(px) => assert!((px - 48.0).abs() < 1e-3, "1.5 of 32px: {px}"),
        LineHeight::Normal => panic!("a declared line height is not `normal`"),
    }
    let styled = document("", Some(2.0));
    assert!(matches!(
        get_used_line_height(&styled, child, &state, 32.0, viewport()),
        LineHeight::Normal
    ));
}

/// The system can change the setting while the window is open: the same document, the next
/// context, the next size (nothing the first one memoised answers for the second).
#[test]
fn a_changed_setting_changes_the_next_answer() {
    let mut styled = document("body { font-size: 20px; }", Some(1.0));
    assert_eq!(font_size(&styled, 0), 20.0);
    styled.set_dynamic_selector_context(context_with_text_scale(2.0));
    assert_eq!(font_size(&styled, 0), 40.0);
    styled.set_dynamic_selector_context(context_with_text_scale(1.3));
    assert!((font_size(&styled, 0) - 26.0).abs() < 1e-3);
    styled.set_dynamic_selector_context(context_with_text_scale(1.0));
    assert_eq!(font_size(&styled, 0), 20.0, "back to the default size");
}

/// The style cache of a layout pass keys on the cascade epoch, which a changed context moves: the
/// style of a node built at one text size is not served at another.
#[test]
fn the_style_cache_does_not_serve_a_style_of_another_text_size() {
    let mut styled = document("body { font-size: 20px; } div { font-size: 1.5em; }", Some(1.0));
    let mut cache = StyleCache::default();
    let child = NodeId::new(1);
    let at = |styled: &StyledDom, cache: &mut StyleCache| {
        get_style_properties_cached(cache, styled, child, None, viewport()).font_size_px
    };
    assert_eq!(at(&styled, &mut cache), 30.0);
    styled.set_dynamic_selector_context(context_with_text_scale(2.0));
    assert_eq!(at(&styled, &mut cache), 60.0, "the 1.0 style must not answer for the 2.0 window");
    styled.set_dynamic_selector_context(context_with_text_scale(1.0));
    assert_eq!(at(&styled, &mut cache), 30.0);
}

// ---- "Bold text" ------------------------------------------------------------------------------------------------

use azul_css::accessibility::{SettingState, BOLD_TEXT_WEIGHT_STEP};

fn request_weight(styled: &StyledDom, id: usize) -> f32 {
    let id = NodeId::new(id);
    font_request_of_node(styled, id, &styled.get_styled_node_state(&id)).weight.to_f32()
}

fn with_bold_text(css: &str, bold: SettingState, adjustment: Option<i16>) -> StyledDom {
    let mut styled = document(css, None);
    let mut preferences = AccessibilityPreferences::default();
    preferences.bold_text = bold;
    if let Some(step) = adjustment {
        preferences.bold_weight_adjustment = azul_css::OptionI16::Some(step);
    }
    styled.set_dynamic_selector_context(DynamicSelectorContext {
        preferences,
        ..DynamicSelectorContext::default()
    });
    styled
}

/// "Bold text" makes every weight heavier by the platform's step, and nothing else.
#[test]
fn bold_text_adds_its_step_to_every_weight() {
    let css = "body { font-weight: 400; } div { font-weight: 700; }";
    let plain = with_bold_text(css, SettingState::Off, None);
    assert_eq!(request_weight(&plain, 0), 400.0);
    assert_eq!(request_weight(&plain, 1), 700.0);

    let bold = with_bold_text(css, SettingState::On, None);
    assert_eq!(request_weight(&bold, 0), 400.0 + f32::from(BOLD_TEXT_WEIGHT_STEP));
    assert_eq!(request_weight(&bold, 1), 1000.0, "capped");

    // the platform's own adjustment (Android: 300, but a vendor may say another)
    let custom = with_bold_text(css, SettingState::On, Some(200));
    assert_eq!(request_weight(&custom, 0), 600.0);

    // a window that says nothing, and a document no window adopted
    let unknown = with_bold_text(css, SettingState::Unknown, None);
    assert_eq!(request_weight(&unknown, 0), 400.0);
    assert_eq!(request_weight(&document(css, None), 0), 400.0);
}

// ---- chrome that must not grow: `--azul-text-scale-max` ---------------------------------------------------------------

/// `<body>` with two `<div>` children (`#rail`, `#page`), the first under `rail_css`.
fn two_boxes(css: &str, scale: f32) -> StyledDom {
    use azul_core::dom::{IdOrClass, IdOrClassVec};
    let rail = Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Id(
        "rail".into(),
    )]));
    let page = Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Id(
        "page".into(),
    )]));
    let mut dom = Dom::create_body().with_children(vec![rail, page].into());
    let mut styled = StyledDom::create(&mut dom, azul_css::parser2::new_from_str(css).0);
    styled.set_dynamic_selector_context(context_with_text_scale(scale));
    styled
}

/// A rail declares the cap: its text grows no further than the cap, the page beside it follows the
/// user's scale.
#[test]
fn a_subtree_can_cap_the_text_scale_and_the_rest_of_the_page_does_not() {
    let css = "div { font-size: 10px; } #rail { --azul-text-scale-max: 1.3; }";
    let styled = two_boxes(css, 2.0);
    assert!((font_size(&styled, 1) - 13.0).abs() < 1e-3, "the rail: 10px, capped at 1.3");
    assert_eq!(font_size(&styled, 2), 20.0, "the page: the user's 2.0");

    // below the cap the cap does nothing
    let styled = two_boxes(css, 1.2);
    assert!((font_size(&styled, 1) - 12.0).abs() < 1e-3);
    // and smaller text is the user's choice, whatever the cap says
    let styled = two_boxes(css, 0.85);
    assert!((font_size(&styled, 1) - 8.5).abs() < 1e-3);
}

#[test]
fn the_cap_inherits_and_a_nonsense_cap_caps_nothing() {
    // the children of the rail are capped too (custom properties inherit)
    let mut dom = Dom::create_body().with_children(
        vec![Dom::create_div().with_children(vec![Dom::create_div()].into())].into(),
    );
    let mut styled = StyledDom::create(
        &mut dom,
        azul_css::parser2::new_from_str("div { font-size: 10px; } body > div { --azul-text-scale-max: 1.0; }").0,
    );
    styled.set_dynamic_selector_context(context_with_text_scale(2.0));
    assert_eq!(font_size(&styled, 1), 10.0, "a cap of 1.0 holds the text at its size");
    assert_eq!(font_size(&styled, 2), 10.0, "the grandchild is under the same cap");

    // a cap below 1.0 limits growth only: the text keeps its size, never shrinks
    let styled = two_boxes("div { font-size: 10px; } #rail { --azul-text-scale-max: 0.5; }", 2.0);
    assert_eq!(font_size(&styled, 1), 10.0);
    // not a number: no cap
    let styled = two_boxes("div { font-size: 10px; } #rail { --azul-text-scale-max: big; }", 2.0);
    assert_eq!(font_size(&styled, 1), 20.0);
}

/// The style of a run in the capped subtree carries the capped size, line height and spacing.
#[test]
fn the_cap_reaches_the_style_of_a_text_run() {
    let css = "div { font-size: 10px; line-height: 20px; letter-spacing: 1px; } \
               #rail { --azul-text-scale-max: 1.5; }";
    let styled = two_boxes(css, 2.0);
    let rail = get_style_properties(&styled, NodeId::new(1), None, viewport());
    assert!((rail.font_size_px - 15.0).abs() < 1e-3);
    assert_eq!(rail.letter_spacing, Spacing::PxF(1.5));
    let page = get_style_properties(&styled, NodeId::new(2), None, viewport());
    assert!((page.font_size_px - 20.0).abs() < 1e-3);
    assert_eq!(page.letter_spacing, Spacing::PxF(2.0));
}

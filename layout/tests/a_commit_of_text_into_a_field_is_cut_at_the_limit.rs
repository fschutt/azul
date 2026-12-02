//! What one commit of a text field takes is capped (the user's input-limits rule of 2026-11-23): a paste or a composing commit
//! of more than `AZ_MAX_TEXT_INPUT` bytes (16 MiB by default) is cut at a char boundary, with a diagnostic, and the field and the
//! app go on.
//!
//! The tests lower the limit to 2 KiB (`WindowSettings::max_text_input`): shaping 16 MiB of text to prove the default would
//! take the minutes the limit exists to save. The default itself is pinned by the settings test.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::{AzString, OptionString};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::selection::ClipboardContent,
    settings::LayoutSettings,
    window::{LayoutWindow, PasteOutcome},
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } .p { display: block; }";
const LIMIT: usize = 2048;
/// `body(0) > div[contenteditable](1) > div.p(2) > text(3)`: the edits go to the inline formatting root (2).
const IFC_ROOT: usize = 2;

fn field(content: &str) -> LayoutWindow {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("p".into())].into();
    let mut dom =
        Dom::create_body().with_child(Dom::create_div().with_contenteditable(true).with_child(
            Dom::create_div().with_ids_and_classes(ids).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(content),
            ),
        ));
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut settings = LayoutSettings::default();
    settings.window.max_text_input = LIMIT;
    lw.set_settings(settings);
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(800.0, 600.0);
    lw.current_window_state = window_state.clone();
    lw.layout_and_generate_display_list(
        styled_dom,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
    lw
}

fn start_editing(lw: &mut LayoutWindow) {
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(IFC_ROOT))),
    }));
    assert!(
        lw.start_editing_at(
            TextCursor {
                cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 0 },
                affinity: CursorAffinity::Leading,
            },
            DomId::ROOT_ID,
            NodeId::new(IFC_ROOT),
            0,
        ),
        "premise: an editing session opens in the field"
    );
}

fn text_of(lw: &LayoutWindow) -> String {
    let content = lw.get_text_before_textinput(DomId::ROOT_ID, NodeId::new(IFC_ROOT));
    lw.extract_text_from_inline_content(&content)
}

/// Text typed, committed by a composition or handed over by a paste takes the limit and no more.
///
/// Mutation: `record_text_input_for_seat` without `text_within`: the field holds all 10,000 characters.
#[test]
fn a_commit_of_more_than_the_limit_takes_the_limit_and_the_field_goes_on() {
    let mut lw = field("ab");
    start_editing(&mut lw);

    let _ = lw.record_text_input(&"x".repeat(10_000));
    let _ = lw.apply_text_changeset();

    let text = text_of(&lw);
    assert_eq!(text.len(), LIMIT + 2, "the first {LIMIT} bytes of the commit, and what the field held");
    assert!(text.starts_with(&"x".repeat(LIMIT)), "at the caret");
    assert!(text.ends_with("ab"));

    // The app stays alive: the next key lands as ever.
    let _ = lw.record_text_input("!");
    let _ = lw.apply_text_changeset();
    assert!(text_of(&lw).contains('!'), "the field still takes input after a cut commit");
}

/// A commit never ends inside a character: 3-byte characters, a limit that is no multiple of 3.
#[test]
fn a_cut_commit_ends_at_a_char_boundary() {
    let mut lw = field("ab");
    start_editing(&mut lw);

    let _ = lw.record_text_input(&"\u{20ac}".repeat(5_000));
    let _ = lw.apply_text_changeset();

    let text = text_of(&lw);
    let committed = text.strip_suffix("ab").expect("what the field held stays behind the caret");
    assert!(committed.len() <= LIMIT, "{} bytes", committed.len());
    assert_eq!(committed.len() % 3, 0, "whole characters only");
    assert!(committed.chars().all(|c| c == '\u{20ac}'));
    assert!(committed.len() >= LIMIT - 2, "as much as the limit allows: {}", committed.len());
}

/// A paste of more than the limit pastes the limit, with its styled and HTML flavours dropped (they describe the whole text).
#[test]
fn a_paste_of_more_than_the_limit_pastes_the_limit() {
    let mut lw = field("ab");
    start_editing(&mut lw);
    let content = ClipboardContent {
        plain_text: AzString::from("y".repeat(10_000)),
        html: OptionString::Some(AzString::from(format!("<p>{}</p>", "y".repeat(10_000)))),
        ..Default::default()
    };

    let outcome = lw.paste_clipboard_content(&content);
    let _ = lw.apply_text_changeset();

    assert_ne!(outcome, PasteOutcome::Nothing, "something was pasted");
    let text = text_of(&lw);
    assert!(text.len() <= LIMIT + 2, "{} bytes", text.len());
    assert!(text.len() >= LIMIT, "the limit's worth of it: {} bytes", text.len());
    assert!(text.chars().filter(|c| *c == 'y').count() <= LIMIT);
}

/// Within the limit nothing is cut, and `0` takes it all.
#[test]
fn within_the_limit_nothing_is_cut_and_zero_takes_it_all() {
    let mut lw = field("ab");
    start_editing(&mut lw);
    let _ = lw.record_text_input(&"z".repeat(LIMIT));
    let _ = lw.apply_text_changeset();
    assert_eq!(text_of(&lw).len(), LIMIT + 2, "exactly the limit is within it");

    let mut lw = field("ab");
    let mut settings = LayoutSettings::default();
    settings.window.max_text_input = 0;
    lw.set_settings(settings);
    start_editing(&mut lw);
    let _ = lw.record_text_input(&"z".repeat(LIMIT * 3));
    let _ = lw.apply_text_changeset();
    assert_eq!(text_of(&lw).len(), LIMIT * 3 + 2, "0 takes all of it");
}

/// The default is 16 MiB (what a library user gets who configured nothing).
#[test]
fn the_default_limit_is_16_mib() {
    assert_eq!(LayoutSettings::default().window.max_text_input, 16 * 1024 * 1024);
}

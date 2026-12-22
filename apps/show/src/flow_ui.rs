//! The flow view: the whole deck as one document in the shared rich-text editor, written like Markdown. `# ` starts a title, `- ` a bullet,
//! a line of `---` a new slide; an object of a slide (a picture, a table, a chart, a shape, a video) is a bubble with its kind and its
//! name where it stands in the text, and a click on it selects it and shows its options (the Format tab, on a phone the action sheet).
//!
//! - What the document is and how it and the deck stay the same: `flow_view.rs` (the session, one per open deck), `flow_doc.rs`, `flow.rs`.
//!   This file mounts the editor ([`page`]), hears it ([`on_flow_change`]) and runs the app's commands on it ([`command`]).
//! - The slide the caret is in is the deck's current slide, so the ribbon, the notes pane and the slide counter mean that one
//!   ([`follow_caret`]), until another is chosen in the slide list.
//! - One undo history: an undo is the editor's while its steps are the newest ones of the deck (the caret and the empty lines
//!   come back with it), else the deck's ([`undo_or_redo`]).
//! - The bubbles and the labels of a slide's settings (`flow_labels.rs`) are the blocks the editor built with the app's own content in them
//!   ([`dress`]): an image block is one unit the editor never writes into. A block kind of its own (`RichBlockKind::Object`) would let a bubble be cut and
//!   pasted with the text around it; until the engine has one, a bubble is cut and pasted as an object ([`Command::Cut`], [`Command::Paste`]).

use std::collections::HashMap;

use azul::{
    callbacks::{CallbackInfo, GraphemeClusterId, RefAny, RichTextEditorOnChangeCallbackType, TimerCallbackInfo, TimerCallbackReturn, Update},
    css::{EventFilter, FocusEventFilter, HoverEventFilter},
    dom::{Dom, DomId, DomNodeId, FocusTarget, NodeId, ScrollIntoViewOptions, Selection, VirtualKeyCode},
    image::ImageRef,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    window::{CursorAffinity, TextCursor},
    widgets::{RichAlign, RichBlock, RichBlockKind, RichFormat, RichTextCommand, RichTextEditor, RichTextEditorState},
};
use azul_appkit::{
    flow::{self, FlowOptions},
    l10n::{label, t, t_args, Arg},
    pieces::clickable,
    typeface::DOCUMENT_TEXT_CSS,
};

use crate::{
    app::{command as command_data, AppState, Command, OpenDeck, Screen, View},
    commands::on_command,
    flow::{detail_of, FlowBlock},
    flow_doc::{mark_of, parse_object_src, Mark},
    flow_labels::{self, Look},
    flow_view::{FlowSession, HOST_ID},
    ids,
    insert::Overflow,
    l10n::word,
    model::{Element, ElementKind, ObjectKind, Slide},
};

/// The size of the text, px.
const TEXT_PX: f32 = 17.0;

/// How much larger than the text the editor draws a title (its first heading).
const TITLE_SCALE: f32 = 1.75;

/// The box of a picture in its bubble, px.
const THUMB: (f32, f32) = (96.0, 64.0);

/// How long after a command its place in the document is scrolled to, ms: a frame. The new document is laid out right after the command.
const REVEAL_MS: u64 = 16;

/// How often a reveal looks whether the document is laid out, before it gives up: about a second.
const REVEAL_TRIES: u32 = 60;

/// What stands at the top of the view after a reveal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    /// The document from its beginning.
    Start,
    /// This block.
    Block(usize),
    /// What stands there now.
    Stay,
}

/// Where the document goes once it is laid out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reveal {
    pub block: usize,
    pub top: Top,
    /// The caret goes this many bytes into the text of the block, and the keyboard with it.
    pub caret: Option<usize>,
}

/// The word for a kind of object, in the window's language.
#[must_use]
pub fn object_word(kind: Option<ObjectKind>) -> String {
    t(match kind {
        Some(ObjectKind::Image) => "azshow-picture",
        Some(ObjectKind::Chart) => "azshow-name-chart",
        Some(ObjectKind::Table) => "azshow-table",
        Some(ObjectKind::Video) => "azshow-video",
        Some(ObjectKind::Embed) => "azshow-embed",
        Some(ObjectKind::Code) => "azshow-code",
        None => "azshow-object",
    })
}

/// What a bubble shows: its icon, the kind and the name of the object.
#[must_use]
pub(crate) fn bubble_words(element: &Element) -> (&'static str, String, String) {
    let detail = detail_of(element);
    match &element.kind {
        ElementKind::Image { .. } => ("image", object_word(Some(ObjectKind::Image)), detail),
        ElementKind::Chart { .. } => ("bar_chart", object_word(Some(ObjectKind::Chart)), detail),
        ElementKind::Table { .. } => ("table_chart", object_word(Some(ObjectKind::Table)), detail),
        ElementKind::Video { .. } => ("movie", object_word(Some(ObjectKind::Video)), detail),
        ElementKind::Embed { .. } => ("description", object_word(Some(ObjectKind::Embed)), detail),
        ElementKind::Text { .. } if element.anchor.is_some() => ("code", object_word(Some(ObjectKind::Code)), detail),
        ElementKind::Text { .. } => ("text_fields", t("azshow-text-box"), detail),
        ElementKind::Shape { shape, body, .. } => {
            (shape.icon(), word("shape", shape.label()), body.text().lines().next().unwrap_or("").chars().take(40).collect())
        }
        ElementKind::Group { children } => ("workspaces", t_args("azshow-name-group", &[("count", Arg::from(children.len()))]), detail),
    }
}

/// The width and the height a picture has in its bubble.
#[must_use]
pub(crate) fn thumb_size(width: f32, height: f32) -> (f32, f32) {
    if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()) {
        return THUMB;
    }
    let k = (THUMB.0 / width).min(THUMB.1 / height).min(1.0);
    ((width * k).round().max(1.0), (height * k).round().max(1.0))
}

/// The bubble of an object: its picture or the icon of its kind, the kind and the name. A shape or a text box is a `small` one, on one line: a
/// slide may have many of them. `app` is `None` where nothing can be chosen (a file that is still opening).
fn bubble(app: Option<&RefAny>, element: &Element, small: bool, selected: bool, media: &HashMap<String, ImageRef>) -> Dom {
    let (icon, kind, name) = bubble_words(element);
    let spoken = if name.is_empty() { kind.clone() } else { format!("{kind}: {name}") };
    let picture = match &element.kind {
        ElementKind::Image { media: key, .. } => media.get(key),
        _ => None,
    };
    let sign = match picture {
        Some(image) => {
            let size = image.get_size();
            let (w, h) = thumb_size(size.width, size.height);
            Dom::create_image(image.clone()).with_css(format!("width: {w}px; height: {h}px; flex-shrink: 0; border-radius: 4px;"))
        }
        None => Dom::create_icon(icon)
            .with_css(format!("font-size: {}px; color: system:accent; flex-shrink: 0;", if small { 15 } else { 20 })),
    };
    let (head, size, gap) = if small { (&spoken, "font-size: 12px; line-height: 16px;", 6) } else { (&kind, "font-size: 14px; line-height: 18px;", 10) };
    let mut words = Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; min-width: 0px; margin-left: {gap}px;"))
        .with_child(Dom::create_p_with_text(head.as_str()).with_css(format!("margin: 0px; {size} white-space: nowrap;")));
    if !name.is_empty() && !small {
        words.add_child(Dom::create_p_with_text(name.as_str()).with_css(
            "margin: 0px; font-size: 12px; line-height: 16px; color: system:secondary-text; white-space: nowrap; overflow: hidden; \
             text-overflow: ellipsis;",
        ));
    }
    // the ring of the chosen one is a pixel wider and the room in it a pixel less: nothing moves
    let edge = match (selected, small) {
        (true, false) => "border: 2px solid system:accent; padding: 7px 13px 7px 9px;",
        (false, false) => "border: 1px solid system:separator; padding: 8px 14px 8px 10px;",
        (true, true) => "border: 2px solid system:accent; padding: 2px 8px 2px 6px;",
        (false, true) => "border: 1px solid system:separator; padding: 3px 9px 3px 7px;",
    };
    let chip = Dom::create_div()
        .with_id(AzString::from(ids::bubble(element.id)))
        .with_css(format!(
            "display: flex; flex-direction: row; align-items: center; flex-shrink: 1; flex-grow: 0; max-width: 100%; box-sizing: border-box; \
             border-radius: 10px; background: system:under-page-background; {edge}"
        ))
        .with_child(sign)
        .with_child(words);
    live(app, element, &spoken, chip)
}

/// `chip`, the box of `element`, as a control: a click chooses the object, Delete takes it away. `app` is `None` where nothing can be chosen.
fn live(app: Option<&RefAny>, element: &Element, spoken: &str, chip: Dom) -> Dom {
    let Some(app) = app else {
        return chip;
    };
    clickable(chip.with_css("cursor: pointer;"), spoken, command_data(app, Command::SelectObject(element.id)), on_command)
        .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), app.clone(), on_bubble_key)
}

/// The small ones stand side by side. They float: as inline boxes they would make a line of text of the document itself, where the arrow keys
/// stop and a letter is lost.
const BESIDE: &str = "display: block; float: left; margin: 2px 8px 12px 0px;";

/// What comes after a row of labels starts under it.
const UNDER: &str = "clear: both;";

/// The settings of a slide stand on one line over its title.
const BESIDE_SETTING: &str = "display: block; float: left; margin: 0px 16px 12px 0px;";

/// The blocks the editor built, with what the app draws in them: the bubble of an object, the label of a setting, of a text box, of the
/// shapes of a slide.
fn dress(mut host: Dom, app: Option<&RefAny>, d: &OpenDeck, session: &FlowSession) -> Dom {
    let selected = &d.editor.selection;
    let elements: HashMap<u64, &Element> =
        d.editor.deck.slides.iter().flat_map(|s| s.elements.iter()).map(|e| (e.id, e)).collect();
    let blocks = session.state().doc.blocks.as_ref();
    let shown: Vec<Option<&Element>> = blocks
        .iter()
        .map(|block| match &block.kind {
            RichBlockKind::Image(image) => parse_object_src(image.src.as_str()).and_then(|(id, _)| elements.get(&id).copied()),
            _ => None,
        })
        .collect();
    let free: Vec<Option<bool>> = shown
        .iter()
        .map(|e| e.filter(|e| e.object_kind().is_none()).map(|e| flow_labels::words_of(e).is_some()))
        .collect();
    let looks = flow_labels::looks(&free);
    let mut slide = 0;
    for (index, block) in blocks.iter().enumerate() {
        let Some(node) = host.children.get_mut(index) else {
            break;
        };
        // a setting that is being typed is a paragraph still, and shows what is typed
        let is_unit = matches!(block.kind, RichBlockKind::Image(_) | RichBlockKind::Rule);
        let mark = if is_unit { mark_of(block) } else { Mark::Text };
        let (content, css) = match (mark, shown[index]) {
            (Mark::Rule, _) => {
                slide += 1;
                // the room over the line is the labels' (a cleared box has no margin over it)
                node.set_css(UNDER);
                continue;
            }
            (Mark::Setting(key, value), _) => (flow_labels::setting_label(app, slide, &key, &value), BESIDE_SETTING),
            (Mark::Column, _) => (flow_labels::column_label(), BESIDE_SETTING),
            (Mark::Text, None) => {
                node.set_css(UNDER);
                continue;
            }
            (Mark::Text, Some(element)) => match (looks[index], free[index]) {
                (Look::Hidden, _) => {
                    node.children = Vec::new().into();
                    node.set_css("display: none;");
                    continue;
                }
                (Look::Shapes(count), _) => {
                    let ring = (index..blocks.len())
                        .take_while(|&i| free[i].is_some())
                        .any(|i| free[i] == Some(false) && shown[i].is_some_and(|e| selected.contains(e.id)));
                    (flow_labels::shapes_label(app, element, count, ring), BESIDE)
                }
                (Look::Own, Some(true)) => {
                    let words = flow_labels::words_of(element).unwrap_or_default();
                    let css = if flow_labels::fits_a_label(&words) { BESIDE } else { "display: block; clear: both; margin: 0px 0px 8px 0px;" };
                    (live(app, element, &words, flow_labels::words_box(element, &words, selected.contains(element.id))), css)
                }
                (Look::Own, small) => (
                    bubble(app, element, small.is_some(), selected.contains(element.id), &d.media),
                    if small.is_some() { BESIDE } else { "display: flex; flex-direction: row; clear: both;" },
                ),
            },
        };
        node.children = vec![flow_labels::unselectable(content)].into();
        node.set_css(css);
    }
    let _ = host.fixup_children_estimated();
    host
}

/// Whether the document is one empty title: a new presentation.
fn is_untouched(session: &FlowSession) -> bool {
    let blocks = session.state().doc.blocks.as_ref();
    blocks.len() == 1 && blocks.iter().all(|b| b.runs.as_ref().iter().all(|r| r.text.as_str().is_empty()))
}

/// The document of the shown deck, in a column that scrolls.
#[must_use]
pub fn page(app: &RefAny, d: &OpenDeck, phone: bool) -> Dom {
    let Some(session) = d.flow.as_ref() else {
        return Dom::create_div();
    };
    // the first slides of a file that is still opening are read-only (`crate::opening`)
    let live = if d.is_loading() { None } else { Some(app) };
    let mut editor = RichTextEditor::create(session.state().clone())
        .with_id(AzString::from(HOST_ID))
        .with_accessibility_name(label("azshow-flow-name"))
        .with_font_size(TEXT_PX);
    match live {
        Some(app) => editor = editor.with_on_change(app.clone(), on_flow_change as RichTextEditorOnChangeCallbackType),
        None => editor = editor.with_read_only(true),
    }
    let mut host = dress(editor.content_dom(), live, d, session);
    if let Some(app) = live {
        // after the editor's own: it has answered an undo key by then
        host = host
            .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), app.clone(), on_flow_key)
            .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyUp), app.clone(), on_flow_key_up)
            .with_callback(EventFilter::Hover(HoverEventFilter::Click), app.clone(), on_flow_click);
    }
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; flex-grow: 1; position: relative;");
    if is_untouched(session) {
        // it lies under the empty title and says where to write; the document over it is transparent and takes the tap. Both are placed boxes:
        // a placed box lies over one that is not, and the tap would be the hint's
        host = host.with_css("position: relative;");
        let side = session.state().doc.blocks.as_ref().first().map_or("left", |b| if b.align == RichAlign::Center { "center" } else { "left" });
        column.add_child(Dom::create_p_with_text(t("azshow-flow-title-placeholder")).with_css(format!(
            "position: absolute; left: 14px; right: 14px; top: 20px; margin: 0px; font-size: {}px; line-height: {}px; text-align: {side}; \
             color: system:tertiary-text;",
            (TEXT_PX * TITLE_SCALE).round(),
            (TEXT_PX * TITLE_SCALE * 1.3).round()
        )));
    }
    column.add_child(host);
    flow::canvas(
        column,
        &FlowOptions {
            dom_id: ids::FLOW.as_str().to_string(),
            font_css: DOCUMENT_TEXT_CSS.to_string(),
            margin: if phone { 6.0 } else { 26.0 },
            phone,
            ..FlowOptions::default()
        },
    )
}

/// Before the window is built: the flow of the shown deck has its document, and one that shows the deck as it is now.
pub fn prepare(st: &mut AppState) {
    st.flow_bubble = false;
    if st.view != View::Flow || st.screen != Screen::Editor {
        return;
    }
    let Some(d) = st.deck_mut() else {
        return;
    };
    let session = d.flow.get_or_insert_with(|| FlowSession::open(&d.editor.deck, &object_word));
    session.settle(&d.editor, &object_word);
}

/// The node with the id attribute `id` in the window.
fn node_by_id(info: &CallbackInfo, id: &str) -> Option<DomNodeId> {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, id);
    (node.into_raw() != 0).then_some(DomNodeId { dom, node })
}

/// Whether the flow is what the person looks at now.
fn is_shown(st: &AppState) -> bool {
    st.view == View::Flow && st.screen == Screen::Editor && !crate::backstage::shown(st)
}

/// The block the caret is in, as the window has it now.
fn caret_block(info: &CallbackInfo) -> Option<usize> {
    let host = node_by_id(info, HOST_ID)?;
    let caret = info.get_document_caret().into_option()?;
    let path = info.get_node_child_index_path(host, caret.node).into_option()?;
    path.as_ref().first().map(|&block| block as usize)
}

/// The slide the caret is in becomes the deck's current one; whether it was another. It is asked when the caret moved (typing, a key, a click
/// in the text) and not before a command: a slide chosen in the list is the current one while the caret still stands in another.
fn follow_caret(st: &mut AppState, info: &CallbackInfo) -> bool {
    let Some(block) = caret_block(info).filter(|_| is_shown(st)) else {
        return false;
    };
    let Some(d) = st.deck_mut() else {
        return false;
    };
    let Some(session) = d.flow.as_ref() else {
        return false;
    };
    let slide = session.slide_of(block).min(d.editor.deck.slides.len().saturating_sub(1));
    if slide == d.editor.current {
        return false;
    }
    d.editor.go_to(slide);
    true
}

/// The person is in the text of the shown deck: the flow has arrived there ([`arrive`]), and nothing takes the caret away.
fn in_the_text(st: &mut AppState, info: &CallbackInfo) {
    if let Some(byte) = info.get_document_caret().into_option().map(|p| p.text_byte as usize) {
        st.flow_caret = caret_block(info).map(|block| (block, byte));
    }
    let id = st.editor().map(|ed| ed.deck.id.as_str());
    if id != st.flow_at.as_deref() {
        st.flow_at = id.map(str::to_string);
    }
}

/// The editor's new state is the session's and the deck's.
fn take(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, state: RichTextEditorState) -> Update {
    in_the_text(st, info);
    let Some(d) = st.deck_mut() else {
        return Update::DoNothing;
    };
    let OpenDeck { flow, editor, .. } = d;
    let Some(session) = flow.as_mut() else {
        return Update::DoNothing;
    };
    let slides = editor.deck.slides.len();
    let (was_untouched, was_dirty) = (is_untouched(session), editor.dirty);
    let place = changed_place(session.state().doc.blocks.as_ref(), state.doc.blocks.as_ref());
    let edited = session.report(editor, state, &object_word);
    // the editor puts the caret behind the last block after its undo, and that may be a label: it goes to what the undo changed
    let stepped = session.has_stepped().then(|| text_near(session.state().doc.blocks.as_ref(), place.0)).flatten();
    let had_choice = !editor.selection.is_empty();
    editor.selection.clear();
    // the hint of an empty title comes and goes with the first letter, and the mark of a deck that is not saved with the first edit
    let said = is_untouched(session) != was_untouched || editor.dirty != was_dirty;
    let drawn = editor.deck.slides.len() != slides || edited.reloaded || had_choice || said;
    if edited.report.cut > 0 {
        st.message = t_args("azshow-too-many-slides", &[("count", Arg::from(crate::limits::MAX_SLIDES))]);
    } else if edited.report.text_cut > 0 {
        st.message = t_args("azshow-text-too-long", &[("count", Arg::from(crate::limits::MAX_OUTLINE_CHARS))]);
    }
    st.flow_titles |= edited.titles;
    if let Some((block, _)) = stepped {
        let caret = if block == place.0 { place.1 } else { 0 };
        reveal_soon(st, info, app, Reveal { block, top: Top::Stay, caret: Some(caret) });
    }
    let moved = follow_caret(st, info);
    if drawn || moved {
        st.flow_titles = false;
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The editor reports an edit of the document: typing, Enter and Backspace across blocks, a paste, a format, its undo. Typing in a line asks
/// for no new window (the editor shows it); a slide that came or went does.
extern "C" fn on_flow_change(mut data: RefAny, mut info: CallbackInfo, state: RichTextEditorState) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    if st.is_frozen() {
        return Update::RefreshDom;
    }
    take(st, &mut info, &app, state)
}

/// Undo and Redo in the text, after the editor heard the key: with no step of its own left the step is the deck's.
extern "C" fn on_flow_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let mods = info.get_key_modifiers();
    let back = match (key, mods.shift) {
        (VirtualKeyCode::Z, false) => true,
        (VirtualKeyCode::Z, true) | (VirtualKeyCode::Y, _) => false,
        _ => {
            if !mods.primary_down() {
                return Update::DoNothing;
            }
            let object = match data.downcast_mut::<AppState>() {
                Some(mut st) => {
                    if matches!(key, VirtualKeyCode::C | VirtualKeyCode::X) {
                        // a text is on the clipboard now, not the object copied before it
                        if let Some(ed) = st.editor_mut() {
                            ed.clipboard.clear();
                        }
                    }
                    key == VirtualKeyCode::V && object_is_newest(&mut st, &info)
                }
                None => false,
            };
            if object {
                info.prevent_default();
                return crate::commands::run(&mut data, Command::Paste, &mut info);
            }
            return Update::DoNothing;
        }
    };
    if !mods.primary_down() {
        return Update::DoNothing;
    }
    let left = {
        let Some(mut st) = data.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        st.deck_mut().and_then(|d| d.flow.as_mut()).is_some_and(|session| {
            let stepped = session.take_stepped();
            !stepped && !if back { session.state().can_undo() } else { session.state().can_redo() }
        })
    };
    if !left {
        return Update::DoNothing;
    }
    info.prevent_default();
    crate::commands::run(&mut data, if back { Command::Undo } else { Command::Redo }, &mut info)
}

/// Whether a person can type in the block: a label or a line between two slides is no text.
fn is_text(block: &RichBlock) -> bool {
    !matches!(block.kind, RichBlockKind::Image(_) | RichBlockKind::Rule | RichBlockKind::PageBreak)
}

/// The line of text nearest to block `at`: itself, the next one, else the one before. The second value says that the caret goes to its end.
fn text_near(blocks: &[RichBlock], at: usize) -> Option<(usize, bool)> {
    let after = blocks.iter().enumerate().skip(at).find(|(_, b)| is_text(b)).map(|(i, _)| (i, false));
    after.or_else(|| blocks.iter().take(at).rposition(is_text).map(|i| (i, true)))
}

/// Where the document `now` is another one than `before`: the block and the byte behind what changed in it.
fn changed_place(before: &[RichBlock], now: &[RichBlock]) -> (usize, usize) {
    let same_head = before.iter().zip(now).take_while(|(a, b)| a == b).count();
    let most = before.len().min(now.len()) - same_head;
    let same_tail = before.iter().rev().zip(now.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
    let block = (now.len() - same_tail).max(same_head + 1).min(now.len()).saturating_sub(1);
    let text = |blocks: &[RichBlock], i: usize| -> String {
        blocks.get(i).map(|b| b.runs.as_ref().iter().map(|r| r.text.as_str()).collect()).unwrap_or_default()
    };
    if before.len() != now.len() {
        // lines came: behind the last of them; lines went: behind the line before them
        let line = if now.len() < before.len() && same_head > 0 { same_head - 1 } else { block };
        return (line, text(now, line).len());
    }
    let (old, new) = (text(before, block), text(now, block));
    // the letters at the end that both have, but none that is in what both begin with
    let head: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    let tail: usize = old.chars().rev().zip(new.chars().rev()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    (block, (new.len() - tail).max(head.min(new.len())))
}

/// The place `byte` bytes into a text of runs with these lengths: the run and the byte in it. A place past the end is the end.
fn place_in(runs: &[usize], byte: usize) -> (u32, u32) {
    let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut left = byte;
    for (index, &len) in runs.iter().enumerate() {
        if left <= len || index + 1 == runs.len() {
            return (number(index), number(left.min(len)));
        }
        left -= len;
    }
    (0, 0)
}

/// Puts the caret `byte` bytes into the text of block `block`, and the keyboard with it. `false` when the window has no such line.
fn caret_to(info: &mut CallbackInfo, blocks: &[RichBlock], block: usize, byte: usize) -> bool {
    let (Some(host), Some(node), Some(line)) = (node_by_id(info, HOST_ID), node_by_id(info, &format!("{HOST_ID}-{block}")), blocks.get(block)) else {
        return false;
    };
    let runs: Vec<usize> = line.runs.as_ref().iter().map(|r| r.text.as_str().len()).collect();
    let (source_run, start_byte_in_run) = place_in(&runs, byte);
    if info.get_focused_node().into_option() != Some(host) {
        info.set_focus(FocusTarget::Id(host));
    }
    let cluster_id = GraphemeClusterId { source_run, start_byte_in_run };
    let cursor = TextCursor { cluster_id, affinity: CursorAffinity::Leading };
    info.set_selection(node.dom, NodeId::create(node.node.into_raw().saturating_sub(1)), Selection::Cursor(cursor));
    true
}

/// The blocks of the document of the shown deck.
fn blocks_of(st: &AppState) -> Vec<RichBlock> {
    st.deck().and_then(|d| d.flow.as_ref()).map(|s| s.state().doc.blocks.as_ref().to_vec()).unwrap_or_default()
}

/// A key or a click may leave the caret on a label, or on the document as a whole (Ctrl and Home with a label at the top): a letter typed
/// there would be lost. It goes to the nearest line of text. The keys that move the caret are the engine's, the app hears them let go.
fn keep_in_text(st: &AppState, info: &mut CallbackInfo, to_the_end: bool) {
    let in_document = node_by_id(info, HOST_ID).is_some_and(|host| info.get_focused_node().into_option() == Some(host));
    if !in_document || info.has_any_selection() {
        return;
    }
    let blocks = blocks_of(st);
    let caret = info.get_document_caret().into_option();
    let at = match (caret_block(info), caret) {
        (Some(block), _) if blocks.get(block).is_some_and(is_text) => return,
        (Some(block), _) => block,
        (None, Some(_)) => if to_the_end { blocks.len() } else { 0 },
        (None, None) => st.flow_caret.map_or(0, |(block, _)| block),
    };
    if let Some((block, end)) = text_near(&blocks, at) {
        let _ = caret_to(info, &blocks, block, if end { usize::MAX } else { 0 });
    }
}

/// The keyboard goes back into the text, where the caret was, after a tab of the ribbon took it.
pub fn focus_text(st: &AppState, info: &mut CallbackInfo) {
    if !is_shown(st) || st.phone {
        return;
    }
    if let Some((block, byte)) = st.flow_caret {
        let _ = caret_to(info, &blocks_of(st), block, byte);
    }
}

/// A key was let go in the text (one on a bubble is the bubble's): the caret may be somewhere else.
extern "C" fn on_flow_key_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let in_text = node_by_id(&info, HOST_ID).is_some_and(|host| info.get_focused_node().into_option() == Some(host));
    match data.downcast_mut::<AppState>() {
        Some(mut st) if in_text => {
            // the key that was let go is in the state before this event
            let key = info.get_previous_keyboard_state().into_option().and_then(|k| k.current_virtual_keycode.into_option());
            keep_in_text(&st, &mut info, matches!(key, Some(VirtualKeyCode::End | VirtualKeyCode::Down | VirtualKeyCode::PageDown)));
            caret_moved(&mut st, &info)
        }
        _ => Update::DoNothing,
    }
}

/// A click in the text. One on a bubble is the bubble's, which has answered it.
extern "C" fn on_flow_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if core::mem::take(&mut st.flow_bubble) {
        return Update::DoNothing;
    }
    keep_in_text(&st, &mut info, false);
    caret_moved(&mut st, &info)
}

/// The caret is in the text: a bubble that was chosen is not any more, and the slide of the caret is the current one.
fn caret_moved(st: &mut AppState, info: &CallbackInfo) -> Update {
    in_the_text(st, info);
    let had_choice = st.editor_mut().is_some_and(|ed| {
        let some = !ed.selection.is_empty();
        ed.selection.clear();
        some
    });
    if follow_caret(st, info) || had_choice {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// What the system's clipboard holds as text.
pub fn clipboard_text(info: &CallbackInfo) -> Option<String> {
    info.get_system_clipboard().into_option().map(|c| c.plain_text.as_str().to_string())
}

/// Whether an object is what was copied last. One that was copied before a text of another program is forgotten: the text is what the person
/// wants to paste.
fn object_is_newest(st: &mut AppState, info: &CallbackInfo) -> bool {
    if st.editor().is_none_or(|ed| ed.clipboard.is_empty()) {
        return false;
    }
    if clipboard_text(info) == st.object_copied_over {
        return true;
    }
    if let Some(ed) = st.editor_mut() {
        ed.clipboard.clear();
    }
    false
}

/// The keys of a bubble that has the keyboard: Delete and Backspace take the object away, Escape lets go of it. The text around it does not hear
/// them (a key is heard by the node that has the keyboard and by the window).
extern "C" fn on_bubble_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    match info.get_current_keyboard_state().current_virtual_keycode.into_option() {
        Some(VirtualKeyCode::Delete | VirtualKeyCode::Back) => {
            info.prevent_default();
            crate::commands::run(&mut data, Command::Delete, &mut info)
        }
        Some(VirtualKeyCode::Escape) => {
            if let Some(ed) = data.downcast_mut::<AppState>().as_mut().and_then(|st| st.editor_mut()) {
                ed.selection.clear();
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

/// Folds what was typed and not reported yet into the document and the deck. Whether anything changed.
pub fn sync(st: &mut AppState, info: &mut CallbackInfo) -> bool {
    if !is_shown(st) || st.is_frozen() {
        return false;
    }
    let Some(d) = st.deck_mut() else {
        return false;
    };
    let OpenDeck { flow, editor, .. } = d;
    let Some(session) = flow.as_mut() else {
        return false;
    };
    let mut state = session.state().clone();
    if !state.sync(*info) {
        return false;
    }
    let titles = session.report(editor, state, &object_word).titles;
    st.flow_titles |= titles;
    true
}

/// Runs a command of the editor on the document (a button of the ribbon, of the band's lists), then gives the keyboard back to the text.
fn edit(st: &mut AppState, info: &mut CallbackInfo, command: RichTextCommand) -> Update {
    let Some(d) = st.deck_mut() else {
        return Update::DoNothing;
    };
    let OpenDeck { flow, editor, .. } = d;
    let Some(session) = flow.as_mut() else {
        return Update::DoNothing;
    };
    let mut state = session.state().clone();
    let _ = state.apply_command(*info, command);
    let _ = session.report(editor, state, &object_word);
    // the undo that was asked for here is no key the text heard
    let _ = session.take_stepped();
    session.state().focus(*info);
    Update::RefreshDom
}

/// Undo (`back`) or Redo: the editor's step while it has one, else the deck's.
fn undo_or_redo(st: &mut AppState, info: &mut CallbackInfo, back: bool) -> Update {
    let editors = st
        .deck()
        .and_then(|d| d.flow.as_ref().filter(|s| s.is_newest(&d.editor)))
        .is_some_and(|s| if back { s.state().can_undo() } else { s.state().can_redo() });
    if editors {
        return edit(st, info, if back { RichTextCommand::Undo } else { RichTextCommand::Redo });
    }
    if let Some(ed) = st.editor_mut() {
        let _ = if back { ed.undo() } else { ed.redo() };
    }
    Update::RefreshDom
}

/// The document is scrolled to `reveal` once the window has been built again.
fn reveal_soon(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, reveal: Reveal) {
    let waits = st.flow_reveal.is_some();
    st.flow_reveal = Some((reveal, st.layouts, REVEAL_TRIES));
    // one timer for all of them: the newest reveal is the one that counts
    if waits {
        return;
    }
    let every = Duration::System(SystemTimeDiff::from_millis(REVEAL_MS));
    let timer = Timer::create(app.clone(), reveal_tick, info.get_system_time_fn()).with_delay(every.clone()).with_interval(every);
    info.add_timer(TimerId::unique(), timer);
}

/// The reveal that is due: its window has been built since it was asked for (`layouts` counts them) and has the node `there`. One that is not
/// is asked again at the next tick, a limited number of times.
fn due(slot: &mut Option<(Reveal, u64, u32)>, layouts: u64, there: impl Fn(&Reveal) -> bool) -> Option<Reveal> {
    let (reveal, asked, tries) = slot.take()?;
    if layouts != asked && there(&reveal) {
        return Some(reveal);
    }
    if tries > 0 {
        *slot = Some((reveal, asked, tries - 1));
    }
    None
}

extern "C" fn reveal_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let info = &mut info.callback_info;
    let node_of = |info: &CallbackInfo, block: usize| node_by_id(info, &format!("{HOST_ID}-{block}"));
    let (reveal, waits) = match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            let layouts = st.layouts;
            let reveal = due(&mut st.flow_reveal, layouts, |r| node_of(info, r.block).is_some());
            (reveal, st.flow_reveal.is_some())
        }
        None => (None, false),
    };
    if waits {
        return TimerCallbackReturn::continue_unchanged();
    }
    if let Some((reveal, node)) = reveal.and_then(|r| Some((r, node_of(info, r.block)?))) {
        if let Some(byte) = reveal.caret {
            let blocks = data.downcast_ref::<AppState>().map(|st| blocks_of(&st)).unwrap_or_default();
            let _ = caret_to(info, &blocks, reveal.block, byte);
        }
        let top = match reveal.top {
            Top::Stay => return TimerCallbackReturn::terminate_unchanged(),
            Top::Block(block) => node_of(info, block).unwrap_or(node),
            // the box round the document, with its margin
            Top::Start => node_by_id(info, HOST_ID)
                .and_then(|host| info.get_parent(host).into_option())
                .and_then(|column| info.get_parent(column).into_option())
                .unwrap_or(node),
        };
        info.scroll_node_into_view(top, ScrollIntoViewOptions::start());
    }
    TimerCallbackReturn::terminate_unchanged()
}

/// The blocks of the document as it is shown next.
fn shown_blocks(d: &OpenDeck) -> Option<Vec<FlowBlock>> {
    d.flow.as_ref().map(|s| s.blocks(&d.editor.deck))
}

/// The block that stands at the top of the view when slide `slide` is shown: the line before it, so that its labels are in sight too; `None`
/// for the first slide.
fn top_of_slide(blocks: &[FlowBlock], slide: usize) -> Option<usize> {
    let before = slide.checked_sub(1)?;
    blocks.iter().enumerate().filter(|(_, block)| **block == FlowBlock::Rule).nth(before).map(|(index, _)| index)
}

/// Shows slide `slide` in the flow: its first line at the top of the view. On a desktop the caret goes there too; on a phone it would bring
/// the keyboard over the text.
fn go_to_slide(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, slide: usize) {
    let phone = st.phone;
    if let Some(d) = st.deck_mut() {
        d.editor.go_to(slide);
        let blocks = shown_blocks(d).unwrap_or_default();
        let block = crate::flow::head_of_slide(&blocks, d.editor.current);
        let top = top_of_slide(&blocks, d.editor.current).map_or(Top::Start, Top::Block);
        reveal_soon(st, info, app, Reveal { block, top, caret: (!phone).then_some(0) });
    }
}

/// The flow comes on the screen: it starts at the deck's current slide.
pub fn show_current(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(slide) = st.editor().map(|ed| ed.current) else {
        return;
    };
    prepare(st);
    go_to_slide(st, info, app, slide);
}

/// After anything that may have brought another deck, or the flow itself, on the screen (an opened file, a closed deck, the way back from the
/// pages of File): the flow goes to the deck's current slide, and on a desktop the caret with it. A flow that was there already stays as it is.
pub fn arrive(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !is_shown(st) {
        st.flow_at = None;
        return;
    }
    let id = st.editor().map(|ed| ed.deck.id.clone());
    if st.flow_at != id {
        st.flow_at = id;
        // the editor of the deck that was here lets go of its text: the next one stands at the same place in the window
        if let Some(host) = node_by_id(info, HOST_ID) {
            info.reset_editor_content(host, false);
        }
        show_current(st, info, app);
    }
}

/// After the show: the flow is at the slide the show ended on.
pub fn show_after(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if is_shown(st) {
        show_current(st, info, app);
    }
}

/// Shows what a search found: the bubble of the object, or the first line of the slide that holds the words.
pub fn show_found(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, needle: &str) {
    if !is_shown(st) {
        return;
    }
    let Some(d) = st.deck_mut() else {
        return;
    };
    let slide = d.editor.current;
    let object = d.editor.selected_ids().first().copied();
    let block = shown_blocks(d).map_or(0, |blocks| found_block(&blocks, slide, object, needle));
    // the text placeholder a search selects on the canvas is no object of the flow
    if object.is_some_and(|id| d.editor.slide().element(id).is_some_and(|e| e.placeholder.is_some())) {
        d.editor.selection.clear();
    }
    reveal_soon(st, info, app, Reveal { block, top: Top::Block(block), caret: None });
}

/// The block a search goes to: in the blocks of `slide` the bubble of `object`, else the first text with `needle` in it, else the first block.
#[must_use]
pub(crate) fn found_block(blocks: &[FlowBlock], slide: usize, object: Option<u64>, needle: &str) -> usize {
    let needle = needle.to_lowercase();
    let mut at = 0;
    let mut first = None;
    let mut with_words = None;
    for (index, block) in blocks.iter().enumerate() {
        if *block == FlowBlock::Rule {
            at += 1;
            continue;
        }
        if at != slide {
            continue;
        }
        let _ = first.get_or_insert(index);
        match block {
            FlowBlock::Object { element, .. } if object == Some(*element) => return index,
            FlowBlock::Heading { paragraph, .. } | FlowBlock::Text(paragraph)
                if with_words.is_none() && !needle.is_empty() && paragraph.text().to_lowercase().contains(&needle) =>
            {
                with_words = Some(index);
            }
            _ => {}
        }
    }
    with_words.or(first).unwrap_or(0)
}

/// Selects object `element` in the flow: its slide is the current one, the bubble has its ring, the Format tab shows its options.
fn select_object(st: &mut AppState, element: u64) -> Update {
    let Some(ed) = st.editor_mut() else {
        return Update::DoNothing;
    };
    let Some(slide) = ed.deck.slides.iter().position(|s: &Slide| s.element(element).is_some()) else {
        return Update::DoNothing;
    };
    ed.go_to(slide);
    ed.selection.click(element);
    st.flow_bubble = true;
    if st.phone {
        st.insert_sheet = Some(Overflow::Object);
    } else {
        // the contextual tab stands after the others
        st.ribbon_tab = crate::app::TABS.len();
    }
    println!("AZSHOW_OBJECT {element}");
    Update::RefreshDom
}

/// The objects that were just put on the current slide stand in the text now, after the paragraph the caret is in. A caret in another slide
/// (a bubble was chosen) puts them after the title.
fn stand_in_text(st: &mut AppState, info: &CallbackInfo, elements: &[u64]) {
    let block = caret_block(info);
    let Some(d) = st.deck_mut() else {
        return;
    };
    let OpenDeck { flow, editor, .. } = d;
    let Some(session) = flow.as_mut() else {
        return;
    };
    let caret = block.unwrap_or(session.state().caret_block);
    let after = if session.slide_of(caret) == editor.current {
        caret
    } else {
        crate::flow::head_of_slide(&crate::flow_doc::from_rich(&session.state().doc), editor.current)
    };
    session.put_objects(editor, elements, after);
}

/// Puts an object that arrived later (a picture is read from its file first) into the text, when the deck it went to is the one the flow shows.
pub fn arrived(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, deck: usize, element: u64) {
    if deck == st.active && is_shown(st) {
        stand_in_text(st, info, &[element]);
        after_command(st, info, app);
    }
}

/// After a command changed the deck: the editor lets go of what it knows of the old text, as the document is made again.
pub fn after_command(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !is_shown(st) {
        return;
    }
    let stale = st.deck().is_some_and(|d| d.flow.as_ref().is_some_and(|s| s.is_stale(&d.editor.deck)));
    let Some(host) = node_by_id(info, HOST_ID).filter(|_| stale) else {
        return;
    };
    let was_in_text = info.get_focused_node().into_option() == Some(host);
    info.reset_editor_content(host, false);
    // the caret stays with the slide the person is at, or goes where the command itself takes it
    if let Some(d) = st.deck().filter(|_| was_in_text && !st.phone && st.flow_reveal.is_none()) {
        let block = crate::flow::head_of_slide(&shown_blocks(d).unwrap_or_default(), d.editor.current);
        reveal_soon(st, info, app, Reveal { block, top: Top::Stay, caret: Some(0) });
    }
}

/// Runs `cmd` where it means something else in the flow than on a slide; `None` for a command that is the same in both. What was typed is in the
/// deck already ([`sync`]), and the deck is not one that is still opening.
pub fn command(app: &RefAny, st: &mut AppState, cmd: &Command, info: &mut CallbackInfo) -> Option<Update> {
    use Command as C;

    if !is_shown(st) {
        return None;
    }
    let chosen = st.editor().is_some_and(|ed| !ed.selection.is_empty());
    // with an object chosen a command is the object's, as it is on the slide
    let editors = match cmd {
        _ if chosen => None,
        C::Bold => Some(RichTextCommand::ToggleFormat(RichFormat::Bold)),
        C::Italic => Some(RichTextCommand::ToggleFormat(RichFormat::Italic)),
        C::Underline => Some(RichTextCommand::ToggleFormat(RichFormat::Underline)),
        C::Strike => Some(RichTextCommand::ToggleFormat(RichFormat::Strike)),
        C::Bullets => Some(RichTextCommand::ToggleKind(RichBlockKind::Bullet(0))),
        C::Indent(d) => Some(if *d < 0 { RichTextCommand::Outdent } else { RichTextCommand::Indent }),
        C::Align(a) => Some(RichTextCommand::SetAlign(crate::text::rich_align(*a))),
        C::Cut => Some(RichTextCommand::Cut),
        C::Copy => Some(RichTextCommand::Copy),
        C::Paste if !object_is_newest(st, info) => Some(RichTextCommand::Paste),
        _ => None,
    };
    if let Some(command) = editors {
        if matches!(cmd, C::Cut | C::Copy) {
            if let Some(ed) = st.editor_mut() {
                ed.clipboard.clear();
            }
        }
        return Some(edit(st, info, command));
    }
    Some(match cmd {
        C::Undo => undo_or_redo(st, info, true),
        C::Redo => undo_or_redo(st, info, false),
        C::SelectAll => {
            if let Some(host) = node_by_id(info, HOST_ID) {
                info.set_focus(FocusTarget::Id(host));
                info.select_all_text(host);
            }
            Update::DoNothing
        }
        C::Delete if !chosen => {
            if let Some(host) = node_by_id(info, HOST_ID).filter(|_| info.has_any_selection()) {
                info.delete_backward(host);
            }
            Update::DoNothing
        }
        C::Duplicate if !chosen => Update::DoNothing,
        C::Paste | C::Duplicate => {
            let ed = st.editor_mut()?;
            if matches!(cmd, C::Paste) {
                ed.paste();
            } else {
                ed.duplicate();
            }
            let ids = ed.selected_ids();
            stand_in_text(st, info, &ids);
            Update::RefreshDom
        }
        C::Table | C::Chart(_) | C::Video => {
            let ed = st.editor_mut()?;
            let id = match cmd {
                C::Table => ed.insert_table(3, 3),
                C::Chart(kind) => ed.insert_chart(*kind),
                _ => ed.insert_video(""),
            };
            stand_in_text(st, info, &[id]);
            Update::RefreshDom
        }
        C::TextBox => {
            let ed = st.editor_mut()?;
            let _ = ed.insert_text_box();
            // it is typed in on the slide: here it is a bubble
            ed.stop_editing();
            Update::RefreshDom
        }
        C::NewSlide(layout) => {
            let ed = st.editor_mut()?;
            if !crate::limits::can_add_slides(ed.deck.slides.len(), 1) {
                st.message = t_args("azshow-too-many-slides", &[("count", Arg::from(crate::limits::MAX_SLIDES))]);
                return Some(Update::RefreshDom);
            }
            ed.new_slide(*layout);
            println!("AZSHOW_SLIDES {} {}", ed.deck.slides.len(), ed.current + 1);
            let slide = ed.current;
            go_to_slide(st, info, app, slide);
            Update::RefreshDom
        }
        C::GoToSlide(slide) => {
            go_to_slide(st, info, app, *slide);
            println!("AZSHOW_SLIDE {}", st.editor().map_or(1, |ed| ed.current + 1));
            Update::RefreshDom
        }
        C::SelectObject(element) => select_object(st, *element),
        C::ShowSlideOf(element) => {
            if let Some(ed) = st.editor_mut() {
                if let Some(slide) = ed.deck.slides.iter().position(|s| s.element(*element).is_some()) {
                    ed.go_to(slide);
                }
            }
            return command(app, st, &C::ShowOnSlide, info);
        }
        C::SlideSetting(slide, key) => {
            let ed = st.editor_mut()?;
            ed.go_to(*slide);
            let section = (ed.slide().id, ed.slide().section.clone().unwrap_or_default());
            if key == "section" {
                st.renaming_section = Some(section);
            } else {
                st.ribbon_tab = flow_labels::tab_of(key);
            }
            st.flow_bubble = true;
            Update::RefreshDom
        }
        C::ShowOnSlide => {
            st.view = View::Slides;
            crate::commands::remember_view(st, info, st.active);
            println!("AZSHOW_VIEW {}", st.view.label());
            Update::RefreshDom
        }
        // the size, the ink and the font of a text, the zoom and the previews are the slide's: the flow draws none of them
        C::Grow(_) | C::TextColor(_) | C::Font(_) if !chosen => {
            st.message = t("azshow-slides-only");
            Update::RefreshDom
        }
        C::Zoom(_)
        | C::ZoomFit
        | C::ToggleThumbs
        | C::PreviewTransition
        | C::PreviewBuild => {
            st.message = t("azshow-slides-only");
            Update::RefreshDom
        }
        _ => return None,
    })
}

/// Whether the format holds at the caret, for the buttons of the ribbon; `None` while the flow is not shown.
#[must_use]
pub fn has_format(st: &AppState, format: RichFormat) -> Option<bool> {
    let session = st.deck()?.flow.as_ref().filter(|_| is_shown(st))?;
    Some(session.state().is_current_format(format))
}

#[cfg(test)]
#[path = "flow_ui_test.rs"]
mod flow_ui_test;

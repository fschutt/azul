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
//! - The bubbles and the muted lines of a slide's settings are the blocks the editor built with the app's own content in them ([`dress`]):
//!   an image block is one unit the editor never writes into. A block kind of its own (`RichBlockKind::Object`) would let a bubble be cut and
//!   pasted with the text around it; until the engine has one, a bubble is cut and pasted as an object ([`Command::Cut`], [`Command::Paste`]).

use std::collections::HashMap;

use azul::{
    callbacks::{CallbackInfo, RefAny, RichTextEditorOnChangeCallbackType, TimerCallbackInfo, TimerCallbackReturn, Update},
    css::{EventFilter, FocusEventFilter, HoverEventFilter},
    dom::{AttributeType, Dom, DomId, DomNodeId, FocusTarget, ScrollIntoViewOptions, VirtualKeyCode},
    image::ImageRef,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{RichAlign, RichBlockKind, RichFormat, RichTextCommand, RichTextEditor, RichTextEditorState},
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

/// How long after a command its place in the document is scrolled to, ms: the new document is laid out by then.
const REVEAL_MS: u64 = 80;

/// Where the document goes once it is laid out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reveal {
    pub block: usize,
    /// The caret goes to the start of the block, and the keyboard with it.
    pub caret: bool,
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
    let Some(app) = app else {
        return chip;
    };
    clickable(chip.with_css("cursor: pointer;"), &spoken, command_data(app, Command::SelectObject(element.id)), on_command)
        .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), app.clone(), on_bubble_key)
}

/// The blocks the editor built, with what the app draws in them: the bubble of an object, the muted line of a setting, the hint of an empty
/// title.
fn dress(mut host: Dom, app: Option<&RefAny>, d: &OpenDeck, session: &FlowSession) -> Dom {
    let selected = &d.editor.selection;
    let elements: HashMap<u64, &Element> =
        d.editor.deck.slides.iter().flat_map(|s| s.elements.iter()).map(|e| (e.id, e)).collect();
    for (index, block) in session.state().doc.blocks.as_ref().iter().enumerate() {
        let Some(node) = host.children.get_mut(index) else {
            break;
        };
        match &block.kind {
            RichBlockKind::Image(image) => {
                let element = parse_object_src(image.src.as_str()).and_then(|(id, _)| elements.get(&id));
                if let Some(element) = element {
                    let small = element.object_kind().is_none();
                    node.children = vec![bubble(app, element, small, selected.contains(element.id), &d.media)].into();
                    // the small ones stand side by side
                    node.set_css(if small {
                        "display: inline-block; margin: 0px 8px 8px 0px;"
                    } else {
                        "display: flex; flex-direction: row;"
                    });
                }
            }
            RichBlockKind::Paragraph if matches!(mark_of(block), Mark::Setting(..) | Mark::Column) => {
                node.set_css("font-size: 13px; line-height: 20px; min-height: 20px; color: system:secondary-text;");
            }
            _ => {}
        }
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
    if !phone && live.is_some() {
        // a desktop types at once; on a phone the keyboard comes with the first tap
        host = host.with_attribute(AttributeType::Autofocus);
    }
    if let Some(app) = live {
        // after the editor's own: it has answered an undo key by then
        host = host
            .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyDown), app.clone(), on_flow_key)
            .with_callback(EventFilter::Focus(FocusEventFilter::VirtualKeyUp), app.clone(), on_flow_key_up)
            .with_callback(EventFilter::Hover(HoverEventFilter::Click), app.clone(), on_flow_click);
    }
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; flex-grow: 1; position: relative;");
    if is_untouched(session) {
        // it lies under the empty title and says where to write; the document over it is transparent and takes the tap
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

/// The editor's new state is the session's and the deck's.
fn take(st: &mut AppState, info: &mut CallbackInfo, state: RichTextEditorState) -> Update {
    let Some(d) = st.deck_mut() else {
        return Update::DoNothing;
    };
    let OpenDeck { flow, editor, .. } = d;
    let Some(session) = flow.as_mut() else {
        return Update::DoNothing;
    };
    let slides = editor.deck.slides.len();
    let edited = session.report(editor, state, &object_word);
    let had_choice = !editor.selection.is_empty();
    editor.selection.clear();
    let drawn = editor.deck.slides.len() != slides || edited.reloaded || had_choice;
    if edited.report.cut > 0 {
        st.message = t_args("azshow-too-many-slides", &[("count", Arg::from(crate::limits::MAX_SLIDES))]);
    } else if edited.report.text_cut > 0 {
        st.message = t_args("azshow-text-too-long", &[("count", Arg::from(crate::limits::MAX_OUTLINE_CHARS))]);
    }
    st.flow_titles |= edited.titles;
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
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    if st.is_frozen() {
        return Update::RefreshDom;
    }
    take(st, &mut info, state)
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

/// A key was let go in the text (one on a bubble is the bubble's): the caret may be somewhere else.
extern "C" fn on_flow_key_up(mut data: RefAny, info: CallbackInfo) -> Update {
    let in_text = node_by_id(&info, HOST_ID).is_some_and(|host| info.get_focused_node().into_option() == Some(host));
    match data.downcast_mut::<AppState>() {
        Some(mut st) if in_text => caret_moved(&mut st, &info),
        _ => Update::DoNothing,
    }
}

/// A click in the text. One on a bubble is the bubble's, which has answered it.
extern "C" fn on_flow_click(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(mut st) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    if core::mem::take(&mut st.flow_bubble) {
        return Update::DoNothing;
    }
    caret_moved(&mut st, &info)
}

/// The caret is in the text: a bubble that was chosen is not any more, and the slide of the caret is the current one.
fn caret_moved(st: &mut AppState, info: &CallbackInfo) -> Update {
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
    st.flow_reveal = Some(reveal);
    let timer = Timer::create(app.clone(), reveal_tick, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(REVEAL_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn reveal_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let reveal = data.downcast_mut::<AppState>().and_then(|mut st| st.flow_reveal.take());
    let info = &mut info.callback_info;
    if let Some((reveal, node)) = reveal.and_then(|r| Some((r, node_by_id(info, &format!("{HOST_ID}-{}", r.block))?))) {
        if let Some(host) = node_by_id(info, HOST_ID).filter(|_| reveal.caret) {
            info.set_focus(FocusTarget::Id(host));
            let mut leaf = node;
            while let Some(child) = info.get_first_child(leaf).into_option() {
                leaf = child;
            }
            info.move_cursor_to_document_start(leaf, false);
        }
        info.scroll_node_into_view(node, if reveal.caret { ScrollIntoViewOptions::default() } else { ScrollIntoViewOptions::start() });
    }
    TimerCallbackReturn::terminate_unchanged()
}

/// The blocks of the document as it is shown next.
fn shown_blocks(d: &OpenDeck) -> Option<Vec<FlowBlock>> {
    d.flow.as_ref().map(|s| s.blocks(&d.editor.deck))
}

/// Shows slide `slide` in the flow: its first line at the top of the view. On a desktop the caret goes there too; on a phone it would bring
/// the keyboard over the text.
fn go_to_slide(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, slide: usize) {
    let phone = st.phone;
    if let Some(d) = st.deck_mut() {
        d.editor.go_to(slide);
        let block = shown_blocks(d).map_or(0, |blocks| crate::flow::head_of_slide(&blocks, d.editor.current));
        reveal_soon(st, info, app, Reveal { block, caret: !phone });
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
    reveal_soon(st, info, app, Reveal { block, caret: false });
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
    let is_object = ed.slide().element(element).is_some_and(|e| e.object_kind().is_some());
    st.flow_bubble = true;
    if st.phone {
        st.insert_sheet = Some(if is_object { Overflow::Object } else { Overflow::Drawing });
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
pub fn arrived(st: &mut AppState, info: &mut CallbackInfo, deck: usize, element: u64) {
    if deck == st.active && is_shown(st) {
        stand_in_text(st, info, &[element]);
        after_command(st, info);
    }
}

/// After a command changed the deck: the editor lets go of what it knows of the old text, as the document is made again.
pub fn after_command(st: &AppState, info: &mut CallbackInfo) {
    if !is_shown(st) {
        return;
    }
    let stale = st.deck().is_some_and(|d| d.flow.as_ref().is_some_and(|s| s.is_stale(&d.editor.deck)));
    if let Some(host) = node_by_id(info, HOST_ID).filter(|_| stale) {
        info.reset_editor_content(host, false);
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

//! The FLOW editor the writing apps share (feature `azul`): AzWriter's text and AzNotes' page.
//!
//! A writing app has no Preview and no list inside its main view: the text flows like a mobile
//! Markdown editor, and the sidebar's collapsed rail carries the formatting a person needs while
//! writing (bold, the size, undo ...) at the lower-left corner, where the thumb of a
//! right-handed user holding the phone upright reaches. This module is the one place that
//! builds both, so the two apps do not:
//!
//! - [`canvas`]: the scroller the page flows in. The app builds the editing host itself (its id,
//!   its change callback, its links and images: `RichTextEditor::page_doms` or `dom`) and hands
//!   it in; the canvas gives it the column ([`FlowOptions`]: a measure, margins, the room the
//!   keyboard leaves), the blank page's placeholder and the keyboard on mount. A pan scrolls the
//!   page, a tap places the caret and raises the soft keyboard (the engine's contenteditable
//!   focus does that, as the code view's tap does); this module adds nothing to the gesture.
//! - [`quick_access`]: the rail's formatting buttons ([`Quick`]) with the caret's state (a bold
//!   run lights Bold, a list item lights Bullets), the swatch-less toggles of a writing app, in
//!   the order the app names (the LAST is the nearest to the thumb; [`WRITER_QUICK`] is the
//!   default list). Their tags are below [`TAG_LIMIT`]: an app appends buttons of its own from
//!   there on.
//! - [`quick_commands`] and [`run`]: what a tap on such a button does to the document, as the
//!   editor's own commands, applied to the state the app keeps, the focus handed back to the text.
//!
//! The app owns every state: the editor state, which quick buttons it shows, where its
//! document is. Nothing here keeps one.

use azul::{
    callbacks::{CallbackInfo, CallbackType, RefAny, Update},
    css::{ColorU, EventFilter, HoverEventFilter},
    dom::{AttributeType, Dom},
    option::OptionColorU,
    str::String as AzString,
    widgets::{
        RichAlign, RichBlockKind, RichCheck, RichFormat, RichTextCommand, RichTextEditorState,
        Sidebar, SidebarQuickAction, SidebarQuickState, SidebarToolPlace,
    },
};

use crate::l10n::label;
pub use crate::flow_rules::{
    heading_target, next_in, step_size, FlowOptions, FlowPaper, Quick, BODY_HALF_POINTS, DEFAULT_MEASURE,
    HIGHLIGHTS, INKS, QUICK_ALL, SIZES_HALF_POINTS, TAG_LIMIT, WRITER_QUICK,
};

/// The page the text flows on: `page` (the editing host the app built) inside the page's box
/// inside the scroller. A blank document's host carries the app's words as its `placeholder`: the engine
/// draws them where the first letter will stand, without a node of their own, and hides them as soon as
/// the text has the keyboard. The text takes the keyboard on mount only where
/// [`FlowOptions::autofocus`] says.
#[must_use]
pub fn canvas(page: Dom, o: &FlowOptions) -> Dom {
    canvas_pages(vec![page], o)
}

/// [`canvas`] for a document of several pages (the print layout's sheets): one box per page in
/// the one scroller. The first page takes the keyboard when `autofocus` says so, and carries the
/// placeholder of a blank document.
#[must_use]
pub fn canvas_pages(pages: Vec<Dom>, o: &FlowOptions) -> Dom {
    build_pages(pages, o, None)
}

/// [`canvas_pages`] where a click anywhere on a sheet, its margins included, runs `callback`. The callback gets the data `data_of` gives for
/// the sheet's index. A read-only preview of the sheets uses it.
#[must_use]
pub fn canvas_pages_clickable(
    pages: Vec<Dom>,
    o: &FlowOptions,
    data_of: &dyn Fn(usize) -> RefAny,
    callback: CallbackType,
) -> Dom {
    build_pages(pages, o, Some((data_of, callback)))
}

/// What a click on a sheet runs: the data of a sheet by its index, and the callback.
type SheetTap<'a> = (&'a dyn Fn(usize) -> RefAny, CallbackType);

fn build_pages(pages: Vec<Dom>, o: &FlowOptions, tap: Option<SheetTap<'_>>) -> Dom {
    let mut scroller = Dom::create_div().with_css(o.scroller_css());
    for (index, page) in pages.into_iter().enumerate() {
        let page = if o.autofocus && index == 0 {
            page.with_attribute(AttributeType::Autofocus)
        } else {
            page
        };
        let page = if index == 0 && o.blank && !o.placeholder.is_empty() {
            page.with_attribute(AttributeType::Placeholder(o.placeholder.clone().into()))
        } else {
            page
        };
        let mut paper = Dom::create_div().with_css(o.paper_css());
        if !o.paper_class.is_empty() {
            paper = paper.with_class(o.paper_class.clone());
        }
        if let Some((data_of, callback)) = tap {
            paper = paper.with_callback(EventFilter::Hover(HoverEventFilter::Click), data_of(index), callback);
        }
        paper.add_child(page);
        scroller.add_child(paper);
    }
    if o.dom_id.is_empty() {
        scroller
    } else {
        scroller.with_id(o.dom_id.clone())
    }
}

/// A colour of the document as the plain `(red, green, blue)` the cycles hold.
fn rgb_of(color: OptionColorU) -> Option<(u8, u8, u8)> {
    color.into_option().map(|c| (c.r, c.g, c.b))
}

/// The plain `(red, green, blue)` of a cycle as the colour the editor takes (`None`: no colour of its own).
fn color_of(rgb: Option<(u8, u8, u8)>) -> OptionColorU {
    match rgb {
        Some((r, g, b)) => OptionColorU::Some(ColorU::rgb(r, g, b)),
        None => OptionColorU::None,
    }
}

/// The colour bar under a quick button's icon: the ink or the marker the text under the caret has; `None` for every other button and
/// for text that has none.
fn quick_swatch(quick: Quick, editor: Option<&RichTextEditorState>) -> Option<ColorU> {
    let font = editor?.current_font();
    match quick {
        Quick::FontColor => font.color.into_option(),
        Quick::Highlight => font.highlight.into_option(),
        _ => None,
    }
}

fn on_off(on: bool) -> SidebarQuickState {
    if on {
        SidebarQuickState::On
    } else {
        SidebarQuickState::Off
    }
}

fn plain_if(enabled: bool) -> SidebarQuickState {
    if enabled {
        SidebarQuickState::Plain
    } else {
        SidebarQuickState::Disabled
    }
}

/// The alignment of the line the caret is in.
fn current_align(editor: &RichTextEditorState) -> RichAlign {
    editor.doc.blocks.as_slice().get(editor.caret_block).map_or(RichAlign::Left, |block| block.align)
}

/// The state of a button for the caret in `editor`: a toggle shows what the text under the caret
/// is, undo and redo wait for something to undo, and with no document open everything is
/// disabled.
#[must_use]
pub fn quick_state(quick: Quick, editor: Option<&RichTextEditorState>) -> SidebarQuickState {
    let Some(editor) = editor else {
        return SidebarQuickState::Disabled;
    };
    match quick {
        Quick::Undo => plain_if(editor.can_undo()),
        Quick::Redo => plain_if(editor.can_redo()),
        Quick::Bold => on_off(editor.is_current_format(RichFormat::Bold)),
        Quick::Italic => on_off(editor.is_current_format(RichFormat::Italic)),
        Quick::Underline => on_off(editor.is_current_format(RichFormat::Underline)),
        Quick::Strike => on_off(editor.is_current_format(RichFormat::Strike)),
        Quick::Code => on_off(editor.is_current_format(RichFormat::Code)),
        Quick::Bullets => on_off(editor.is_current_kind(RichBlockKind::Bullet(0))),
        Quick::Numbers => on_off(editor.is_current_kind(RichBlockKind::Numbered(0))),
        Quick::Checklist => on_off(editor.is_current_kind(RichBlockKind::Check(RichCheck {
            indent: 0,
            checked: false,
        }))),
        Quick::Heading => on_off(matches!(editor.current_kind(), RichBlockKind::Heading(_))),
        Quick::Quote => on_off(editor.is_current_quoted()),
        Quick::FontColor => on_off(editor.current_font().color.into_option().is_some()),
        Quick::Highlight => on_off(editor.current_font().highlight.into_option().is_some()),
        Quick::Heading1 => on_off(editor.is_current_kind(RichBlockKind::Heading(1))),
        Quick::Heading2 => on_off(editor.is_current_kind(RichBlockKind::Heading(2))),
        Quick::Heading3 => on_off(editor.is_current_kind(RichBlockKind::Heading(3))),
        Quick::CodeBlock => on_off(matches!(editor.current_kind(), RichBlockKind::Code(_))),
        Quick::AlignLeft => on_off(current_align(editor) == RichAlign::Left),
        Quick::AlignCenter => on_off(current_align(editor) == RichAlign::Center),
        Quick::AlignRight => on_off(current_align(editor) == RichAlign::Right),
        Quick::AlignJustify => on_off(current_align(editor) == RichAlign::Justify),
        Quick::SizeDown
        | Quick::SizeUp
        | Quick::Outdent
        | Quick::Indent
        | Quick::Paste
        | Quick::Cut
        | Quick::Copy
        | Quick::Rule => SidebarQuickState::Plain,
    }
}

/// The rail's quick-access buttons for `set`, in that order (the app puts the most used LAST),
/// each with the state the caret in `editor` gives it. `None`: no document is open.
#[must_use]
pub fn quick_access(editor: Option<&RichTextEditorState>, set: &[Quick]) -> Vec<SidebarQuickAction> {
    set.iter()
        .map(|quick| {
            let action = SidebarQuickAction::create(label(quick.key()), quick.icon())
                .with_tag(quick.tag())
                .with_state(quick_state(*quick, editor));
            // the colour bar under the icon of the ink and the marker: the colour the text under the caret has
            match quick_swatch(*quick, editor) {
                Some(swatch) => action.with_swatch(swatch),
                None => action,
            }
        })
        .collect()
}

/// The tools of a phone's rail with Redo behind Undo once there is a step to do again (`redo`: its state). Behind it, so that Undo does not
/// move under the finger that taps it.
#[must_use]
pub fn with_redo(tools: &[Quick], redo: SidebarQuickState) -> Vec<Quick> {
    let there = redo != SidebarQuickState::Disabled;
    tools.iter().flat_map(|tool| [Some(*tool), (there && *tool == Quick::Undo).then_some(Quick::Redo)]).flatten().collect()
}

/// The sidebar with Undo as the last tool of a phone's bar, and Redo in its drawer: nothing else on a phone's screen takes a slip back, and
/// a phone has no keys for it. Undo keeps its slot whether or not there is a step to do again, so that a second tap never lands on Redo. A
/// desktop has both in the ribbon. `state`: what the buttons show.
#[must_use]
pub fn rail_with_undo(sidebar: Sidebar, phone: bool, state: impl Fn(Quick) -> SidebarQuickState) -> Sidebar {
    if !phone {
        return sidebar;
    }
    let mut buttons = sidebar.quick_access.as_slice().to_vec();
    let places = [(Quick::Redo, SidebarToolPlace::Zone), (Quick::Undo, SidebarToolPlace::Rail)];
    buttons.extend(places.into_iter().map(|(tool, place)| {
        SidebarQuickAction::create(label(tool.key()), tool.icon()).with_tag(tool.tag()).with_state(state(tool)).with_place(place)
    }));
    sidebar.with_quick_access(buttons)
}

/// The editor commands a tap on `quick` runs on the document in `editor`. The size buttons step
/// through Word's sizes from the size under the caret; Heading cycles paragraph, 1, 2, 3 and back.
#[must_use]
pub fn quick_commands(quick: Quick, editor: &RichTextEditorState) -> Vec<RichTextCommand> {
    let toggle = |format| vec![RichTextCommand::ToggleFormat(format)];
    let kind = |kind| vec![RichTextCommand::ToggleKind(kind)];
    match quick {
        Quick::Undo => vec![RichTextCommand::Undo],
        Quick::Redo => vec![RichTextCommand::Redo],
        Quick::Bold => toggle(RichFormat::Bold),
        Quick::Italic => toggle(RichFormat::Italic),
        Quick::Underline => toggle(RichFormat::Underline),
        Quick::Strike => toggle(RichFormat::Strike),
        Quick::Code => toggle(RichFormat::Code),
        Quick::SizeDown => vec![RichTextCommand::SetFontSize(step_size(editor.current_font().half_points, false))],
        Quick::SizeUp => vec![RichTextCommand::SetFontSize(step_size(editor.current_font().half_points, true))],
        Quick::Bullets => kind(RichBlockKind::Bullet(0)),
        Quick::Numbers => kind(RichBlockKind::Numbered(0)),
        Quick::Checklist => kind(RichBlockKind::Check(RichCheck { indent: 0, checked: false })),
        Quick::Heading => {
            let level = match editor.current_kind() {
                RichBlockKind::Heading(level) => Some(level),
                _ => None,
            };
            kind(RichBlockKind::Heading(heading_target(level)))
        }
        Quick::Quote => vec![RichTextCommand::ToggleQuote],
        Quick::Outdent => vec![RichTextCommand::Outdent],
        Quick::Indent => vec![RichTextCommand::Indent],
        Quick::FontColor => vec![RichTextCommand::SetFontColor(color_of(next_in(
            &INKS,
            rgb_of(editor.current_font().color),
        )))],
        Quick::Highlight => vec![RichTextCommand::SetHighlight(color_of(next_in(
            &HIGHLIGHTS,
            rgb_of(editor.current_font().highlight),
        )))],
        Quick::Paste => vec![RichTextCommand::Paste],
        Quick::Cut => vec![RichTextCommand::Cut],
        Quick::Copy => vec![RichTextCommand::Copy],
        Quick::Heading1 => kind(RichBlockKind::Heading(1)),
        Quick::Heading2 => kind(RichBlockKind::Heading(2)),
        Quick::Heading3 => kind(RichBlockKind::Heading(3)),
        Quick::AlignLeft => vec![RichTextCommand::SetAlign(RichAlign::Left)],
        Quick::AlignCenter => vec![RichTextCommand::SetAlign(RichAlign::Center)],
        Quick::AlignRight => vec![RichTextCommand::SetAlign(RichAlign::Right)],
        Quick::AlignJustify => vec![RichTextCommand::SetAlign(RichAlign::Justify)],
        Quick::CodeBlock => kind(RichBlockKind::Code(AzString::from_const_str(""))),
        Quick::Rule => vec![RichTextCommand::InsertRule],
    }
}

/// A tool was pressed, wherever it stands: it does its work on the text in `editor`. `true` when the document changed.
pub fn press(editor: &mut RichTextEditorState, info: &mut CallbackInfo, tool: Quick) -> bool {
    let commands = quick_commands(tool, editor);
    run(editor, info, commands)
}

/// What an app answers when the editor reports its text, `before` as the app kept it and `after` as it is now: the window is built again when a
/// tool shows something else (there is a step to take back, the caret stands in bold text), and stays as it is while a person types on.
#[must_use]
pub fn after_change(before: &RichTextEditorState, after: &RichTextEditorState) -> Update {
    let same = QUICK_ALL.iter().all(|tool| quick_state(*tool, Some(before)) == quick_state(*tool, Some(after)));
    if same {
        Update::DoNothing
    } else {
        Update::RefreshDom
    }
}

/// Whether `command` leaves the text as it is. Example: a person reads a document that only its host may change, and Copy still works there.
#[must_use]
pub const fn leaves_the_text(command: &RichTextCommand) -> bool {
    matches!(command, RichTextCommand::Copy)
}

/// Applies `commands` to the document in `editor`. `true` when the document changed: the app then asks for a new page. The editor works
/// on the caret and the selection as they were before the button took the focus, and puts all three back by itself. The caller must have folded
/// what was typed and not reported yet into `editor` first (`RichTextEditorState::sync`).
pub fn run(editor: &mut RichTextEditorState, info: &mut CallbackInfo, commands: Vec<RichTextCommand>) -> bool {
    let before = editor.revision;
    for command in commands {
        let _ = editor.apply_command(*info, command);
    }
    editor.revision != before
}

/// The caret's place, `(block, byte)`, as the editor last saw it.
#[must_use]
pub fn caret(editor: &RichTextEditorState) -> (usize, usize) {
    (editor.caret_block, editor.caret_byte)
}

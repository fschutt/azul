//! Rich-text editor widget: ONE editor for AzNotes, AzMail's compose window
//! and AzWriter.
//!
//! The document is a [`RichTextDoc`] (`widgets::rich_text`): a flat list of
//! blocks, each a list of styled runs. The editor renders it as ONE
//! `contenteditable` host whose children are the blocks (one element per
//! block) and whose blocks' children are the runs (one node per run: a bare
//! text node for plain text, a `span` / an `a` with the run's formats
//! otherwise), so the engine's child-index paths ARE model indices:
//! `[block]` from the host, `[block, run]` below it (`[block, row, cell]` in a
//! table). A check item's box is the one extra child, an island AFTER the
//! runs (`contenteditable=false`, absolutely placed), so the runs keep their
//! indices; so are the handles of a table's cells (`table_handles`): the
//! borders to drag and the `+` that add a row or a column.
//!
//! The engine edits, the editor follows (the engine's "Path 2" contract):
//! - typing: `TextChanged` -> `get_unsynced_text_edits` (each block's text as
//!   the user sees it) -> [`RichTextDoc::sync_block_text`] (the runs keep
//!   their formats; typing continues the format on the left) -> ack the
//!   revision; no rebuild. A Markdown shortcut typed at a block's start
//!   (`# `, `- `, `1. `, `[ ] `, `> `, ` ``` `) changes the block.
//! - Enter / Backspace at a block's start / a delete or paste across blocks:
//!   `DocumentEdit` -> the split / merge / replace applied to the model ->
//!   acknowledged (WITHOUT an inverse: the editor's history is the only one)
//!   -> rebuild; the engine puts the caret at the edit's resume point.
//! - the keys the browser model leaves to an editor: Ctrl/Cmd+B / I / U over
//!   a selection, Ctrl/Cmd+Shift+X (strike), Ctrl/Cmd+E (code), Ctrl/Cmd+0..3
//!   (paragraph, headings), Ctrl/Cmd+Shift+7 / 8 / 9 (lists, checks),
//!   Ctrl/Cmd+Enter (tick), Enter in a code block, Enter on an empty list item
//!   or quoted line, Backspace at a list item's / heading's / quote's start,
//!   Tab / Shift+Tab in a list, and Ctrl/Cmd+Z / Shift+Z / Y: the editor's
//!   ONE history (the engine's text undo is only the keys' default action,
//!   cancelled).
//!
//! The app owns the [`RichTextEditorState`] (the document, its ONE undo
//! history, the typing style, where the caret was): it builds the editor
//! from it, and stores what [`RichTextEditor::with_on_change`] hands back
//! after every change. Its own toolbar or ribbon runs commands on the state
//! it keeps ([`RichTextEditorState::apply_command`]); the editor's optional
//! built-in toolbar ([`RichTextToolbar`]) runs the same commands.
//!
//! Key types: [`RichTextEditor`], [`RichTextEditorState`],
//! [`RichTextCommand`], [`RichTextToolbar`].

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    callbacks::{FocusTarget, Update},
    dom::{AttributeNameValue, AttributeType, Dom, DomId, DomNodeId, EventFilter, HoverEventFilter},
    events::{FocusEventFilter, TextFormat},
    refany::RefAny,
    resources::ImageRef,
    selection::{DocumentSelectionSpan, SelectionOwner},
    styled_dom::NodeHierarchyItemId,
    window::VirtualKeyCode,
};
use azul_css::{
    dynamic_selector::CssPropertyWithConditions, impl_option, impl_vec,
    impl_vec_clone, impl_vec_debug, impl_vec_eq, impl_vec_mut, impl_vec_partialeq,
    props::basic::color::{ColorU, OptionColorU},
    AzString, OptionString,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    left_editing::{BlockPlace, PlacedCarets},
    managers::selection::ClipboardContent,
    widgets::rich_text::{
        doc::{
            typed_shortcut, PastedBlock, RichAlign, RichBlock, RichBlockKind, RichCheck, RichFont, RichFormat,
            RichFormats, RichImage, RichRun, RichTable, RichTextDoc,
        },
        history::{RichEditGroup, RichTextHistory},
        html as rich_html, objects as rich_objects,
        together::{both_of, place_after, place_with_text},
    },
};

/// The DOM id the editing host carries unless the app names another
/// ([`RichTextEditor::with_id`]).
pub const DEFAULT_HOST_ID: &str = "az-rich-text";

/// The class of the editor's outer frame.
pub const RICH_TEXT_EDITOR_CLASS: &str = "__azul-native-rich-text-editor";
/// The class of the built-in toolbar strip.
pub const RICH_TEXT_TOOLBAR_CLASS: &str = "__azul-native-rich-text-editor-toolbar";
/// The class of the page the host sits on.
pub const RICH_TEXT_PAGE_CLASS: &str = "__azul-native-rich-text-editor-page";
/// The class of the editing host.
pub const RICH_TEXT_HOST_CLASS: &str = "__azul-native-rich-text-editor-host";

// ==== The state the app keeps ====

/// Pending character formats and font applied to text inserted at a collapsed caret (e.g. after toggling bold or picking a font size with an empty selection).
///
/// - Retained while typing continues at the last insertion end and cleared by any other action.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RichTypingStyle {
    /// The block the caret is in.
    pub block: usize,
    /// The caret's byte in the block's text.
    pub at: usize,
    /// Pending inline formatting toggled on for newly typed characters.
    pub formats: RichFormats,
    /// The family and size typed text takes (the run's own, unless picked).
    pub font: RichFont,
}

impl_option!(
    RichTypingStyle,
    OptionRichTypingStyle,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

/// Everything an editor remembers between builds - the app keeps it (and
/// stores what `on_change` hands back).
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichTextEditorState {
    /// The document.
    pub doc: RichTextDoc,
    /// The one undo / redo history (typing, structure, formats).
    pub history: RichTextHistory,
    /// The DOM id of the editing host (unique in its window).
    pub host_id: AzString,
    /// The block the caret was last seen in (a toolbar button's target when
    /// the button took the focus).
    pub caret_block: usize,
    /// The caret's byte in that block's text.
    pub caret_byte: usize,
    /// Counts the changes: an app can tell whether anything changed since
    /// it last saved.
    pub revision: u64,
    /// The typing style at the caret, if a format was toggled there.
    pub typing: OptionRichTypingStyle,
    /// Names the document this state was made for; a copy of the state keeps it. Two documents with the same
    /// text are two: what was typed, selected or pressed in one never changes the other, and an editor that
    /// is given the state of another one starts over at its top.
    pub document: u64,
    /// Names the caret of the last letter that was typed. A caret that was placed anew, by a click or by coming back to the text, begins a step of the undo, also where the last one ended.
    pub caret_id: u64,
}

// The numbers of the documents the editors of the process were made for. Process-wide on purpose, as the ids of
// selections are: a state is made without a window to ask, and two of them may be shown in the same one.
static NEXT_DOCUMENT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);

fn new_document() -> u64 {
    NEXT_DOCUMENT.fetch_add(1, core::sync::atomic::Ordering::Relaxed)
}

impl Default for RichTextEditorState {
    fn default() -> Self {
        Self::create(RichTextDoc::create())
    }
}

/// A command the editor runs on its document: a toolbar button, a ribbon,
/// a shortcut.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichTextCommand {
    /// Over the selection: set when a part lacks it, else clear. At a caret:
    /// the typing style of what is typed next.
    ToggleFormat(RichFormat),
    /// The target blocks become this kind, or paragraphs again when the
    /// first already is one of that family (a list item keeps its indent).
    ToggleKind(RichBlockKind),
    /// The target blocks are quoted, or unquoted when the first is quoted.
    ToggleQuote,
    /// List items one level deeper.
    Indent,
    /// List items one level up (out of the list at level 0).
    Outdent,
    /// Changes horizontal alignment on blocks overlapping the current selection.
    SetAlign(RichAlign),
    /// A horizontal rule after the caret's block (and an empty paragraph
    /// for the caret).
    InsertRule,
    /// A page break after the caret's block.
    InsertPageBreak,
    /// Inserts an inline/block image at the caret position.
    InsertImage(RichImage),
    /// Inserts a table of dimensions `rows x columns` at the caret position.
    InsertTable(RichTableSize),
    /// Turns the current selection into a link to this URL, or inserts the URL at the caret as a link when the selection is empty.
    SetLink(AzString),
    /// The selection (or the link under the caret) is a link no more.
    RemoveLink,
    /// Ticks or unticks the caret's check item.
    ToggleCheck,
    /// Undoes the most recent edit in history.
    Undo,
    /// Re-applies the most recently undone edit.
    Redo,
    /// The selection takes this font family (`None`: the editor's own); at
    /// a caret, the text typed next.
    SetFontFamily(OptionString),
    /// The selection takes this size in half points (22 is 11 pt; 0 is the
    /// editor's body size); at a caret, the text typed next.
    SetFontSize(u16),
    /// The selection goes to the clipboard and out of the document.
    Cut,
    /// The selection goes to the clipboard.
    Copy,
    /// The clipboard's content replaces the selection (or goes in at the
    /// caret), as Ctrl/Cmd+V does.
    Paste,
    /// The selection takes this ink (`None`: the editor's own); at a caret,
    /// the text typed next.
    SetFontColor(OptionColorU),
    /// The selection gets this highlight behind it (`None`: none); at a
    /// caret, the text typed next.
    SetHighlight(OptionColorU),
}

/// The size of a new table.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RichTableSize {
    /// Number of rows to insert (including header row).
    pub rows: usize,
    /// Number of columns to insert.
    pub columns: usize,
}

/// A selected range of one block's text (bytes `start..end`): what
/// `RichTextEditorState::get_selection` hands an app that acts on the
/// selection after its own UI took the focus (a link sheet).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RichTextSpan {
    /// Zero-based block index inside `RichTextDoc::blocks`.
    pub block: usize,
    /// Inclusive byte offset within the block's concatenated plain text.
    pub start: usize,
    /// Exclusive byte offset within the block's concatenated plain text.
    pub end: usize,
}

impl_option!(
    RichTextSpan,
    OptionRichTextSpan,
    [Debug, Clone, Copy, PartialEq, Eq]
);
impl_vec!(
    RichTextSpan,
    RichTextSpanVec,
    RichTextSpanVecDestructor,
    RichTextSpanVecDestructorType,
    RichTextSpanVecSlice,
    OptionRichTextSpan
);
impl_vec_clone!(RichTextSpan, RichTextSpanVec, RichTextSpanVecDestructor);
impl_vec_debug!(RichTextSpan, RichTextSpanVec);
impl_vec_partialeq!(RichTextSpan, RichTextSpanVec);
impl_vec_eq!(RichTextSpan, RichTextSpanVec);

/// Where another person is in the document of an editor (`RichTextEditorState::show_people`): their caret, and
/// what they have selected from the anchor up to it.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichPerson {
    /// Who it is: an id of the app's own for every place where the document is open. `SelectionOwner::LOCAL` is this window's own keyboard.
    pub owner: SelectionOwner,
    /// What the tooltip on their caret says.
    pub name: AzString,
    /// The colour of their caret and of what they have selected.
    pub color: ColorU,
    /// The block their caret is in.
    pub caret_block: usize,
    /// The byte of that block's text the caret stands in front of.
    pub caret_byte: usize,
    /// The block their selection begins in: the caret's block when nothing is selected.
    pub anchor_block: usize,
    /// The byte of that block's text the selection begins at: the caret's byte when nothing is selected.
    pub anchor_byte: usize,
}

impl_option!(
    RichPerson,
    OptionRichPerson,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);
impl_vec!(
    RichPerson,
    RichPersonVec,
    RichPersonVecDestructor,
    RichPersonVecDestructorType,
    RichPersonVecSlice,
    OptionRichPerson
);
impl_vec_clone!(RichPerson, RichPersonVec, RichPersonVecDestructor);
impl_vec_debug!(RichPerson, RichPersonVec);
impl_vec_partialeq!(RichPerson, RichPersonVec);
impl_vec_eq!(RichPerson, RichPersonVec);

impl RichPerson {
    /// A person whose caret stands in front of byte `byte` of block `block`, with nothing selected and a colour made from `owner`, the same in every window.
    ///
    /// # Arguments
    ///
    /// * `owner` - Who it is (`SelectionOwner`).
    /// * `name` - What the tooltip on the caret says.
    /// * `block` - Zero-based block index inside `RichTextDoc::blocks`.
    /// * `byte` - Byte offset within the block's plain text.
    #[must_use]
    pub const fn create(owner: SelectionOwner, name: AzString, block: usize, byte: usize) -> Self {
        Self {
            owner,
            name,
            color: crate::managers::text_edit::seat_owner_color(owner.high ^ owner.low),
            caret_block: block,
            caret_byte: byte,
            anchor_block: block,
            anchor_byte: byte,
        }
    }
}
impl_vec_mut!(RichTextSpan, RichTextSpanVec);

/// Start location of a paginated document page: a block index and starting byte offset (`0` for the start of the block).
///
/// - When starting mid-block, this page displays the tail while the preceding page ends with the head.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct RichPageStart {
    /// The block's index in the document.
    pub block: u32,
    /// The byte of the block's text the page starts at.
    pub byte: u32,
}

impl RichPageStart {
    /// A page starting at byte `byte` of block `block`.
    ///
    /// # Arguments
    ///
    /// * `block` - Block value as `u32` (for example `0` or `1`).
    /// * `byte` - Byte value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A newly constructed `RichPageStart` instance ready for configuration or use.
    #[must_use]
    pub const fn create(block: u32, byte: u32) -> Self {
        Self { block, byte }
    }
}

impl_option!(
    RichPageStart,
    OptionRichPageStart,
    [Debug, Clone, Copy, PartialEq, Eq]
);
impl_vec!(
    RichPageStart,
    RichPageStartVec,
    RichPageStartVecDestructor,
    RichPageStartVecDestructorType,
    RichPageStartVecSlice,
    OptionRichPageStart
);
impl_vec_clone!(RichPageStart, RichPageStartVec, RichPageStartVecDestructor);
impl_vec_debug!(RichPageStart, RichPageStartVec);
impl_vec_partialeq!(RichPageStart, RichPageStartVec);
impl_vec_eq!(RichPageStart, RichPageStartVec);
impl_vec_mut!(RichPageStart, RichPageStartVec);

/// Which groups of buttons the built-in toolbar shows (none by default:
/// apps with a ribbon or their own toolbar run `RichTextCommand`s).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct RichTextToolbar {
    /// Bold, italic, underline, strikethrough, inline code.
    pub formats: bool,
    /// Heading 1 - 3.
    pub headings: bool,
    /// Bullets, numbering, check items.
    pub lists: bool,
    /// Quote, code block, horizontal rule.
    pub blocks: bool,
    /// Indent, outdent.
    pub indent: bool,
    /// Left, center, right, justify.
    pub align: bool,
    /// Undo, redo.
    pub history: bool,
}

impl RichTextToolbar {
    /// No toolbar.
    ///
    /// # Returns
    ///
    /// A new `RichTextToolbar` instance initialized via `create_none` (for example `RichTextToolbar::create_none(...)`).
    #[must_use]
    pub const fn create_none() -> Self {
        Self {
            formats: false,
            headings: false,
            lists: false,
            blocks: false,
            indent: false,
            align: false,
            history: false,
        }
    }

    /// Formats and lists: a notes field (a task's notes, a contact's).
    ///
    /// # Returns
    ///
    /// A new `RichTextToolbar` instance initialized via `create_minimal` (for example `RichTextToolbar::create_minimal(...)`).
    #[must_use]
    pub const fn create_minimal() -> Self {
        Self {
            formats: true,
            lists: true,
            ..Self::create_none()
        }
    }

    /// Every group.
    ///
    /// # Returns
    ///
    /// A new `RichTextToolbar` instance initialized via `create_full` (for example `RichTextToolbar::create_full(...)`).
    #[must_use]
    pub const fn create_full() -> Self {
        Self {
            formats: true,
            headings: true,
            lists: true,
            blocks: true,
            indent: true,
            align: true,
            history: true,
        }
    }

    /// No group is shown.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !(self.formats
            || self.headings
            || self.lists
            || self.blocks
            || self.indent
            || self.align
            || self.history)
    }
}

/// The bullet of the list items of an editor: it goes with the font of the text. An item whose first words have a font of their own
/// has that font's disc, whatever the editor says.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RichBullet {
    /// The four drawn petals: a text in the theme's own serif.
    #[default]
    Petals,
    /// The round bullet character of the text's own font.
    Disc,
}

/// A picture the app resolved for an image block's `src`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct RichImageSource {
    /// Source identifier matched against `RichImage::src`.
    pub src: AzString,
    /// Decoded `ImageRef` rendered for matching `src` references.
    pub image: ImageRef,
}

impl_option!(
    RichImageSource,
    OptionRichImageSource,
    copy = false,
    [Debug, Clone, PartialEq]
);
impl_vec!(
    RichImageSource,
    RichImageSourceVec,
    RichImageSourceVecDestructor,
    RichImageSourceVecDestructorType,
    RichImageSourceVecSlice,
    OptionRichImageSource
);
impl_vec_clone!(RichImageSource, RichImageSourceVec, RichImageSourceVecDestructor);
impl_vec_debug!(RichImageSource, RichImageSourceVec);
impl_vec_mut!(RichImageSource, RichImageSourceVec);

impl PartialEq for RichImageSourceVec {
    fn eq(&self, other: &Self) -> bool {
        self.as_ref() == other.as_ref()
    }
}

// ==== Callbacks ====

/// Invoked after every change of the document (typing, a structural edit,
/// a command, an undo) with the editor's new state: the app stores it.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `RichTextEditorState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type RichTextEditorOnChangeCallbackType =
    extern "C" fn(RefAny, CallbackInfo, RichTextEditorState) -> Update;
impl_widget_callback!(
    RichTextEditorOnChange,
    OptionRichTextEditorOnChange,
    RichTextEditorOnChangeCallback,
    RichTextEditorOnChangeCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        RichTextEditorOnChangeCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: RICH_TEXT_EDITOR_ON_CHANGE_INVOKER,
    invoker_ty:     AzRichTextEditorOnChangeCallbackInvoker,
    thunk_fn:       az_rich_text_editor_on_change_callback_thunk,
    setter_fn:      AzApp_setRichTextEditorOnChangeCallbackInvoker,
    from_handle_fn: AzRichTextEditorOnChangeCallback_createFromHostHandle,
    from_handle_byref_fn: AzRichTextEditorOnChangeCallback_createFromHostHandleByref,
    extra_args:     [ state: RichTextEditorState ],
}

/// Invoked when a link in the text is opened (Ctrl/Cmd + click) with its
/// address. Without one the editor opens it with the system's handler.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Target URL or link address activated by the user (for example `"https://example.com"`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type RichTextEditorOnLinkCallbackType =
    extern "C" fn(RefAny, CallbackInfo, AzString) -> Update;
impl_widget_callback!(
    RichTextEditorOnLink,
    OptionRichTextEditorOnLink,
    RichTextEditorOnLinkCallback,
    RichTextEditorOnLinkCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        RichTextEditorOnLinkCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: RICH_TEXT_EDITOR_ON_LINK_INVOKER,
    invoker_ty:     AzRichTextEditorOnLinkCallbackInvoker,
    thunk_fn:       az_rich_text_editor_on_link_callback_thunk,
    setter_fn:      AzApp_setRichTextEditorOnLinkCallbackInvoker,
    from_handle_fn: AzRichTextEditorOnLinkCallback_createFromHostHandle,
    from_handle_byref_fn: AzRichTextEditorOnLinkCallback_createFromHostHandleByref,
    extra_args:     [ url: AzString ],
}

// ==== The widget ====

/// The rich-text editor: built from the state the app keeps, rendered by
/// `dom`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct RichTextEditor {
    /// Retained editor document, caret, selection, and history state.
    pub state: RichTextEditorState,
    /// What the editing host is called for assistive technology.
    pub accessibility_name: AzString,
    /// The pictures the app resolved for image blocks.
    pub images: RichImageSourceVec,
    /// Optional callback invoked when document content edits occur.
    pub on_change: OptionRichTextEditorOnChange,
    /// Optional callback invoked when the user activates a hyperlink inside the editor.
    pub on_link: OptionRichTextEditorOnLink,
    /// The body text size in px.
    pub font_size: f32,
    /// The space under a paragraph in px (a note's 6, a mail's 0).
    pub paragraph_spacing: f32,
    /// A line's height as a factor of the font size (a slide's 1.15);
    /// 0 is the editor's own 1.5.
    pub line_height: f32,
    /// Explicit widget theme for the editor frame and toolbar, or `None` to follow the app theme.
    pub theme: crate::widgets::themes::OptionUiTheme,
    /// Toolbar layout configuration (hidden, inline, or floating controls).
    pub toolbar: RichTextToolbar,
    /// Markdown shortcuts typed at a block's start change the block.
    pub markdown_shortcuts: bool,
    /// A read-only view (a version, a print): no editing, no callbacks.
    pub read_only: bool,
    /// Reference body font size in points (e.g. `11.0`) so run sizes scale proportionally to `font_size` and zoom; `0.0` derives it from `font_size` at 96 DPI (`font_size * 0.75`).
    pub body_points: f32,
    /// The bullet of a list item whose words have no font of their own.
    pub bullet: RichBullet,
}

impl RichTextEditor {
    /// An editor for `state` (14 px text, Markdown shortcuts on, no
    /// toolbar).
    ///
    /// # Arguments
    ///
    /// * `state` - State parameter (`RichTextEditorState`, passed as `RichTextEditorState`).
    ///
    /// # Returns
    ///
    /// A newly constructed `RichTextEditor` instance ready for configuration or use.
    #[must_use]
    pub const fn create(state: RichTextEditorState) -> Self {
        Self {
            state,
            accessibility_name: crate::engine_words::key("azul-editor-label"),
            images: RichImageSourceVec::from_const_slice(&[]),
            on_change: OptionRichTextEditorOnChange::None,
            on_link: OptionRichTextEditorOnLink::None,
            font_size: 14.0,
            paragraph_spacing: 6.0,
            line_height: 0.0,
            toolbar: RichTextToolbar::create_none(),
            markdown_shortcuts: true,
            read_only: false,
            theme: crate::widgets::themes::OptionUiTheme::None,
            body_points: 0.0,
            bullet: RichBullet::Petals,
        }
    }

    /// The editing host's DOM id (default `DEFAULT_HOST_ID`; unique in
    /// its window).
    pub fn set_id(&mut self, id: AzString) {
        self.state.host_id = id;
    }

    /// Builder method for `set_id`.
    #[must_use]
    pub fn with_id(mut self, id: AzString) -> Self {
        self.set_id(id);
        self
    }

    /// What the editing host is called for assistive technology.
    pub fn set_accessibility_name(&mut self, name: AzString) {
        self.accessibility_name = name;
    }

    /// Builder method for `set_accessibility_name`.
    #[must_use]
    pub fn with_accessibility_name(mut self, name: AzString) -> Self {
        self.set_accessibility_name(name);
        self
    }

    /// The picture to show for image blocks whose `src` is `src`.
    pub fn add_image(&mut self, src: AzString, image: ImageRef) {
        self.images.push(RichImageSource { src, image });
    }

    /// Builder method for `add_image`.
    #[must_use]
    pub fn with_image(mut self, src: AzString, image: ImageRef) -> Self {
        self.add_image(src, image);
        self
    }

    /// Called after every change of the document with the new state.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `RichTextEditorOnChangeCallback` invoked by `RichTextEditor::set_on_change` (`RichTextEditorOnChangeCallback` callback wrapper).
    pub fn set_on_change<C: Into<RichTextEditorOnChangeCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.on_change = OptionRichTextEditorOnChange::Some(RichTextEditorOnChange {
            refany: data,
            callback: callback.into(),
        });
    }

    /// Builder method for `set_on_change`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `RichTextEditorOnChangeCallback` invoked by `RichTextEditor::with_on_change` (`RichTextEditorOnChangeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `RichTextEditor` with `on change` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_change<C: Into<RichTextEditorOnChangeCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_change(data, callback);
        self
    }

    /// Called when a link is opened (Ctrl/Cmd + click) instead of the
    /// system's handler.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `RichTextEditorOnLinkCallback` invoked by `RichTextEditor::set_on_link` (`RichTextEditorOnLinkCallback` callback wrapper).
    pub fn set_on_link<C: Into<RichTextEditorOnLinkCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_link = OptionRichTextEditorOnLink::Some(RichTextEditorOnLink {
            refany: data,
            callback: callback.into(),
        });
    }

    /// Builder method for `set_on_link`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `RichTextEditorOnLinkCallback` invoked by `RichTextEditor::with_on_link` (`RichTextEditorOnLinkCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `RichTextEditor` with `on link` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_link<C: Into<RichTextEditorOnLinkCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_link(data, callback);
        self
    }

    /// The body text size in px.
    pub const fn set_font_size(&mut self, px: f32) {
        self.font_size = px;
    }

    /// Builder method for `set_font_size`.
    #[must_use]
    pub const fn with_font_size(mut self, px: f32) -> Self {
        self.set_font_size(px);
        self
    }

    /// The point size the body text stands for (0: `font_size` at 96 dpi).
    pub const fn set_body_points(&mut self, points: f32) {
        self.body_points = points;
    }

    /// Builder method for `set_body_points`.
    #[must_use]
    pub const fn with_body_points(mut self, points: f32) -> Self {
        self.set_body_points(points);
        self
    }

    /// The space under a paragraph in px.
    pub const fn set_paragraph_spacing(&mut self, px: f32) {
        self.paragraph_spacing = px;
    }

    /// Builder method for `set_paragraph_spacing`.
    #[must_use]
    pub const fn with_paragraph_spacing(mut self, px: f32) -> Self {
        self.set_paragraph_spacing(px);
        self
    }

    /// A line's height as a factor of the font size (PowerPoint's single
    /// spacing is 1.15); 0 (the default) is the editor's own 1.5.
    pub const fn set_line_height(&mut self, factor: f32) {
        self.line_height = factor;
    }

    /// Builder method for `set_line_height`.
    #[must_use]
    pub const fn with_line_height(mut self, factor: f32) -> Self {
        self.set_line_height(factor);
        self
    }

    /// The bullet of the list items: the one that goes with the font the editor stands in.
    pub const fn set_bullet(&mut self, bullet: RichBullet) {
        self.bullet = bullet;
    }

    /// Builder method for `set_bullet`.
    #[must_use]
    pub const fn with_bullet(mut self, bullet: RichBullet) -> Self {
        self.set_bullet(bullet);
        self
    }

    /// Which groups the built-in toolbar shows.
    pub const fn set_toolbar(&mut self, toolbar: RichTextToolbar) {
        self.toolbar = toolbar;
    }

    /// Builder method for `set_toolbar`.
    #[must_use]
    pub const fn with_toolbar(mut self, toolbar: RichTextToolbar) -> Self {
        self.set_toolbar(toolbar);
        self
    }

    /// Markdown shortcuts typed at a block's start change the block.
    pub const fn set_markdown_shortcuts(&mut self, on: bool) {
        self.markdown_shortcuts = on;
    }

    /// Builder method for `set_markdown_shortcuts`.
    #[must_use]
    pub const fn with_markdown_shortcuts(mut self, on: bool) -> Self {
        self.set_markdown_shortcuts(on);
        self
    }

    /// A read-only view (a version, a print preview).
    pub const fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// Builder method for `set_read_only`.
    #[must_use]
    pub const fn with_read_only(mut self, read_only: bool) -> Self {
        self.set_read_only(read_only);
        self
    }

    /// Pin the widget theme of the frame and the toolbar.
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Replaces `self` with an empty editor and returns the original.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(RichTextEditorState::default());
        core::mem::swap(&mut s, self);
        s
    }
}

impl Default for RichTextEditor {
    fn default() -> Self {
        Self::create(RichTextEditorState::default())
    }
}

impl_option!(
    RichTextEditor,
    OptionRichTextEditor,
    copy = false,
    [Debug, Clone, PartialEq]
);

// ==== Rendering: the chrome (themed) ====

/// What a theme decides about the editor: the SKIN of the frame, the
/// toolbar strip and the page the host sits on, laid over their bases (the
/// structure, the same in every theme) by [`build_chrome`]. The document
/// itself is the user's content: it takes the page's ink and the mode's
/// system colours, the same in every theme.
pub(crate) struct RichTextEditorLook {
    pub frame: Vec<CssPropertyWithConditions>,
    pub toolbar: Vec<CssPropertyWithConditions>,
    pub page: Vec<CssPropertyWithConditions>,
}

/// The part of the editor a theme builds: the frame, an empty toolbar strip
/// (when there is a toolbar) and an empty page. [`RichTextEditor::dom`]
/// fills them, so the document is built once, not once per theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RichTextEditorChrome {
    pub toolbar: bool,
}

/// The frame: a column that takes the room it is given.
pub(crate) static RICH_TEXT_FRAME_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_display(
        azul_css::props::layout::LayoutDisplay::Flex,
    )),
    CssPropertyWithConditions::simple(
        azul_css::props::property::CssProperty::const_flex_direction(
            azul_css::props::layout::LayoutFlexDirection::Column,
        ),
    ),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_flex_grow(
        azul_css::props::layout::LayoutFlexGrow::const_new(1),
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_min_height(
        azul_css::props::layout::LayoutMinHeight::const_px(0),
    )),
];

/// The toolbar strip: one wrapping row that keeps its height.
pub(crate) static RICH_TEXT_TOOLBAR_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_display(
        azul_css::props::layout::LayoutDisplay::Flex,
    )),
    CssPropertyWithConditions::simple(
        azul_css::props::property::CssProperty::const_flex_direction(
            azul_css::props::layout::LayoutFlexDirection::Row,
        ),
    ),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_flex_wrap(
        azul_css::props::layout::LayoutFlexWrap::Wrap,
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_align_items(
        azul_css::props::layout::LayoutAlignItems::Center,
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_flex_shrink(
        azul_css::props::layout::LayoutFlexShrink {
            inner: azul_css::props::basic::length::FloatValue::const_new(0),
        },
    )),
];

/// The page: the rest of the frame, scrolling the document.
pub(crate) static RICH_TEXT_PAGE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_display(
        azul_css::props::layout::LayoutDisplay::Block,
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_flex_grow(
        azul_css::props::layout::LayoutFlexGrow::const_new(1),
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_min_height(
        azul_css::props::layout::LayoutMinHeight::const_px(0),
    )),
    CssPropertyWithConditions::simple(azul_css::props::property::CssProperty::const_overflow_y(
        azul_css::props::layout::LayoutOverflow::Auto,
    )),
];

/// The chrome in `look`: frame [toolbar strip?, page], both empty.
pub(crate) fn build_chrome(chrome: RichTextEditorChrome, look: &RichTextEditorLook) -> Dom {
    let part = |base: &[CssPropertyWithConditions], skin: &[CssPropertyWithConditions]| {
        azul_css::dynamic_selector::CssPropertyWithConditionsVec::from_vec(
            crate::widgets::themes::decl::on_base(base, skin),
        )
    };
    let mut frame = Dom::create_div()
        .with_class(AzString::from_const_str(RICH_TEXT_EDITOR_CLASS))
        .with_css_props(part(RICH_TEXT_FRAME_BASE, &look.frame));
    if chrome.toolbar {
        frame.add_child(
            Dom::create_div()
                .with_class(AzString::from_const_str(RICH_TEXT_TOOLBAR_CLASS))
                .with_css_props(part(RICH_TEXT_TOOLBAR_BASE, &look.toolbar)),
        );
    }
    frame.add_child(
        Dom::create_div()
            .with_class(AzString::from_const_str(RICH_TEXT_PAGE_CLASS))
            .with_css_props(part(RICH_TEXT_PAGE_BASE, &look.page)),
    );
    frame
}

impl RichTextEditor {
    /// Builds the rich text editor DOM with toolbar and editable document host.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `RichTextEditor::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    fn dom_with_defaults(self) -> Dom {
        use crate::widgets::themes::{flat, flora, theme_blocks, UiTheme};
        let chrome = RichTextEditorChrome {
            toolbar: !self.read_only && !self.toolbar.is_empty(),
        };
        let mut frame = match self.theme.into_option() {
            Some(UiTheme::Flat) => flat::rich_text_editor(chrome),
            Some(UiTheme::Flora) => flora::rich_text_editor(chrome),
            None => theme_blocks::follow_app_theme(
                chrome,
                flat::rich_text_editor,
                flora::rich_text_editor,
            ),
        };
        let data = self.editor_data();
        let host = host_dom(&self, data.as_ref(), None);
        let toolbar = if chrome.toolbar {
            data.as_ref()
                .map_or_default(|data| toolbar_buttons(&self, data))
        } else {
            Vec::new()
        };
        {
            let slots = frame.children.as_mut();
            let page = usize::from(chrome.toolbar);
            if chrome.toolbar {
                if let Some(strip) = slots.get_mut(0) {
                    for button in toolbar {
                        strip.add_child(button);
                    }
                }
            }
            if let Some(page) = slots.get_mut(page) {
                page.add_child(host);
            }
        }
        let _ = frame.fixup_children_estimated();
        frame
    }
}

impl RichTextEditor {
    /// The editing host alone: the document without the frame and the
    /// toolbar (a print, a PDF export, an app that draws its own paper).
    #[must_use]
    pub fn content_dom(self) -> Dom {
        let data = self.editor_data();
        host_dom(&self, data.as_ref(), None)
    }

    /// Builds editing host DOMs for pages `first_page..first_page + page_count` partitioned at block indices `page_starts`, sharing one editor state and undo history.
    #[must_use]
    pub fn page_doms(
        self,
        page_starts: azul_css::corety::U32Vec,
        first_page: usize,
        page_count: usize,
    ) -> azul_core::dom::DomVec {
        let starts = RichPageStartVec::from_vec(
            page_starts
                .as_ref()
                .iter()
                .map(|block| RichPageStart::create(*block, 0))
                .collect(),
        );
        self.page_doms_at(starts, first_page, page_count)
    }

    /// Builds paginated editing host DOMs split at byte positions `page_starts`, sharing one editor state and undo history across all pages.
    #[must_use]
    pub fn page_doms_at(
        self,
        page_starts: RichPageStartVec,
        first_page: usize,
        page_count: usize,
    ) -> azul_core::dom::DomVec {
        let data = self.editor_data();
        let doc = &self.state.doc;
        let blocks = doc.block_count();
        // A start inside a block that cannot be cut (a table, an image, a
        // code block) or past its text is the whole block.
        let starts: Vec<(usize, usize)> = page_starts
            .as_ref()
            .iter()
            .map(|start| {
                let block = start.block as usize;
                let byte = doc.block(block).map_or(0, |b| {
                    let text = b.flat();
                    let byte = start.byte as usize;
                    if b.kind.has_text() && !b.kind.is_code() && byte < text.len() {
                        crate::widgets::rich_text::doc::floor_char_boundary(&text, byte)
                    } else {
                        0
                    }
                });
                (block, byte)
            })
            .collect();
        let last = first_page.saturating_add(page_count).min(starts.len());
        let mut pages = Vec::new();
        for page in first_page.min(last)..last {
            let start = starts[page];
            let stop = starts.get(page + 1).copied().unwrap_or((blocks, 0)).max(start);
            pages.push(host_dom(&self, data.as_ref(), Some(PageRange { start, stop, page })));
        }
        azul_core::dom::DomVec::from_vec(pages)
    }

    /// The data every callback of this editor shares (none read-only).
    fn editor_data(&self) -> Option<RefAny> {
        (!self.read_only).then(|| {
            RefAny::new(EditorData {
                state: self.state.clone(),
                on_change: self.on_change.clone(),
                on_link: self.on_link.clone(),
                markdown_shortcuts: self.markdown_shortcuts,
                table_drag: None,
                tab_leaves: false,
            })
        })
    }
}

impl From<RichTextEditor> for Dom {
    fn from(editor: RichTextEditor) -> Self {
        editor.dom()
    }
}

// ==== Rendering: the document ====

/// What the blocks are drawn with.
struct RenderCtx<'a> {
    doc: &'a RichTextDoc,
    host_id: &'a str,
    images: &'a [RichImageSource],
    font_px: f32,
    /// The point size `font_px` stands for: a run's own size in points
    /// draws at `points / body_pt * font_px`.
    body_pt: f32,
    spacing: f32,
    /// A line's height as a factor of `font_px`.
    line_height: f32,
    bullet: RichBullet,
    /// The editor's shared data (`None` read-only: no callbacks).
    data: Option<&'a RefAny>,
}

/// The editing host with the blocks `range` of the document (every block
/// for `None`; a page's blocks, its host named `<host id>-page-<first>`,
/// for `Some((first, count))`).
/// The part of the document a page host shows: from `start` up to (not
/// including) `stop`, each a (block, byte) position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PageRange {
    start: (usize, usize),
    stop: (usize, usize),
    /// The number of the page.
    page: usize,
}

fn host_dom(editor: &RichTextEditor, data: Option<&RefAny>, range: Option<PageRange>) -> Dom {
    let ctx = RenderCtx {
        doc: &editor.state.doc,
        host_id: editor.state.host_id.as_str(),
        images: editor.images.as_ref(),
        font_px: editor.font_size,
        body_pt: if editor.body_points > 0.0 {
            editor.body_points
        } else {
            editor.font_size * 0.75
        },
        spacing: editor.paragraph_spacing,
        line_height: if editor.line_height > 0.0 {
            editor.line_height
        } else {
            1.5
        },
        bullet: editor.bullet,
        data,
    };
    let ((first, start_byte), (stop_block, stop_byte), id) = match range {
        Some(PageRange { start, stop, .. }) => (
            start,
            stop,
            AzString::from(page_host_id(ctx.host_id, start, stop)),
        ),
        None => ((0, 0), (usize::MAX, 0), editor.state.host_id.clone()),
    };
    let mut host = Dom::create_div()
        .with_id(id)
        .with_class(AzString::from_const_str(RICH_TEXT_HOST_CLASS))
        // The host is editable text to a screen reader (AccessKit's text input, Android's EditText): a name alone left its role Unknown,
        // and the engine's own accessibility lint said so at every launch of an app with an editor.
        .with_accessibility_assign(AccessibilityInfo {
            role: AccessibilityRole::Text,
            accessibility_name: Some(editor.accessibility_name.clone()).into(),
            ..AccessibilityInfo::default()
        })
        .with_css(&format!(
            "display: block; flex-grow: 1; padding: {}; font-size: {}px; cursor: text;",
            // A page's host fills its sheet's text area: the sheet is the
            // margin (and the paginator measures the host as the page's
            // text width).
            if range.is_some() {
                "0px"
            } else {
                "10px 14px 40px 14px"
            },
            ctx.font_px
        ));
    if data.is_some() {
        host = host.with_contenteditable(true);
    }
    // A host is the same node wherever it stands: a hint in front of it that goes with the first letter took
    // its place, and the focus and the caret went with the hint. A page's id says where the page begins,
    // which typing moves, so the page is known by its number. And the host of another document is another
    // node: nothing the engine keeps for the text of one (its caret, letters the app has not heard of, its
    // undo steps) is there in the next.
    // (Nobody writes in a read-only one, and an app may make its state anew with each build.)
    let document = if data.is_some() { editor.state.document } else { 0 };
    host = host.with_key((ctx.host_id, document, range.as_ref().map_or(0, |range| range.page))).with_attribute(
        AttributeType::Data(AttributeNameValue {
            attr_name: AzString::from_const_str(DOCUMENT_ATTRIBUTE),
            value: AzString::from(document.to_string()),
        }),
    );
    for (index, block) in ctx.doc.blocks().iter().enumerate() {
        // The blocks before the stop, and the block the stop cuts.
        let cut_here = index == stop_block && stop_byte > 0;
        if index < first || (index >= stop_block && !cut_here) {
            continue;
        }
        let from = if index == first { start_byte } else { 0 };
        let to = cut_here.then_some(stop_byte);
        if from == 0 && to.is_none() {
            host.add_child(block_dom(&ctx, index, block));
        } else {
            host.add_child(block_part_dom(&ctx, index, block, from, to));
        }
    }
    if let Some(data) = data {
        host = host
            .with_callback(
                EventFilter::Focus(FocusEventFilter::TextChanged),
                data.clone(),
                Callback::from_ptr(on_text_changed),
            )
            .with_callback(
                EventFilter::Focus(FocusEventFilter::DocumentEdit),
                data.clone(),
                Callback::from_ptr(on_document_edit),
            )
            .with_callback(EventFilter::Focus(FocusEventFilter::Copy), data.clone(), Callback::from_ptr(on_copy))
            .with_callback(EventFilter::Focus(FocusEventFilter::Cut), data.clone(), Callback::from_ptr(on_cut))
            .with_callback(
                EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                data.clone(),
                Callback::from_ptr(on_key_down),
            );
        // The drag of a table's border follows the pointer wherever it goes.
        if ctx.doc.blocks().iter().any(|block| block.table().is_some()) {
            host = table_handles::with_drag_callbacks(host, data);
        }
    }
    host
}

/// The payload of a link in the text.
struct LinkRef {
    editor: RefAny,
    url: String,
}

/// The payload of a check item's box: which block it ticks.
struct CheckRef {
    editor: RefAny,
    block: usize,
}

/// The payload of a toolbar button: which command it runs.
struct ToolbarRef {
    editor: RefAny,
    command: RichTextCommand,
}

/// A run as ONE child of its block: a bare text node for plain text, else
/// a `span` (an `a` for a link) carrying the run's formats as classes (read
/// back from the engine's clones) and as style.
fn run_dom(ctx: &RenderCtx<'_>, run: &RichRun) -> Dom {
    let text = Dom::create_text_do_not_use_without_block_level_wrapper(run.text.clone());
    if run.is_plain() {
        return text;
    }
    let f = run.formats;
    let mut css = String::new();
    let mut classes: Vec<&'static str> = Vec::new();
    if f.bold {
        css.push_str("font-weight: bold;");
        classes.push(rich_html::RUN_BOLD_CLASS);
    }
    if f.italic {
        css.push_str("font-style: italic;");
        classes.push(rich_html::RUN_ITALIC_CLASS);
    }
    if f.underline {
        classes.push(rich_html::RUN_UNDERLINE_CLASS);
    }
    if f.strike {
        classes.push(rich_html::RUN_STRIKE_CLASS);
    }
    match (f.underline || run.link.is_some(), f.strike) {
        (true, true) => css.push_str("text-decoration: underline line-through;"),
        (true, false) => css.push_str("text-decoration: underline;"),
        (false, true) => css.push_str("text-decoration: line-through;"),
        (false, false) => {}
    }
    if f.code {
        css.push_str(
            "font-family: monospace; background: rgba(127, 127, 127, 0.16); border-radius: 3px;",
        );
        classes.push(rich_html::RUN_CODE_CLASS);
    }
    // The run's own font. Its size is drawn in px against the body (not
    // in em), so a run inside a heading keeps the size it names, and a
    // zoomed editor (a larger `font_px`) scales it with the body.
    if let Some(family) = run.font.family_str().filter(|_| !f.code) {
        css.push_str("font-family: ");
        css.push_str(&crate::widgets::rich_text::doc::family_css(family));
        css.push(';');
    }
    if let Some(points) = run.font.points() {
        if ctx.body_pt > 0.0 {
            css.push_str("font-size: ");
            css.push_str(&(points / ctx.body_pt * ctx.font_px).to_string());
            css.push_str("px;");
        }
    }
    // The run's own ink and the highlight behind it (a link's colour, set below, wins over the ink).
    if let Some(color) = run.font.color.as_ref() {
        css.push_str("color: ");
        css.push_str(&rich_html::css_color(*color));
        css.push(';');
    }
    if let Some(highlight) = run.font.highlight.as_ref() {
        css.push_str("background-color: ");
        css.push_str(&rich_html::css_color(*highlight));
        css.push(';');
    }
    let mut node = match run.link_str() {
        Some(url) => {
            css.push_str("color: system:link;");
            let link = Dom::create_a_no_a11y(AzString::from(url), OptionString::None);
            match ctx.data {
                // Ctrl / Cmd + click opens the link (a plain click places the
                // caret).
                Some(data) => link.with_callback(
                    EventFilter::Hover(HoverEventFilter::Click),
                    RefAny::new(LinkRef {
                        editor: data.clone(),
                        url: url.to_string(),
                    }),
                    Callback::from_ptr(on_link_click),
                ),
                None => link,
            }
        }
        None => Dom::create_span(),
    };
    for class in classes {
        node = node.with_class(AzString::from_const_str(class));
    }
    for class in rich_html::font_classes(&run.font) {
        node = node.with_class(AzString::from(class));
    }
    node.with_css(&css).with_child(text)
}

/// `node` with the runs of `block` as its children (none for an empty
/// block: its min-height keeps its line).
fn with_runs(node: Dom, ctx: &RenderCtx<'_>, block: &RichBlock) -> Dom {
    with_runs_in(node, ctx, block, false)
}

/// [`with_runs`]; with `wrap_plain`, a plain run is a `span` around its text
/// instead of the bare text node - for a block whose runs have a block box
/// beside them (a check item's box): a bare text node next to a block-level
/// sibling has no line box of its own (`dom_lint`). The span keeps the run's
/// child index, and a span without run classes reads back as a plain run.
fn with_runs_in(mut node: Dom, ctx: &RenderCtx<'_>, block: &RichBlock, wrap_plain: bool) -> Dom {
    let mut any = false;
    for run in block.runs.as_ref() {
        if !run.text.as_str().is_empty() {
            let child = run_dom(ctx, run);
            node.add_child(if wrap_plain && run.is_plain() {
                Dom::create_span().with_child(child)
            } else {
                child
            });
            any = true;
        }
    }
    // An EMPTY block keeps one empty text node: its line, where the caret
    // stands and typing lands. A childless paragraph has no inline content -
    // no line to type on: the paragraph Enter makes of an empty list item
    // took the next keystroke nowhere (AzNotes, 2026-10-06).
    if !any {
        let text = Dom::create_text_do_not_use_without_block_level_wrapper("");
        node.add_child(if wrap_plain { Dom::create_span().with_child(text) } else { text });
    }
    node
}

/// The counter style of a numbered item at `indent`: Roman numerals first ("i.", "ii."), then letters, then figures.
const fn number_style(indent: u8) -> &'static str {
    match indent % 3 {
        0 => "lower-roman",
        1 => "lower-alpha",
        _ => "decimal",
    }
}

/// The width of a bullet's petal glyph, in px of a text `px` tall: half an em.
fn petal_px(px: f32) -> f32 {
    (px * 0.5).round().max(4.0)
}

/// The room between a bullet and the text of its item, in em.
const BULLET_GAP_EM: f32 = 0.6;

/// The font the first words of `block` name for themselves.
fn first_family(block: &RichBlock) -> Option<&str> {
    let first = block.runs.as_ref().iter().find(|run| !run.text.as_str().is_empty())?;
    first.font.family_str().filter(|_| !first.formats.code)
}

/// The bullet character of the text's font, at the right end of a box `width` px wide on the item's first line (`line` px tall).
/// Without a `family` it is drawn in the font and the ink of the item. It is no text of the document: neither the caret nor a selection
/// goes into it.
fn disc_dom(width: f32, line: f32, family: Option<&str>) -> Dom {
    let font = family.map_or_else(String::new, |family| {
        format!("font-family: {};", crate::widgets::rich_text::doc::family_css(family))
    });
    Dom::create_div()
        .with_attribute(AttributeType::ContentEditable(false))
        .with_css(&format!(
            "position: absolute; left: 0px; top: 0px; width: {width}px; height: {line}px; line-height: {line}px; \
             text-align: right; text-indent: 0px; user-select: none; {font}"
        ))
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("\u{2022}"))
}

/// The size of a check item's box at the editor's 14 px default text size, in px: it grows and shrinks with the text (`em` of
/// [`block_dom_as`]).
const CHECK_BOX_PX: f32 = 20.0;

/// The room a check item keeps on its left for its box at the editor's 14 px default text size, in px.
const CHECK_ROOM_PX: f32 = 28.0;

/// One block as ONE child of the host.
#[allow(clippy::too_many_lines)]
fn block_dom(ctx: &RenderCtx<'_>, index: usize, block: &RichBlock) -> Dom {
    block_dom_as(ctx, index, block, false)
}

/// The part of block `index` from byte `from` up to `to` (its end when
/// `None`), for a page that starts or stops inside it. The part that goes
/// on from the page before is `continued`: no list marker or check box of
/// its own, and its own DOM id.
fn block_part_dom(ctx: &RenderCtx<'_>, index: usize, block: &RichBlock, from: usize, to: Option<usize>) -> Dom {
    let len = block.flat().len();
    let runs = crate::widgets::rich_text::doc::slice_runs(block.runs.as_ref(), from, to.unwrap_or(len));
    let mut part = block.clone();
    part.set_runs(runs);
    block_dom_as(ctx, index, &part, from > 0)
}

/// [`block_dom`]; a `continued` block is the tail of one a page cut.
#[allow(clippy::too_many_lines)]
fn block_dom_as(ctx: &RenderCtx<'_>, index: usize, block: &RichBlock, continued: bool) -> Dom {
    let px = ctx.font_px;
    let line = (px * ctx.line_height).round();
    // The indents are proportional to the text (an em of the editor's 14 px
    // default): a zoomed page or a thumbnail keeps its proportions.
    let em = px / 14.0;
    let depth = block.quote_depth;
    // A quoted block: a bar on its left, one level further in per level.
    let quote_left = if depth > 0 {
        16.0 * em * f32::from(depth - 1)
    } else {
        0.0
    };
    let quote_css = if depth > 0 {
        "border-left: 2px solid system:accent; padding-left: 12px; color: system:secondary-text;"
    } else {
        ""
    };
    let align = if block.align == RichAlign::Left {
        String::new()
    } else {
        format!("text-align: {};", block.align.css())
    };
    // A text block takes its direction from its first strong letter, as
    // `dir=auto` does: an Arabic paragraph runs right to left beside a Latin
    // one. Not inherited, so each block says it.
    let base = format!(
        "margin: 0px; padding: 0px; white-space: pre-wrap; unicode-bidi: plaintext; \
         font-size: {px}px; line-height: {line}px; min-height: {line}px; {align}"
    );
    let indent_px = |indent: u8| quote_left + (26.0 + 24.0 * f32::from(indent)) * em;
    let mut classes: Vec<String> = vec![rich_html::BLOCK_CLASS.to_string()];
    if depth > 0 {
        classes.push(rich_html::quote_class(depth));
    }
    let node = match &block.kind {
        RichBlockKind::Paragraph => with_runs(Dom::create_p(), ctx, block).with_css(&format!(
            "{base} {quote_css} margin-left: {quote_left}px; margin-bottom: {}px;",
            ctx.spacing
        )),
        RichBlockKind::Heading(level) => {
            let (node, scale) = match *level {
                1 => (Dom::create_h1(), 1.75),
                2 => (Dom::create_h2(), 1.4),
                3 => (Dom::create_h3(), 1.2),
                4 => (Dom::create_h4(), 1.1),
                5 => (Dom::create_h5(), 1.0),
                _ => (Dom::create_h6(), 0.95),
            };
            let size = (px * scale).round();
            with_runs(node, ctx, block).with_css(&format!(
                "margin: 0px; padding: 0px; white-space: pre-wrap; unicode-bidi: plaintext; \
                 font-size: {size}px; line-height: {}px; font-weight: bold; margin-top: 10px; \
                 margin-bottom: 6px; margin-left: {quote_left}px; {quote_css} {align}",
                (size * 1.3).round()
            ))
        }
        RichBlockKind::Bullet(indent) => {
            classes.push(rich_html::BULLET_CLASS.to_string());
            classes.push(rich_html::indent_class(*indent));
            // The bullet goes with the font of the text: the disc of a font the words or the editor name, else the four petals.
            // The item makes room for it the way a check item does, and it stands in that room; the petals stand on the middle of
            // the first line's x-height.
            // the text starts where a disc's text started: the room is the 26 em-units the indent keeps for a marker
            let room = 26.0 * em;
            let item = with_runs_in(Dom::create_li(), ctx, block, true).with_css(&format!(
                "{base} {quote_css} display: list-item; list-style-type: none; position: relative; \
                 padding-left: {room}px; margin-left: {}px; margin-bottom: 2px;",
                indent_px(*indent) - 26.0 * em
            ));
            if continued {
                // the tail of an item the page before holds: its bullet is there
                return finish_block(ctx, index, item, classes, continued);
            }
            let family = first_family(block);
            let bullet = if family.is_some() { RichBullet::Disc } else { ctx.bullet };
            let right = room - BULLET_GAP_EM * px;
            let glyph = match bullet {
                RichBullet::Petals => {
                    let size = petal_px(px);
                    let top = ((line - size) / 2.0 + 0.08 * px).max(0.0);
                    crate::widgets::rich_text::petal::petal_dom(size, right - size, top)
                }
                RichBullet::Disc => disc_dom(right, line, family),
            };
            item.with_child(glyph.with_class(AzString::from_const_str(rich_html::ISLAND_CLASS)))
        }
        RichBlockKind::Numbered(indent) => {
            classes.push(rich_html::NUMBERED_CLASS.to_string());
            classes.push(rich_html::indent_class(*indent));
            // The item's own number: a flat list has no `ol` to count in,
            // so each item resets the list-item counter to the number before
            // it (CSS Lists 3: the marker shows the incremented value).
            let number = ctx.doc.number_of(index);
            with_runs(Dom::create_li(), ctx, block).with_css(&format!(
                "{base} {quote_css} display: list-item; list-style-type: {}; \
                 counter-reset: list-item {}; margin-left: {}px; margin-bottom: 2px;",
                if continued { "none" } else { number_style(*indent) },
                number.saturating_sub(1),
                indent_px(*indent)
            ))
        }
        RichBlockKind::Check(check) => {
            classes.push(rich_html::CHECK_CLASS.to_string());
            classes.push(rich_html::indent_class(check.indent));
            if check.checked {
                classes.push(rich_html::CHECKED_CLASS.to_string());
            }
            let checked_css = if check.checked {
                "color: system:secondary-text; text-decoration: line-through;"
            } else {
                ""
            };
            // The box and the room it takes are proportional to the text like the indents are (an em of
            // the editor's 14 px default): in a page scaled to a phone's width, or a zoomed one, the box
            // keeps its size against the text beside it.
            let box_px = CHECK_BOX_PX * em;
            let item = with_runs_in(Dom::create_li(), ctx, block, true).with_css(&format!(
                "{base} {quote_css} display: list-item; list-style-type: none; position: relative; \
                 padding-left: {}px; margin-left: {}px; margin-bottom: 2px; {checked_css}",
                CHECK_ROOM_PX * em,
                indent_px(check.indent) - 26.0 * em
            ));
            // The box comes AFTER the runs (they keep their child indices),
            // out of the text flow and out of the editable text.
            let (icon, name) = if check.checked {
                ("check_box", "azul-editor-uncheck")
            } else {
                ("check_box_outline_blank", "azul-editor-check")
            };
            let top = ((line - box_px) / 2.0).max(0.0);
            let mut check_box = Dom::create_div()
                .with_class(AzString::from_const_str(rich_html::ISLAND_CLASS))
                .with_attribute(AttributeType::ContentEditable(false))
                .with_css(&format!(
                    "position: absolute; left: {}px; top: {top}px; width: {box_px}px; height: {box_px}px; \
                     cursor: pointer; color: {};",
                    2.0 * em,
                    if check.checked {
                        "system:secondary-text"
                    } else {
                        "system:accent"
                    }
                ))
                // The box takes a click, so it is a check button that says
                // whether it is ticked. A name without a role reads as an
                // unknown kind of thing.
                .with_accessibility_info(AccessibilityInfo {
                    accessibility_name: Some(AzString::tr(name)).into(),
                    role: AccessibilityRole::CheckButton,
                    states: AccessibilityStateVec::from_const_slice(if check.checked {
                        &[AccessibilityState::CheckedTrue]
                    } else {
                        &[AccessibilityState::CheckedFalse]
                    }),
                    ..AccessibilityInfo::default()
                })
                .with_child(Dom::create_icon(icon).with_css(&format!("font-size: {box_px}px;")));
            if continued {
                // The tail of an item the page before holds: its box is there.
                return finish_block(ctx, index, item, classes, continued);
            }
            if let Some(data) = ctx.data {
                check_box = check_box.with_callback(
                    EventFilter::Hover(HoverEventFilter::Click),
                    RefAny::new(CheckRef {
                        editor: data.clone(),
                        block: index,
                    }),
                    Callback::from_ptr(on_check_click),
                );
            }
            item.with_child(check_box)
        }
        RichBlockKind::Code(_) => with_runs(Dom::create_pre(), ctx, block).with_css(&format!(
            "margin: 0px; margin-top: 4px; margin-bottom: 8px; margin-left: {quote_left}px; \
             padding: 10px 12px; white-space: pre; font-family: monospace; font-size: {}px; \
             line-height: {}px; background: rgba(127, 127, 127, 0.12); border-radius: 6px;",
            (px * 0.9).round(),
            (px * 1.35).round()
        )),
        RichBlockKind::Rule => Dom::create_hr().with_css(&format!(
            "margin: 12px 0px 12px {quote_left}px; border: none; \
             border-top: 1px solid system:separator; height: 0px;"
        )),
        RichBlockKind::Image(image) => {
            let found = ctx
                .images
                .iter()
                .find(|i| i.src.as_str() == image.src.as_str());
            let inner = match found {
                Some(source) => Dom::create_image(source.image.clone()).with_css("max-width: 100%;"),
                None => Dom::create_div()
                    .with_css(
                        "padding: 16px; border: 1px dashed system:separator; \
                         color: system:secondary-text; font-size: 13px;",
                    )
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        crate::engine_words::say(&crate::engine_words::word_with(
                            "azul-editor-image-of",
                            &[(
                                "name",
                                crate::engine_words::WordArg::Text(if image.alt.as_str().is_empty() {
                                    image.src.as_str()
                                } else {
                                    image.alt.as_str()
                                }),
                            )],
                        )),
                    )),
            };
            let name = if image.alt.as_str().is_empty() {
                AzString::tr("azul-editor-image")
            } else {
                image.alt.clone()
            };
            Dom::create_div()
                .with_class(AzString::from_const_str(rich_html::ISLAND_CLASS))
                .with_attribute(AttributeType::ContentEditable(false))
                .with_css(&format!(
                    "margin-top: 6px; margin-bottom: 10px; margin-left: {quote_left}px;"
                ))
                .with_accessibility_name(name)
                .with_child(inner)
        }
        RichBlockKind::PageBreak => Dom::create_page_break()
            .with_attribute(AttributeType::ContentEditable(false))
            .with_css("margin: 10px 0px; border-top: 1px dashed system:separator; height: 0px;"),
        RichBlockKind::Table(table) => table_dom(ctx, index, table, quote_left),
    };
    finish_block(ctx, index, node, classes, continued)
}

/// A block's element with its id (`<host id>-<index>`, `-cont` added for the
/// tail of a block a page cut) and its classes.
fn finish_block(ctx: &RenderCtx<'_>, index: usize, node: Dom, classes: Vec<String>, continued: bool) -> Dom {
    let id = if continued {
        format!("{}-{index}-cont", ctx.host_id)
    } else {
        format!("{}-{index}", ctx.host_id)
    };
    let mut node = node.with_id(AzString::from(id));
    for class in classes {
        node = node.with_class(AzString::from(class));
    }
    node
}

/// A table block: `table > tr > th|td`, each cell's text one text node. A cell takes the width of its column and the
/// height of its row when the table has them; an editable table has its handles in its cells, after their text
/// (`table_handles`). The element carries the widths and heights as classes, to be read back from a clone.
fn table_dom(ctx: &RenderCtx<'_>, index: usize, table: &RichTable, quote_left: f32) -> Dom {
    // an editable table keeps room under it for the round `+` that adds a row: the `+` stands below the last row, clear of its text
    // and room at its right for the `+` that adds a column
    let (below, right) = if ctx.data.is_some() {
        (table_handles::ROOM_BELOW_PX, table_handles::ROOM_RIGHT_PX)
    } else {
        (10.0, 0.0)
    };
    let mut node = Dom::create_table_no_a11y().with_css(&format!(
        "border-collapse: collapse; margin: 6px {right}px {below}px {quote_left}px;"
    ));
    for class in rich_html::table_classes(table) {
        node = node.with_class(AzString::from(class));
    }
    let widths = table.column_widths_px();
    for (r, row) in table.rows.as_ref().iter().enumerate() {
        let header = table.has_header && r == 0;
        let mut tr = Dom::create_tr();
        for (c, cell) in row.cells.as_ref().iter().enumerate() {
            let cell_node = if header {
                Dom::create_th()
            } else {
                Dom::create_td()
            };
            let width = widths
                .and_then(|widths| widths.get(c))
                .map_or_else(String::new, |width| format!(" width: {width}px;"));
            let height = table
                .row_height_px(r)
                .map_or_else(String::new, |height| format!(" height: {height}px;"));
            let mut cell_node = cell_node.with_css(&format!(
                "border: 1px solid system:separator; padding: 4px 8px; white-space: pre-wrap; \
                 min-width: 40px; box-sizing: border-box; position: relative;{width}{height}{} \
                 @media (max-width: 600px) {{ padding: 4px 4px; }}",
                if header { " font-weight: bold;" } else { "" }
            ));
            let handles = table_handles::cell_handles(ctx, index, table, r, c);
            if !cell.as_str().is_empty() {
                let text = Dom::create_text_do_not_use_without_block_level_wrapper(cell.clone());
                // Beside the handles (blocks of their own) the text is a block too: a bare text among block
                // siblings was not measured, and a table of long words was laid out narrower than its words. A paragraph
                // without margins, not a div: a div that holds only a text says nothing of what it is (the engine's lint).
                cell_node.add_child(if handles.is_empty() {
                    text
                } else {
                    Dom::create_p().with_css("margin: 0px;").with_child(text)
                });
            }
            for handle in handles {
                cell_node.add_child(handle);
            }
            tr.add_child(cell_node);
        }
        node.add_child(tr);
    }
    node
}

/// The built-in toolbar's buttons for the groups `editor.toolbar` shows; a
/// format or a kind that holds at the caret is drawn pressed.
fn toolbar_buttons(editor: &RichTextEditor, data: &RefAny) -> Vec<Dom> {
    use crate::widgets::button::{Button, ButtonOnClickCallbackType, ButtonType};
    let state = &editor.state;
    let formats = state.current_formats();
    let kind = state
        .doc
        .block(state.caret_block)
        .map_or_default(|b| b.kind.clone());
    let quoted = state
        .doc
        .block(state.caret_block)
        .is_some_and(|b| b.quote_depth > 0);
    let align = state
        .doc
        .block(state.caret_block)
        .map_or(RichAlign::Left, |b| b.align);
    let bar = editor.toolbar;
    let mut items: Vec<(&'static str, &'static str, RichTextCommand, bool)> = Vec::new();
    if bar.formats {
        for (icon, label, format) in [
            ("format_bold", "azul-editor-bold", RichFormat::Bold),
            ("format_italic", "azul-editor-italic", RichFormat::Italic),
            ("format_underlined", "azul-editor-underline", RichFormat::Underline),
            ("format_strikethrough", "azul-editor-strike", RichFormat::Strike),
            ("code", "azul-editor-code", RichFormat::Code),
        ] {
            items.push((
                icon,
                label,
                RichTextCommand::ToggleFormat(format),
                formats.has(format),
            ));
        }
    }
    if bar.headings {
        for (label, level) in [("H1", 1u8), ("H2", 2), ("H3", 3)] {
            let heading = RichBlockKind::Heading(level);
            items.push((
                "",
                label,
                RichTextCommand::ToggleKind(heading.clone()),
                kind == heading,
            ));
        }
    }
    if bar.lists {
        items.push((
            "format_list_bulleted",
            "azul-editor-bullets",
            RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)),
            matches!(kind, RichBlockKind::Bullet(_)),
        ));
        items.push((
            "format_list_numbered",
            "azul-editor-numbering",
            RichTextCommand::ToggleKind(RichBlockKind::Numbered(0)),
            matches!(kind, RichBlockKind::Numbered(_)),
        ));
        items.push((
            "checklist",
            "azul-editor-checklist",
            RichTextCommand::ToggleKind(RichBlockKind::Check(RichCheck::default())),
            matches!(kind, RichBlockKind::Check(_)),
        ));
    }
    if bar.blocks {
        items.push(("format_quote", "azul-editor-quote", RichTextCommand::ToggleQuote, quoted));
        items.push((
            "data_object",
            "azul-editor-code-block",
            RichTextCommand::ToggleKind(RichBlockKind::Code(AzString::from_const_str(""))),
            kind.is_code(),
        ));
        items.push(("horizontal_rule", "azul-editor-rule", RichTextCommand::InsertRule, false));
    }
    if bar.indent {
        items.push(("format_indent_decrease", "azul-editor-outdent", RichTextCommand::Outdent, false));
        items.push(("format_indent_increase", "azul-editor-indent", RichTextCommand::Indent, false));
    }
    if bar.align {
        for (icon, label, a) in [
            ("format_align_left", "azul-editor-left", RichAlign::Left),
            ("format_align_center", "azul-editor-center", RichAlign::Center),
            ("format_align_right", "azul-editor-right", RichAlign::Right),
            ("format_align_justify", "azul-editor-justify", RichAlign::Justify),
        ] {
            items.push((icon, label, RichTextCommand::SetAlign(a), align == a));
        }
    }
    if bar.history {
        items.push(("undo", "azul-editor-undo", RichTextCommand::Undo, false));
        items.push(("redo", "azul-editor-redo", RichTextCommand::Redo, false));
    }
    let on_click: ButtonOnClickCallbackType = on_toolbar_click;
    items
        .into_iter()
        .map(|(icon, label, command, pressed)| {
            let kind = if pressed {
                ButtonType::Primary
            } else {
                ButtonType::Default
            };
            // "H1" is a mark, the others are keys of the engine's words
            let label = if label.starts_with("azul-") { AzString::tr(label) } else { AzString::from_const_str(label) };
            let mut button = Button::with_type(label, kind);
            if !icon.is_empty() {
                button = button.with_icon(AzString::from_const_str(icon));
            }
            if let Some(theme) = editor.theme.into_option() {
                button = button.with_theme(theme);
            }
            button
                .with_on_click(
                    RefAny::new(ToolbarRef {
                        editor: data.clone(),
                        command,
                    }),
                    on_click,
                )
                .dom()
                .with_css("margin: 2px;")
        })
        .collect()
}

// ==== The state: the app's side ====

impl RichTextEditorState {
    /// The state of an editor showing `doc` (an empty history, the host id
    /// `DEFAULT_HOST_ID`).
    ///
    /// # Arguments
    ///
    /// * `doc` - Doc parameter (`RichTextDoc`, passed as `RichTextDoc`).
    ///
    /// # Returns
    ///
    /// A newly constructed `RichTextEditorState` instance ready for configuration or use.
    #[must_use]
    pub fn create(doc: RichTextDoc) -> Self {
        let mut doc = doc;
        doc.normalize();
        Self {
            doc,
            history: RichTextHistory::create(),
            host_id: AzString::from_const_str(DEFAULT_HOST_ID),
            caret_block: 0,
            caret_byte: 0,
            revision: 0,
            typing: OptionRichTypingStyle::None,
            document: new_document(),
            caret_id: 0,
        }
    }

    /// The document (a copy).
    #[must_use]
    pub fn get_doc(&self) -> RichTextDoc {
        self.doc.clone()
    }

    /// Shows another document from now on, with an empty undo history (for a new text of the same one, as one step of its history, use `replace_doc`).
    pub fn set_doc(&mut self, doc: RichTextDoc) {
        let mut doc = doc;
        doc.normalize();
        self.doc = doc;
        self.history.clear();
        self.typing = OptionRichTypingStyle::None;
        self.caret_block = 0;
        self.caret_byte = 0;
        self.revision += 1;
        self.document = new_document();
    }

    /// Replaces the live editor's document as a single undoable step and returns `Update::RefreshDom`.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `doc` - Doc parameter (`RichTextDoc`, passed as `RichTextDoc`).
    ///
    /// # Returns
    ///
    /// Resulting `Update` value from `RichTextEditorState::replace_doc`.
    pub fn replace_doc(&mut self, mut info: CallbackInfo, doc: RichTextDoc) -> Update {
        let host = self.host_node(&info);
        let _ = self.sync_text(&mut info, false);
        let mut doc = doc;
        doc.normalize();
        self.history.record(&self.doc, RichEditGroup::None);
        self.show_doc(&mut info, host, doc);
        Update::RefreshDom
    }

    /// The formats text typed at the caret takes: the typing style when one
    /// was set there, else the run before the caret's (a toolbar's pressed
    /// buttons).
    #[must_use]
    pub fn current_formats(&self) -> RichFormats {
        self.formats_at(self.caret_block, self.caret_byte)
    }

    /// Returns the active font at the caret (from pending typing style or preceding run; empty family or `0` size indicates editor default).
    #[must_use]
    pub fn current_font(&self) -> RichFont {
        self.font_at(self.caret_block, self.caret_byte)
    }

    /// The kind of the caret's block.
    #[must_use]
    pub fn current_kind(&self) -> RichBlockKind {
        self.doc
            .block(self.caret_block)
            .map_or_default(|b| b.kind.clone())
    }

    /// Whether the caret's block is of `kind`'s family (a toolbar's or a
    /// ribbon's block button shows pressed).
    #[must_use]
    pub fn is_current_kind(&self, kind: RichBlockKind) -> bool {
        self.current_kind().same_family(&kind)
    }

    /// Whether text typed at the caret takes `format` (a toolbar's or a
    /// ribbon's format button shows pressed).
    #[must_use]
    pub fn is_current_format(&self, format: RichFormat) -> bool {
        self.current_formats().has(format)
    }

    /// Whether the caret's block is quoted.
    #[must_use]
    pub fn is_current_quoted(&self) -> bool {
        self.doc
            .block(self.caret_block)
            .is_some_and(|b| b.quote_depth > 0)
    }

    /// Whether there is a step to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether there is an undone step to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// The editing host in the window `info` runs in (looked up by
    /// `host_id`), if the editor is there.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`*const CallbackInfo`, `*const CallbackInfo` callback wrapper).
    ///
    /// # Returns
    ///
    /// `OptionDomNodeId::Some(DomNodeId)` when available, or `OptionDomNodeId::None` if absent.
    #[must_use]
    pub fn host_node(&self, info: &CallbackInfo) -> Option<DomNodeId> {
        let id = self.host_id.as_str();
        let hit = info.get_hit_node();
        [hit.dom, DomId::ROOT_ID]
            .into_iter()
            .find_map(|dom| {
                let node = info.get_node_id_by_id_attribute(dom, id)?;
                Some(DomNodeId {
                    dom,
                    node: NodeHierarchyItemId::from_crate_internal(Some(node)),
                })
            })
            .or_else(|| host_of(info, self.named(), hit).map(|(host, _)| host))
            .or_else(|| caret_host(info, self.named()))
    }

    /// Puts the keyboard focus into the editor (after a button of the app
    /// took it).
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    pub fn focus(&self, mut info: CallbackInfo) {
        if let Some(host) = self.host_node(&info) {
            info.set_focus(FocusTarget::Id(host));
        }
    }

    /// Flushes pending typed edits into `doc` (call before reading `doc` from external callbacks) and returns whether the document changed.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    ///
    /// # Returns
    ///
    /// `true` if `sync` succeeded or matched, or `false` otherwise.
    pub fn sync(&mut self, mut info: CallbackInfo) -> bool {
        self.sync_text(&mut info, false).0
    }

    /// Returns the editor's active text selection spans (empty for a caret), suitable for toolbar commands such as `set_link_on`.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    ///
    /// # Returns
    ///
    /// The requested selection as `RichTextSpanVec` (passed as `RichTextSpanVec`).
    #[must_use]
    pub fn get_selection(&self, info: CallbackInfo) -> RichTextSpanVec {
        let spans: Vec<RichTextSpan> = selection_in(&info, self.named())
            .into_iter()
            .map(|(block, start, end)| RichTextSpan { block, start, end })
            .collect();
        RichTextSpanVec::from_vec(spans)
    }

    /// Returns where this person is in the text: every selection, and every caret as a span whose `start` is its `end`.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    ///
    /// # Returns
    ///
    /// The places as `RichTextSpanVec`, empty when nobody has written or clicked in the text yet.
    #[must_use]
    pub fn get_places(&self, info: CallbackInfo) -> RichTextSpanVec {
        let spans = touched_in(&info, self.named()).into_iter();
        RichTextSpanVec::from_vec(spans.map(|(block, start, end)| RichTextSpan { block, start, end }).collect())
    }

    /// Shows the document after a change somebody else made, and where everybody else is in it.
    ///
    /// - It is no step of this person's undo, and their steps take the change in: an undo removes nothing the other person wrote.
    /// - Carets and selections of this person stay at their letters. The focus and the scroll position stay.
    /// - Letters this state has not heard of yet stay in the text. Call `sync` before, and put them into the shared document, to have them in `doc`.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `doc` - The whole document as it is now.
    /// * `people` - Everybody else who is in the document, one entry for each caret (`RichPersonVec`).
    ///
    /// # Returns
    ///
    /// `Update::RefreshDom` when the document changed, or `Update::DoNothing` when only the people did.
    pub fn take_in(&mut self, mut info: CallbackInfo, doc: RichTextDoc, people: RichPersonVec) -> Update {
        let known = self.doc.clone();
        let (has_new_letters, _) = self.sync_text(&mut info, false);
        let mut doc = doc;
        doc.normalize();
        if has_new_letters {
            doc = both_of(self.doc.clone(), known.blocks(), doc.blocks());
        }
        if doc == self.doc {
            self.show_people_in(&mut info, &people, false);
            return Update::DoNothing;
        }
        let own = self.own_places(&info);
        let before = core::mem::replace(&mut self.doc, doc);
        self.history.take_in(before.blocks(), self.doc.blocks());
        self.revision += 1;
        self.keep_places(&mut info, before.blocks(), own);
        self.show_people_in(&mut info, &people, true);
        Update::RefreshDom
    }

    /// Shows where other people are in the text, in place of those shown before; nobody of them edits here.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `people` - Everybody else who is in the document, one entry for each caret (`RichPersonVec`).
    pub fn show_people(&self, mut info: CallbackInfo, people: RichPersonVec) {
        self.show_people_in(&mut info, &people, false);
    }

    /// Applies link `url` to `spans` (or inserts a linked URL at the caret if `spans` is empty; empty `url` removes links) and returns `Update::RefreshDom` on change.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `spans` - Spans parameter (`RichTextSpanVec`, passed as `RichTextSpanVec`).
    /// * `url` - Target URL string (for example `"https://example.com/data.json"`).
    ///
    /// # Returns
    ///
    /// Resulting `Update` value from `RichTextEditorState::set_link_on`.
    pub fn set_link_on(
        &mut self,
        mut info: CallbackInfo,
        spans: RichTextSpanVec,
        url: AzString,
    ) -> Update {
        let _ = self.sync_text(&mut info, false);
        let spans: Vec<(usize, usize, usize)> = spans
            .as_ref()
            .iter()
            .map(|s| (s.block, s.start, s.end))
            .collect();
        let (block, byte) = (self.caret_block, self.caret_byte);
        let url = url.as_str().trim();
        let link = if url.is_empty() { None } else { Some(url) };
        let before = self.doc.clone();
        if !self.link_spans(&spans, block, byte, link) {
            return Update::DoNothing;
        }
        self.history.record(&before, RichEditGroup::None);
        self.revision += 1;
        Update::RefreshDom
    }

    /// Applies a ribbon or toolbar `command` to the document after flushing pending typed text.
    ///
    /// - A button takes the focus from the text. The command is for the caret and the selection as they were
    ///   then, and the focus goes back to them: the app does not have to put it there.
    /// - Returns `Update::RefreshDom` when the document changes so the editor rebuilds from this state.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `command` - Command parameter (`RichTextCommand`, passed as `RichTextCommand`).
    ///
    /// # Returns
    ///
    /// Resulting `Update` value from `RichTextEditorState::apply_command`.
    pub fn apply_command(&mut self, mut info: CallbackInfo, command: RichTextCommand) -> Update {
        let _ = self.sync_text(&mut info, false);
        match self.go_back_to_the_caret(&mut info, &command) {
            Some(host) => self.run_command(&mut info, host, &command, true),
            None => Update::DoNothing,
        }
    }
}

/// Where this person is in the text of an editor, before somebody else's change comes into it.
struct OwnPlaces {
    dom: DomId,
    how: PlacedCarets,
    /// From an anchor to a caret, each a block and a byte of its text; the primary last.
    places: Vec<((usize, usize), (usize, usize))>,
    /// In a table: the way from its block to the cell.
    path: Vec<u32>,
}

// ==== The state: the engine's side ====

/// The child-index path from `host` down to `node` (empty: the host).
fn path_in_host(info: &CallbackInfo, host: DomNodeId, node: DomNodeId) -> Option<Vec<u32>> {
    if node == host {
        return Some(Vec::new());
    }
    info.get_node_child_index_path(host, node)
        .into_option()
        .map(|path| path.as_ref().to_vec())
}

/// Where a page host stands in the document, read from its DOM id: its
/// first block, the byte of that block it starts at (0: the whole block),
/// and where it stops when its last block goes on to the next page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PagePlace {
    /// The document index of the host's first block.
    pub first: usize,
    /// The byte of `first` the host starts at.
    pub start_byte: usize,
    /// The block the next page starts inside, and the byte: the host's
    /// last block ends there.
    pub cut: Option<(usize, usize)>,
}

/// The place a page host's id (`<host id>-page-...`) names.
pub(crate) fn page_place(host_id: &str, id: &str) -> Option<PagePlace> {
    let rest = id.strip_prefix(host_id)?.strip_prefix("-page-")?;
    let (head, cut) = match rest.split_once('~') {
        Some((head, cut)) => (head, Some(cut)),
        None => (rest, None),
    };
    let at = |part: &str| -> Option<(usize, usize)> {
        match part.split_once('@') {
            Some((block, byte)) => Some((block.parse().ok()?, byte.parse().ok()?)),
            None => Some((part.parse().ok()?, 0)),
        }
    };
    let (first, start_byte) = at(head)?;
    let cut = match cut {
        Some(cut) => Some(at(cut)?),
        None => None,
    };
    Some(PagePlace {
        first,
        start_byte,
        cut: cut.filter(|(_, byte)| *byte > 0),
    })
}

/// A block's whole text from what one of its parts shows: `seen` is the
/// part from byte `from` of the block's `old` text up to `to` (the block's
/// end when `None`); the rest of `old` stays around it.
pub(crate) fn whole_text(old: &str, seen: &str, from: usize, to: Option<usize>) -> String {
    use crate::widgets::rich_text::doc::floor_char_boundary;
    let from = floor_char_boundary(old, from);
    let to = to.map_or(old.len(), |to| floor_char_boundary(old, to)).max(from);
    let mut whole = String::with_capacity(from + seen.len() + old.len() - to);
    whole.push_str(&old[..from]);
    whole.push_str(seen);
    whole.push_str(&old[to..]);
    whole
}

/// A paste of several blocks into a page, with the text the page does not
/// show put back around it. The parts the engine hands over are what the
/// page showed: only the tail of its first block when the page starts inside
/// that block, only the head of its last when the next page starts inside
/// it. The head before the page and the tail after it go back around the
/// pasted parts, with their formats, before the model replaces blocks
/// `start..end`.
fn with_cut_ends(
    doc: &RichTextDoc,
    start: usize,
    end: usize,
    place: Option<PagePlace>,
    mut pasted: Vec<crate::widgets::rich_text::doc::PastedBlock>,
) -> Vec<crate::widgets::rich_text::doc::PastedBlock> {
    use crate::widgets::rich_text::doc::{floor_char_boundary, normalize_runs, slice_runs};
    let Some(place) = place else {
        return pasted;
    };
    if start == place.first && place.start_byte > 0 {
        if let (Some(block), Some(first)) = (doc.block(start), pasted.first_mut()) {
            let text = block.flat();
            let head = floor_char_boundary(&text, place.start_byte);
            let mut runs = slice_runs(block.runs.as_ref(), 0, head);
            runs.append(&mut first.runs);
            normalize_runs(&mut runs);
            first.runs = runs;
        }
    }
    if let Some((_, cut)) = place.cut.filter(|(block, _)| end > start && *block == end - 1) {
        if let (Some(block), Some(last)) = (doc.block(end - 1), pasted.last_mut()) {
            let text = block.flat();
            let tail = floor_char_boundary(&text, cut);
            last.runs
                .extend(slice_runs(block.runs.as_ref(), tail, text.len()));
            normalize_runs(&mut last.runs);
        }
    }
    pasted
}

/// The text of a block after Backspace (`forward` false) or Delete at
/// `byte`, and the byte the caret lands on: the one character before (or
/// after) `byte` goes. `None` at the text's start (or end).
fn delete_char_at(text: &str, byte: usize, forward: bool) -> Option<(String, usize)> {
    let at = crate::widgets::rich_text::doc::floor_char_boundary(text, byte.min(text.len()));
    let (from, to) = if forward {
        let next = text[at..].chars().next()?;
        (at, at + next.len_utf8())
    } else {
        let previous = text[..at].chars().next_back()?;
        (at - previous.len_utf8(), at)
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..from]);
    out.push_str(&text[to..]);
    Some((out, from))
}

/// The DOM id of the editing host of the page from `start` to `stop`
/// ([`RichTextEditor::page_doms_at`]): `<host id>-page-<first block>`,
/// `@<byte>` when it starts inside that block, `~<block>@<byte>` when its
/// last block goes on to the next page ([`page_place`] reads it back).
fn page_host_id(host_id: &str, start: (usize, usize), stop: (usize, usize)) -> String {
    let at = if start.1 > 0 { format!("@{}", start.1) } else { String::new() };
    let until = if stop.1 > 0 { format!("~{}@{}", stop.0, stop.1) } else { String::new() };
    format!("{host_id}-page-{}{at}{until}", start.0)
}

/// The editor on the page a state speaks of: the DOM id of its host, and the document it was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Editor<'a> {
    pub id: &'a str,
    pub document: u64,
}

/// What the host of a document says about itself.
const DOCUMENT_ATTRIBUTE: &str = "data-document";

impl Editor<'_> {
    /// Whether `host` shows this document. After an app has taken another state the page still shows the
    /// document before until it is built again: what stands there is none of this one's.
    pub(crate) fn is_shown_in(self, info: &CallbackInfo, host: DomNodeId) -> bool {
        let shown = info.get_layout_window().layout_results.get(&host.dom).and_then(|page| {
            let nodes = page.styled_dom.node_data.as_container();
            let node = nodes.get(host.node.into_crate_internal()?)?;
            node.attributes().as_ref().iter().find_map(|attribute| match attribute {
                AttributeType::Data(data) if data.attr_name.as_str() == DOCUMENT_ATTRIBUTE => {
                    data.value.as_str().parse::<u64>().ok()
                }
                _ => None,
            })
        });
        shown == Some(self.document)
    }
}

/// The editing host `node` is in (or is) - the editor's one host (DOM id
/// `host_id`) or one of its pages (`<host_id>-page-...`) - and where that
/// host stands in the document (the one host: from its start, whole).
fn host_of(info: &CallbackInfo, editor: Editor<'_>, node: DomNodeId) -> Option<(DomNodeId, PagePlace)> {
    let mut current = Some(node);
    while let Some(n) = current {
        if let Some(id) = info.get_node_id(n) {
            let id = id.as_str();
            let is_here = || editor.is_shown_in(info, n);
            if id == editor.id && is_here() {
                return Some((
                    n,
                    PagePlace {
                        first: 0,
                        start_byte: 0,
                        cut: None,
                    },
                ));
            }
            if let Some(place) = page_place(editor.id, id).filter(|_| is_here()) {
                return Some((n, place));
            }
        }
        current = info.get_parent(n);
    }
    None
}

/// The bytes of block `block`'s text the element `node` is in shows: from
/// where its page starts (the page's first element) up to where the page
/// stops (its last element, when the next page starts inside it).
fn part_bounds(info: &CallbackInfo, editor: Editor<'_>, node: DomNodeId, block: usize) -> (usize, Option<usize>) {
    let Some((_, place)) = host_of(info, editor, node) else {
        return (0, None);
    };
    let from = if block == place.first { place.start_byte } else { 0 };
    let to = place.cut.filter(|(cut, _)| *cut == block).map(|(_, byte)| byte);
    (from, to)
}

/// The model path of `node`: `[block, ...]` with the block's index in the
/// DOCUMENT (a page's first block added to its index on the page); empty
/// for a host. `None` for a node outside every host of this editor.
fn model_path(info: &CallbackInfo, editor: Editor<'_>, node: DomNodeId) -> Option<Vec<u32>> {
    let (host, place) = host_of(info, editor, node)?;
    let mut path = path_in_host(info, host, node)?;
    if let Some(block) = path.first_mut() {
        *block += place.first as u32;
    }
    Some(path)
}

/// The document block `node` is (or is in).
fn block_of(info: &CallbackInfo, editor: Editor<'_>, node: DomNodeId) -> Option<usize> {
    model_path(info, editor, node)?
        .first()
        .map(|b| *b as usize)
}

/// The caret, or the place it had when a button took the focus from the text: that button's command is
/// meant for it.
fn caret_position(info: &CallbackInfo, editor: Editor<'_>) -> Option<azul_core::selection::DocumentPosition> {
    live_caret(info, editor).or_else(|| info.get_left_document_caret())
}

/// The caret while a text of this editor is edited.
fn live_caret(info: &CallbackInfo, editor: Editor<'_>) -> Option<azul_core::selection::DocumentPosition> {
    info.get_document_caret().into_option().filter(|caret| host_of(info, editor, caret.node).is_some())
}

/// The caret as `(block, byte in the block's text)`, when there is one in
/// a host of this editor.
fn caret_in(info: &CallbackInfo, editor: Editor<'_>) -> Option<(usize, usize)> {
    let position = caret_position(info, editor)?;
    let block = block_of(info, editor, position.node)?;
    let (from, _) = part_bounds(info, editor, position.node, block);
    Some((block, from + position.text_byte as usize))
}

/// The caret's model path (`[block, row, cell]` in a table).
fn caret_path(info: &CallbackInfo, editor: Editor<'_>) -> Option<(Vec<u32>, usize)> {
    let position = info.get_document_caret().into_option()?;
    let path = model_path(info, editor, position.node)?;
    let from = path
        .first()
        .map_or(0, |block| part_bounds(info, editor, position.node, *block as usize).0);
    Some((path, from + position.text_byte as usize))
}

/// The host of this editor the caret is in (a page's, in a paged editor).
fn caret_host(info: &CallbackInfo, editor: Editor<'_>) -> Option<DomNodeId> {
    let position = caret_position(info, editor)?;
    host_of(info, editor, position.node).map(|(host, _)| host)
}

/// The selection as `(block, start, end)` spans; empty for a caret.
fn selection_in(info: &CallbackInfo, editor: Editor<'_>) -> Vec<(usize, usize, usize)> {
    touched_in(info, editor).into_iter().filter(|(_, start, end)| end > start).collect()
}

/// The same with the places of which no letter is selected: the empty lines in between, and every caret.
fn touched_in(info: &CallbackInfo, editor: Editor<'_>) -> Vec<(usize, usize, usize)> {
    spans_of(info, editor, &info.get_layout_window().places_for_a_command())
}

/// Places of the page as `(block, start, end)` of the document.
fn spans_of(info: &CallbackInfo, editor: Editor<'_>, places: &[DocumentSelectionSpan]) -> Vec<(usize, usize, usize)> {
    places
        .iter()
        .filter_map(|s| {
            block_of(info, editor, s.node).map(|b| {
                let (from, _) = part_bounds(info, editor, s.node, b);
                (b, from + s.start_byte as usize, from + s.end_byte as usize)
            })
        })
        .collect()
}

/// The bytes before run `child` of `block` (a split position given as a
/// child index).
fn bytes_before(block: &RichBlock, child: usize) -> usize {
    block
        .runs
        .as_ref()
        .iter()
        .filter(|r| !r.as_str().is_empty())
        .take(child)
        .map(|r| r.as_str().len())
        .sum()
}

/// Where the caret goes in `after`, shown in the place of `before`: behind the last thing that changed. A
/// `caret` in a block that has another look and the same text stays.
pub(crate) fn changed_place(before: &RichTextDoc, after: &RichTextDoc, caret: (usize, usize)) -> (usize, usize) {
    if before == after {
        return caret;
    }
    let (old, new) = (before.blocks(), after.blocks());
    let same = |(a, b): &(&RichBlock, &RichBlock)| a == b;
    let head = old.iter().zip(new).take_while(same).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(same).count();
    let (old, changed) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let has_text = |block: &RichBlock| block.kind.has_text();
    let Some(last) = changed.iter().rposition(has_text) else {
        // Blocks went, or a picture came: the end of the text above it, else the start of the one below.
        let above = new[..head].iter().rposition(has_text).map(|at| (at, new[at].flat().len()));
        let below = || new[head..].iter().position(has_text).map(|at| (head + at, 0));
        return above.or_else(below).unwrap_or((0, 0));
    };
    let text = changed[last].flat();
    let at = match old {
        // As many blocks as before: another look of theirs, or other letters in the last one.
        _ if old.len() == changed.len() => {
            let was = old[last].flat();
            if was != text {
                text.len() - crate::widgets::rich_text::doc::text_diff(&was, &text).1
            } else if (head..head + changed.len()).contains(&caret.0) && new[caret.0].kind.has_text() {
                return (caret.0, caret.1.min(new[caret.0].flat().len()));
            } else {
                text.len()
            }
        }
        // Blocks were split or joined: in front of the end they share.
        [.., was] => {
            let was = was.flat();
            let shared = was.chars().rev().zip(text.chars().rev()).take_while(|(a, b)| a == b);
            text.len() - shared.map(|(a, _)| a.len_utf8()).sum::<usize>()
        }
        [] => text.len(),
    };
    (head + last, at)
}

/// Whether a block that changes from kind `a` to kind `b` is the same element after the rebuild, with
/// its text numbered alike: the caret on it stays by itself then, and so does what is selected in it.
fn keeps_its_element(a: &RichBlockKind, b: &RichBlockKind) -> bool {
    a.same_family(b)
}

/// The engine's typing-style format for a model format (inline code has
/// none: the editor rebuilds instead).
const fn engine_format(format: RichFormat) -> Option<TextFormat> {
    match format {
        RichFormat::Bold => Some(TextFormat::Bold),
        RichFormat::Italic => Some(TextFormat::Italic),
        RichFormat::Underline => Some(TextFormat::Underline),
        RichFormat::Strike => Some(TextFormat::Strikethrough),
        RichFormat::Code => None,
    }
}

/// `formats` with the bold / italic / underline / strike the ENGINE has
/// (its edit report, its pending format at the caret); inline code stays
/// the model's - the engine has no such format.
const fn with_engine_formats(
    mut formats: RichFormats,
    engine: azul_core::events::TextFormatSet,
) -> RichFormats {
    formats.bold = engine.bold;
    formats.italic = engine.italic;
    formats.underline = engine.underline;
    formats.strike = engine.strikethrough;
    formats
}

/// An edit report's format spans (`DocumentTextEdit::runs`) as
/// `(start, end, formats)` byte spans of the block's text.
fn reported_spans(
    runs: &[azul_core::selection::TextFormatSpan],
) -> Vec<(usize, usize, RichFormats)> {
    runs.iter()
        .map(|span| {
            (
                span.start as usize,
                span.end as usize,
                with_engine_formats(RichFormats::create(), span.formats),
            )
        })
        .collect()
}

impl RichTextEditorState {
    /// Before a button's command: the keyboard goes back to where the text was edited, the host of which is
    /// the answer. A text that has lost its caret to another field (or never had one) gets it back at the
    /// place it was last seen, so that what is typed next stands in the text. `None` for Copy, Cut and Paste
    /// then: what is selected, and where the clipboard goes, nobody has said (it went behind the quoted mail).
    fn go_back_to_the_caret(&self, info: &mut CallbackInfo, command: &RichTextCommand) -> Option<Option<DomNodeId>> {
        let host = self.host_node(info);
        if live_caret(info, self.named()).is_some() {
            return Some(host);
        }
        if let Some(left) = caret_host(info, self.named()) {
            info.set_focus(FocusTarget::Id(left));
            return Some(host);
        }
        if matches!(command, RichTextCommand::Copy | RichTextCommand::Cut | RichTextCommand::Paste) {
            return None;
        }
        let Some((page, node, byte)) = self.last_caret_on_the_page(info) else {
            return Some(host);
        };
        info.set_focus(FocusTarget::Id(page));
        let caret = info.get_layout_window().caret_in_element(node, byte);
        if let (Some(caret), Some(id)) = (caret, node.node.into_crate_internal()) {
            info.set_selection(node.dom, id, azul_core::selection::Selection::Cursor(caret));
        }
        Some(Some(page))
    }

    /// Where the caret was last seen, on the page: the host, the element of the block, the byte of the text
    /// the element shows.
    fn last_caret_on_the_page(&self, info: &CallbackInfo) -> Option<(DomNodeId, DomNodeId, u32)> {
        let (block, byte) = (self.caret_block, self.caret_byte);
        [info.get_hit_node().dom, DomId::ROOT_ID].into_iter().find_map(|dom| {
            // The second is the rest of a block on the page after a cut.
            ["", "-cont"].into_iter().find_map(|part| {
                let id = format!("{}-{block}{part}", self.host_id.as_str());
                let node = info.get_node_id_by_id_attribute(dom, &id)?;
                let node = DomNodeId { dom, node: NodeHierarchyItemId::from_crate_internal(Some(node)) };
                let (host, _) = host_of(info, self.named(), node)?;
                let (from, to) = part_bounds(info, self.named(), node, block);
                let is_here = byte >= from && to.is_none_or(|to| byte <= to);
                is_here.then_some((host, node, u32::try_from(byte - from).ok()?))
            })
        })
    }

    /// The editor on the page this state speaks of.
    pub(crate) fn named(&self) -> Editor<'_> {
        Editor { id: self.host_id.as_str(), document: self.document }
    }

    /// The formats text typed at byte `at` of block `block` takes.
    fn formats_at(&self, block: usize, at: usize) -> RichFormats {
        if let Some(typing) = self.typing.as_ref() {
            if typing.block == block && typing.at == at {
                return typing.formats;
            }
        }
        self.doc.formats_at(block, at)
    }

    /// The font text typed at byte `at` of block `block` takes.
    fn font_at(&self, block: usize, at: usize) -> RichFont {
        if let Some(typing) = self.typing.as_ref() {
            if typing.block == block && typing.at == at {
                return typing.font.clone();
            }
        }
        self.doc.font_at(block, at)
    }

    /// Remembers where the engine's caret is.
    fn track_caret(&mut self, info: &CallbackInfo) {
        if let Some((block, byte)) = caret_in(info, self.named()) {
            self.caret_block = block;
            self.caret_byte = byte;
        }
    }

    /// Whether the edit of `block` from `old` to `new`, which left the caret at `caret`, goes on where the last
    /// one ended: letters behind it, or a Backspace or Delete there. Typing at another place, and over what
    /// is selected, is a step of its own for the undo.
    fn goes_on_at_the_caret(&self, caret: Option<(usize, usize)>, block: usize, old: &str, new: &str) -> bool {
        let Some((_, at)) = caret.filter(|(b, _)| *b == block && self.caret_block == block) else {
            return false;
        };
        let (prefix, suffix) = crate::widgets::rich_text::doc::text_diff(old, new);
        let (removed, inserted) = (old.len() - prefix - suffix, new.len() - prefix - suffix);
        match (removed, inserted) {
            (0, _) => at == self.caret_byte + inserted,
            (_, 0) => at == self.caret_byte || at + removed == self.caret_byte,
            _ => false,
        }
    }

    /// The caret as a key finds it: one that was moved since the last edit begins a new step for the undo.
    fn follow_the_caret(&mut self, info: &CallbackInfo) {
        let last = (self.caret_block, self.caret_byte);
        self.track_caret(info);
        if last != (self.caret_block, self.caret_byte) {
            self.history.break_group();
        }
    }

    /// The typing style (formats and font) for an edit of `block` from
    /// `old` to `new`, moved past the inserted text; `None` (and dropped)
    /// for any other edit.
    fn typing_for(&mut self, block: usize, old: &str, new: &str, caret: Option<usize>) -> Option<(RichFormats, RichFont)> {
        let typing = self.typing.as_ref().cloned()?;
        self.typing = OptionRichTypingStyle::None;
        let (prefix, suffix) = crate::widgets::rich_text::doc::text_diff_at(old, new, caret);
        let removed = old.len() - prefix - suffix;
        let inserted = new.len() - prefix - suffix;
        if typing.block != block || removed != 0 || inserted == 0 || prefix != typing.at {
            return None;
        }
        let style = (typing.formats, typing.font.clone());
        self.typing = OptionRichTypingStyle::Some(RichTypingStyle {
            at: prefix + inserted,
            ..typing
        });
        Some(style)
    }

    /// Folds the engine's unsynced text edits of the host into the document
    /// and acks them. Returns `(changed, rebuild)`: a Markdown shortcut (with
    /// `shortcuts`) or a typing style the engine cannot paint (inline code)
    /// asks for a new DOM.
    pub(crate) fn sync_text(&mut self, info: &mut CallbackInfo, shortcuts: bool) -> (bool, bool) {
        let edits = info.get_unsynced_text_edits();
        let edits = edits.as_ref();
        if edits.is_empty() {
            return (false, false);
        }
        // Every host of this editor (its one host, or its pages).
        let name = self.host_id.clone();
        let shown = Editor { id: name.as_str(), document: self.document };
        let mut max_revision = 0u64;
        let mut changed = false;
        let mut rebuild = false;
        let mut placed = false;
        // What one notice tells is one step for the undo, in however many lines: a letter goes to all carets at
        // once. The line of the person's caret says whether the last step goes on.
        let told: Vec<(usize, String, String)> = edits
            .iter()
            .filter_map(|edit| {
                let block = *model_path(info, shown, edit.node)?.first()? as usize;
                let old = self.doc.block(block).filter(|b| b.kind.has_text())?.flat();
                let (from, to) = part_bounds(info, shown, edit.node, block);
                let new = whole_text(&old, edit.text.as_str(), from, to);
                (old != new).then_some((block, old, new))
            })
            .collect();
        let caret = caret_in(info, shown);
        let at_the_caret = told.iter().find(|(block, ..)| caret.is_some_and(|(at, _)| at == *block));
        if let Some((block, old, new)) = at_the_caret.or(told.first()) {
            let carets = info.get_layout_window().text_edit_manager.multi_cursor.as_ref();
            let caret_id = carets.and_then(|carets| carets.get_primary()).map_or(0, |caret| caret.id.inner);
            if caret_id != self.caret_id || !self.goes_on_at_the_caret(caret, *block, old, new) {
                self.history.break_group();
            }
            self.caret_id = caret_id;
            // What was taken away is a step of its own: a paragraph written and then deleted is there again
            // after one undo.
            let (prefix, suffix) = crate::widgets::rich_text::doc::text_diff(old, new);
            let is_deleted = new.len() == prefix + suffix;
            self.history.record(
                &self.doc,
                if is_deleted { RichEditGroup::Deleting(*block) } else { RichEditGroup::Typing(*block) },
            );
        }
        for edit in edits {
            max_revision = max_revision.max(edit.revision);
            let Some(path) = model_path(info, shown, edit.node) else {
                continue; // not this editor's text (a text field beside it)
            };
            let Some(&first) = path.first() else {
                continue;
            };
            let block = first as usize;
            let seen = edit.text.as_str();
            if let Some(RichBlockKind::Table(table)) = self.doc.block(block).map(|b| &b.kind) {
                let new = seen;
                // Typing into a cell: `[block, row, cell]`.
                if let (Some(&row), Some(&cell)) = (path.get(1), path.get(2)) {
                    let old = table
                        .rows
                        .as_ref()
                        .get(row as usize)
                        .map(|r| r.cell(cell as usize).to_string());
                    if old.as_deref().is_some_and(|old| old != new) {
                        self.history.record(&self.doc, RichEditGroup::Typing(block));
                        changed |= self
                            .doc
                            .set_table_cell(block, row as usize, cell as usize, new);
                    }
                }
                continue;
            }
            let Some(old) = self.doc.block(block).map(RichBlock::flat) else {
                continue;
            };
            // A part of a block a page cut: the rest of its text stays.
            let (from, to) = part_bounds(info, shown, edit.node, block);
            let whole;
            let new = if from > 0 || to.is_some() {
                whole = whole_text(&old, seen, from, to);
                whole.as_str()
            } else {
                seen
            };
            if old == new {
                continue;
            }
            // (Of several people's carets only this person's is known here.)
            let at = caret.filter(|(at, _)| *at == block).map(|(_, byte)| byte);
            let (prefix, suffix) = crate::widgets::rich_text::doc::text_diff_at(&old, new, at);
            // The font the engine drew the new text in: the run it was
            // typed into continues (the run on the left).
            let drawn_font = self.doc.font_at(block, prefix);
            let typing = self.typing_for(block, &old, new, at);
            let (typing_formats, typing_font) = match &typing {
                Some((formats, font)) => (Some(*formats), Some(font.clone())),
                None => (None, None),
            };
            if self
                .doc
                .sync_block_text_with(block, new, typing_formats, typing_font, at)
            {
                changed = true;
                // The new text's bold / italic / underline / strike are the
                // engine's (its typing style at a caret, a formatted paste):
                // the edit report carries them, no mirror guesses them.
                // The engine reports its spans in the part it shows.
                let spans: Vec<(usize, usize, RichFormats)> = reported_spans(edit.runs.as_ref())
                    .into_iter()
                    .map(|(start, end, formats)| (start + from, end + from, formats))
                    .collect();
                let _ = self.doc.apply_reported_formats(block, prefix, new.len() - suffix, &spans);
                // A typing style the engine cannot paint in place: inline
                // code, or a font other than the run's it typed into.
                if typing
                    .as_ref()
                    .is_some_and(|(formats, font)| formats.code || *font != drawn_font)
                {
                    rebuild = true;
                }
                if shortcuts {
                    let kind = self.doc.block(block).map(|b| b.kind.clone());
                    if let Some(shortcut) = kind.and_then(|k| typed_shortcut(&k, &old, new)) {
                        // A step of its own: an undo gives the mark back as it was typed.
                        self.history.record(&self.doc, RichEditGroup::None);
                        self.doc.apply_shortcut(block, &shortcut);
                        // The caret of the person who typed it. When a second person did, the first
                        // one's caret is in another block, and stays there.
                        if let Some((at, byte)) = caret_in(info, shown).filter(|(at, _)| *at == block) {
                            self.put_caret(info, None, at, byte.saturating_sub(shortcut.strip));
                            placed = true;
                        }
                        self.history.break_group();
                        rebuild = true;
                    }
                }
            }
            if !placed {
                self.caret_block = block;
            }
        }
        // The caret of the person at this computer: a second one may have typed in another block.
        if !placed {
            self.track_caret(info);
        }
        if max_revision > 0 {
            info.mark_text_revision_synced(max_revision);
        }
        if changed {
            self.revision += 1;
        }
        (changed, rebuild)
    }

    /// The engine's structural edit (Enter's split, Backspace's / Delete's
    /// merge, a delete, type-over or paste across blocks) applied to the
    /// document and acknowledged - WITHOUT an inverse: the editor's history
    /// is the one history. Returns whether the document changed (the edit,
    /// or typing folded in first).
    fn apply_document_edit(&mut self, info: &mut CallbackInfo) -> bool {
        use crate::managers::changeset::DocumentOperation;

        let Some(changeset) = info.get_document_edit_clone().into_option() else {
            return false;
        };
        let (synced, _) = self.sync_text(info, false);
        let name = self.host_id.clone();
        let host_id = Editor { id: name.as_str(), document: self.document };
        let caret = caret_in(info, host_id);
        let before = self.doc.clone();
        // The empty line behind an object that was pasted last: the engine's own caret would stand in the object.
        let mut behind_object = None;
        let applied = match &changeset.operation {
            DocumentOperation::SplitNode(split) => {
                let target = block_of(info, host_id, split.node);
                target
                    .and_then(|b| {
                        let at = match caret {
                            Some((cb, byte)) if cb == b => byte,
                            _ => self.doc.block(b).map_or(0, |block| {
                                // The child index counts the runs of the part
                                // a page shows, when a page cut the block.
                                let (from, to) = part_bounds(info, host_id, split.node, b);
                                let mut part = block.clone();
                                if from > 0 || to.is_some() {
                                    part.set_runs(crate::widgets::rich_text::doc::slice_runs(
                                        block.runs.as_ref(),
                                        from,
                                        to.unwrap_or_else(|| block.flat().len()),
                                    ));
                                }
                                from + bytes_before(&part, split.at.child_index as usize)
                                    + split.at.text_byte.into_option().unwrap_or(0) as usize
                            }),
                        };
                        self.doc.split_block(b, at)
                    })
                    .is_some()
            }
            DocumentOperation::MergeNodes(merge) => {
                match (
                    block_of(info, host_id, merge.first),
                    block_of(info, host_id, merge.second),
                ) {
                    (Some(first), Some(second)) if second == first + 1 => self
                        .doc
                        .merge_into_previous(second, merge.join.text_byte.into_option().is_some())
                        .is_some(),
                    _ => false,
                }
            }
            DocumentOperation::ReplaceChildren(replace)
                if host_of(info, host_id, replace.parent).is_some_and(|(h, _)| h == replace.parent) =>
            {
                // The host's (a page's) children are blocks `first..`.
                let place = host_of(info, host_id, replace.parent).map(|(_, place)| place);
                let first = place.map_or(0, |p| p.first);
                let (start, end) = (first + replace.start as usize, first + replace.end as usize);
                let parts: &[Dom] = replace.content.children.as_ref();
                let objects = rich_objects::known(parts, &self.doc, &self.history);
                if parts.len() <= 1 && objects.is_empty() {
                    // A delete or a type-over across blocks: one block whose
                    // text is the head of the first and the tail of the last;
                    // the model keeps both ends' formats.
                    let mut joined = String::new();
                    // A page that starts inside its first block shows only
                    // that block's tail; one that stops inside its last only
                    // that block's head: the rest of their texts stays.
                    if let Some(p) = place.filter(|p| start == p.first && p.start_byte > 0) {
                        if let Some(text) = self.doc.block(start).map(RichBlock::flat) {
                            let head = crate::widgets::rich_text::doc::floor_char_boundary(&text, p.start_byte);
                            joined.push_str(&text[..head]);
                        }
                    }
                    for part in parts {
                        rich_html::dom_text(part, &mut joined);
                    }
                    if let Some((_, cut)) = place
                        .and_then(|p| p.cut)
                        .filter(|(block, _)| end > start && *block == end - 1)
                    {
                        if let Some(text) = self.doc.block(end - 1).map(RichBlock::flat) {
                            let tail = crate::widgets::rich_text::doc::floor_char_boundary(&text, cut);
                            joined.push_str(&text[tail..]);
                        }
                    }
                    self.doc.replace_blocks(start, end, &joined)
                } else {
                    // A paste of several blocks. One that begins or ends with an object gets a line around it: for
                    // the rest of a block that a page cut, and for the caret.
                    let mut pasted = rich_html::blocks_with_objects(parts, objects);
                    let is_object = |part: Option<&PastedBlock>| {
                        part.and_then(|part| part.kind.as_ref()).is_some_and(|kind| !kind.has_text())
                    };
                    if is_object(pasted.first()) && place.is_some_and(|p| start == p.first && p.start_byte > 0) {
                        pasted.insert(0, PastedBlock::default());
                    }
                    let ends_with_object = is_object(pasted.last());
                    if ends_with_object {
                        pasted.push(PastedBlock::default());
                    }
                    let count = pasted.len();
                    let pasted = with_cut_ends(&self.doc, start, end, place, pasted);
                    let is_replaced = !pasted.is_empty() && self.doc.replace_with(start, end, pasted);
                    if is_replaced && ends_with_object {
                        behind_object = Some(start + count - 1);
                    }
                    is_replaced
                }
            }
            _ => false,
        };
        if applied {
            self.history.record(&before, RichEditGroup::None);
            info.mark_document_edit_applied(changeset.id);
            self.typing = OptionRichTypingStyle::None;
            self.revision += 1;
            if let Some(block) = behind_object {
                self.put_caret(info, None, block, 0);
            }
        }
        applied || synced
    }

    /// What a copy of the selection puts on the clipboard, when an object (a picture, a table) lies in it: the engine's
    /// own copy with the HTML that names the object. `None`: the engine's copy says all there is.
    fn copy_with_objects(&mut self, info: &CallbackInfo, target: DomNodeId) -> Option<ClipboardContent> {
        if !info.get_layout_window().selects_across_blocks() {
            return None;
        }
        let touched = spans_of(info, self.named(), &info.get_layout_window().places_for_a_copy());
        let ((first, start, _), (last, _, end)) = (touched.first()?, touched.last()?);
        let html = rich_objects::selection_html(&self.doc, (*first, *start), (*last, *end))?;
        let mut content = info.inspect_copy_changeset(target)?;
        content.html = OptionString::Some(AzString::from(html));
        // The document as it is now stays in the history whatever is typed next: a paste finds the object there.
        self.history.group = RichEditGroup::None;
        Some(content)
    }

    /// What was selected, each part seen from the caret at one of its ends, and every caret beside it; the
    /// primary last.
    #[allow(clippy::type_complexity)] // a pair of places, each a block and a byte of its text
    fn places_of(
        &self,
        touched: &[(usize, usize, usize)],
        is_across: bool,
        caret: (usize, usize),
    ) -> Vec<((usize, usize), (usize, usize))> {
        if let ([first, .., last], true) = (touched, is_across) {
            let (from, to) = ((first.0, first.1), (last.0, last.2));
            return vec![if from == caret { (to, from) } else { (from, to) }];
        }
        let seen = |&(at, start, end): &(usize, usize, usize)| {
            if (at, start) == caret { ((at, end), (at, start)) } else { ((at, start), (at, end)) }
        };
        let mut places: Vec<_> = touched.iter().map(seen).collect();
        places.sort_by_key(|(_, place)| *place == caret);
        places
    }

    /// Where this person is, or was when the focus went away; `None` when they never were in the text.
    fn own_places(&mut self, info: &CallbackInfo) -> Option<OwnPlaces> {
        let editor = self.named();
        let caret = caret_position(info, editor)?;
        let (host, _) = host_of(info, editor, caret.node)?;
        let how = if live_caret(info, editor).is_some() { PlacedCarets::Kept } else { PlacedCarets::Left };
        let way = model_path(info, editor, caret.node)?;
        let (block, path) = way.split_first()?;
        let is_table = self.doc.block(*block as usize).is_some_and(|b| matches!(b.kind, RichBlockKind::Table(_)));
        let path = if is_table { path } else { &[] };
        let places = if path.is_empty() {
            let is_across = info.get_layout_window().selects_across_blocks();
            let touched = touched_in(info, editor);
            self.track_caret(info);
            self.places_of(&touched, is_across, (self.caret_block, self.caret_byte))
        } else {
            let at = (*block as usize, caret.text_byte as usize);
            vec![(at, at)]
        };
        Some(OwnPlaces { dom: host.dom, how, places, path: path.to_vec() })
    }

    /// The carets and what is selected stay at their letters: `own` are the places in `before`, which the
    /// document was until now.
    fn keep_places(&mut self, info: &mut CallbackInfo, before: &[RichBlock], own: Option<OwnPlaces>) {
        let after = self.doc.blocks();
        let is_now = |place| place_after(before, after, place);
        let typing = self.typing.as_ref().map(|typing| {
            let (block, at) = is_now((typing.block, typing.at));
            RichTypingStyle { block, at, ..typing.clone() }
        });
        let seen = place_with_text(after, is_now((self.caret_block, self.caret_byte))).unwrap_or((0, 0));
        let own = own.map(|own| {
            // A text that is as it was, where it was, needs no word: what is being composed there goes on.
            let stays = |(block, byte): (usize, usize)| {
                is_now((block, byte)) == (block, byte) && before.get(block) == after.get(block)
            };
            let all_stay = own.how == PlacedCarets::Kept
                && own.places.iter().all(|(anchor, caret)| stays(*anchor) && stays(*caret));
            let place = |(block, byte): (usize, usize)| {
                let (now, _) = is_now((block, 0));
                let is_cell = !own.path.is_empty() && matches!(after.get(now).map(|b| &b.kind), Some(RichBlockKind::Table(_)));
                let (at, path) = if is_cell {
                    ((now, byte), own.path.clone())
                } else {
                    (place_with_text(after, is_now((block, byte)))?, Vec::new())
                };
                Some(self.place_in_the_next_page(at, path))
            };
            let places = if all_stay {
                Vec::new()
            } else {
                own.places.iter().filter_map(|(anchor, caret)| Some((place(*anchor)?, place(*caret)?))).collect()
            };
            (own.dom, places, own.how)
        });
        (self.caret_block, self.caret_byte) = seen;
        self.typing = typing.map_or(OptionRichTypingStyle::None, OptionRichTypingStyle::Some);
        if let Some((dom, places, how)) = own {
            if !places.is_empty() {
                info.place_carets_after_rebuild(dom, places, how);
            }
        }
    }

    /// A place in the page that is built next.
    fn place_in_the_next_page(&self, (block, byte): (usize, usize), path: Vec<u32>) -> BlockPlace {
        BlockPlace {
            block: AzString::from(format!("{}-{block}", self.host_id.as_str())),
            path,
            byte: u32::try_from(byte).unwrap_or(u32::MAX),
        }
    }

    /// Tells the window who else is in the text; with `waits`, for the page that is about to be built.
    fn show_people_in(&self, info: &mut CallbackInfo, people: &RichPersonVec, waits: bool) {
        let dom = self.host_node(info).map_or(DomId::ROOT_ID, |host| host.dom);
        let place = |block: usize, byte: usize| self.place_in_the_next_page((block, byte), Vec::new());
        let places = people.as_ref().iter().map(|person| crate::people::PersonPlace {
            owner: person.owner,
            name: person.name.clone(),
            color: person.color,
            anchor: place(person.anchor_block, person.anchor_byte),
            caret: place(person.caret_block, person.caret_byte),
        });
        let people = crate::people::People { dom, editor: self.host_id.clone(), places: places.collect() };
        info.show_people(people, waits);
    }

    /// The caret goes to `byte` of block `block` in the page the edit asks for. A block that changes its
    /// kind is another element (a paragraph becomes a list item, a heading), and the caret on the old one
    /// goes with it: what was typed next was typed nowhere, and no app heard of it.
    ///
    /// The block is named by its DOM id, so it is found on whatever page of a paged editor it stands. A
    /// block without a text of its own (a table, a picture) has no caret to give.
    fn put_caret(&mut self, info: &mut CallbackInfo, host: Option<DomNodeId>, block: usize, byte: usize) {
        self.put_carets(info, host, &[((block, byte), (block, byte))]);
    }

    /// The same for several carets, each with the text from its anchor (the first of the two) up to it selected:
    /// what a command changed is selected for the next one, whatever runs its text has now, and over several
    /// blocks when it was. The last one is the primary.
    #[allow(clippy::type_complexity)] // a pair of places, each a block and a byte of its text
    fn put_carets(
        &mut self,
        info: &mut CallbackInfo,
        host: Option<DomNodeId>,
        places: &[((usize, usize), (usize, usize))],
    ) {
        let Some((_, primary)) = places.last() else {
            return;
        };
        (self.caret_block, self.caret_byte) = *primary;
        if !self.doc.block(primary.0).is_some_and(|b| b.kind.has_text()) {
            return;
        }
        let editor = self.named();
        let Some(node) = caret_host(info, editor).or(host) else {
            return;
        };
        // A page that begins inside the block shows its tail as an element of its own.
        let page = host_of(info, editor, node).map(|(_, place)| place);
        let in_the_page = |(block, byte): (usize, usize)| {
            let tail = page.filter(|place| place.first == block && place.start_byte > 0 && byte >= place.start_byte);
            let (suffix, before) = tail.map_or(("", 0), |place| ("-cont", place.start_byte));
            BlockPlace {
                block: AzString::from(format!("{}-{block}{suffix}", editor.id)),
                path: Vec::new(),
                byte: u32::try_from(byte.saturating_sub(before)).unwrap_or(u32::MAX),
            }
        };
        let places = places.iter().map(|(anchor, caret)| (in_the_page(*anchor), in_the_page(*caret))).collect();
        info.place_carets_after_rebuild(node.dom, places, PlacedCarets::Shown);
    }

    /// The blocks a block command acts on: those from the first to the last of a selection, the empty lines and
    /// pictures in between too, or those of every caret; else the one of the last caret this state has heard of.
    fn command_blocks(&self, info: &CallbackInfo, caret: usize) -> Vec<usize> {
        let mut blocks: Vec<usize> = touched_in(info, self.named()).into_iter().map(|(block, ..)| block).collect();
        blocks.dedup();
        match blocks.as_slice() {
            [] => vec![caret],
            [first, .., last] if info.get_layout_window().selects_across_blocks() => (*first..=*last).collect(),
            _ => blocks,
        }
    }

    /// The caret's block and byte (the engine's, else the last seen).
    fn caret_target(&mut self, info: &CallbackInfo) -> (usize, usize) {
        self.track_caret(info);
        let last = self.doc.block_count().saturating_sub(1);
        if self.caret_block > last {
            self.caret_block = last;
            self.caret_byte = 0;
        }
        (self.caret_block, self.caret_byte)
    }

    /// Shows `doc` instead (an undo, a redo, a document put in as one step). The typing style goes, and the
    /// engine drops the editing state of the old content (its overlay, its per-host undo, its structural
    /// history): no second history survives. The caret goes to the end of what changed, where a person looks
    /// for it and types on; it went to the end of the document.
    fn show_doc(&mut self, info: &mut CallbackInfo, host: Option<DomNodeId>, doc: RichTextDoc) {
        let before = core::mem::replace(&mut self.doc, doc);
        let caret = (self.caret_block, self.caret_byte);
        self.typing = OptionRichTypingStyle::None;
        self.revision += 1;
        let host = caret_host(info, self.named()).or(host);
        if let Some(host) = host {
            info.reset_editor_content(host, true);
        }
        let (block, byte) = changed_place(&before, &self.doc, caret);
        self.put_caret(info, host, block, byte);
    }

    /// Links `spans` to `url` (`None`: unlinks them). With no span: a link
    /// is inserted at the caret (`block`, `byte`) as its own text, an unlink
    /// takes the link under the caret. Returns whether the document changed.
    fn link_spans(
        &mut self,
        spans: &[(usize, usize, usize)],
        block: usize,
        byte: usize,
        url: Option<&str>,
    ) -> bool {
        if spans.is_empty() {
            return match url {
                Some(url) => {
                    let run = RichRun::plain(url).with_link(AzString::from(url));
                    self.doc.insert_run(block, byte, run)
                }
                None => match self.doc.link_range_at(block, byte) {
                    Some((s, e)) => self.doc.set_link(block, s, e, None),
                    None => false,
                },
            };
        }
        let mut changed = false;
        for (b, s, e) in spans {
            changed |= self.doc.set_link(*b, *s, *e, url);
        }
        changed
    }

    /// Runs `command`. `paint`: at a caret, a format also asks the engine to
    /// paint the typing style (a button; a key's default action does it
    /// itself). Returns `RefreshDom` when the document changed.
    #[allow(clippy::too_many_lines)]
    fn run_command(
        &mut self,
        info: &mut CallbackInfo,
        host: Option<DomNodeId>,
        command: &RichTextCommand,
        paint: bool,
    ) -> Update {
        let (block, byte) = self.caret_target(info);
        let touched = touched_in(info, self.named());
        let is_across = info.get_layout_window().selects_across_blocks();
        let spans = selection_in(info, self.named());
        let before = self.doc.clone();
        let depth = self.doc.block(block).map_or(0, |b| b.quote_depth);
        let changed = match command {
            RichTextCommand::Undo => {
                return match self.history.undo(&self.doc) {
                    Some(previous) => {
                        self.show_doc(info, host, previous);
                        Update::RefreshDom
                    }
                    None => Update::DoNothing,
                };
            }
            RichTextCommand::Redo => {
                return match self.history.redo(&self.doc) {
                    Some(next) => {
                        self.show_doc(info, host, next);
                        Update::RefreshDom
                    }
                    None => Update::DoNothing,
                };
            }
            RichTextCommand::ToggleFormat(format) => {
                if spans.is_empty() {
                    // At a caret: the typing style of what is typed next -
                    // the engine's pending format there (the run under the
                    // caret with a toggled style on top), toggled.
                    let target = caret_host(info, self.named()).or(host);
                    let mut formats = self.formats_at(block, byte);
                    if let Some(engine) =
                        target.and_then(|h| info.get_typing_formats(h).into_option())
                    {
                        formats = with_engine_formats(formats, engine);
                    }
                    formats.set(*format, !formats.has(*format));
                    self.typing = OptionRichTypingStyle::Some(RichTypingStyle {
                        block,
                        at: byte,
                        formats,
                        font: self.font_at(block, byte),
                    });
                    if paint {
                        if let (Some(host), Some(f)) = (target, engine_format(*format)) {
                            info.toggle_text_format(host, f);
                        }
                    }
                    false
                } else {
                    // Set everywhere when one span lacks it, else clear
                    // everywhere (Bold twice is plain again).
                    let on = !spans
                        .iter()
                        .all(|(b, s, e)| self.doc.has_format(*b, *s, *e, *format));
                    let mut changed = false;
                    for (b, s, e) in &spans {
                        changed |= self.doc.set_format(*b, *s, *e, *format, on);
                    }
                    changed
                }
            }
            RichTextCommand::ToggleKind(kind) => {
                let blocks = self.command_blocks(info, block);
                let undo = blocks
                    .first()
                    .and_then(|b| self.doc.block(*b))
                    .is_some_and(|b| b.kind.same_family(kind));
                let mut changed = false;
                for b in blocks {
                    let Some(current) = self.doc.block(b).map(|x| x.kind.clone()) else {
                        continue;
                    };
                    let next = if undo {
                        RichBlockKind::Paragraph
                    } else if current.is_list() && kind.is_list() {
                        kind.with_indent(current.indent())
                    } else {
                        kind.clone()
                    };
                    changed |= self.doc.set_kind(b, next);
                }
                if changed {
                    self.doc.normalize();
                }
                changed
            }
            RichTextCommand::ToggleQuote => {
                let blocks = self.command_blocks(info, block);
                let quoted = blocks
                    .first()
                    .and_then(|b| self.doc.block(*b))
                    .is_some_and(|b| b.quote_depth > 0);
                let mut changed = false;
                for b in blocks {
                    changed |= self.doc.set_quote_depth(b, u8::from(!quoted));
                }
                changed
            }
            RichTextCommand::Indent | RichTextCommand::Outdent => {
                let delta = if *command == RichTextCommand::Indent { 1 } else { -1 };
                let mut changed = false;
                for b in self.command_blocks(info, block) {
                    changed |= self.doc.indent(b, delta);
                }
                changed
            }
            RichTextCommand::SetAlign(align) => {
                let mut changed = false;
                for b in self.command_blocks(info, block) {
                    changed |= self.doc.set_align(b, *align);
                }
                changed
            }
            RichTextCommand::InsertRule
            | RichTextCommand::InsertPageBreak
            | RichTextCommand::InsertImage(_)
            | RichTextCommand::InsertTable(_) => {
                let kind = match command {
                    RichTextCommand::InsertRule => RichBlockKind::Rule,
                    RichTextCommand::InsertPageBreak => RichBlockKind::PageBreak,
                    RichTextCommand::InsertImage(image) => RichBlockKind::Image(image.clone()),
                    RichTextCommand::InsertTable(size) => RichBlockKind::Table(RichTable::create_empty(
                        size.rows.max(1),
                        size.columns.max(1),
                    )),
                    _ => RichBlockKind::Rule,
                };
                let at = self.doc.insert_after(
                    block,
                    RichBlock::new(kind, Vec::new()).with_quote_depth(depth),
                );
                let after = self
                    .doc
                    .insert_after(at, RichBlock::paragraph("").with_quote_depth(depth));
                self.caret_block = after;
                self.caret_byte = 0;
                true
            }
            RichTextCommand::SetLink(url) => {
                let url = url.as_str().trim();
                !url.is_empty() && self.link_spans(&spans, block, byte, Some(url))
            }
            RichTextCommand::RemoveLink => self.link_spans(&spans, block, byte, None),
            RichTextCommand::ToggleCheck => self.doc.toggle_check(block),
            RichTextCommand::SetFontFamily(_)
            | RichTextCommand::SetFontSize(_)
            | RichTextCommand::SetFontColor(_)
            | RichTextCommand::SetHighlight(_) => {
                let (family, half_points, color, highlight) = match command {
                    RichTextCommand::SetFontFamily(family) => (Some(family.clone()), None, None, None),
                    RichTextCommand::SetFontSize(size) => (None, Some(*size), None, None),
                    RichTextCommand::SetFontColor(color) => (None, None, Some(*color), None),
                    RichTextCommand::SetHighlight(highlight) => (None, None, None, Some(*highlight)),
                    _ => (None, None, None, None),
                };
                if spans.is_empty() {
                    // At a caret: the typing style of what is typed next,
                    // the formats the caret has with the font changed.
                    let target = caret_host(info, self.named()).or(host);
                    let mut formats = self.formats_at(block, byte);
                    if let Some(engine) =
                        target.and_then(|h| info.get_typing_formats(h).into_option())
                    {
                        formats = with_engine_formats(formats, engine);
                    }
                    let mut font = self.font_at(block, byte);
                    if let Some(family) = family {
                        font.family = match family.as_ref() {
                            Some(name) => {
                                crate::widgets::rich_text::doc::normalize_family(name.as_str())
                            }
                            None => OptionString::None,
                        };
                    }
                    if let Some(half_points) = half_points {
                        font.half_points = half_points;
                    }
                    if let Some(color) = color {
                        font.color = color;
                    }
                    if let Some(highlight) = highlight {
                        font.highlight = highlight;
                    }
                    self.typing = OptionRichTypingStyle::Some(RichTypingStyle {
                        block,
                        at: byte,
                        formats,
                        font,
                    });
                    false
                } else {
                    let mut changed = false;
                    for (b, s, e) in &spans {
                        changed |= self.doc.set_font(*b, *s, *e, family.clone(), half_points);
                        changed |= self.doc.set_font_paint(*b, *s, *e, color, highlight);
                    }
                    changed
                }
            }
            RichTextCommand::Copy | RichTextCommand::Cut => {
                // The engine's copy of its selection (the text and its
                // styled runs), then - for a cut - the engine's own delete
                // of it: the deletion comes back as an edit the editor
                // folds in like any other, with its undo step.
                let target = caret_host(info, self.named()).or(host);
                if let Some(target) = target {
                    let content = self
                        .copy_with_objects(info, target)
                        .or_else(|| info.inspect_copy_changeset(target));
                    if let Some(content) = content {
                        info.set_copy_content(target, content);
                        if *command == RichTextCommand::Cut && !spans.is_empty() {
                            info.delete_backward(target);
                        }
                    }
                }
                false
            }
            RichTextCommand::Paste => {
                // The clipboard goes in where a Ctrl/Cmd+V would put it:
                // the host takes the focus first (a ribbon button may hold
                // it), then the engine pastes and reports the edit.
                if let Some(target) = caret_host(info, self.named()).or(host) {
                    info.set_focus(FocusTarget::Id(target));
                    info.paste_from_clipboard();
                }
                false
            }
        };
        if !changed {
            return Update::DoNothing;
        }
        self.history.record(&before, RichEditGroup::None);
        self.revision += 1;
        if !matches!(command, RichTextCommand::ToggleFormat(_)) {
            self.typing = OptionRichTypingStyle::None;
        }
        let selected = match touched[..] {
            [_] if spans.is_empty() => Vec::new(),
            _ => self.places_of(&touched, is_across, (block, byte)),
        };
        match command {
            // What was selected stays so, for the next button ...
            RichTextCommand::ToggleKind(_)
            | RichTextCommand::ToggleQuote
            | RichTextCommand::Indent
            | RichTextCommand::Outdent
            | RichTextCommand::ToggleFormat(_)
            | RichTextCommand::SetAlign(_)
            | RichTextCommand::SetLink(_)
            | RichTextCommand::RemoveLink
            | RichTextCommand::SetFontFamily(_)
            | RichTextCommand::SetFontSize(_)
            | RichTextCommand::SetFontColor(_)
            | RichTextCommand::SetHighlight(_)
                if !selected.is_empty() =>
            {
                self.put_carets(info, host, &selected);
            }
            // ... the block of the caret is another element now ...
            RichTextCommand::ToggleKind(_) | RichTextCommand::Indent | RichTextCommand::Outdent => {
                let kinds = before.block(block).zip(self.doc.block(block));
                if kinds.is_some_and(|(was, is)| !keeps_its_element(&was.kind, &is.kind)) {
                    self.put_caret(info, host, block, byte);
                }
            }
            // ... or the caret goes on below what was put in.
            RichTextCommand::InsertRule
            | RichTextCommand::InsertPageBreak
            | RichTextCommand::InsertImage(_)
            | RichTextCommand::InsertTable(_) => {
                self.put_caret(info, host, self.caret_block, self.caret_byte);
            }
            _ => {}
        }
        Update::RefreshDom
    }
}

// ==== The callbacks (one RefAny per editor) ====

/// What every callback of one editor shares: the editor's live copy of the
/// state (the app's copy follows through `on_change`).
struct EditorData {
    state: RichTextEditorState,
    on_change: OptionRichTextEditorOnChange,
    on_link: OptionRichTextEditorOnLink,
    markdown_shortcuts: bool,
    /// The drag of a table's border in flight (none at rest).
    table_drag: Option<table_handles::TableDrag>,
    /// The last key was Escape: a Tab leaves the text, also in a list.
    tab_leaves: bool,
}

impl EditorData {
    /// Hands the new state to the app.
    fn notify(&self, info: CallbackInfo) -> Update {
        match self.on_change.as_ref() {
            Some(on_change) => {
                on_change
                    .callback
                    .invoke(on_change.refany.clone(), info, self.state.clone())
            }
            None => Update::DoNothing,
        }
    }
}

/// `TextChanged` on the host: the typing goes into the document (no
/// rebuild, unless a Markdown shortcut changed a block).
extern "C" fn on_text_changed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    let shortcuts = editor.markdown_shortcuts;
    let (changed, rebuild) = editor.state.sync_text(&mut info, shortcuts);
    let mut update = if rebuild {
        Update::RefreshDom
    } else {
        Update::DoNothing
    };
    if changed {
        update.max_self(editor.notify(info));
    }
    update
}

/// `DocumentEdit` on the host: the structural edit goes into the document,
/// acknowledged so the engine places the caret at its resume point; a new
/// DOM either way (the applied edit, or - an edit the model cannot take -
/// the engine's preview dropped).
extern "C" fn on_document_edit(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    if editor.state.apply_document_edit(&mut info) {
        let _ = editor.notify(info);
    }
    Update::RefreshDom
}

/// `Copy` on the host: a selection with an object in it goes to the clipboard with the object.
extern "C" fn on_copy(data: RefAny, info: CallbackInfo) -> Update {
    copy_or_cut(data, info, RichTextCommand::Copy)
}

/// `Cut` on the host: the same, and the selection goes out of the document.
extern "C" fn on_cut(data: RefAny, info: CallbackInfo) -> Update {
    copy_or_cut(data, info, RichTextCommand::Cut)
}

fn copy_or_cut(mut data: RefAny, mut info: CallbackInfo, command: RichTextCommand) -> Update {
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let state = &mut guard.state;
    let Some(target) = caret_host(&info, state.named()) else {
        return Update::DoNothing;
    };
    // Without an object the engine copies (and deletes) by itself.
    let Some(content) = state.copy_with_objects(&info, target) else {
        return Update::DoNothing;
    };
    info.prevent_default();
    info.set_copy_content(target, content);
    if command == RichTextCommand::Cut {
        info.delete_backward(target);
    }
    Update::DoNothing
}

/// A click on a check item's box: tick or untick it.
extern "C" fn on_check_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut editor_data, block)) = data
        .downcast_ref::<CheckRef>()
        .map(|r| (r.editor.clone(), r.block))
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = editor_data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    // Typing not folded in yet goes in first.
    let _ = editor.state.sync_text(&mut info, false);
    let before = editor.state.doc.clone();
    if !editor.state.doc.toggle_check(block) {
        return Update::DoNothing;
    }
    editor.state.history.record(&before, RichEditGroup::None);
    editor.state.revision += 1;
    let mut update = Update::RefreshDom;
    update.max_self(editor.notify(info));
    update
}

/// Ctrl / Cmd + click on a link in the text opens it: the app's `on_link`,
/// else the system's handler.
extern "C" fn on_link_click(mut data: RefAny, info: CallbackInfo) -> Update {
    if !info.get_current_keyboard_state().primary_down() {
        return Update::DoNothing;
    }
    let Some((mut editor_data, url)) = data
        .downcast_ref::<LinkRef>()
        .map(|l| (l.editor.clone(), l.url.clone()))
    else {
        return Update::DoNothing;
    };
    let on_link = editor_data
        .downcast_ref::<EditorData>()
        .and_then(|e| e.on_link.as_ref().cloned());
    if let Some(on_link) = on_link {
        on_link
            .callback
            .invoke(on_link.refany.clone(), info, AzString::from(url))
    } else {
        // an app that wants to show the sentence sets `on_link`
        if let Err(why) = azul_core::opener::open_link(&url) {
            eprintln!("[azul][opener] {why}");
        }
        Update::DoNothing
    }
}

/// A button of the built-in toolbar: the focus back into the editor, then its
/// command.
extern "C" fn on_toolbar_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut editor_data, command)) = data
        .downcast_ref::<ToolbarRef>()
        .map(|r| (r.editor.clone(), r.command.clone()))
    else {
        return Update::DoNothing;
    };
    let Some(mut guard) = editor_data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    let synced = editor.state.sync_text(&mut info, false).0;
    let Some(host) = editor.state.go_back_to_the_caret(&mut info, &command) else {
        return if synced { editor.notify(info) } else { Update::DoNothing };
    };
    let typing_before = editor.state.typing.clone();
    let mut update = editor
        .state
        .run_command(&mut info, host, &command, true);
    if synced || update == Update::RefreshDom || editor.state.typing != typing_before {
        update.max_self(editor.notify(info));
    }
    update
}

/// The keys the editor handles itself (the engine's defaults do the rest):
/// the format and block shortcuts, Enter in a code block, Enter on an empty
/// list item or quoted line, Backspace at the start of a list item,
/// heading, code block or quoted line, Tab / Shift+Tab in a list, and the
/// keys that would split or merge table cells.
#[allow(clippy::too_many_lines)]
extern "C" fn on_key_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let keyboard = info.get_current_keyboard_state();
    let Some(key) = keyboard.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let primary = keyboard.primary_down();
    let shift = keyboard.shift_down();
    let alt = keyboard.alt_down();
    let Some(mut guard) = data.downcast_mut::<EditorData>() else {
        return Update::DoNothing;
    };
    let editor = &mut *guard;
    let Some(host) = editor.state.host_node(&info) else {
        return Update::DoNothing;
    };
    editor.state.follow_the_caret(&info);
    let collapsed = selection_in(&info, editor.state.named()).is_empty();
    // In a list Tab moves the item: Escape before it gives Tab back, to leave the text by the keyboard.
    // (Shift goes down before a Shift+Tab, and is a key of its own.)
    let is_held = matches!(key, VirtualKeyCode::LShift | VirtualKeyCode::RShift);
    let tab_leaves = editor.tab_leaves;
    editor.tab_leaves = key == VirtualKeyCode::Escape || (tab_leaves && is_held);

    if primary && !alt {
        // `(command, paint)`: paint = no key default of the engine paints
        // the typing style at a caret, the editor asks for it.
        let command = match (key, shift) {
            (VirtualKeyCode::B, false) => Some((RichTextCommand::ToggleFormat(RichFormat::Bold), false)),
            (VirtualKeyCode::I, false) => {
                Some((RichTextCommand::ToggleFormat(RichFormat::Italic), false))
            }
            (VirtualKeyCode::U, false) => {
                Some((RichTextCommand::ToggleFormat(RichFormat::Underline), false))
            }
            (VirtualKeyCode::X, true) => {
                Some((RichTextCommand::ToggleFormat(RichFormat::Strike), true))
            }
            (VirtualKeyCode::E, false) => {
                Some((RichTextCommand::ToggleFormat(RichFormat::Code), true))
            }
            (VirtualKeyCode::Key0, false) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Paragraph), true))
            }
            (VirtualKeyCode::Key1, false) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Heading(1)), true))
            }
            (VirtualKeyCode::Key2, false) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Heading(2)), true))
            }
            (VirtualKeyCode::Key3, false) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Heading(3)), true))
            }
            (VirtualKeyCode::Key7, true) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Numbered(0)), true))
            }
            (VirtualKeyCode::Key8, true) => {
                Some((RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)), true))
            }
            (VirtualKeyCode::Key9, true) => Some((
                RichTextCommand::ToggleKind(RichBlockKind::Check(RichCheck::default())),
                true,
            )),
            (VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter, false) => {
                Some((RichTextCommand::ToggleCheck, true))
            }
            // The editor's ONE history: the engine's text undo (the keys'
            // default action) is cancelled below.
            (VirtualKeyCode::Z, false) => Some((RichTextCommand::Undo, true)),
            (VirtualKeyCode::Z, true) | (VirtualKeyCode::Y, _) => {
                Some((RichTextCommand::Redo, true))
            }
            _ => None,
        };
        let Some((command, paint)) = command else {
            return Update::DoNothing;
        };
        let synced = editor.state.sync_text(&mut info, false).0;
        // B / I / U at a caret: the engine's default action paints the
        // typing style, the model records it. Everything else - a format
        // over a selection in particular - is the editor's, and the
        // engine's default is cancelled.
        let is_format = matches!(command, RichTextCommand::ToggleFormat(_));
        if !is_format || !collapsed || paint {
            info.prevent_default();
        }
        let typing_before = editor.state.typing.clone();
        let mut update = editor.state.run_command(&mut info, Some(host), &command, paint);
        if synced || update == Update::RefreshDom || editor.state.typing != typing_before {
            update.max_self(editor.notify(info));
        }
        return update;
    }

    let Some((path, byte)) = caret_path(&info, editor.state.named()) else {
        return Update::DoNothing;
    };
    let Some(&first) = path.first() else {
        return Update::DoNothing;
    };
    let block = first as usize;
    let Some(current) = editor.state.doc.block(block) else {
        return Update::DoNothing;
    };
    let kind = current.kind.clone();
    let empty = current.is_empty();
    let depth = current.quote_depth;

    if let RichBlockKind::Table(table) = &kind {
        // A cell never splits or merges: Enter, and Backspace / Delete at
        // its edges, stop at the cell.
        let cell_len = match (path.get(1), path.get(2)) {
            (Some(&row), Some(&cell)) => table
                .rows
                .as_ref()
                .get(row as usize)
                .map_or(0, |r| r.cell(cell as usize).len()),
            _ => 0,
        };
        let stop = match key {
            VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter => true,
            VirtualKeyCode::Back => collapsed && byte == 0,
            VirtualKeyCode::Delete => collapsed && byte >= cell_len,
            _ => false,
        };
        if stop {
            info.prevent_default();
        }
        return Update::DoNothing;
    }

    // Backspace at the start of a page's tail part and Delete at the end of a
    // page's head part take a character of the same block that lies on the
    // other page, which the engine cannot reach from this page's host: the
    // editor takes it from the model, and the caret stays at the cut.
    if collapsed && matches!(key, VirtualKeyCode::Back | VirtualKeyCode::Delete) {
        let forward = key == VirtualKeyCode::Delete;
        let (from, to) = info.get_document_caret().into_option().map_or((0, None), |p| {
            part_bounds(&info, editor.state.named(), p.node, block)
        });
        let at_cut = if forward {
            to == Some(byte)
        } else {
            from > 0 && byte == from
        };
        if at_cut {
            info.prevent_default();
            let _ = editor.state.sync_text(&mut info, false);
            let text = editor
                .state
                .doc
                .block(block)
                .map_or_default(RichBlock::flat);
            let Some((new_text, caret)) = delete_char_at(&text, byte, forward) else {
                return Update::DoNothing;
            };
            let before = editor.state.doc.clone();
            if !editor.state.doc.sync_block_text(block, &new_text, None) {
                return Update::DoNothing;
            }
            editor.state.history.record(&before, RichEditGroup::None);
            editor.state.revision += 1;
            editor.state.typing = OptionRichTypingStyle::None;
            editor.state.caret_block = block;
            editor.state.caret_byte = caret;
            let mut update = Update::RefreshDom;
            update.max_self(editor.notify(info));
            return update;
        }
    }

    let action = match key {
        VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter if !shift && collapsed => {
            if kind.is_code() {
                // A code block takes line breaks; Enter on its empty last
                // line (the text ends in "\n") leaves it.
                info.prevent_default();
                let _ = editor.state.sync_text(&mut info, false);
                let text = editor
                    .state
                    .doc
                    .block(block)
                    .map_or_default(RichBlock::flat);
                if byte >= text.len() && text.ends_with('\n') {
                    let trimmed = text.trim_end_matches('\n').to_string();
                    let before = editor.state.doc.clone();
                    editor.state.doc.sync_block_text(block, &trimmed, None);
                    let at = editor
                        .state
                        .doc
                        .insert_after(block, RichBlock::paragraph("").with_quote_depth(depth));
                    editor.state.history.record(&before, RichEditGroup::None);
                    editor.state.revision += 1;
                    editor.state.caret_block = at;
                    editor.state.caret_byte = 0;
                    let mut update = Update::RefreshDom;
                    update.max_self(editor.notify(info));
                    return update;
                }
                if let Some(node) = info
                    .get_document_caret()
                    .into_option()
                    .and_then(|p| p.node.node.into_crate_internal())
                {
                    info.insert_text(host.dom, node, AzString::from_const_str("\n"));
                }
                return Update::DoNothing;
            }
            if empty && kind.is_list() {
                // Enter on an empty item leaves the list (a level at a time).
                KeyAction::Indent(-1)
            } else if empty && depth > 0 {
                // Enter on an empty quoted line leaves the quote (a level at
                // a time).
                KeyAction::Unquote
            } else {
                KeyAction::None
            }
        }
        VirtualKeyCode::Back if collapsed && byte == 0 => {
            if kind.is_list() {
                // Backspace at the start of a list item outdents it ...
                KeyAction::Indent(-1)
            } else if kind != RichBlockKind::Paragraph && kind.has_text() {
                // ... at the start of a heading or a code block turns it
                // back into a paragraph instead of merging it into the block
                // above ...
                KeyAction::ToParagraph
            } else if depth > 0 {
                // ... and at the start of a quoted line unquotes it a level.
                KeyAction::Unquote
            } else {
                KeyAction::None
            }
        }
        VirtualKeyCode::Tab if kind.is_list() && !tab_leaves => KeyAction::Indent(if shift { -1 } else { 1 }),
        _ => KeyAction::None,
    };
    if action == KeyAction::None {
        return Update::DoNothing;
    }
    info.prevent_default();
    let synced = editor.state.sync_text(&mut info, false).0;
    let before = editor.state.doc.clone();
    let changed = match action {
        KeyAction::Indent(delta) => editor.state.doc.indent(block, delta),
        KeyAction::Unquote => editor
            .state
            .doc
            .set_quote_depth(block, depth.saturating_sub(1)),
        KeyAction::ToParagraph => editor.state.doc.set_kind(block, RichBlockKind::Paragraph),
        KeyAction::None => false,
    };
    if changed {
        editor.state.history.record(&before, RichEditGroup::None);
        editor.state.revision += 1;
        editor.state.typing = OptionRichTypingStyle::None;
        // Enter on an empty item and Backspace at a block's start change its
        // kind: the rebuild replaces its element. (Tab moves an item, which
        // stays the element it is, with its caret and what is selected in it.)
        if editor.state.doc.block(block).is_some_and(|is| !keeps_its_element(&kind, &is.kind)) {
            editor.state.put_caret(&mut info, Some(host), block, byte);
        }
    }
    if !changed && !synced {
        return Update::DoNothing;
    }
    let mut update = if changed {
        Update::RefreshDom
    } else {
        Update::DoNothing
    };
    update.max_self(editor.notify(info));
    update
}

/// What a key the editor handles does to the caret's block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    None,
    /// A list item one level deeper (`1`) or up (`-1`; out of the list at
    /// level 0).
    Indent(i8),
    /// One quote level less.
    Unquote,
    /// Back to a paragraph.
    ToParagraph,
}

/// The editor the lints and the showcase build: a toolbar and a block of
/// every kind.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    /// A note with a block of every kind.
    pub(crate) fn sample_doc() -> RichTextDoc {
        let bold = RichRun::plain("bold").with_format(RichFormat::Bold);
        let link = RichRun::plain("the plan").with_link(AzString::from("https://example.org"));
        RichTextDoc::from_blocks(vec![
            RichBlock::text(RichBlockKind::Heading(1), "Offsite agenda"),
            RichBlock::new(
                RichBlockKind::Paragraph,
                vec![RichRun::plain("Bring "), bold, RichRun::plain(" and "), link],
            ),
            RichBlock::text(RichBlockKind::Bullet(0), "Agree on priorities"),
            RichBlock::text(RichBlockKind::Bullet(1), "before the holidays"),
            RichBlock::text(RichBlockKind::Numbered(0), "Book the room"),
            RichBlock::text(
                RichBlockKind::Check(RichCheck {
                    indent: 0,
                    checked: true,
                }),
                "Send the invite",
            ),
            RichBlock::paragraph("Quoted words").with_quote_depth(1),
            RichBlock::text(RichBlockKind::Code(AzString::from("rust")), "let x = 1;"),
            RichBlock::new(RichBlockKind::Rule, vec![]),
            RichBlock::new(RichBlockKind::Table(RichTable::create_empty(2, 2)), vec![]),
        ])
    }

    /// The sample note in an editor with every toolbar group.
    pub(crate) fn sample() -> RichTextEditor {
        RichTextEditor::create(RichTextEditorState::create(sample_doc()))
            .with_toolbar(RichTextToolbar::create_full())
            .with_accessibility_name(AzString::from("Note text"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        dom::{DomId, DomNodeId, NodeId, NodeType},
        styled_dom::{NodeHierarchyItemId, StyledDom},
    };

    use super::*;
    use crate::widgets::{
        roving::test_support as rv,
        themes::{theme_blocks::checks, theme_checks, UiTheme},
    };

    type Log = Arc<Mutex<Vec<RichTextEditorState>>>;

    extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: RichTextEditorState) -> Update {
        if let Some(log) = data.downcast_ref::<Log>() {
            log.lock().expect("log").push(state);
        }
        Update::DoNothing
    }

    fn logged(editor: RichTextEditor) -> (RichTextEditor, Log) {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let editor = editor.with_on_change(
            RefAny::new(log.clone()),
            record as RichTextEditorOnChangeCallbackType,
        );
        (editor, log)
    }

    /// The host of a built editor.
    fn host_of(dom: &Dom) -> Option<&Dom> {
        if dom.root.has_id(DEFAULT_HOST_ID) {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(host_of)
    }

    fn node(index: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))),
        }
    }

    /// The nodes that take a click, in document order.
    fn clickables(styled: &StyledDom) -> Vec<usize> {
        styled
            .node_data
            .as_ref()
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.get_callbacks()
                    .as_ref()
                    .iter()
                    .any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::Click))
            })
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn the_host_holds_one_element_per_block_and_one_node_per_run() {
        let dom = fixtures::sample().with_theme(UiTheme::Flat).dom();
        let host = host_of(&dom).expect("the host carries its id");
        assert!(host.root.is_contenteditable(), "the host is the editing host");
        let blocks = host.children.as_ref();
        assert_eq!(blocks.len(), fixtures::sample_doc().block_count());
        let paragraph = blocks[1].children.as_ref();
        assert_eq!(paragraph.len(), 4, "one child per run: {paragraph:?}");
        assert!(matches!(paragraph[0].root.get_node_type(), NodeType::Text(_)));
        assert!(paragraph[1].root.has_class(rich_html::RUN_BOLD_CLASS));
        assert!(
            matches!(paragraph[3].root.get_node_type(), NodeType::A),
            "a link is an <a>"
        );
        // The check item: its runs, then the box, an island after them.
        let item = blocks[5].children.as_ref();
        assert_eq!(item.len(), 2);
        assert!(item[1].root.has_class(rich_html::ISLAND_CLASS));
        assert!(blocks[5].root.has_class(rich_html::CHECKED_CLASS));
        assert!(blocks[6].root.has_class(&rich_html::quote_class(1)));
        assert!(blocks[0].root.has_id("az-rich-text-0"), "a block is named by its index");
    }

    /// Every text block takes its direction from its first strong letter,
    /// as `dir=auto` does in a browser (`unicode-bidi: plaintext`): an Arabic
    /// paragraph runs right to left beside a Latin one. A code block stays
    /// left to right. AzNotes declared it for the editor's blocks itself.
    #[test]
    fn every_text_block_takes_its_direction_from_its_text() {
        use azul_css::props::style::StyleUnicodeBidi;
        let styled = StyledDom::create_from_dom(fixtures::sample().with_theme(UiTheme::Flat).dom());
        let node_data = styled.node_data.as_container();
        let mut text_blocks = 0;
        for i in 0..node_data.len() {
            let node = NodeId::new(i);
            let nd = &node_data[node];
            if !nd.has_class(rich_html::BLOCK_CLASS) {
                continue;
            }
            let state = styled.styled_nodes.as_container()[node].styled_node_state;
            let bidi = crate::solver3::getters::get_unicode_bidi_property(&styled, node, &state)
                .exact();
            match nd.get_node_type() {
                NodeType::P | NodeType::Li | NodeType::H1 | NodeType::H2 => {
                    text_blocks += 1;
                    assert_eq!(bidi, Some(StyleUnicodeBidi::Plaintext), "{:?}", nd.get_node_type());
                }
                NodeType::Pre => {
                    assert_ne!(bidi, Some(StyleUnicodeBidi::Plaintext), "code stays left to right");
                }
                _ => {}
            }
        }
        assert!(text_blocks >= 6, "harness: the sample's text blocks ({text_blocks})");
    }

    #[test]
    fn what_the_editor_renders_reads_back_as_the_same_blocks() {
        // The engine's structural edits clone the editor's own elements:
        // reading them back must give the blocks they came from.
        let dom = fixtures::sample().with_theme(UiTheme::Flat).dom();
        let host = host_of(&dom).expect("the host");
        let blocks = rich_html::blocks_from_doms(host.children.as_ref());
        let doc = fixtures::sample_doc();
        let kinds: Vec<Option<RichBlockKind>> = blocks.iter().map(|b| b.kind.clone()).collect();
        let want: Vec<Option<RichBlockKind>> = doc
            .blocks()
            .iter()
            .map(|b| match &b.kind {
                // A code block reads back without its language.
                RichBlockKind::Code(_) => Some(RichBlockKind::Code(AzString::from_const_str(""))),
                other => Some(other.clone()),
            })
            .collect();
        assert_eq!(kinds, want);
        assert_eq!(blocks[1].runs, doc.blocks()[1].runs_vec());
        assert_eq!(blocks[6].quote_depth, 1);
    }

    #[test]
    fn a_page_holds_its_blocks_under_their_document_indices() {
        let pages = fixtures::sample().page_doms(
            azul_css::corety::U32Vec::from_vec(vec![0, 3, 7]),
            1,
            5,
        );
        let pages = pages.as_ref();
        assert_eq!(pages.len(), 2, "pages 1 and 2 of 3");
        assert!(pages[0].root.has_id("az-rich-text-page-3"));
        assert!(pages[0].root.is_contenteditable());
        assert_eq!(pages[0].children.as_ref().len(), 4, "blocks 3..7");
        assert!(pages[0].children.as_ref()[0].root.has_id("az-rich-text-3"));
        assert!(pages[1].root.has_id("az-rich-text-page-7"));
        assert_eq!(pages[1].children.as_ref().len(), 3, "blocks 7..10");
        assert!(pages[1].children.as_ref()[2].root.has_id("az-rich-text-9"));
    }

    #[test]
    fn a_read_only_editor_takes_no_input() {
        let dom = fixtures::sample()
            .with_read_only(true)
            .with_theme(UiTheme::Flat)
            .dom();
        let host = host_of(&dom).expect("the host");
        assert!(!host.root.is_contenteditable());
        assert!(host.root.get_callbacks().as_ref().is_empty());
        let styled = StyledDom::create_from_dom(dom);
        assert!(clickables(&styled).is_empty(), "no toolbar, no check box clicks");
    }

    #[test]
    fn the_toolbar_shows_the_groups_asked_for() {
        let count = |toolbar: RichTextToolbar| {
            let dom = RichTextEditor::create(RichTextEditorState::default())
                .with_toolbar(toolbar)
                .with_theme(UiTheme::Flat)
                .dom();
            clickables(&StyledDom::create_from_dom(dom)).len()
        };
        assert_eq!(count(RichTextToolbar::create_none()), 0);
        assert_eq!(count(RichTextToolbar::create_minimal()), 5 + 3);
        assert_eq!(count(RichTextToolbar::create_full()), 5 + 3 + 3 + 3 + 2 + 4 + 2);
    }

    #[test]
    fn a_toolbar_format_at_a_caret_is_the_typing_style_and_a_kind_changes_the_block() {
        let (editor, log) = logged(fixtures::sample().with_theme(UiTheme::Flat));
        let styled = StyledDom::create_from_dom(editor.dom());
        let buttons = clickables(&styled);
        // Bold first; with nothing selected it is the typing style.
        let (update, _) = rv::fire(
            &styled,
            node(buttons[0]),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("Bold takes the click");
        assert_eq!(update, Update::DoNothing, "the document did not change");
        let typing = log
            .lock()
            .expect("log")
            .last()
            .and_then(|s| s.typing.as_ref().cloned())
            .expect("the typing style was reported");
        assert!(typing.formats.bold);
        // Heading 1 (after the five formats): the caret's block - the
        // first - is a heading 1 already, so it turns back to a paragraph.
        let (update, _) = rv::fire(
            &styled,
            node(buttons[5]),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("H1 takes the click");
        assert_eq!(update, Update::RefreshDom);
        let state = log.lock().expect("log").last().cloned().expect("a state");
        assert_eq!(state.doc.blocks()[0].kind, RichBlockKind::Paragraph);
        assert!(state.history.can_undo(), "the change is one undo step");
    }

    /// A button of the app's own (a ribbon's size box) that runs `command`
    /// on `editor`, the way the built-in toolbar's buttons do.
    fn command_button(editor: &RichTextEditor, command: RichTextCommand) -> Dom {
        let data = editor.editor_data().expect("an editable editor has data");
        Dom::create_div().with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(ToolbarRef {
                editor: data,
                command,
            }),
            Callback::from_ptr(on_toolbar_click),
        )
    }

    fn georgia(half_points: u16) -> RichFont {
        RichFont::create()
            .with_family(OptionString::Some(AzString::from("Georgia")))
            .with_half_points(half_points)
    }

    /// A run in its own font draws in that family, at its size in points
    /// against the body's: 22 pt in an editor whose 15 px body text stands
    /// for 11 pt is twice the body, 30 px - and a zoomed editor (a larger
    /// `font_size`) scales it with the rest.
    #[test]
    fn a_run_in_its_own_font_draws_its_family_at_its_size_against_the_body() {
        let doc = RichTextDoc::from_blocks(vec![RichBlock::new(
            RichBlockKind::Paragraph,
            vec![RichRun::plain("Hello "), RichRun::plain("world").with_font(georgia(44))],
        )]);
        for (font_px, want_px) in [(15.0_f32, 30.0_f32), (30.0, 60.0)] {
            let dom = RichTextEditor::create(RichTextEditorState::create(doc.clone()))
                .with_font_size(font_px)
                .with_body_points(11.0)
                .content_dom();
            let styled = StyledDom::create_from_dom(dom);
            let world = styled
                .node_data
                .as_ref()
                .iter()
                .position(|n| matches!(n.get_node_type(), NodeType::Text(t) if crate::engine_words::in_english(t.as_ref()) == "world"))
                .expect("the run's text");
            let props = crate::solver3::getters::get_style_properties(
                &styled,
                NodeId::new(world),
                None,
                azul_css::props::basic::PhysicalSize::new(800.0, 600.0),
            );
            assert!(
                (props.font_size_px - want_px).abs() < 0.01,
                "body {font_px}px: 22 pt drew at {}px",
                props.font_size_px
            );
            let crate::text3::cache::FontStack::Stack(stack) = &props.font_stack else {
                panic!("a family stack");
            };
            assert_eq!(stack.first().map(|f| f.family.as_str()), Some("Georgia"));
        }
    }

    /// The texts of a page's blocks, in order.
    fn page_texts(page: &Dom) -> Vec<String> {
        page.children
            .as_ref()
            .iter()
            .map(|block| {
                let mut text = String::new();
                rich_html::dom_text(block, &mut text);
                text
            })
            .collect()
    }

    /// Backspace at the start of a page's tail part takes the character
    /// before the cut, which is on the page before; Delete at the end of a
    /// head part takes the one after it. Neither reaches past the text.
    #[test]
    fn a_delete_at_a_page_cut_takes_the_character_across_it() {
        assert_eq!(delete_char_at("alpha beta", 6, false), Some(("alphabeta".to_string(), 5)));
        assert_eq!(delete_char_at("alpha beta", 6, true), Some(("alpha eta".to_string(), 6)));
        assert_eq!(delete_char_at("aé b", 3, false), Some(("a b".to_string(), 1)), "a whole character");
        assert_eq!(delete_char_at("ab", 0, false), None);
        assert_eq!(delete_char_at("ab", 2, true), None);
    }

    /// A paste of several blocks into a page that starts inside its first
    /// block and ends inside its last keeps the head on the page before and
    /// the tail on the page after.
    #[test]
    fn a_paste_into_a_cut_block_keeps_the_text_on_the_other_pages() {
        use crate::widgets::rich_text::doc::{flatten, PastedBlock, RichRun};
        let doc = RichTextDoc::from_blocks(vec![
            RichBlock::paragraph("Title"),
            RichBlock::paragraph("alpha beta gamma"),
            RichBlock::paragraph("one two three"),
        ]);
        // The page shows block 1 from byte 6 ("beta gamma") and block 2 up
        // to byte 4 ("one "); the paste replaced "gamma" .. "one" with two
        // blocks, the page's view of them: "beta X" and "Y ".
        let place = PagePlace {
            first: 1,
            start_byte: 6,
            cut: Some((2, 4)),
        };
        let pasted = vec![
            PastedBlock {
                kind: None,
                quote_depth: 0,
                runs: vec![RichRun::plain("beta X")],
            },
            PastedBlock {
                kind: None,
                quote_depth: 0,
                runs: vec![RichRun::plain("Y ")],
            },
        ];
        let kept = with_cut_ends(&doc, 1, 3, Some(place), pasted);
        assert_eq!(flatten(&kept[0].runs), "alpha beta X");
        assert_eq!(flatten(&kept[1].runs), "Y two three");
    }

    /// A page can start inside a block (a paragraph longer than what is
    /// left of its page): the page before ends with the block's head, the
    /// page after starts with its tail, and the hosts say where they stand.
    #[test]
    fn a_page_that_starts_inside_a_block_shows_its_tail_after_the_head_on_the_page_before() {
        let doc = RichTextDoc::from_blocks(vec![
            RichBlock::paragraph("Title"),
            RichBlock::paragraph("alpha beta gamma delta"),
            RichBlock::paragraph("last"),
        ]);
        let starts = RichPageStartVec::from_vec(vec![
            RichPageStart::create(0, 0),
            RichPageStart::create(1, 11),
        ]);
        let pages = RichTextEditor::create(RichTextEditorState::create(doc)).page_doms_at(starts, 0, 2);
        let pages = pages.as_ref();
        assert_eq!(pages.len(), 2);
        assert_eq!(page_texts(&pages[0]), ["Title", "alpha beta "]);
        assert_eq!(page_texts(&pages[1]), ["gamma delta", "last"]);
        assert!(pages[0].root.has_id("az-rich-text-page-0~1@11"), "page 0 stops inside block 1");
        assert!(pages[1].root.has_id("az-rich-text-page-1@11"), "page 1 starts inside block 1");
        assert_eq!(
            page_place("az-rich-text", "az-rich-text-page-1@11"),
            Some(PagePlace { first: 1, start_byte: 11, cut: None })
        );
        assert_eq!(
            page_place("az-rich-text", "az-rich-text-page-0~1@11"),
            Some(PagePlace { first: 0, start_byte: 0, cut: Some((1, 11)) })
        );
        assert_eq!(
            page_place("az-rich-text", "az-rich-text-page-3"),
            Some(PagePlace { first: 3, start_byte: 0, cut: None })
        );
        assert_eq!(page_place("az-rich-text", "other"), None);
    }

    /// Typing in a part of a block is typing in the whole block: the text
    /// around the part stays.
    #[test]
    fn a_part_of_a_block_edits_the_whole_block() {
        let old = "alpha beta gamma delta";
        assert_eq!(whole_text(old, "gamma delta!", 11, None), "alpha beta gamma delta!");
        assert_eq!(whole_text(old, "ALPHA beta ", 0, Some(11)), "ALPHA beta gamma delta");
        assert_eq!(whole_text(old, "beta", 6, Some(11)), "alpha betagamma delta");
    }

    /// The engine's structural edits clone the editor's own elements: a run
    /// in its own font reads back with that font from its clone.
    #[test]
    fn a_run_in_its_own_font_reads_back_from_what_the_editor_renders() {
        let runs = vec![
            RichRun::plain("plain "),
            RichRun::plain("set").with_font(georgia(30)),
            RichRun::plain(" big").with_font(RichFont::create().with_half_points(48)),
        ];
        let doc = RichTextDoc::from_blocks(vec![RichBlock::new(RichBlockKind::Paragraph, runs.clone())]);
        let dom = RichTextEditor::create(RichTextEditorState::create(doc)).content_dom();
        let blocks = rich_html::blocks_from_doms(dom.children.as_ref());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].runs, runs);
    }

    /// A size picked with nothing selected is the typing style: the text
    /// typed next takes it, the document does not change, and the ribbon's
    /// size box reads it back.
    #[test]
    fn a_font_size_picked_at_a_caret_is_the_typing_style() {
        let (editor, log) = logged(fixtures::sample().with_theme(UiTheme::Flat));
        let button = command_button(&editor, RichTextCommand::SetFontSize(28));
        let styled = StyledDom::create_from_dom(Dom::create_body().with_children(
            vec![editor.content_dom(), button].into(),
        ));
        let clickable = clickables(&styled);
        let (update, _) = rv::fire(
            &styled,
            node(*clickable.last().expect("the size button")),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("the button takes the click");
        assert_eq!(update, Update::DoNothing, "the document did not change");
        let state = log.lock().expect("log").last().cloned().expect("a state");
        let typing = state.typing.as_ref().cloned().expect("a typing style");
        assert_eq!(typing.font.half_points, 28);
        assert_eq!(state.current_font().half_points, 28);
    }

    /// An ink and a highlight picked with nothing selected are the typing style, as a size is: the text typed next takes
    /// them, the document does not change, and the ribbon reads them back.
    #[test]
    fn an_ink_and_a_highlight_picked_at_a_caret_are_the_typing_style() {
        use azul_css::props::basic::color::ColorU;

        let red = ColorU::new(204, 0, 0, 255);
        let yellow = ColorU::new(255, 255, 0, 255);
        for (command, ink) in [
            (RichTextCommand::SetFontColor(OptionColorU::Some(red)), true),
            (RichTextCommand::SetHighlight(OptionColorU::Some(yellow)), false),
        ] {
            let (editor, log) = logged(fixtures::sample().with_theme(UiTheme::Flat));
            let button = command_button(&editor, command);
            let styled = StyledDom::create_from_dom(Dom::create_body().with_children(
                vec![editor.content_dom(), button].into(),
            ));
            let clickable = clickables(&styled);
            let (update, _) = rv::fire(
                &styled,
                node(*clickable.last().expect("the colour button")),
                EventFilter::Hover(HoverEventFilter::Click),
            )
            .expect("the button takes the click");
            assert_eq!(update, Update::DoNothing, "the document did not change");
            let state = log.lock().expect("log").last().cloned().expect("a state");
            let typing = state.typing.as_ref().cloned().expect("a typing style");
            let (want_ink, want_highlight) = if ink {
                (OptionColorU::Some(red), OptionColorU::None)
            } else {
                (OptionColorU::None, OptionColorU::Some(yellow))
            };
            assert_eq!(typing.font.color, want_ink);
            assert_eq!(typing.font.highlight, want_highlight);
            assert_eq!(state.current_font().color, want_ink);
            assert_eq!(state.current_font().highlight, want_highlight);
        }
    }

    /// A run with an ink and a highlight draws the ink, and the engine's structural edits, which clone the editor's own
    /// elements, read both back from what the editor rendered.
    #[test]
    fn a_run_with_an_ink_and_a_highlight_draws_the_ink_and_reads_both_back() {
        use azul_css::props::basic::color::ColorU;

        let red = ColorU::new(204, 0, 0, 255);
        let yellow = ColorU::new(255, 255, 0, 255);
        let font = RichFont::create()
            .with_color(OptionColorU::Some(red))
            .with_highlight(OptionColorU::Some(yellow));
        let runs = vec![RichRun::plain("plain "), RichRun::plain("marked").with_font(font)];
        let doc = RichTextDoc::from_blocks(vec![RichBlock::new(RichBlockKind::Paragraph, runs.clone())]);
        let dom = RichTextEditor::create(RichTextEditorState::create(doc)).content_dom();
        let blocks = rich_html::blocks_from_doms(dom.children.as_ref());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].runs, runs);
        let styled = StyledDom::create_from_dom(dom);
        assert!(
            styled
                .node_data
                .as_ref()
                .iter()
                .any(|n| n.has_class("__azul-rte-font-highlight-ffff00ff")),
            "the run's box names its highlight"
        );
        let marked = styled
            .node_data
            .as_ref()
            .iter()
            .position(|n| matches!(n.get_node_type(), NodeType::Text(t) if crate::engine_words::in_english(t.as_ref()) == "marked"))
            .expect("the run's text");
        let props = crate::solver3::getters::get_style_properties(
            &styled,
            NodeId::new(marked),
            None,
            azul_css::props::basic::PhysicalSize::new(800.0, 600.0),
        );
        assert_eq!(props.color, red, "the text takes the run's ink");
    }

    #[test]
    fn a_click_on_a_check_box_ticks_its_item_off() {
        let (editor, log) = logged(fixtures::sample().with_theme(UiTheme::Flat));
        let styled = StyledDom::create_from_dom(editor.dom());
        let island = styled
            .node_data
            .as_ref()
            .iter()
            .position(|n| n.has_class(rich_html::ISLAND_CLASS) && !n.get_callbacks().as_ref().is_empty())
            .expect("the check box");
        let (update, _) = rv::fire(
            &styled,
            node(island),
            EventFilter::Hover(HoverEventFilter::Click),
        )
        .expect("the box takes the click");
        assert_eq!(update, Update::RefreshDom);
        let state = log.lock().expect("log").last().cloned().expect("a state");
        assert_eq!(
            state.doc.blocks()[5].kind,
            RichBlockKind::Check(RichCheck {
                indent: 0,
                checked: false
            })
        );
    }

    #[test]
    fn an_editor_without_a_theme_follows_the_app_theme() {
        checks::assert_follows_the_app_theme(
            "rich_text_editor",
            || fixtures::sample().dom(),
            |t: UiTheme| fixtures::sample().with_theme(t).dom(),
        );
        for theme in checks::BOTH {
            let dom = checks::under(theme, || fixtures::sample().dom());
            assert!(theme_checks::has_class(&dom, RICH_TEXT_EDITOR_CLASS));
        }
    }
}

#[path = "rich_text_table_handles.rs"]
mod table_handles;

/// Waves under words, the place under the pointer, another word for one.
#[path = "rich_text_marks.rs"]
mod marks;

#[cfg(test)]
#[path = "rich_text_editor_a11y_test.rs"]
mod a11y_test;

#[cfg(test)]
#[path = "rich_text_editor_bullet_test.rs"]
mod bullet_test;

#[cfg(test)]
#[path = "rich_text_editor_check_box_test.rs"]
mod check_box_test;

#[cfg(test)]
#[path = "rich_text_editor_changed_place_test.rs"]
mod changed_place_test;

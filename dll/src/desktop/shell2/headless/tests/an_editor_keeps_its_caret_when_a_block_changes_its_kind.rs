//! A block of the rich text editor that changes its kind (`- ` makes a list item of a paragraph, a
//! button of a ribbon a heading, Tab moves an item) is another element after the rebuild. The caret goes
//! with the text: what is typed next stands behind it and the app hears of it.
//!
//! It stayed on the old element: the next letters went nowhere, or backwards into the first block, and
//! no app saved them (`AzNotes`, `AzWriter`, `AzMail`).

use azul_core::{
    callbacks::Update,
    dom::{DomId, DomNodeId, NodeId},
    events::{FocusMovedBy, SystemChange},
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::NodeHierarchyItemId,
    window::VirtualKeyCode,
};
use azul_layout::{
    callbacks::CallbackInfo,
    widgets::{
        button::{Button, ButtonOnClickCallbackType},
        rich_text::{RichBlock, RichBlockKind, RichFormat, RichRun, RichTextDoc},
        rich_text_editor::{RichTextCommand, RichTextEditor, RichTextEditorOnChangeCallbackType, RichTextEditorState},
    },
};

use super::*;
use crate::desktop::shell2::common::event::PlatformWindow;

/// The commands of the ribbon over the editor: a button for each, side by side.
pub(super) const RIBBON: [RichTextCommand; 11] = [
    RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)),
    RichTextCommand::ToggleKind(RichBlockKind::Heading(2)),
    RichTextCommand::InsertRule,
    RichTextCommand::Outdent,
    RichTextCommand::ToggleFormat(RichFormat::Bold),
    RichTextCommand::ToggleFormat(RichFormat::Italic),
    RichTextCommand::Undo,
    RichTextCommand::Redo,
    RichTextCommand::Copy,
    RichTextCommand::Cut,
    RichTextCommand::Paste,
];

struct Press {
    app: RefAny,
    command: usize,
}

/// A button of the ribbon, as an app writes one: the command and nothing else. The editor puts the caret,
/// the selection and the keyboard back by itself.
extern "C" fn on_press(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut app, command)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.command)) else {
        return Update::DoNothing;
    };
    let Some(mut app) = app.downcast_mut::<NotesEditor>() else {
        return Update::DoNothing;
    };
    let Some(command) = RIBBON.get(command) else {
        // The button behind the ribbon: another document in the same place.
        let mut other = RichTextEditorState::create(RichTextDoc::from_blocks(["Four", "", "Six"].map(RichBlock::paragraph).to_vec()));
        other.host_id = app.editor.host_id.clone();
        app.editor = other;
        return Update::RefreshDom;
    };
    app.editor.apply_command(info, command.clone())
}

/// The ribbon over the editor.
pub(super) extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let editor = editor_of(&mut data);
    under_the_ribbon(&data, vec![editor.content_dom()])
}

/// The ribbon over two pages of the editor, each a host of its own: the first block, and all others.
extern "C" fn two_pages(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let editor = editor_of(&mut data);
    let pages = editor.page_doms(azul_css::corety::U32Vec::from_vec(vec![0, 1]), 0, 2);
    under_the_ribbon(&data, pages.as_ref().to_vec())
}

fn editor_of(data: &mut RefAny) -> RichTextEditor {
    let state = data.downcast_ref::<NotesEditor>().map(|app| app.editor.clone()).expect("the app's state");
    RichTextEditor::create(state)
        .with_on_change(data.clone(), keep_editor_state as RichTextEditorOnChangeCallbackType)
}

fn under_the_ribbon(data: &RefAny, below: Vec<Dom>) -> Dom {
    let mut ribbon = Dom::create_div().with_css("display: flex; flex-direction: row;");
    for command in 0..=RIBBON.len() {
        ribbon.add_child(
            Button::create("B".into())
                .with_on_click(RefAny::new(Press { app: data.clone(), command }), on_press as ButtonOnClickCallbackType)
                .dom(),
        );
    }
    let mut body = Dom::create_body().with_css("margin: 0px;").with_child(ribbon);
    for dom in below {
        body.add_child(dom);
    }
    body
}

/// The editor under a hint that is there as long as it has no text, as an app writes a placeholder.
extern "C" fn page_with_a_hint(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let editor = editor_of(&mut data);
    let mut body = Dom::create_body().with_css("margin: 0px;");
    if editor.state.doc.plain_text().as_str().trim().is_empty() {
        body.add_child(Dom::create_div().with_css("height: 20px;").with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper("Write something"),
        ));
    }
    body.with_child(editor.content_dom())
}

/// The ribbon, a field of one line, and the editor: a mail with its receiver.
pub(super) extern "C" fn page_with_a_field(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let editor = editor_of(&mut data);
    let field = azul_layout::widgets::text_input::TextInput::create().with_text("anna@example.com".into()).dom();
    under_the_ribbon(&data, vec![field, editor.content_dom()])
}

pub(super) struct Editor {
    pub(super) window: HeadlessWindow,
    pub(super) app: Arc<RefCell<RefAny>>,
}

impl Editor {
    /// The editor over `blocks`, the caret at `byte` of run `run` of block `block`.
    pub(super) fn open(blocks: Vec<RichBlock>, block: usize, run: u32, byte: u32) -> Self {
        Self::open_in(page, blocks, block, run, byte)
    }

    /// The same in another page of the app.
    pub(super) fn open_in(
        page: azul_core::callbacks::LayoutCallbackType,
        blocks: Vec<RichBlock>,
        block: usize,
        run: u32,
        byte: u32,
    ) -> Self {
        let editor = RichTextEditorState::create(RichTextDoc::from_blocks(blocks));
        let host_id = editor.host_id.as_str().to_string();
        let app = Arc::new(RefCell::new(RefAny::new(NotesEditor { editor })));
        let mut window = make_window_with(&app, page);
        window.regenerate_layout().expect("the first layout");
        let _ = window.common.take_regeneration();
        let lw = window.common.layout_window.as_mut().expect("a layout window");
        let styled = &lw.layout_results[&DomId::ROOT_ID].styled_dom;
        let with_id = |id: String| {
            let nodes = styled.node_data.as_container();
            nodes.internal.iter().position(|n| n.has_id(&id)).map(NodeId::new).expect("a node with the id")
        };
        let node = with_id(format!("{host_id}-{block}"));
        let host = styled.node_hierarchy.as_container()[node].parent_id().expect("the editing host");
        lw.focus_manager.set_focused_node(Some(DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(host)),
        }));
        let caret = TextCursor {
            cluster_id: GraphemeClusterId { source_run: run, start_byte_in_run: byte },
            affinity: CursorAffinity::Leading,
        };
        let line = DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(node)) };
        assert!(lw.add_app_cursor(line, caret), "a caret in the block");
        Self { window, app }
    }

    /// The turns of the loop after an event: what was typed is told, the page is built again.
    pub(super) fn settle(&mut self) {
        for _ in 0..4 {
            let _ = self.window.process_timers_and_threads();
            if self.window.common.take_regeneration() {
                self.window.regenerate_layout().expect("the rebuild");
            }
        }
    }

    pub(super) fn typed(mut self, text: &str) -> Self {
        type_line(&mut self.window, text);
        self.settle();
        self
    }

    pub(super) fn pressed(mut self, key: VirtualKeyCode) -> Self {
        step(&mut self.window, HeadlessEvent::KeyDown { virtual_keycode: key });
        self.settle();
        step(&mut self.window, HeadlessEvent::KeyUp { virtual_keycode: key });
        self.settle();
        self
    }

    /// Letters, or marks, that come before the window has drawn anything new.
    pub(super) fn typed_ahead(mut self, texts: &[&str]) -> Self {
        for text in texts {
            let _ = self.window.apply_user_change(&azul_layout::callbacks::CallbackChange::CreateTextInput {
                text: (*text).into(),
            });
            let _ = self.window.process_timers_and_threads();
        }
        self.settle();
        self
    }

    pub(super) fn select(mut self, start: usize, end: usize) -> Self {
        let lw = self.window.common.layout_window.as_mut().expect("laid out");
        assert!(lw.set_focused_selection_from_byte_range(start, end), "premise: something is selected");
        self
    }

    pub(super) fn selected(&self) -> Vec<(u32, u32)> {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        lw.document_selection_spans().iter().map(|span| (span.start_byte, span.end_byte)).collect()
    }

    /// Whether all of the bytes `start..end` of block `block` have `format`.
    pub(super) fn has(&self, block: usize, start: usize, end: usize, format: RichFormat) -> bool {
        let mut app = self.app.borrow_mut();
        let app = app.downcast_ref::<NotesEditor>().expect("the app's state");
        app.editor.doc.has_format(block, start, end, format)
    }

    pub(super) fn clicked(mut self, button: usize) -> Self {
        let place = rects_by_class(&self.window, "__azul-native-button")[button];
        click_at(
            &mut self.window,
            place.origin.x + place.size.width / 2.0,
            place.origin.y + place.size.height / 2.0,
        );
        self.settle();
        self
    }

    /// What the app has: the kind and the text of every block.
    pub(super) fn heard(&self) -> Vec<(RichBlockKind, String)> {
        self.app
            .borrow_mut()
            .downcast_ref::<NotesEditor>()
            .map(|app| app.editor.doc.blocks.as_ref().iter().map(|b| (b.kind.clone(), b.flat())).collect())
            .expect("the app's state")
    }
}

fn one() -> Vec<RichBlock> {
    vec![RichBlock::paragraph("One"), RichBlock::paragraph("")]
}

/// Every mark typed at the start of an empty paragraph, then a word: the word is the block's text.
#[test]
fn a_word_typed_after_a_mark_is_the_text_of_the_new_block() {
    let kinds = [
        ("- ", RichBlockKind::Bullet(0)),
        ("1. ", RichBlockKind::Numbered(0)),
        ("# ", RichBlockKind::Heading(1)),
        ("[ ] ", RichBlockKind::Check(azul_layout::widgets::rich_text::RichCheck::default())),
        ("> ", RichBlockKind::Paragraph),
    ];
    for (mark, kind) in kinds {
        let heard = Editor::open(one(), 1, 0, 0).typed(mark).typed("Two").heard();
        assert_eq!(heard, [(RichBlockKind::Paragraph, "One".to_string()), (kind, "Two".to_string())], "after {mark:?}");
    }
}

/// A mark in front of a word that stands there, the letters one by one: they go in front of the word.
#[test]
fn a_mark_typed_in_front_of_a_text_leaves_the_caret_in_front_of_it() {
    let heard = Editor::open(vec![RichBlock::paragraph("milk")], 0, 0, 0).typed("-").typed(" ").typed("x").typed("y").heard();
    assert_eq!(heard, [(RichBlockKind::Bullet(0), "xymilk".to_string())]);
}

/// A button of a ribbon, with the caret inside the text: what is typed next goes on there.
#[test]
fn a_word_typed_after_a_button_of_a_ribbon_goes_on_where_the_caret_was() {
    for (button, kind) in [(0, RichBlockKind::Bullet(0)), (1, RichBlockKind::Heading(2))] {
        let there = |byte| Editor::open(vec![RichBlock::paragraph("One"), RichBlock::paragraph("milk")], 1, 0, byte);
        let heard = there(2).clicked(button).typed("X").heard();
        assert_eq!(heard, [(RichBlockKind::Paragraph, "One".to_string()), (kind.clone(), "miXlk".to_string())]);
        // Back again: a paragraph.
        let heard = there(4).clicked(button).clicked(button).typed("X").heard();
        assert_eq!(heard[1], (RichBlockKind::Paragraph, "milkX".to_string()));
    }
}

/// The caret behind a run with a style of its own, in a block of several runs.
#[test]
fn the_caret_of_a_block_with_styled_runs_stays_at_its_letter() {
    let block = || {
        RichBlock::new(
            RichBlockKind::Paragraph,
            vec![RichRun::plain("ab"), RichRun::plain("cd").with_format(RichFormat::Bold), RichRun::plain("ef")],
        )
    };
    for (run, byte, text) in [(0, 1, "aXbcdef"), (1, 1, "abcXdef"), (2, 1, "abcdeXf")] {
        let heard = Editor::open(vec![block()], 0, run, byte).clicked(0).typed("X").heard();
        assert_eq!(heard, [(RichBlockKind::Bullet(0), text.to_string())], "run {run}");
    }
}

/// A line break inside a block (Shift+Enter) and a tab make several runs of its text: the caret stays on its
/// line. It landed at the end of the first one.
#[test]
fn the_caret_of_a_block_with_lines_of_its_own_stays_on_its_line() {
    for (text, run, byte, wanted) in [
        ("milk\nand more", 2, 8, "milk\nand moreX"),
        ("milk\nand more", 2, 3, "milk\nandX more"),
        ("milk\n", 2, 0, "milk\nX"),
        ("a\tbc", 2, 1, "a\tbXc"),
    ] {
        for button in [0, 1] {
            let heard = Editor::open(vec![RichBlock::paragraph(text)], 0, run, byte).clicked(button).typed("X").heard();
            assert_eq!(heard[0].1, wanted, "{text:?}, button {button}");
        }
    }
}

/// An item that leaves its list is a paragraph, its caret at its letter; one that moves a level stays the
/// element it is.
#[test]
fn an_item_moved_in_or_out_keeps_its_caret() {
    let items = || vec![RichBlock::text(RichBlockKind::Bullet(0), "milk"), RichBlock::text(RichBlockKind::Bullet(0), "eggs")];
    let heard = Editor::open(items(), 1, 0, 2).pressed(VirtualKeyCode::Tab).typed("X").heard();
    assert_eq!(heard[1], (RichBlockKind::Bullet(1), "egXgs".to_string()));
    let heard = Editor::open(items(), 1, 0, 2).clicked(3).typed("X").heard();
    assert_eq!(heard[1], (RichBlockKind::Paragraph, "egXgs".to_string()));
}

/// A button takes the focus from the text, and its command is meant for the text all the same: for the
/// block the caret stands in, though no letter was typed there, and for what is selected. The bullets went
/// to the first block of the page, and Bold did nothing.
#[test]
fn a_button_changes_the_block_the_caret_is_in_and_what_is_selected() {
    let blocks = || ["One", "Two", "Three", "Four"].map(RichBlock::paragraph).to_vec();
    let mut editor = Editor::open(blocks(), 2, 0, 1).clicked(0);
    let kinds: Vec<RichBlockKind> = editor.heard().into_iter().map(|(kind, _)| kind).collect();
    let paragraph = RichBlockKind::Paragraph;
    assert_eq!(kinds, [paragraph.clone(), paragraph.clone(), RichBlockKind::Bullet(0), paragraph]);

    // Two buttons one after the other, for a word inside the text: its runs are others after the first.
    editor = Editor::open(blocks(), 1, 0, 0).select(1, 3).clicked(4);
    assert!(editor.has(1, 1, 3, RichFormat::Bold) && !editor.has(1, 0, 1, RichFormat::Bold), "\"wo\" and nothing else");
    assert_eq!(editor.selected(), [(1, 3)], "still selected, for the next button");
    editor = editor.clicked(5);
    assert!(editor.has(1, 1, 3, RichFormat::Bold) && editor.has(1, 1, 3, RichFormat::Italic), "both");
    assert!(!editor.has(1, 0, 1, RichFormat::Italic));
}

/// A mark and the letters behind it, all before the window draws again: the mark goes, the letters stand in
/// their order.
#[test]
fn letters_typed_before_the_next_picture_keep_their_order() {
    for (mark, kind) in [("- ", RichBlockKind::Bullet(0)), ("# ", RichBlockKind::Heading(1))] {
        let heard = Editor::open(one(), 1, 0, 0).typed_ahead(&[mark, "X", "Y", "Z"]).heard();
        assert_eq!(heard[1], (kind, "XYZ".to_string()), "after {mark:?}");
    }
}

/// Bold pressed with nothing selected is for the letters typed next.
#[test]
fn a_format_pressed_at_a_caret_is_for_what_is_typed_next() {
    let editor = Editor::open(vec![RichBlock::paragraph("One")], 0, 0, 3).clicked(4).typed("X");
    assert_eq!(editor.heard()[0].1, "OneX");
    assert!(editor.has(0, 3, 4, RichFormat::Bold) && !editor.has(0, 0, 3, RichFormat::Bold), "X and nothing else");
}

/// After Escape no word is shown as selected, and none is: a button changes no text nobody sees marked.
#[test]
fn a_selection_that_was_dropped_is_not_used_any_more() {
    let editor = Editor::open(vec![RichBlock::paragraph("One two")], 0, 0, 0).select(4, 7).pressed(VirtualKeyCode::Escape);
    assert!(editor.selected().is_empty(), "premise: Escape drops it");
    let editor = editor.clicked(4);
    assert!(!editor.has(0, 4, 7, RichFormat::Bold), "\"two\" stays as it was");
}

/// Another document in the same place, with an empty line where the caret stood: a button changes nothing in
/// the middle of it.
#[test]
fn a_caret_left_in_one_document_is_none_in_the_next() {
    let texts = |all: [&str; 3]| all.map(RichBlock::paragraph).to_vec();
    let editor = Editor::open(texts(["One", "", "Three"]), 1, 0, 0);
    // The last button shows the other document, and does not put the keyboard into it.
    let editor = editor.clicked(RIBBON.len());
    assert_eq!(editor.heard()[2].1, "Six", "premise: the other document");
    let kinds: Vec<RichBlockKind> = editor.clicked(0).heard().into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, [RichBlockKind::Bullet(0), RichBlockKind::Paragraph, RichBlockKind::Paragraph]);
}

/// A word selected in a plain field is not selected again when the field gets the focus back: the next letter would
/// replace that word. An app that puts the focus there finds a caret and no selection. Tab selects the whole value,
/// so that data is entered as Tab, type, Tab, type.
#[test]
fn a_field_that_gets_the_focus_back_does_not_select_the_old_word_again() {
    let by_the_app = selected_after_coming_back(|window, field| {
        let old_focus = window.common.layout_window.as_ref().and_then(|lw| lw.focus_manager.get_focused_node().copied());
        let _ = window.apply_system_change(&SystemChange::SetFocus {
            new_focus: Some(field),
            old_focus,
            moved_by: FocusMovedBy::PressOrApp,
        });
        // Every event pass ends with this: the field that got the focus gets its caret.
        let _ = window.apply_system_change(&SystemChange::FinalizePendingFocusChanges);
    });
    assert_eq!(by_the_app, [], "a caret, and no selection");

    let by_tab = selected_after_coming_back(|window, _field| {
        step(window, HeadlessEvent::KeyDown { virtual_keycode: VirtualKeyCode::Tab });
        step(window, HeadlessEvent::KeyUp { virtual_keycode: VirtualKeyCode::Tab });
    });
    assert_eq!(by_tab, [(0, 7)], "\"One two\", not only \"One\"");
}

/// What is selected in a field with the text "One two" when `come_back` has brought the focus back to it. Before that,
/// "One" was selected in it, and a button next to it was clicked.
fn selected_after_coming_back(come_back: impl FnOnce(&mut HeadlessWindow, DomNodeId)) -> Vec<(u32, u32)> {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, a_button_and_a_field);
    window.regenerate_layout().expect("the first layout");
    let _ = window.common.take_regeneration();
    let middle = |window: &HeadlessWindow, class: &str| {
        let place = rects_by_class(window, class)[0];
        (place.origin.x + place.size.width / 2.0, place.origin.y + place.size.height / 2.0)
    };
    let (x, y) = middle(&window, "__azul-native-text-input-container");
    click_at(&mut window, x, y);
    let lw = window.common.layout_window.as_mut().expect("laid out");
    assert!(lw.set_focused_selection_from_byte_range(0, 3), "premise: the first word is selected");
    let field = lw.focus_manager.get_focused_node().copied().expect("premise: the field has the focus");
    let (x, y) = middle(&window, "__azul-native-button");
    click_at(&mut window, x, y);
    let lw = window.common.layout_window.as_ref().expect("laid out");
    assert!(!lw.focus_is_editable(), "premise: the button took the focus");

    come_back(&mut window, field);

    let lw = window.common.layout_window.as_ref().expect("laid out");
    assert!(lw.focus_is_editable() && lw.text_edit_manager.has_active_editing(), "premise: the field takes letters");
    lw.document_selection_spans().iter().map(|span| (span.start_byte, span.end_byte)).collect()
}

extern "C" fn a_button_and_a_field(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let field = azul_layout::widgets::text_input::TextInput::create().with_text("One two".into()).dom();
    Dom::create_body().with_child(Button::create("B".into()).dom()).with_child(field)
}

/// A line put in leaves the caret in the paragraph below it, also when that one is on the next page.
#[test]
fn a_line_put_in_leaves_the_caret_below_it_on_any_page() {
    let blocks = || vec![RichBlock::paragraph("One"), RichBlock::paragraph("Two")];
    for page in [page as azul_core::callbacks::LayoutCallbackType, two_pages] {
        let heard = Editor::open_in(page, blocks(), 0, 0, 3).clicked(2).typed("X").heard();
        let texts: Vec<&str> = heard.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(texts, ["One", "", "X", "Two"], "{heard:?}");
    }
}

/// The hint in front of the editor goes with the first letter: the editor keeps the keyboard.
#[test]
fn an_editor_keeps_the_keyboard_when_something_in_front_of_it_goes() {
    let empty = vec![RichBlock::paragraph("")];
    let heard = Editor::open_in(page_with_a_hint, empty, 0, 0, 0).typed("a").typed("b").typed("c").heard();
    assert_eq!(heard, [(RichBlockKind::Paragraph, "abc".to_string())]);
}

/// The editor has the focus and nobody put a caret into it: the letters stand in its first block, in the
/// order they were typed.
#[test]
fn letters_typed_into_an_editor_without_a_caret_stand_in_its_first_block() {
    let mut editor = Editor::open(vec![RichBlock::paragraph("One"), RichBlock::paragraph("Two")], 1, 0, 0);
    editor.window.common.layout_window.as_mut().expect("laid out").text_edit_manager.multi_cursor = None;
    let heard = editor.typed("a").typed("b").heard();
    let texts: Vec<&str> = heard.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(texts, ["abOne", "Two"]);
}

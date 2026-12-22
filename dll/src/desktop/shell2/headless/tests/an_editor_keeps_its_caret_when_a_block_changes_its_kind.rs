//! A block of the rich text editor that changes its kind (`- ` makes a list item of a paragraph, a
//! button of a ribbon a heading, Tab moves an item) is another element after the rebuild. The caret goes
//! with the text: what is typed next stands behind it and the app hears of it.
//!
//! It stayed on the old element: the next letters went nowhere, or backwards into the first block, and
//! no app saved them (`AzNotes`, `AzWriter`, `AzMail`).

use azul_core::{
    callbacks::{FocusTarget, Update},
    dom::{DomId, DomNodeId, NodeId},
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
const RIBBON: [RichTextCommand; 4] = [
    RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)),
    RichTextCommand::ToggleKind(RichBlockKind::Heading(2)),
    RichTextCommand::InsertRule,
    RichTextCommand::Outdent,
];

struct Press {
    app: RefAny,
    command: usize,
}

/// A button of the ribbon, as an app writes one: the command, and the keyboard back to the editor.
extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, command)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.command)) else {
        return Update::DoNothing;
    };
    let Some(mut app) = app.downcast_mut::<NotesEditor>() else {
        return Update::DoNothing;
    };
    let update = app.editor.apply_command(info, RIBBON[command].clone());
    if let Some(host) = info.get_node_id_by_id_attribute(DomId::ROOT_ID, app.editor.host_id.as_str()) {
        let node = NodeHierarchyItemId::from_crate_internal(Some(host));
        info.set_focus(FocusTarget::Id(DomNodeId { dom: DomId::ROOT_ID, node }));
    }
    update
}

/// The ribbon over the editor.
extern "C" fn page(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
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
    for command in 0..RIBBON.len() {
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

struct Editor {
    window: HeadlessWindow,
    app: Arc<RefCell<RefAny>>,
}

impl Editor {
    /// The editor over `blocks`, the caret at `byte` of run `run` of block `block`.
    fn open(blocks: Vec<RichBlock>, block: usize, run: u32, byte: u32) -> Self {
        Self::open_in(page, blocks, block, run, byte)
    }

    /// The same in another page of the app.
    fn open_in(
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
        assert!(lw.start_editing_at(caret, DomId::ROOT_ID, node, 0), "a caret in the block");
        Self { window, app }
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            if !self.window.common.take_regeneration() {
                break;
            }
            self.window.regenerate_layout().expect("the rebuild");
        }
    }

    fn typed(mut self, text: &str) -> Self {
        type_line(&mut self.window, text);
        self.settle();
        self
    }

    fn pressed(mut self, key: VirtualKeyCode) -> Self {
        step(&mut self.window, HeadlessEvent::KeyDown { virtual_keycode: key });
        self.settle();
        step(&mut self.window, HeadlessEvent::KeyUp { virtual_keycode: key });
        self.settle();
        self
    }

    fn clicked(mut self, button: usize) -> Self {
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
    fn heard(&self) -> Vec<(RichBlockKind, String)> {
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

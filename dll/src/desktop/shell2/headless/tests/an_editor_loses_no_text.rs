//! A person who types fast, writes over several lines, undoes and redoes, cuts and copies by a button: what
//! the page shows is what the app has, at once, and the caret is where the next letter belongs.
//!
//! The app heard of a split, a merge or a text written over several lines with the next key only: letters
//! typed until then went into the old text, and after an input method's commit it heard nothing.

use azul_core::{
    callbacks::Update,
    dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, NodeId},
    selection::{CursorAffinity, DocumentSelectionSpan, GraphemeClusterId, SelectionOwner, TextCursor},
    styled_dom::NodeHierarchyItemId,
    window::VirtualKeyCode,
};
use azul_layout::{callbacks::CallbackInfo, widgets::{
    rich_text::{RichBlock, RichBlockKind, RichFormat, RichTable, RichTextDoc},
    rich_text_editor::{RichPerson, RichPersonVec, RichTextEditorState},
}};

use super::{
    an_editor_keeps_its_caret_when_a_block_changes_its_kind::{page, page_with_a_field, Editor},
    *,
};

const BULLETS: usize = 0;
const BOLD: usize = 4;
const ITALIC: usize = 5;
const UNDO: usize = 6;
const REDO: usize = 7;
const COPY: usize = 8;
const CUT: usize = 9;
const PASTE: usize = 10;

fn lines(texts: &[&str]) -> Vec<RichBlock> {
    texts.iter().map(|text| RichBlock::paragraph(*text)).collect()
}

impl Editor {
    fn texts(&self) -> Vec<String> {
        self.heard().into_iter().map(|(_, text)| text).collect()
    }

    /// The key goes down, and nothing else happens before what comes next.
    fn key_down(mut self, key: VirtualKeyCode) -> Self {
        step(&mut self.window, HeadlessEvent::KeyDown { virtual_keycode: key });
        self
    }

    fn key_up(mut self, key: VirtualKeyCode) -> Self {
        step(&mut self.window, HeadlessEvent::KeyUp { virtual_keycode: key });
        self
    }

    /// A shortcut with the platform's command key.
    fn command(self, key: VirtualKeyCode) -> Self {
        let held = if cfg!(target_os = "macos") { VirtualKeyCode::LWin } else { VirtualKeyCode::LControl };
        let mut editor = self.key_down(held).key_down(key).key_up(key).key_up(held);
        editor.settle();
        editor
    }

    /// The app shows the document of `state` in the same place, as after a key of its own.
    fn show(mut self, state: &RichTextEditorState) -> Self {
        self.app.borrow_mut().downcast_mut::<NotesEditor>().expect("the app's state").editor = state.clone();
        self.window.regenerate_layout().expect("the page with the other document");
        self.settle();
        self
    }

    fn state(&self) -> RichTextEditorState {
        self.app.borrow_mut().downcast_ref::<NotesEditor>().expect("the app's state").editor.clone()
    }

    fn copied(&self) -> Option<String> {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        lw.clipboard_manager.get_copy_content().map(|content| content.plain_text.as_str().to_string())
    }
}

/// Everything is selected and written over, over two lines: the letter is all there is, in the page and in
/// the app. The page went blank and the app kept the old lines.
#[test]
fn a_letter_typed_over_several_lines_takes_their_place() {
    for text in ["x", "x\u{4f60}"] {
        let editor = Editor::open(lines(&["one", "two"]), 1, 0, 3).command(VirtualKeyCode::A).typed(text);
        assert_eq!(editor.texts(), [text]);
        assert_eq!(editor.typed("y").texts(), [format!("{text}y")], "and typing goes on behind it");
    }
}

/// The same before the window draws again: a fast typist.
#[test]
fn letters_typed_over_several_lines_keep_their_order() {
    let editor = Editor::open(lines(&["one", "two", "three"]), 0, 0, 0).command(VirtualKeyCode::A);
    assert_eq!(editor.typed_ahead(&["a", "b", "c"]).texts(), ["abc"]);
}

/// Return, and the next letter while Return is still held down: it stands in the new line.
#[test]
fn a_letter_typed_before_return_is_let_go_stands_in_the_new_line() {
    let editor = Editor::open(lines(&["One"]), 0, 0, 3).key_down(VirtualKeyCode::Return);
    let editor = editor.typed_ahead(&["t", "w", "o"]).key_up(VirtualKeyCode::Return);
    assert_eq!(editor.texts(), ["One", "two"]);
}

/// Backspace at the start of a line joins it to the one above, and the next letter stands at the seam.
#[test]
fn a_letter_typed_right_after_two_lines_were_joined_stands_at_the_seam() {
    let editor = Editor::open(lines(&["One", "two"]), 1, 0, 0).key_down(VirtualKeyCode::Back);
    let editor = editor.typed_ahead(&["-"]).key_up(VirtualKeyCode::Back);
    assert_eq!(editor.texts(), ["One-two"]);
}

/// Backspace at the start of an item takes it out of its list, the next one joins it to the line above; Delete
/// at the end of a line takes the next line up. In the middle of a line both take a letter, as ever.
#[test]
fn a_key_at_the_edge_of_a_line_joins_it() {
    let back = |editor: Editor| editor.pressed(VirtualKeyCode::Back);
    let item = vec![RichBlock::paragraph("One"), RichBlock::text(RichBlockKind::Bullet(0), "two")];
    let editor = back(Editor::open(item, 1, 0, 0));
    assert_eq!(editor.heard()[1], (RichBlockKind::Paragraph, "two".to_string()));
    assert_eq!(back(editor).texts(), ["Onetwo"]);
    let editor = Editor::open(lines(&["One", "two"]), 0, 0, 3).pressed(VirtualKeyCode::Delete);
    assert_eq!(editor.texts(), ["Onetwo"]);
    assert_eq!(editor.clicked(UNDO).texts(), ["One", "two"]);
    assert_eq!(back(Editor::open(lines(&["One", "two"]), 1, 0, 1)).texts(), ["One", "wo"]);
    assert_eq!(back(Editor::open(lines(&["One"]), 0, 0, 0)).texts(), ["One"], "nothing above it");
}

/// Undo and Redo leave the caret where the text changed, not at the end of the document.
#[test]
fn undo_and_redo_leave_the_caret_where_the_text_changed() {
    for by_button in [true, false] {
        let undo = |editor: Editor| if by_button { editor.clicked(UNDO) } else { editor.command(VirtualKeyCode::Z) };
        let redo = |editor: Editor| if by_button { editor.clicked(REDO) } else { editor.command(VirtualKeyCode::Y) };
        let editor = Editor::open(lines(&["One", "Two", "Three"]), 0, 0, 3).typed("abc");
        let editor = undo(editor);
        assert_eq!(editor.texts(), ["One", "Two", "Three"], "button: {by_button}");
        let editor = redo(editor);
        assert_eq!(editor.texts(), ["Oneabc", "Two", "Three"], "button: {by_button}");
        assert_eq!(editor.typed("X").texts(), ["OneabcX", "Two", "Three"], "button: {by_button}");
        // A line that was split comes together again, and the caret stands at the seam.
        let editor = undo(Editor::open(lines(&["One", "Two"]), 0, 0, 1).pressed(VirtualKeyCode::Return));
        assert_eq!(editor.typed("X").texts(), ["OXne", "Two"], "button: {by_button}");
    }
}

/// Typing at another place is a step of its own: the undo takes back what was typed last, not all of it.
#[test]
fn what_is_typed_at_another_place_is_undone_by_itself() {
    let editor = Editor::open(lines(&["One"]), 0, 0, 3).typed(" two").pressed(VirtualKeyCode::Home).typed("X");
    assert_eq!(editor.texts(), ["XOne two"], "premise");
    let editor = editor.clicked(UNDO);
    assert_eq!(editor.texts(), ["One two"]);
    assert_eq!(editor.clicked(UNDO).texts(), ["One"]);
}

/// A mark that made a list comes back as it was typed.
#[test]
fn an_undo_after_a_mark_gives_the_mark_back() {
    let editor = Editor::open(lines(&[""]), 0, 0, 0).typed("- ").clicked(UNDO);
    assert_eq!(editor.heard(), [(RichBlockKind::Paragraph, "- ".to_string())]);
    assert_eq!(editor.typed("a").texts(), ["- a"], "and stays one while typing goes on");
}

/// What is selected over several lines stays so when a button was pressed: the next one is for all of it.
#[test]
fn two_buttons_after_each_other_change_every_selected_line() {
    let editor = Editor::open(lines(&["One", "", "Three", "Four"]), 0, 0, 1);
    let mut editor = editor.key_down(VirtualKeyCode::LShift);
    for _ in 0..3 {
        editor = editor.key_down(VirtualKeyCode::Down).key_up(VirtualKeyCode::Down);
        if editor.selected().len() == 3 {
            break;
        }
    }
    let kinds = |editor: &Editor| editor.heard().into_iter().map(|(kind, _)| kind).collect::<Vec<_>>();
    let (bullet, plain) = (RichBlockKind::Bullet(0), RichBlockKind::Paragraph);
    let editor = editor.key_down(VirtualKeyCode::End).key_up(VirtualKeyCode::End).key_up(VirtualKeyCode::LShift);
    assert_eq!(editor.selected().len(), 3, "premise: three lines, {:?}", editor.selected());
    let editor = editor.clicked(BOLD).clicked(ITALIC).clicked(BULLETS);
    let kinds = kinds(&editor);
    assert_eq!(kinds, [bullet.clone(), bullet.clone(), bullet, plain]);
    assert!(editor.has(0, 1, 3, RichFormat::Bold) && editor.has(0, 1, 3, RichFormat::Italic), "both");
    assert!(!editor.has(0, 0, 1, RichFormat::Bold), "the letter in front of it stays plain");
}

/// Copy and Cut by a button take what was selected, in one line and over several.
#[test]
fn a_button_copies_and_cuts_what_was_selected() {
    let editor = Editor::open(lines(&["One two"]), 0, 0, 0).select(4, 7).clicked(COPY);
    assert_eq!(editor.copied().as_deref(), Some("two"));
    assert_eq!(editor.texts(), ["One two"]);
    let editor = editor.clicked(CUT);
    assert_eq!((editor.copied().as_deref(), editor.texts()), (Some("two"), vec!["One ".to_string()]));
    assert_eq!(editor.typed("X").texts(), ["One X"]);

    let editor = Editor::open(lines(&["One", "Two"]), 0, 0, 0).command(VirtualKeyCode::A).clicked(CUT);
    assert_eq!((editor.copied().as_deref(), editor.texts()), (Some("One\nTwo"), vec![String::new()]));
    assert_eq!(editor.typed("X").clicked(UNDO).clicked(UNDO).texts(), ["One", "Two"], "and Undo brings it back");
}

/// The keyboard was in another field (the receiver of a mail) when the button was pressed: a format goes back
/// to the text, to the place somebody wrote at last, and so do the letters after it. The clipboard goes
/// nowhere: nobody has said where to. It went to the end of the document, behind the quoted mail.
#[test]
fn a_button_pressed_after_another_field_had_the_keyboard() {
    let there = || {
        let editor = Editor::open_in(page_with_a_field, lines(&["One", "Two"]), 0, 0, 3).typed("a");
        let place = rects_by_class(&editor.window, "__azul-native-text-input-container")[0];
        let mut editor = editor;
        click_at(&mut editor.window, place.origin.x + 5.0, place.origin.y + place.size.height / 2.0);
        editor.settle();
        editor
    };
    let editor = there().clicked(BOLD).typed("b");
    assert_eq!(editor.texts(), ["Oneab", "Two"]);
    assert!(editor.has(0, 4, 5, RichFormat::Bold) && !editor.has(0, 0, 4, RichFormat::Bold), "b and nothing else");
    let editor = there().clicked(PASTE);
    assert_eq!(editor.texts(), ["Onea", "Two"]);
}

/// Escape in a field with words in it leaves the keyboard there: what is pasted next went nowhere. An empty
/// field lets go of it.
#[test]
fn escape_leaves_the_keyboard_in_a_field_with_words_in_it() {
    let mut editor = Editor::open_in(page_with_a_field, lines(&["One"]), 0, 0, 3);
    let place = rects_by_class(&editor.window, "__azul-native-text-input-container")[0];
    click_at(&mut editor.window, place.origin.x + 5.0, place.origin.y + place.size.height / 2.0);
    editor.settle();
    let focus = |editor: &Editor| {
        let lw = editor.window.common.layout_window.as_ref().expect("laid out");
        lw.focus_manager.get_focused_node().copied()
    };
    let field = focus(&editor);
    assert!(field.is_some(), "premise: the field has the keyboard");
    let editor = editor.pressed(VirtualKeyCode::Escape);
    assert_eq!(focus(&editor), field);
    let editor = editor.command(VirtualKeyCode::A).pressed(VirtualKeyCode::Back).pressed(VirtualKeyCode::Escape);
    assert_eq!(focus(&editor), None, "nothing is in it");
    assert_eq!(editor.texts(), ["One"]);
}

/// Escape drops the selection; the keyboard stays in the text. After it Tab leaves a list, which moves its
/// item otherwise.
#[test]
fn escape_keeps_the_keyboard_in_the_text() {
    let editor = Editor::open(lines(&["One two"]), 0, 0, 0).select(4, 7).pressed(VirtualKeyCode::Escape);
    assert!(editor.selected().is_empty());
    assert_eq!(editor.typed("X").texts(), ["One twoX"]);

    let items = || ["milk", "eggs"].map(|text| RichBlock::text(RichBlockKind::Bullet(0), text)).to_vec();
    let item = || Editor::open(items(), 1, 0, 4);
    assert_eq!(item().pressed(VirtualKeyCode::Tab).heard()[1].0, RichBlockKind::Bullet(1), "premise");
    let editor = item().pressed(VirtualKeyCode::Escape).pressed(VirtualKeyCode::Tab);
    assert_eq!(editor.heard()[1].0, RichBlockKind::Bullet(0));
    let lw = editor.window.common.layout_window.as_ref().expect("laid out");
    assert!(!lw.focus_is_editable(), "Tab went on to the next control");
}

/// Two documents with the same text, one after the other in the same place: each has its own caret, its own
/// letters and its own undo.
#[test]
fn two_documents_with_the_same_text_are_two() {
    let editor = Editor::open(lines(&["same", "end"]), 0, 0, 4).typed("X");
    let first = editor.state();
    let other = RichTextEditorState::create(RichTextDoc::from_blocks(lines(&["sameX", "end"])));
    let editor = editor.show(&other);
    assert_eq!(editor.texts(), ["sameX", "end"]);
    assert_eq!(editor.clicked(UNDO).texts(), ["sameX", "end"], "nothing was done in this one yet");

    // Who wrote in the one before goes on in this one, from its top.
    let editor = Editor::open(lines(&["same", "end"]), 0, 0, 4).typed("X").show(&other).typed("Y");
    assert_eq!(editor.texts(), ["YsameX", "end"]);
    let second = editor.state();
    let editor = editor.show(&first).command(VirtualKeyCode::Z);
    assert_eq!(editor.texts(), ["same", "end"], "the undo of the first one");
    assert_eq!(second.doc.plain_text().as_str(), "YsameX\nend", "and the other one stays as it was");
}

/// What was typed and then taken away again letter by letter is there after one undo.
#[test]
fn a_word_that_was_deleted_comes_back_by_itself() {
    let mut editor = Editor::open(lines(&["One"]), 0, 0, 3).typed(" two");
    for _ in 0..4 {
        editor = editor.pressed(VirtualKeyCode::Back);
    }
    assert_eq!(editor.texts(), ["One"], "premise");
    let editor = editor.clicked(UNDO);
    assert_eq!(editor.texts(), ["One two"]);
    assert_eq!(editor.clicked(UNDO).texts(), ["One"]);
}

impl Editor {
    /// Another caret at `byte` of line `line`, as Ctrl and a click there put it.
    fn and_a_caret(mut self, line: usize, byte: u32) -> Self {
        let node = self.line(line);
        let lw = self.window.common.layout_window.as_mut().expect("laid out");
        let caret = TextCursor {
            cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: byte },
            affinity: CursorAffinity::Leading,
        };
        assert!(lw.add_app_cursor(node, caret), "a caret in line {line}");
        self
    }

    /// The element of line `line`.
    fn line(&self, line: usize) -> DomNodeId {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
        let id = format!("{}-{line}", self.state().host_id.as_str());
        let node = nodes.internal.iter().position(|node| node.has_id(&id)).expect("the line");
        DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(node))) }
    }

    /// Where carets are painted: whose, and in which element.
    fn carets(&self) -> Vec<(SelectionOwner, Option<DomNodeId>)> {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        let painted = lw.text_edit_manager.build_cursor_locations();
        painted.iter().map(|caret| (caret.owner, caret.block.element_dom_node())).collect()
    }
}

/// A caret in each of several lines: letters, Backspace and Delete go to all of them, one undo takes each back.
#[test]
fn keys_go_to_the_carets_of_every_line() {
    for count in [2, 3] {
        let texts = ["one", "two", "three"];
        let there = || {
            (1..count).fold(Editor::open(lines(&texts), 0, 0, 1), |editor, line| editor.and_a_caret(line, 1))
        };
        let wanted = |change: fn(&str) -> String| -> Vec<String> {
            texts.iter().enumerate().map(|(i, t)| if i < count { change(t) } else { (*t).to_string() }).collect()
        };
        let editor = there().typed("x").typed("y");
        assert_eq!(editor.texts(), wanted(|t| format!("{}xy{}", &t[..1], &t[1..])), "{count} carets");
        assert_eq!(editor.clicked(UNDO).texts(), texts, "{count} carets, one undo");
        let editor = there().pressed(VirtualKeyCode::Back);
        assert_eq!(editor.texts(), wanted(|t| t[1..].to_string()), "{count} carets, Backspace");
        let editor = there().pressed(VirtualKeyCode::Delete);
        assert_eq!(editor.texts(), wanted(|t| format!("{}{}", &t[..1], &t[2..])), "{count} carets, Delete");
        let editor = there().pressed(VirtualKeyCode::Right).typed("x");
        assert_eq!(editor.texts(), wanted(|t| format!("{}x{}", &t[..2], &t[2..])), "{count} carets, an arrow");
    }
}

/// A list button and a letter behind it act on the line of every caret; Escape leaves the one that was set last.
#[test]
fn a_button_and_escape_with_several_carets() {
    let there = || Editor::open(lines(&["one", "two", "three"]), 0, 0, 3).and_a_caret(2, 5);
    let editor = there().clicked(BULLETS).typed("x");
    let item = |text: &str| (RichBlockKind::Bullet(0), text.to_string());
    assert_eq!(editor.heard(), [item("onex"), (RichBlockKind::Paragraph, "two".to_string()), item("threex")]);
    let editor = there().pressed(VirtualKeyCode::Escape).typed("x");
    assert_eq!(editor.texts(), ["one", "two", "threex"]);
}

/// The caret that was set last stays the one Escape leaves, wherever it is in the text and whatever was typed.
#[test]
fn escape_leaves_the_caret_that_was_set_last() {
    let is_in_the_first_line = |editor: Editor, after: &str| {
        let lw = editor.window.common.layout_window.as_ref().expect("laid out");
        let block = lw.text_edit_manager.get_editing_block().and_then(|block| block.element_dom_node());
        assert_eq!(block, Some(editor.line(0)), "after {after}");
        editor
    };
    let editor = Editor::open(lines(&["one", "two"]), 1, 0, 3).and_a_caret(0, 3);
    let editor = is_in_the_first_line(editor.typed("xy"), "typing");
    let editor = is_in_the_first_line(editor.pressed(VirtualKeyCode::Back), "Backspace");
    let editor = is_in_the_first_line(editor.typed("-a"), "typing again");
    let editor = is_in_the_first_line(editor.pressed(VirtualKeyCode::Escape), "Escape");
    assert_eq!(editor.typed("z").texts(), ["onex-az", "twox-a"]);
}

/// Backspace takes what is selected and nothing beside it, with the key for a whole word held too.
#[test]
fn a_word_key_takes_what_is_selected() {
    for (byte, step) in [(4, VirtualKeyCode::Right), (9, VirtualKeyCode::Left)] {
        let caret = Editor::open(lines(&["say hello you"]), 0, 0, byte).key_down(VirtualKeyCode::LShift);
        let selected = (0..5).fold(caret, |editor, _| editor.pressed(step)).key_up(VirtualKeyCode::LShift);
        assert_eq!(selected.command(VirtualKeyCode::Back).texts(), ["say  you"]);
    }
}

/// Another person's caret: shown in the paragraph it is in, also when nobody edits here; it moves along when
/// this person writes in front of it, takes no letter and changes nothing of this person's.
#[test]
fn another_persons_caret_is_shown_where_it_is_and_moves_along() {
    let anna = SelectionOwner::new(1, 2);
    let mut editor = Editor::open(lines(&["one", "two"]), 0, 0, 0);
    let second = editor.line(1);
    let span = DocumentSelectionSpan { node: second, start_byte: 3, end_byte: 3 };
    let lw = editor.window.common.layout_window.as_mut().expect("laid out");
    lw.text_edit_manager.clear_editing();
    assert!(lw.show_person(anna, &[span]));
    assert_eq!(editor.carets(), [(anna, Some(second))], "nobody edits here");

    let editor = editor.and_a_caret(1, 0).typed("ab");
    assert_eq!(editor.texts(), ["one", "abtwo"], "one text, once");
    let lw = editor.window.common.layout_window.as_ref().expect("laid out");
    let place = lw.text_edit_manager.people[0];
    let line = place.block.element().expect("a line");
    assert_eq!(lw.resolve_cursor_to_text_byte(DomId::ROOT_ID, line, &place.cursor()), 5, "behind the same letter");
    let mut editor = editor.clicked(UNDO);
    assert_eq!(editor.texts(), ["one", "two"]);
    let lw = editor.window.common.layout_window.as_mut().expect("laid out");
    assert!(lw.show_person(anna, &[]), "she left");
    assert!(lw.text_edit_manager.people.is_empty());
    assert!(!lw.show_person(SelectionOwner::LOCAL, &[span]), "nobody else moves this person's caret");
}

/// Several lines made a list, and undone: the next letter stands where the selection ended.
#[test]
fn a_letter_after_an_undo_over_several_lines_stands_at_their_end() {
    let editor = Editor::open(lines(&["one", "two"]), 1, 0, 3).command(VirtualKeyCode::A).clicked(BULLETS);
    assert_eq!(editor.command(VirtualKeyCode::Z).typed("x").texts(), ["one", "twox"]);
}

/// A caret that is placed anew where the last letter stands begins a step of its own.
#[test]
fn a_letter_typed_after_coming_back_to_the_text_is_undone_by_itself() {
    let mut editor = Editor::open(lines(&["one"]), 0, 0, 3).typed("a");
    editor.window.common.layout_window.as_mut().expect("laid out").text_edit_manager.clear_editing();
    assert_eq!(editor.and_a_caret(0, 4).typed("b").clicked(UNDO).texts(), ["onea"]);
}

/// The editor in a document other people write in: what they did comes when the pointer is over a strip under
/// the text, which takes no focus (a program has a timer). `RIGHT` of its middle nothing but people come.
extern "C" fn shared_page(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let strip = |class: &str, callback: extern "C" fn(RefAny, CallbackInfo) -> Update| {
        Dom::create_div()
            .with_css("height: 20px;")
            .with_class(class.into())
            .with_callback(EventFilter::Hover(HoverEventFilter::MouseEnter), data.clone(), callback as usize)
    };
    let strips = [strip("a-line-above", a_line_above), strip("words-in-front", words_in_front), strip("nobody", nobody)];
    let beside = Dom::create_div()
        .with_css("height: 20px;")
        .with_class("list-of-fonts".into())
        .with_tab_index(azul_core::dom::TabIndex::Auto);
    strips.into_iter().fold(page(data.clone(), info).with_child(beside), Dom::with_child)
}

/// Anna has selected everything from the second letter of the first block on; her caret is in the last block.
fn anna(blocks: &[RichBlock]) -> RichPersonVec {
    let last = blocks.len() - 1;
    let person = RichPerson::create(SelectionOwner::new(1, 2), "Anna".into(), last, blocks[last].flat().len());
    vec![RichPerson { anchor_block: 0, anchor_byte: 1, ..person }].into()
}

fn somebody_else(mut data: RefAny, info: CallbackInfo, change: fn(&mut Vec<RichBlock>), is_there: bool) -> Update {
    let mut app = data.downcast_mut::<NotesEditor>().expect("the app's state");
    let _ = app.editor.sync(info);
    let mut blocks = app.editor.doc.blocks().to_vec();
    change(&mut blocks);
    let people = if is_there { anna(&blocks) } else { Vec::new().into() };
    app.editor.take_in(info, RichTextDoc::from_blocks(blocks), people)
}

extern "C" fn a_line_above(data: RefAny, info: CallbackInfo) -> Update {
    somebody_else(data, info, |blocks| blocks.insert(0, RichBlock::paragraph("new")), true)
}

extern "C" fn words_in_front(data: RefAny, info: CallbackInfo) -> Update {
    somebody_else(data, info, |blocks| *blocks = blocks.iter().map(|b| RichBlock::paragraph(&format!("> {}", b.flat()))).collect(), true)
}

extern "C" fn nobody(data: RefAny, info: CallbackInfo) -> Update {
    somebody_else(data, info, |_| {}, false)
}

impl Editor {
    /// The cell `cell` of row `row` of the table in block `block`.
    fn cell(&self, block: usize, row: usize, cell: usize) -> DomNodeId {
        let lw = self.window.common.layout_window.as_ref().expect("laid out");
        let hierarchy = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_hierarchy.as_container();
        let child = |node: NodeId, index: usize| node.az_children(&hierarchy).nth(index).expect("a child");
        let table = self.line(block).node.into_crate_internal().expect("the table");
        let node = NodeHierarchyItemId::from_crate_internal(Some(child(child(table, row), cell)));
        DomNodeId { dom: DomId::ROOT_ID, node }
    }

    fn in_a_shared_document(texts: &[&str], block: usize, byte: u32) -> Self {
        Self::open_in(shared_page, lines(texts), block, 0, byte)
    }

    /// The pointer goes over the strip `class`.
    fn over(mut self, class: &str) -> Self {
        let strip = rects_by_class(&self.window, class)[0];
        step(&mut self.window, HeadlessEvent::MouseMove { x: strip.origin.x + 5.0, y: strip.origin.y + 10.0 });
        self.settle();
        self
    }
}

/// Somebody else writes while a person types: nobody's words are lost, the caret stays at its letter, and an
/// undo takes back this person's words alone.
#[test]
fn what_somebody_else_writes_leaves_my_caret_and_my_undo() {
    let editor = Editor::in_a_shared_document(&["one", "two"], 1, 1).typed("x").over("a-line-above");
    assert_eq!(editor.texts(), ["new", "one", "txwo"]);
    let editor = editor.typed("y");
    assert_eq!(editor.texts(), ["new", "one", "txywo"], "the caret went down with its line");
    let editor = editor.over("words-in-front").typed("z");
    assert_eq!(editor.texts(), ["> new", "> one", "> txyzwo"]);
    let editor = (0..3).fold(editor, |editor, _| editor.clicked(UNDO));
    assert_eq!(editor.texts(), ["> new", "> one", "> two"], "their words stay");
    let editor = (0..3).fold(editor, |editor, _| editor.clicked(REDO));
    assert_eq!(editor.texts(), ["> new", "> one", "> txyzwo"]);
}

/// Everybody else is seen with one caret, a name and what they have selected, also over several paragraphs and
/// in the lines that came with their change; who left is gone.
#[test]
fn other_people_are_seen_in_the_text() {
    let owner = SelectionOwner::new(1, 2);
    let editor = Editor::in_a_shared_document(&["one", "two"], 1, 1).over("a-line-above");
    let (first, last) = (editor.line(0), editor.line(2));
    let carets = editor.carets();
    assert_eq!(carets.iter().filter(|(whose, _)| *whose == owner).collect::<Vec<_>>(), [&(owner, Some(last))]);
    assert!(carets.contains(&(SelectionOwner::LOCAL, Some(last))), "and this person's: {carets:?}");
    let lw = editor.window.common.layout_window.as_ref().expect("laid out");
    assert_eq!(lw.text_edit_manager.owner_names[&owner].as_str(), "Anna");
    let painted = &lw.text_edit_manager.build_text_selections_map()[&DomId::ROOT_ID].remote_ranges;
    assert_eq!(painted.len(), 3, "a highlight in each block");
    assert_eq!(painted.keys().next().and_then(|block| block.element_dom_node()), Some(first));

    let editor = editor.over("nobody");
    let carets = editor.carets();
    assert!(carets.iter().all(|(whose, _)| *whose == SelectionOwner::LOCAL), "she left: {carets:?}");
    assert_eq!(editor.typed("x").texts(), ["new", "one", "txwo"]);
}

/// A caret in a cell of a table stays in its cell when somebody writes a line above the table; the next letter
/// went to the top of the document.
#[test]
fn a_caret_in_a_table_stays_in_its_cell_when_somebody_else_writes() {
    let table = RichBlock::new(RichBlockKind::Table(RichTable::create_empty(2, 2)), Vec::new());
    let mut doc = RichTextDoc::from_blocks(vec![RichBlock::paragraph("one"), table]);
    assert!(doc.set_table_cell(1, 1, 0, "c"));
    let mut editor = Editor::open_in(shared_page, doc.take_blocks(), 0, 0, 0);
    let cell = editor.cell(1, 1, 0);
    let lw = editor.window.common.layout_window.as_mut().expect("laid out");
    lw.text_edit_manager.clear_editing();
    let at_its_start = TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 0 },
        affinity: CursorAffinity::Leading,
    };
    assert!(lw.add_app_cursor(cell, at_its_start), "a caret in the cell");
    let editor = editor.typed("a").over("a-line-above").typed("b");
    assert_eq!(editor.texts(), ["new", "one", ""]);
    let state = editor.state();
    let Some(RichBlockKind::Table(table)) = state.doc.block(2).map(|block| &block.kind) else {
        panic!("the table is there: {:?}", state.doc);
    };
    assert_eq!(table.rows.as_ref()[1].cell(0), "abc");
}

/// The focus is on something beside the text (a list of fonts), a word is selected, and somebody else writes:
/// the selection is what the next button and the next letter are for.
#[test]
fn a_selection_the_focus_left_stays_when_somebody_else_writes() {
    let mut editor = Editor::in_a_shared_document(&["one", "two"], 1, 1).select(0, 3);
    let list = rects_by_class(&editor.window, "list-of-fonts")[0];
    click_at(&mut editor.window, list.origin.x + 5.0, list.origin.y + 10.0);
    editor.settle();
    let editor = editor.over("a-line-above").typed("z");
    assert_eq!(editor.texts(), ["new", "one", "two"], "nobody writes in the text now");
    let editor = editor.clicked(BOLD);
    assert!(editor.has(2, 0, 3, RichFormat::Bold), "the word that was selected: {:?}", editor.state().doc);
    assert_eq!(editor.typed("x").texts(), ["new", "one", "x"]);
}

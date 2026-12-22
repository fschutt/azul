//! A person who types fast, writes over several lines, undoes and redoes, cuts and copies by a button: what
//! the page shows is what the app has, at once, and the caret is where the next letter belongs.
//!
//! The app heard of a split, a merge or a text written over several lines with the next key only: letters
//! typed until then went into the old text, and after an input method's commit it heard nothing.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    selection::{CursorAffinity, DocumentSelectionSpan, GraphemeClusterId, SelectionOwner, TextCursor},
    styled_dom::NodeHierarchyItemId,
    window::VirtualKeyCode,
};
use azul_layout::widgets::{
    rich_text::{RichBlock, RichBlockKind, RichFormat, RichTextDoc},
    rich_text_editor::RichTextEditorState,
};

use super::{
    an_editor_keeps_its_caret_when_a_block_changes_its_kind::{page_with_a_field, Editor},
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

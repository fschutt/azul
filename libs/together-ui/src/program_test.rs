//! What a program says of a document before it is open with others and when it is.

use super::*;
use crate::doc::{
    doc_test::{doc_of, file, File, World},
    Taken,
};

const ID: &str = "letter";

/// A program with one document.
struct Pad {
    kit: RefAny,
    others: WithOthers,
    doc: RichTextDoc,
    file: File,
}

impl Pad {
    fn new(window: &str, file: File) -> Pad {
        Pad { kit: RefAny::new(()), others: WithOthers::default(), doc: doc_of(window), file }
    }
}

impl Program for Pad {
    const NAME: &'static str = "Pad";

    fn kit(&self) -> &RefAny {
        &self.kit
    }

    fn with_others(&self) -> &WithOthers {
        &self.others
    }

    fn with_others_mut(&mut self) -> &mut WithOthers {
        &mut self.others
    }

    fn shown(&self) -> Option<String> {
        Some(ID.to_string())
    }

    fn text(&self, _id: &str) -> Option<RichTextDoc> {
        Some(self.doc.clone())
    }

    fn older_file(&self, _id: &str) -> Option<RichTextDoc> {
        (self.doc != self.file.doc).then(|| self.file.doc.clone())
    }

    fn text_mark(&self, _id: &str) -> Option<TextMark> {
        self.file.mark
    }

    fn set_text_mark(&mut self, _id: &str, mark: TextMark) {
        self.file.mark = Some(mark);
    }

    fn on_editor<R>(&mut self, _id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R> {
        Some(f(&mut RichTextEditorState::create(self.doc.clone())))
    }

    fn changed(&mut self, _id: &str) {}

    fn show(&mut self, _id: &str, _info: &mut CallbackInfo, _app: &RefAny) -> Show {
        Show::Here
    }

    fn say(&mut self, words: String) {
        panic!("{words}");
    }

    fn sync(&mut self, _info: &mut CallbackInfo) {}
}

#[test]
fn a_new_link_before_the_file_was_written_again_brings_each_word_once() {
    let w = World::new();
    let (mut a, first) = w.begun("a", "one");
    assert_eq!(a.mine(&doc_of("one two"), w.now()), Taken::Yes);
    w.all_have(&mut a, "one two");
    a.part(w.now());
    // The file still has the first text; what is in the window was made from the last one the others had.
    let mut pad = Pad::new("one two three", first.clone());
    pad.others.live.push((ID.to_string(), a));
    let left = leave(&mut pad, ID);
    assert!(left.is_some() && left != first.mark && pad.file.mark == left && !pad.others.has(ID));
    let (older, mark) = made_from(&pad, ID, left);
    let mut a = w.begin_from("a", pad.text(ID), older, mark);
    w.all_have(&mut a, "one two three");
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn the_file_of_a_document_that_was_opened_says_what_it_was_made_from() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    // The window has another text than the file: that is written anyway.
    let mut pad = Pad::new("one two", file("one", None));
    mark_file(&mut pad, ID, &mut a, w.now());
    assert_eq!(pad.file.mark, None);
    // That write was on its way before the document was open: it has no mark.
    pad.file.doc = pad.doc.clone();
    let later = w.now() + MARK_AGAIN_MS;
    mark_file(&mut pad, ID, &mut a, later);
    assert!(pad.file.mark.is_some() && pad.file.mark == a.mark());
    // Once, and not each time that somebody writes.
    pad.file.mark = None;
    mark_file(&mut pad, ID, &mut a, later + MARK_AGAIN_MS);
    assert_eq!(pad.file.mark, None);
}

/// The list of releases named the level 2 while a document was open, and a second one opens after that. Both ask for an update from then on, when a manager
/// raises them to it.
#[test]
fn every_open_document_hears_the_level_of_the_list() {
    let (w, another) = (World::new(), World::new());
    let mut pad = Pad::new("one", file("one", None));
    let levels = |pad: &Pad| pad.others.live.iter().map(|(_, live)| live.live.together.released_level()).collect::<Vec<_>>();
    pad.others.live.push((ID.to_string(), w.begun("a", "one").0));
    pad.others.tell_level();
    assert_eq!(levels(&pad), [0], "no list named one");
    pad.others.level = 2;
    pad.others.tell_level();
    pad.others.live.push(("second".to_string(), another.begun("b", "one").0));
    assert_eq!(levels(&pad), [2, 0]);
    pad.others.tell_level();
    assert_eq!(levels(&pad), [2, 2]);
    // The person follows another channel now, whose list names none: what was said stays said.
    pad.others.level = 0;
    pad.others.tell_level();
    assert_eq!(levels(&pad), [2, 2]);
}

#[test]
fn the_level_is_read_at_once_and_then_every_minute() {
    let mut others = WithOthers::default();
    assert!(others.is_level_due(5_000));
    assert!(!others.is_level_due(5_080) && !others.is_level_due(64_999));
    assert!(others.is_level_due(65_000) && !others.is_level_due(65_080));
}

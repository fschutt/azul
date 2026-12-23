//! azul's rich text editor and a document that others write in, too.

use azul::{
    callbacks::{CallbackInfo, Update},
    dom::SelectionOwner,
    str::String as AzString,
    vec::RichPersonVec,
    widgets::{RichPerson, RichTextEditorState},
};

use crate::doc::{LiveDoc, PersonHere, Says, Taken};

/// What a look did, for the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Looked {
    pub update: Update,
    /// The document of the editor is another one: its pages and its file are old.
    pub changed: bool,
    /// The list of people or what the window says is another one: draw it again.
    pub people: bool,
}

fn person(p: &PersonHere) -> Option<RichPerson> {
    let (caret, anchor) = p.caret?;
    // (Nobody is this window's own keyboard, which has the number 0, or one of the engine's.)
    let owner = SelectionOwner { high: p.id.0 & 0x3FFF_FFFF_FFFF_FFFF | 0x4000_0000_0000_0000, low: p.id.1 };
    let made = RichPerson::create(owner, AzString::from(p.name.as_str()), caret.0 as usize, caret.1 as usize);
    Some(RichPerson { anchor_block: anchor.0 as usize, anchor_byte: anchor.1 as usize, ..made })
}

/// The colour somebody's caret has, for a list of the people.
#[must_use]
pub fn color(p: &PersonHere) -> azul::css::ColorU {
    let anywhere = PersonHere { caret: Some(((0, 0), (0, 0))), ..p.clone() };
    person(&anywhere).map_or(azul::css::ColorU { r: 128, g: 128, b: 128, a: 255 }, |p| p.color)
}

/// TRACE: what is different in the second of two documents, with the text around it.
fn trace(what: &str, a: &azul::widgets::RichTextDoc, b: &azul::widgets::RichTextDoc, caret: (usize, usize)) {
    if std::env::var_os("TOGETHER_TRACE").is_none() {
        return;
    }
    let flat = |d: &azul::widgets::RichTextDoc| -> Vec<char> {
        let all: Vec<String> =
            d.blocks.as_ref().iter().map(|b| b.runs.as_ref().iter().map(|r| r.text.as_str().to_string()).collect::<String>()).collect();
        all.join("\n").chars().collect()
    };
    let (a, b) = (flat(a), flat(b));
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let text = |c: &[char]| c.iter().collect::<String>();
    let (out, new) = (text(&a[head..a.len() - tail]), text(&b[head..b.len() - tail]));
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let line = a[..head].iter().filter(|c| **c == '\n').count();
    println!("TRACE {ms} {what} block {line} behind {:?} -{out:?} +{new:?} len {}>{} caret {caret:?}", text(&a[head.saturating_sub(12)..head]), a.len(), b.len());
}

fn everybody(people: &[PersonHere]) -> RichPersonVec {
    RichPersonVec::from_vec(people.iter().filter_map(person).collect())
}

impl LiveDoc {
    /// TRACE
    fn trace_behind(&self, state: &RichTextEditorState) {
        if let Some(base) = self.behind.borrow().as_ref() {
            trace("behind", base, &state.doc, (state.caret_block, state.caret_byte));
        }
    }

    /// The editor hands out `state` after a change of the person; the app has `ours`. Between a change of the others and the
    /// next build of the window the editor's own copy is behind: then both changes are in what comes back, and the
    /// window is to be built again.
    #[must_use]
    pub fn adopt(&self, ours: &RichTextEditorState, state: RichTextEditorState, info: &CallbackInfo) -> (RichTextEditorState, Update) {
        self.trace_behind(&state);
        let Some(both) = self.both(&state.doc, &ours.doc) else {
            trace("adopt", &ours.doc, &state.doc, (state.caret_block, state.caret_byte));
            return (state, Update::DoNothing);
        };
        trace("both", &ours.doc, &both, (state.caret_block, state.caret_byte));
        let mut state = state;
        let _ = state.take_in(*info, both, everybody(self.people()));
        state.revision = state.revision.max(ours.revision + 1);
        (state, Update::RefreshDom)
    }

    /// One look, from a timer of the app, about ten times a second: what the person wrote goes to the others,
    /// what they wrote comes into the editor, and the carets go both ways. `is_shown`: the document is the one the window
    /// shows (another one goes on, too, and has no caret).
    pub fn look(&mut self, editor: &mut RichTextEditorState, info: &mut CallbackInfo, is_shown: bool, now: u64) -> Looked {
        let said = self.says();
        // Letters the window has not handed out yet. They are in its own copy, too, with the next one.
        let before = (is_shown && !info.get_unsynced_text_edits().is_empty()).then(|| editor.doc.clone());
        let typed = is_shown && editor.sync(*info);
        if let (true, Some(before)) = (typed, &before) {
            self.typed_behind(before, &editor.doc);
        }
        let mut looked = Looked { update: Update::DoNothing, changed: typed, people: false };
        if said == Says::Over {
            // The text belongs to the person now: nothing is put into it or taken out.
            self.part();
            self.revision = editor.revision;
            self.no_caret();
            let _ = self.pump(now);
            looked.people = std::mem::take(&mut self.is_news);
            if looked.people && is_shown {
                editor.show_people(*info, everybody(&[]));
            }
            return looked;
        }
        // (It is open to them again: what they wrote since goes in with what the others did.)
        let again = self.meet(&editor.doc);
        // A page nobody looks at has no number of its own: its text says whether it was changed.
        let is_other = if is_shown { editor.revision != self.revision } else { self.is_not_shown(&editor.doc) };
        let is_mine = again.is_none() && (is_other || self.unsaid);
        if is_mine {
            self.not_open_yet(&editor.doc);
        }
        // What this person wrote goes in first, so that the others' document that comes back has it.
        let taken = if is_mine && self.is_open() { self.mine(&editor.doc, now) } else { Taken::Yes };
        let refused = taken == Taken::No;
        self.unsaid = taken == Taken::Later || again.is_some();
        // What could not be taken now stays in the editor, whatever the others write meanwhile.
        let base = (taken == Taken::Later).then(|| self.shown_doc()).flatten();
        if let (true, Some(before)) = (typed, &before) {
            trace("typed", before, &editor.doc, (editor.caret_block, editor.caret_byte));
        }
        if taken != Taken::Yes {
            trace(if refused { "REFUSED" } else { "LATER" }, &editor.doc, &editor.doc, (0, 0));
        }
        self.revision = editor.revision;
        if is_shown {
            let places = editor.get_places(*info);
            match places.as_ref().last() {
                Some(p) => {
                    let at = |byte: usize| (u32::try_from(p.block).unwrap_or(0), u32::try_from(byte).unwrap_or(0));
                    self.caret(at(p.end), at(p.start), is_mine);
                }
                None => self.no_caret(),
            }
        } else {
            self.no_caret();
        }
        let mut news = self.pump(now);
        if let (Some(again), None) = (again, &news.doc) {
            news.doc = Some(again);
        }
        if refused && news.doc.is_none() {
            // They may only read: the document is what the others have.
            news.doc = self.shown_doc();
        }
        if let (Some(base), Some(doc)) = (base, news.doc.as_mut()) {
            if let Some(both) = LiveDoc::merged(&base, &editor.doc, doc) {
                *doc = both;
            }
        }
        looked.people = news.people.is_some() || self.says() != said;
        let people = everybody(self.people());
        match news.doc {
            Some(doc) if is_shown => {
                let (before, revision) = (editor.doc.clone(), editor.revision);
                trace("take in", &before, &doc, (editor.caret_block, editor.caret_byte));
                let update = editor.take_in(*info, doc, people);
                if editor.revision != revision {
                    trace("shown", &before, &editor.doc, (editor.caret_block, editor.caret_byte));
                    self.fell_behind(&before);
                    looked.changed = true;
                }
                looked.update = update;
                self.revision = editor.revision;
            }
            Some(doc) => {
                // Nobody looks at it: there is no caret to keep.
                editor.doc = doc;
                editor.revision += 1;
                self.revision = editor.revision;
                looked.changed = true;
            }
            None if looked.people && is_shown => editor.show_people(*info, people),
            None => {}
        }
        looked
    }
}

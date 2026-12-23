//! One rich text that several people write, between the editor and the merge: the person's version goes in after each
//! change, what others did comes out as a document for the editor, and everybody's caret as a block and a byte.

use std::{
    cell::RefCell,
    sync::mpsc::{channel, Receiver, Sender},
};

use azlin_together::{
    invite::Invite,
    doc_sync::{merge3, Cursor, Kind, Owner, Refused, Replica, Spot, Standing},
    Report, Right,
};
use azul::widgets::RichTextDoc;

use crate::{
    live::Live,
    rich::{body, from_node, to_node, Shown, ATTRIBUTES},
};

/// The attributes Markdown can say. A file that was changed outside says nothing of the others: they stay.
static OF_MARKDOWN: [&str; 5] = ["bold", "italic", "strike", "code", "link"];

/// A block and a byte in its text.
pub type At = (u32, u32);

/// Somebody else who has the document open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonHere {
    /// Of the person and the session: the same for each device of the document, another one for each caret.
    pub id: (u64, u64),
    pub name: String,
    /// Came by a link: the name is what they typed.
    pub guest: bool,
    pub right: Right,
    pub typing: bool,
    /// Where the caret is and where the selection began; `None`: nowhere in the text.
    pub caret: Option<(At, At)>,
}

/// What the editor has to show after a look at the others.
#[derive(Clone, Debug, Default)]
pub struct News {
    /// The document is another one now.
    pub doc: Option<RichTextDoc>,
    /// The others, if somebody came, went, moved or began to type.
    pub people: Option<Vec<PersonHere>>,
}

/// What the window says of the document, in the order of what matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// Opening: nothing of it is here yet.
    Opening,
    /// The link was stopped, or the person was put out.
    Over,
    /// Changes cannot be sent now; they are kept on this device.
    Offline,
    /// The device cannot keep its own copy.
    NotKept,
    ReadOnly,
    /// It goes to the others.
    Live,
}

/// What became of a change of the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// It goes to the others.
    Yes,
    /// Not now: say it again.
    Later,
    /// They may only read.
    No,
}

/// A document that is open with others.
#[derive(Debug)]
pub struct LiveDoc {
    pub live: Live,
    /// The document as this program had it when it was opened to others.
    own: Option<RichTextDoc>,
    /// What the editor shows, as far as this knows.
    shown: Option<Shown>,
    people: Vec<PersonHere>,
    report: Option<Report>,
    /// The state of the editor that was heard last (`editor`).
    pub(crate) revision: u64,
    /// The editor has something of the person that could not be taken yet.
    pub(crate) unsaid: bool,
    /// The links that were made here, by what they allow.
    links: Vec<(Right, String)>,
    /// What the window's own copy of the editor holds: the document before others changed it, until the window is
    /// built again. A letter typed in that moment comes with that copy.
    pub(crate) behind: RefCell<Option<RichTextDoc>>,
    /// A link that is being made, and those that are made on the thread of the folder.
    wanted: Option<Right>,
    made: (Sender<(Right, String)>, Receiver<(Right, String)>),
}

impl LiveDoc {
    /// `own`: the document this program has, for one that lies on this device; `None` for a guest, who has none yet.
    #[must_use]
    pub fn new(live: Live, own: Option<RichTextDoc>) -> LiveDoc {
        LiveDoc { live, own, shown: None, people: Vec::new(), report: None, revision: 0, unsaid: false, links: Vec::new(), behind: RefCell::new(None), wanted: None, made: channel() }
    }

    fn write(replica: &mut Replica, now: u64, doc: &RichTextDoc, attributes: &[&str]) -> Result<(), Refused> {
        replica.edit(now, false, |e| {
            e.knows_attributes(attributes);
            e.become_node(Owner::Root, &to_node(doc))
        })
    }

    /// Somebody wants a link: [`LiveDoc::link`] has it in a moment.
    pub fn want_link(&mut self, right: Right) {
        self.wanted = Some(right);
        if self.links.iter().any(|(r, _)| *r == right) {
            return;
        }
        let tell = self.made.0.clone();
        self.live.together.change_rights(move |doc| {
            let link = doc.make_link(right, 0)?;
            let _ = tell.send((right, link.secret.to_string()));
            Ok(())
        });
    }

    /// The link that was wanted, once: when it is made and this device can be reached.
    pub fn link(&mut self) -> Option<String> {
        self.links.extend(self.made.1.try_iter());
        let wanted = self.wanted?;
        let secret = self.links.iter().find(|(right, _)| *right == wanted)?.1.clone();
        let place = self.live.place()?.clone();
        self.wanted = None;
        Some(Invite { places: vec![place], secret }.text())
    }

    /// Ends every link that allows `right`: whoever came by one is put out.
    pub fn stop_links(&mut self, right: Right) {
        self.links.retain(|(r, _)| *r != right);
        self.live.together.change_rights(move |doc| {
            for link in doc.links().into_iter().filter(|l| l.right == right) {
                doc.stop_link(&link.id)?;
            }
            Ok(())
        });
    }

    /// The person changed the document: this is it now.
    pub fn mine(&mut self, doc: &RichTextDoc, now: u64) -> Taken {
        if !self.may_write() {
            return Taken::No;
        }
        let Some(replica) = self.live.together.replica().filter(|_| self.shown.is_some()) else { return Taken::Later };
        match Self::write(replica, now, doc, &ATTRIBUTES) {
            Ok(()) => {
                self.shown = Some(from_node(&replica.read()));
                Taken::Yes
            }
            // (What this device had before is not all read yet, or the rights are not.)
            Err(Refused::Stopped | Refused::NotAllowed) => Taken::Later,
            Err(_) => Taken::No,
        }
    }

    /// `mine` and `theirs`, both made from `base`, as one document.
    pub(crate) fn merged(base: &RichTextDoc, mine: &RichTextDoc, theirs: &RichTextDoc) -> Option<RichTextDoc> {
        let both = merge3(&to_node(base), &to_node(mine), &to_node(theirs)).ok()?;
        Some(from_node(&both.node).doc)
    }

    /// The person's caret, and where their selection began. `typing`: they are writing.
    pub fn caret(&mut self, caret: At, anchor: At, typing: bool) {
        let Some(shown) = &self.shown else { return };
        let (caret, anchor) = (shown.place(caret.0, caret.1), shown.place(anchor.0, anchor.1));
        let Some(replica) = self.live.together.document() else { return };
        let spot = replica.spot(&body(), caret, anchor);
        if typing || self.live.together.spot() != Some(&spot) {
            self.live.together.set_spot(spot, typing);
        }
    }

    /// The person's caret is in no text of this document (another window, another document).
    pub fn no_caret(&mut self) {
        self.live.together.set_spot(Spot::Nowhere, false);
    }

    /// Whether the person may change the text here.
    #[must_use]
    pub fn may_write(&self) -> bool {
        match self.report.as_ref().and_then(|r| r.right) {
            Some(right) => right >= Right::Edit,
            // Not known yet, and nobody said no: what is written waits on this device.
            None => !matches!(self.says(), Says::Over),
        }
    }

    /// What the window says of it.
    #[must_use]
    pub fn says(&self) -> Says {
        let Some(report) = &self.report else { return Says::Opening };
        if self.live.together.is_over() {
            return Says::Over;
        }
        if self.shown.is_none() {
            return Says::Opening;
        }
        match &report.standing {
            Standing::NotSaved(_) => Says::NotKept,
            Standing::Offline(_) => Says::Offline,
            _ if report.right.is_some_and(|r| r < Right::Edit) => Says::ReadOnly,
            // Somebody wrote it with a newer version of the program.
            Standing::NeedsNewerApp(_) => Says::ReadOnly,
            _ => Says::Live,
        }
    }

    /// The window is built from the editor's state as the app has it now.
    pub fn built(&self) {
        self.behind.replace(None);
    }

    /// Others changed the document, which was `before`.
    pub(crate) fn fell_behind(&self, before: &RichTextDoc) {
        self.behind.borrow_mut().get_or_insert_with(|| before.clone());
    }

    /// What the person typed made `after` of the document `before`; the window's copy gets the same letters by itself.
    pub(crate) fn typed_behind(&self, before: &RichTextDoc, after: &RichTextDoc) {
        let base = self.behind.borrow().as_ref().and_then(|base| Self::merged(before, after, base));
        if base.is_some() {
            self.behind.replace(base);
        }
    }

    /// The window's copy was changed by the person and is `mine` now; the document here is `ours`. When the window's
    /// copy was behind: both changes as one document.
    pub(crate) fn both(&self, mine: &RichTextDoc, ours: &RichTextDoc) -> Option<RichTextDoc> {
        let base = self.behind.replace(None)?;
        let both = Self::merged(&base, mine, ours)?;
        self.behind.replace(Some(mine.clone()));
        Some(both)
    }

    /// Whether the document is here.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    /// The document as the others have it, as far as it is here.
    #[must_use]
    pub fn shown_doc(&self) -> Option<RichTextDoc> {
        self.shown.as_ref().map(|s| s.doc.clone())
    }

    /// Where this person said to be, as a block and a byte, and where their selection began.
    #[must_use]
    pub fn place(&self) -> Option<(At, At)> {
        let replica = self.live.together.document()?;
        let shown = self.shown.as_ref()?;
        match replica.find(self.live.together.spot()?) {
            Cursor::Text { caret, anchor, .. } => Some((shown.at(caret), shown.at(anchor))),
            _ => None,
        }
    }

    /// The others, as they were told last.
    #[must_use]
    pub fn people(&self) -> &[PersonHere] {
        &self.people
    }

    /// The first time the document can be read: what this program has goes in, if the others have not got it.
    fn begin(&mut self, now: u64) -> Option<RichTextDoc> {
        let whole = self.live.together.is_read();
        let replica = self.live.together.replica()?;
        let shared = from_node(&replica.read());
        let is_empty = replica.line() == 0 && shared.doc.is_blank();
        if is_empty && !whole {
            return None;
        }
        if let Some(own) = self.own.take() {
            let taken = if is_empty {
                own.is_blank() || Self::write(replica, now, &own, &ATTRIBUTES).is_ok()
            } else if own.to_markdown() != shared.doc.to_markdown() && !own.is_blank() {
                // The file was changed while the document was open to nobody. (Before the others' newer lines are
                // read: the difference is to what this device had last.)
                Self::write(replica, now, &own, &OF_MARKDOWN).is_ok()
            } else {
                true
            };
            if !taken {
                // It is asked again: the right is not known yet.
                self.own = Some(own);
                return None;
            }
        }
        let shown = from_node(&replica.read());
        let doc = shown.doc.clone();
        self.shown = Some(shown);
        Some(doc)
    }

    /// Sends and hears, and says what the editor has to show.
    pub fn pump(&mut self, now: u64) -> News {
        let mut news = News::default();
        if self.shown.is_none() {
            news.doc = self.begin(now);
        }
        let report = self.live.pump(now);
        let changed = report.changed;
        self.report = Some(report);
        if self.shown.is_none() {
            news.doc = self.begin(now);
        }
        if !changed || self.shown.is_none() {
            return news;
        }
        if let Some(replica) = self.live.together.document() {
            let now_shown = from_node(&replica.read());
            if self.shown.as_ref().is_some_and(|s| s.doc != now_shown.doc) {
                news.doc = Some(now_shown.doc.clone());
            }
            self.shown = Some(now_shown);
        }
        let people = self.people_now();
        if people != self.people || news.doc.is_some() {
            news.people = Some(people.clone());
            self.people = people;
        }
        news
    }

    fn people_now(&self) -> Vec<PersonHere> {
        let Some(shown) = &self.shown else { return Vec::new() };
        let mut out: Vec<PersonHere> = self
            .live
            .together
            .others()
            .into_iter()
            .map(|o| {
                let caret = match &o.cursor {
                    Cursor::Text { place, caret, anchor } if place.kind == Kind::Text && *place == body() => {
                        Some((shown.at(*caret), shown.at(*anchor)))
                    }
                    _ => None,
                };
                let (first, _) = o.person.0.split_first_chunk::<8>().map_or(([0; 8], &[][..]), |(a, b)| (*a, b));
                PersonHere {
                    id: (u64::from_le_bytes(first), o.session),
                    name: o.name,
                    guest: o.guest,
                    right: o.right,
                    typing: o.typing,
                    caret,
                }
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        out
    }
}

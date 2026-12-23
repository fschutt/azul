//! One rich text that several people write, between the editor and the merge: the person's version goes in after each
//! change, what others did comes out as a document for the editor, and everybody's caret as a block and a byte.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
};

use azlin_together::{
    invite::Invite,
    doc_sync::{merge3, Cursor, Kind, Owner, Refused, Replica, Spot, Standing},
    Report, Right,
};
use azul::widgets::RichTextDoc;

use crate::{
    kept::{FileIs, Kept, OnDisk},
    live::Live,
    rich::{body, from_node, to_node, Shown, ATTRIBUTES},
};

/// How often a link that is to end is asked for again (ms).
const STOP_AGAIN_MS: u64 = 10_000;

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

/// What an earlier link to the same document left on this device.
#[derive(Debug)]
pub(crate) enum Left {
    /// The text the others had, and this person's. The folder goes once it is in the document.
    Text { others: RichTextDoc, mine: RichTextDoc, folder: PathBuf },
    /// The others have all of it.
    Nothing { folder: PathBuf },
    /// It cannot be read.
    Unreadable { folder: PathBuf },
}

/// What the person has to be told.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The link they wanted was not made.
    NoLink,
    /// What they wrote by an earlier link is not in the document, and lies there.
    LeftBehind(PathBuf),
}

/// What became of a link that was wanted.
#[derive(Debug)]
enum Made {
    Link(String),
    Failed,
}

/// A document that is open with others.
#[derive(Debug)]
pub struct LiveDoc {
    pub live: Live,
    /// The document as this program had it when it was opened to others.
    own: Option<RichTextDoc>,
    /// What earlier links to the same document left here.
    left: Vec<Left>,
    /// The folders whose text is in the document. They go when that is on the disk, and are asked for again until they do.
    empty: Vec<PathBuf>,
    empty_at: u64,
    troubles: Vec<Trouble>,
    kept: RefCell<Kept>,
    /// The text of the program's file is in the document: it is noted once the steps are kept.
    noted: Option<RichTextDoc>,
    /// The document is not open to this person any more: the text the others had then. What stands in the editor is this person's.
    apart: Option<RichTextDoc>,
    is_apart: bool,
    /// The window does not say so yet.
    pub(crate) is_news: bool,
    /// When the links that are to end were asked for last (ms), and those that ended.
    stops_at: u64,
    stopped: (Sender<Right>, Receiver<Right>),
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
    made: (Sender<(Right, Made)>, Receiver<(Right, Made)>),
}

impl LiveDoc {
    /// `own`: the document this program has; `None` for a guest who has none yet. `folder`: of this device, for this document. `left`: what
    /// an earlier link left there.
    ///
    /// # Errors
    ///
    /// The folder cannot be made or read.
    pub(crate) fn new(live: Live, own: Option<RichTextDoc>, folder: &Path, left: Vec<Left>) -> std::io::Result<LiveDoc> {
        let kept = RefCell::new(Kept::open(folder)?);
        Ok(LiveDoc { live, own, left, empty: Vec::new(), empty_at: 0, troubles: Vec::new(), kept, noted: None, apart: None, is_apart: false, is_news: false, stops_at: 0, stopped: channel(), shown: None, people: Vec::new(), report: None, revision: 0, unsaid: false, links: Vec::new(), behind: RefCell::new(None), wanted: None, made: channel() })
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
            let made = doc.make_link(right, 0);
            let word = made.as_ref().map_or(Made::Failed, |link| Made::Link(link.secret.to_string()));
            // drop: the document was closed, and nobody waits for the link any more
            let _ = tell.send((right, word));
            made.map(|_| ())
        });
    }

    /// The link that was wanted, once: when it is made and this device can be reached.
    pub fn link(&mut self) -> Option<String> {
        for (right, made) in self.made.1.try_iter() {
            match made {
                Made::Link(secret) => self.links.push((right, secret)),
                Made::Failed => {
                    self.wanted = self.wanted.filter(|wanted| *wanted != right);
                    self.troubles.push(Trouble::NoLink);
                }
            }
        }
        let wanted = self.wanted?;
        let secret = self.links.iter().find(|(right, _)| *right == wanted)?.1.clone();
        let place = self.live.place()?.clone();
        self.wanted = None;
        Some(Invite { places: vec![place], secret }.text())
    }

    /// What the person has to be told, once.
    pub fn take_troubles(&mut self) -> Vec<Trouble> {
        std::mem::take(&mut self.troubles)
    }

    /// Ends every link that allows `right`: whoever came by one is put out.
    pub fn stop_links(&mut self, right: Right) {
        self.links.retain(|(r, _)| *r != right);
        let mut stops = self.kept.borrow().stops.clone();
        if !stops.contains(&right) {
            stops.push(right);
            self.kept.borrow_mut().set_stops(stops);
        }
        self.stops_at = 0;
    }

    /// The links that are to end: asked for until it is done, also when the program was closed in between.
    fn end_links(&mut self, now: u64) {
        let done: Vec<Right> = self.stopped.1.try_iter().collect();
        if !done.is_empty() {
            let left = self.kept.borrow().stops.iter().copied().filter(|r| !done.contains(r)).collect();
            self.kept.borrow_mut().set_stops(left);
        } else if self.kept.borrow().stops_are == OnDisk::No && now.saturating_sub(self.stops_at) >= STOP_AGAIN_MS {
            let stops = self.kept.borrow().stops.clone();
            self.kept.borrow_mut().set_stops(stops);
        }
        let stops = self.kept.borrow().stops.clone();
        if stops.is_empty() || now.saturating_sub(self.stops_at) < STOP_AGAIN_MS {
            return;
        }
        self.stops_at = now;
        for right in stops {
            let tell = self.stopped.0.clone();
            self.live.together.change_rights(move |doc| {
                for link in doc.links().into_iter().filter(|l| l.right == right) {
                    doc.stop_link(&link.id)?;
                }
                // drop: the document was closed, and they are asked for again when it opens
                let _ = tell.send(right);
                Ok(())
            });
        }
    }

    /// The program is about to write its file with this text ([`Kept`]).
    pub fn saving(&self, markdown: &str) {
        self.kept.borrow_mut().saving(markdown);
    }

    /// The program found `file` in the place of its own file. The document with what was changed there; `None`: nothing was.
    #[must_use]
    pub fn with_file(&self, file: &RichTextDoc) -> Option<RichTextDoc> {
        let shown = &self.shown.as_ref()?.doc;
        match self.kept.borrow().file_is(file) {
            FileIs::Ours => None,
            FileIs::ChangedFrom(base) => Self::merged(&base, file, shown),
            FileIs::Unknown => Some(file.clone()),
        }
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
            _ if self.kept.borrow().stops_are == OnDisk::No => Says::NotKept,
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
        // (What cannot be put together leaves the document as it is here: the others' words are in it.)
        let both = Self::merged(&base, mine, ours).unwrap_or_else(|| ours.clone());
        self.behind.replace(Some(mine.clone()));
        Some(both)
    }

    /// The document is not open to this person any more.
    pub(crate) fn part(&mut self) {
        if !std::mem::replace(&mut self.is_apart, true) {
            self.apart = self.shown_doc();
            self.people.clear();
            self.is_news = true;
        }
    }

    /// It is open to them again: the text of the others with what this person wrote since, in `mine`.
    pub(crate) fn meet(&mut self, mine: &RichTextDoc) -> Option<RichTextDoc> {
        self.is_apart = false;
        let base = self.apart.take()?;
        let theirs = self.shown_doc()?;
        Some(Self::merged(&base, mine, &theirs).unwrap_or(theirs))
    }

    /// Whether `doc` is another text than the one the editor was given.
    pub(crate) fn is_not_shown(&self, doc: &RichTextDoc) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.doc != *doc)
    }

    /// The person went on writing before the document was open: this is what goes in.
    pub(crate) fn not_open_yet(&mut self, doc: &RichTextDoc) {
        if self.shown.is_none() && self.own.is_some() {
            self.own = Some(doc.clone());
        }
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
        let may_write = self.may_write();
        let replica = self.live.together.replica()?;
        let shared = from_node(&replica.read());
        let is_empty = replica.line() == 0 && shared.doc.is_blank();
        if is_empty && !whole {
            return None;
        }
        let mut is_there = Vec::new();
        if may_write {
            if !self.left.is_empty() && !whole {
                return None;
            }
            let mut doc = shared.doc.clone();
            let mut beside = None;
            if let Some(own) = &self.own {
                match self.kept.borrow().file_is(own) {
                    _ if is_empty => doc = own.clone(),
                    FileIs::Ours => {}
                    // The file was changed while the document was open to nobody.
                    FileIs::ChangedFrom(base) => match Self::merged(&base, own, &doc) {
                        Some(both) => doc = both,
                        // (Too much for one merge: then as with a file that nobody knows.)
                        None if whole => beside = Some(to_node(own)),
                        None => return None,
                    },
                    FileIs::Unknown if own.is_blank() || own.to_markdown() == doc.to_markdown() => {}
                    // Nobody knows what was removed in it: so nothing is, and what only one of them has is there.
                    FileIs::Unknown if whole => beside = Some(to_node(own)),
                    FileIs::Unknown => return None,
                }
            }
            let mut is_in = Vec::new();
            for left in &self.left {
                let both = match left {
                    Left::Text { others, mine, .. } => Self::merged(others, mine, &doc),
                    Left::Nothing { .. } | Left::Unreadable { .. } => None,
                };
                is_in.push(both.is_some());
                doc = both.unwrap_or(doc);
            }
            let is_other = doc != shared.doc;
            let wrote = !is_other || Self::write(replica, now, &doc, &ATTRIBUTES).is_ok();
            let added = beside.is_none_or(|file| replica.merge_outside(now, None, &file).is_ok());
            if !wrote || !added {
                // It is asked again: the right is not known yet.
                return None;
            }
            is_there = is_in;
        }
        // (Who may only read now: what they wrote stays where it is.)
        let is_there = is_there.into_iter().chain(std::iter::repeat(false));
        for (left, is_there) in std::mem::take(&mut self.left).into_iter().zip(is_there) {
            match left {
                Left::Nothing { folder } => self.empty.push(folder),
                Left::Text { folder, .. } if is_there => self.empty.push(folder),
                Left::Text { mine, folder, .. } => {
                    // As a text that people can open, beside the steps.
                    let text = folder.join("text.md");
                    let is_written = std::fs::write(&text, mine.to_markdown().as_str()).is_ok();
                    self.troubles.push(Trouble::LeftBehind(if is_written { text } else { folder }));
                }
                Left::Unreadable { folder } => self.troubles.push(Trouble::LeftBehind(folder)),
            }
        }
        self.noted = self.own.take();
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
        self.end_links(now);
        let report = self.live.pump(now);
        let changed = report.changed;
        if self.shown.is_some() && !matches!(report.standing, Standing::NotSaved(_)) {
            // The steps are on the disk with what the file had, and what earlier links left.
            if let Some(own) = self.noted.take() {
                self.saving(own.to_markdown().as_str());
            }
            if !self.empty.is_empty() && now.saturating_sub(self.empty_at) >= STOP_AGAIN_MS {
                self.empty_at = now;
                self.empty.retain(|old| std::fs::remove_dir_all(old).is_err() && old.exists());
            }
        }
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

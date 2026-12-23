//! One rich text that several people write, between the editor and the merge: the person's version goes in after each
//! change, what others did comes out as a document for the editor, and everybody's caret as a block and a byte.

use std::{
    cell::RefCell,
    io::Write as _,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
};

use azlin_together::{
    invite::Invite,
    doc_sync::{merge3, Cursor, Kind, Owner, Refused, Replica, Spot, Standing, Unsent},
    Report, Right,
};
use azul::{
    vec::{RichBlockVec, RichRunVec},
    widgets::{RichBlock, RichRun, RichTextDoc},
};

use crate::{
    kept::{FileIs, Kept, OnDisk, TextMark},
    live::Live,
    rich::{body, from_node, has_too_long, to_node, Shown, ATTRIBUTES},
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

/// The text of the program before the document is open.
#[derive(Debug)]
pub(crate) struct Own {
    doc: RichTextDoc,
    /// As it was when the opening began: the person may go on writing.
    first: RichTextDoc,
    /// What the file says it was written from.
    mark: Option<TextMark>,
}

impl Own {
    pub(crate) fn new(doc: RichTextDoc, mark: Option<TextMark>) -> Own {
        Own { first: doc.clone(), doc, mark }
    }

    fn is(&self, kept: &Kept) -> FileIs {
        match (kept.file_is(&self.doc, self.mark), kept.file_is(&self.first, self.mark)) {
            (FileIs::Unknown, FileIs::Ours | FileIs::FromSteps) => FileIs::ChangedFrom(self.first.clone()),
            (is, _) => is,
        }
    }
}

/// What an earlier link to the same document left on this device.
#[derive(Debug)]
pub(crate) enum Left {
    /// Steps that this device never saw in the log. The folder goes once their text is in the document.
    Steps { copy: Box<Replica>, folder: PathBuf },
    /// The others have all of it.
    Nothing { folder: PathBuf },
    /// It cannot be read.
    Unreadable { folder: PathBuf },
}

/// What becomes of what was left.
#[derive(Debug)]
enum Fate {
    /// The document has all of it: the folder goes.
    IsIn,
    /// This is not in the document: it is written beside, where people can open it.
    Beside(RichTextDoc),
    /// Nobody can say what it is.
    Unknown,
}

/// What the person has to be told.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The link they wanted was not made.
    NoLink,
    /// What they wrote is not in the document, and lies there.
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
    own: Option<Own>,
    /// What earlier links to the same document left here.
    left: Vec<Left>,
    /// The folders whose text is in the document. They go when that is on the disk, and are asked for again until they do.
    empty: Vec<PathBuf>,
    empty_at: u64,
    troubles: Vec<Trouble>,
    kept: Kept,
    /// The folder of this device for this document: what cannot go into the document is written there.
    folder: PathBuf,
    /// Something in it is too long for the others, and the person was told.
    is_cut: bool,
    /// The text of the program's file is in the document: it is noted once the steps are kept.
    noted: Option<RichTextDoc>,
    /// Whether the last text that the steps had could be noted.
    texts_are: OnDisk,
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
    /// earlier links left there.
    ///
    /// # Errors
    ///
    /// The folder cannot be made or read.
    pub(crate) fn new(live: Live, own: Option<Own>, folder: &Path, left: Vec<Left>) -> std::io::Result<LiveDoc> {
        let mut kept = Kept::open(&folder.join("file"))?;
        if live.together.is_put_aside() {
            // What was only in the damaged copy may be in the program's file, and nobody else has it.
            kept.forget_texts()?;
        }
        Ok(LiveDoc { live, own, left, empty: Vec::new(), empty_at: 0, troubles: Vec::new(), kept, folder: folder.to_path_buf(), is_cut: false, noted: None, texts_are: OnDisk::Yes, apart: None, is_apart: false, is_news: false, stops_at: 0, stopped: channel(), shown: None, people: Vec::new(), report: None, revision: 0, unsaid: false, links: Vec::new(), behind: RefCell::new(None), wanted: None, made: channel() })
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
        let mut stops = self.kept.stops.clone();
        if !stops.contains(&right) {
            stops.push(right);
            self.kept.set_stops(stops);
        }
        self.stops_at = 0;
    }

    /// The links that are to end: asked for until it is done, also when the program was closed in between.
    fn end_links(&mut self, now: u64) {
        let done: Vec<Right> = self.stopped.1.try_iter().collect();
        if !done.is_empty() {
            let left = self.kept.stops.iter().copied().filter(|r| !done.contains(r)).collect();
            self.kept.set_stops(left);
        } else if self.kept.stops_are == OnDisk::No && now.saturating_sub(self.stops_at) >= STOP_AGAIN_MS {
            let stops = self.kept.stops.clone();
            self.kept.set_stops(stops);
        }
        let stops = self.kept.stops.clone();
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

    /// The program is about to write `doc` into its file: what the person wrote goes into the steps first, and their text is noted ([`Kept`]).
    /// The mark is for the file; `None`: no text was noted, and the file goes on saying what it said.
    #[must_use]
    pub fn saving(&mut self, doc: &RichTextDoc, now: u64) -> Option<TextMark> {
        if !self.is_apart && self.is_not_shown(doc) {
            // (What the file had and the steps had not would go in a second time, if the program were killed before the next look.)
            self.unsaid |= self.mine(doc, now) == Taken::Later;
        }
        self.note_shown(now);
        self.kept.mark()
    }

    /// The text that the steps have is noted.
    pub(crate) fn note_shown(&mut self, now: u64) {
        let text = if self.is_apart { self.apart.clone() } else { self.shown_doc() };
        if let Some(text) = text {
            self.note(&text, now);
        }
    }

    /// The steps have `text`. It is noted once they are on the disk: else a text would count as theirs that no step has after the power went.
    fn note(&mut self, text: &RichTextDoc, now: u64) {
        let is_noted = match self.live.together.keep() {
            Ok(()) => self.kept.note(text.to_markdown().as_str(), now),
            // (The window says so itself: `Standing::NotSaved`.)
            Err(_) => OnDisk::Yes,
        };
        self.texts_are = is_noted;
    }

    /// The program found `file` in the place of its own file, which had the text `mine`. The document with what was changed there; `None`:
    /// nothing was.
    #[must_use]
    pub fn with_file(&self, file: &RichTextDoc, mark: Option<TextMark>, mine: Option<&RichTextDoc>) -> Option<RichTextDoc> {
        // (What the window shows may have letters that are in no step yet.)
        let here = mine.or(self.shown.as_ref().map(|shown| &shown.doc))?;
        match self.kept.file_is(file, mark) {
            FileIs::Ours | FileIs::FromSteps => None,
            // (Nobody knows what was made from what: then nothing is removed, and what only one of them has is there.)
            FileIs::ChangedFrom(base) => Self::merged(&base, file, here).or_else(|| Self::added(here, file)),
            FileIs::Unknown => Self::added(here, file),
        }
    }

    /// `doc` with what only `file` has.
    fn added(doc: &RichTextDoc, file: &RichTextDoc) -> Option<RichTextDoc> {
        let mut both = Replica::new(azlin_together::doc_sync::Person::default(), 1);
        Self::write(&mut both, 1, doc, &ATTRIBUTES).ok()?;
        both.merge_outside(2, None, &to_node(file)).ok()?;
        Some(from_node(&both.read()).doc)
    }

    /// This text is not in the document: it is written beside it, once, and the person is told where.
    fn put_beside(&mut self, text: &RichTextDoc) -> OnDisk {
        let markdown = text.to_markdown();
        let name = azul_storage::sigv4::sha256_hex(markdown.as_str().as_bytes());
        let at = self.folder.join(format!("text-{}.md", name.get(..12).unwrap_or_default()));
        if at.exists() {
            return OnDisk::Yes;
        }
        let write = || {
            let new = at.with_extension("new");
            let mut file = std::fs::File::create(&new)?;
            file.write_all(markdown.as_str().as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&new, &at)
        };
        match write() {
            Ok(()) => {
                self.troubles.push(Trouble::LeftBehind(at));
                OnDisk::Yes
            }
            Err(_) => OnDisk::No,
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
                if !self.is_cut && has_too_long(doc) {
                    // An address that no step can hold: the others do not have it, and this window loses it with their next change.
                    self.is_cut = self.put_beside(doc) == OnDisk::Yes;
                }
                Taken::Yes
            }
            // (What this device had before is not all read yet, or the rights are not.)
            Err(Refused::Stopped | Refused::NotAllowed) => Taken::Later,
            // More than a document can hold: what the person has is kept beside, and the window shows what the others have.
            Err(Refused::TooBig | Refused::NotThere) => match self.put_beside(doc) {
                OnDisk::Yes => Taken::No,
                OnDisk::No => Taken::Later,
            },
        }
    }

    /// `mine` and `theirs`, both made from `base`, as one document.
    pub(crate) fn merged(base: &RichTextDoc, mine: &RichTextDoc, theirs: &RichTextDoc) -> Option<RichTextDoc> {
        let both = merge3(&to_node(base), &to_node(mine), &to_node(theirs)).ok()?;
        Some(with_texts(from_node(&both.node).doc, both.kept.iter().map(|kept| kept.text.as_str())))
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
            _ if self.kept.stops_are == OnDisk::No || self.texts_are == OnDisk::No => Says::NotKept,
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

    /// The document is not open to this person any more. What they write from now on is made from the text the others had.
    pub(crate) fn part(&mut self, now: u64) {
        if !std::mem::replace(&mut self.is_apart, true) {
            self.apart = self.shown_doc();
            self.note_shown(now);
            self.people.clear();
            self.is_news = true;
        }
    }

    /// It is open to them again: the text of the others as it is now with what this person wrote since, in `mine`.
    pub(crate) fn meet(&mut self, mine: &RichTextDoc) -> Option<RichTextDoc> {
        let theirs = self.shown_doc()?;
        if let Some(both) = self.apart.as_ref().and_then(|base| Self::merged(base, mine, &theirs)) {
            (self.is_apart, self.apart) = (false, None);
            return Some(both);
        }
        if self.apart.as_ref() != Some(mine) && self.put_beside(mine) == OnDisk::No {
            // It stays in the window until it has a place.
            return None;
        }
        (self.is_apart, self.apart) = (false, None);
        Some(theirs)
    }

    /// Whether this person writes on for themselves: the document was not open to them any more.
    pub(crate) fn is_apart(&self) -> bool {
        self.is_apart
    }

    /// `mine`, which the document could not take yet, in the document `theirs`: others wrote in it since it was `base`. What cannot be put
    /// together is kept beside.
    pub(crate) fn both_or_beside(&mut self, base: &RichTextDoc, mine: &RichTextDoc, theirs: RichTextDoc) -> RichTextDoc {
        Self::merged(base, mine, &theirs).unwrap_or_else(|| {
            self.texts_are = self.put_beside(mine);
            theirs
        })
    }

    /// Whether `doc` is another text than the one the editor was given.
    pub(crate) fn is_not_shown(&self, doc: &RichTextDoc) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.doc != *doc)
    }

    /// The person went on writing before the document was open: this is what goes in.
    pub(crate) fn not_open_yet(&mut self, doc: &RichTextDoc) {
        if let Some(own) = self.own.as_mut().filter(|_| self.shown.is_none()) {
            own.doc = doc.clone();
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
        // (What the log has of the steps that were left is known when it is read to its end.)
        if (is_empty || !self.left.is_empty()) && !whole {
            return None;
        }
        let mut doc = shared.doc.clone();
        // What of this program's text does not go in.
        let mut alone = None;
        if let Some(own) = &self.own {
            let is = own.is(&self.kept);
            let own = &own.doc;
            match is {
                _ if is_empty && may_write => doc = own.clone(),
                FileIs::Ours => {}
                _ if own.is_blank() || own.to_markdown() == doc.to_markdown() => {}
                // Another device of this person wrote it. If its steps never came to the others, this is the only place they are in.
                FileIs::FromSteps if !whole => return None,
                FileIs::FromSteps => alone = Self::added(&doc, own).filter(|both| *both != doc).map(|_| own.clone()),
                // They may only read: what they wrote here is theirs, and this window is about to show another text.
                FileIs::ChangedFrom(_) | FileIs::Unknown if !may_write => alone = Some(own.clone()),
                // The file was changed while the document was open to nobody.
                FileIs::ChangedFrom(base) => match Self::merged(&base, own, &doc) {
                    Some(both) => doc = both,
                    None => alone = Some(own.clone()),
                },
                // Nobody knows what was removed in it: so nothing is, and what only one of them has is there.
                FileIs::Unknown if whole => match Self::added(&doc, own) {
                    Some(both) => doc = both,
                    None => alone = Some(own.clone()),
                },
                FileIs::Unknown => return None,
            }
        }
        let mut fates = Vec::new();
        for left in &self.left {
            fates.push(match left {
                Left::Nothing { .. } => Fate::IsIn,
                Left::Unreadable { .. } => Fate::Unknown,
                Left::Steps { copy, .. } => match copy.unsent(replica) {
                    Unsent::Nothing => Fate::IsIn,
                    Unsent::Unfit => Fate::Beside(from_node(&copy.read()).doc),
                    Unsent::Some { others, mine } => {
                        let (others, mine) = (from_node(&others).doc, from_node(&mine).doc);
                        match Self::merged(&others, &mine, &doc).filter(|_| may_write) {
                            Some(both) => {
                                doc = both;
                                Fate::IsIn
                            }
                            None => Fate::Beside(mine),
                        }
                    }
                },
            });
        }
        if may_write && doc != shared.doc {
            match Self::write(replica, now, &doc, &ATTRIBUTES) {
                Ok(()) => {}
                // It is asked again: the right is not known yet.
                Err(Refused::Stopped | Refused::NotAllowed) => return None,
                // More than a document can hold: each text stays where it is, and the person hears of it.
                Err(Refused::TooBig | Refused::NotThere) => {
                    alone = self.own.as_ref().map(|own| own.doc.clone());
                    for (left, fate) in self.left.iter().zip(&mut fates) {
                        if matches!(left, Left::Steps { .. }) {
                            *fate = Fate::Unknown;
                        }
                    }
                }
            }
        }
        let shown = from_node(&replica.read());
        // Nothing of theirs is replaced before it has another place.
        if alone.as_ref().is_some_and(|own| self.put_beside(own) == OnDisk::No) {
            return None;
        }
        for (left, fate) in std::mem::take(&mut self.left).into_iter().zip(fates) {
            let (Left::Nothing { folder } | Left::Steps { folder, .. } | Left::Unreadable { folder }) = left;
            match fate {
                Fate::IsIn => self.empty.push(folder),
                // (The steps stay, too: with another right they go in.)
                Fate::Beside(text) if self.put_beside(&text) == OnDisk::Yes => {}
                Fate::Beside(_) | Fate::Unknown => {
                    // It is said once, and not each time the document opens.
                    let told = folder.join("told");
                    if !told.exists() {
                        self.troubles.push(Trouble::LeftBehind(folder));
                        // drop: then it is said again the next time
                        let _ = std::fs::write(told, b"");
                    }
                }
            }
        }
        // (Only what went in: a text beside the document is in no step.)
        self.noted = self.own.take().map(|own| own.doc).filter(|_| may_write && alone.is_none());
        let doc = shown.doc.clone();
        self.shown = Some(shown);
        Some(doc)
    }

    /// Texts of this device's steps whose place somebody else removed: they stand at the end of the document then, where they are seen.
    fn show_texts(&mut self, now: u64) -> bool {
        if !self.may_write() || self.shown.is_none() {
            return false;
        }
        let Some(replica) = self.live.together.replica() else { return false };
        let kept: Vec<_> = replica.kept().into_iter().filter(|kept| kept.id.actor == replica.me()).collect();
        if kept.is_empty() {
            return false;
        }
        let doc = with_texts(from_node(&replica.read()).doc, kept.iter().map(|kept| kept.text.as_str()));
        let moved = replica.edit(now, false, |e| {
            e.knows_attributes(&ATTRIBUTES);
            e.become_node(Owner::Root, &to_node(&doc))?;
            kept.iter().try_for_each(|kept| e.drop_kept(kept.id))
        });
        moved.is_ok()
    }

    /// Sends and hears, and says what the editor has to show.
    pub fn pump(&mut self, now: u64) -> News {
        let mut news = News::default();
        if self.shown.is_none() {
            news.doc = self.begin(now);
        }
        self.end_links(now);
        let report = self.live.pump(now);
        let changed = self.show_texts(now) || report.changed;
        if self.shown.is_some() && !matches!(report.standing, Standing::NotSaved(_)) {
            // The steps are on the disk with what the file had, and what earlier links left.
            if let Some(own) = self.noted.take() {
                self.note(&own, now);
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

/// `doc` and these texts as paragraphs behind it.
fn with_texts<'a>(mut doc: RichTextDoc, texts: impl Iterator<Item = &'a str>) -> RichTextDoc {
    let lines = texts.flat_map(str::lines).filter(|line| !line.trim().is_empty());
    let more: Vec<RichBlock> = lines.map(|line| RichBlock { runs: RichRunVec::from_vec(vec![RichRun::plain(line)]), ..RichBlock::default() }).collect();
    if !more.is_empty() {
        doc.blocks = RichBlockVec::from_vec([doc.blocks.as_ref(), &more].concat());
    }
    doc
}

#[cfg(test)]
#[path = "doc_test.rs"]
mod doc_test;

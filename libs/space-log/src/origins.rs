//! Who wrote a version of a file.
//!
//! A pointer says "device X made me" and has no signature. Here it is asked which entry brought the version. That entry is signed, and only
//! when the device that signed it is device X, and the version is in the entry's own list, is it known who wrote it.
//!
//! Example: somebody has stolen the key of Bob's old laptop, which was taken out of the team, and puts a file into the space together with
//! a server. The pointer says "Bob's laptop". Whatever entry the server shows for it, it was made with a key that may not write any more,
//! or it is one of somebody else. So the answer is "not known who wrote this version", and the window shows the red banner
//! (planning/architecture.md 6, "Content placed with a stolen key").
//!
//! # Where a device looks
//!
//! For the entries that it has read itself it has read their lists too. It does not read all entries since the first one for that: a
//! compaction and a checkpoint name a *table*, which says for every version that is kept which entry brought it.
//!
//! The table is a hint. Whoever writes it is some member of the space, and that member says something about the versions of others. So
//! [`Origins::who_wrote`] opens the entry that it names and looks for itself. A table that names somebody else is found out there, with a
//! sentence that says so.
//!
//! A device keeps every line that anybody has given it. One that is right is enough for an answer, so a false line hides nothing. What a
//! table can do is leave a version out: then a new device does not know who wrote it. A device that read the lists itself knows it still,
//! and puts the line into the next table that it writes.
//!
//! Somebody who has a stolen key can sign an entry with a low number, as if it came from the time when the key still counted. It stands in
//! no history. So when a table names an entry of somebody who has left since, the device also looks whether that entry is in the log.
//!
//! # What it costs
//!
//! The table of a space with a million versions has about 50 MB, and a busy space is compacted every few minutes. So a table consists of
//! pages, each an object of its own, and a new table names the pages of the last one again when nothing in them has changed. Only the new
//! lines are written. Now and then a small page and the new lines are put together. The page is longer by half or more then, so a line is
//! written again for this some twenty times at most, until its page is full.
//!
//! # What has to be kept
//!
//! An entry and its list stay in the storage as long as one version that it brought is kept, over all compactions and checkpoints.
//! [`Origins::in_use`] names them, together with everything else that a device can still ask for.

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{DeviceId, Hash48};

use crate::body::{Kind, Sealed};
use crate::check::{check_named, counts_in_no_history, Ahead, Checked, NotTaken, Refusal, Unknown};
use crate::codec;
use crate::links::{
    all_aside, each_before, named_by, one_more, only_as_a_state, read_named, Link, OnTheWay,
};
use crate::names::{EntryName, EntryNumber, EntryRef, LogPoint, Replaced};
use crate::space::Space;
use crate::versions::{opened, FileVersion, ListFault, Lists, RowList, VersionId, MOST_VERSIONS};
use crate::walk::{to_the_end, GoesOn, Walk, MOST_OPENED};

/// The most pages of one table. That is room for more than thirty million versions.
pub const MOST_PAGES: usize = 4_096;

/// A part of a table: some entries, each with the device that made it and the versions that it brought, as far as they are still kept.
pub(crate) type Page = BTreeMap<(EntryRef, DeviceId), BTreeSet<VersionId>>;

/// Which entry brought which version, as far as this device knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origins {
    pub(crate) lines: BTreeSet<Line>,
    /// The entry up to which they were read.
    pub(crate) read_to: Option<LogPoint>,
    /// The entries whose lists this device has read on its way back from an entry that it took. So they are in the log.
    in_the_log: BTreeSet<LogPoint>,
    /// The newest table on the way there.
    table: Option<TableAt>,
}

/// "This entry brought this version, and its author's device made the entry." It is a claim: the entry is looked at when somebody asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Line {
    pub(crate) version: FileVersion,
    pub(crate) entry: EntryRef,
}

/// The entry that names a table, and the length and sum of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TableAt {
    entry: EntryRef,
    named: Sealed,
}

/// Why the lists were not read up to an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotReadOn {
    /// An entry on the way is wrong or could not be judged.
    #[error("entry {entry}: {why}")]
    Entry {
        /// Its number.
        entry: EntryNumber,
        /// Why.
        why: NotTaken,
    },
    /// The list of an entry, its table or a page of the table.
    #[error("the list of entry {entry}: {why}")]
    List {
        /// The number of the entry that names it.
        entry: EntryNumber,
        /// Why.
        why: ListFault,
    },
    /// The lists were read up to another entry than the newest one that this device took.
    #[error("the lists of the space were not read up to entry {newest} yet")]
    NotSoFar {
        /// The number of the newest entry.
        newest: EntryNumber,
    },
}

/// Who wrote a version is not said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoAuthor {
    /// Nobody can say that the device in the pointer wrote it. The window shows the red banner, and the file does not open by a double
    /// click.
    #[error("it is not known who wrote this version: {0}")]
    Nobody(Doubt),
    /// It cannot be found out now, for example because there is no connection. That is no reason for an alarm, and none to call it known.
    #[error("who wrote this version cannot be found out now: {0}")]
    NotNow(Doubt),
}

/// What is missing for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Doubt {
    /// It stands in no list and in no table.
    #[error("no signed entry brought it")]
    Nowhere,
    /// An entry of another device is named for it.
    #[error("entry {entry} is named for it, and device {made_by} made that entry, not the device that the version names")]
    SomebodyElse {
        /// The number of the entry.
        entry: EntryNumber,
        /// The device that signed it.
        made_by: DeviceId,
    },
    /// The entry that is named for it does not have it in its list.
    #[error("entry {entry} is named for it, and does not have it in its list")]
    NotInItsList {
        /// The number of the entry.
        entry: EntryNumber,
    },
    /// The entry that is named for it does not count, or cannot be judged.
    #[error("entry {entry} is named for it: {why}")]
    Entry {
        /// The number of the entry.
        entry: EntryNumber,
        /// Why.
        why: NotTaken,
    },
    /// The entry that is named for it was made by somebody who may not write any more, and it is not in the log.
    #[error("entry {entry} is named for it, and the log of the space does not have that entry")]
    NotInTheLog {
        /// The number of the entry.
        entry: EntryNumber,
    },
    /// The list of the entry that is named for it cannot be used.
    #[error("the list of entry {entry}: {why}")]
    List {
        /// The number of the entry.
        entry: EntryNumber,
        /// Why.
        why: ListFault,
    },
    /// The lists were read up to another entry than the newest one that this device took.
    #[error("the lists of the space were not read up to entry {newest} yet")]
    NotReadSoFar {
        /// The number of the newest entry.
        newest: EntryNumber,
    },
}

impl From<Doubt> for NoAuthor {
    fn from(doubt: Doubt) -> NoAuthor {
        if doubt.may_pass() {
            NoAuthor::NotNow(doubt)
        } else {
            NoAuthor::Nobody(doubt)
        }
    }
}

impl Doubt {
    /// Whether the same question can have another answer in a moment, although nobody in the space does anything.
    ///
    /// An entry or a list that the storage says it does not have is not one of these. It has to be there as long as the version is. A
    /// server that hides it could otherwise turn the red banner into "ask again later".
    const fn may_pass(&self) -> bool {
        match self {
            Doubt::NotReadSoFar { .. } => true,
            Doubt::Nowhere
            | Doubt::SomebodyElse { .. }
            | Doubt::NotInItsList { .. }
            | Doubt::NotInTheLog { .. } => false,
            Doubt::Entry { why, .. } => match why {
                NotTaken::Refused(_) => false,
                NotTaken::NotKnown(why) => match why {
                    Unknown::NotRead(_)
                    | Unknown::Newer { .. }
                    // The program reads on in the list, or gives this to `Waits::heard`.
                    | Unknown::NotReadYet { .. }
                    | Unknown::ListNotRead { .. }
                    | Unknown::Waiting { .. }
                    | Unknown::Members(_) => true,
                    Unknown::HeadValue
                    | Unknown::Missing
                    | Unknown::Unreadable
                    | Unknown::Flaw(_)
                    | Unknown::Author { .. }
                    | Unknown::Rows(_)
                    | Unknown::Note
                    | Unknown::TooFar => false,
                },
            },
            Doubt::List { why, .. } => why.may_pass(),
        }
    }
}

impl Origins {
    /// What a device knows of a space that it sees for the first time.
    #[must_use]
    pub fn new() -> Origins {
        Origins::default()
    }

    /// Reads on, up to the newest entry that this device took.
    ///
    /// It goes back from there until it meets the entry up to which it has read, and reads the list of each. A device that has read none
    /// yet, or was away for longer than a checkpoint, takes the last table instead and goes back no further than that.
    ///
    /// # Errors
    ///
    /// [`NotReadOn`]. Then nothing has changed, and the device asks again later.
    pub fn read_on(
        &mut self,
        newest: &Checked,
        space: &Space<'_>,
        lists: &dyn Lists,
    ) -> Result<(), NotReadOn> {
        let mut read = ReadOn {
            ours: self.read_to,
            met: false,
            lines: BTreeSet::new(),
            in_the_log: BTreeSet::new(),
            newest_table: None,
        };
        way_back(newest, space, lists, |entry| match entry {
            Passed::Taken(entry, links) => read.take(entry, all_aside(links), lists),
            Passed::LeftOut(_) => Ok(Way::GoesOn),
        })?;
        if !read.met {
            // This is not the log that the device has read before, or that log lies too far back to say so.
            self.in_the_log.clear();
        }
        self.in_the_log.append(&mut read.in_the_log);
        self.lines.append(&mut read.lines);
        self.table = read.newest_table.or(self.table);
        self.read_to = Some(newest.entry().point);
        Ok(())
    }

    /// Who wrote a version that the space keeps. `newest` is the newest entry that this device took.
    ///
    /// The answer is the entry that brought the version. The name in the window is the author of that entry ([`crate::Body::author`]) and
    /// not the device in the pointer: a guest can have a device with the same id in his own account, and the entry says that he is a guest.
    ///
    /// # Errors
    ///
    /// [`NoAuthor`].
    pub fn who_wrote(
        &self,
        version: &FileVersion,
        newest: &Checked,
        space: &Space<'_>,
        lists: &dyn Lists,
    ) -> Result<Checked, NoAuthor> {
        if self.read_to != Some(newest.entry().point) {
            let newest = newest.entry().number();
            return Err(Doubt::NotReadSoFar { newest }.into());
        }
        // As long as nobody has given a line that names its author, it was brought by nobody, or by somebody else.
        let mut doubt = Doubt::Nowhere;
        let mut of_the_author = false;
        for line in self.about(&version.id) {
            if line.version != *version {
                if !of_the_author {
                    doubt = Doubt::SomebodyElse {
                        entry: line.entry.number(),
                        made_by: line.version.author_device,
                    };
                }
                continue;
            }
            match self.prove(line, newest, space, lists) {
                Ok(entry) => return Ok(entry),
                // While one of the lines cannot be looked at, it may be the right one.
                Err(why) if !of_the_author || why.may_pass() => doubt = why,
                Err(_) => {}
            }
            of_the_author = true;
        }
        Err(doubt.into())
    }

    /// The lines about a version, whatever device they name.
    fn about(&self, version: &VersionId) -> impl Iterator<Item = &Line> {
        let version = *version;
        let from = Line {
            version: FileVersion {
                id: version,
                author_device: DeviceId::from_bytes([0; 16]),
            },
            entry: EntryRef {
                point: LogPoint {
                    number: EntryNumber::FIRST,
                    hash: Hash48::ZERO,
                },
                name: EntryName::from_bytes([0; EntryName::LEN]),
                replaced: Replaced::Nothing,
            },
        };
        let lines = self.lines.range(from..);
        lines.take_while(move |line| line.version.id == version)
    }

    /// Looks whether a line is right.
    fn prove(
        &self,
        line: &Line,
        newest: &Checked,
        space: &Space<'_>,
        lists: &dyn Lists,
    ) -> Result<Checked, Doubt> {
        let number = line.entry.number();
        let not_judged = |why| Doubt::Entry { entry: number, why };
        let in_the_log = self.in_the_log.contains(&line.entry.point);
        let known = Ahead {
            vouched: in_the_log,
            since: None,
        };
        // A restore can have taken away the places that it names. Then it counts when something signed names it, or an entry after it.
        let (entry, lost) = match open(&line.entry, space, lists, known) {
            Ok(entry) => (entry, None),
            Err(NotTaken::Refused(why @ Refusal::LostPlace { .. })) => {
                let known = Ahead {
                    vouched: true,
                    ..known
                };
                let entry = open(&line.entry, space, lists, known).map_err(not_judged)?;
                (entry, Some(why))
            }
            Err(why) => return Err(not_judged(why)),
        };
        let made_by = entry.body().author.device;
        if made_by != line.version.author_device {
            return Err(Doubt::SomebodyElse {
                entry: number,
                made_by,
            });
        }
        let list = list_of(&entry, lists).map_err(|why| Doubt::List { entry: number, why })?;
        if !list.has_brought(&line.version.id) {
            return Err(Doubt::NotInItsList { entry: number });
        }
        if in_the_log {
            return Ok(entry);
        }
        let from = entry.remember();
        if lost.is_none() {
            match counts_in_no_history(space, &from.claim()) {
                Ok(()) => return Ok(entry),
                Err(NotTaken::Refused(_)) => {}
                Err(why @ NotTaken::NotKnown(_)) => return Err(not_judged(why)),
            }
        }
        let mut walk = Walk::new(*space, &from, newest);
        match to_the_end(&mut walk, lists) {
            GoesOn::Yes => match lost {
                Some(why) if !walk.has_ours_by_a_name() => Err(not_judged(why.into())),
                Some(_) | None => Ok(entry),
            },
            GoesOn::No | GoesOn::OursFell(_) | GoesOn::SetBack { .. } => {
                Err(Doubt::NotInTheLog { entry: number })
            }
            GoesOn::Refused(why) => Err(not_judged(why.into())),
            GoesOn::NotKnown(why) => Err(not_judged(why.into())),
        }
    }

    /// Forgets the versions that the space does not keep any more, before a table is written. A version counts as kept with the device that
    /// its pointer names, so a line of somebody else about it goes too.
    pub fn keep(&mut self, kept: &dyn Fn(&FileVersion) -> bool) {
        self.lines.retain(|line| kept(&line.version));
        let named: BTreeSet<LogPoint> = self.lines.iter().map(|line| line.entry.point).collect();
        self.in_the_log.retain(|point| named.contains(point));
    }

    /// Every object of the log that has to stay in the storage, by name. A prune deletes none of these:
    ///
    /// - for each version that is kept, the entry that brought it and the list of that entry;
    /// - all entries back to the last checkpoint, with their lists and tables. A device that was away for a day reads them. Those that somebody
    ///   has set the files back over are among them, also bad ones, so that every device can say what was wrong with them;
    /// - the checkpoints before that one. A device that was away for a year reads them;
    /// - the entries before the first checkpoint, when its list does not begin at the first entry of the space. No list has them, so a device
    ///   that stands on one of them would never find it again.
    ///
    /// `newest` is the newest entry of the log. What came later is not in here: a prune leaves alone what is younger than its own reading
    /// of the log.
    ///
    /// # Errors
    ///
    /// [`NotReadOn`]. Then nothing is deleted.
    pub fn in_use(
        &self,
        newest: &Checked,
        space: &Space<'_>,
        lists: &dyn Lists,
    ) -> Result<BTreeSet<String>, NotReadOn> {
        if self.read_to != Some(newest.entry().point) {
            let newest = newest.entry().number();
            return Err(NotReadOn::NotSoFar { newest });
        }
        let brought: BTreeSet<&EntryRef> = self.lines.iter().map(|line| &line.entry).collect();
        let mut names: BTreeSet<String> = brought
            .into_iter()
            .flat_map(|entry| [entry.object(), entry.rows_object()])
            .collect();
        let mut starts = Wanted::default();
        way_back(newest, space, lists, |entry| {
            let (entry, links) = match entry {
                Passed::Taken(entry, links) => (entry, links),
                Passed::LeftOut(entry) => {
                    names.insert(entry.object());
                    return Ok(Way::GoesOn);
                }
            };
            names.insert(entry.entry().object());
            names.extend(named_objects(entry, all_aside(links), lists)?);
            Ok(match &entry.body().kind {
                Kind::Change { .. }
                | Kind::Compaction { .. }
                | Kind::SetBack { .. }
                | Kind::Yes { .. } => Way::GoesOn,
                Kind::Checkpoint { .. } => {
                    starts.extend(named_by(entry, space, links));
                    Way::Ends
                }
            })
        })?;
        while let Some((start, links)) = starts.next() {
            let bytes = lists.opened(&start);
            let earlier = match read_named(bytes.as_ref().map(Vec::as_slice), space, &start, &links)
            {
                Ok(OnTheWay::Taken(earlier)) => earlier,
                // What is not there does not have to stay.
                Err(NotTaken::NotKnown(Unknown::Missing)) => continue,
                Ok(OnTheWay::LeftOut(_)) => {
                    names.insert(start.object());
                    continue;
                }
                Err(why) => {
                    return Err(NotReadOn::Entry {
                        entry: start.number(),
                        why,
                    });
                }
            };
            names.insert(start.object());
            starts.extend(named_by(&earlier, space, &links));
        }
        Ok(names)
    }

    /// Writes the table for a compaction or a checkpoint that comes right after `newest`.
    ///
    /// `seal` seals bytes with the key of the space.
    ///
    /// # Errors
    ///
    /// [`NoTable`].
    pub fn write_table<E>(
        &self,
        newest: &Checked,
        lists: &dyn Lists,
        seal: &mut dyn FnMut(&[u8]) -> Result<Vec<u8>, E>,
    ) -> Result<NewTable, NoTable<E>> {
        if self.read_to != Some(newest.entry().point) {
            return Err(NoTable::NotReadSoFar {
                newest: newest.entry().number(),
            });
        }
        let mut left = self.by_entry();
        let mut pages: Vec<(Option<Sealed>, Page)> = Vec::new();
        for named in self.pages_of_the_last_table(lists)? {
            let Some(page) = or_written_again(page(lists, &named))? else {
                continue;
            };
            let still_right = page
                .iter()
                .all(|(entry, versions)| left.get(entry) == Some(versions));
            if still_right {
                for entry in page.keys() {
                    left.remove(entry);
                }
                pages.push((Some(named), page));
            }
        }
        for page in in_pages(left) {
            pages.push((None, page));
            put_together(&mut pages);
        }
        if pages.len() > MOST_PAGES {
            return Err(NoTable::TooMany);
        }
        let mut table = Vec::new();
        let mut new = Vec::new();
        for (named, page) in pages {
            table.push(match named {
                Some(named) => named,
                None => {
                    let sealed = seal(&codec::write_page(&page)).map_err(NoTable::Seal)?;
                    let named = Sealed::of(&sealed);
                    new.push((page_object(&named), sealed));
                    named
                }
            });
        }
        Ok(NewTable {
            bytes: codec::write_table(&table),
            pages: new,
        })
    }

    fn pages_of_the_last_table(&self, lists: &dyn Lists) -> Result<Vec<Sealed>, ListFault> {
        match &self.table {
            Some(last) => {
                let pages = table(lists, &last.entry, &last.named);
                Ok(or_written_again(pages)?.unwrap_or_default())
            }
            None => Ok(Vec::new()),
        }
    }

    fn by_entry(&self) -> Page {
        let mut entries = Page::new();
        for Line { version, entry } in &self.lines {
            entries
                .entry((*entry, version.author_device))
                .or_default()
                .insert(version.id);
        }
        entries
    }
}

/// A table that is not stored yet. The device stores the pages, then the sealed table as [`EntryRef::origins_object`], then the entry that
/// names it, and then it moves the head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTable {
    /// The bytes of the table, to seal.
    pub bytes: Vec<u8>,
    /// The new pages: the name of each in the storage and its sealed bytes.
    pub pages: Vec<(String, Vec<u8>)>,
}

/// Why there is no table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoTable<E> {
    /// The lists were read up to another entry than the newest one. A table that is made now would leave versions out.
    #[error("the lists of the space were not read up to entry {newest} yet")]
    NotReadSoFar {
        /// The number of the newest entry.
        newest: EntryNumber,
    },
    /// The last table cannot be read now.
    #[error("the last table was not read: {0}")]
    LastTable(#[from] ListFault),
    /// More pages than [`MOST_PAGES`].
    #[error("the space keeps too many versions for one table")]
    TooMany,
    /// A page was not sealed.
    #[error("a page of the table was not sealed: {0}")]
    Seal(E),
}

/// What comes after an entry on a way back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// The entries before it.
    GoesOn,
    /// Nothing: what lies behind this entry is not needed.
    Ends,
}

/// An entry on a way back.
enum Passed<'e> {
    /// It belongs to the log. With it comes what the later ones say about it.
    Taken(&'e Checked, &'e [Link]),
    /// It is a bad one, and somebody has set the files back over it.
    LeftOut(&'e EntryRef),
}

/// The entries that are still to be read, each with what the later ones say about it.
#[derive(Default)]
struct Wanted(BTreeMap<LogPoint, (EntryRef, Vec<Link>)>);

impl Wanted {
    fn extend(&mut self, earlier: impl IntoIterator<Item = (EntryRef, Link)>) {
        for (entry, link) in earlier {
            let known = self.0.entry(entry.point);
            let (entry, links) = known.or_insert_with(|| (entry, Vec::new()));
            one_more(entry, links, link);
        }
    }

    /// The one with the highest number: whatever names an entry has a higher one.
    fn next(&mut self) -> Option<(EntryRef, Vec<Link>)> {
        self.0.pop_last().map(|(_, wanted)| wanted)
    }
}

/// Goes back from an entry and gives each one, checked, to `take`. An entry that two later ones name is given once.
fn way_back(
    newest: &Checked,
    space: &Space<'_>,
    lists: &dyn Lists,
    mut take: impl FnMut(Passed<'_>) -> Result<Way, NotReadOn>,
) -> Result<(), NotReadOn> {
    let mut wanted = Wanted::default();
    let mut read = Some((newest.clone(), Vec::new()));
    let mut has_ended = false;
    for _ in 0..MOST_OPENED {
        if let Some((entry, links)) = read.take() {
            match take(Passed::Taken(&entry, &links))? {
                Way::GoesOn => wanted.extend(each_before(&entry, space, &links)),
                Way::Ends => has_ended = true,
            }
        }
        let Some((next, links)) = wanted.next() else {
            return Ok(());
        };
        if has_ended && only_as_a_state(&links) {
            // The files were set back to an entry behind the end.
            continue;
        }
        let bytes = lists.opened(&next);
        match read_named(bytes.as_ref().map(Vec::as_slice), space, &next, &links) {
            Ok(OnTheWay::Taken(entry)) => read = Some((entry, links)),
            Ok(OnTheWay::LeftOut(_)) => {
                take(Passed::LeftOut(&next))?;
            }
            Err(why) => {
                let entry = next.number();
                return Err(NotReadOn::Entry { entry, why });
            }
        }
    }
    Err(NotReadOn::Entry {
        entry: newest.entry().number(),
        why: Unknown::TooFar.into(),
    })
}

fn open(
    entry: &EntryRef,
    space: &Space<'_>,
    lists: &dyn Lists,
    known: Ahead,
) -> Result<Checked, NotTaken> {
    let bytes = lists.opened(entry);
    check_named(bytes.as_ref().map(Vec::as_slice), space, entry, known)
}

/// What [`Origins::read_on`] has found on the way back.
struct ReadOn {
    /// The entry up to which the device has read already.
    ours: Option<LogPoint>,
    /// Whether that entry is in the history of the newest one.
    met: bool,
    lines: BTreeSet<Line>,
    in_the_log: BTreeSet<LogPoint>,
    newest_table: Option<TableAt>,
}

impl ReadOn {
    /// Reads the list of an entry. When somebody has set the files back over it (`is_aside`), nobody needs a list that is damaged for good.
    fn take(
        &mut self,
        entry: &Checked,
        is_aside: bool,
        lists: &dyn Lists,
    ) -> Result<Way, NotReadOn> {
        let (at, body) = (*entry.entry(), entry.body());
        if self.ours == Some(at.point) {
            self.met = true;
            return Ok(Way::Ends);
        }
        self.met |= self.ours.is_some_and(|ours| entry.lists(&ours));
        let not_read = |why| NotReadOn::List {
            entry: at.number(),
            why,
        };
        let origins = match &body.kind {
            Kind::Change { .. } | Kind::SetBack { .. } | Kind::Yes { .. } => None,
            Kind::Compaction { origins } | Kind::Checkpoint { origins, .. } => Some(origins),
        };
        if let Some(named) = origins {
            // Behind a checkpoint entries may be gone. Behind a compaction they are not, so a device whose own entry lies further back goes
            // on by the lists.
            let ours_lies_behind = self.ours.is_some_and(|ours| ours.number < at.number());
            let is_checkpoint = matches!(body.kind, Kind::Checkpoint { .. });
            let is_needed = is_checkpoint || !ours_lies_behind;
            let lines = if is_needed {
                match lines_of(&at, named, lists) {
                    Ok(lines) => Some(lines),
                    Err(why) if is_aside && !why.may_pass() => return Ok(Way::GoesOn),
                    Err(why) => return Err(not_read(why)),
                }
            } else {
                None
            };
            self.newest_table.get_or_insert(TableAt {
                entry: at,
                named: *named,
            });
            return Ok(match lines {
                Some(lines) => {
                    self.lines.extend(lines);
                    Way::Ends
                }
                None => Way::GoesOn,
            });
        }
        let line = |id: &VersionId| Line {
            version: FileVersion {
                id: *id,
                author_device: body.author.device,
            },
            entry: at,
        };
        match list_of(entry, lists) {
            Ok(list) => self.lines.extend(list.brought().map(line)),
            Err(why) if is_aside && !why.may_pass() => {}
            Err(why) => return Err(not_read(why)),
        }
        self.in_the_log.insert(at.point);
        Ok(Way::GoesOn)
    }
}

/// Every line of the table that an entry names.
fn lines_of(entry: &EntryRef, named: &Sealed, lists: &dyn Lists) -> Result<Vec<Line>, ListFault> {
    let mut lines = Vec::new();
    for named in table(lists, entry, named)? {
        for ((entry, author_device), versions) in page(lists, &named)? {
            let version = |id| FileVersion { id, author_device };
            let line = |id| Line {
                version: version(id),
                entry,
            };
            lines.extend(versions.into_iter().map(line));
        }
    }
    Ok(lines)
}

/// The name of a page in the storage. Several tables name one page, so its name is its own sum and not the number of an entry.
fn page_object(page: &Sealed) -> String {
    format!("origins/{}", page.sum)
}

fn page(lists: &dyn Lists, named: &Sealed) -> Result<Page, ListFault> {
    codec::read_page(&opened(lists, &page_object(named), named)?)
}

/// The pages of the table that an entry names.
fn table(lists: &dyn Lists, entry: &EntryRef, named: &Sealed) -> Result<Vec<Sealed>, ListFault> {
    codec::read_table(&opened(lists, &entry.origins_object(), named)?)
}

/// The list of an entry; empty for one that is no change. An entry that sets the files back brings no version: each one that is there again
/// was brought by the entry that is named for it already.
pub(crate) fn list_of(entry: &Checked, lists: &dyn Lists) -> Result<RowList, ListFault> {
    match &entry.body().kind {
        Kind::Change { rows, .. } => {
            RowList::from_bytes(&opened(lists, &entry.entry().rows_object(), rows)?)
        }
        Kind::Compaction { .. }
        | Kind::Checkpoint { .. }
        | Kind::SetBack { .. }
        | Kind::Yes { .. } => Ok(RowList::default()),
    }
}

/// The names of the lists and of the table with its pages that an entry names. Of a table that is damaged for good, and that nobody needs any
/// more because the files were set back over its entry (`is_aside`), only the name.
fn named_objects(
    entry: &Checked,
    is_aside: bool,
    lists: &dyn Lists,
) -> Result<Vec<String>, NotReadOn> {
    let at = entry.entry();
    match &entry.body().kind {
        Kind::SetBack { .. } | Kind::Yes { .. } => Ok(Vec::new()),
        Kind::Change { .. } => Ok(vec![at.rows_object()]),
        Kind::Compaction { origins } | Kind::Checkpoint { origins, .. } => {
            let pages = match table(lists, at, origins) {
                Ok(pages) => pages,
                Err(why) if is_aside && !why.may_pass() => Vec::new(),
                Err(why) => {
                    let entry = at.number();
                    return Err(NotReadOn::List { entry, why });
                }
            };
            let mut names = vec![at.origins_object()];
            names.extend(pages.iter().map(page_object));
            Ok(names)
        }
    }
}

/// A part of the last table that is damaged or gone is written again, because the device has its lines too. One that cannot be fetched now
/// is an error: without it a phone with a bad connection would write the whole table again.
fn or_written_again<T>(part: Result<T, ListFault>) -> Result<Option<T>, ListFault> {
    match part {
        Ok(part) => Ok(Some(part)),
        Err(why) if why.may_pass() => Err(why),
        Err(_) => Ok(None),
    }
}

fn versions_on(page: &Page) -> usize {
    page.values().map(BTreeSet::len).sum()
}

/// The lines of some entries as pages, each as full as it gets. The versions of one entry always fit on one page.
fn in_pages(entries: Page) -> Vec<Page> {
    let mut pages = Vec::new();
    let mut current = Page::new();
    let mut on_it: usize = 0;
    for (entry, versions) in entries {
        let more = versions.len();
        if on_it.saturating_add(more) > MOST_VERSIONS && !current.is_empty() {
            pages.push(core::mem::take(&mut current));
            on_it = 0;
        }
        on_it = on_it.saturating_add(more);
        current.insert(entry, versions);
    }
    if !current.is_empty() {
        pages.push(current);
    }
    pages
}

/// Puts the last page together with the one before it as long as it is at least half as long as that one and both fit on one page.
fn put_together(pages: &mut Vec<(Option<Sealed>, Page)>) {
    while let Some((named, last)) = pages.pop() {
        let count = versions_on(&last);
        match pages.last_mut() {
            Some((name, earlier))
                if count.saturating_mul(2) >= versions_on(earlier)
                    && count.saturating_add(versions_on(earlier)) <= MOST_VERSIONS =>
            {
                *name = None;
                earlier.extend(last);
            }
            Some(_) | None => {
                pages.push((named, last));
                return;
            }
        }
    }
}

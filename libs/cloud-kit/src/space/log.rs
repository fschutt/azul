//! The head of the space: looks at it, and moves it to a new entry.
//!
//! The index above knows a manifest with a version, and replaces it when the version is still the one that it has read. Here the version is
//! the entry on which this device stands, and to replace it is to sign the next one.
//!
//! What a look means for this device is decided by the client ([`HeadStep`]). This file does what the step says, and it writes the result
//! down before anybody above hears of it. So a program that ends at any moment finds out at its next start where it stood.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azlin_chain::VerifiedRestore;
use azlin_client::{
    BadHead, Base, Client, Common, Found, HeadStep, History, Moved, Named, NewHead, NoNotice, NotDone, NotReady, Ours, Refusal, Survivor,
    Unsure,
};
use azlin_known::{Read, Why};
use azlin_regbase::DocumentKey;
use azlin_seams::{AccountId, OsEntropy, RestoreEpoch, SpaceId, UnixTime};
use azlin_space_log::{Body, EntryName, EntryRef, FilesRoot, Kind, Members, Unknown, UpTo, Versions};
use azlin_wire::ids::{ObjectName, RepositoryName};
use azul_storage::{
    crypto::DriveKey,
    meta::{
        keys,
        repo::MAIN,
        wal::{Checkpoint, CheckpointRef, FORMAT, OBJECT_FORMAT},
        LogEntry, Manifest, PackRef, Sealer,
    },
    restore::RestoreNotice,
    runtime::block_on,
    time::now_unix,
    DriveError,
};
use serde::{de::DeserializeOwned, Serialize};

use super::{
    entries::Entries,
    fault::{not_done, not_judged},
    note::{Hex, Left, LivePack, NamedNote, Note, NoteFile, State, Sum, Unsent},
    objects::{Objects, Stored},
    packs,
    seal::Seals,
    Lists, ListsNow, SpaceParts,
};

/// How often one call looks at the head before it gives up. Most calls look once, and a restore needs a second look.
const LOOKS: usize = 6;

/// The most names that a head takes besides the one of its entry.
const BESIDE_THE_ENTRY: usize = 1024;

/// How many changes of this device stand in the manifest one after the other, before it is made anew from the newest entry.
const CHANGES_SHOWN: usize = 64;

/// The index asks whether there was a restore, and reads the manifest right after that. For so long one look is good for both.
const ONE_LOOK: Duration = Duration::from_secs(5);

/// The commit id of a space whose index has no commit yet.
const NO_COMMIT: FilesRoot = FilesRoot::from_bytes([0; 32]);

/// What a person has to hear about a space, besides the answer to a call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    /// This device has left the history on which it stood. It says why, and when (in seconds since 1970).
    ///
    /// Then a file can be back that was deleted before, and one that was changed on both sides is there twice.
    pub left: Option<(Left, u64)>,
    /// Something is wrong now.
    pub alarm: Option<Alarm>,
}

/// What is wrong with a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alarm {
    /// The storage shows a state that is not to be believed: an older one than this device has seen, or one that nobody signed who may write.
    /// Nothing was changed on this device.
    Refused(Refusal),
    /// The member list of the space names an entry that the storage does not show. It holds something back, or it has lost it.
    Behind {
        /// The number of the entry that it shows.
        shown: u64,
        /// The number of the one that the list names.
        named: u64,
    },
    /// This device was in the space before, and its note of what it has seen is gone. So it cannot tell an old state from the newest one. A
    /// person decides ([`super::SpaceDrive::begin_anew`]).
    NoteLost,
    /// A newer version of this program has written into the space.
    UpdateNeeded,
    /// This device may not write in the space any more. What it could not send stays on it.
    MayNotWrite,
}

/// Whether this device has a note about the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    /// It was never in the space.
    New,
    Known,
    /// It has one that cannot be read.
    Lost,
}

/// The manifest as the index gets it.
#[derive(Clone)]
struct Face {
    manifest: Vec<u8>,
    /// The objects that it names and that are nowhere else: the checkpoint, and the log entries after it.
    beside: HashMap<String, Vec<u8>>,
    /// How many log entries it names.
    changes: usize,
}

struct Shown {
    version: String,
    base: Base,
    face: Face,
}

/// Where this device stands. One call at a time looks at the head or moves it.
struct Turn {
    kept: Kept,
    note: Note,
    /// The newest restore for which this device has the signed notice.
    restore: Option<VerifiedRestore>,
    shown: Option<Shown>,
    /// The manifest that goes with the entry on its way ([`Note::unsent`]).
    tried: Option<(EntryRef, Face)>,
    /// What the look for a restore said just now.
    looked: Option<(Instant, Result<(), DriveError>)>,
    /// Counts up when the index has to read the manifest again although the entry is the same.
    again: u64,
}

/// What the index has stored, and no head names yet.
#[derive(Default)]
struct Waiting {
    /// The pieces of each object, by its key in the bucket.
    needs: BTreeMap<String, Vec<Named>>,
    /// The sums and the lengths of new packs and their indexes, by key.
    stored: HashMap<String, (Sum, u64)>,
    /// The log entries of the index, sealed, by key.
    logs: HashMap<String, Vec<u8>>,
    /// The sums of the packs that belong to the state on which this device stands, and of their indexes, by key.
    live: HashMap<String, Sum>,
    /// The objects that the storage has lost before a head named them, by key. No file may be put into the index with one of them.
    gone: BTreeSet<String>,
    /// The objects that a running change of the index names, by key. Two changes can run at the same time.
    naming: Vec<String>,
}

impl Waiting {
    /// A head names these objects now.
    fn are_named(&mut self, named: &[Named]) {
        let names: BTreeSet<_> = named.iter().map(|named| &named.name).collect();
        self.needs.retain(|_, pieces| {
            pieces.retain(|piece| !names.contains(&piece.name));
            !pieces.is_empty()
        });
    }

    /// The storage does not have these objects any more. No head can name them, and neither can a file that has a part in one of them.
    ///
    /// Example: a hundred films go up as one change. After the first one the laptop sleeps for 15 days, and the storage clears away what nobody
    /// has named for 14. A letter that is saved next hears of it. The change with the films still runs, and it must not say "saved".
    fn are_gone(&mut self, names: &[ObjectName]) {
        let names: BTreeSet<_> = names.iter().collect();
        let gone = &mut self.gone;
        self.needs.retain(|key, pieces| {
            let is_there = !pieces.iter().any(|piece| names.contains(&piece.name));
            if !is_there {
                gone.insert(key.clone());
            }
            is_there
        });
    }

    /// Whether a change that is running names an object that is gone.
    fn names_what_is_gone(&self) -> bool {
        self.naming.iter().any(|key| self.gone.contains(key))
    }
}

/// What a new entry is to say.
struct Work {
    root: FilesRoot,
    added: Vec<LivePack>,
    needs: Vec<Named>,
    /// The manifest of the index with this change, when it has made one.
    face: Option<Face>,
}

enum Then {
    /// This device stands on the head.
    Stands,
    LookAgain,
}

pub(super) struct SpaceLog {
    client: Arc<Client>,
    space: SpaceId,
    signer: Arc<DocumentKey>,
    lists: Arc<dyn Lists>,
    objects: Arc<Objects>,
    entries: Entries,
    file: NoteFile,
    key: DriveKey,
    writer: String,
    turn: Mutex<Turn>,
    waiting: Mutex<Waiting>,
    /// Apart from `turn`, so that a window can ask without waiting for the network.
    standing: Mutex<Standing>,
}

/// The answers to the questions of the client during one call.
struct Asked<'a> {
    ours: Read<Ours>,
    entries: &'a Entries,
    lists: ListsNow,
}

impl History for Asked<'_> {
    fn account(&self) -> AccountId {
        self.lists.account
    }

    async fn ours(&self) -> Read<Ours> {
        self.ours.clone()
    }

    async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        self.entries.opened(entry).await
    }

    fn members(&self) -> &dyn Members {
        self.lists.members.as_ref()
    }
}

impl SpaceLog {
    /// # Errors
    ///
    /// The disk did not give the note of this device.
    pub(super) fn open(parts: SpaceParts, key: DriveKey) -> Result<SpaceLog, DriveError> {
        let seals = Seals::new(parts.space, parts.keys);
        let objects = Arc::new(Objects::new(Arc::clone(&parts.client), seals));
        let entries = Entries::new(Arc::clone(&objects), parts.folder.clone(), key.clone());
        let file = NoteFile::new(parts.folder, key.clone());
        let (kept, note) = match file.read() {
            Read::Known(note) => (Kept::Known, note),
            Read::NotThere => (Kept::New, Note::default()),
            Read::NotKnown(Why::Unreadable | Why::TooLong { .. }) => (Kept::Lost, Note::default()),
            Read::NotKnown(why @ (Why::Refused | Why::Failed(_) | Why::Ended { .. } | Why::NoAnswer)) => {
                return Err(DriveError::Io(format!("the note of this device about the space: {why}")))
            }
        };
        let standing = Standing {
            left: left_of(&note),
            alarm: (kept == Kept::Lost).then_some(Alarm::NoteLost),
        };
        Ok(SpaceLog {
            client: parts.client,
            space: parts.space,
            signer: parts.signer,
            lists: parts.lists,
            objects,
            entries,
            file,
            key,
            writer: parts.device_name,
            turn: Mutex::new(Turn {
                kept,
                note,
                restore: None,
                shown: None,
                tried: None,
                looked: None,
                again: 0,
            }),
            waiting: Mutex::new(Waiting::default()),
            standing: Mutex::new(standing),
        })
    }

    pub(super) const fn objects(&self) -> &Arc<Objects> {
        &self.objects
    }

    // ---- what the index reads ----

    /// Looks at the head. Gives the version of the manifest that belongs to it, and its length.
    ///
    /// # Errors
    ///
    /// The storage did not answer, or it shows something that is not to be believed. Then nothing has changed here.
    pub(super) fn version(&self) -> Result<(String, u64), DriveError> {
        let mut turn = self.turn();
        match turn.looked.take() {
            Some((at, looked)) if at.elapsed() < ONE_LOOK => looked?,
            Some(_) | None => self.look(&mut turn)?,
        }
        let is_long = |shown: &Shown| shown.face.changes > CHANGES_SHOWN;
        if let Some(shown) = turn.shown.take_if(|shown| is_long(shown)) {
            turn.again += 1;
            self.show(&mut turn, shown.base)?;
        }
        let shown = shown(&turn)?;
        Ok((shown.version.clone(), shown.face.manifest.len() as u64))
    }

    /// The manifest whose version was asked for last.
    ///
    /// # Errors
    ///
    /// As [`SpaceLog::version`].
    pub(super) fn manifest(&self) -> Result<Vec<u8>, DriveError> {
        let mut turn = self.turn();
        if turn.shown.is_none() {
            self.look(&mut turn)?;
        }
        Ok(shown(&turn)?.face.manifest.clone())
    }

    /// A checkpoint or a log entry that the manifest names.
    pub(super) fn beside(&self, key: &str) -> Option<Vec<u8>> {
        if let Some(sealed) = self.waiting().logs.get(key) {
            return Some(sealed.clone());
        }
        let turn = self.turn();
        turn.shown.as_ref().and_then(|shown| shown.face.beside.get(key).cloned())
    }

    /// The sum that a pack of the index, or the index of a pack, has to have. `None`: no such pack belongs to the drive.
    pub(super) fn sum_of(&self, key: &str) -> Option<Sum> {
        let waiting = self.waiting();
        let stored = waiting.stored.get(key).map(|(sum, _)| sum);
        stored.or_else(|| waiting.live.get(key)).cloned()
    }

    /// The length of a pack that the index has stored just now.
    pub(super) fn length_of(&self, key: &str) -> Option<u64> {
        self.waiting().stored.get(key).map(|(_, length)| *length)
    }

    // ---- what the index and the drive store ----

    /// A log entry of the index. The manifest that comes next names it.
    pub(super) fn keep_log(&self, key: &str, sealed: &[u8]) {
        self.waiting().logs.insert(key.to_string(), sealed.to_vec());
    }

    /// An object went up. The next head names it, so that the storage does not clear it away.
    pub(super) fn went_up(&self, key: &str, stored: &Stored) {
        let mut waiting = self.waiting();
        waiting.needs.insert(key.to_string(), stored.pieces.clone());
        if !stored.sealed.is_empty() {
            let sum = Sum::of(&azlin_space_log::Sealed::of(&stored.sealed));
            waiting.stored.insert(key.to_string(), (sum, stored.whole));
        }
    }

    /// Nobody needs this object any more. When no head has named it yet, none will, and the storage clears it away by itself.
    pub(super) fn is_dropped(&self, key: &str) {
        let mut waiting = self.waiting();
        waiting.needs.remove(key);
        waiting.stored.remove(key);
        waiting.logs.remove(key);
        waiting.gone.remove(key);
    }

    /// Runs a change of the index that names these objects, given by their keys. When the storage has lost one of them, before the change or while it
    /// runs, no head gets this change.
    ///
    /// # Errors
    ///
    /// What `change` answers, and [`DriveError::Transport`] for a lost object: the file has to go up once more.
    pub(super) fn while_naming<T>(&self, keys: &[String], change: impl FnOnce() -> Result<T, DriveError>) -> Result<T, DriveError> {
        {
            let mut waiting = self.waiting();
            if keys.iter().any(|key| waiting.gone.contains(key)) {
                return Err(lost());
            }
            waiting.naming.extend_from_slice(keys);
        }
        let said = change();
        let mut waiting = self.waiting();
        for key in keys {
            if let Some(at) = waiting.naming.iter().position(|naming| naming == key) {
                waiting.naming.swap_remove(at);
            }
        }
        said
    }

    // ---- the head ----

    /// Puts the next manifest in the place of the one with the version `known`: signs an entry that says the same, and moves the head to it.
    /// Gives the new version.
    ///
    /// # Errors
    ///
    /// [`DriveError::Conflict`]: this manifest is not the newest one any more. The index reads the new one, brings the two together and
    /// tries again.
    pub(super) fn publish(&self, sealed: &[u8], known: &str) -> Result<String, DriveError> {
        let mut turn = self.turn();
        let turn = &mut *turn;
        let (mut base, mut beside) = match &turn.shown {
            Some(shown) if shown.version == known => (shown.base.clone(), shown.face.beside.clone()),
            Some(_) | None => return Err(second()),
        };
        if self.waiting().names_what_is_gone() {
            return Err(lost());
        }
        let next: Manifest = self.opened(keys::MANIFEST, sealed)?;
        let log_key = next.log.last().map(|entry| entry.key.clone()).unwrap_or_default();
        let log = self.waiting().logs.get(&log_key).cloned();
        let log = log.ok_or_else(|| cannot("a manifest without a new log entry"))?;
        let before = turn.note.state.as_ref().and_then(State::root).unwrap_or(NO_COMMIT);
        let root = root_after(before, &self.opened(&log_key, &log)?)?;
        let live = turn.note.state.as_ref().map_or(&[][..], |state| state.packs.as_slice());
        let added = self.added(live, &next.packs)?;
        let mut needs = self.needs(&added);
        while needs.len() > BESIDE_THE_ENTRY {
            // More than one head can name. The first ones change no file, they only say that these objects are needed.
            let part = needs.split_off(needs.len() - BESIDE_THE_ENTRY);
            let work = Work {
                root: before,
                added: Vec::new(),
                needs: part,
                face: None,
            };
            self.go_on(turn, &base, work)?;
            base = shown(turn)?.base.clone();
        }
        beside.insert(log_key.clone(), log);
        let face = Face {
            manifest: sealed.to_vec(),
            beside,
            changes: next.log.len(),
        };
        let work = Work {
            root,
            added,
            needs,
            face: Some(face),
        };
        let version = self.go_on(turn, &base, work)?;
        let mut waiting = self.waiting();
        waiting.logs.remove(&log_key);
        // Whatever else was stored of the index belongs to an attempt that came second.
        waiting.stored.clear();
        waiting.needs.retain(|key, _| !key.starts_with(keys::WAL_DIR));
        Ok(version)
    }

    /// Signs one entry on top of `base`, stores it and moves the head to it. Gives the version of the manifest that belongs to it.
    fn go_on(&self, turn: &mut Turn, base: &Base, work: Work) -> Result<String, DriveError> {
        let next = base.next().ok_or_else(|| cannot("another entry after the last number"))?;
        let lists = self.lists.now()?;
        let epoch = self.objects.seals().newest()?;
        let packs = work.added.iter().map(LivePack::pack).collect::<Option<Vec<_>>>();
        let made_at = now_unix();
        let body = Body {
            space: self.space,
            number: next.number,
            before: next.before,
            root: work.root,
            added: packs.ok_or_else(|| cannot("a pack with such a name"))?,
            replaced: Vec::new(),
            author: lists.author,
            position: lists.position,
            key_epoch: epoch,
            restore_epoch: next.restore_epoch,
            made_at: UnixTime::from_secs(made_at),
            kind: kind(),
        };
        let written = body.sign(&self.signer, &mut OsEntropy).map_err(|why| DriveError::Io(why.to_string()))?;
        let name = EntryName::draw(&mut OsEntropy).map_err(|why| DriveError::Io(why.to_string()))?;
        let entry = written.at(name);
        let object = entry.object();
        let file = RepositoryName::parse(&object).map_err(|_| cannot("an entry with such a name"))?;
        let pack = self.objects.seals().seal(&file, written.bytes())?;
        if self.objects.seals().newest()? != epoch {
            // A new key came in between. The entry would name another key than the one that seals it.
            return Err(self.come_second(turn));
        }
        let mut needs = vec![self.objects.store_piece(&object, file, pack)?];
        needs.extend(work.needs);
        self.entries.keep(&entry, written.bytes());

        let mut live = turn.note.state.as_ref().map(|state| state.packs.clone()).unwrap_or_default();
        live.extend(work.added.into_iter().map(|pack| LivePack {
            number: next.number.get(),
            ..pack
        }));
        let state = State {
            entry: Hex::of(&entry.to_head_value()),
            number: next.number.get(),
            root: Hex::of(work.root.as_bytes()),
            made_at,
            packs: live,
        };
        let named = needs.iter().map(NamedNote::of).collect::<Option<Vec<_>>>();
        turn.note.unsent = Some(Unsent {
            state: state.clone(),
            needs: named.ok_or_else(|| cannot("an object that does not belong to the drive"))?,
            freed: Vec::new(),
        });
        turn.tried = work.face.map(|face| (entry, face));
        if let Err(why) = self.file.write(&turn.note) {
            turn.note.unsent = None;
            turn.tried = None;
            return Err(why);
        }
        let head = NewHead {
            entry,
            needs,
            freed: Vec::new(),
        };
        match self.moved(turn, base, &head, lists)? {
            Moved::Yes(base) => {
                self.are_named(&head.needs);
                turn.note.stand_on(base.entry(), Some(state));
                // When the disk does not take it, the note there still says that the entry is on its way. The next look after a start finds
                // it as the head, so this is no reason to call the change lost.
                let _ = self.file.write(&turn.note);
                self.may_write();
                self.show(turn, base)?;
                Ok(shown(turn)?.version.clone())
            }
            // It was the head, and somebody has gone on from there. The next look takes what he has made.
            Moved::Under(_) => {
                self.are_named(&head.needs);
                self.may_write();
                let version = version(entry.number().get(), Some(&entry), &turn.note, turn.again);
                turn.shown = None;
                Ok(version)
            }
            Moved::No(step) => {
                turn.shown = None;
                // Whether it stands now or has to look again, the index reads the manifest anew.
                match self.take(turn, step)? {
                    Then::Stands | Then::LookAgain => Err(self.come_second(turn)),
                }
            }
            Moved::NotKnown(step) => Err(self.open_question(step)),
            Moved::OldKey { now } => {
                self.give_up(turn)?;
                // The lists of this device can be some minutes old. When it asks for a key that they do not name, they are read anew.
                self.objects.seals().ask_for(now);
                if self.objects.seals().newest()? < now {
                    return Err(DriveError::Transport(String::from("the space has a new key, and this device does not have it yet")));
                }
                Err(self.come_second(turn))
            }
            Moved::NotSent(NotReady::OtherBase) => {
                self.give_up(turn)?;
                Err(self.come_second(turn))
            }
            Moved::NotSent(NotReady::Entry(why)) => {
                self.give_up(turn)?;
                Err(DriveError::Denied {
                    message: format!("the other devices would not take a change of this one: {why}"),
                })
            }
            Moved::NotSent(
                why @ (NotReady::NotOurs
                | NotReady::EntryNotNamed
                | NotReady::NeededAndFreed
                | NotReady::TooManyNames { .. }
                | NotReady::TwoHashes { .. }
                | NotReady::TooLong),
            ) => {
                self.give_up(turn)?;
                Err(cannot(&format!("a change like this ({why:?})")))
            }
            Moved::Lacks(gone) => {
                self.give_up(turn)?;
                self.are_gone(gone.to_ask_next());
                turn.shown = None;
                Err(lost())
            }
        }
    }

    /// Asks the client to move the head. A change that was certainly not made is not noted any more when this fails.
    fn moved(&self, turn: &mut Turn, base: &Base, head: &NewHead, lists: ListsNow) -> Result<Moved, DriveError> {
        let asked = self.asked(turn, lists);
        let moving = self.client.move_head(base, head, turn.restore.as_ref(), &asked);
        let why = match block_on(moving)? {
            Ok(moved) => return Ok(moved),
            Err(why) => why,
        };
        match &why {
            // It may be the head by now. The next look finds out.
            NotDone::Unknown(_) | NotDone::NoAnswer(_) | NotDone::NoWord(_) | NotDone::Disk(_) | NotDone::Stopped => {}
            NotDone::NoRightAnyMore
            | NotDone::Refused(_)
            | NotDone::NoNode(_)
            | NotDone::Later { .. }
            | NotDone::Map(_)
            | NotDone::NoMapYet => self.give_up(turn)?,
        }
        Err(self.failed(why))
    }

    fn failed(&self, why: NotDone) -> DriveError {
        if let NotDone::NoRightAnyMore = why {
            self.standing().alarm = Some(Alarm::MayNotWrite);
        }
        not_done(keys::MANIFEST, why)
    }

    /// Looks at the head and does what the step says, until this device stands on it.
    fn look(&self, turn: &mut Turn) -> Result<(), DriveError> {
        if turn.kept == Kept::Lost {
            return Err(self.alarmed(Alarm::NoteLost));
        }
        for _ in 0..LOOKS {
            let asked = self.asked(turn, self.lists.now()?);
            let looking = self.client.look(self.space, turn.restore.as_ref(), &asked);
            let step = block_on(looking)?.map_err(|why| self.failed(why))?;
            match self.take(turn, step)? {
                Then::Stands => {
                    let mut standing = self.standing();
                    // Whether this device may write is found out when it does.
                    if standing.alarm != Some(Alarm::MayNotWrite) {
                        standing.alarm = None;
                    }
                    return Ok(());
                }
                Then::LookAgain => {}
            }
        }
        Err(DriveError::Transport(String::from("the head of the space changes again and again")))
    }

    fn asked(&self, turn: &Turn, lists: ListsNow) -> Asked<'_> {
        let ours = match turn.note.ours() {
            Ok(Some(ours)) => Read::Known(ours),
            Ok(None) => Read::NotThere,
            Err(why) => Read::NotKnown(why),
        };
        Asked {
            ours,
            entries: &self.entries,
            lists,
        }
    }

    /// Does what a step says.
    fn take(&self, turn: &mut Turn, step: HeadStep) -> Result<Then, DriveError> {
        let (base, left) = match step {
            HeadStep::NoneYet(base) => return self.send_again(turn, base),
            HeadStep::Ahead { theirs, .. } => return self.send_again(turn, theirs.base().clone()),
            HeadStep::Same(base) => (base, None),
            // After a merge the index hears that it came second, and brings its own change and theirs together.
            HeadStep::Forward { theirs } | HeadStep::Merge { theirs, .. } => (theirs.base().clone(), None),
            HeadStep::Restored { epoch, common, theirs, .. } => return self.take_restored(turn, epoch, &common, theirs),
            HeadStep::OursFell { theirs, .. } => (theirs.base().clone(), Some(Left::NotAllowed)),
            HeadStep::NotShown { entry, theirs, .. } => {
                let entry = entry.number.get();
                (theirs.base().clone(), Some(Left::NotShown { entry }))
            }
            HeadStep::OnAnotherHistory { theirs, .. } => (theirs.base().clone(), Some(Left::OtherHistory)),
            HeadStep::Refused(why) => return self.refused(turn, why),
            HeadStep::NotKnown(why) => return self.not_known(turn, why),
        };
        self.stand(turn, base, left)?;
        Ok(Then::Stands)
    }

    /// The storage was set back to a copy. When it has lost something that this device had taken, the sync above hears that nothing here
    /// counts as deleted, and offers it again.
    fn take_restored(&self, turn: &mut Turn, epoch: RestoreEpoch, common: &Common, theirs: Survivor) -> Result<Then, DriveError> {
        let base = match theirs {
            Survivor::Head(theirs) => theirs.base().clone(),
            Survivor::Nothing(base) => base,
        };
        let left = match common {
            Common::Ours => None,
            Common::Entry { .. } | Common::Nothing => Some(Left::SetBack),
        };
        self.stand(turn, base, left)?;
        // It is written down now that this device has left the old history, so the sync hears it after a crash too.
        block_on(self.client.healed(self.space, epoch))?.map_err(|why| self.failed(why))?;
        Ok(Then::Stands)
    }

    /// The storage stands where this device has built on. The entry that was on its way is sent once more, the same one: another entry with
    /// the same change could end up behind it.
    fn send_again(&self, turn: &mut Turn, base: Base) -> Result<Then, DriveError> {
        let Some(unsent) = turn.note.unsent.clone() else {
            self.stand(turn, base, None)?;
            return Ok(Then::Stands);
        };
        let needs = unsent.needs.iter().map(NamedNote::named).collect::<Option<Vec<_>>>();
        let freed = unsent.freed.iter().map(NamedNote::named).collect::<Option<Vec<_>>>();
        let (Some(entry), Some(needs), Some(freed)) = (unsent.state.entry(), needs, freed) else {
            self.give_up(turn)?;
            return Ok(Then::LookAgain);
        };
        let head = NewHead { entry, needs, freed };
        let lists = self.lists.now()?;
        match self.moved(turn, &base, &head, lists)? {
            Moved::Yes(base) => {
                self.are_named(&head.needs);
                self.stand(turn, base, None)?;
                Ok(Then::Stands)
            }
            Moved::Under(theirs) => {
                self.are_named(&head.needs);
                self.stand(turn, theirs.base().clone(), None)?;
                Ok(Then::Stands)
            }
            // The index makes its change anew on top of what stands there.
            Moved::No(_) | Moved::OldKey { .. } | Moved::NotSent(_) => {
                self.give_up(turn)?;
                Ok(Then::LookAgain)
            }
            // Whoever wanted the change still has the file and brings it again.
            Moved::Lacks(gone) => {
                self.give_up(turn)?;
                self.are_gone(gone.to_ask_next());
                Ok(Then::LookAgain)
            }
            Moved::NotKnown(step) => Err(self.open_question(step)),
        }
    }

    /// The entry on its way does not count any more.
    fn give_up(&self, turn: &mut Turn) -> Result<(), DriveError> {
        turn.tried = None;
        if turn.note.unsent.take().is_some() {
            self.file.write(&turn.note)?;
        }
        Ok(())
    }

    /// This device stands on this head from now on. `left`: it has left another history for it.
    fn stand(&self, turn: &mut Turn, base: Base, left: Option<Left>) -> Result<(), DriveError> {
        let on = base.entry().map(|on| *on.entry());
        let noted = turn.note.state.as_ref().and_then(State::entry);
        let is_noted = turn.kept == Kept::Known && turn.note.unsent.is_none() && noted == on;
        if is_noted && left.is_none() {
            return self.show(turn, base);
        }
        let state = match &on {
            None => None,
            Some(entry) => Some(self.state_of(turn, entry)?),
        };
        let mut note = turn.note.clone();
        if let Some(why) = left {
            note.leave(why, now_unix());
        }
        note.stand_on(base.entry(), state);
        self.file.write(&note)?;
        self.standing().left = left_of(&note);
        if let Some(unsent) = turn.note.unsent.as_ref().filter(|unsent| unsent.state.entry() == on) {
            // Its answer had got lost.
            let named: Vec<Named> = unsent.needs.iter().filter_map(NamedNote::named).collect();
            self.are_named(&named);
        }
        turn.note = note;
        turn.kept = Kept::Known;
        self.show(turn, base)
    }

    fn state_of(&self, turn: &Turn, entry: &EntryRef) -> Result<State, DriveError> {
        let unsent = turn.note.unsent.as_ref().map(|unsent| &unsent.state);
        let noted = turn.note.state.as_ref();
        let here = [unsent, noted].into_iter().flatten().find(|state| state.entry().as_ref() == Some(entry));
        match here {
            Some(state) => Ok(state.clone()),
            None => packs::state_of(&self.entries, &self.objects, self.space, entry, noted),
        }
    }

    /// Makes the manifest for the state on which this device stands.
    fn show(&self, turn: &mut Turn, base: Base) -> Result<(), DriveError> {
        let entry = base.entry().map(|on| *on.entry());
        // After a restore the head stands under a higher number than its entry has.
        let number = match base.next() {
            Some(next) => next.number.get() - 1,
            None => entry.map_or(0, |entry| entry.number().get()),
        };
        let version = version(number, entry.as_ref(), &turn.note, turn.again);
        if let Some(shown) = turn.shown.as_mut().filter(|shown| shown.version == version) {
            shown.base = base;
            return Ok(());
        }
        let face = match turn.tried.take() {
            Some((tried, face)) if Some(tried) == entry => face,
            Some(_) | None => self.face_of(turn.note.state.as_ref(), number, &version)?,
        };
        let packs = turn.note.state.as_ref().map_or(&[][..], |state| state.packs.as_slice());
        let data = packs.iter().map(|pack| (keys::pack(&pack.name.0), pack.data.clone()));
        let index = packs.iter().map(|pack| (keys::idx(&pack.name.0), pack.index.clone()));
        self.waiting().live = data.chain(index).collect();
        turn.shown = Some(Shown { version, base, face });
        Ok(())
    }

    fn face_of(&self, state: Option<&State>, number: u64, version: &str) -> Result<Face, DriveError> {
        let packs: Vec<PackRef> = state.map(|state| state.packs.iter().map(pack_ref).collect()).unwrap_or_default();
        let made_at = state.map_or(0, |state| state.made_at);
        let mut manifest = Manifest {
            format: FORMAT,
            object_format: OBJECT_FORMAT.to_string(),
            head_seq: 0,
            // One more than the number of the head: the index counts its first, empty manifest too.
            revision: number + 1,
            checkpoint: None,
            log: Vec::new(),
            packs: packs.clone(),
            retired: Vec::new(),
            writer: self.writer.clone(),
            updated_at: made_at,
        };
        let mut beside = HashMap::new();
        if let Some(state) = state {
            let root = state.root().filter(|root| *root != NO_COMMIT);
            let refs = root.map(|root| (MAIN.to_string(), Hex::of(root.as_bytes()).0));
            let key = keys::checkpoint(number, version);
            let checkpoint = Checkpoint {
                seq: number,
                refs: refs.into_iter().collect(),
                packs,
                writer: self.writer.clone(),
                created_at: made_at,
            };
            beside.insert(key.clone(), self.sealed(&key, &checkpoint)?);
            manifest.head_seq = number;
            manifest.checkpoint = Some(CheckpointRef {
                seq: number,
                key,
                created_at: made_at,
            });
        }
        Ok(Face {
            manifest: self.sealed(keys::MANIFEST, &manifest)?,
            beside,
            changes: 0,
        })
    }

    // ---- what is wrong ----

    fn refused(&self, turn: &mut Turn, why: Refusal) -> Result<Then, DriveError> {
        if let Refusal::Head(BadHead::UnannouncedRestore { restores }) = why {
            let has = turn.restore.as_ref().map(VerifiedRestore::epoch) == Some(restores);
            if !has {
                if let Some(notice) = self.notice_of(restores)? {
                    turn.restore = Some(notice);
                    return Ok(Then::LookAgain);
                }
            }
        }
        Err(self.alarmed(Alarm::Refused(why)))
    }

    /// The signed notice of a restore. `None`: there is none that counts.
    fn notice_of(&self, number: RestoreEpoch) -> Result<Option<VerifiedRestore>, DriveError> {
        match block_on(self.client.restore_record(self.space, number))? {
            Ok(Found::Here(notice)) => Ok(Some(notice)),
            Ok(Found::NotThere) | Err(NoNotice::Refused(_)) => Ok(None),
            Err(NoNotice::NotDone(why)) => Err(self.failed(why)),
        }
    }

    fn not_known(&self, turn: &Turn, why: Unsure) -> Result<Then, DriveError> {
        let says = why.to_string();
        match why {
            Unsure::NeverJoined => match turn.kept {
                Kept::New => {
                    block_on(self.client.join(self.space, None))?.map_err(|why| self.failed(why))?;
                    Ok(Then::LookAgain)
                }
                Kept::Known | Kept::Lost => Err(self.alarmed(Alarm::NoteLost)),
            },
            Unsure::Ours(_) | Unsure::Memory(Why::Unreadable | Why::TooLong { .. }) => Err(self.alarmed(Alarm::NoteLost)),
            Unsure::Memory(Why::Refused | Why::Failed(_) | Why::Ended { .. } | Why::NoAnswer) => Err(DriveError::Io(says)),
            Unsure::Entry { number, why } => {
                if let Unknown::Newer { .. } = why {
                    self.standing().alarm = Some(Alarm::UpdateNeeded);
                }
                Err(not_judged(number, why))
            }
            Unsure::Behind { shown, named } => {
                self.standing().alarm = Some(Alarm::Behind {
                    shown: shown.get(),
                    named: named.get(),
                });
                Err(DriveError::Transport(says))
            }
            // An empty drive is not shown before the storage has shown that it is one.
            Unsure::NothingYet(_) => Err(DriveError::Transport(says)),
        }
    }

    /// Nobody knows whether the entry on its way has become the head. It stays noted, and the next look finds out.
    fn open_question(&self, step: HeadStep) -> DriveError {
        match step {
            HeadStep::Refused(why) => self.alarmed(Alarm::Refused(why)),
            HeadStep::NotKnown(why) => DriveError::Transport(format!("whether the change has arrived is not known: {why}")),
            HeadStep::NoneYet(_)
            | HeadStep::Same(_)
            | HeadStep::Forward { .. }
            | HeadStep::Ahead { .. }
            | HeadStep::Merge { .. }
            | HeadStep::Restored { .. }
            | HeadStep::OursFell { .. }
            | HeadStep::NotShown { .. }
            | HeadStep::OnAnotherHistory { .. } => DriveError::Transport(String::from("whether the change has arrived is not known")),
        }
    }

    fn alarmed(&self, alarm: Alarm) -> DriveError {
        self.standing().alarm = Some(alarm);
        DriveError::Protocol(match alarm {
            Alarm::Refused(why) => format!("the storage shows a state that is not to be believed: {why}"),
            Alarm::Behind { shown, named } => {
                format!("the storage shows entry {shown}, and the member list of the space names entry {named}")
            }
            Alarm::NoteLost => String::from("the note of what this device has seen in this space is gone"),
            Alarm::UpdateNeeded => String::from("a newer version of this program has written into the space"),
            Alarm::MayNotWrite => String::from("this device may not write in this space any more"),
        })
    }

    fn may_write(&self) {
        let mut standing = self.standing();
        if standing.alarm == Some(Alarm::MayNotWrite) {
            standing.alarm = None;
        }
    }

    /// The index has to read the manifest again before it tries once more.
    fn come_second(&self, turn: &mut Turn) -> DriveError {
        turn.again += 1;
        turn.shown = None;
        second()
    }

    // ---- what the program above asks ----

    /// Looks at the head for the index, which asks this before it reads the manifest.
    pub(super) fn asked_for_restores(&self) -> Option<RestoreNotice> {
        let mut turn = self.turn();
        let looked = self.look(&mut turn);
        turn.looked = Some((Instant::now(), looked));
        drop(turn);
        self.restore_notice()
    }

    pub(super) fn restore_notice(&self) -> Option<RestoreNotice> {
        self.standing().left.map(|(_, epoch)| RestoreNotice {
            epoch,
            ..RestoreNotice::default()
        })
    }

    pub(super) fn standing_now(&self) -> Standing {
        *self.standing()
    }

    /// Begins with the space as on the first day. What this device has is compared with the drive, and nothing of it counts as deleted.
    pub(super) fn begin_anew(&self) -> Result<(), DriveError> {
        let mut turn = self.turn();
        block_on(self.client.join(self.space, None))?.map_err(|why| self.failed(why))?;
        let mut note = turn.note.clone();
        note.leave(Left::BeganAnew, now_unix());
        note.stand_on(None, None);
        self.file.write(&note)?;
        *self.standing() = Standing {
            left: left_of(&note),
            alarm: None,
        };
        turn.note = note;
        turn.kept = Kept::Known;
        turn.shown = None;
        turn.tried = None;
        turn.looked = None;
        Ok(())
    }

    /// Looks at the head, and says how far this device has read and checked the log of the space.
    ///
    /// # Errors
    ///
    /// As [`SpaceLog::version`].
    pub(super) fn read_up_to(&self) -> Result<UpTo, DriveError> {
        let mut turn = self.turn();
        self.look(&mut turn)?;
        let newest = shown(&turn)?.base.entry();
        Ok(newest.map_or(UpTo::Nothing, |entry| UpTo::Entry(entry.entry().point)))
    }

    // ---- small things ----

    /// The packs that are new in the manifest. This device has stored them just now.
    fn added(&self, live: &[LivePack], next: &[PackRef]) -> Result<Vec<LivePack>, DriveError> {
        let is_live = |name: &str| live.iter().any(|pack| pack.name.0 == name);
        if live.iter().any(|pack| !next.iter().any(|next| next.name == pack.name.0)) {
            return Err(cannot("a manifest without a pack that the drive needs"));
        }
        let waiting = self.waiting();
        let stored = |key: &str| waiting.stored.get(key).cloned();
        let new = next.iter().filter(|pack| !is_live(&pack.name)).map(|pack| {
            let data = stored(&keys::pack(&pack.name));
            let index = stored(&keys::idx(&pack.name));
            let (Some((data, pack_size)), Some((index, idx_size))) = (data, index) else {
                return Err(cannot("a pack that this device did not store"));
            };
            Ok(LivePack {
                name: Hex(pack.name.clone()),
                data,
                index,
                pack_size,
                idx_size,
                number: 0,
            })
        });
        new.collect()
    }

    /// What the next head has to name: the files that went up, and the new packs of the index.
    fn needs(&self, added: &[LivePack]) -> Vec<Named> {
        let packs: BTreeSet<String> = added
            .iter()
            .flat_map(|pack| [keys::pack(&pack.name.0), keys::idx(&pack.name.0)])
            .collect();
        let waiting = self.waiting();
        let needed = |key: &String| packs.contains(key) || !key.starts_with(keys::WAL_DIR);
        let needs = waiting.needs.iter().filter(|(key, _)| needed(key));
        needs.flat_map(|(_, pieces)| pieces.iter().cloned()).collect()
    }

    /// A head names these objects now.
    fn are_named(&self, named: &[Named]) {
        self.waiting().are_named(named);
    }

    /// The storage does not have these objects any more ([`Waiting::are_gone`]).
    fn are_gone(&self, names: &[ObjectName]) {
        self.waiting().are_gone(names);
    }

    fn sealed<T: Serialize>(&self, key: &str, value: &T) -> Result<Vec<u8>, DriveError> {
        let plain = serde_json::to_vec(value).map_err(|why| DriveError::Io(why.to_string()))?;
        self.key
            .seal(key.as_bytes(), &plain)
            .map_err(|why| DriveError::Io(why.to_string()))
    }

    fn opened<T: DeserializeOwned>(&self, key: &str, sealed: &[u8]) -> Result<T, DriveError> {
        let corrupt = |reason: String| DriveError::Corrupt {
            key: key.to_string(),
            reason,
        };
        let plain = self.key.open(key.as_bytes(), sealed).map_err(|why| corrupt(why.to_string()))?;
        serde_json::from_slice(&plain).map_err(|why| corrupt(why.to_string()))
    }

    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Held for a moment only, never during a request.
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Held for a moment only, never during a request.
    fn standing(&self) -> MutexGuard<'_, Standing> {
        self.standing.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a change of files says about the versions of the files. The one place that names it.
const fn kind() -> Kind {
    Kind::Change(Versions::None)
}

/// The commit after a log entry of the index.
fn root_after(before: FilesRoot, entry: &LogEntry) -> Result<FilesRoot, DriveError> {
    let mut root = before;
    for update in &entry.updates {
        let new = update.new.as_ref().filter(|_| update.name == MAIN);
        let new = new.and_then(|new| Hex(new.clone()).exactly());
        let new = FilesRoot::from_bytes(new.ok_or_else(|| cannot("another branch than the one of the files"))?);
        let old = match &update.old {
            None => Some(NO_COMMIT),
            Some(old) => Hex(old.clone()).exactly().map(FilesRoot::from_bytes),
        };
        if old != Some(root) {
            return Err(cannot("a change that was made on top of another state"));
        }
        root = new;
    }
    Ok(root)
}

/// The name of a manifest, and with it of the state that it shows.
fn version(number: u64, entry: Option<&EntryRef>, note: &Note, again: u64) -> String {
    let mut hash = entry.map_or_else(|| String::from("none"), |entry| Hex::of(entry.hash().as_bytes()).0);
    hash.truncate(16);
    format!("{number}-{hash}-{}-{again}", note.left)
}

fn pack_ref(pack: &LivePack) -> PackRef {
    PackRef {
        name: pack.name.0.clone(),
        // The index does not decide anything by it, and an entry does not say it.
        objects: 0,
        pack_size: pack.pack_size,
        idx_size: pack.idx_size,
        seq: pack.number,
    }
}

fn left_of(note: &Note) -> Option<(Left, u64)> {
    note.why.map(|why| (why, note.left))
}

fn shown(turn: &Turn) -> Result<&Shown, DriveError> {
    turn.shown
        .as_ref()
        .ok_or_else(|| DriveError::Transport(String::from("the head of the space was not read yet")))
}

fn second() -> DriveError {
    DriveError::Conflict {
        key: keys::MANIFEST.to_string(),
    }
}

fn lost() -> DriveError {
    DriveError::Transport(String::from("the storage has lost a part of what went up, so it goes up once more"))
}

fn cannot(what: &str) -> DriveError {
    DriveError::Unsupported(format!("a drive in a space does not take {what}"))
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;

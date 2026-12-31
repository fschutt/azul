//! What a computer does that somebody else has taken out of the account.
//!
//! Example: Anna's laptop is stolen. On her phone she takes it out and ticks "erase it too". The next time that the laptop is online, a server says
//! that it is out and shows the signed order. The laptop checks it and erases itself:
//!
//! | step | what |
//! |---|---|
//! | 1 | The keys go at once. Then it seals what exists only there to the key of Anna, into one file ([`closed_file`](super::closed_file)). |
//! | 2 | For a minute it shows who ordered it and when. "This is wrong" leads to a new approval, not to a stop: the keys are gone already. |
//! | 3 | It deletes the files that are proven to be in the storage. What the first step could not seal, for want of room, is sealed now. |
//!
//! The closed file stays. Anna sees "3 changes exist only there" on the laptop, and when she gets it back, she lets it in as a new device and brings
//! them back ([`ThisDevice::brings_back`]).
//!
//! | the order | what the computer does |
//! |---|---|
//! | no proof, or no server answers | nothing. A server that somebody broke into can say "you are out" to every computer |
//! | the device was taken out, "erase it too", and a person said so with a passkey that this computer knows | it erases itself |
//! | the same without such a passkey | it erases itself a day later, when a server shows the order again. Somebody can stop it until then |
//! | the device was taken out without "erase it too", or the person was removed or locked out, or the account was deleted | it keeps everything, closed |
//!
//! The day begins when this computer has checked the order for the first time, and its own clock counts it. The time in the order says nothing: a server
//! that somebody broke into would name an old one.
//!
//! What a file is that is "in the storage": the sync has sent it or fetched it, and since then nobody has written to it; or another file with the same
//! content is there. Everything else is sealed, a picture in a folder that the sync leaves out just as well. Links, other disks in the folder and
//! files that cannot be read stay as they are, and [`Files::left`] counts them. No file outside the folders of [`FolderHere`] is touched.
//!
//! The power can go off at any moment. What was done stands in `note.json`, and the next start goes on with it ([`erasing`]). Every part of a step can
//! be done twice.
//!
//! What this does not do: it does not overwrite the sectors of a disk, and it does not find what another program has copied. The app forgets its own
//! windows, caches and list of folders when it gets [`TakenOutNow::Erased`].

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_client::{
    first::{AccountAddress, AzlinText},
    proof::{Disk, OrderedBy, Out, What},
};
use azlin_keys::strong::StrongPublic;
use azlin_seams::{DeviceId, MemberId, Stamp};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    closed_file::{keeps_names, ClosedFile, Of},
    fault::Fault,
    folder::{here, Account, AccountFolder, Here, IsOf, Starts},
    sweep::{opens, Folder, Pass},
    this_device::ThisDevice,
};
use crate::{
    lock::{HeldLock, LockDir},
    state::{create_private_dir, read_json, write_atomic, write_json},
    sync::clock::{ClockRecord, TrustedClock},
    vault::{TokenVault, VaultState},
};

const NOTE: &str = "note.json";
const PERSON: &str = "person-key";
const CLOSED: &str = "closed";
const LOCKS: &str = "locks";
const LOCK: &str = "erase";

/// The form of `note.json`.
const FORM: u32 = 1;

/// How long one program waits for another one that erases.
const OTHER_ERASES: Duration = Duration::from_secs(10);

const A_DAY: i64 = 86_400;
const A_MINUTE: i64 = 60;

/// A folder of this computer that shows files of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderHere {
    /// The folder itself. Everything below it belongs to the account.
    pub root: PathBuf,
    /// Where its sync keeps what it knows of the files ([`SyncSession`](crate::sync::session::SyncSession)). `None`: nothing was ever synced there, so
    /// everything in it exists only here.
    pub state: Option<PathBuf>,
}

/// What became of the files of a computer that erases itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    /// So many exist only on this computer and lie in the closed file. Files that no sync ever sends are in it too, and are not counted, for example
    /// the ones that the system writes beside pictures.
    pub only_here: u64,
    /// So many were not touched, because they could not be sealed: this computer never had the key of its person, a file cannot be read, or it is a
    /// link. A folder that is not there, because its disk is not connected, counts as one.
    pub left: u64,
}

/// What a computer does now that was taken out. The window says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakenOutNow {
    /// It is closed and keeps its files and its keys. It asks again when it starts the next time: whoever was locked out can be let in again.
    Closed(Out),
    /// It is closed. After so many seconds it asks once more, and erases itself when a server still shows the order.
    ErasesAfter {
        by: OrderedBy,
        ordered: Stamp,
        seconds: u64,
    },
    /// The keys are gone. For a minute the window shows who ordered it and when, and then it calls [`erasing`] again.
    Shows {
        by: OrderedBy,
        ordered: Stamp,
        files: Files,
    },
    /// Everything is gone but the closed file. The window says it once.
    Erased {
        by: OrderedBy,
        ordered: Stamp,
        files: Files,
    },
}

/// A closed file on this computer, with what the window says about it: "Anna's laptop is erased. 3 changes exist only there."
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedHere {
    pub account: AccountAddress,
    /// Whose files are in it. Only this person can open it.
    pub member: MemberId,
    pub by: OrderedBy,
    pub ordered: Stamp,
    pub files: Files,
}

/// The closed files on this computer. They stay until their person brings them back or throws them away.
///
/// # Errors
///
/// The folder cannot be read.
pub fn closed_files(folder: &AccountFolder) -> Result<Vec<ClosedHere>, Fault> {
    let kept = kept(folder)?;
    Ok(kept.into_iter().map(|one| one.says).collect())
}

/// Where such a file is.
pub(super) struct Kept {
    dir: PathBuf,
    pub(super) of: Of,
    pub(super) says: ClosedHere,
}

impl Kept {
    pub(super) fn file(&self) -> PathBuf {
        self.dir.join(CLOSED)
    }

    /// Nobody needs it any more.
    pub(super) fn goes(self) -> Result<(), Fault> {
        removes(&self.dir)
    }
}

pub(super) fn kept(folder: &AccountFolder) -> Result<Vec<Kept>, Fault> {
    if !folder.erased().exists() {
        return Ok(Vec::new());
    }
    let mut kept = Vec::new();
    for (dir, note) in notes(folder)? {
        match note.step {
            Step::Done if dir.join(CLOSED).exists() => {}
            Step::Done
            | Step::Waits
            | Step::KeysGo
            | Step::Seals
            | Step::Shows { .. }
            | Step::Deletes => continue,
        }
        let whose = note.whose()?;
        kept.push(Kept {
            dir,
            of: whose.of(),
            says: ClosedHere {
                account: whose.address,
                member: whose.member,
                by: whose.by,
                ordered: Stamp::from_secs(note.ordered),
                files: note.files,
            },
        });
    }
    Ok(kept)
}

/// Asks what a computer has to do that heard [`Fault::SignedOut`] when it started, and does it. `folders` are all folders that show files of this
/// account, and no program may have one of them open.
///
/// A program that hears it while it runs calls [`ThisDevice::obeys_its_end`]: that one has read the log of the account and knows the passkeys. This one
/// has read nothing, so an order to erase waits a day.
///
/// # Errors
///
/// No server answers, or none has a proof ([`Fault::NotConfirmed`]). Nothing was changed then. Or the keychain or the disk refuses something: what was
/// begun goes on with the next call.
pub fn taken_out(
    folder: &AccountFolder,
    starts: &Starts,
    folders: &[FolderHere],
) -> Result<TakenOutNow, Fault> {
    if let Some(now) = erasing(folder)? {
        return Ok(now);
    }
    let account = is_in(folder)?;
    ThisDevice::start(folder, &account.address, starts)?.obeys_its_end(folders)
}

fn is_in(folder: &AccountFolder) -> Result<Account, Fault> {
    match here(folder)? {
        Here::In(account) => Ok(account),
        Here::Nobody => Err(Fault::NoAccount),
        Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) => {
            Err(Fault::HalfOpened)
        }
    }
}

/// Goes on with erasing, when this computer has begun it. A program calls this first when it starts, before [`here`]: once the keys are gone, the
/// folder of the account belongs to nobody. `None`: nothing is erased here.
///
/// # Errors
///
/// The keychain or the disk refuses something. The next call goes on.
pub fn erasing(folder: &AccountFolder) -> Result<Option<TakenOutNow>, Fault> {
    erasing_at(folder, crate::now())
}

fn erasing_at(folder: &AccountFolder, now: i64) -> Result<Option<TakenOutNow>, Fault> {
    if !folder.erased().exists() {
        return Ok(None);
    }
    let _alone = alone(folder)?;
    for (dir, note) in notes(folder)? {
        match note.step {
            Step::Waits | Step::Done => {}
            Step::KeysGo | Step::Seals | Step::Shows { .. } | Step::Deletes => {
                return Erase { folder, dir, note }.goes_on(now).map(Some);
            }
        }
    }
    Ok(None)
}

impl ThisDevice {
    /// Asks a server for the order that has taken this computer out, checks it, and does what it says ([`TakenOutNow`]). `folders` are all folders
    /// that show files of this account, and their syncs are stopped. This device is stopped afterwards in any case.
    ///
    /// # Errors
    ///
    /// As for [`taken_out`].
    pub fn obeys_its_end(&self, folders: &[FolderHere]) -> Result<TakenOutNow, Fault> {
        let shown = self.shown_end();
        self.stop();
        let (account, out) = shown?;
        let whose = (&account, self.id());
        obeys(self.folder(), whose, &out, folders, crate::now())
    }

    fn shown_end(&self) -> Result<(Account, Out), Fault> {
        let account = is_in(self.folder())?;
        let out = self.is_shown_its_end(account.member)?;
        Ok((account, out))
    }
}

/// Does what a checked order says, at the time `now` of the clock of this computer.
fn obeys(
    folder: &AccountFolder,
    (account, device): (&Account, DeviceId),
    out: &Out,
    folders: &[FolderHere],
    now: i64,
) -> Result<TakenOutNow, Fault> {
    create_private_dir(&folder.erased()).map_err(computer)?;
    let _alone = alone(folder)?;
    let dir = folder.erased().join(device.to_string());
    let waits = match out.what {
        What::Device { disk: Disk::Erase } => 0,
        What::Device {
            disk: Disk::EraseInADay,
        } => A_DAY,
        What::Device { disk: Disk::Keep } | What::Member | What::Suspended | What::Account => {
            // An order to erase was stopped, or another one has come after it.
            removes(&dir)?;
            return Ok(TakenOutNow::Closed(*out));
        }
    };
    let entry = Entry::of(out);
    let mut note = match read_json::<Note>(&dir.join(NOTE))? {
        Some(note) if note.entry == entry => note,
        // Another order has a day of its own.
        Some(_) | None => Note::new(account, device, out, entry),
    };
    note.watched += TrustedClock::look(&mut note.clock, now, 0).watched_secs();
    let left = waits - note.watched;
    if left > 0 {
        note.write(&dir)?;
        return Ok(TakenOutNow::ErasesAfter {
            by: out.by,
            ordered: out.at,
            seconds: left.unsigned_abs(),
        });
    }
    note.places = places(folders);
    note.step = Step::KeysGo;
    create_private_dir(&dir).map_err(computer)?;
    // The keys go with the folder of the account, and this one is needed afterwards.
    if let Some(person) = folder.person_key() {
        write_atomic(&dir.join(PERSON), &person.to_bytes(), true).map_err(computer)?;
    }
    note.write(&dir)?;
    let erased = folder.erased();
    for above in [Some(erased.as_path()), erased.parent()] {
        above.map_or(Ok(()), keeps_names).map_err(computer)?;
    }
    Erase { folder, dir, note }.goes_on(now)
}

pub(super) fn computer(why: impl std::fmt::Display) -> Fault {
    Fault::Computer(why.to_string())
}

/// Two programs never erase at the same time, and none brings a file back meanwhile.
pub(super) fn alone(folder: &AccountFolder) -> Result<HeldLock, Fault> {
    let locks = LockDir::new(folder.erased().join(LOCKS));
    locks.lock(LOCK, OTHER_ERASES).map_err(|why| {
        if why.is_busy() {
            Fault::Busy
        } else {
            computer(why)
        }
    })
}

/// Every computer that was taken out in this folder, one after the other, with what stands about it.
fn notes(folder: &AccountFolder) -> Result<Vec<(PathBuf, Note)>, Fault> {
    let mut notes = Vec::new();
    for entry in std::fs::read_dir(folder.erased()).map_err(computer)? {
        let dir = entry.map_err(computer)?.path();
        if !dir.is_dir() {
            continue;
        }
        if let Some(note) = read_json::<Note>(&dir.join(NOTE))? {
            notes.push((dir, note));
        }
    }
    Ok(notes)
}

/// Deletes what is kept about one computer.
fn removes(dir: &Path) -> Result<(), Fault> {
    match std::fs::remove_dir_all(dir) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(computer(why)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// How far this computer has come. Each step can be done a second time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// The order was checked, and a day has to go by.
    Waits,
    KeysGo,
    Seals,
    /// The person can read who ordered it, since this time.
    Shows {
        since: i64,
    },
    Deletes,
    /// Only the closed file is left.
    Done,
}

/// The entry of the log that has taken this computer out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    number: u64,
    hash: String,
}

impl Entry {
    fn of(out: &Out) -> Entry {
        Entry {
            number: out.entry.seq.get(),
            hash: out.entry.hash.to_string(),
        }
    }
}

/// Who ordered it, in the note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum By {
    Member(String),
    WayBack,
    Service,
}

/// A folder with files of the account, in the note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    /// The name under which its files stand in the closed file.
    name: String,
    root: PathBuf,
    state: Option<PathBuf>,
}

/// What stands in `note.json`. No name of a file and no key is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    form: u32,
    /// The line of the storage with the number of the account.
    line: String,
    device: String,
    member: String,
    entry: Entry,
    by: By,
    /// When it was ordered, by the clock of whoever ordered it: for the window alone.
    ordered: u64,
    clock: ClockRecord,
    /// So many seconds of the day have gone by on this computer.
    watched: i64,
    places: Vec<Place>,
    step: Step,
    files: Files,
}

impl Note {
    fn new(account: &Account, device: DeviceId, out: &Out, entry: Entry) -> Note {
        Note {
            form: FORM,
            line: account.address.to_string(),
            device: device.to_string(),
            member: account.member.to_string(),
            entry,
            by: match out.by {
                OrderedBy::Member(member) => By::Member(member.to_string()),
                OrderedBy::WayBack => By::WayBack,
                OrderedBy::Service => By::Service,
            },
            ordered: out.at.as_secs(),
            clock: ClockRecord::default(),
            watched: 0,
            places: Vec::new(),
            step: Step::Waits,
            files: Files::default(),
        }
    }

    fn write(&self, dir: &Path) -> Result<(), Fault> {
        Ok(write_json(&dir.join(NOTE), self, true)?)
    }

    fn whose(&self) -> Result<Whose, Fault> {
        let odd = || computer("the note about erasing was written by another version");
        let AzlinText::Account(address) = AzlinText::read(&self.line).map_err(|_| odd())? else {
            return Err(odd());
        };
        if self.form != FORM {
            return Err(odd());
        }
        Ok(Whose {
            address,
            device: self.device.parse().map_err(|_| odd())?,
            member: self.member.parse().map_err(|_| odd())?,
            by: match &self.by {
                By::Member(member) => OrderedBy::Member(member.parse().map_err(|_| odd())?),
                By::WayBack => OrderedBy::WayBack,
                By::Service => OrderedBy::Service,
            },
        })
    }
}

/// Whom a note is about, and who gave the order.
struct Whose {
    address: AccountAddress,
    device: DeviceId,
    member: MemberId,
    by: OrderedBy,
}

impl Whose {
    fn of(&self) -> Of {
        Of {
            account: self.address.account,
            device: self.device,
        }
    }
}

/// The folders with a name each: `Drive`, and for another folder of that name `Drive (2)`.
fn places(folders: &[FolderHere]) -> Vec<Place> {
    let mut names = BTreeMap::new();
    let named = folders.iter().map(|folder| {
        let name = folder.root.file_name().and_then(|name| name.to_str());
        let name = name.unwrap_or("Files").to_string();
        let same = names.entry(name.to_lowercase()).or_insert(0_u32);
        *same += 1;
        Place {
            name: match *same {
                1 => name,
                n => format!("{name} ({n})"),
            },
            root: folder.root.clone(),
            state: folder.state.clone(),
        }
    });
    named.collect()
}

/// A computer that erases itself.
struct Erase<'a> {
    folder: &'a AccountFolder,
    /// Where the note and the closed file are.
    dir: PathBuf,
    note: Note,
}

impl Erase<'_> {
    /// Goes on until somebody has to read something, or until it is done.
    fn goes_on(mut self, now: i64) -> Result<TakenOutNow, Fault> {
        let whose = self.note.whose()?;
        let (by, ordered) = (whose.by, Stamp::from_secs(self.note.ordered));
        loop {
            match self.note.step {
                Step::Waits => {
                    return Ok(TakenOutNow::ErasesAfter {
                        by,
                        ordered,
                        seconds: (A_DAY - self.note.watched).max(0).unsigned_abs(),
                    })
                }
                Step::KeysGo => {
                    self.keys_go(&whose)?;
                    self.comes_to(Step::Seals)?;
                }
                Step::Seals => {
                    self.sweeps(&whose, Pass::Seals)?;
                    self.comes_to(Step::Shows { since: now })?;
                }
                // A clock that was set back or far ahead does not make the minute longer.
                Step::Shows { since } if (0..A_MINUTE).contains(&(now - since)) => {
                    return Ok(TakenOutNow::Shows {
                        by,
                        ordered,
                        files: self.note.files,
                    })
                }
                Step::Shows { .. } => self.comes_to(Step::Deletes)?,
                Step::Deletes => {
                    self.sweeps(&whose, Pass::Deletes)?;
                    if self.note.files.left > 0 {
                        // Now there is room for what did not fit on the disk before.
                        self.sweeps(&whose, Pass::Deletes)?;
                    }
                    self.comes_to(Step::Done)?;
                }
                Step::Done => {
                    let files = self.note.files;
                    self.leaves_only_the_closed_file(&whose)?;
                    return Ok(TakenOutNow::Erased { by, ordered, files });
                }
            }
        }
    }

    fn comes_to(&mut self, step: Step) -> Result<(), Fault> {
        self.note.step = step;
        self.note.write(&self.dir)
    }

    /// The closed file. `None`: this computer never had the key of its person.
    fn closed(&self, whose: &Whose) -> Result<Option<ClosedFile>, Fault> {
        let person = match std::fs::read(self.dir.join(PERSON)) {
            Ok(bytes) => StrongPublic::from_bytes(&bytes).ok(),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => None,
            Err(why) => return Err(computer(why)),
        };
        let open = |person: StrongPublic| {
            ClosedFile::open(&self.dir.join(CLOSED), person.kem, whose.of()).map_err(computer)
        };
        person.map(open).transpose()
    }

    /// The keys of this computer go, and with them everything that it knows of the account. What was paid for the account is sealed before that,
    /// because it can lie here alone.
    fn keys_go(&self, whose: &Whose) -> Result<(), Fault> {
        match self.folder.is_of(&whose.address, whose.device)? {
            IsOf::This => {}
            // They are gone already, and somebody can have come in anew.
            IsOf::Another => return self.folder.finishes_leaving(),
        }
        if let Some(mut closed) = self.closed(whose)? {
            let (_, months) = self.folder.months(&whose.address);
            // A vault that does not open here opens nowhere: its key is only in this keychain, and that has just given another one.
            let months = months.read().unwrap_or_default();
            if months != VaultState::default() {
                let bytes = Zeroizing::new(serde_json::to_vec(&months).map_err(computer)?);
                closed.takes_months(&bytes).map_err(computer)?;
            }
        }
        self.folder.leaves()
    }

    /// Goes through every folder once.
    fn sweeps(&mut self, whose: &Whose, pass: Pass) -> Result<(), Fault> {
        let mut closed = self.closed(whose)?;
        let mut left = 0;
        for (n, place) in self.note.places.iter().enumerate() {
            if self.folder.overlaps(&place.root) {
                // The closed file itself would lie in it.
                left += 1;
                continue;
            }
            let base = self.dir.join(format!("base-{n}.json"));
            let named = (place.root.as_path(), place.name.as_str());
            left += match opens(named, place.state.as_deref(), &base)? {
                Folder::Goes(sweep) => sweep.goes(pass, closed.as_mut()),
                Folder::IsShownAgain => 0,
                Folder::NotThere => 1,
            };
        }
        self.note.files = Files {
            only_here: closed.as_ref().map_or(0, ClosedFile::files),
            left,
        };
        Ok(())
    }

    /// The names of the files that the storage has go too. Without a closed file the note goes with them.
    fn leaves_only_the_closed_file(&self, whose: &Whose) -> Result<(), Fault> {
        let closed = self.closed(whose)?;
        if closed.is_none_or(|closed| closed.is_empty()) {
            return removes(&self.dir);
        }
        for n in 0..self.note.places.len() {
            match std::fs::remove_file(self.dir.join(format!("base-{n}.json"))) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => {
                    return Err(computer(why))
                }
                Ok(()) | Err(_) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "taken_out_test.rs"]
mod tests;

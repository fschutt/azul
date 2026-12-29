//! Files that nobody takes in by itself, because their sender may not send here any more: a manager decides.
//!
//! Who sends a file hears that it arrived when it is there before the right to send ends, and such a file is noted
//! in the chain (`uploads`, "When somebody goes"). In a few cases nobody notes it: the program stops between the
//! end and the list; whoever ends it says not to look (`at_once`); a member leaves by itself or takes its own
//! device out; an owner of the account that does not manage the space ends it; another manager looks in that very
//! moment. Nobody can tell such a file from one that was sent long after the end. So no program takes it in, and
//! it is not lost: a manager's device puts its box aside, into `h/`, and a manager takes it in or refuses it.
//!
//! What a held file says of who sent it holds: its proof was checked. **When** it was sent and what is in it is the
//! word of the sender, who may be out for a year, or be whoever has a stolen device. For a file through a link the
//! name is that of the member who made the link; anybody who has the link may have sent it.
//!
//! A file through a link that somebody had ended is held as well ([`Why::LinkHadEnded`]). Mostly its visitor was told that the link had ended. But where the
//! folder is a synced one a file can arrive after the end that was sent before it, and whoever ends a link may leave a file out of the list.
//!
//! A held file never replaces another one. One that a manager took in or refused does not come back: the chain says so (`uploads`).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::PoisonError,
};

use azul_crypto::hash::blake3_256;
use azul_storage::DriveError;

use crate::{
    chain::Chain,
    space::{Ready, Role, Space},
    uploads::{self, Opened, Sent, Standing, BOXES},
    util::{conflict, create, denied, hex, missing, of_the_drive, Result},
};

/// The folder of the boxes that a manager decides about.
const HELD: &str = "h/";
/// The most files one call lists.
pub const HELD_MAX: usize = 1_000;

/// A file that was sent and that a manager decides about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldFile {
    /// What [`Space::take_held`] and [`Space::refuse_held`] take. It names this very file: another one in its
    /// place has another id.
    pub id: String,
    /// Where the sender wanted it.
    pub path: String,
    /// Its size.
    pub size: u64,
    /// When it was sent, as the sender says, in seconds since 1970.
    pub at: u64,
    /// The member who sent it, or who made the link it came through.
    pub by: String,
    /// The id of the link it came through.
    pub link: Option<String>,
    /// Why it is not in the space.
    pub why: Why,
}

/// Why a file that was sent is not in the space by itself, as of now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// Whoever sent it, or made the link it came through, could not send files here any more when it was looked at, and no manager noted that it was there before.
    SenderMayNotSend,
    /// The link it came through had ended, and whoever ended it did not name this file among those that were there.
    LinkHadEnded,
}

/// The boxes that were looked at, by where they lie.
pub(crate) type Looked = BTreeMap<String, Seen>;

/// What a box is for good. It is not read again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    File(HeldFile),
    /// No file of anybody who ever sent one here.
    Rubbish,
}

/// What one look at a box gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    Seen(Seen),
    /// It was not opened: it is gone, or this device has no key for it at the moment. The next call looks at it again.
    Later,
}

impl Look {
    /// The error is one of the drive: then nobody knows what the other boxes are either.
    pub(crate) fn of(result: Result<Look>) -> Result<Look> {
        match result {
            Err(e) if of_the_drive(&e) => Err(e),
            Err(DriveError::NotArrived { .. } | DriveError::Locked { .. } | DriveError::KeyRefused { .. }) => Ok(Look::Later),
            Err(_) => Ok(Look::Seen(Seen::Rubbish)),
            Ok(look) => Ok(look),
        }
    }
}

/// Where a box of an upload lies when it is held.
pub(crate) fn place_of(upload: &str) -> Option<String> {
    upload.strip_prefix(BOXES).map(|name| format!("{HELD}{name}"))
}

/// Puts the box `name` aside. Whoever calls it deletes the upload then.
pub(crate) fn hold(space: &Space, name: &str, sealed: &[u8]) -> Result<()> {
    let at = format!("{HELD}{name}.box");
    if create(space.bucket.as_ref(), &at, sealed)? || uploads::read_box(space, &at)?.is_some_and(|there| there == sealed) {
        Ok(())
    } else {
        Err(conflict("a file that is held"))
    }
}

fn id_of(name: &str, sealed: &[u8]) -> String {
    format!("{name}-{}", hex(&blake3_256(sealed)))
}

/// Opens a box that is held. The file is one that a manager decides about when its proof holds.
fn open(space: &Space, ready: &Ready, name: &str, sealed: &[u8]) -> Result<(Opened, Sent, Why)> {
    let opened = uploads::open(space, ready, name, sealed)?;
    let sent = uploads::sent(space, ready, &upload_of(name), &[], &opened)?;
    let why = match sent.standing {
        Standing::Waits(why) => why,
        // A file that was put aside stays one to decide about, also when its sender may send again.
        Standing::Counts => Why::SenderMayNotSend,
        Standing::OfNobody => return Err(denied("nobody who ever sent files here sent this one")),
    };
    Ok((opened, sent, why))
}

/// Where the box `name` lay before it was held.
fn upload_of(name: &str) -> String {
    format!("{BOXES}{name}.box")
}

impl Space {
    /// The space for a manager who decides about files that are held.
    fn decides(&self) -> Result<Ready> {
        let ready = self.ready_to_write("a viewer decides about no files")?;
        if ready.role == Role::Manager {
            Ok(ready)
        } else {
            Err(denied("only a manager decides about files that are held"))
        }
    }

    /// The files that a manager decides about, at most [`HELD_MAX`]: they were sent to the space and are not in it, and [`HeldFile::why`] says why. Who sent one
    /// is certain. When, and whether it is what it seems, is not: ask that person before you
    /// take one in.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not manage the space.
    pub fn held_files(&self) -> Result<Vec<HeldFile>> {
        let ready = self.decides()?;
        // What may be taken in is taken in first, and what is held is put aside.
        uploads::adopt_all(self, &ready)?;
        let there = uploads::boxes_in(self, HELD)?;
        // One that somebody decided about and that was put back is none.
        let is_open = |chain: &Chain, key: &str| uploads::name_of(HELD, key).is_some_and(|name| !chain.is_taken_in(&upload_of(name)));
        let there: BTreeSet<String> = self.with_chain(|chain, _| Ok(there.into_iter().filter(|key| is_open(chain, key)).collect()))?;
        let mut looked = std::mem::take(&mut *self.held.lock().unwrap_or_else(PoisonError::into_inner));
        looked.retain(|key, _| there.contains(key));
        let mut out = Vec::new();
        for key in there {
            let seen = match looked.get(&key) {
                Some(known) => known.clone(),
                None => match Look::of(self.look_at_held(&ready, &key))? {
                    Look::Seen(seen) => seen,
                    Look::Later => continue,
                },
            };
            looked.insert(key, seen.clone());
            match seen {
                Seen::File(file) => out.push(file),
                Seen::Rubbish => {}
            }
        }
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = looked;
        // Whoever has a link that ended can send as many as they like. Those take no place from the others.
        out.sort_by_key(|file| file.why);
        out.truncate(HELD_MAX);
        out.sort_by(|a, b| (&a.path, a.at, &a.id).cmp(&(&b.path, b.at, &b.id)));
        Ok(out)
    }

    fn look_at_held(&self, ready: &Ready, key: &str) -> Result<Look> {
        let Some(name) = uploads::name_of(HELD, key) else { return Ok(Look::Seen(Seen::Rubbish)) };
        let Some(sealed) = uploads::read_box(self, key)? else { return Ok(Look::Later) };
        let (opened, sent, why) = open(self, ready, name, &sealed)?;
        let by = self.with_chain(|_, people| self.svc.name_of(people, &sent.by))?;
        let (id, size, at) = (id_of(name, &sealed), opened.note.size, opened.note.at);
        Ok(Look::Seen(Seen::File(HeldFile { id, path: sent.path, size, at, by, link: sent.link, why })))
    }

    /// The box of the held file `id`: where it lies, its name and its bytes. `NotFound` when another one is there.
    fn held_box(&self, id: &str) -> Result<(String, String, Vec<u8>)> {
        let gone = || missing(format!("the held file {id}"));
        let name = id.rsplit_once('-').map(|(name, _)| name).ok_or_else(gone)?;
        let at = format!("{HELD}{name}.box");
        if uploads::name_of(HELD, &at).is_none() || self.with_chain(|chain, _| Ok(chain.is_taken_in(&upload_of(name))))? {
            return Err(gone());
        }
        let sealed = uploads::read_box(self, &at)?.filter(|sealed| id_of(name, sealed) == id);
        if sealed.is_none() {
            // Another file may be there now: look at it again.
            self.held.lock().unwrap_or_else(PoisonError::into_inner).remove(&at);
        }
        Ok((at, name.to_string(), sealed.ok_or_else(gone)?))
    }

    /// Takes the held file `id` into the space and answers the path it got: a name that is taken gets a number,
    /// so it replaces nothing.
    ///
    /// # Errors
    ///
    /// `NotFound` when this file is not held any more, `Denied` for a member that does not manage the space.
    pub fn take_held(&self, id: &str) -> Result<String> {
        let ready = self.decides()?;
        let (at, name, sealed) = self.held_box(id)?;
        let (opened, sent, _) = open(self, &ready, &name, &sealed)?;
        let path = uploads::put(&ready.files, &opened, &sent.path, false)?;
        self.sign_taken_in(&[upload_of(&name)])?;
        uploads::remove(self, &at)?;
        Ok(path)
    }

    /// Deletes the held file `id`. It does not come back.
    ///
    /// # Errors
    ///
    /// As [`Space::take_held`].
    pub fn refuse_held(&self, id: &str) -> Result<()> {
        self.decides()?;
        let (at, name, _) = self.held_box(id)?;
        self.sign_taken_in(&[upload_of(&name)])?;
        uploads::remove(self, &at)
    }
}

#[cfg(test)]
#[path = "held_test.rs"]
mod tests;

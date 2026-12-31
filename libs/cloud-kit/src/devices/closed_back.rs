//! What a computer has sealed before it erased itself comes back to its person ([`taken_out`](super::taken_out)).
//!
//! Example: Anna's laptop was stolen, and three drafts existed only on it. The police find it. She lets it in again as a new device, and it opens the
//! closed file with her key: `Drive/letters/draft.txt` lies in the folder that she has chosen for it.
//!
//! Whoever had the laptop meanwhile can have put a file of his own in the place of the closed one: he needs no secret to seal something to Anna. So
//! what comes out of it is treated like a download:
//!
//! | in the closed file | here |
//! |---|---|
//! | a name that leads out of the folder, or that this system cannot have | the file comes into `Other names` |
//! | `.git` or `.azlin`, with a file that another program obeys | `_.git` and `_.azlin`. The person takes the `_` away when she trusts it |
//! | a name that is taken by a file with other content | `draft (2).txt`. Nothing is written over |
//! | every file | it gets the mark of a download, as the system knows it |

use std::path::Path;

use azlin_client::enroll::NoKeys;
use azlin_keys::strong::StrongKeys;
use azul_storage::{
    beneath::Root,
    ctl::Quiet,
    durable::{publish, ComesFrom, Expect, Mode, Publish, PublishError},
};

use super::{
    closed_file::{Named, Next, Sealed},
    fault::Fault,
    sweep::hash_of,
    taken_out::{alone, computer, kept, Kept},
    this_device::ThisDevice,
};
use crate::{
    period::hex,
    sync::{
        names::{Policy, Protected, Purpose},
        root::unprobed_volume,
    },
    vault::{TokenVault, VaultState},
};

/// So many names are tried for one file: `draft.txt`, `draft (2).txt` and so on.
const NAMES_MOST: u32 = 1000;

/// The folder for files whose name this computer does not take.
const OTHER_NAMES: &str = "Other names";

/// What came back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BroughtBack {
    /// So many files lie in the folder now.
    pub files: u64,
    /// So many parts could not be read or written, for example because the disk is full. As long as there is one, the closed file stays, and the same can
    /// be done again: what is in the folder already does not come a second time.
    pub not_yet: u64,
}

impl ThisDevice {
    /// Brings back what this computer has sealed before it erased itself, into the folder `into`. This is a new device of the same person, so somebody
    /// has let it in anew. A closed file goes when everything out of it is back.
    ///
    /// # Errors
    ///
    /// The keys of the person cannot be read, or the disk refuses something. The closed file is still there then.
    pub fn brings_back(&self, into: &Path) -> Result<BroughtBack, Fault> {
        let mut back = BroughtBack::default();
        let mine = self.closed_ones()?;
        if mine.is_empty() {
            return Ok(back);
        }
        let _alone = alone(self.folder())?;
        let (team, now) = (self.team()?, self.now()?);
        let person = self.person(&team, now)?;
        std::fs::create_dir_all(into).map_err(computer)?;
        let into = Root::open(into).map_err(computer)?;
        for one in mine {
            let keys: Result<Vec<_>, _> = person.iter().map(StrongKeys::from_bundle).collect();
            let keys = keys.map_err(NoKeys::from)?;
            let mut sealed = Sealed::open(&one.file(), one.of, keys).map_err(computer)?;
            let months = |bytes: &[u8]| {
                let months: VaultState = serde_json::from_slice(bytes).map_err(computer)?;
                let (_, here) = self.folder().months(self.address());
                here.join(&months)?;
                Ok(())
            };
            let came = gives_back(&mut sealed, &into, &months)?;
            back.files += came.files;
            back.not_yet += came.not_yet;
            if came.not_yet == 0 {
                one.goes()?;
            }
        }
        Ok(back)
    }

    /// Deletes the closed files of this person here: she does not want back what is in them. Nobody can bring it back after that.
    ///
    /// # Errors
    ///
    /// The disk refuses it.
    pub fn throws_closed_files_away(&self) -> Result<(), Fault> {
        let mine = self.closed_ones()?;
        if mine.is_empty() {
            return Ok(());
        }
        let _alone = alone(self.folder())?;
        mine.into_iter().try_for_each(Kept::goes)
    }

    /// The closed files of this person. Another person of the same account can have used this computer before.
    fn closed_ones(&self) -> Result<Vec<Kept>, Fault> {
        let mut kept = kept(self.folder())?;
        if kept.is_empty() {
            return Ok(kept);
        }
        let member = self.member(&self.team()?.at(self.now()?))?;
        let account = self.address().account;
        kept.retain(|one| one.of.account == account && one.says.member == member);
        Ok(kept)
    }
}

/// Goes through a closed file from its beginning to its end.
fn gives_back(
    sealed: &mut Sealed,
    into: &Root,
    months: &dyn Fn(&[u8]) -> Result<(), Fault>,
) -> Result<BroughtBack, Fault> {
    let mut back = BroughtBack::default();
    loop {
        match sealed.next().map_err(computer)? {
            Next::File(name) => match one_back(sealed, into, &name) {
                Ok(()) => back.files += 1,
                Err(_) => back.not_yet += 1,
            },
            Next::Months(bytes) => match months(&bytes) {
                Ok(()) => {}
                Err(_) => back.not_yet += 1,
            },
            Next::NotOpened => back.not_yet += 1,
            Next::End => return Ok(back),
        }
    }
}

/// Writes one file under its own name, or under another one when that is not possible.
fn one_back(sealed: &mut Sealed, into: &Root, name: &Named) -> Result<(), Fault> {
    // The whole file is read and checked before anything is written.
    let hash = hex(&sealed.hash().map_err(computer)?);
    let policy = Policy::here(unprobed_volume());
    let whole = format!("{}/{}", name.place, name.key);
    let parts = whole.split('/').map(|part| match Protected::kind(part) {
        Some(_) => format!("_{part}"),
        None => part.to_string(),
    });
    let own = parts.collect::<Vec<_>>().join("/");
    let other = format!("{OTHER_NAMES}/{}", policy.leaf_for_text(&whole));
    let done = written(sealed, into, (&policy, &own), &hash);
    done.or_else(|_| written(sealed, into, (&policy, &other), &hash))
}

fn written(
    sealed: &mut Sealed,
    into: &Root,
    (policy, key): (&Policy, &str),
    hash: &str,
) -> Result<(), Fault> {
    for n in 1..=NAMES_MOST {
        let admitted = policy.admit(&numbered(key, n), Purpose::Copy);
        let admitted = admitted.map_err(|refused| computer(refused.why))?;
        let (dir, name) = into.parent_of_new(&admitted).map_err(computer)?;
        match dir.open_read(name) {
            // It came back the last time, and then something else went wrong.
            Ok((there, _)) if hash_of(there).as_deref() == Some(hash) => return Ok(()),
            Err(why) if why.is_not_found() => {}
            Ok(_) | Err(_) => continue,
        }
        let mut body = sealed.body().map_err(computer)?;
        let how = Publish::new(Expect::Absent, Mode::Shared, &Quiet);
        let how = how.that_comes_from(ComesFrom::Elsewhere);
        match publish(&dir, name, &mut body, how) {
            Ok(_) => return Ok(()),
            // Somebody was faster.
            Err(PublishError::Changed) => {}
            Err(why) => return Err(computer(why)),
        }
    }
    Err(computer("no name is free for a file that comes back"))
}

/// `letters/draft.txt` with the number 2 is `letters/draft (2).txt`.
fn numbered(key: &str, n: u32) -> String {
    if n == 1 {
        return key.to_string();
    }
    let (above, name) = match key.rsplit_once('/') {
        Some((above, name)) => (format!("{above}/"), name),
        None => (String::new(), key),
    };
    match name.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => format!("{above}{stem} ({n}).{end}"),
        Some(_) | None => format!("{above}{name} ({n})"),
    }
}

#[cfg(test)]
#[path = "closed_back_test.rs"]
mod tests;

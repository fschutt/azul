//! What a computer keeps of the workspace that it shares: where the space is, which member the person here is, and the state of the signed list as
//! far as it was read ([`crate::team`]). It lies beside `workspace.json` and holds no secret: the keys of the member are in the keyring.
//!
//! `workspace.json` has the state of this file, and what the person here changed since. So it is written first and this file after it: the other
//! way round, a program that stops in between would take what others said for changes that the person here takes back. `Workspace::list_read` says
//! which state it has: when that is not the one of this file, the next start takes the state of this file.

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{replace, Role},
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    team::Team,
    words::{Outcome, Words},
};

/// The file in the folder of the workspace.
pub const FILE: &str = "team.json";
/// The version of its form.
const VERSION: u8 = 1;
/// The most bytes of it that are read.
const MOST_BYTES: u64 = 64 << 20;

/// Where the space is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// A folder that several computers write, on a file server.
    Folder(String),
    /// A drive of the list that AzDrive keeps on this computer, by its id there.
    Drive(String),
}

/// Whether the person at this computer is a member of the shared workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// A member. The name and the role are in the signed list.
    In,
    /// The person has no access to the space at the moment, for example during a lockdown. The copy of the list is kept, because the access can come back,
    /// but the window hides it.
    Closed,
    /// This computer was removed from the account. Its copy of the list is deleted, and it can join again with a new code.
    Out,
}

/// See the head of the module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamFile {
    pub header: Header,
    pub place: Place,
    /// The id of the person here as a member of the space.
    pub member: String,
    /// The account of this computer that shared the workspace or joined it. Another one that signs in here is not this member.
    pub account: String,
    pub state: Team,
    /// When it was read last, in seconds since 1970.
    pub read_at: u64,
    /// This field is required: a file without it is rejected, so that a damaged file does not make anybody a member.
    pub standing: Standing,
    /// What the person here has to know of the changes of the others, and was not told yet: nobody was signed in when they came.
    #[serde(default)]
    pub news: Vec<Words>,
    /// The number of the last entry of this computer's log of rights that the space has (`crate::access::shared`). What is older than the sharing stays
    /// on this computer.
    #[serde(default)]
    pub access_shared: u64,
}

impl TeamFile {
    /// Of a member who has read nothing yet.
    #[must_use]
    pub fn new(place: Place, member: &str, account: &str) -> TeamFile {
        TeamFile { header: Header::plain(RecordKind::File, VERSION), place, member: member.to_string(), account: account.to_string(), state: Team::default(), read_at: 0, standing: Standing::In, news: Vec::new(), access_shared: 0 }
    }

    /// The person here, as the signed list says: the address (empty for the one who made the space and is no person of it) and the role.
    #[must_use]
    pub fn me(&self) -> Option<(String, Role)> {
        match self.standing {
            Standing::In => self.state.person_of(&self.member),
            Standing::Closed | Standing::Out => None,
        }
    }
}

/// The file in `dir`; `None` for a workspace that is not shared.
///
/// # Errors
///
/// `azworkspace-team-not-read` when it is there and cannot be read, or is of a newer version. It stays as it is, and nothing is changed: without it the
/// workspace would be one that this computer alone decides about.
pub fn load(dir: &Path) -> Outcome<Option<TeamFile>> {
    let path = dir.join(FILE);
    let failed = || Words::new("azworkspace-team-not-read").arg("path", path.display());
    match fs::metadata(&path) {
        Ok(found) if found.len() <= MOST_BYTES => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(failed()),
    }
    let file: TeamFile = fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).ok_or_else(failed)?;
    file.header.accepted(RecordKind::File, VERSION, &[SUITE_PLAIN]).map_err(|_| failed())?;
    Ok(Some(file))
}

/// Writes it, after the workspace that has its state.
///
/// # Errors
///
/// `azworkspace-model-save-failed` when it cannot be written.
pub fn save(dir: &Path, file: &TeamFile) -> Outcome<()> {
    let failed = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
    let bytes = serde_json::to_vec(file).map_err(|_| failed())?;
    replace(dir, FILE, &bytes).map_err(|_| failed())
}

/// Takes it away: from now on the workspace is one that this computer alone decides about.
///
/// # Errors
///
/// `azworkspace-model-save-failed` when it stays.
pub fn forget(dir: &Path) -> Outcome<()> {
    match fs::remove_file(dir.join(FILE)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Words::new("azworkspace-model-save-failed").arg("path", dir.display())),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
#[path = "team_file_test.rs"]
mod tests;

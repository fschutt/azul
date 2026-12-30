//! Where an account keeps what was paid for it: orders that are not settled, months that wait for their turn, and the numbers of the months
//! that the account got.
//!
//! | where | why |
//! |---|---|
//! | the folder of the account on this computer, sealed with a key in the keychain | an order is placed before there is an account |
//! | a file in the first space of the account | every computer of the person goes on with it, and it is there when this one is lost |
//!
//! Example: Anna pays for a year on her laptop. The site signs a month at a time, so in March there is one to fetch. She has not opened the
//! laptop since January, and her phone fetches it.
//!
//! Both only grow ([`VaultState::join`]), so two computers that write at the same time lose nothing.

use std::sync::Arc;

use azul_storage::{Drive, DriveError, Limit, Precondition};

use super::{fault::Fault, folder::AccountFolder, this_device::ThisDevice};
use crate::{
    error::{CloudError, CloudResult},
    vault::{DriveTokens, TokenVault, VaultState},
};
use azlin_client::first::AccountAddress;

/// The file in the first space, among those of the drive itself. A sync and a link leave out everything there.
const FILE: &str = ".azlin/period/v1";

/// The most that is read of it. A month has some hundred bytes.
const FILE_MOST: u64 = 16 << 20;

/// How often a write that lost to another computer reads again.
const RACES: usize = 8;

/// The file in the first space of an account. The drive seals it like every other file.
struct InTheSpace {
    files: Arc<dyn Drive>,
}

impl InTheSpace {
    /// What is there, and the tag for the next write. `None`: there is no file yet.
    fn fetch(&self) -> CloudResult<(VaultState, Option<String>)> {
        let info = match self.files.head(FILE) {
            Ok(info) => info,
            Err(DriveError::NotFound { .. }) => return Ok((VaultState::default(), None)),
            Err(why) => return Err(why.into()),
        };
        let tag = info
            .etag
            .ok_or_else(|| CloudError::failed("the drive names no version of what was paid for"))?;
        let limit = Limit::as_the_head_said("what was paid for", info.size, FILE_MOST);
        let bytes = match self.files.get_limited(FILE, limit) {
            Ok(bytes) => bytes,
            // Deleted since: the next write makes it again.
            Err(DriveError::NotFound { .. }) => return Ok((VaultState::default(), None)),
            Err(why) => return Err(why.into()),
        };
        let state = serde_json::from_slice(&bytes)
            .map_err(|why| CloudError::failed(format!("what was paid for does not read: {why}")))?;
        Ok((state, Some(tag)))
    }
}

impl TokenVault for InTheSpace {
    fn read(&self) -> CloudResult<VaultState> {
        self.fetch().map(|(state, _)| state)
    }

    fn join(&self, change: &VaultState) -> CloudResult<VaultState> {
        for _ in 0..RACES {
            let (mut state, tag) = self.fetch()?;
            if tag.is_some() && state.holds(change) {
                return Ok(state);
            }
            state.join(change);
            let bytes = serde_json::to_vec(&state)
                .map_err(|why| CloudError::failed(format!("what was paid for: {why}")))?;
            let condition = tag.map_or(Precondition::Absent, Precondition::Matches);
            match self.files.put_if(FILE, &bytes, &condition) {
                Ok(_) => return Ok(state),
                // Another computer was faster: read what it wrote, and join once more.
                Err(DriveError::Conflict { .. }) => {}
                Err(why) => return Err(why.into()),
            }
        }
        Err(CloudError::failed(
            "other computers were writing down payments at the same time; try it again",
        ))
    }

    fn place(&self) -> &'static str {
        "the first space of the account"
    }
}

/// What was paid for `account`. `files` is the drive of its first space. Without it everything is on this computer only: the account is not
/// open yet, or the storage does not answer.
pub(super) fn months_of(
    folder: &AccountFolder,
    account: &AccountAddress,
    files: Option<Arc<dyn Drive>>,
) -> DriveTokens {
    let (id, here) = folder.months(account);
    let there = files.map(|files| Arc::new(InTheSpace { files }) as Arc<dyn TokenVault>);
    DriveTokens::new(&id, here, there)
}

impl ThisDevice {
    /// Before a computer signs out and deletes its copy: what was paid for is in the storage, where the other computers of the person find it.
    ///
    /// # Errors
    ///
    /// It is not there, and the storage does not take it now.
    pub(super) fn hands_over_months(&self) -> Result<(), Fault> {
        let folder = self.folder();
        let (_, here) = folder.months(self.address());
        if here.read()? == VaultState::default() {
            return Ok(());
        }
        let space = self.first_space()?;
        let drive = self.drive(space, "sign-out", None).map_err(Fault::Drive)?;
        let files = Arc::clone(drive.files()) as Arc<dyn Drive>;
        if months_of(folder, self.address(), Some(files)).local_is_redundant()? {
            Ok(())
        } else {
            Err(Fault::NotConfirmed)
        }
    }
}

//! A device that leaves a drive by itself: a bridge that is taken off, or gets another drive.
//!
//! The drive is marked first ([`Account::mark_leaving`]): nothing opens it any more. Its session stays until the token
//! server has said that it opens nothing ([`Account::leave`]), because only the session can ask for that. So a computer
//! without a network leaves later, and never takes "asked" for "ended".

use azlin_contract::IdempotentScope;
use azul_storage::config::DrivesFile;

use super::{Account, AccountFile, DriveRecord, Leaving, REFRESH_LOCK_WAIT};
use crate::{
    error::{fail, CloudError, CloudResult},
    secrets::{credentials_entry, drive_token_entry},
    state::StateDir,
};

/// How a device's access to a drive ended. The token server has said it in both.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Now,
    /// It took this session no more: the device was removed before.
    Before,
}

impl Account {
    /// The drives that this device leaves and the token server has not let go yet.
    ///
    /// # Errors
    ///
    /// The account file cannot be read.
    pub fn leaving(state: &StateDir) -> CloudResult<Vec<DriveRecord>> {
        let file = AccountFile::load(&state.account_file())?;
        Ok(file.drives.into_iter().filter(|record| record.leaving.is_some()).collect())
    }

    /// Writes down that this device leaves `drive`, and how far it is with it.
    ///
    /// # Errors
    ///
    /// The refresh lock is held too long by another process, or the account file cannot be read or written.
    pub fn mark_leaving(state: &StateDir, drive: &str, leaving: Leaving) -> CloudResult<()> {
        let _lock = state.lock("refresh", REFRESH_LOCK_WAIT)?;
        let path = state.account_file();
        let mut file = AccountFile::load(&path)?;
        let Some(record) = file.drives.iter_mut().find(|record| record.id == drive) else {
            return Ok(());
        };
        record.leaving = Some(leaving);
        if file.current.as_deref() == Some(drive) {
            file.current = None;
        }
        file.save(&path)
    }

    /// `drive` is the current one again, after another one came in and did not work. One that this device leaves, or does not
    /// have, does not become it.
    ///
    /// # Errors
    ///
    /// The refresh lock is held too long by another process, or the account file cannot be read or written.
    pub fn go_back_to(state: &StateDir, drive: &str) -> CloudResult<()> {
        let _lock = state.lock("refresh", REFRESH_LOCK_WAIT)?;
        let path = state.account_file();
        let mut file = AccountFile::load(&path)?;
        if file.drives.iter().any(|record| record.id == drive && record.leaving.is_none()) {
            file.current = Some(drive.to_string());
            file.save(&path)?;
        }
        Ok(())
    }

    /// This device out of the drive, asked with its own session, and then its session off this computer.
    ///
    /// # Errors
    ///
    /// No answer, or a refusal: the device may still be one, and everything is as before.
    pub fn leave(&self) -> CloudResult<Left> {
        let (id, member) = (&self.record.id, &self.record.member);
        let asked = {
            let _lock = self.state.lock("refresh", REFRESH_LOCK_WAIT)?;
            let token = self.drive_token()?;
            if token.trim().is_empty() {
                fail!("the session of the drive {id} is empty");
            }
            let outbox = self.state.outbox();
            self.server(|server| {
                outbox.send(IdempotentScope::RemoveMember, id, member, |key| {
                    server.until_final(|| server.remove_member(id, &token, member, key))
                })
            })
        };
        let left = match asked {
            Ok(_) => Left::Now,
            Err(e) if e.is_sign_in() || e.token_code() == Some("no_such_member") => Left::Before,
            Err(e) => return Err(e),
        };
        Account::forget(&self.state, id)?;
        Ok(left)
    }

    /// Takes `drive` off this device's lists, and its session: only after the token server has ended the membership. A key
    /// in the keyring stays, other apps of this computer open the drive with it.
    ///
    /// # Errors
    ///
    /// A list cannot be read or written.
    pub fn forget(state: &StateDir, drive: &str) -> CloudResult<()> {
        let _lock = state.lock("refresh", REFRESH_LOCK_WAIT)?;
        let drives = state.drives_file();
        DrivesFile::update(&drives, |drives| {
            // drop: the entry that was there; one that is not there is off the list too
            let _ = drives.remove(drive);
        })
        .map_err(|e| CloudError::Drive(e).context(drives.display()))?;
        let path = state.account_file();
        let mut file = AccountFile::load(&path)?;
        file.drives.retain(|record| record.id != drive);
        if file.current.as_deref() == Some(drive) {
            file.current = None;
        }
        file.save(&path)?;
        for entry in [drive_token_entry(drive), credentials_entry(drive)] {
            // drop: the token server takes this session no more, so what stays of it opens nothing
            let _ = state.secrets().remove(&entry);
        }
        Ok(())
    }
}

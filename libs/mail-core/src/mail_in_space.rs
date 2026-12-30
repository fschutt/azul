//! The mailbox of a person in a space on Azlin servers: the drive with the folders, and the requests into which mail servers put new mails.
//!
//! ```no_run
//! use azmail_core::mail_in_space::SpaceMail;
//!
//! fn once(device: &azcloud_kit::devices::ThisDevice) -> Result<(), azul_storage::DriveError> {
//!     let space = device.spaces()?[0];
//!     let mail = SpaceMail::open(device, space, "AzMail")?;
//!     let taken = mail.receive()?;
//!     println!("{} new mails", taken.delivered);
//!     Ok(())
//! }
//! ```

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
};

use azcloud_kit::{
    devices::{SpaceRequests, ThisDevice},
    space::SpaceDrive,
};
use azlin_regbase::{RequestId, Sent};
use azlin_requests::Noted;
use azlin_seams::SpaceId;
use azul_storage::{encrypted::AutoEncrypted, DriveError};

use crate::mail_in::{Inbox, Lying, MailIn, TakenIn};

/// The mailbox in a space.
pub struct SpaceMail {
    /// It knows the time of the servers.
    device: ThisDevice,
    drive: SpaceDrive,
    requests: SpaceRequests,
    /// What has stayed in each request. Two threads of an app do not take the same mail in at once.
    passes: Mutex<BTreeMap<RequestId, MailIn>>,
}

impl SpaceMail {
    /// Opens the mailbox. `name` stands in the names of conflict copies.
    ///
    /// # Errors
    ///
    /// The lists or the keys of the space could not be read.
    pub fn open(device: &ThisDevice, space: SpaceId, name: &str) -> Result<SpaceMail, DriveError> {
        Ok(SpaceMail {
            device: device.clone(),
            drive: device.drive(space, name, Some(device.folder_of(space)))?,
            requests: device.requests(space),
            passes: Mutex::new(BTreeMap::new()),
        })
    }

    /// The folders with the mails, and all other files of the space.
    #[must_use]
    pub const fn files(&self) -> &Arc<AutoEncrypted> {
        self.drive.files()
    }

    /// What a person has to hear about this space, besides the answer to a call.
    #[must_use]
    pub const fn drive(&self) -> &SpaceDrive {
        &self.drive
    }

    /// Takes in what the mail servers have put into the requests of this space.
    ///
    /// Each mail server has a request of its own, and the signed list names the server. A request without a name in it takes files from
    /// everybody, so it is none for mails and is not looked at.
    ///
    /// # Errors
    ///
    /// The storage did not answer. What was taken in before is in the folders.
    pub fn receive(&self) -> Result<TakenIn, DriveError> {
        let mut passes = self.passes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = TakenIn::default();
        let now = self.device.now()?;
        for row in self.requests.all()? {
            if row.request.writer.is_none() {
                continue;
            }
            let request = row.request.request;
            let inbox = OneRequest {
                requests: &self.requests,
                request,
            };
            let key = self.requests.secret(&row)?;
            let pass = passes.entry(request).or_default();
            let taken = pass.pass(&inbox, &row, key.as_ref(), now, self.drive.files().as_ref())?;
            all.delivered += taken.delivered;
            all.stay.extend(taken.stay);
        }
        Ok(all)
    }
}

struct OneRequest<'a> {
    requests: &'a SpaceRequests,
    request: RequestId,
}

impl Inbox for OneRequest<'_> {
    fn list(&self) -> Result<Vec<Lying>, DriveError> {
        let files = self.requests.files(self.request)?.into_iter();
        Ok(files
            .map(|came| Lying {
                listed: came.listed,
                signatures: came.signatures,
                // The log of orders is not read here.
                noted: Noted::No,
            })
            .collect())
    }

    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, DriveError> {
        Ok(self.requests.read(piece)?)
    }

    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, DriveError> {
        Ok(self.requests.delete(pieces)?)
    }
}

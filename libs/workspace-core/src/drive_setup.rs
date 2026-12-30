//! What the user gives for the steps that copy mail to the drive: the line of `azdrive cloud mail-server`. The app reads it, keeps the part of it that is no
//! secret here ([`DriveSetup::copy`]), and sends the key in it to the server ([`crate::server_orders::drive`]). Only a note of which key that is stays
//! here. The program list is pinned in the app and read here ([`program_list`]).
//!
//! Nothing in this module is a secret.
//!
//! A team can still have a drive in a bucket from before. Its bucket is needed for two things that live there: the mail settings that AzMail finds, and the
//! copies that were made before.

use serde::{Deserialize, Serialize};

use crate::{
    server_files::ServerBinary,
    server_key::KeyNote,
    server_orders::drive::Drive,
    words::{Outcome, Words},
};

/// The most bytes of the program list that is read.
pub const MAX_LIST_BYTES: usize = 64 * 1024;

/// The inputs of the mail-to-drive steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveSetup {
    /// Where the copies go, and the public key that they are sealed to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Drive>,
    /// The bucket of a drive from before. Empty: there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bucket: String,
    /// The region of that bucket (`auto` where the storage has none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// The folder of the drive on this computer: where the signed settings of the runners are
    /// written. Empty: none is chosen.
    #[serde(default)]
    pub folder: String,
    /// The key the mail server has: what tells it from another one, never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<KeyNote>,
    /// The SHA-256 of the mail settings this workspace put into the drive last. Empty: none yet.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mail_told: String,
}

impl DriveSetup {
    /// Nothing is given yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.copy.is_none() && self.bucket.is_empty() && self.folder.is_empty() && self.upload.is_none()
    }

    /// It is known where the copies go.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.copy.is_some()
    }

    /// The first 8 digits of the file request: what the page shows to tell one from another.
    #[must_use]
    pub fn request_short(&self) -> Option<String> {
        self.copy.as_ref().map(|copy| copy.request.as_str().chars().take(8).collect())
    }

    /// Where the copies go, for the order that tells the server.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-needs-line`: nobody has pasted the line yet.
    pub fn drive(&self) -> Outcome<Drive> {
        self.copy.clone().ok_or_else(|| Words::new("azworkspace-drive-needs-line"))
    }
}

/// The address of the storage of a drive in a bucket: `https://` and the name the first setup got. An
/// address with another scheme is refused.
///
/// # Errors
///
/// `azworkspace-drive-needs-storage` when there is no server, `azworkspace-drive-link-bad` with
/// the field `endpoint` when the text is no address of the storage.
pub fn endpoint_of(server: &str) -> Outcome<String> {
    let text = server.trim();
    if text.is_empty() {
        return Err(Words::new("azworkspace-drive-needs-storage"));
    }
    let rest = match text.split_once("://") {
        Some(("https", rest)) => rest,
        Some(_) => return Err(Words::new("azworkspace-drive-link-bad").arg("field", "endpoint")),
        None => text,
    };
    // the slashes after the address are not part of it ("https://" alone names no address)
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.starts_with('/') {
        return Err(Words::new("azworkspace-drive-link-bad").arg("field", "endpoint"));
    }
    Ok(format!("https://{rest}"))
}

/// The pinned list of the programs the server gets (`azdrive` for both CPUs), out of the text of
/// the list the build wrote.
///
/// # Errors
///
/// `azworkspace-drive-list-bad` when the text is no list, `azworkspace-drive-list-unpublished`
/// when the list has files of a local build only, and `azworkspace-deliver-binary-bad` for an entry
/// that is not valid.
pub fn program_list(text: &str) -> Outcome<Vec<ServerBinary>> {
    #[derive(Deserialize)]
    struct List {
        #[serde(default)]
        published: bool,
        binaries: Vec<ServerBinary>,
    }
    if text.len() > MAX_LIST_BYTES {
        return Err(Words::new("azworkspace-drive-list-bad"));
    }
    let list: List = serde_json::from_str(text).map_err(|_| Words::new("azworkspace-drive-list-bad"))?;
    if !list.published {
        return Err(Words::new("azworkspace-drive-list-unpublished"));
    }
    for binary in &list.binaries {
        binary.check()?;
    }
    Ok(list.binaries)
}

#[cfg(test)]
#[path = "drive_setup_tests.rs"]
mod drive_setup_tests;

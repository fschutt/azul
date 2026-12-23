//! What the user gives for the steps that copy mail to the drive: where the drive's bucket is and
//! the drive's public drop key. The drive's name and server are the answer to the storage
//! question of the first setup ([`StorageAnswer`]); the program list is pinned in the app and read
//! here ([`program_list`]).
//!
//! Nothing in this module is a secret. The drop key is the public half. The key that lets the server upload
//! goes straight to the server ([`crate::server_key`]); only a note of which one it is stays here.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::StorageAnswer,
    limits::Limits,
    server_files::{DriveLink, DropFile, DropKey, ServerBinary},
    server_key::KeyNote,
    words::{Outcome, Words},
};

/// The most bytes of a pasted drop key: the public bundle of suite 5 is 1600 bytes, in base64 a
/// little over 2100 characters.
pub const MAX_DROP_TEXT_BYTES: usize = 16 * 1024;

/// The most bytes of the program list that is read.
pub const MAX_LIST_BYTES: usize = 64 * 1024;

/// The inputs of the mail-to-drive steps that the drive's first-setup answer does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveSetup {
    /// The bucket of the drive.
    pub bucket: String,
    /// The region of the bucket (`auto` where the storage has none).
    pub region: String,
    /// The drive's public drop key.
    #[serde(default)]
    pub drop: Option<DropKey>,
    /// The folder of the drive on this computer: where the signed settings of the runners are
    /// written. Empty: none is chosen.
    #[serde(default)]
    pub folder: String,
    /// The upload key the mail server has: what tells it from another one, never the key.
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
        self.bucket.is_empty() && self.region.is_empty() && self.drop.is_none() && self.folder.is_empty() && self.upload.is_none()
    }

    /// The bucket, the region and the drop key are all given.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        !self.bucket.is_empty() && !self.region.is_empty() && self.drop.is_some()
    }

    /// The first 8 digits of the key id: what the page shows to tell one key from another.
    #[must_use]
    pub fn key_short(&self) -> Option<String> {
        self.drop.as_ref().map(|key| key.key_id.chars().take(8).collect())
    }

    /// The two files of the drive: `drive.json` and `drop.json`. Every field is checked, as the
    /// steps check them before they write.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-needs-storage` when the storage question has no drive or no server,
    /// `azworkspace-drive-needs-key` when no drop key is given, and
    /// `azworkspace-drive-link-bad` with the field that is not valid.
    pub fn files(&self, storage: &StorageAnswer, limits: &Limits) -> Outcome<(DriveLink, DropFile)> {
        let drive = storage.drive.trim();
        if storage.skipped || drive.is_empty() {
            return Err(Words::new("azworkspace-drive-needs-storage"));
        }
        let endpoint = endpoint_of(&storage.server)?;
        let key = self.drop.clone().ok_or_else(|| Words::new("azworkspace-drive-needs-key"))?;
        let link = DriveLink::new(drive, &endpoint, self.region.trim(), self.bucket.trim());
        let drop = DropFile::new(drive, key).at(&link);
        link.text(limits)?;
        drop.text(limits)?;
        Ok((link, drop))
    }
}

/// The address the server reaches the storage at: `https://` and the name the first setup got. An
/// address with another scheme is refused (the program talks to the storage over TLS only).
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

/// The drop key out of a pasted text: the record the drive shows (`{"suite":5,"key_id":"..",
/// "public":".."}`), or the text of `drop.json` (the record is under `drop`).
///
/// # Errors
///
/// `azworkspace-drive-drop-bad` with the reason (`empty`, `too-big`, `not-json`, `no-key`, `other-drive` when the
/// text names another drive than `drive`: nobody could open the copies, and the server would delete its own), and
/// `azworkspace-drive-link-bad` with the field (`drop.key_id`, `drop.public`) when the record is
/// not valid.
pub fn parse_drop_key(text: &str, drive: &str, limits: &Limits) -> Outcome<DropKey> {
    let bad = |why: &str| Words::new("azworkspace-drive-drop-bad").arg("why", why);
    let text = text.trim();
    if text.is_empty() {
        return Err(bad("empty"));
    }
    if text.len() > MAX_DROP_TEXT_BYTES {
        return Err(bad("too-big"));
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| bad("not-json"))?;
    let named = value.get("drive").and_then(serde_json::Value::as_str).unwrap_or_default().trim();
    if !named.is_empty() && !drive.trim().is_empty() && named != drive.trim() {
        return Err(bad("other-drive"));
    }
    let record = value.get("drop").unwrap_or(&value);
    let key: DropKey = serde_json::from_value(record.clone()).map_err(|_| bad("no-key"))?;
    // the same checks the file gets when it is written
    DropFile::new("drive", key.clone()).text(limits)?;
    Ok(key)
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

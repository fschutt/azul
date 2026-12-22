//! What a review session between computers keeps on this computer: whether others may find it, its name, the key it is known by to them, and
//! who was joined. Pure: the text of the file and what it makes, the names of the computer and the project; no window and no network.
//!
//! The file lies beside the phone companion's ([`store_path`]), in the folder of the data root that stays on this computer, and is written for
//! the user only (`companion_io::write_private`): the key is a secret, and who counts as an own computer may move the screens here. The key is
//! another one than the companion's, so that nobody can tell from the one who the other is.
//!
//! Reading never fails: a file that is not there is the default (OFF), one that is damaged is the default and says what was wrong.

use std::path::{Path, PathBuf};

use azul_review_link::{
    access::{PeerKind, TrustGroup, TrustRecord},
    advert::{self, Advert},
    frame::Role,
    limits::MAX_KNOWN,
};
use serde::{Deserialize, Serialize};

use crate::{
    companion_store::{self, clean_name, from_hex_key, is_peer_id, to_hex, KEY_BYTES},
    whiteboard_git::RepoFacts,
};

/// The version of the file's layout this build writes.
const FILE_VERSION: u32 = 1;

/// What is kept.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stored {
    /// Other computers may find this one and ask to join (off until the user turns it on).
    pub enabled: bool,
    /// What this computer is called to the others (empty: the system's name of it).
    pub name: String,
    key: Option<[u8; KEY_BYTES]>,
    /// The computers and people that were joined, at most [`MAX_KNOWN`].
    pub known: Vec<TrustRecord>,
}

// The key is a secret: a log line, a failed assert or a panic message never says it.
impl std::fmt::Debug for Stored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("enabled", &self.enabled)
            .field("name", &self.name)
            .field("key", &if self.key.is_some() { "<kept>" } else { "<none>" })
            .field("known", &self.known.len())
            .finish()
    }
}

/// The file as it is written.
#[derive(Debug, Default, Serialize, Deserialize)]
struct FileText {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    name: String,
    /// The key, 64 lowercase hex digits (empty: none yet).
    #[serde(default)]
    key: String,
    #[serde(default)]
    known: Vec<KnownText>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct KnownText {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    /// It is a computer of the user's own (else another person's, which is also what a file that does not say it means).
    #[serde(default)]
    mine: bool,
}

/// The record of a computer.
fn record(id: &str, name: &str, mine: bool) -> TrustRecord {
    TrustRecord {
        peer: id.to_string(),
        name: clean_name(name),
        kind: if mine { PeerKind::Device } else { PeerKind::Person },
        group: if mine { TrustGroup::MyDevices } else { TrustGroup::Collaborator },
    }
}

impl Stored {
    /// The key this computer is known by (`None` until the first start made one).
    #[must_use]
    pub fn key(&self) -> Option<[u8; KEY_BYTES]> {
        self.key
    }

    /// Keeps the key the endpoint made.
    pub fn set_key(&mut self, key: [u8; KEY_BYTES]) {
        self.key = Some(key);
    }

    /// Reads the file's text. Never fails: what cannot be read is the default, and the second value says what was wrong.
    #[must_use]
    pub fn parse(text: &str) -> (Stored, Vec<String>) {
        if text.trim().is_empty() {
            return (Stored::default(), Vec::new());
        }
        let file: FileText = match serde_json::from_str(text) {
            Ok(file) => file,
            Err(e) => return (Stored::default(), vec![format!("the session's file is not readable and is left aside: {e}")]),
        };
        let mut problems = Vec::new();
        if file.version > FILE_VERSION {
            problems.push(format!("the session's file is from a newer AzReview (version {}): what this one knows of it is read", file.version));
        }
        let key = from_hex_key(&file.key);
        if key.is_none() && !file.key.is_empty() {
            problems.push("the key in the session's file is damaged: a new one is made, and the other computers are joined again".to_string());
        }
        let mut known: Vec<TrustRecord> = Vec::new();
        for k in file.known.iter().filter(|k| is_peer_id(&k.id)) {
            if known.len() < MAX_KNOWN && !known.iter().any(|r| r.peer == k.id) {
                known.push(record(&k.id, &k.name, k.mine));
            }
        }
        if known.len() < file.known.len() {
            problems.push(format!("{} of the computers in the session's file are left out", file.known.len() - known.len()));
        }
        // (whoever had the old key was joined with it, not with the next one)
        if key.is_none() {
            known.clear();
        }
        (Stored { enabled: file.enabled, name: clean_name(&file.name), key, known }, problems)
    }

    /// The file's text: pretty-printed JSON, the keys in a fixed order, a final newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        let file = FileText {
            version: FILE_VERSION,
            enabled: self.enabled,
            name: self.name.clone(),
            key: self.key.map(|k| to_hex(&k)).unwrap_or_default(),
            known: self.known.iter().map(|r| KnownText { id: r.peer.clone(), name: r.name.clone(), mine: r.group == TrustGroup::MyDevices }).collect(),
        };
        let mut text = serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_string());
        text.push('\n');
        text
    }

    /// Keeps who is known now.
    pub fn set_known(&mut self, records: &[TrustRecord]) {
        self.known =
            records.iter().filter(|r| is_peer_id(&r.peer)).take(MAX_KNOWN).map(|r| record(&r.peer, &r.name, r.group == TrustGroup::MyDevices)).collect();
    }
}

/// The file of this computer's sessions under `data_root`, beside the companion's.
#[must_use]
pub fn store_path(data_root: &Path, app_folder: &str) -> PathBuf {
    companion_store::store_path(data_root, app_folder).with_file_name(format!("{app_folder}-session.json"))
}

/// What two computers have to have in common to review the same thing: the address of the repository and where in it the open folder lies (a
/// file is called the same on both then); without an address, the folder's name. It leaves this computer only as a hash
/// ([`advert::project_hash`]).
#[must_use]
pub fn identity_of(root: &Path, facts: Option<&RepoFacts>) -> Option<String> {
    let address = facts.and_then(|f| f.web_url.as_deref().or(f.remote_url.as_deref()).map(|url| (url, f.prefix.as_str())));
    match address {
        Some((url, prefix)) => {
            let url = url.trim_end_matches('/').trim_end_matches(".git").to_lowercase();
            Some(format!("{url}\n{prefix}"))
        }
        None => root.file_name().and_then(|n| n.to_str()).map(|name| format!("folder\n{name}")),
    }
}

/// The text this computer announces on the local network while others may find it: the project as a hash, its name and the user's. No folder,
/// no key, no secret.
#[must_use]
pub fn advertised(identity: &str, computer: &str, user: &str) -> String {
    advert::encode(&Advert { project: advert::project_hash(identity), name: computer.to_string(), user: user.to_string(), role: Some(Role::Review) })
}

/// The computer's own name, from what a system has of it: the variables a shell or Windows sets, the file of a Linux, the preferences of a Mac;
/// else what kind of computer it is. `read` reads a small text file.
#[must_use]
pub fn computer_name(var: &dyn Fn(&str) -> Option<String>, read: &dyn Fn(&str) -> Option<String>) -> String {
    let mac = || {
        let text = read("/Library/Preferences/SystemConfiguration/preferences.plist")?;
        let after = text.split("<key>ComputerName</key>").nth(1)?;
        let name = after.split("<string>").nth(1)?.split("</string>").next()?;
        Some(name.replace("&amp;", "&").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">"))
    };
    let linux = || read("/etc/hostname").and_then(|text| text.lines().next().map(str::to_string));
    [mac(), var("COMPUTERNAME"), linux(), var("HOSTNAME")]
        .into_iter()
        .flatten()
        .map(|name| clean_name(&name))
        .find(|name| !name.is_empty() && name != "localhost")
        .unwrap_or_else(|| {
            match std::env::consts::OS {
                "macos" => "Mac",
                "windows" => "Windows PC",
                "linux" => "Linux PC",
                "android" => "Android",
                "ios" => "iPhone",
                _ => "AzReview",
            }
            .to_string()
        })
}

#[cfg(test)]
#[path = "peers_store_test.rs"]
mod peers_store_test;

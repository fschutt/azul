//! Which folders of this computer went onto a page: AzWorkspace writes it down after a deploy, and AzDrive and AzWorkspace know the folder again.
//!
//! The list is one small file in the Azlin folder. A list that is gone or broken is an empty one: the folder is then as good as new, and the next
//! deploy writes it down again.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::update::{read_json, write_json};

/// The name of the list in the Azlin folder.
pub const FILE: &str = "websites.json";
/// The most folders it holds. The ones that were deployed longest ago leave it.
pub const MOST: usize = 500;

/// A folder, and the address of the page that was made from it last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Website {
    pub folder: PathBuf,
    pub host: String,
}

/// The websites of this computer, the newest deploy first.
#[must_use]
pub fn read(azlin_dir: &Path) -> Vec<Website> {
    let mut list: Vec<Website> = read_json(&azlin_dir.join(FILE)).unwrap_or_default();
    list.truncate(MOST);
    list
}

/// The address of the page that `folder` went onto last.
#[must_use]
pub fn host_of(azlin_dir: &Path, folder: &Path) -> Option<String> {
    read(azlin_dir).into_iter().find(|website| website.folder == folder).map(|website| website.host)
}

/// `folder` was deployed to `host`. A host has the one folder it was deployed from last, and a folder may be on several hosts.
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn remember(azlin_dir: &Path, folder: &Path, host: &str) -> std::io::Result<()> {
    let mut list = read(azlin_dir);
    list.retain(|website| website.host != host);
    list.insert(0, Website { folder: folder.to_path_buf(), host: host.to_string() });
    list.truncate(MOST);
    write_json(&azlin_dir.join(FILE), &list)
}

/// The page at `host` is gone.
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn forget(azlin_dir: &Path, host: &str) -> std::io::Result<()> {
    let mut list = read(azlin_dir);
    let before = list.len();
    list.retain(|website| website.host != host);
    if list.len() == before {
        return Ok(());
    }
    write_json(&azlin_dir.join(FILE), &list)
}

#[cfg(test)]
#[path = "websites_test.rs"]
mod websites_test;

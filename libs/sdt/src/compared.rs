//! The files that a service worker compares with a hash. Angular writes `ngsw.json` and Blazor `service-worker-assets.js` when the site is built:
//! each file with the hash of its bytes. When one of them has other bytes, the worker does not start, and the site no longer opens without a
//! network. So the packager changes none of them.

use std::collections::HashSet;

use crate::{
    error::Result,
    json,
    pack_walk::Walked,
    path::folder,
    source::read_plain_file,
};

/// The names of such lists.
static LISTS: [&str; 2] = ["/ngsw.json", "/service-worker-assets.js"];
/// A larger list is not read.
const LIST_BYTES: u64 = 16 * 1024 * 1024;

/// What one list speaks of, below its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Names {
    /// File names in small letters, without their folders: a site may lie in another folder than the one it was built for.
    These(HashSet<String>),
    /// The list is too large to read: any file may stand in it.
    Any,
}

/// The files of a site that a service worker compares with a hash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compared {
    lists: Vec<(String, Names)>,
}

impl Compared {
    /// Reads the lists among `files`.
    ///
    /// # Errors
    /// When a list cannot be read, or changed since the walk.
    pub fn of(files: &[Walked]) -> Result<Compared> {
        let mut lists = Vec::new();
        for file in files.iter().filter(|file| LISTS.iter().any(|list| file.path.ends_with(list))) {
            let names = if file.len > LIST_BYTES { Names::Any } else { Names::These(names_in(&read_plain_file(&file.disk, Some(file.len), LIST_BYTES)?)) };
            lists.push((format!("{}/", folder(&file.path)), names));
        }
        Ok(Compared { lists })
    }

    /// Whether a list names the file at `path`.
    #[must_use]
    pub fn holds(&self, path: &str) -> bool {
        self.lists.iter().any(|(folder, names)| {
            path.starts_with(folder.as_str())
                && match names {
                    Names::These(names) => names.contains(&last(path)),
                    Names::Any => true,
                }
        })
    }
}

/// The name of a file without its folders, in small letters.
fn last(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

/// The last part of each text in quotes. Both lists write their texts as JSON does.
fn names_in(list: &[u8]) -> HashSet<String> {
    String::from_utf8_lossy(list)
        .split('"')
        .map(|part| {
            let plain = part.contains('\\').then(|| json::parse(format!("\"{part}\"").as_bytes(), LIST_BYTES as usize).ok()).flatten();
            last(plain.as_ref().and_then(json::Json::as_str).unwrap_or(part))
        })
        .collect()
}

#[cfg(test)]
#[path = "compared_test.rs"]
mod tests;

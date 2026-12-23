//! The files that a service worker compares with a hash. Angular writes `ngsw.json` and Blazor `service-worker-assets.js` when the site is built:
//! each file with the hash of its bytes. When one of them has other bytes, the worker does not start, and the site no longer opens without a
//! network. So the packager changes none of them.

use std::collections::HashMap;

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
    /// The paths as the list writes them, in small letters, below their last part.
    These(HashMap<String, Vec<String>>),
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

    /// Whether a list names the file at `path`. The site may lie in another folder than the one it was built for, so the end of the listed path
    /// decides: `/shop/ngsw.json` means `/shop/a/b.jpg` with `/a/b.jpg` and with `/shop/a/b.jpg`.
    #[must_use]
    pub fn holds(&self, path: &str) -> bool {
        self.lists.iter().any(|(folder, names)| {
            let Some(below) = path.strip_prefix(folder.as_str()) else { return false };
            let below = below.to_lowercase();
            match names {
                Names::These(names) => names.get(last(&below)).is_some_and(|all| all.iter().any(|listed| listed.strip_suffix(below.as_str()).is_some_and(|before| before.is_empty() || before.ends_with('/')))),
                Names::Any => true,
            }
        })
    }
}

/// The name of a file without its folders.
fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Each text in quotes. Both lists write their texts as JSON does.
fn names_in(list: &[u8]) -> HashMap<String, Vec<String>> {
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for part in String::from_utf8_lossy(list).split('"') {
        let plain = part.contains('\\').then(|| json::parse(format!("\"{part}\"").as_bytes(), LIST_BYTES as usize).ok()).flatten();
        let listed = plain.as_ref().and_then(json::Json::as_str).unwrap_or(part).to_lowercase();
        names.entry(last(&listed).to_string()).or_default().push(listed);
    }
    names
}

#[cfg(test)]
#[path = "compared_test.rs"]
mod tests;

//! Which file of a version stands at an address. The packager checks by this what the proxy answers by it.

use std::borrow::Cow;

use crate::sitemeta::{Routes, Source};

impl Routes {
    /// The prefixes that read a folder of the package (`from = "folder:NAME"`), each with the folder, in the order of the file.
    fn folders(&self) -> impl Iterator<Item = (&str, &str)> {
        self.statics.iter().filter_map(|route| match &route.from {
            Source::Folder(folder) => Some((route.prefix.as_str(), folder.as_str())),
            Source::Tree | Source::Mount(_) => None,
        })
    }

    /// Whether any prefix reads a folder of the package: without one, the address of a file is its path.
    #[must_use]
    pub fn has_folders(&self) -> bool {
        self.folders().next().is_some()
    }

    /// Whether the file at `path` (`/public/a.css`) lies in a folder that a prefix reads.
    #[must_use]
    pub fn in_folder(&self, path: &str) -> bool {
        self.folders().any(|(_, folder)| below(path, folder).is_some())
    }

    /// Whether the file at `path` is for the app alone: a prefix reads a folder of the package, so the package says which files are for visitors,
    /// and no prefix gives this one. Without such a folder nobody has said it, and every file counts as one for visitors.
    #[must_use]
    pub fn only_for_the_app(&self, path: &str) -> bool {
        self.has_folders() && !self.in_folder(path) && !self.statics.iter().any(|route| matches!(route.from, Source::Tree) && path.starts_with(&route.prefix))
    }

    /// The paths of the files that may answer `address`, in order: the first one that is there does. A file in a folder that a prefix reads has
    /// no address by its path.
    pub fn files_at<'a>(&'a self, address: &'a str) -> impl Iterator<Item = Cow<'a, str>> + 'a {
        let own = (!self.in_folder(address)).then_some(Cow::Borrowed(address));
        self.folders().filter_map(move |(prefix, folder)| address.strip_prefix(prefix).map(|rest| Cow::Owned(format!("/{folder}/{rest}")))).chain(own)
    }

    /// The address of the file at `path`: the reverse of [`Routes::files_at`].
    #[must_use]
    pub fn address_of<'a>(&self, path: &'a str) -> Cow<'a, str> {
        self.folders().find_map(|(prefix, folder)| below(path, folder).map(|rest| Cow::Owned(format!("{prefix}{rest}")))).unwrap_or(Cow::Borrowed(path))
    }
}

/// The rest of `path` below `folder` (`public`).
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    path.strip_prefix('/')?.strip_prefix(folder)?.strip_prefix('/')
}

#[cfg(test)]
#[path = "addresses_test.rs"]
mod tests;

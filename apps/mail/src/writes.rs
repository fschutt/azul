//! Writes of a file that is changed many times and written on a Thread: one write of a key runs at a time, so that an
//! older change never lands after a newer one. A change that comes while a write runs waits, and replaces what waited
//! before it: the file is the newest change, and the ones between are not written.
//!
//! The state is owned by the window ([`crate::MailApp`]), one for each kind of file; the key is what tells the files of
//! one kind apart (an account's id).

use std::collections::{BTreeMap, BTreeSet};

/// The writes of one kind of file.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Writes {
    busy: BTreeSet<String>,
    queued: BTreeMap<String, String>,
}

impl Writes {
    /// `contents` is to be the file of `key`: it comes back when it can be written now (and the key is busy then),
    /// `None` when a write of the key is running and this waits for it.
    pub(crate) fn offer(&mut self, key: &str, contents: String) -> Option<String> {
        if self.busy.contains(key) {
            self.queued.insert(key.to_string(), contents);
            None
        } else {
            self.busy.insert(key.to_string());
            Some(contents)
        }
    }

    /// The write of `key` is over: what waited for it, to be written now (the key stays busy), or `None` (and the key
    /// is free).
    pub(crate) fn done(&mut self, key: &str) -> Option<String> {
        let next = self.queued.remove(key);
        if next.is_none() {
            self.busy.remove(key);
        }
        next
    }
}

#[cfg(test)]
#[path = "writes_test.rs"]
mod writes_test;

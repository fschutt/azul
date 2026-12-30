//! `data:` URIs: the resources markup embeds in itself - an SVG `<image>`'s
//! picture, an `@font-face`'s font (the SVG of a PDF page carries both).

use std::{
    collections::VecDeque,
    hash::{Hash, Hasher},
    sync::{Mutex, PoisonError},
};

/// The bytes a base64 `data:` URI carries (`data:font/otf;charset=utf-8;base64,...`).
/// `None` for another URI, one that is not base64, or a payload that does not
/// decode.
#[must_use]
pub fn base64_payload(uri: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;

    let (header, data) = uri.trim().strip_prefix("data:")?.split_once(',')?;
    if !header
        .split(';')
        .any(|part| part.trim().eq_ignore_ascii_case("base64"))
    {
        return None;
    }
    // Markup wraps a long payload across lines.
    let data: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

/// What was made from the last [`Self::capacity`] distinct `data:` URIs: made
/// ONCE per URI - a page DOM rebuilt as it scrolls back into view gets the
/// same picture / font again - and forgotten oldest first, so a document
/// that scrolls through a thousand pages does not keep a thousand fonts.
/// What is kept has at most [`Self::max_bytes`] in all, however few that is:
/// a page of a hundred letters can embed a picture of 512 MB.
#[derive(Debug)]
pub struct UriMemo<T> {
    capacity: usize,
    max_bytes: usize,
    entries: Mutex<VecDeque<Kept<T>>>,
}

/// One remembered thing of a [`UriMemo`].
#[derive(Debug)]
struct Kept<T> {
    key: u64,
    bytes: usize,
    made: T,
}

impl<T: Clone> UriMemo<T> {
    /// Remembers `capacity` things of `max_bytes` in all. The newest one is
    /// kept even when it alone is larger: a page that shows it is built again
    /// and again, and the page holds the thing anyway.
    #[must_use]
    pub const fn new(capacity: usize, max_bytes: usize) -> Self {
        Self {
            capacity,
            max_bytes,
            entries: Mutex::new(VecDeque::new()),
        }
    }

    /// How many it remembers.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// How many bytes the remembered things have at most, the newest one aside.
    #[must_use]
    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// The thing `make` made of `uri`'s bytes ([`base64_payload`]), made
    /// again only when `uri` has been forgotten. `make` says with it how many
    /// bytes it has in memory. `None` when the URI carries
    /// no bytes or `make` makes nothing of them (not remembered).
    pub fn get_or_make(
        &self,
        uri: &str,
        make: impl FnOnce(Vec<u8>) -> Option<(T, usize)>,
    ) -> Option<T> {
        let key = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            uri.hash(&mut h);
            h.finish()
        };
        if let Some(kept) = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|kept| kept.key == key)
        {
            return Some(kept.made.clone());
        }
        // Made outside the lock: a font parses for milliseconds.
        let (made, bytes) = make(base64_payload(uri)?)?;
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        // Made meanwhile by another thread: ONE thing per URI (two would be
        // two fonts to every cache keyed by identity).
        if let Some(first) = entries.iter().find(|kept| kept.key == key) {
            return Some(first.made.clone());
        }
        let mut total = entries
            .iter()
            .fold(bytes, |sum, kept| sum.saturating_add(kept.bytes));
        while entries.len() >= self.capacity || total > self.max_bytes {
            let Some(oldest) = entries.pop_front() else {
                break;
            };
            total = total.saturating_sub(oldest.bytes);
        }
        entries.push_back(Kept {
            key,
            bytes,
            made: made.clone(),
        });
        drop(entries);
        Some(made)
    }
}

#[cfg(test)]
#[path = "data_uri_test.rs"]
mod data_uri_test;

//! Pages (RF30 4e, classes K27 and N): a list that is read in pieces comes back whole, once each,
//! whatever the size of the piece. A pager that continues from a key coarser than the item it
//! ended on repeats or skips items at the page boundary (`ListMultipartUploads` by key alone,
//! REVIEW28 B6-8; the disk pager by chunk alone, B6-9), and the bug shows only at a page size
//! nobody tested. [`assert_pages_cover`] reads a lister at every page size from 1 to one more
//! than the list is long and compares it with the whole list; a lister's own test calls it.
//!
//! Pure and wasm-safe: no clock, no I/O.

use std::fmt::Debug;

/// An item that sits in a sorted list at a key: the key of the whole sort order, never a coarser
/// one (two items with the same key would be one place to a cursor).
pub trait Keyed {
    /// The sort key; unique among the items of one list.
    type Key: Ord + Clone + Debug;

    fn key(&self) -> Self::Key;
}

/// Where the next page starts: after the key of the last item a page ended on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor<K>(K);

impl<K: Ord + Clone> Cursor<K> {
    /// The cursor after `last`, the final item of a page.
    pub fn after<T: Keyed<Key = K>>(last: &T) -> Cursor<K> {
        Cursor(last.key())
    }

    /// The key it is after.
    pub fn key(&self) -> &K {
        &self.0
    }

    /// Whether an item at `key` comes after the cursor, so belongs to the next page.
    pub fn admits(&self, key: &K) -> bool {
        *key > self.0
    }
}

/// One page of a list: its items in key order and the cursor of the next page, none at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T: Keyed> {
    pub items: Vec<T>,
    pub next: Option<Cursor<T::Key>>,
}

impl<T: Keyed + Clone> Page<T> {
    /// The page of at most `limit` items of `sorted` (in key order) after `after`; a limit of 0
    /// counts as 1, so a pager always moves on. A reference pager: a lister built on a sorted
    /// store does the same with its own query.
    #[must_use]
    pub fn cut(sorted: &[T], after: Option<&Cursor<T::Key>>, limit: usize) -> Page<T> {
        let limit = limit.max(1);
        let mut rest = sorted
            .iter()
            .filter(|t| after.is_none_or(|c| c.admits(&t.key())));
        let items: Vec<T> = rest.by_ref().take(limit).cloned().collect();
        let more = rest.next().is_some();
        let next = items.last().filter(|_| more).map(Cursor::after);
        Page { items, next }
    }
}

/// Reads `list` (a lister: the items after a cursor, at most a limit of them) at every page size
/// from 1 to `all.len() + 1`, and compares what the pages add up to with `all`. `all` is the
/// whole list in key order. Fails on a page longer than its limit, a cursor that does not move
/// past the page's last key (it would repeat items or never end), a page out of order, a list
/// that never ends, and any difference from `all`.
///
/// # Errors
///
/// A sentence naming the page size and what went wrong, the first time it did.
pub fn assert_pages_cover<T, F>(list: F, all: &[T]) -> Result<(), String>
where
    T: Keyed + Clone + PartialEq + Debug,
    F: Fn(Option<Cursor<T::Key>>, usize) -> Page<T>,
{
    if all.windows(2).any(|w| w[0].key() >= w[1].key()) {
        return Err("the reference list is not in strictly increasing key order".into());
    }
    for size in 1..=all.len() + 1 {
        let mut got: Vec<T> = Vec::new();
        let mut cursor: Option<Cursor<T::Key>> = None;
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > all.len() + 2 {
                return Err(format!(
                    "page size {size}: more than {} pages for {} items: the pager does not end",
                    all.len() + 2,
                    all.len()
                ));
            }
            let page = list(cursor.clone(), size);
            if page.items.len() > size {
                return Err(format!(
                    "page size {size}: a page of {} items is longer than its limit",
                    page.items.len()
                ));
            }
            if let (Some(first), Some(c)) = (page.items.first(), cursor.as_ref()) {
                if !c.admits(&first.key()) {
                    return Err(format!(
                        "page size {size}: a page starts at {:?}, which is not after its cursor {:?}",
                        first.key(),
                        c.key()
                    ));
                }
            }
            got.extend(page.items.iter().cloned());
            match page.next {
                None => break,
                Some(next) => {
                    let Some(last) = page.items.last() else {
                        return Err(format!(
                            "page size {size}: an empty page names a next page: the pager does not end"
                        ));
                    };
                    if next.key() < &last.key() {
                        return Err(format!(
                            "page size {size}: the cursor {:?} is before the page's last key {:?}",
                            next.key(),
                            last.key()
                        ));
                    }
                    cursor = Some(next);
                }
            }
        }
        if got != all {
            let at = got
                .iter()
                .zip(all)
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| got.len().min(all.len()));
            return Err(format!(
                "page size {size}: the pages hold {} items where the list has {}; they first differ at item {at} ({:?} against {:?})",
                got.len(),
                all.len(),
                got.get(at),
                all.get(at)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/page_tests.rs"]
mod tests;

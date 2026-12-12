//! The category chips of the Inbox: what each chip shows (how many messages, how many unread) and which messages a
//! chip lets through. No azul types: the row of chips is `ui_chips`.
//!
//! A message's category is the folder's list cache ([`crate::categorize::Cache`], which the pass over the folder and a
//! correction keep), else the category keyword in its flags, else Primary: what the person sees is what the files say.

use crate::{
    categories::Category,
    categorize::Cache,
    listing::LocalFlags,
    store::IndexEntry,
};

/// The folder the chips are for: where mail arrives.
pub const FOLDER: &str = "inbox";

/// One chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    pub category: Category,
    /// The messages of the folder in the category.
    pub total: usize,
    /// Those of them that are not read.
    pub unread: usize,
}

/// The category of the message `entry`.
#[must_use]
pub fn category_of(entry: &IndexEntry, cache: &Cache) -> Category {
    cache.of.get(&entry.uid).copied().unwrap_or_else(|| Category::of_flags(&entry.flags))
}

/// The chips of a folder, in the order of [`Category::ALL`], each with its counts. Every category has a chip, also an
/// empty one: the row does not change its shape when mail comes in.
#[must_use]
pub fn chips(entries: &[IndexEntry], flags: &LocalFlags, cache: &Cache) -> Vec<Chip> {
    let mut chips: Vec<Chip> = Category::ALL
        .into_iter()
        .map(|category| Chip { category, total: 0, unread: 0 })
        .collect();
    for entry in entries {
        let category = category_of(entry, cache);
        if let Some(chip) = chips.iter_mut().find(|c| c.category == category) {
            chip.total += 1;
            if !flags.is_read(entry) {
                chip.unread += 1;
            }
        }
    }
    chips
}

/// The chip a click on `clicked` leaves selected: the same chip again lets every message through.
#[must_use]
pub fn after_click(selected: Option<Category>, clicked: Category) -> Option<Category> {
    (selected != Some(clicked)).then_some(clicked)
}

#[cfg(test)]
#[path = "chips_test.rs"]
mod chips_test;

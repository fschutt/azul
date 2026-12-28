//! Which card stands where. Plain Rust: no window.

use azlin_update_flow::part::{sort, Part, Shelf, Where};

/// How the update of a part goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// None runs, and none ended since the list was opened.
    Rests,
    /// The step that it is at, in words.
    Runs(String),
    /// It ended, and what the tests said.
    Ended { verdict: Verdict, text: String },
}

/// How an update ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    /// The version from before runs again.
    WentBack,
    /// A person has to look.
    Look,
}

/// The parts of the page, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Security,
    /// What is newer, what runs or ended just now, and what gave no answer.
    Rest,
    /// Folded.
    UpToDate,
    NotInstalled,
}

/// The band of a part. What runs or ended now is never folded away: the person wants to see how it went.
#[must_use]
pub fn band(part: &Part, progress: &Progress) -> Band {
    match (part.shelf(), progress) {
        (Shelf::Security, _) => Band::Security,
        (_, Progress::Runs(_) | Progress::Ended { .. }) | (Shelf::Newer | Shelf::Unclear, Progress::Rests) => Band::Rest,
        (Shelf::UpToDate, Progress::Rests) => Band::UpToDate,
        (Shelf::NotInstalled, Progress::Rests) => Band::NotInstalled,
    }
}

/// The parts of one band that run at one place: the numbers are positions in the list that was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub band: Band,
    pub place: Where,
    pub cards: Vec<usize>,
}

/// Sorts the parts into bands, and in each by the place where they run.
#[must_use]
pub fn groups(parts: &[(&Part, &Progress)]) -> Vec<Group> {
    let mut sorted: Vec<Part> = parts.iter().map(|(part, _)| (*part).clone()).collect();
    sort(&mut sorted);
    let mut groups: Vec<Group> = Vec::new();
    for part in &sorted {
        let Some(at) = parts.iter().position(|(one, _)| one.id == part.id) else { continue };
        let band = band(part, parts[at].1);
        match groups.iter_mut().find(|group| group.band == band && group.place == part.place) {
            Some(group) => group.cards.push(at),
            None => groups.push(Group { band, place: part.place.clone(), cards: vec![at] }),
        }
    }
    groups.sort_by(|a, b| (a.band, &a.place).cmp(&(b.band, &b.place)));
    groups
}

/// The id of a part as a piece of an element's id: letters, digits and `-`.
#[must_use]
pub fn slug(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;

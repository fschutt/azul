//! Which view a deck opens in, and the choice the person made for it. Plain Rust, tested without a window.
//!
//! A deck opens as one flowing document. A deck made from a PowerPoint file opens on its slides on a desktop: its objects stand where their
//! frames say and not in the text. On a phone, where a slide is as wide as a thumb, it opens as text too. The person's own choice wins: the flow or the slides, whichever
//! was chosen last for the deck. It is kept in the settings of this computer under the deck's id ([`SETTING`]) and never in the deck, so a look at
//! the other view changes no file.

use crate::app::View;

/// Where a deck comes from, as far as its first view asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Made here, read from the data folder, a `.show` or a Markdown file.
    Own,
    /// Made from a PowerPoint (or OpenDocument) file.
    PowerPoint,
}

/// The key of the choices in the kit's settings.json: `<deck id>=flow <deck id>=slides ...`, the oldest first.
pub const SETTING: &str = "show.views";

/// The most decks a choice is kept for; the ones chosen longest ago are forgotten.
pub const MAX_KEPT: usize = 200;

/// The most characters of a deck id a choice is kept for (an id made here has 36).
const MAX_ID_CHARS: usize = 100;

const fn name_of(view: View) -> Option<&'static str> {
    match view {
        View::Flow => Some("flow"),
        View::Slides => Some("slides"),
        View::Sorter | View::NotesPage => None,
    }
}

fn view_of(name: &str) -> Option<View> {
    match name {
        "flow" => Some(View::Flow),
        "slides" => Some(View::Slides),
        _ => None,
    }
}

/// The choices of a settings value that are ones, in their order.
fn read(value: &str) -> impl Iterator<Item = (&str, View)> {
    value.split_whitespace().filter_map(|pair| {
        let (id, name) = pair.split_once('=').filter(|(id, _)| !id.is_empty())?;
        Some((id, view_of(name)?))
    })
}

/// The view chosen last for the deck `id`, as the settings value `kept` has it.
#[must_use]
pub fn chosen(kept: Option<&str>, id: &str) -> Option<View> {
    read(kept?).filter(|(k, _)| *k == id).last().map(|(_, view)| view)
}

/// The view a deck opens in.
#[must_use]
pub fn start_view(origin: Origin, chosen: Option<View>, phone: bool) -> View {
    chosen.unwrap_or(match origin {
        Origin::PowerPoint if !phone => View::Slides,
        Origin::Own | Origin::PowerPoint => View::Flow,
    })
}

/// The settings value after the deck `id` was shown in `view`; `None` when there is nothing to keep (the sorter and the notes page are a
/// look at the deck and no choice, an id that is no word would break the list).
#[must_use]
pub fn keep(kept: Option<&str>, id: &str, view: View) -> Option<String> {
    let name = name_of(view)?;
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS || id.chars().any(|c| c.is_whitespace() || c == '=') {
        return None;
    }
    let mut pairs: Vec<String> = read(kept.unwrap_or(""))
        .filter(|(k, _)| *k != id)
        .filter_map(|(k, v)| Some(format!("{k}={}", name_of(v)?)))
        .collect();
    pairs.push(format!("{id}={name}"));
    let past = pairs.len().saturating_sub(MAX_KEPT);
    Some(pairs.split_off(past).join(" "))
}

#[cfg(test)]
#[path = "view_choice_test.rs"]
mod view_choice_test;

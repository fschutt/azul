//! The list of what can be updated, as a page of cards.
//!
//! [`plan`] says which card stands where; [`view`] draws. The program that shows the list is the [`Host`]: it says every word in its language and what
//! a press does, so that this library holds no text, no state and no work.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod plan;

use azlin_update_flow::part::{Have, Kind, Newer, Offer, Part, Way, Weight, Where};
use azul::{
    callbacks::ButtonOnClickCallbackType,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};

pub use plan::{Band, Progress, Verdict};

/// What a button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Check,
    /// Updates everything that has something newer.
    All,
    /// The part with this id.
    Update(String),
    Back(String),
    /// The command of the part with this id, for the clipboard ([`Way::ByHand`]).
    Copy(String),
    /// Opens or folds what is up to date.
    Fold,
}

/// A press on a button: what it carries and what is called.
pub struct Press {
    pub data: RefAny,
    pub callback: ButtonOnClickCallbackType,
    /// Why it cannot be pressed now, in words.
    pub held: Option<String>,
}

/// What the list says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word<'a> {
    Check,
    /// How many have something newer.
    All(usize),
    Update,
    Copy,
    /// The version that comes back.
    Back(&'a str),
    ThisComputer,
    Security,
    /// How many are up to date.
    UpToDate(usize),
    NotInstalled,
    NotLooked,
    VersionNotKnown,
    NoAnswer,
    /// Who updates it.
    Elsewhere(&'a str),
    Bytes(u64),
    /// For how many seconds it does not answer.
    Away(u64),
}

/// The program that shows the list.
pub trait Host {
    fn word(&self, word: Word<'_>) -> String;
    /// What a press does; `None`: this program has no such button.
    fn press(&self, act: &Act) -> Option<Press>;
    /// The first piece of the ids of the elements: `workspace` makes `workspace-update-all`.
    fn prefix(&self) -> &'static str;
}

/// A part as the list shows it.
pub struct Card {
    pub part: Part,
    pub progress: Progress,
    /// The name of its icon; empty: the one of its kind.
    pub icon: String,
    /// What the host says instead of the line of versions (an app that is skipped, or no longer updated).
    pub versions: Option<String>,
    /// Small facts under the versions.
    pub facts: Vec<String>,
    /// Buttons of the host behind the ones of the list.
    pub buttons: Vec<Dom>,
}

impl Card {
    #[must_use]
    pub fn of(part: Part) -> Card {
        Card { part, progress: Progress::Rests, icon: String::new(), versions: None, facts: Vec::new(), buttons: Vec::new() }
    }
}

/// How the list is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// On the width of a phone the buttons stand under the words.
    pub narrow: bool,
    /// What is up to date is not folded.
    pub open: bool,
}

const SECURITY_INK: &str = "#d03a3a";
const GOOD_INK: &str = "#2e9e4f";
const LOOK_INK: &str = "#b07d00";

fn s(text: &str) -> AzString {
    AzString::from(text)
}

fn text(content: &str, css: &str) -> Dom {
    Dom::create_div().with_css(css).with_child(Dom::create_span_with_text(s(content)))
}

fn column(css: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div().with_css(format!("display: flex; flex-direction: column; {css}")).with_children(DomVec::from_vec(children))
}

fn row(css: &str, children: Vec<Dom>) -> Dom {
    Dom::create_div().with_css(format!("display: flex; flex-direction: row; {css}")).with_children(DomVec::from_vec(children))
}

/// The buttons over the list: Check, Update all, and `more` of the host.
pub fn buttons(host: &dyn Host, newer: usize, more: Vec<Dom>) -> Dom {
    let prefix = host.prefix();
    let mut row_ = Vec::new();
    row_.extend(button(host, &Act::Check, Word::Check, &format!("{prefix}-check"), ButtonType::Default));
    row_.extend(button(host, &Act::All, Word::All(newer), &format!("{prefix}-update-all"), ButtonType::Primary));
    row_.extend(more);
    row("flex-wrap: wrap; align-items: center; gap: 8px; flex-shrink: 0;", row_)
}

fn button(host: &dyn Host, act: &Act, word: Word<'_>, id: &str, kind: ButtonType) -> Option<Dom> {
    let press = host.press(act)?;
    let mut button = Button::create(s(&host.word(word))).with_button_type(kind).with_on_click(press.data, press.callback);
    if let Some(held) = press.held {
        button = button.with_disabled(s(&held));
    }
    Some(button.dom().with_id(s(id)))
}

/// The cards in their bands.
pub fn view(host: &dyn Host, look: Look, mut cards: Vec<Card>) -> Dom {
    let prefix = host.prefix();
    let groups = plan::groups(&cards.iter().map(|card| (&card.part, &card.progress)).collect::<Vec<_>>());
    let fine: usize = groups.iter().filter(|group| group.band == Band::UpToDate).map(|group| group.cards.len()).sum();
    let mut out = Vec::new();
    let mut before: Option<Band> = None;
    for group in &groups {
        if before != Some(group.band) {
            match group.band {
                Band::Security => out.push(text(&host.word(Word::Security), &format!("font-weight: bold; font-size: 15px; color: {SECURITY_INK};")).with_id(s(&format!("{prefix}-security")))),
                Band::Rest => {}
                Band::UpToDate => out.extend(button(host, &Act::Fold, Word::UpToDate(fine), &format!("{prefix}-up-to-date"), ButtonType::Default).map(|fold| row("flex-shrink: 0;", vec![fold]))),
                Band::NotInstalled => out.push(text(&host.word(Word::NotInstalled), "font-weight: bold; font-size: 15px;")),
            }
            before = Some(group.band);
        }
        if group.band == Band::UpToDate && !look.open {
            continue;
        }
        let place = match &group.place {
            Where::ThisComputer => host.word(Word::ThisComputer),
            Where::Machine(name) | Where::Site(name) => name.clone(),
        };
        out.push(text(&place, "font-size: 12px; opacity: 0.75; font-weight: bold; margin-top: 4px;"));
        for at in &group.cards {
            let more = std::mem::take(&mut cards[*at].buttons);
            out.push(card(host, look, &cards[*at], more));
        }
    }
    column("gap: 8px; min-width: 0px; flex-shrink: 0;", out).with_id(s(&format!("{prefix}-update-list")))
}

const fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::App => "apps",
        Kind::Azci => "memory",
        Kind::Azproxy => "dns",
        Kind::Mail => "mail",
        Kind::System => "computer",
        Kind::Framework => "language",
        Kind::Plugin => "extension",
        Kind::Theme => "palette",
        Kind::Runtime => "settings",
    }
}

/// The line of versions: the installed one, and the newer one.
fn versions(host: &dyn Host, part: &Part) -> String {
    let have = match &part.have {
        Have::Version(version) => version.clone(),
        Have::NotKnown => host.word(Word::VersionNotKnown),
        Have::NotInstalled => host.word(Word::NotInstalled),
    };
    match &part.offer {
        Offer::Newer(newer) => format!("{have} \u{2192} {}", newer.version),
        Offer::NotLooked => format!("{have} \u{b7} {}", host.word(Word::NotLooked)),
        Offer::NoAnswer(_) => format!("{have} \u{b7} {}", host.word(Word::NoAnswer)),
        Offer::Elsewhere(who) => format!("{have} \u{b7} {}", host.word(Word::Elsewhere(who))),
        Offer::None => have,
    }
}

/// The small facts of a newer version: its size and for how long the part is away.
fn sizes(host: &dyn Host, newer: &Newer) -> Vec<String> {
    let size = newer.bytes.map(|bytes| host.word(Word::Bytes(bytes)));
    let away = newer.away_seconds.map(|seconds| host.word(Word::Away(seconds)));
    size.into_iter().chain(away).collect()
}

fn card(host: &dyn Host, look: Look, card: &Card, more: Vec<Dom>) -> Dom {
    let (prefix, part) = (host.prefix(), &card.part);
    let slug = plan::slug(&part.id);
    let mut words = vec![text(&part.name, "font-weight: bold;"), text(card.versions.as_deref().unwrap_or(&versions(host, part)), "font-size: 13px;")];
    let mut facts = card.facts.clone();
    let mut edge = "system:separator";
    if let Some(newer) = part.newer() {
        if !newer.news.is_empty() {
            words.push(text(&newer.news, "font-size: 13px; overflow-wrap: anywhere;"));
        }
        if let Weight::Security { holes } = &newer.weight {
            edge = SECURITY_INK;
            if !holes.is_empty() {
                words.push(text(&holes.join(", "), &format!("font-size: 12px; color: {SECURITY_INK}; overflow-wrap: anywhere;")));
            }
        }
        facts.extend(sizes(host, newer));
        match &part.way {
            Way::ByHand { command } => facts.push(command.clone()),
            Way::Flow | Way::Machine { .. } => {}
        }
    }
    if let Offer::NoAnswer(why) = &part.offer {
        words.push(text(why, "font-size: 12px; opacity: 0.75; overflow-wrap: anywhere;"));
    }
    if !facts.is_empty() {
        words.push(text(&facts.join(" \u{b7} "), "font-size: 12px; opacity: 0.75;"));
    }
    let running = match &card.progress {
        Progress::Rests => false,
        Progress::Runs(step) => {
            words.push(text(step, "font-size: 13px; font-weight: bold;").with_id(s(&format!("{prefix}-step-{slug}"))));
            true
        }
        Progress::Ended { verdict, text: said } => {
            let ink = match verdict {
                Verdict::Good => GOOD_INK,
                Verdict::WentBack | Verdict::Look => LOOK_INK,
            };
            words.push(text(said, &format!("font-size: 13px; color: {ink}; overflow-wrap: anywhere;")).with_id(s(&format!("{prefix}-result-{slug}"))));
            false
        }
    };
    let mut acts = Vec::new();
    if !running {
        if part.newer().is_some() {
            acts.extend(match &part.way {
                Way::Flow | Way::Machine { .. } => button(host, &Act::Update(part.id.clone()), Word::Update, &format!("{prefix}-update-{slug}"), ButtonType::Primary),
                Way::ByHand { .. } => button(host, &Act::Copy(part.id.clone()), Word::Copy, &format!("{prefix}-copy-{slug}"), ButtonType::Default),
            });
        }
        if let Some(kept) = &part.kept {
            acts.extend(button(host, &Act::Back(part.id.clone()), Word::Back(kept), &format!("{prefix}-revert-{slug}"), ButtonType::Default));
        }
        acts.extend(more);
    }
    let icon = if card.icon.is_empty() { icon_of(part.kind) } else { card.icon.as_str() };
    let head = row("gap: 10px; align-items: center; min-width: 0px; flex-grow: 1;", vec![Dom::create_icon(s(icon)), column("flex-grow: 1; min-width: 0px; gap: 2px;", words)]);
    let mut inside = vec![head];
    if !acts.is_empty() {
        inside.push(row("gap: 8px; flex-wrap: wrap; align-items: center; flex-shrink: 0;", acts));
    }
    let direction = if look.narrow { "column" } else { "row" };
    let align = if look.narrow { "stretch" } else { "center" };
    Dom::create_div()
        .with_css(format!(
            "display: flex; flex-direction: {direction}; align-items: {align}; gap: 10px; padding: 12px; border: 1px solid {edge}; border-radius: 8px; background: system:control-background; flex-shrink: 0; min-width: 0px; @theme(flora) {{ border-radius: 3px; background: system:window-background; }}"
        ))
        .with_children(DomVec::from_vec(inside))
        .with_id(s(&format!("{prefix}-row-{slug}")))
}

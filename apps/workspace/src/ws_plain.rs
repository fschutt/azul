//! The Overview of somebody who wants mail, files or a website and runs no servers (`azworkspace_core::wants::Depth::Plain`): one large card for
//! each, with how it stands in plain words and the one next step. What is behind it (the servers, the names, the records, the counts) stands
//! below behind "Show details".
//!
//! A card says the worst that is wrong with its thing, with the button that settles it. What is wrong and belongs to no card stands under the
//! cards, never behind the button.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Person, Server, ServerRole},
    checks::Level,
    pages::PageMode,
    wants::Want,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_guide::Step,
    ws_lines::{self, Kind, Line, MailState, Place},
    ws_look::{self, button, controls, dot, grey_dot, muted, primary},
    ws_nav::{For, Section, View},
    ws_shown::{has_groups, holds},
};

/// What a card is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Topic {
    Mail,
    Website,
    Files,
}

/// Every card, in the order of the sidebar.
pub(crate) static TOPICS: [Topic; 3] = [Topic::Mail, Topic::Website, Topic::Files];

impl Topic {
    /// The name scripts and ids know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Topic::Mail => "mail",
            Topic::Website => "website",
            Topic::Files => "files",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Topic::Mail => "azworkspace-plain-mail",
            Topic::Website => "azworkspace-plain-website",
            Topic::Files => "azworkspace-plain-files",
        }
    }

    /// Whoever wants one of these has the card from the start.
    const fn is_for(self) -> For {
        match self {
            Topic::Mail | Topic::Files => For::These(&[Want::Office, Want::Team]),
            Topic::Website => For::These(&[Want::Website]),
        }
    }

    /// Whether there is something in it already: then everybody has the card.
    fn is_there(self, ws: &Ws) -> bool {
        match self {
            Topic::Mail => holds(ws, Section::Mail),
            Topic::Website => holds(ws, Section::Pages),
            Topic::Files => has_groups(ws),
        }
    }

    /// The offer that sets it up. The guide leaves it out while the card has it.
    pub(crate) const fn step(self) -> Step {
        match self {
            Topic::Mail => Step::Email,
            Topic::Website => Step::Website,
            Topic::Files => Step::Files,
        }
    }
}

/// How a thing stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stands {
    /// Nobody has set it up.
    NotYet,
    /// It was begun.
    Begun,
    Works,
    /// Something is wrong with it, this bad.
    Broken(Level),
}

impl Stands {
    /// The name scripts know it by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Stands::NotYet => "not-yet",
            Stands::Begun => "begun",
            Stands::Works => "works",
            Stands::Broken(_) => "broken",
        }
    }

    /// What is seen to first: what is broken, then what was begun, then what is not there.
    const fn urgency(self) -> u8 {
        match self {
            Stands::Works => 0,
            Stands::NotYet => 1,
            Stands::Begun => 2,
            Stands::Broken(_) => 3,
        }
    }

    fn light(self) -> Dom {
        match self {
            Stands::NotYet => grey_dot(),
            Stands::Begun => dot(Level::Warn),
            Stands::Works => dot(Level::Ok),
            Stands::Broken(level) => dot(level),
        }
    }
}

/// The one next step of a card.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Next {
    /// The key of the words on its button.
    pub(crate) label: &'static str,
    pub(crate) act: Act,
}

/// A card, in words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Card {
    pub(crate) topic: Topic,
    pub(crate) stands: Stands,
    pub(crate) says: String,
    /// What there is to add: what is wrong, or the address of the website.
    pub(crate) about: Option<String>,
    pub(crate) next: Next,
    /// The line that it says, so that the list behind "Show details" is not counted twice.
    pub(crate) line: Option<String>,
}

/// The card that `line` belongs to. `None`: it belongs to none and is shown by itself.
fn topic_of(ws: &Ws, line: &Line) -> Option<Topic> {
    let for_mail = |server: &Server| server.roles.contains(&ServerRole::Mail);
    match &line.place {
        Place::Mail | Place::Domain(_) | Place::Programs(_) => Some(Topic::Mail),
        Place::Server(id) => ws.workspace.server(id).map(|server| if for_mail(server) { Topic::Mail } else { Topic::Website }),
        Place::Page(_) | Place::Network(_) => Some(Topic::Website),
        Place::Updates | Place::Alerts | Place::Runners | Place::Fleet | Place::People | Place::Group(_) | Place::Backup | Place::Recovery(_) | Place::NewKey | Place::OldKeys => None,
    }
}

/// The worst that is wrong with `topic`, the first of them when several are as bad.
fn worst<'a>(ws: &Ws, lines: &'a [Line], topic: Topic) -> Option<&'a Line> {
    let wrong = || lines.iter().filter(|line| line.kind() == Kind::Fault && topic_of(ws, line) == Some(topic));
    let level = wrong().map(|line| line.level).max()?;
    wrong().find(|line| line.level == level)
}

fn view_of(ws: &Ws, section: Section, view: View) -> Act {
    let number = ws.views_of(section).iter().position(|one| *one == view).unwrap_or(0);
    Act::OpenView(section, number)
}

fn mail(ws: &Ws) -> Card {
    let card = |stands, says: String, about, label, act| Card { topic: Topic::Mail, stands, says, about, next: Next { label, act }, line: None };
    if let Some(page) = ws.workspace.onboarding.resume_page() {
        let at = t_args("azworkspace-ob-back-lead", &[("page", Arg::from(page.number()))]);
        return card(Stands::Begun, t("azworkspace-mail-state-setting-up"), Some(at), "azworkspace-ob-continue", Act::Resume);
    }
    let state = ws_lines::mail_state(&ws.workspace);
    let boxes = ws.workspace.people.iter().filter(|person| Person::has_mailbox(person)).count();
    match state {
        MailState::NotSet => card(Stands::NotYet, t(state.words()), None, "azworkspace-area-mail-start", Act::Start(Step::Email)),
        MailState::SettingUp => card(Stands::Begun, t(state.words()), None, "azworkspace-ob-continue", Act::Open(Section::Mail)),
        MailState::Works | MailState::Trouble => {
            let stands = if state == MailState::Trouble { Stands::Broken(Level::Fail) } else { Stands::Works };
            let about = t_args("azworkspace-plain-mailboxes", &[("count", Arg::from(boxes))]);
            card(stands, t(state.words()), Some(about), "azworkspace-area-mail-add", view_of(ws, Section::Mail, View::Mailboxes))
        }
    }
}

fn website(ws: &Ws) -> Card {
    let card = |stands, says: String, about, label, act| Card { topic: Topic::Website, stands, says, about, next: Next { label, act }, line: None };
    let rows = ws.workspace.page_rows(ws.today());
    let level = rows.iter().map(|row| row.level).max().unwrap_or(Level::Ok);
    let stands = if level == Level::Ok { Stands::Works } else { Stands::Broken(level) };
    let see = |label| (label, Act::Open(Section::Pages));
    match rows.as_slice() {
        [] => card(Stands::NotYet, t("azworkspace-plain-website-none"), None, "azworkspace-guide-website", Act::Start(Step::Website)),
        [only] => {
            let online = level == Level::Ok && only.mode == PageMode::Proxy && !only.address.is_empty();
            let (label, act) = if online { ("azworkspace-open-website", Act::OpenUrl(format!("https://{}", only.address))) } else { see("azworkspace-plain-website-show") };
            let name = if only.address.is_empty() { &only.name } else { &only.address };
            card(stands, ws_look::say(&only.state), Some(name.clone()), label, act)
        }
        several => {
            let (label, act) = see("azworkspace-plain-websites-show");
            // the one that is worst off is named
            let named = several.iter().find(|row| level != Level::Ok && row.level == level).map(|row| format!("{}: {}", row.name, ws_look::say(&row.state)));
            card(stands, t_args("azworkspace-tile-pages", &[("count", Arg::from(several.len()))]), named, label, act)
        }
    }
}

fn files(ws: &Ws) -> Card {
    let card = |stands, says: String, label, act| Card { topic: Topic::Files, stands, says, about: None, next: Next { label, act }, line: None };
    let groups = ws.workspace.groups.groups.iter().filter(|group| group.kind != azworkspace_core::groups::GroupKind::Everyone).count();
    if groups == 0 {
        return card(Stands::NotYet, t("azworkspace-plain-files-none"), "azworkspace-guide-files", Act::Start(Step::Files));
    }
    let says = t_args("azworkspace-plain-files-groups", &[("count", Arg::from(groups))]);
    card(Stands::Works, says, "azworkspace-plain-files-show", view_of(ws, Section::People, View::Groups))
}

/// The cards for the person at the window, in the order of the sidebar.
pub(crate) fn shown(ws: &Ws, lines: &[Line]) -> Vec<Card> {
    let listed = TOPICS.iter().filter(|topic| topic.is_for().fits(&ws.workspace.wants) || topic.is_there(ws) || worst(ws, lines, **topic).is_some());
    let cards = listed.map(|topic| {
        let card = match topic {
            Topic::Mail => mail(ws),
            Topic::Website => website(ws),
            Topic::Files => files(ws),
        };
        match worst(ws, lines, *topic) {
            Some(line) => {
                let words = ws_look::say(&line.words);
                let about = if line.source.is_empty() { words } else { format!("{}: {words}", line.source) };
                // a setup that goes on stays the next step, and what is wrong is said beside it
                let next = if card.stands == Stands::Begun { card.next } else { Next { label: line.button(), act: Act::Fix(line.id.clone()) } };
                Card { stands: Stands::Broken(line.level), about: Some(about), next, line: Some(line.id.clone()), ..card }
            }
            None => card,
        }
    });
    // what a person may not set up is not offered
    cards.filter(|card| card.stands != Stands::NotYet || crate::ws_rights::refused(ws, &card.next.act).is_none()).collect()
}

/// The lines that no card says: the ones of no card, which are always shown, and the ones that stand behind "Show details".
pub(crate) fn others<'a>(ws: &Ws, lines: &'a [Line], cards: &[Card]) -> (Vec<&'a Line>, Vec<&'a Line>) {
    let of_a_card = |line: &Line| topic_of(ws, line).is_some_and(|topic| cards.iter().any(|card| card.topic == topic));
    let said = |line: &Line| cards.iter().any(|card| card.line.as_deref() == Some(line.id.as_str()));
    let open = lines.iter().filter(|line| line.level != Level::Ok && !said(line));
    open.partition(|line| !of_a_card(line))
}

/// The cards, side by side where there is room. The most urgent one has the main button.
pub(crate) fn draw(app: &RefAny, cards: &[Card]) -> Dom {
    let first = cards.iter().map(|card| card.stands.urgency()).max().unwrap_or(0);
    let main = cards.iter().position(|card| card.stands.urgency() == first && card.stands != Stands::Works);
    let boxes = cards.iter().enumerate().map(|(at, card)| one(app, card, main == Some(at))).collect();
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 14px; flex-shrink: 0;")
        .with_children(DomVec::from_vec(boxes))
        .with_id("workspace-plain")
}

fn one(app: &RefAny, card: &Card, is_main: bool) -> Dom {
    let id = format!("workspace-plain-{}", card.topic.name());
    let icon = Dom::create_icon(AzString::from(card.topic.step().icon())).with_css("font-size: 28px; width: 28px; flex-shrink: 0; opacity: 0.85;");
    let title = pieces::flex_row("gap: 12px; align-items: center;", vec![icon, pieces::block("font-size: 19px; font-weight: bold;", pieces::text(t(card.topic.title())))]);
    let state = pieces::flex_row(
        "gap: 9px; align-items: center; min-width: 0px; align-self: stretch;",
        vec![card.stands.light(), pieces::block("font-size: 15px; flex: 1 1 0px; min-width: 0px;", pieces::text(card.says.as_str())).with_id(format!("{id}-state").as_str())],
    );
    let mut rows = vec![title, state];
    rows.extend(card.about.as_ref().map(|about| muted(about).with_id(format!("{id}-about").as_str())));
    let go = format!("{id}-go");
    let press = if is_main { primary(app, card.next.label, &go, card.next.act.clone()) } else { button(app, card.next.label, &go, card.next.act.clone()) };
    // the buttons of the cards stand on one line
    rows.push(pieces::block("flex-grow: 1; min-height: 4px;", pieces::text("")));
    rows.push(controls(vec![press]));
    pieces::column(
        "gap: 10px; padding: 18px; min-width: 240px; min-height: 168px; flex-grow: 1; flex-basis: 0px; align-items: flex-start; border: 1px solid system:separator; border-radius: 12px; box-sizing: border-box;",
        rows,
    )
    .with_id(id.as_str())
}

#[cfg(test)]
#[path = "ws_plain_test.rs"]
mod ws_plain_test;

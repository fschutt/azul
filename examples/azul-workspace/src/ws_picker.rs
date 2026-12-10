//! Page 4 of the first setup: "Who looks after your domain?". The user types the domain and the
//! app looks it up (the name servers say who keeps the DNS, the registry says who sold it), or
//! picks the company from the list, or says that the DNS is their own, or that there is no domain
//! yet. A name that is wanted is checked ("looks free" is no promise), the seller's page opens in
//! the browser, and the app waits for the name to appear.
//!
//! The list, the matching of the name servers and the sentences are the core crate's (`presets`,
//! `domain_facts`). This file holds what the page knows while the window runs and draws the
//! page. A plain function of the state decides what the answers of the worker change.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Page,
    checks::Level,
    domain_facts::{Availability, DomainFacts, Next, PollPlan, Verdict, WaitStep},
    presets::{self, Api, DnsHost, Preset},
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_look::{self, button, button_text, code, controls, dot, field, grey_dot, heading, muted, plain, pressable},
    Manager,
};

/// How many checked names the page keeps: the newest.
pub(crate) const NAMES_KEPT: usize = 8;

/// What the user chose to do about the DNS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A company of the list (its id in `presets`).
    Provider(&'static str),
    /// "I manage my DNS myself": the lines to copy.
    Advanced,
}

/// Which of the three screens of the page is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The list of companies.
    #[default]
    List,
    /// "I do not have a domain yet": names to check, sellers to open.
    NoDomain,
    /// The name was bought at a seller's page: waiting for it to appear.
    Waiting,
}

/// The name the app waits for.
#[derive(Clone, Debug)]
pub(crate) struct Wait {
    pub(crate) name: String,
    /// When the waiting began (seconds since 1970).
    pub(crate) since: u64,
    /// When the window looks again by itself.
    pub(crate) next_look: u64,
    /// What the last look found, in words.
    pub(crate) last: Option<Words>,
    /// The name was registered long ago: the user says whether it is theirs.
    pub(crate) ask: Option<Box<DomainFacts>>,
}

/// What page 4 knows while the window runs. Nothing of it is saved: the domain typed is, with the
/// first setup; the company chosen is kept with the domain when the page is left.
#[derive(Clone, Debug, Default)]
pub(crate) struct Picker {
    pub(crate) mode: Mode,
    pub(crate) pick: Option<Pick>,
    /// What the last look at the typed domain found.
    pub(crate) facts: Option<Box<DomainFacts>>,
    /// The names checked, the newest last.
    pub(crate) names: Vec<Availability>,
    /// Why a check of a name could not be made.
    pub(crate) failed_name: Option<Words>,
    /// The name whose sellers are shown.
    pub(crate) chosen_name: Option<String>,
    pub(crate) wait: Option<Wait>,
}

impl Picker {
    /// The company chosen, when one is.
    pub(crate) fn preset(&self) -> Option<&'static Preset> {
        match self.pick {
            Some(Pick::Provider(id)) => presets::by_id(id),
            _ => None,
        }
    }

    /// What the look at the typed domain found: the company the name servers point to is chosen,
    /// names no row knows lead to the lines to copy, a name without name servers chooses nothing.
    pub(crate) fn identified(&mut self, facts: Box<DomainFacts>) {
        self.pick = match facts.next() {
            Next::Provider(preset) => Some(Pick::Provider(preset.id)),
            Next::Advanced if matches!(facts.dns_host, DnsHost::None) => None,
            Next::Advanced => Some(Pick::Advanced),
        };
        self.facts = Some(facts);
    }

    /// What the check of a name found: the newest is last, one name is kept once, the list is capped.
    pub(crate) fn available(&mut self, found: Box<Availability>) {
        self.failed_name = None;
        self.names.retain(|a| a.name != found.name);
        self.chosen_name = Some(found.name.clone());
        self.names.push(*found);
        if self.names.len() > NAMES_KEPT {
            let extra = self.names.len() - NAMES_KEPT;
            self.names.drain(..extra);
        }
    }

    /// The waiting for `name` begins.
    pub(crate) fn begin_wait(&mut self, name: &str, now: u64) {
        self.mode = Mode::Waiting;
        self.chosen_name = Some(name.to_string());
        self.wait = Some(Wait {
            name: name.to_string(),
            since: now,
            next_look: now.saturating_add(PollPlan::default().next_in(0)),
            last: None,
            ask: None,
        });
    }

    /// What one look of the waiting found. The domain to put into the field is returned when the
    /// name appeared and the page goes back to the list.
    pub(crate) fn waited(&mut self, result: Result<Box<WaitStep>, Words>, now: u64) -> Option<String> {
        let wait = self.wait.as_mut()?;
        wait.next_look = now.saturating_add(PollPlan::default().next_in(now.saturating_sub(wait.since)));
        match result {
            Err(words) => {
                wait.last = Some(words);
                None
            }
            Ok(step) => match *step {
                WaitStep::NotYet(words) => {
                    wait.last = Some(words);
                    wait.ask = None;
                    None
                }
                WaitStep::Appeared { facts, .. } => self.accept(Box::new(facts)),
                WaitStep::AskIfYours { facts, say, .. } => {
                    wait.last = Some(say);
                    wait.ask = Some(Box::new(facts));
                    None
                }
            },
        }
    }

    /// The name is the user's: the page goes back to the list with what was found.
    pub(crate) fn accept(&mut self, facts: Box<DomainFacts>) -> Option<String> {
        let domain = facts.domain.clone();
        self.identified(facts);
        self.wait = None;
        self.mode = Mode::List;
        Some(domain)
    }
}

/// The name to look at now, if the page is waiting for it and the time has come. A sample run
/// never looks by itself: it has nothing to ask.
pub(crate) fn wait_due(ws: &Ws, now: u64) -> Option<String> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || !ws.onboarding_open {
        return None;
    }
    let setup = &ws.workspace.onboarding;
    if setup.stopped || setup.page != Page::WebAddress || ws.onboard.picker.mode != Mode::Waiting {
        return None;
    }
    let wait = ws.onboard.picker.wait.as_ref()?;
    (wait.ask.is_none() && now >= wait.next_look).then(|| wait.name.clone())
}

/// Why Next waits on this page, as a key (`None`: it does not).
pub(crate) fn blocked(ws: &Ws) -> Option<&'static str> {
    match ws.onboard.picker.mode {
        Mode::List => None,
        Mode::NoDomain => Some("azworkspace-pick-need-name"),
        Mode::Waiting => Some("azworkspace-pick-need-wait"),
    }
}

/// The words of the main button: "Continue with Cloudflare" when a company is chosen.
pub(crate) fn next_label(ws: &Ws) -> Option<String> {
    let preset = ws.onboard.picker.preset().filter(|_| ws.onboard.picker.mode == Mode::List)?;
    Some(t_args("azworkspace-pick-continue-with", &[("host", Arg::from(preset.name))]))
}

/// What page 4 holds.
pub(crate) fn content(m: &Manager, app: &RefAny) -> Vec<Dom> {
    match m.ws.onboard.picker.mode {
        Mode::List => list(m, app),
        Mode::NoDomain => no_domain(m, app),
        Mode::Waiting => waiting(m, app),
    }
}

/// The list of companies, the field and the three plain lines.
fn list(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    let picker = &ws.onboard.picker;
    let mut out = vec![controls(vec![
        field(app, Field::Domain, &ws.drafts.domain, "azworkspace-domain-field", "azworkspace-domain-placeholder", "workspace-ob-domain", "gap: 3px; flex-grow: 1; min-width: 220px;"),
        button(app, "azworkspace-ob-quick-address", "workspace-ob-quick-button", Act::QuickAddress),
    ])];
    out.extend(crate::ws_onboard_ui::quick_line(m));
    if let (Some(facts), Some(preset)) = (&picker.facts, picker.preset()) {
        if matches!(facts.next(), Next::Provider(found) if found.id == preset.id) {
            out.push(muted(&t_args("azworkspace-pick-picked", &[("host", Arg::from(preset.name))])));
        }
    }
    let tiles: Vec<Dom> = presets::PRESETS.iter().map(|p| tile(app, p, picker.pick == Some(Pick::Provider(p.id)))).collect();
    out.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px;")
            .with_children(DomVec::from_vec(tiles))
            .with_id("workspace-pick-tiles"),
    );
    out.extend(what_next(app, picker));
    out.push(controls(vec![
        button(app, "azworkspace-choice-no-domain", "workspace-pick-no-domain", Act::NoDomain),
        button(app, "azworkspace-choice-do-not-know", "workspace-pick-do-not-know", Act::QuickAddress),
        button(app, "azworkspace-choice-manage-myself", "workspace-pick-manage-myself", Act::Pick(Pick::Advanced)),
    ]));
    out
}

/// One company as a tile: its name as the company writes it, and the reason under the first.
fn tile(app: &RefAny, preset: &Preset, on: bool) -> Dom {
    let mut inside = vec![pieces::block("font-weight: bold;", pieces::text(preset.name))];
    if preset.api == Api::Native {
        inside.push(pieces::block("font-size: 11px; color: #2e7d32;", pieces::text(t("azworkspace-choice-native-reason"))));
    }
    let boxed = pieces::column(
        &format!(
            "gap: 2px; padding: 10px 12px; border-radius: 8px; flex: 1 1 150px; min-width: 150px; box-sizing: border-box; border: {};",
            if on { "2px solid #3a5aaa" } else { "1px solid rgba(127, 127, 127, 0.4)" }
        ),
        inside,
    );
    let id = format!("workspace-pick-{}", preset.id);
    pressable(app, boxed, preset.name, Act::Pick(Pick::Provider(preset.id))).with_id(id.as_str())
}

/// What happens after the choice, in one calm sentence, and the way out of it.
fn what_next(app: &RefAny, picker: &Picker) -> Vec<Dom> {
    match picker.pick {
        Some(Pick::Provider(id)) => {
            let Some(preset) = presets::by_id(id) else { return Vec::new() };
            let key = if preset.api == Api::Native { "azworkspace-pick-native-next" } else { "azworkspace-pick-rows-next" };
            let mut out = vec![plain(&t_args(key, &[("host", Arg::from(preset.name))])).with_id("workspace-pick-next")];
            if preset.api == Api::Native {
                out.push(controls(vec![button(app, "azworkspace-pick-show-lines", "workspace-pick-show-lines", Act::Pick(Pick::Advanced))]));
            }
            out
        }
        Some(Pick::Advanced) => vec![plain(&t("azworkspace-pick-advanced-next")).with_id("workspace-pick-next")],
        None => Vec::new(),
    }
}

/// The dot and the short word of one checked name.
pub(crate) fn verdict_marks(verdict: Verdict) -> (Dom, &'static str) {
    match verdict {
        Verdict::LooksFree => (dot(Level::Ok), "azworkspace-name-looks-free"),
        Verdict::Taken => (dot(Level::Fail), "azworkspace-name-taken"),
        Verdict::CannotTell => (grey_dot(), "azworkspace-name-cannot-tell"),
    }
}

/// "I do not have a domain yet": a name to check, the answers, the sellers of a name that looks free.
fn no_domain(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    let picker = &ws.onboard.picker;
    let mut out = vec![
        heading(&t("azworkspace-name-title")),
        muted(&t("azworkspace-name-lead")),
        controls(vec![
            field(app, Field::Idea, &ws.drafts.idea, "azworkspace-name-field", "azworkspace-name-placeholder", "workspace-name-idea", "gap: 3px; flex-grow: 1; min-width: 220px;"),
            button(app, "azworkspace-name-check", "workspace-name-check", Act::CheckName),
        ]),
    ];
    if let Some(words) = &picker.failed_name {
        out.push(pieces::flex_row("gap: 8px;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id("workspace-name-failed"));
    }
    for (i, found) in picker.names.iter().enumerate().rev() {
        let (mark, word) = verdict_marks(found.verdict);
        let on = picker.chosen_name.as_deref() == Some(found.name.as_str());
        let row = pieces::flex_row(
            &format!(
                "gap: 10px; align-items: center; padding: 8px 10px; border-radius: 6px; border: {};",
                if on { "2px solid #3a5aaa" } else { "1px solid rgba(127, 127, 127, 0.35)" }
            ),
            vec![mark, pieces::block("flex-grow: 1; min-width: 0px;", code(&found.name)), muted(&t(word))],
        );
        let id = format!("workspace-name-{i}");
        out.push(pressable(app, row, &found.name, Act::SelectName(found.name.clone())).with_id(id.as_str()));
    }
    if picker.names.len() >= NAMES_KEPT {
        out.push(muted(&t_args("azworkspace-name-kept", &[("count", Arg::from(NAMES_KEPT))])));
    }
    if let Some(found) = picker.chosen_name.as_ref().and_then(|name| picker.names.iter().find(|a| &a.name == name)) {
        out.push(plain(&ws_look::say(&found.words())).with_id("workspace-name-verdict"));
        for note in &found.notes {
            out.push(muted(&ws_look::say(note)));
        }
        if found.verdict != Verdict::Taken {
            out.extend(crate::ws_buy_page::offer(m, app, &found.name));
            out.extend(sellers(app, &found.name));
        }
    }
    out.extend(crate::ws_buy_page::purchases(m, app));
    out.push(controls(vec![button(app, "azworkspace-name-back", "workspace-name-back", Act::BackToList)]));
    out
}

/// "Buy somewhere else": one button for each seller, which opens the seller's page with the name filled in.
fn sellers(app: &RefAny, name: &str) -> Vec<Dom> {
    let cards = presets::seller_cards(name);
    let mut buttons: Vec<Dom> = cards
        .iter()
        .map(|card| {
            let id = format!("workspace-seller-{}", card.id);
            button_text(app, card.name, &id, Act::OpenSeller { url: card.link.clone(), name: name.to_string() })
        })
        .collect();
    // a page that may not fill in the name: the name is copied by the button
    if cards.iter().any(|card| card.copy_name) {
        buttons.push(button(app, "azworkspace-name-copy", "workspace-seller-copy", Act::CopyText(name.to_string())));
    }
    vec![
        heading(&t("azworkspace-name-buy-title")),
        muted(&t("azworkspace-name-buy-note")),
        controls(buttons),
        controls(vec![button(app, "azworkspace-name-bought", "workspace-name-bought", Act::Bought(name.to_string()))]),
    ]
}

/// The waiting screen: the name, what the last look found, "Look now".
fn waiting(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let picker = &m.ws.onboard.picker;
    let Some(wait) = &picker.wait else {
        return vec![controls(vec![button(app, "azworkspace-name-back", "workspace-name-back", Act::BackToList)])];
    };
    let mut out = vec![
        heading(&t_args("azworkspace-wait-title", &[("name", Arg::from(wait.name.as_str()))])),
        muted(&t("azworkspace-wait-lead")),
    ];
    if let Some(words) = &wait.last {
        out.push(pieces::flex_row("gap: 8px;", vec![grey_dot(), plain(&ws_look::say(words))]).with_id("workspace-wait-last"));
    }
    if wait.ask.is_some() {
        out.push(controls(vec![
            button(app, "azworkspace-wait-yes", "workspace-wait-yes", Act::WaitYes),
            button(app, "azworkspace-wait-no", "workspace-wait-no", Act::WaitNo),
        ]));
    } else {
        out.push(controls(vec![
            button(app, "azworkspace-wait-look", "workspace-wait-look", Act::WaitLook),
            button(app, "azworkspace-name-back", "workspace-name-back", Act::BackToList),
        ]));
    }
    out
}

#[cfg(test)]
#[path = "ws_picker_test.rs"]
mod ws_picker_test;

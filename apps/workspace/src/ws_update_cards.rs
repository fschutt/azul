//! What can be updated, as the cards of the shared list (`azlin_update_list`): the apps of this computer, azproxy and azci on each server, the mail
//! server, the system of a server, and what a site is made with. This file only gathers what other screens hold already, and says which button does what;
//! the work is theirs: `apps`, the servers (`ws_fleet`), the machines (`ws_mesh`), the mail server (`ws_upgrade`).

use azlin_update_flow::{
    flow::End,
    journal::Stage,
    part::{Have, Kind, Newer, Offer, Part, Way, Weight, Where},
};
use azlin_update_list::{Act as ListAct, Card, Host, Press, Progress, Verdict, Word};
use azul::{callbacks::ButtonOnClickCallbackType, file::DiskSpace, prelude::*};
use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::{
    admin_model::{Server, ServerRole},
    fleet::{Node, SiteChoice, SiteParts, Standing, Step},
    installs::Program,
    mesh::{Machine, MachineState, UpdateState},
    upgrade::{self, UpgradeState},
};

use crate::{
    apps,
    model::{self, Installed, Status},
    ws::Ws,
    ws_actions::Act,
    ws_fleet::{self, FleetAct, FleetUi},
    ws_look::{self, say},
    ws_mesh::{MeshAct, MeshUi, Named},
    ws_upgrade::UpAct,
    ws_versions, Manager,
};

fn part(id: String, kind: Kind, name: String, place: Where, have: Have, offer: Offer) -> Part {
    Part { id, kind, name, place, have, offer, way: Way::Flow, kept: None }
}

fn newer(version: String, weight: Weight) -> Offer {
    Offer::Newer(Newer { version, weight, news: String::new(), bytes: None, away_seconds: None })
}

// ---- the apps ----

/// An app that the manager updates. One that somebody else installed keeps its own card (`ws_updates`).
pub(crate) fn app_part(a: &Installed, name: String) -> Part {
    let offer = match &a.status {
        Status::Unchecked | Status::Checking => Offer::NotLooked,
        Status::Working | Status::UpToDate | Status::Skipped(_) => Offer::None,
        Status::Available(release) | Status::Staged(release) => {
            let news = release.notes_in(&azul_appkit::l10n::locale()).first().map(ToString::to_string).unwrap_or_default();
            Offer::Newer(Newer { version: release.version.clone(), weight: Weight::Ordinary, news, bytes: None, away_seconds: None })
        }
        Status::Failed(why) => Offer::NoAnswer(why.clone()),
    };
    let kept = a.previous.clone().filter(|_| a.is_managed() && !a.entry.is_retired());
    Part { kept, ..part(a.entry.key.to_string(), Kind::App, name, Where::ThisComputer, Have::Version(a.registration.version.clone()), offer) }
}

// ---- azproxy ----

fn proxy_card(ws: &Ws, proxy: &str) -> Card {
    let st = &ws.fleet_ui;
    let server = ws.workspace.server_of_program(proxy, Program::Azproxy).map_or(proxy, |server| server.name.as_str());
    let (have, offer, kept) = match st.seen.get(proxy) {
        None => (Have::NotKnown, Offer::NotLooked, None),
        Some(Err(words)) => (Have::NotKnown, Offer::NoAnswer(say(words)), None),
        Some(Ok(seen)) => {
            let version = seen.nodes.iter().find(|node| node.node == Node::Azproxy).map(|node| node.version.clone());
            let is_known = seen.nodes.iter().any(|node| node.standing != Standing::Unknown);
            let offer = match (seen.outdated(), st.release()) {
                (true, Some(release)) => newer(release.version.clone(), Weight::Ordinary),
                (true, None) => Offer::NotLooked,
                (false, _) if is_known => Offer::None,
                (false, _) => Offer::NoAnswer(st.newest.as_ref().and_then(|newest| newest.as_ref().err()).map(say).unwrap_or_default()),
            };
            (version.map_or(Have::NotKnown, Have::Version), offer, seen.kept.clone())
        }
    };
    let mut card = Card::of(Part { kept, ..part(format!("azproxy@{proxy}"), Kind::Azproxy, "azproxy".to_string(), Where::Machine(server.to_string()), have, offer) });
    let step = st.run.as_ref().and_then(|run| run.steps.get(proxy).map(|step| (run.running, step)));
    card.progress = step.map_or(Progress::Rests, |(is_running, step)| {
        let text = say(&step.words());
        let ended = |verdict| Progress::Ended { verdict, text: text.clone() };
        match step {
            Step::Updating | Step::Preparing | Step::Watching if is_running => Progress::Runs(text),
            Step::Updating | Step::Preparing | Step::Watching | Step::Broken(_) | Step::Unknown(_) | Step::NoProgram | Step::Failed(_) => ended(Verdict::Look),
            Step::Updated => ended(Verdict::Good),
            Step::RolledBack(_) | Step::TakenBack => ended(Verdict::WentBack),
            Step::Current | Step::Skipped => Progress::Rests,
        }
    });
    if card.part.newer().is_some() {
        // the program ends its connections before the new one starts
        card.facts.push(t("azworkspace-part-uploads-cut"));
    }
    card
}

/// The group that the proxy is updated and taken back with.
fn group_of(ws: &Ws, proxy: &str) -> Option<String> {
    ws_fleet::groups(&ws.workspace).into_iter().find(|id| ws_fleet::proxies_of(&ws.workspace, id).iter().any(|one| one == proxy))
}

// ---- azci ----

fn azci_card(st: &MeshUi, machine: &Machine) -> Card {
    let have = machine.version.clone().map_or(Have::NotKnown, Have::Version);
    let offer = match &machine.update {
        UpdateState::Available(version) => newer(version.clone(), Weight::Ordinary),
        UpdateState::Current | UpdateState::Updating | UpdateState::Other(_) => Offer::None,
        UpdateState::Failed | UpdateState::Unknown => match machine.state {
            MachineState::Unasked | MachineState::Unconfirmed => Offer::NotLooked,
            MachineState::Idle | MachineState::Running(_) | MachineState::Silent(_) => Offer::NoAnswer(String::new()),
            MachineState::Refused(ref why) => Offer::NoAnswer(say(why)),
        },
    };
    let mut card = Card::of(part(format!("azci@{}", machine.id), Kind::Azci, "azci".to_string(), Where::Machine(machine.name.clone()), have, offer));
    card.progress = match &machine.update {
        UpdateState::Updating => Progress::Runs(t("azworkspace-fleet-step-updating")),
        UpdateState::Failed => Progress::Ended { verdict: Verdict::Look, text: t("azworkspace-fleet-step-failed") },
        UpdateState::Current | UpdateState::Available(_) | UpdateState::Other(_) | UpdateState::Unknown => Progress::Rests,
    };
    if let Some(end) = st.ended.get(&machine.id) {
        card.progress = Progress::Ended { verdict: end.verdict, text: say(&end.words) };
    }
    if st.updating.as_ref() == Some(&machine.id) {
        card.progress = Progress::Runs(t("azworkspace-fleet-step-updating"));
    }
    card
}

// ---- the mail server and the system ----

fn server_cards(ws: &Ws, server: &Server) -> Vec<Card> {
    let place = || Where::Machine(server.name.clone());
    let look = ws.versions.iter().find(|look| look.server == server.id);
    let facts = look.and_then(|look| look.facts.as_ref().ok());
    let no_answer = look.and_then(|look| look.facts.as_ref().err()).map(say);
    let mut cards = Vec::new();
    if server.roles.contains(&ServerRole::Mail) {
        let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
        let full = upgrade::card(&ws_versions::refresh_of(&ws.releases), &ws.services.approved, facts, now, false);
        let security = ws_versions::security_of(ws, server);
        let newest = full.newest.as_ref().map(|newest| newest.tag.trim_start_matches('v').to_string());
        let weight = || if security.is_some() { Weight::Security { holes: Vec::new() } } else { Weight::Ordinary };
        let offer = match (full.state, newest, no_answer) {
            (UpgradeState::Available, Some(newest), _) => newer(newest, weight()),
            (UpgradeState::Current | UpgradeState::Ahead, _, _) => Offer::None,
            (_, _, Some(why)) => Offer::NoAnswer(why),
            (UpgradeState::Available | UpgradeState::Unknown, _, None) => Offer::NotLooked,
        };
        let have = full.installed.map(|version| version.to_string()).or_else(|| server.install.version.clone()).map_or(Have::NotKnown, Have::Version);
        let mut card = Card::of(part(format!("mail@{}", server.id), Kind::Mail, t("azworkspace-versions-mail"), place(), have, offer));
        if let Some(line) = security {
            card.facts.push(say(&line.words));
        }
        if ws.upgrade.runs_on(&server.id) {
            card.progress = Progress::Runs(t("azworkspace-upgrade-card-running"));
        }
        cards.push(card);
    }
    // a server without apt, like one with Alpine, reports no packages and gets no card for them
    if let Some(updates) = facts.and_then(|facts| facts.updates.map(|count| (count, facts.security.unwrap_or(0)))) {
        let (count, holes) = updates;
        let packages = |count: u32| t_args("azworkspace-part-packages", &[("count", Arg::from(count))]);
        let mut card = Card::of(part(
            format!("system@{}", server.id),
            Kind::System,
            t("azworkspace-versions-system"),
            place(),
            Have::NotKnown,
            match (count, holes) {
                (0, _) => Offer::None,
                (count, 0) => newer(packages(count), Weight::Ordinary),
                (count, _) => newer(packages(count), Weight::Security { holes: Vec::new() }),
            },
        ));
        card.versions = Some(match (count, holes) {
            (0, _) => t("azworkspace-part-current"),
            (count, 0) => packages(count),
            (count, holes) => format!("{} \u{b7} {}", packages(count), t_args("azworkspace-part-security-count", &[("count", Arg::from(holes))])),
        });
        if facts.is_some_and(|facts| facts.restart_needed) {
            card.facts.push(t("azworkspace-part-restart"));
        }
        if count > 0 {
            // the person gets the command to type. Updates of system packages by azci itself (`Way::Machine`) come later
            card.part.way = Way::ByHand { command: ws_versions::OS_COMMAND.to_string() };
        }
        cards.push(card);
    }
    cards
}

// ---- the sites ----

fn stage_words(stage: Option<Stage>) -> String {
    t(match stage {
        None | Some(Stage::Known) => "azworkspace-site-step-before",
        Some(Stage::Closing | Stage::Keeping) => "azworkspace-site-step-copy",
        Some(Stage::PuttingIn) => "azworkspace-site-step-putting-in",
        Some(Stage::PutIn | Stage::Opening | Stage::Opened) => "azworkspace-site-step-after",
        Some(Stage::GoingBack | Stage::OldInPlace) => "azworkspace-site-step-back",
    })
}

/// Whether the part is one of what an update was about. A way back is about the whole site: its first part says it.
fn is_about(ids: &[String], id: &str, is_first: bool) -> bool {
    if ids.is_empty() { is_first } else { ids.iter().any(|one| one == id) }
}

fn site_cards(ws: &Ws, app: &RefAny, site: &SiteParts) -> Vec<Card> {
    let st = &ws.fleet_ui;
    let of = |(at, one): (usize, &Part)| {
        let mut card = Card::of(one.clone());
        let slug = azlin_update_list::plan::slug(&one.id);
        if let Some(ended) = st.site_ended.get(&site.host).filter(|ended| is_about(&ended.parts, &one.id, at == 0)) {
            let verdict = match ended.report.end {
                End::Done { .. } => Verdict::Good,
                End::WentBack { .. } | End::StayedOld { .. } => Verdict::WentBack,
                End::Undecided { .. } | End::Broken { .. } => Verdict::Look,
            };
            card.progress = Progress::Ended { verdict, text: say(&ws_fleet::site_words(&site.host, &ended.report)) };
        }
        if let (0, Some((from, to))) = (at, &site.open) {
            card.progress = Progress::Ended { verdict: Verdict::Look, text: t_args("azworkspace-site-update-waits", &[("site", Arg::from(site.host.as_str())), ("from", Arg::from(from.as_str())), ("to", Arg::from(to.as_str()))]) };
            let choose = |choice| Act::Fleet(FleetAct::ChooseSite { host: site.host.clone(), choice });
            card.buttons = vec![
                ws_look::button(app, "azworkspace-site-go-back", &format!("workspace-back-{slug}"), choose(SiteChoice::Back)),
                ws_look::button(app, "azworkspace-site-keep-new", &format!("workspace-stay-{slug}"), choose(SiteChoice::Stay)),
            ];
        }
        if let Some(run) = st.site_run.as_ref().filter(|run| run.host == site.host && is_about(&run.parts, &one.id, at == 0)) {
            card.progress = Progress::Runs(stage_words(run.stage));
        }
        // what waits for a person is decided first
        if site.open.is_some() {
            card.part.kept = None;
        }
        card
    };
    site.parts.iter().enumerate().map(of).collect()
}

// ---- all of them ----

/// The cards of machines, proxies, servers and sites. The apps of this computer have their own in `ws_updates`.
pub(crate) fn elsewhere(ws: &Ws, app: &RefAny) -> Vec<Card> {
    let groups = ws_fleet::groups(&ws.workspace);
    let proxies = groups.iter().flat_map(|id| ws_fleet::proxies_of(&ws.workspace, id)).collect::<std::collections::BTreeSet<_>>();
    let mut cards: Vec<Card> = proxies.iter().map(|proxy| proxy_card(ws, proxy)).collect();
    cards.extend(ws.mesh_ui.machines.iter().map(|machine| azci_card(&ws.mesh_ui, machine)));
    cards.extend(ws.workspace.servers.iter().flat_map(|server| server_cards(ws, server)));
    cards.extend(ws.fleet_ui.sites.iter().flatten().flatten().flat_map(|site| site_cards(ws, app, site)));
    cards
}

/// How many parts the one button for everything updates: the apps, azproxy, azci and the sites. The mail server and the system of a server have steps
/// of their own that a person answers.
pub(crate) fn count_all(m: &Manager) -> usize {
    let fleet: &FleetUi = &m.ws.fleet_ui;
    let proxies: usize = ws_fleet::groups(&m.ws.workspace).iter().map(|id| ws_fleet::tally(fleet, &m.ws.workspace, id).outdated).sum();
    let sites: usize = ws_fleet::outdated_sites(fleet).iter().map(|(_, parts)| parts.len()).sum();
    apps::updatable_count(m) + proxies + ws_fleet::outdated_machines(&m.ws.mesh_ui.machines).len() + sites
}

/// Whether something that the servers' "Update all" does is there to do.
fn is_late_elsewhere(ws: &Ws) -> bool {
    let fleet = &ws.fleet_ui;
    ws_fleet::groups(&ws.workspace).iter().any(|id| ws_fleet::tally(fleet, &ws.workspace, id).outdated > 0)
        || !ws_fleet::outdated_sites(fleet).is_empty()
        || !ws_fleet::outdated_machines(&ws.mesh_ui.machines).is_empty()
}

/// The window as the host of the list.
pub(crate) struct Window<'a> {
    pub(crate) m: &'a Manager,
    pub(crate) app: &'a RefAny,
}

impl Window<'_> {
    fn act(&self, act: Act, held: Option<String>) -> Press {
        let (data, callback, refused) = ws_look::press(self.app, act);
        Press { data, callback, held: refused.or(held) }
    }

    fn own(&self, callback: ButtonOnClickCallbackType, held: Option<String>) -> Press {
        Press { data: self.app.clone(), callback, held }
    }

    /// What a press on the part with this id does.
    fn on_part(&self, id: &str, is_back: bool) -> Option<Press> {
        let ws = &self.m.ws;
        if let Some(entry) = model::entry(id) {
            if !self.m.apps.iter().any(|a| a.entry.key == entry.key && a.is_managed()) {
                return None;
            }
            let held = self.m.busy.then(|| t("azworkspace-busy"));
            let callback: ButtonOnClickCallbackType = if is_back { apps::on_revert } else { apps::on_update };
            return Some(Press { data: apps::row_ref(self.app, entry.key), callback, held });
        }
        let (what, place) = id.split_once('@')?;
        let held = ws.fleet_ui.running().then(|| t("azworkspace-busy"));
        let act = match (what, is_back) {
            ("azproxy", true) => Act::Fleet(FleetAct::AskBack(group_of(ws, place)?)),
            ("azproxy", false) => Act::Fleet(FleetAct::UpdateThese { group: group_of(ws, place)?, proxies: vec![place.to_string()] }),
            ("azci", false) => Act::Mesh(MeshAct::Update(ws.mesh_ui.machines.iter().find(|machine| machine.id == place).map(Named::of)?)),
            ("mail", false) => Act::Upgrade(UpAct::Open(place.to_string())),
            // the update that a machine makes itself has its press here, when it is built
            ("azci" | "mail", true) | ("system", true | false) => return None,
            (_, true) => Act::Fleet(FleetAct::ChooseSite { host: place.to_string(), choice: SiteChoice::Back }),
            (_, false) => Act::Fleet(FleetAct::UpdateSite { host: place.to_string(), parts: vec![id.to_string()] }),
        };
        Some(self.act(act, held))
    }
}

impl Host for Window<'_> {
    fn word(&self, word: Word<'_>) -> String {
        match word {
            Word::Check => t("azworkspace-check"),
            Word::All(count) => t_args("azworkspace-update-all", &[("count", Arg::from(count))]),
            Word::Update => t("azworkspace-update"),
            Word::Copy => t("azworkspace-copy"),
            Word::Back(version) => t_args("azworkspace-revert-to", &[("version", Arg::from(version))]),
            Word::ThisComputer => t("azworkspace-settings-this-computer"),
            Word::Security => t("azworkspace-part-security"),
            Word::UpToDate(count) => t_args("azworkspace-part-up-to-date", &[("count", Arg::from(count))]),
            Word::NotInstalled => t("azworkspace-part-not-installed"),
            Word::NotLooked => t("azworkspace-part-not-looked"),
            Word::VersionNotKnown => t("azworkspace-part-version-unknown"),
            Word::NoAnswer => t("azworkspace-part-no-answer"),
            Word::Elsewhere(who) => t_args("azworkspace-update-through", &[("manager", Arg::from(who))]),
            Word::Bytes(bytes) => DiskSpace::format_bytes(bytes).as_str().to_string(),
            Word::Away(seconds) => t_args("azworkspace-part-away", &[("count", Arg::from(seconds))]),
        }
    }

    fn press(&self, act: &ListAct) -> Option<Press> {
        let is_busy = self.m.busy || self.m.ws.fleet_ui.running();
        match act {
            ListAct::Check => Some(self.own(on_check, is_busy.then(|| t("azworkspace-busy")))),
            ListAct::All => {
                let held = if is_busy { Some(t("azworkspace-busy")) } else { (count_all(self.m) == 0).then(|| t("azworkspace-nothing-to-update")) };
                Some(self.own(on_all, held))
            }
            ListAct::Update(id) => self.on_part(id, false),
            ListAct::Back(id) => self.on_part(id, true),
            ListAct::Copy(id) => {
                let server = self.m.ws.workspace.server(id.strip_prefix("system@")?)?;
                let command = server_cards(&self.m.ws, server).into_iter().find(|card| card.part.id == *id).and_then(|card| match card.part.way {
                    Way::ByHand { command } => Some(command),
                    Way::Flow | Way::Machine { .. } => None,
                })?;
                Some(self.act(Act::CopyText(command), None))
            }
            ListAct::Fold => Some(self.own(on_fold, None)),
        }
    }

    fn prefix(&self) -> &'static str {
        "workspace"
    }
}

/// Looks for newer versions of everything.
extern "C" fn on_check(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    {
        let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
        if model::has_source(&m.updates) || m.sample_apps {
            apps::check_all(&mut m, &mut info, &app);
        }
    }
    for act in [Act::Fleet(FleetAct::Look), Act::Mesh(MeshAct::Check)] {
        let _updated = crate::ws_actions::run(&mut data, &mut info, act); // the page is drawn anew in any case
    }
    Update::RefreshDom
}

/// Updates everything that has something newer: the apps here and the servers with their sites, each in its own order.
extern "C" fn on_all(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let is_late = {
        let Some(m) = data.downcast_ref::<Manager>() else { return Update::DoNothing };
        is_late_elsewhere(&m.ws)
    };
    if is_late {
        let _updated = crate::ws_actions::run(&mut data, &mut info, Act::Fleet(FleetAct::Update(None))); // the page is drawn anew in any case
    }
    let _updated = apps::on_update_all(data, info); // the same
    Update::RefreshDom
}

extern "C" fn on_fold(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
    m.current_open = !m.current_open;
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_update_cards_test.rs"]
mod ws_update_cards_test;

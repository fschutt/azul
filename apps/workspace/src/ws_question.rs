//! The question before something that one press cannot take back: a server leaves the list, a page
//! changes the way it is served, a share link goes, a database loses a site, the first setup starts again. A button that
//! does such a thing asks with [`Act::Ask`]; the red button of the sheet does it ([`Act::Sure`]). A new password for a mailbox has a
//! question of its own, with a choice (`ws_password`).

use azul::prelude::*;
use azul_appkit::pieces;
use azworkspace_core::words::Words;

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_connect::ConnectAct,
    ws_flow::FlowAct,
    ws_groups::PeopleAct,
    ws_look::{self, button, controls, danger, plain},
    ws_mail_relay::RelayAct,
    ws_mail_work::MailAct,
    ws_monitor::MonitorAct,
    ws_outside::OutAct,
    ws_pages::PagesAct,
    ws_rule_editor::RuleAct,
    ws_site::SiteAct,
    ws_site_keys::KeysAct,
    ws_sync::SyncAct,
    ws_team::TeamAct,
};

/// The title, what happens, and the red button of the question before `act`.
pub(crate) fn words(ws: &Ws, act: &Act) -> (&'static str, Words, &'static str) {
    let page = |id: &str| crate::ws_pages::page_name(&ws.workspace, id);
    match act {
        Act::RemoveServer(id) => {
            let name = ws.workspace.server(id).map_or_else(|| id.clone(), |s| s.name.clone());
            ("azworkspace-ask-server-title", Words::new("azworkspace-ask-server").arg("name", name), "azworkspace-ask-server-go")
        }
        Act::RemoveDomain(name) => ("azworkspace-ask-domain-title", Words::new("azworkspace-ask-domain").arg("name", name), "azworkspace-ask-domain-go"),
        Act::Pages(PagesAct::Mode { page: id, .. }) => ("azworkspace-ask-mode-title", Words::new("azworkspace-ask-mode").arg("page", page(id)), "azworkspace-ask-mode-go"),
        Act::Pages(PagesAct::ClearLink(id)) => ("azworkspace-ask-link-title", Words::new("azworkspace-ask-link").arg("page", page(id)), "azworkspace-ask-link-go"),
        Act::PageConnect(ConnectAct::StopRenewal { page: id }) => {
            let host = ws.workspace.page(id).map(|page| page.address.clone()).unwrap_or_default();
            ("azworkspace-ask-renewal-title", Words::new("azworkspace-ask-renewal").arg("host", host), "azworkspace-ask-renewal-go")
        }
        Act::Site(SiteAct::Keys(KeysAct::Stop { name, .. })) => ("azworkspace-ask-site-key-title", Words::new("azworkspace-ask-site-key").arg("name", name), "azworkspace-site-keys-stop"),
        Act::Site(SiteAct::Keys(KeysAct::Let(yes))) => ("azworkspace-ask-site-let-title", Words::new("azworkspace-ask-site-let").arg("version", yes.version), "azworkspace-site-keys-let"),
        Act::Site(SiteAct::Out(OutAct::Off)) => {
            let site = ws.site_ui.shown(&ws.workspace).map(|site| site.host).unwrap_or_default();
            ("azworkspace-ask-outside-title", Words::new("azworkspace-ask-outside").arg("site", site), "azworkspace-outside-off")
        }
        Act::People(PeopleAct::IsMe(person)) => ("azworkspace-ask-is-me-title", Words::new("azworkspace-ask-is-me").arg("name", crate::ws_groups::person_name(ws, person)), "azworkspace-people-is-me"),
        Act::People(PeopleAct::NotMe) => ("azworkspace-ask-not-me-title", Words::new("azworkspace-ask-not-me").arg("name", crate::ws_groups::person_name(ws, &ws.actor())), "azworkspace-people-not-me"),
        Act::People(PeopleAct::AskToLeave(person)) => ("azworkspace-ask-owner-title", Words::new("azworkspace-ask-owner").arg("name", crate::ws_groups::person_name(ws, person)), "azworkspace-owner-ask"),
        Act::Team(TeamAct::StartAnew) => ("azworkspace-ask-team-title", Words::new("azworkspace-ask-team"), "azworkspace-ask-team-go"),
        Act::Zone(crate::ws_zone::ZoneAct::RemoveToken) => ("azworkspace-ask-zone-token-title", Words::new("azworkspace-ask-zone-token"), "azworkspace-zone-remove"),
        Act::Flow(FlowAct::Discard(_)) => ("azworkspace-ask-flow-title", Words::new("azworkspace-ask-flow"), "azworkspace-ask-flow-go"),
        Act::Monitor(MonitorAct::DeleteDashboard) => {
            let name = crate::ws_monitor::open_dashboard(ws).map(|dashboard| crate::ws_monitor::title_text(&dashboard.title)).unwrap_or_default();
            ("azworkspace-ask-dashboard-title", Words::new("azworkspace-ask-dashboard").arg("name", name), "azworkspace-graphs-delete-dashboard")
        }
        Act::Monitor(MonitorAct::PanelDelete(id)) => {
            let name = crate::ws_monitor::open_dashboard(ws).and_then(|dashboard| dashboard.panel(id).map(|panel| crate::ws_monitor::title_text(&panel.title))).unwrap_or_default();
            ("azworkspace-ask-panel-title", Words::new("azworkspace-ask-panel").arg("name", name), "azworkspace-graphs-remove")
        }
        Act::Monitor(MonitorAct::Rule(RuleAct::Delete(id))) => {
            let name = ws.monitor.engine.rules.iter().find(|rule| rule.id == *id).map(crate::ws_graphs::rule_name).unwrap_or_default();
            ("azworkspace-ask-rule-title", Words::new("azworkspace-ask-rule").arg("name", name), "azworkspace-rule-delete-button")
        }
        Act::Mail(MailAct::Relay(RelayAct::SwitchOff(domain))) => ("azworkspace-ask-relay-title", Words::new("azworkspace-ask-relay").arg("domain", domain), "azworkspace-relay-off"),
        Act::Sync(SyncAct::Delete(address, _)) => ("azworkspace-ask-sync-title", Words::new("azworkspace-ask-sync").arg("address", address), "azworkspace-ask-sync-go"),
        Act::Sync(SyncAct::Backlog(address, _)) => ("azworkspace-ask-sync-title", Words::new("azworkspace-ask-sync-old").arg("address", address), "azworkspace-sync-old-delete"),
        Act::DropKey => ("azworkspace-ask-own-key-title", Words::new("azworkspace-ask-own-key"), "azworkspace-key-make"),
        Act::StartAgain => ("azworkspace-ask-setup-title", Words::new("azworkspace-ask-setup"), "azworkspace-ask-setup-go"),
        _ => ("azworkspace-ask-title", Words::new("azworkspace-ask-other"), "azworkspace-ask-go"),
    }
}

/// The title (a key) and the content of the question.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, act: &Act) -> (&'static str, Dom) {
    let (title, words, go) = words(ws, act);
    let rows = vec![
        plain(&ws_look::say(&words)),
        controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet), danger(app, go, "workspace-question-go", Act::Sure(Box::new(act.clone())))]),
    ];
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows).with_id("workspace-question"))
}

#[cfg(test)]
#[path = "ws_question_test.rs"]
mod ws_question_test;

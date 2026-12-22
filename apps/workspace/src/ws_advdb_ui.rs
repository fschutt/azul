//! The advanced part of the Databases page: closed, one line; open, the servers of the database, how they stand, and the caps (`ws_advdb`).

use azproxy::relay::topology::config::{Kind, Role};
use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{admin_model::Workspace, checks::Level};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_advdb::{choices, AdvAct, AdvField, AdvUi, NodeState},
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY},
    ws_look::{button, card, controls, danger, dot, field, grey_dot, heading, muted, plain, primary, secret_field},
    ws_site::{sites, SiteAct, SiteUi},
};

const NOT_ALLOWED: &str = "azworkspace-databases-not-allowed";

fn act(a: AdvAct) -> Act {
    Act::Site(SiteAct::Adv(a))
}

fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Single => "azworkspace-advdb-single",
        Kind::Replicas => "azworkspace-advdb-replicas",
        Kind::MultiPrimary => "azworkspace-advdb-multi",
        Kind::Sharded => "azworkspace-advdb-sharded",
    }
}

fn role_key(role: Role) -> &'static str {
    match role {
        Role::Primary => "azworkspace-advdb-primary",
        Role::Replica => "azworkspace-advdb-replica",
        Role::Member => "azworkspace-advdb-member",
        Role::Router => "azworkspace-advdb-router",
    }
}

fn setting_key(name: &str) -> &'static str {
    match name {
        "max_running" => "azworkspace-advdb-max-running",
        "max_read_queue" => "azworkspace-advdb-read-queue",
        "max_write_queue" => "azworkspace-advdb-write-queue",
        "queue_deadline_ms" => "azworkspace-advdb-deadline",
        "cache_ttl_s" => "azworkspace-advdb-cache-ttl",
        "cache_max_mb" => "azworkspace-advdb-cache-size",
        "row_cap" => "azworkspace-advdb-rows",
        "stmts_per_10s" => "azworkspace-advdb-rate",
        "pool_max" => "azworkspace-advdb-pool",
        _ => "azworkspace-advdb-timeout",
    }
}

/// How a server stands, in one line.
fn state_line(state: &NodeState, role: Role) -> (Level, String) {
    if !state.up {
        return (Level::Fail, t("azworkspace-advdb-down"));
    }
    let mut parts = Vec::new();
    let mut level = Level::Ok;
    if role == Role::Primary && !state.writable {
        level = Level::Fail;
        parts.push(t("azworkspace-advdb-closed"));
    }
    if role == Role::Replica {
        match state.lag_ms {
            Some(lag) => parts.push(t_args("azworkspace-advdb-behind", &[("seconds", Arg::from(format!("{}.{}", lag / 1_000, lag % 1_000 / 100)))])),
            None => {
                level = Level::Warn;
                parts.push(t("azworkspace-advdb-lag-unknown"));
            }
        }
        if state.writable {
            level = Level::Warn;
            parts.push(t("azworkspace-advdb-replica-open"));
        }
    }
    if !state.unseen_by.is_empty() {
        level = Level::Warn;
        parts.push(t_args("azworkspace-advdb-unseen", &[("servers", Arg::from(state.unseen_by.join(", ")))]));
    }
    parts.push(t_args("azworkspace-advdb-answers", &[("ms", Arg::from(state.latency_ms))]));
    (level, parts.join(" \u{00b7} "))
}

/// `on`: the servers can be changed here.
fn servers(st: &AdvUi, app: &RefAny, may: bool, on: bool) -> Vec<Dom> {
    let held = st.held.clone().unwrap_or_default();
    let mut out = Vec::new();
    for (at, node) in st.edit.nodes.iter().enumerate() {
        let state = held.nodes.get(&node.name).map(|state| state_line(state, node.role));
        let mut title = vec![pieces::block("font-size: 14px; font-weight: bold;", pieces::text(node.name.as_str())), tag(&t(role_key(node.role)), if node.role == Role::Primary { GREEN } else { GREY })];
        if !node.shard.is_empty() {
            title.push(tag(&node.shard, GREY));
        }
        let mut lines = vec![
            pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", title),
            pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(node.address.as_str())),
        ];
        let mark = match state {
            Some((level, text)) => {
                lines.push(muted(&text));
                dot(level)
            }
            None => grey_dot(),
        };
        let mut buttons = Vec::new();
        if on && node.role == Role::Replica {
            buttons.push(gbutton(app, "azworkspace-advdb-promote", &format!("workspace-advdb-promote-{at}"), act(AdvAct::Promote(node.name.clone())), may, NOT_ALLOWED));
        }
        if on && at > 0 {
            buttons.push(gbutton(app, "azworkspace-advdb-remove", &format!("workspace-advdb-remove-{at}"), act(AdvAct::Remove(node.name.clone())), may, NOT_ALLOWED));
        }
        let row = vec![mark, pieces::column("gap: 2px; flex-grow: 1; min-width: 180px;", lines), controls(buttons)];
        out.push(pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;", row).with_id(format!("workspace-advdb-node-{at}").as_str()));
        if st.asking.as_deref() == Some(node.name.as_str()) {
            out.push(question(st, &node.name, &held.topology, app));
        }
    }
    out
}

/// The question before a switch. The button for a primary that is gone says what is lost with it.
fn question(st: &AdvUi, name: &str, topology: &azproxy::relay::topology::config::Topology, app: &RefAny) -> Dom {
    let shard = topology.node(name).map(|node| node.shard.clone()).unwrap_or_default();
    let old = topology.nodes.iter().find(|node| node.role == Role::Primary && node.shard == shard).map(|node| node.name.clone()).unwrap_or_default();
    let args = [("name", Arg::from(name)), ("old", Arg::from(old.as_str()))];
    card(
        "workspace-advdb-question",
        vec![
            plain(&t_args("azworkspace-advdb-ask", &args)),
            pieces::flex_row(
                "gap: 10px; flex-wrap: wrap; min-width: 0px;",
                vec![
                    input(st, app, AdvField::Admin, "azworkspace-advdb-admin", "azworkspace-advdb-admin-ph", "workspace-advdb-admin"),
                    secret_field(app, Field::Adv(AdvField::AdminPassword), st.text(AdvField::AdminPassword), "azworkspace-advdb-password", "azworkspace-advdb-admin-password-ph", "workspace-advdb-admin-password", "gap: 3px; min-width: 180px; flex-grow: 1;"),
                ],
            ),
            controls(vec![button(app, "azworkspace-cancel", "workspace-advdb-back", act(AdvAct::Back)), primary(app, "azworkspace-advdb-promote", "workspace-advdb-switch", act(AdvAct::Switch(false)))]),
            plain(&t_args("azworkspace-advdb-ask-lost", &args)),
            controls(vec![danger(app, "azworkspace-advdb-lost", "workspace-advdb-switch-lost", act(AdvAct::Switch(true)))]),
        ],
    )
}

fn input(st: &AdvUi, app: &RefAny, which: AdvField, label: &str, hint: &str, id: &str) -> Dom {
    field(app, Field::Adv(which), st.text(which), label, hint, id, "gap: 3px; min-width: 180px; flex-grow: 1;")
}

fn add_form(st: &AdvUi, app: &RefAny, may: bool) -> Vec<Dom> {
    if st.edit.kind == Kind::Single {
        return Vec::new();
    }
    let roles = choices(st.edit.kind);
    let mut out = vec![heading(&t("azworkspace-advdb-add"))];
    if roles.len() > 1 {
        let chips = roles.iter().map(|role| chip(app, &t(role_key(*role)), &format!("workspace-advdb-role-{}", role.word()), act(AdvAct::Role(*role)), st.role == *role)).collect();
        out.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    let mut fields = vec![
        input(st, app, AdvField::Name, "azworkspace-advdb-name", "azworkspace-advdb-name-ph", "workspace-advdb-name"),
        input(st, app, AdvField::Address, "azworkspace-advdb-address", "azworkspace-advdb-address-ph", "workspace-advdb-address"),
        secret_field(app, Field::Adv(AdvField::Password), st.text(AdvField::Password), "azworkspace-advdb-password", "azworkspace-advdb-password-ph", "workspace-advdb-password", "gap: 3px; min-width: 180px; flex-grow: 1;"),
    ];
    if st.edit.kind == Kind::Sharded && st.role != Role::Router {
        fields.push(input(st, app, AdvField::Shard, "azworkspace-advdb-shard", "azworkspace-advdb-shard-ph", "workspace-advdb-shard"));
    }
    out.push(pieces::flex_row("gap: 10px; flex-wrap: wrap; min-width: 0px;", fields));
    out.push(controls(vec![gbutton(app, "azworkspace-advdb-add", "workspace-advdb-add", act(AdvAct::Add), may, NOT_ALLOWED)]));
    out
}

fn settings(st: &AdvUi, app: &RefAny, may: bool) -> Vec<Dom> {
    let Some(held) = &st.held else { return Vec::new() };
    let mut fields: Vec<Dom> = held
        .settings
        .iter()
        .enumerate()
        .map(|(at, setting)| field(app, Field::Adv(AdvField::Setting(at)), st.text(AdvField::Setting(at)), setting_key(&setting.name), "azworkspace-advdb-number-ph", &format!("workspace-advdb-setting-{at}"), "gap: 3px; min-width: 180px; flex-grow: 1;"))
        .collect();
    fields.push(input(st, app, AdvField::Columns, "azworkspace-advdb-columns", "azworkspace-advdb-columns-ph", "workspace-advdb-columns"));
    vec![
        heading(&t("azworkspace-advdb-defaults")),
        pieces::flex_row("gap: 10px; flex-wrap: wrap; min-width: 0px;", fields).with_id("workspace-advdb-settings"),
        controls(vec![gbutton(app, "azworkspace-advdb-save", "workspace-advdb-save-settings", act(AdvAct::SaveSettings), may, NOT_ALLOWED)]),
    ]
}

/// The part of the Databases page. Nothing for a company with no site on its own servers.
pub(crate) fn part(ui: &SiteUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Option<Dom> {
    let shown = ui.shown(model)?;
    // What was looked at for another site is not drawn for this one.
    let blank = AdvUi { open: ui.adv.open, ..AdvUi::default() };
    let st = if ui.adv.host.as_deref() == Some(shown.host.as_str()) { &ui.adv } else { &blank };
    let on = f.backends.site.has_topologies();
    // A change that runs has to end first, and so has the right to make one.
    let may = f.may_manage_servers(model) && !ui.running.contains(&shown.host);
    let toggle = button(app, if st.open { "azworkspace-advdb-close" } else { "azworkspace-advdb-open" }, "workspace-advdb-toggle", act(AdvAct::Toggle));
    if !st.open {
        return Some(controls(vec![toggle]).with_id("workspace-advdb"));
    }
    let mut rows = vec![controls(vec![toggle, button(app, "azworkspace-site-look", "workspace-advdb-look", act(AdvAct::Look))])];
    let all = sites(model);
    let chips = all.iter().enumerate().map(|(at, site)| chip(app, &site.name, &format!("workspace-advdb-site-{at}"), Act::Site(SiteAct::Pick(site.host.clone())), site.host == shown.host)).collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    if ui.running.contains(&shown.host) {
        rows.push(muted(&t("azworkspace-advdb-running")).with_id("workspace-advdb-running"));
    }
    if let Some(words) = ui.told.get(&shown.host) {
        rows.push(plain(&crate::ws_look::say(words)).with_id("workspace-advdb-told"));
    }
    let Some(held) = &st.held else {
        rows.push(muted(&t("azworkspace-advdb-unknown")).with_id("workspace-advdb-unknown"));
        return Some(card("workspace-advdb", rows));
    };
    if held.topology.nodes.is_empty() {
        rows.push(muted(&t("azworkspace-advdb-nothing")).with_id("workspace-advdb-nothing"));
        return Some(card("workspace-advdb", rows));
    }
    rows.push(heading(&t("azworkspace-advdb-topology")));
    if !on {
        // One database, and what the servers say of it. Several servers are not offered before azproxy reads from them.
        rows.extend(servers(st, app, false, false));
        rows.extend(settings(st, app, may));
        return Some(card("workspace-advdb", rows));
    }
    let kinds = Kind::ALL.iter().map(|kind| chip(app, &t(kind_key(*kind)), &format!("workspace-advdb-kind-{}", kind.word()), act(AdvAct::Kind(*kind)), st.edit.kind == *kind)).collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", kinds));
    if let Some(trouble) = st.held.as_ref().and_then(|held| held.trouble.as_deref()) {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(trouble)]).with_id("workspace-advdb-trouble"));
    }
    if let Some(apart) = st.held.as_ref().and_then(|held| held.apart.as_deref()) {
        let words = plain(&t_args("azworkspace-advdb-apart", &[("servers", Arg::from(apart))]));
        rows.push(pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", vec![dot(Level::Fail), words, gbutton(app, "azworkspace-advdb-tell", "workspace-advdb-tell", act(AdvAct::Tell), may, NOT_ALLOWED)]).with_id("workspace-advdb-apart"));
    }
    rows.extend(servers(st, app, may, true));
    rows.extend(add_form(st, app, may));
    let mut rules = Vec::new();
    if matches!(st.edit.kind, Kind::Replicas | Kind::Sharded) {
        rules.push(input(st, app, AdvField::Lag, "azworkspace-advdb-lag", "azworkspace-advdb-lag-ph", "workspace-advdb-lag"));
    }
    if st.edit.kind == Kind::Sharded {
        rules.push(input(st, app, AdvField::Claim, "azworkspace-advdb-claim", "azworkspace-advdb-claim-ph", "workspace-advdb-claim"));
    }
    if st.edit.kind == Kind::Sharded && st.held.as_ref().is_some_and(|held| held.topology.kind != Kind::Sharded) {
        rows.push(crate::ws_runners_ui::switch(app, "workspace-advdb-moved", &t("azworkspace-advdb-moved"), st.moved, act(AdvAct::Moved(!st.moved)), may));
    }
    if !rules.is_empty() {
        rows.push(pieces::flex_row("gap: 10px; flex-wrap: wrap; min-width: 0px;", rules));
    }
    let lag_changed = st.held.as_ref().is_some_and(|held| held.topology.max_lag_s.to_string() != st.text(AdvField::Lag) || held.topology.shard_claim.as_deref().unwrap_or("") != st.text(AdvField::Claim));
    if st.dirty || lag_changed {
        rows.push(controls(vec![button(app, "azworkspace-cancel", "workspace-advdb-undo", act(AdvAct::Undo)), if may { primary(app, "azworkspace-advdb-save", "workspace-advdb-save", act(AdvAct::Save)) } else { gbutton(app, "azworkspace-advdb-save", "workspace-advdb-save", act(AdvAct::Save), false, NOT_ALLOWED) }]));
    }
    rows.extend(settings(st, app, may));
    Some(card("workspace-advdb", rows))
}

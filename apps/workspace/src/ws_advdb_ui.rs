//! The advanced part of the Databases page: closed, one line; open, the address of the database and the caps of the relay (`ws_advdb`).

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::admin_model::Workspace;

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_advdb::{AdvAct, AdvField, AdvUi, Held},
    ws_groups_ui::{chip, gbutton},
    ws_look::{button, card, controls, field, heading, muted, plain},
    ws_runners_ui::switch,
    ws_site::{sites, SiteAct, SiteUi},
};

const FIELD: &str = "gap: 3px; min-width: 180px; flex-grow: 1;";

fn act(a: AdvAct) -> Act {
    Act::Site(SiteAct::Adv(a))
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

fn settings(st: &AdvUi, held: &Held, app: &RefAny, may: bool) -> Vec<Dom> {
    let mut fields: Vec<Dom> = held
        .settings
        .iter()
        .enumerate()
        .map(|(at, setting)| field(app, Field::Adv(AdvField::Setting(at)), st.text(AdvField::Setting(at)), setting_key(&setting.name), "azworkspace-advdb-number-ph", &format!("workspace-advdb-setting-{at}"), FIELD))
        .collect();
    fields.push(field(app, Field::Adv(AdvField::Columns), st.text(AdvField::Columns), "azworkspace-advdb-columns", "azworkspace-advdb-columns-ph", "workspace-advdb-columns", FIELD));
    vec![
        heading(&t("azworkspace-advdb-defaults")),
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(held.address.as_str())).with_id("workspace-advdb-address"),
        pieces::flex_row("gap: 10px; flex-wrap: wrap; min-width: 0px;", fields).with_id("workspace-advdb-settings"),
        switch(app, "workspace-advdb-only-ours", &t("azworkspace-advdb-only-ours"), st.only_ours, act(AdvAct::OnlyOurs), may),
        controls(vec![gbutton(app, "azworkspace-advdb-save", "workspace-advdb-save-settings", act(AdvAct::SaveSettings), may, "azworkspace-databases-not-allowed")]),
    ]
}

/// The part of the Databases page. Nothing for a company with no site on its own servers.
pub(crate) fn part(ui: &SiteUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Option<Dom> {
    let shown = ui.shown(model)?;
    // What was looked at for another site is not drawn for this one.
    let blank = AdvUi { open: ui.adv.open, ..AdvUi::default() };
    let st = if ui.adv.host.as_deref() == Some(shown.host.as_str()) { &ui.adv } else { &blank };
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
    match &st.held {
        None => rows.push(muted(&t("azworkspace-advdb-unknown")).with_id("workspace-advdb-unknown")),
        Some(held) if held.settings.is_empty() => rows.push(muted(&t("azworkspace-advdb-nothing")).with_id("workspace-advdb-nothing")),
        Some(held) => rows.extend(settings(st, held, app, may)),
    }
    Some(card("workspace-advdb", rows))
}

//! The sheets of the Pages section: one page (a phone's page for it), the form that adds a page,
//! the name, the address, the share link to paste, the versions, and the question before a page is
//! taken out.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. Each form
//! stops at the model's answer: a refusal is shown inside the sheet, in the words the model gives.
//! The link field takes a share link and clears it at once: what opens a page is never kept as text.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{networks::NetworkKind, pages::PageMode};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_group_sheets::said,
    ws_groups::date_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN},
    ws_look::{self, button, controls, field, heading, muted, plain, primary},
    ws_pages::{page_behind, page_name, PageSheet, PagesAct},
    ws_pages_ui::{act, page_card, remove_button},
    ws_runners_ui::switch,
};

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &PageSheet) -> &'static str {
    match sheet {
        PageSheet::Page { .. } => "page",
        PageSheet::Add => "page-add",
        PageSheet::Rename { .. } => "page-rename",
        PageSheet::Address { .. } => "page-address",
        PageSheet::Link { .. } => "page-link",
        PageSheet::Versions { .. } => "page-versions",
        PageSheet::Remove { .. } => "page-remove",
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &PageSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        PageSheet::Page { id } => ("azworkspace-pages-sheet-page", one_page(ws, app, id)),
        PageSheet::Add => ("azworkspace-pages-sheet-add", add(ws, app)),
        PageSheet::Rename { .. } => ("azworkspace-pages-sheet-rename", rename(ws, app)),
        PageSheet::Address { id } => ("azworkspace-pages-sheet-address", address(ws, app, id)),
        PageSheet::Link { id } => ("azworkspace-pages-sheet-link", link(ws, app, id)),
        PageSheet::Versions { id } => ("azworkspace-pages-sheet-versions", versions(ws, app, id)),
        PageSheet::Remove { id } => ("azworkspace-pages-sheet-remove", remove(ws, app, id)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// "Cancel" and the button that does it. A phone's "Cancel" goes back to the page it came from.
fn foot(app: &RefAny, back: Option<&str>, ok: Dom) -> Dom {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(PagesAct::Back(back.map(str::to_string))));
    controls(vec![cancel, ok])
}

// ---- one page ----

fn one_page(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(page_card(ws, app, id));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

// ---- adding a page ----

fn add(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![muted(&t("azworkspace-pages-add-lead"))];
    rows.extend(said(ws));
    rows.push(field(app, Field::PageFile, &ws.drafts.page_file, "azworkspace-pages-file", "azworkspace-pages-file-placeholder", "workspace-page-file", "gap: 3px;"));
    rows.push(field(app, Field::PageName, &ws.drafts.page_name, "azworkspace-pages-name", "azworkspace-pages-name-placeholder", "workspace-page-name", "gap: 3px;"));
    rows.push(muted(&t("azworkspace-pages-name-note")));
    rows.push(heading(&t("azworkspace-pages-detail-mode")));
    let chips: Vec<Dom> = PageMode::ALL
        .iter()
        .map(|mode| {
            let slug = if *mode == PageMode::Proxy { "proxy" } else { "link" };
            chip(app, &ws_look::say(&mode.label()), &format!("workspace-page-draft-{slug}"), act(PagesAct::DraftMode(*mode)), ws.pages_ui.mode == *mode)
        })
        .collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    match ws.pages_ui.mode {
        PageMode::Link => {
            rows.push(muted(&t("azworkspace-pages-mode-note-link")));
            rows.push(field(app, Field::PageLink, &ws.drafts.page_link, "azworkspace-pages-link-field", "azworkspace-pages-link-placeholder", "workspace-page-link", "gap: 3px;"));
            rows.push(muted(&t("azworkspace-pages-link-note")));
        }
        PageMode::Proxy => {
            rows.push(muted(&t("azworkspace-pages-mode-note-proxy")));
            rows.push(field(app, Field::PageAddress, &ws.drafts.page_address, "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-page-address-field", "gap: 3px;"));
            let networks = ws.workspace.networks_of_kind(NetworkKind::Pages);
            if networks.len() >= 2 {
                rows.push(heading(&t("azworkspace-networks-served-by")));
                let chips: Vec<Dom> = networks
                    .iter()
                    .enumerate()
                    .map(|(i, n)| chip(app, &n.name, &format!("workspace-page-draft-network-{i}"), act(PagesAct::DraftNetwork(n.id.clone())), ws.pages_ui.networks.contains(&n.id)))
                    .collect();
                rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
            } else if networks.len() == 1 {
                rows.push(muted(&t("azworkspace-pages-add-your-servers")).with_id("workspace-page-add-your-servers"));
            } else {
                rows.push(heading(&t("azworkspace-pages-pick-vms")));
                let servers = ws.workspace.pages_vm_servers();
                if servers.is_empty() {
                    rows.push(muted(&t("azworkspace-pages-vms-none")).with_id("workspace-page-vms-none"));
                }
                for (i, server) in servers.iter().enumerate() {
                    let on = ws.pages_ui.vms.contains(&server.id);
                    rows.push(switch(app, &format!("workspace-page-draft-vm-{i}"), &format!("{} ({})", server.name, server.host), on, act(PagesAct::DraftVm(server.id.clone())), true));
                }
                if let Some(words) = ws.workspace.clear_text_words(&ws.pages_ui.vms) {
                    rows.push(muted(&ws_look::say(&words)).with_id("workspace-page-clear-text"));
                }
            }
        }
    }
    let go = primary(app, "azworkspace-pages-add-go", "workspace-page-save", act(PagesAct::SavePage));
    rows.push(foot(app, None, go));
    rows
}

// ---- the name, the address, the link ----

fn rename(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(field(app, Field::PageName, &ws.drafts.page_name, "azworkspace-pages-name", "azworkspace-pages-name-placeholder", "workspace-page-name", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-rename-go", "workspace-page-rename-go", act(PagesAct::SaveName));
    rows.push(foot(app, page_behind(ws).as_deref(), go));
    rows
}

fn address(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&page_name(ws, id)), muted(&t("azworkspace-pages-address-note"))];
    rows.extend(said(ws));
    rows.push(field(app, Field::PageAddress, &ws.drafts.page_address, "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-page-address-field", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-address-go", "workspace-page-address-go", act(PagesAct::SaveAddress));
    rows.push(foot(app, page_behind(ws).as_deref(), go));
    rows
}

fn link(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&page_name(ws, id)), muted(&t("azworkspace-pages-link-note"))];
    rows.extend(said(ws));
    rows.push(field(app, Field::PageLink, &ws.drafts.page_link, "azworkspace-pages-link-field", "azworkspace-pages-link-placeholder", "workspace-page-link", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-link-go", "workspace-page-link-go", act(PagesAct::SaveLink));
    rows.push(foot(app, page_behind(ws).as_deref(), go));
    rows
}

// ---- the versions ----

fn versions(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(page) = ws.workspace.page(id) else {
        return vec![muted(&t("azworkspace-pages-none-open"))];
    };
    let may = ws.may_change_pages();
    let mut rows = vec![heading(&page.name), plain(&t("azworkspace-pages-versions-lead"))];
    rows.extend(said(ws));
    if page.versions.is_empty() {
        rows.push(muted(&t("azworkspace-pages-versions-none")));
    }
    for (i, version) in page.versions.iter().rev().enumerate() {
        let live = page.live.as_deref() == Some(version.label.as_str());
        let line = t_args("azworkspace-pages-version-day", &[("label", Arg::from(version.label.as_str())), ("date", Arg::from(date_words(version.day)))]);
        let mut cells = vec![pieces::block("font-size: 13px; flex-grow: 1;", pieces::text(line))];
        if live {
            cells.push(tag(&t("azworkspace-pages-version-live"), GREEN));
        } else {
            let press = act(PagesAct::SetLive { page: id.to_string(), label: version.label.clone() });
            cells.push(gbutton(app, "azworkspace-pages-make-live", &format!("workspace-version-live-{i}"), press, may, "azworkspace-pages-not-allowed"));
        }
        rows.push(pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", cells).with_id(format!("workspace-version-row-{i}").as_str()));
    }
    let behind = page_behind(ws);
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", act(PagesAct::Back(behind)))]));
    rows
}

// ---- taking a page out ----

fn remove(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = page_name(ws, id);
    let mut rows = vec![heading(&t_args("azworkspace-pages-remove-title", &[("name", Arg::from(name.as_str()))])), plain(&t("azworkspace-pages-remove-lead"))];
    rows.extend(said(ws));
    let go = remove_button(app, "workspace-page-remove-go", act(PagesAct::RemovePage(id.to_string())));
    rows.push(foot(app, None, go));
    rows
}

#[cfg(test)]
#[path = "ws_page_sheets_test.rs"]
mod ws_page_sheets_test;

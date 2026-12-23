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
use azworkspace_core::{admin_model::Workspace, networks::NetworkKind, pages::PageMode};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_connect::ConnectUi,
    ws_deploy::{DeployAct, DeployUi},
    ws_group_sheets::said_words,
    ws_groups::date_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN},
    ws_look::{self, button, controls, danger, field, heading, muted, plain, primary},
    ws_pages::{page_behind, page_name, PageField, PageSheet, PagesAct, PagesUi},
    ws_pages_ui::{act, key, page_card, remove_button},
    ws_runners_ui::switch,
};

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &PageSheet) -> &'static str {
    match sheet {
        PageSheet::Page { .. } => "page",
        PageSheet::Add => "page-add",
        PageSheet::AddFor { .. } => "page-add-for",
        PageSheet::Rename { .. } => "page-rename",
        PageSheet::Address { .. } => "page-address",
        PageSheet::Link { .. } => "page-link",
        PageSheet::Versions { .. } => "page-versions",
        PageSheet::Remove { .. } => "page-remove",
    }
}

/// The title (a key) and the content of a sheet.
#[allow(clippy::too_many_arguments)] // one screen each that has a part in the card of a page
pub(crate) fn sheet(st: &PagesUi, model: &Workspace, deploy: &DeployUi, files: &crate::ws_openfile::FileUi, connect: &ConnectUi, f: &Facts<'_>, app: &RefAny, sheet: &PageSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        PageSheet::Page { id } => ("azworkspace-pages-sheet-page", one_page(model, deploy, files, connect, f, app, id)),
        PageSheet::Add => ("azworkspace-pages-sheet-add", add(st, model, f, app, None)),
        PageSheet::AddFor { folder, .. } => ("azworkspace-pages-sheet-add", add(st, model, f, app, Some(folder))),
        PageSheet::Rename { .. } => ("azworkspace-pages-sheet-rename", rename(st, model, f, app)),
        PageSheet::Address { id } => ("azworkspace-pages-sheet-address", address(st, model, f, app, id)),
        PageSheet::Link { id } => ("azworkspace-pages-sheet-link", link(st, model, f, app, id)),
        PageSheet::Versions { id } => ("azworkspace-pages-sheet-versions", versions(st, model, f, app, id)),
        PageSheet::Remove { id } => ("azworkspace-pages-sheet-remove", remove(model, f, app, id)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// "Cancel" and the button that does it. A phone's "Cancel" goes back to the page it came from.
fn foot(app: &RefAny, back: Option<&str>, ok: Dom) -> Dom {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(PagesAct::Back(back.map(str::to_string))));
    controls(vec![cancel, ok])
}

// ---- one page ----

fn one_page(model: &Workspace, deploy: &DeployUi, files: &crate::ws_openfile::FileUi, connect: &ConnectUi, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(page_card(model, deploy, files, connect, f, app, id));
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

// ---- adding a page ----

/// The form of a new page. With `folder` its file and the way it is served are settled: the form asks for the name, the address and the servers.
fn add(st: &PagesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, folder: Option<&str>) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(match folder {
        Some(folder) => muted(folder).with_id("workspace-page-folder"),
        None => field(app, key(PageField::File), st.drafts.get(PageField::File), "azworkspace-pages-file", "azworkspace-pages-file-placeholder", "workspace-page-file", "gap: 3px;"),
    });
    rows.push(field(app, key(PageField::Name), st.drafts.get(PageField::Name), "azworkspace-pages-name-opt", "azworkspace-pages-name-placeholder", "workspace-page-name", "gap: 3px;"));
    let chips: Vec<Dom> = PageMode::OFFERED
        .iter()
        .map(|mode| {
            let slug = if *mode == PageMode::Proxy { "proxy" } else { "link" };
            chip(app, &ws_look::say(&mode.label()), &format!("workspace-page-draft-{slug}"), act(PagesAct::DraftMode(*mode)), st.mode == *mode)
        })
        .collect();
    // One way only is no question.
    if chips.len() > 1 && folder.is_none() {
        rows.push(heading(&t("azworkspace-pages-detail-mode")));
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    match st.mode {
        PageMode::Link => {
            rows.push(field(app, key(PageField::Link), st.drafts.get(PageField::Link), "azworkspace-pages-link-field", "azworkspace-pages-link-placeholder", "workspace-page-link", "gap: 3px;"));
            rows.push(muted(&t("azworkspace-pages-link-note")));
        }
        PageMode::Proxy => {
            rows.push(field(app, key(PageField::Address), st.drafts.get(PageField::Address), "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-page-address-field", "gap: 3px;"));
            let networks = model.networks_of_kind(NetworkKind::Pages);
            if networks.len() >= 2 {
                rows.push(heading(&t("azworkspace-networks-served-by")));
                let chips: Vec<Dom> = networks
                    .iter()
                    .enumerate()
                    .map(|(i, n)| chip(app, &n.name, &format!("workspace-page-draft-network-{i}"), act(PagesAct::DraftNetwork(n.id.clone())), st.networks.contains(&n.id)))
                    .collect();
                rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
            } else if networks.len() == 1 {
                rows.push(muted(&t("azworkspace-pages-add-your-servers")).with_id("workspace-page-add-your-servers"));
            } else {
                rows.push(heading(&t("azworkspace-pages-pick-vms")));
                let servers = model.pages_vm_servers();
                if servers.is_empty() {
                    rows.push(muted(&t("azworkspace-pages-vms-none")).with_id("workspace-page-vms-none"));
                }
                for (i, server) in servers.iter().enumerate() {
                    let on = st.vms.contains(&server.id);
                    rows.push(switch(app, &format!("workspace-page-draft-vm-{i}"), &format!("{} ({})", server.name, server.host), on, act(PagesAct::DraftVm(server.id.clone())), true));
                }
                if let Some(words) = model.clear_text_words(&st.vms) {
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

fn rename(st: &PagesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(field(app, key(PageField::Name), st.drafts.get(PageField::Name), "azworkspace-pages-name", "azworkspace-pages-name-placeholder", "workspace-page-name", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-rename-go", "workspace-page-rename-go", act(PagesAct::SaveName));
    rows.push(foot(app, page_behind(f, st, model).as_deref(), go));
    rows
}

fn address(st: &PagesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&page_name(model, id))];
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(PageField::Address), st.drafts.get(PageField::Address), "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-page-address-field", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-address-go", "workspace-page-address-go", act(PagesAct::SaveAddress));
    rows.push(foot(app, page_behind(f, st, model).as_deref(), go));
    rows
}

fn link(st: &PagesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&page_name(model, id)), muted(&t("azworkspace-pages-link-note"))];
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(PageField::Link), st.drafts.get(PageField::Link), "azworkspace-pages-link-field", "azworkspace-pages-link-placeholder", "workspace-page-link", "gap: 3px;"));
    let go = primary(app, "azworkspace-pages-link-go", "workspace-page-link-go", act(PagesAct::SaveLink));
    rows.push(foot(app, page_behind(f, st, model).as_deref(), go));
    rows
}

// ---- the versions ----

fn versions(st: &PagesUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let Some(page) = model.page(id) else {
        return vec![muted(&t("azworkspace-pages-none-open"))];
    };
    let may = f.may_manage_servers(model);
    let mut rows = vec![heading(&page.name)];
    rows.extend(said_words(f.notice));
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
    let behind = page_behind(f, st, model);
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", act(PagesAct::Back(behind)))]));
    rows
}

// ---- taking a page out ----

fn remove(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let name = page_name(model, id);
    let heading = heading(&t_args("azworkspace-pages-remove-title", &[("name", Arg::from(name.as_str()))]));
    let off_the_list = act(PagesAct::RemovePage(id.to_string()));
    // a page that servers have is taken off them first; the list alone is for a server that will never answer again
    let mut rows = match model.page(id).filter(|_| crate::ws_deploy::why_not(model, f, id).is_none()).filter(|page| !page.address.is_empty()) {
        Some(page) => {
            let lead = t_args("azworkspace-pages-remove-lead-served", &[("host", Arg::from(page.address.as_str()))]);
            let list = button(app, "azworkspace-pages-remove-list", "workspace-page-remove-list", off_the_list);
            let go = danger(app, "azworkspace-pages-remove-offline", "workspace-page-remove-go", Act::Deploy(DeployAct::Remove(id.to_string())));
            vec![heading, plain(&lead), muted(&t("azworkspace-pages-remove-list-note")), foot(app, None, controls(vec![list, go]))]
        }
        None => vec![heading, plain(&t("azworkspace-pages-remove-lead")), foot(app, None, remove_button(app, "workspace-page-remove-go", off_the_list))],
    };
    let foot = rows.pop();
    rows.extend(said_words(f.notice));
    rows.extend(foot);
    rows
}

#[cfg(test)]
#[path = "ws_page_sheets_test.rs"]
mod ws_page_sheets_test;

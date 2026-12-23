//! The Pages section: the pages with how each is served (Pages), the machines that serve them
//! (Pages VMs), and the share links of the Link pages (Share links). On a phone the list is the page
//! and the open page is a bottom sheet.
//!
//! Every switch and button that changes something is there only when the person who acts may change
//! the pages; when they may not, they are dim and one line says why. The model decides
//! (`Facts::may_manage_servers` asks it what a role may do); nothing here knows a rule of its own. A share
//! link is shown by where it points and the end of its key: what opens the page is never here.
//!
//! The views take `(state, model, facts, ...)`: they read what the screen holds and what the model says, and nothing else.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    dns_records::zone_text,
    networks::{NetworkKind, DEFAULT_MEMORY_MB, DEFAULT_SURGE_HEADROOM_MB},
    pages::{Page, PageMode, PageRow, PagesVmRow},
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_connect::ConnectUi,
    ws_deploy::{DeployAct, DeploySheet, DeployUi},
    ws_groups::date_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY, PICKED},
    ws_look::{self, button, button_text, card, code, code_block, controls, danger, dot, frame_page, heading, idle_button, muted, plain, pressable, primary},
    ws_pages::{open_page, PageField, PageSheet, PagesAct, PagesUi},
    ws_runners_ui::switch,
};

/// The key the look layer gives a field of the forms.
pub(crate) fn key(field: PageField) -> Field {
    Field::Pages(field)
}

/// A button of the Pages section as an `Act`.
pub(crate) fn act(a: PagesAct) -> Act {
    Act::Pages(a)
}

/// The tag of a mode.
fn mode_tag(mode: PageMode) -> Dom {
    tag(&ws_look::say(&mode.label()), if mode == PageMode::Proxy { GREEN } else { GREY })
}

/// The id of a mode in the id of its button.
fn mode_slug(mode: PageMode) -> &'static str {
    match mode {
        PageMode::Link => "link",
        PageMode::Proxy => "proxy",
    }
}

/// A button that changes the pages: off, with the reason, when the person may not.
fn change(model: &Workspace, f: &Facts<'_>, app: &RefAny, label: &str, id: &str, press: Act) -> Dom {
    gbutton(app, label, id, press, f.may_manage_servers(model), "azworkspace-pages-not-allowed")
}

// ---- the pages ----

fn page_row(app: &RefAny, row: &PageRow, index: usize, selected: bool) -> Dom {
    let mut tags = vec![mode_tag(row.mode)];
    if let Some(live) = &row.live {
        tags.push(tag(live, GREY));
    }
    tags.extend(crate::ws_deploy_ui::chips(row));
    let place = match row.mode {
        PageMode::Link => muted(&t("azworkspace-pages-served-by-link")),
        PageMode::Proxy if row.address.is_empty() => muted(&t("azworkspace-pages-no-address-short")),
        PageMode::Proxy => pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(row.address.as_str())),
    };
    let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())), place];
    let cells = vec![
        dot(row.level),
        pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines),
        pieces::flex_row("gap: 6px; flex-wrap: wrap;", tags),
        muted(&ws_look::say(&row.state)),
    ];
    let tint = if selected { PICKED } else { "" };
    let inside = pieces::flex_row(
        &format!("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px; {tint}"),
        cells,
    );
    pressable(app, inside, &row.name, act(PagesAct::OpenPage(row.id.clone()))).with_id(format!("workspace-page-row-{index}").as_str())
}

/// The tab of the pages: the list, and the open page beside it (a phone shows it as a sheet).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pages(st: &PagesUi, model: &Workspace, deploy: &DeployUi, files: &crate::ws_openfile::FileUi, connect: &ConnectUi, beside: &[(String, Vec<String>)], f: &Facts<'_>, app: &RefAny) -> Dom {
    let add = if f.may_manage_servers(model) {
        button(app, "azworkspace-pages-add", "workspace-page-add", act(PagesAct::Sheet(PageSheet::Add)))
    } else {
        idle_button(app, "azworkspace-pages-add", "workspace-page-add", act(PagesAct::Sheet(PageSheet::Add)), "azworkspace-pages-not-allowed")
    };
    let open = Act::File(crate::ws_openfile::FileAct::Pick);
    let open = if f.may_manage_servers(model) { button(app, "azworkspace-file-open", "workspace-page-open-file", open) } else { idle_button(app, "azworkspace-file-open", "workspace-page-open-file", open, "azworkspace-pages-not-allowed") };
    let new = Act::NewSite(crate::ws_newsite::NewAct::Open);
    let new = if f.may_manage_servers(model) { primary(app, "azworkspace-newsite-new", "workspace-newsite-open", new) } else { idle_button(app, "azworkspace-newsite-new", "workspace-newsite-open", new, "azworkspace-pages-not-allowed") };
    let mut children = vec![controls(vec![new, open, add])];
    let rows = model.page_rows(f.today);
    if rows.is_empty() && beside.is_empty() {
        children.push(muted(&t("azworkspace-pages-empty")).with_id("workspace-pages-empty"));
    }
    let open = open_page(st, model);
    let list: Vec<Dom> = rows.iter().enumerate().map(|(i, row)| page_row(app, row, i, !f.phone && open.as_deref() == Some(row.id.as_str()))).collect();
    let list = pieces::column("gap: 6px; flex-grow: 1; min-width: 0px;", list);
    match open {
        Some(id) if !f.phone => children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![list, pieces::column("width: 400px; flex-shrink: 0;", vec![page_card(model, deploy, files, connect, f, app, &id)])],
        )),
        _ => children.push(list),
    }
    if !beside.is_empty() {
        children.push(heading(&t("azworkspace-pages-beside")));
        children.push(pieces::column("gap: 6px; min-width: 0px;", beside.iter().enumerate().map(|(i, (host, servers))| site_beside(app, host, servers, i)).collect()));
    }
    frame_page("workspace-page-pages", children)
}

/// A site on the servers that is no page of the list: its address and where it is, and the way to look at it.
fn site_beside(app: &RefAny, host: &str, servers: &[String], index: usize) -> Dom {
    let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(host)), muted(&servers.join(", "))];
    let visit = button(app, "azworkspace-pages-visit", &format!("workspace-site-visit-{index}"), Act::OpenUrl(format!("https://{host}/")));
    pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
        vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), controls(vec![visit])],
    )
    .with_id(format!("workspace-site-beside-{index}").as_str())
}

/// Whether the live version has one before it.
pub(crate) fn has_older(page: &Page) -> bool {
    page.live.as_ref().and_then(|live| page.versions.iter().position(|v| v.label == *live)).is_some_and(|at| at > 0)
}

/// One page: how it is served, its address and machines or its share link, its versions, and what
/// can be done with it.
pub(crate) fn page_card(model: &Workspace, deploy: &DeployUi, files: &crate::ws_openfile::FileUi, connect: &ConnectUi, f: &Facts<'_>, app: &RefAny, id: &str) -> Dom {
    let (Some(page), Some(row)) = (model.page(id), model.page_rows(f.today).into_iter().find(|r| r.id == id)) else {
        return card("workspace-page-detail", vec![muted(&t("azworkspace-pages-none-open"))]);
    };
    let may = f.may_manage_servers(model);
    let mut rows = vec![
        pieces::block("font-weight: bold; font-size: 18px;", pieces::text(page.name.as_str())),
        code(&page.file),
        pieces::flex_row("gap: 8px; align-items: center;", vec![dot(row.level), plain(&ws_look::say(&row.state))]),
    ];
    if !may {
        rows.push(muted(&t("azworkspace-pages-not-allowed")).with_id("workspace-page-not-allowed"));
    }
    rows.extend(crate::ws_newsite_ui::part(model, f, app, page));
    rows.extend(crate::ws_openfile_ui::part(files, model, f, app, page));
    // how it is served
    rows.push(heading(&t("azworkspace-pages-detail-mode")));
    let chips: Vec<Dom> = page
        .mode
        .choices()
        .iter()
        .map(|mode| {
            let press = act(PagesAct::Mode { page: id.to_string(), mode: *mode });
            // the other way clears what this one has: the address, the servers and the versions there, or the share link;
            // and there is no way back to one that is not offered
            let one_way = !PageMode::OFFERED.contains(&page.mode);
            let loses = page.mode != *mode && (one_way || !page.address.is_empty() || !page.vms.is_empty() || !page.networks.is_empty() || page.link.is_some());
            let press = if loses { Act::Ask(Box::new(press)) } else { press };
            let text = ws_look::say(&mode.label());
            let on = page.mode == *mode;
            let id = format!("workspace-page-mode-{}", mode_slug(*mode));
            if may { chip(app, &text, &id, press, on) } else { button_text(app, &text, &id, press) }
        })
        .collect();
    // with one way there is nothing to choose: the page says which one it is
    let chips_are_one = chips.len() < 2;
    if !chips_are_one {
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    if chips_are_one || !may {
        rows.push(muted(&ws_look::say(&page.mode.label())));
    }
    match page.mode {
        PageMode::Proxy => {
            rows.extend(proxy_part(model, f, app, page));
            rows.extend(crate::ws_connect_ui::certificate_part(connect, model, f, app, id));
        }
        PageMode::Link => rows.extend(link_part(model, f, app, page)),
    }
    rows.extend(versions_part(model, f, app, page));
    rows.extend(crate::ws_deploy_ui::part(deploy, model, f, app, page, &row));
    // what can be done
    // only a page that servers have can be paused: nobody else answers its visitors
    let (paused, answered) = page.paused_on();
    let able = crate::ws_deploy::why_not(model, f, id).is_none() && !page.address.is_empty();
    let press = |on: bool| Act::Deploy(crate::ws_deploy::DeployAct::Pause { page: id.to_string(), on });
    // a server that missed the last word: either one can be said again
    let pause = (able && (paused == 0 || paused < answered)).then(|| button(app, "azworkspace-pages-pause", "workspace-page-pause", press(true)));
    let go_on = (able && paused > 0).then(|| button(app, "azworkspace-pages-go-on", "workspace-page-go-on", press(false)));
    let mut buttons = vec![
        change(model, f, app, "azworkspace-pages-rename", "workspace-page-rename", act(PagesAct::Sheet(PageSheet::Rename { id: id.to_string() }))),
        change(model, f, app, "azworkspace-pages-remove", "workspace-page-remove", act(PagesAct::Sheet(PageSheet::Remove { id: id.to_string() }))),
    ];
    for button in [go_on, pause].into_iter().flatten() {
        buttons.insert(1, button);
    }
    rows.push(controls(buttons));
    card("workspace-page-detail", rows)
}

/// The address, the machines and the DNS lines of a Proxy page.
fn proxy_part(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let may = f.may_manage_servers(model);
    let id = page.id.as_str();
    let mut rows = vec![heading(&t("azworkspace-pages-address-title"))];
    if page.address.is_empty() {
        rows.push(muted(&t("azworkspace-pages-address-none")).with_id("workspace-page-address"));
    } else {
        rows.push(code(&page.address).with_id("workspace-page-address"));
    }
    let label = if page.address.is_empty() { "azworkspace-pages-address-set" } else { "azworkspace-pages-address-change" };
    rows.push(controls(vec![change(model, f, app, label, "workspace-page-address-edit", act(PagesAct::Sheet(PageSheet::Address { id: id.to_string() })))]));
    match crate::ws_networks_ui::served_by(model, f, app, page) {
        Some(parts) => rows.extend(parts),
        None => {
            rows.push(heading(&t("azworkspace-pages-vms-title")));
            let servers = model.pages_vm_servers();
            if servers.is_empty() {
                rows.push(muted(&t("azworkspace-pages-vms-none")).with_id("workspace-page-vms-none"));
            }
            for (i, server) in servers.iter().enumerate() {
                let on = page.vms.contains(&server.id);
                let press = act(PagesAct::Vm { page: id.to_string(), vm: server.id.clone(), on: !on });
                rows.push(switch(app, &format!("workspace-page-vm-{i}"), &format!("{} ({})", server.name, server.host), on, press, may));
            }
            if let Some(words) = model.clear_text_words(&page.vms) {
                rows.push(muted(&ws_look::say(&words)).with_id("workspace-page-clear-text"));
            }
        }
    }
    match model.page_wanted(id) {
        Ok(wanted) => {
            rows.push(heading(&t_args("azworkspace-pages-dns-title", &[("zone", Arg::from(wanted.zone.as_str()))])));
            rows.push(code_block("workspace-page-dns", &zone_text(&wanted.records)));
            // "Connect" writes the lines, copying them is the other way
            rows.push(controls(vec![crate::ws_connect_ui::card_button(model, f, app, id), button(app, "azworkspace-pages-dns-copy", "workspace-page-dns-copy", act(PagesAct::CopyLines(id.to_string())))]));
        }
        Err(_) => {
            rows.push(heading(&t("azworkspace-pages-dns-title-none")));
            rows.push(muted(&t("azworkspace-pages-dns-none")).with_id("workspace-page-dns-none"));
            rows.push(controls(vec![crate::ws_connect_ui::card_button(model, f, app, id)]));
        }
    }
    rows
}

/// What a share link says of itself: where it points, the end of its key, where the page is kept
/// and the day it was made.
pub(crate) fn link_facts(link: &azworkspace_core::page_link::ShareLink) -> Vec<Dom> {
    vec![
        code(&link.visible).with_id("workspace-page-link-visible"),
        muted(&format!(
            "{}. {}. {}.",
            t_args("azworkspace-pages-link-tail", &[("tail", Arg::from(link.tail.as_str()))]),
            t_args("azworkspace-pages-link-store", &[("store", Arg::from(link.store.as_str()))]),
            t_args("azworkspace-pages-link-from", &[("date", Arg::from(date_words(link.made_on)))])
        )),
    ]
}

/// The share link of a Link page.
fn link_part(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let id = page.id.as_str();
    let mut rows = vec![heading(&t("azworkspace-pages-link-title"))];
    let sheet = act(PagesAct::Sheet(PageSheet::Link { id: id.to_string() }));
    match &page.link {
        None => {
            rows.push(muted(&t("azworkspace-pages-link-none")).with_id("workspace-page-link-none"));
            rows.push(controls(vec![change(model, f, app, "azworkspace-pages-link-add", "workspace-page-link-paste", sheet)]));
        }
        Some(link) => {
            rows.extend(link_facts(link));
            rows.push(controls(vec![
                change(model, f, app, "azworkspace-pages-link-new", "workspace-page-link-paste", sheet),
                change(model, f, app, "azworkspace-pages-link-remove", "workspace-page-link-remove", Act::Ask(Box::new(act(PagesAct::ClearLink(id.to_string()))))),
            ]));
        }
    }
    rows
}

/// The newest versions of a page, which one is live, and the buttons that change it.
fn versions_part(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let id = page.id.as_str();
    let mut rows = vec![heading(&t("azworkspace-pages-versions-title"))];
    if page.versions.is_empty() {
        rows.push(muted(&t("azworkspace-pages-versions-none")).with_id("workspace-page-versions-none"));
        return rows;
    }
    for version in page.versions.iter().rev().take(3) {
        let line = t_args("azworkspace-pages-version-day", &[("label", Arg::from(version.label.as_str())), ("date", Arg::from(date_words(version.day)))]);
        let mut cells = vec![pieces::block("font-size: 13px; flex-grow: 1;", pieces::text(line))];
        if page.live.as_deref() == Some(version.label.as_str()) {
            cells.push(tag(&t("azworkspace-pages-version-live"), GREEN));
        }
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", cells));
    }
    let mut buttons = Vec::new();
    // a page that machines serve goes back on them (its own button below); one that none serves goes back in the list
    if page.networks.is_empty() {
        let may = f.may_manage_servers(model);
        buttons.push(gbutton(app, "azworkspace-pages-versions-roll-back", "workspace-page-roll-back", act(PagesAct::RollBack(id.to_string())), may && has_older(page), if may { "azworkspace-pages-no-older" } else { "azworkspace-pages-not-allowed" }));
    }
    buttons.push(button(app, "azworkspace-pages-versions-all", "workspace-page-versions", act(PagesAct::Sheet(PageSheet::Versions { id: id.to_string() }))));
    rows.push(controls(buttons));
    rows
}

// ---- the Pages VMs ----

fn vm_row(app: &RefAny, row: &PagesVmRow, index: usize) -> Dom {
    let version = match &row.version {
        Some(version) => t_args("azworkspace-pages-vm-version", &[("version", Arg::from(version.as_str()))]),
        None => t("azworkspace-pages-vm-no-version"),
    };
    let serves = t_args("azworkspace-pages-vm-serves", &[("count", Arg::from(row.pages))]);
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())),
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(row.host.as_str())),
    ];
    let cells = vec![
        dot(row.level),
        pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines),
        pieces::column("gap: 1px; min-width: 120px;", vec![muted(&version), muted(&serves)]),
        muted(&ws_look::say(&row.state)),
        controls(vec![button(app, "azworkspace-pages-vm-open", &format!("workspace-pagesvm-open-{index}"), act(PagesAct::OpenVm(row.id.clone())))]),
    ];
    pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
        cells,
    )
    .with_id(format!("workspace-pagesvm-row-{index}").as_str())
}

/// The tab of the Pages VMs: the machines that serve the pages.
pub(crate) fn pages_vms(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let add = if f.may_manage_servers(model) {
        primary(app, "azworkspace-pages-vm-add", "workspace-pagesvm-add", act(PagesAct::AddVm))
    } else {
        idle_button(app, "azworkspace-pages-vm-add", "workspace-pagesvm-add", act(PagesAct::AddVm), "azworkspace-pages-not-allowed")
    };
    let mut children = vec![controls(vec![add])];
    children.extend(crate::ws_networks_ui::hint(model, f, app, NetworkKind::Pages));
    for (i, net) in model.networks_of_kind(NetworkKind::Pages).iter().enumerate() {
        let memory_mb = net.memory_mb.unwrap_or(DEFAULT_MEMORY_MB);
        let headroom_mb = net.surge_headroom_mb.unwrap_or(DEFAULT_SURGE_HEADROOM_MB);
        let summary = t_args(
            "azworkspace-pages-memory-summary",
            &[
                ("network", Arg::from(net.name.as_str())),
                ("memory", Arg::from(memory_mb as usize)),
                ("headroom", Arg::from(headroom_mb as usize)),
            ],
        );
        let open = Act::Deploy(DeployAct::Sheet(DeploySheet::Memory { network: net.id.clone() }));
        let btn = change(model, f, app, "azworkspace-pages-memory-edit", &format!("workspace-pagesvm-memory-{i}"), open);
        children.push(
            pieces::flex_row(
                "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
                vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 180px;", vec![muted(&summary)]), controls(vec![btn])],
            )
            .with_id(format!("workspace-pagesvm-memory-row-{i}").as_str()),
        );
    }
    let rows = model.pages_vm_rows();
    if rows.is_empty() {
        children.push(muted(&t("azworkspace-pages-vms-empty")).with_id("workspace-pagesvm-empty"));
    }
    for (i, row) in rows.iter().enumerate() {
        children.push(vm_row(app, row, i));
    }
    frame_page("workspace-page-pagesvms", children)
}

// ---- the share links ----

/// The tab of the share links of the Link pages.
pub(crate) fn links(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let mut children: Vec<Dom> = Vec::new();
    let link_pages: Vec<&Page> = model.pages.list.iter().filter(|p| p.mode == PageMode::Link).collect();
    if link_pages.is_empty() {
        children.push(muted(&t("azworkspace-pages-links-empty")).with_id("workspace-links-empty"));
    }
    for (i, page) in link_pages.iter().enumerate() {
        let id = page.id.clone();
        let sheet = act(PagesAct::Sheet(PageSheet::Link { id: id.clone() }));
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(page.name.as_str()))];
        let mut buttons = Vec::new();
        match &page.link {
            None => {
                lines.push(muted(&t("azworkspace-pages-link-none")));
                buttons.push(change(model, f, app, "azworkspace-pages-link-add", &format!("workspace-link-paste-{i}"), sheet));
            }
            Some(link) => {
                lines.extend(link_facts(link));
                buttons.push(change(model, f, app, "azworkspace-pages-link-new", &format!("workspace-link-paste-{i}"), sheet));
                buttons.push(change(model, f, app, "azworkspace-pages-link-remove", &format!("workspace-link-remove-{i}"), Act::Ask(Box::new(act(PagesAct::ClearLink(id))))));
            }
        }
        let cells = vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 200px;", lines), controls(buttons)];
        children.push(
            pieces::flex_row(
                "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
                cells,
            )
            .with_id(format!("workspace-link-row-{i}").as_str()),
        );
    }
    frame_page("workspace-page-links", children)
}

/// The red button of a question: used by the sheets.
pub(crate) fn remove_button(app: &RefAny, id: &str, press: Act) -> Dom {
    danger(app, "azworkspace-pages-remove-go", id, press)
}

#[cfg(test)]
#[path = "ws_pages_ui_test.rs"]
mod ws_pages_ui_test;

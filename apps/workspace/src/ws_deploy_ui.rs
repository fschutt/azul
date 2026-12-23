//! What a page shows of the machines that serve it, and the sheets of the calls to them: the state chips of a row, the part of
//! the page card with Deploy, Preview, Roll out and Roll back, the line that says whether the servers agree, what each server
//! reported, and the sheets (deploy a version, the share of the visitors, the question before going back, a preview link and the
//! link that was made).
//!
//! The page says what the machines hold, from the last look; a button that cannot work now is dim and says why. Every sheet
//! shows the command of the program that does the same. A link is shown with its QR code and a Copy button for as long as its
//! sheet is open: it is in memory only, and the programs do not show it a second time.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
    qr::QrCode,
    ui::qr_dom,
};
use azlin_sdt::framework::{Framework, ROWS};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    pages::{Page, PageMode, PageRow},
    pages_net::{FolderLook, ProxyReport, Smaller, ROLLOUT_STEPS},
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::{Act, PathKind},
    ws_cli,
    ws_deploy::{commands, default_version, pages_that_take, why_not, why_not_roll_back, DeployAct, DeployField, DeploySheet, DeployUi, Made, SourceKind, MINUTE_CHOICES},
    ws_domains::ago,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, tag, GREEN, GREY, YELLOW},
    ws_look::{self, button, code, controls, danger, dot, field, heading, muted, path_field, plain, primary},
    ws_runners_ui::switch,
};

/// A button of the calls to the machines as an `Act`.
fn act(a: DeployAct) -> Act {
    Act::Deploy(a)
}

/// The key the look layer gives a field of the form.
fn key(field: DeployField) -> Field {
    Field::Deploy(field)
}

// ---- the chips of a row ----

/// The chips a page row shows besides its mode: the live version, a version that waits, a rollout that runs, a server that does
/// not agree or where something does not work. A page that no machine serves has none.
pub(crate) fn chips(row: &PageRow) -> Vec<Dom> {
    let mut out = Vec::new();
    if row.networks.is_empty() {
        return out;
    }
    if let Some((version, percent)) = &row.rollout {
        out.push(tag(&t_args("azworkspace-pages-chip-rollout", &[("version", Arg::from(version.as_str())), ("percent", Arg::from(usize::from(*percent)))]), YELLOW));
    } else if let Some(staged) = row.staged.last() {
        out.push(tag(&t_args("azworkspace-pages-chip-staged", &[("version", Arg::from(staged.as_str()))]), GREY));
    }
    if row.agree_level.max(row.trouble_level) != Level::Ok {
        out.push(tag(&t("azworkspace-pages-chip-problem"), YELLOW));
    }
    if row.pinned {
        out.push(tag(&t("azworkspace-pages-chip-pinned"), GREEN));
    }
    out
}

fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    match bytes {
        0..KIB => format!("{bytes} B"),
        KIB..MIB => format!("{:.1} KiB", bytes as f64 / KIB as f64),
        _ => format!("{:.1} MiB", bytes as f64 / MIB as f64),
    }
}

// ---- the part of the page card ----

/// What a server reported, in one line.
pub(crate) fn report_line(report: &ProxyReport) -> String {
    if !report.reachable {
        return t("azworkspace-pages-report-down");
    }
    let live = report.live.as_deref().unwrap_or("-");
    let mut parts = vec![t_args("azworkspace-pages-report-live", &[("version", Arg::from(live))])];
    if !report.staged.is_empty() {
        parts.push(t_args("azworkspace-pages-report-staged", &[("versions", Arg::from(report.staged.join(", ")))]));
    }
    if let Some((version, percent)) = &report.rollout {
        parts.push(t_args("azworkspace-pages-report-rollout", &[("version", Arg::from(version.as_str())), ("percent", Arg::from(usize::from(*percent)))]));
    }
    if report.pinned {
        parts.push(t("azworkspace-pages-report-pinned"));
    }
    if report.memory_index_bytes > 0 || report.memory_body_bytes > 0 || report.app_cache_bytes > 0 {
        parts.push(t_args(
            "azworkspace-pages-report-memory",
            &[
                ("index", Arg::from(format_bytes(report.memory_index_bytes))),
                ("bodies", Arg::from(format_bytes(report.memory_body_bytes))),
                ("cache", Arg::from(format_bytes(report.app_cache_bytes))),
            ],
        ));
    }
    parts.join(". ")
}

/// The buttons of the page, the line that says whether the servers agree, and what each server reported. Only for a page that
/// your own servers serve (a Proxy page with a network).
pub(crate) fn part(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page, row: &PageRow) -> Vec<Dom> {
    if page.mode != PageMode::Proxy || page.networks.is_empty() {
        return Vec::new();
    }
    let id = page.id.as_str();
    let off = why_not(model, f, id);
    let on = off.is_none();
    let reason = off.unwrap_or("azworkspace-pages-not-allowed");
    let sheet = |s: DeploySheet| act(DeployAct::Sheet(s));
    let mut rows = vec![heading(&t("azworkspace-pages-servers-title"))];
    rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(row.agree_level), plain(&ws_look::say(&row.agree)).with_id("workspace-page-agree")]));
    let differs = row.agree_level != Level::Ok && !page.reports.is_empty();
    if let Some((version, percent)) = &row.rollout {
        rows.push(muted(&t_args("azworkspace-pages-state-rollout", &[("version", Arg::from(version.as_str())), ("percent", Arg::from(usize::from(*percent)))])));
    }
    let mut buttons = vec![
        if on { primary(app, "azworkspace-pages-deploy", "workspace-page-deploy", sheet(DeploySheet::Deploy { page: id.to_string() })) } else { gbutton(app, "azworkspace-pages-deploy", "workspace-page-deploy", sheet(DeploySheet::Deploy { page: id.to_string() }), false, reason) },
        gbutton(app, "azworkspace-pages-preview", "workspace-page-preview", sheet(DeploySheet::Preview { page: id.to_string() }), on && !page.versions.is_empty(), if on { "azworkspace-pages-versions-none" } else { reason }),
        gbutton(app, "azworkspace-pages-rollout", "workspace-page-rollout", sheet(DeploySheet::Rollout { page: id.to_string() }), on && !page.versions.is_empty(), if on { "azworkspace-pages-versions-none" } else { reason }),
    ];
    let back = why_not_roll_back(model, f, id);
    buttons.push(gbutton(app, "azworkspace-pages-versions-roll-back", "workspace-page-roll-back-net", sheet(DeploySheet::RollBack { page: id.to_string() }), back.is_none(), back.unwrap_or("azworkspace-pages-no-older")));
    rows.push(controls(buttons));
    let mut more = Vec::new();
    if differs {
        more.push(gbutton(app, "azworkspace-pages-resend", "workspace-page-resend", act(DeployAct::Resend(id.to_string())), on, reason));
    }
    if !page.live_previews(f.now).is_empty() {
        more.push(gbutton(app, "azworkspace-pages-end-previews", "workspace-page-end-previews", act(DeployAct::EndPreviews(id.to_string())), on, reason));
    }
    more.push(if f.running > 0 { gbutton(app, "azworkspace-pages-look", "workspace-page-look", act(DeployAct::Look), false, "azworkspace-busy") } else { button(app, "azworkspace-pages-look", "workspace-page-look", act(DeployAct::Look)) });
    rows.push(controls(more));
    rows.push(switch(
        app,
        "workspace-page-pin",
        &t("azworkspace-pages-pin-in-memory"),
        page.pin_in_memory,
        act(DeployAct::Pin { page: id.to_string(), pinned: !page.pin_in_memory }),
        on,
    ));
    if page.reports.is_empty() {
        rows.push(muted(&t("azworkspace-pages-report-none")).with_id("workspace-page-reports-none"));
    }
    for (i, report) in page.reports.iter().enumerate() {
        let name = model.proxy_label(&report.proxy);
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 13px;", pieces::text(name.as_str())), muted(&report_line(report))];
        lines.extend(report.troubles.iter().enumerate().map(|(at, trouble)| plain(&ws_look::say(&trouble.words())).with_id(format!("workspace-page-trouble-{i}-{at}").as_str())));
        rows.push(
            pieces::flex_row(
                "gap: 10px; align-items: center; padding: 2px 2px; min-width: 0px;",
                vec![dot(report.level()), pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", lines)],
            )
            .with_id(format!("workspace-page-report-{i}").as_str()),
        );
    }
    if let Some(words) = &st.look_error {
        rows.push(muted(&ws_look::say(words)).with_id("workspace-page-look-error"));
    } else if st.looked_at > 0 {
        rows.push(muted(&t_args("azworkspace-pages-looked", &[("ago", Arg::from(ago(st.looked_at)))])).with_id("workspace-page-looked"));
    }
    if f.backends.pages.is_sample() {
        rows.push(muted(&t("azworkspace-backend-sample")).with_id("workspace-page-sample"));
    }
    rows
}

// ---- the sheets ----

/// "Cancel" and the buttons after it. "Cancel" goes back to the page.
fn foot(app: &RefAny, page: &str, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DeployAct::Back(Some(page.to_string()))))];
    row.extend(buttons);
    controls(row)
}

/// The command lines of a sheet, under its choices.
fn command_lines(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet) -> Vec<Dom> {
    commands(st, model, f, sheet).iter().enumerate().filter_map(|(i, line)| ws_cli::command(app, &format!("workspace-deploy-command-{i}"), line)).collect()
}

/// The names of the networks that serve a page, as one text.
fn served_by(model: &Workspace, page: &Page) -> String {
    model.networks_of_page(page).iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// The title (a key) and the content of a sheet of the calls to the machines.
pub(crate) fn sheet(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        DeploySheet::Deploy { page } => ("azworkspace-pages-sheet-deploy", deploy(st, model, f, app, sheet, page)),
        DeploySheet::Into { folder } => ("azworkspace-pages-sheet-into", into(model, f, app, folder)),
        DeploySheet::Rollout { page } => ("azworkspace-pages-sheet-rollout", rollout(st, model, f, app, sheet, page)),
        DeploySheet::RollBack { page } => ("azworkspace-pages-sheet-rollback", roll_back(st, model, f, app, sheet, page)),
        DeploySheet::Preview { page } => ("azworkspace-pages-sheet-preview", preview(st, model, f, app, sheet, page)),
        DeploySheet::Links { page } => ("azworkspace-pages-sheet-links", links(st, f, app, page)),
        DeploySheet::Memory { network } => ("azworkspace-pages-sheet-memory", memory_sheet(st, model, f, app, sheet, network)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// The question which page a folder goes to: the pages that take one now, and a new one.
fn into(model: &Workspace, f: &Facts<'_>, app: &RefAny, folder: &str) -> Vec<Dom> {
    let mut rows = vec![muted(folder).with_id("workspace-deploy-into-folder")];
    rows.extend(said_words(f.notice));
    let pages = pages_that_take(model, f);
    let chips = pages.iter().filter_map(|id| model.page(id)).enumerate().map(|(at, page)| {
        let text = if page.address.is_empty() { page.name.clone() } else { format!("{} ({})", page.name, page.address) };
        chip(app, &text, &format!("workspace-deploy-into-{at}"), act(DeployAct::Form { page: page.id.clone(), folder: folder.to_string() }), false)
    });
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips.collect()));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DeployAct::Back(None))),
        primary(app, "azworkspace-pages-into-new", "workspace-deploy-into-new", act(DeployAct::NewPage(folder.to_string()))),
    ]));
    rows
}

fn deploy(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet, page: &str) -> Vec<Dom> {
    let Some(found) = model.page(page) else { return vec![muted(&t("azworkspace-pages-none-open"))] };
    let ui = st;
    let sources = vec![
        chip(app, &t("azworkspace-pages-source-folder"), "workspace-deploy-source-folder", act(DeployAct::Source(SourceKind::Folder)), ui.source == SourceKind::Folder),
        chip(app, &t("azworkspace-pages-source-sdt"), "workspace-deploy-source-sdt", act(DeployAct::Source(SourceKind::Sdt)), ui.source == SourceKind::Sdt),
    ];
    let (label, ph) = match ui.source {
        SourceKind::Folder => ("azworkspace-pages-deploy-folder", "azworkspace-pages-deploy-folder-ph"),
        SourceKind::Sdt => ("azworkspace-pages-deploy-file", "azworkspace-pages-deploy-file-ph"),
    };
    let mut rows = vec![muted(&t_args("azworkspace-pages-deploy-to", &[("page", Arg::from(found.name.as_str())), ("networks", Arg::from(served_by(model, found)))]))];
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", sources));
    rows.extend(said_words(f.notice));
    let pick = if st.source == SourceKind::Folder { PathKind::Folder } else { PathKind::File };
    rows.push(path_field(app, key(DeployField::Path), &st.drafts.path, label, ph, "workspace-deploy-path", pick));
    rows.extend(made_by(st, app));
    if found.versions.is_empty() {
        rows.push(muted(&t("azworkspace-pages-deploy-first")).with_id("workspace-deploy-first"));
    } else {
        rows.push(switch(app, "workspace-deploy-staged", &t("azworkspace-pages-deploy-staged"), ui.staged, act(DeployAct::Staged(!ui.staged)), true));
        rows.push(muted(&t(if ui.staged { "azworkspace-pages-deploy-staged-note" } else { "azworkspace-pages-deploy-live-note" })));
    }
    // what is made smaller stands in the azproxy.json of the folder
    match (st.source, st.look()) {
        (SourceKind::Folder, None | Some(FolderLook::HasSiteFile { .. })) => rows.extend(advanced(st, app)),
        (SourceKind::Folder, Some(FolderLook::Php(_) | FolderLook::Sites(_) | FolderLook::NoneKnown)) | (SourceKind::Sdt, _) => {}
    }
    rows.extend(command_lines(st, model, f, app, sheet));
    let mut buttons = Vec::new();
    if st.can_have_a_workflow() {
        buttons.push(button(app, "azworkspace-pages-workflow-write", "workspace-deploy-workflow", act(DeployAct::Workflow)));
    }
    buttons.push(primary(app, "azworkspace-pages-deploy-go", "workspace-deploy-go", act(DeployAct::Deploy)));
    rows.push(foot(app, page, buttons));
    rows
}

/// What makes the pages of the folder, and where they lie in it. A folder that has its `azproxy.json` says both there.
fn made_by(st: &DeployUi, app: &RefAny) -> Vec<Dom> {
    let sites = match st.look() {
        None | Some(FolderLook::HasSiteFile { .. }) => return Vec::new(),
        Some(FolderLook::Php(name)) => return vec![heading(&t("azworkspace-pages-deploy-framework")), plain(name).with_id("workspace-deploy-php")],
        Some(FolderLook::Sites(sites)) => sites.as_slice(),
        Some(FolderLook::NoneKnown) => &[],
    };
    let chosen = st.chosen_site();
    let mut chips: Vec<Dom> = sites.iter().enumerate().map(|(at, site)| chip(app, &site.name, &format!("workspace-deploy-site-{at}"), act(DeployAct::Made(Made::Site(at))), chosen == Some(at))).collect();
    let by = |framework: Framework| chip(app, framework.name(), &format!("workspace-deploy-framework-{}", framework.id()), act(DeployAct::Made(Made::By(framework))), st.made == Made::By(framework));
    if st.all_frameworks || sites.is_empty() {
        chips.extend(ROWS.iter().map(|row| row.framework).filter(|framework| framework.template().is_some()).map(by));
    } else {
        chips.push(button(app, "azworkspace-pages-deploy-framework-all", "workspace-deploy-framework-all", act(DeployAct::AllFrameworks)));
    }
    let mut rows = vec![heading(&t("azworkspace-pages-deploy-framework")), pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips)];
    if st.framework().is_some() {
        rows.push(field(app, key(DeployField::Output), &st.drafts.output, "azworkspace-pages-deploy-output", "azworkspace-pages-deploy-output-ph", "workspace-deploy-output", "gap: 3px;"));
    }
    rows
}

/// What is made smaller: behind "Advanced" until the folder was read.
fn advanced(st: &DeployUi, app: &RefAny) -> Vec<Dom> {
    let Some(on) = st.advanced.of(st.drafts.path.trim()) else {
        return vec![button(app, "azworkspace-pages-advanced", "workspace-deploy-advanced", act(DeployAct::Advanced))];
    };
    let mut rows = vec![heading(&t("azworkspace-pages-smaller"))];
    rows.extend(Smaller::ALL.iter().map(|part| {
        let label = match part {
            Smaller::Pictures => "azworkspace-pages-smaller-pictures",
            Smaller::Texts => "azworkspace-pages-smaller-texts",
            Smaller::Copies => "azworkspace-pages-smaller-copies",
        };
        let is_on = on.contains(part);
        switch(app, &format!("workspace-deploy-smaller-{}", part.word()), &t(label), is_on, act(DeployAct::Smaller(*part, !is_on)), true)
    }));
    rows
}

/// The chips of the versions of a page: the newest first, the chosen one pressed.
fn version_chips(st: &DeployUi, model: &Workspace, app: &RefAny, found: &Page) -> Dom {
    let chosen = st.version.clone().or_else(|| default_version(model, &found.id));
    let chips: Vec<Dom> = found
        .versions
        .iter()
        .rev()
        .take(6)
        .map(|v| {
            let text = if found.live.as_deref() == Some(v.label.as_str()) { t_args("azworkspace-pages-version-is-live", &[("version", Arg::from(v.label.as_str()))]) } else { v.label.clone() };
            chip(app, &text, &format!("workspace-deploy-version-{}", v.label), act(DeployAct::Version(v.label.clone())), chosen.as_deref() == Some(v.label.as_str()))
        })
        .collect();
    pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips)
}

fn rollout(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet, page: &str) -> Vec<Dom> {
    let Some(found) = model.page(page) else { return vec![muted(&t("azworkspace-pages-none-open"))] };
    let steps: Vec<Dom> = ROLLOUT_STEPS
        .iter()
        .map(|p| chip(app, &t_args("azworkspace-pages-percent", &[("percent", Arg::from(usize::from(*p)))]), &format!("workspace-deploy-percent-{p}"), act(DeployAct::Percent(*p)), st.percent == *p))
        .collect();
    let mut rows = vec![heading(&t("azworkspace-pages-rollout-version")), version_chips(st, model, app, found), heading(&t("azworkspace-pages-rollout-share")), pieces::flex_row("gap: 8px; flex-wrap: wrap;", steps)];
    rows.push(muted(&t(if st.percent >= 100 { "azworkspace-pages-rollout-full" } else { "azworkspace-pages-rollout-part" })));
    rows.extend(said_words(f.notice));
    rows.extend(command_lines(st, model, f, app, sheet));
    rows.push(foot(app, page, vec![primary(app, "azworkspace-pages-rollout-go", "workspace-rollout-go", act(DeployAct::Rollout))]));
    rows
}

fn roll_back(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet, page: &str) -> Vec<Dom> {
    let Some(found) = model.page(page) else { return vec![muted(&t("azworkspace-pages-none-open"))] };
    let older = found.older_than_live().map(|v| v.label.clone()).unwrap_or_default();
    let live = found.live.clone().unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-pages-rollback-ask", &[("live", Arg::from(live.as_str())), ("older", Arg::from(older.as_str()))])), muted(&t("azworkspace-pages-rollback-note"))];
    rows.extend(said_words(f.notice));
    rows.extend(command_lines(st, model, f, app, sheet));
    rows.push(foot(app, page, vec![danger(app, "azworkspace-pages-rollback-go", "workspace-rollback-go", act(DeployAct::RollBack))]));
    rows
}

fn preview(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet, page: &str) -> Vec<Dom> {
    let Some(found) = model.page(page) else { return vec![muted(&t("azworkspace-pages-none-open"))] };
    let lasts: Vec<Dom> = MINUTE_CHOICES
        .iter()
        .map(|m| chip(app, &t_args("azworkspace-pages-minutes", &[("minutes", Arg::from(*m as usize))]), &format!("workspace-deploy-minutes-{m}"), act(DeployAct::Minutes(*m)), st.minutes == *m))
        .collect();
    let mut rows = vec![muted(&t("azworkspace-pages-preview-note"))];
    // A database outside the servers has no copy for a preview.
    if model.has_database(&found.address) {
        rows.push(plain(&t("azworkspace-pages-preview-database")).with_id("workspace-preview-database"));
    }
    rows.extend([heading(&t("azworkspace-pages-rollout-version")), version_chips(st, model, app, found), heading(&t("azworkspace-pages-preview-lasts")), pieces::flex_row("gap: 8px; flex-wrap: wrap;", lasts)]);
    rows.extend(said_words(f.notice));
    rows.extend(command_lines(st, model, f, app, sheet));
    rows.push(foot(app, page, vec![primary(app, "azworkspace-pages-preview-go", "workspace-preview-go", act(DeployAct::Preview))]));
    rows
}

/// The QR code of a link, when it fits.
pub(crate) fn qr(url: &str) -> Option<Dom> {
    QrCode::encode(url.as_bytes()).ok().map(|symbol| pieces::block("align-self: flex-start;", qr_dom(&symbol, 4)))
}

fn links(st: &DeployUi, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let now = f.now;
    let mut rows = vec![plain(&t("azworkspace-pages-links-once")), muted(&t("azworkspace-pages-links-anyone"))];
    for (i, link) in st.shown.iter().enumerate() {
        let minutes = (link.until.saturating_sub(now) / 60) as usize;
        let mut cells = vec![muted(&t_args("azworkspace-pages-link-on", &[("network", Arg::from(link.network.as_str())), ("minutes", Arg::from(minutes))])), code(link.url.as_str()).with_id(format!("workspace-preview-link-{i}").as_str())];
        cells.extend(qr(link.url.as_str()));
        cells.push(controls(vec![primary(app, "azworkspace-copy", &format!("workspace-preview-copy-{i}"), act(DeployAct::CopyLink(i)))]));
        rows.push(pieces::column("gap: 6px; padding: 8px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 6px; min-width: 0px;", cells));
    }
    if st.shown.is_empty() {
        rows.push(muted(&t("azworkspace-pages-links-gone")));
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", act(DeployAct::Back(Some(page.to_string()))))]));
    rows
}

fn memory_sheet(st: &DeployUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &DeploySheet, network: &str) -> Vec<Dom> {
    let Some(net) = model.network(network) else { return vec![muted(&t("azworkspace-networks-unknown"))] };
    let mut rows = vec![muted(&net.name)];
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(DeployField::MemoryMb), &st.drafts.memory_mb, "azworkspace-pages-memory-mb", "azworkspace-pages-memory-mb-ph", "workspace-memory-mb", "gap: 3px;"));
    rows.push(field(app, key(DeployField::SurgeHeadroomMb), &st.drafts.surge_headroom_mb, "azworkspace-pages-surge-headroom-mb", "azworkspace-pages-surge-headroom-mb-ph", "workspace-surge-headroom-mb", "gap: 3px;"));
    rows.extend(command_lines(st, model, f, app, sheet));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(DeployAct::Back(None))),
        primary(app, "azworkspace-save", "workspace-memory-save", act(DeployAct::Memory)),
    ]));
    rows
}

/// A green tag for the chip of a live version, kept for the rows that show it.
#[cfg(test)]
pub(crate) fn live_tag(text: &str) -> Dom {
    tag(text, crate::ws_groups_ui::GREEN)
}

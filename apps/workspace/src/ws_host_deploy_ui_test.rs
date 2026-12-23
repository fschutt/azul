use std::{path::PathBuf, sync::Arc};

use azlin_sdt::framework::Framework;
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::{
    groups::day_of,
    limits::Limits,
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages_backend_fake::{FakePages, Health},
    pages::PageRow,
    pages_net::{FolderLook, FolderSite, OutputFolder, PageTrouble, ProxyReport, SitePages},
};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet},
    ws_actions::Act,
    ws_deploy::{FolderState, Made, SourceKind, MINUTE_CHOICES},
    ws_deploy_ui::{qr, report_line},
    ws_e2e::press,
};

/// A button of the calls to the machines as an `Act`.
fn act(a: DeployAct) -> Act {
    Act::Deploy(a)
}

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with two networks of pages and the machines that match it (the second machine of `main` is behind).
fn window() -> (Ws, Arc<FakePages>) {
    let (workspace, machines) = sample_world();
    let machines = Arc::new(machines);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.services.backends.pages = machines.clone();
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    (ws, machines)
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn said_on(dom: &Dom) -> String {
    let mut all = Vec::new();
    texts(dom, &mut all);
    all.join("\n")
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str]) {
    for id in present {
        assert!(has_id(dom, id), "{id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the page");
    }
}

fn page_id(ws: &Ws, name: &str) -> String {
    ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

fn row_of(ws: &Ws, name: &str) -> PageRow {
    ws.workspace.page_rows(ws.today()).into_iter().find(|r| r.name == name).expect("a row")
}

/// The part of the card of the page `name`.
fn part_of(ws: &Ws, name: &str) -> Dom {
    let id = page_id(ws, name);
    let page = ws.workspace.page(&id).expect("the page");
    pieces::column("", part(ws, &app(), page, &row_of(ws, name)))
}

fn open(ws: &mut Ws, sheet: DeploySheet) {
    press(ws, act(DeployAct::Sheet(sheet)));
}

fn shown(ws: &Ws, sheet: &DeploySheet) -> (&'static str, Dom) {
    super::sheet(ws, &app(), sheet)
}

// ---- the chips ----

#[test]
fn a_rollout_and_a_server_that_does_not_agree_are_chips_of_the_row() {
    let _words = crate::l10n::in_english();
    let (ws, _machines) = window();
    let dom = pieces::column("", ws_deploy_ui::chips(&row_of(&ws, "Company site")));
    let said = said_on(&dom);
    assert!(said.contains("v5") && said.contains("25"), "{said}");
    assert_eq!(ws_deploy_ui::chips(&row_of(&ws, "Company site")).len(), 2, "the rollout and the problem");
    assert!(ws_deploy_ui::chips(&row_of(&ws, "Documentation")).is_empty());
    assert!(ws_deploy_ui::chips(&row_of(&ws, "Handbook")).is_empty(), "a page that no machine serves has none");
}

#[test]
fn a_version_that_waits_without_a_rollout_is_a_chip_too() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    if let Some(page) = ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        page.rollout = None;
    }
    let chips = ws_deploy_ui::chips(&row_of(&ws, "Company site"));
    assert!(!chips.is_empty());
    assert!(said_on(&pieces::column("", chips)).contains("v5"));
}

// ---- the part of the card ----

#[test]
fn a_page_of_your_servers_has_the_four_buttons_the_line_of_agreement_and_one_line_for_each_server() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    if let Some(page) = ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        for preview in &mut page.previews {
            preview.until = u64::MAX / 2;
        }
    }
    let dom = part_of(&ws, "Company site");
    assert_ids(
        &dom,
        &[
            "workspace-page-agree",
            "workspace-page-deploy",
            "workspace-page-preview",
            "workspace-page-rollout",
            "workspace-page-roll-back-net",
            "workspace-page-resend",
            "workspace-page-end-previews",
            "workspace-page-look",
            "workspace-page-report-0",
            "workspace-page-report-1",
            "workspace-page-sample",
        ],
        &["workspace-page-report-2", "workspace-page-reports-none"],
    );
    let said = said_on(&dom);
    assert!(said.contains("Pages VM 1") && said.contains("Pages VM 2"), "{said}");
    assert!(said.contains("v4") && said.contains("v5"));
}

#[test]
fn a_page_whose_servers_agree_has_no_send_again_button() {
    let _words = crate::l10n::in_english();
    let (ws, _machines) = window();
    let dom = part_of(&ws, "Documentation");
    assert_ids(&dom, &["workspace-page-agree", "workspace-page-deploy"], &["workspace-page-resend"]);
    assert!(said_on(&dom).contains("agree") || said_on(&dom).contains("same"), "{}", said_on(&dom));
}

#[test]
fn a_page_that_is_a_link_or_has_no_network_has_no_part() {
    let (ws, _machines) = window();
    let handbook = page_id(&ws, "Handbook");
    let page = ws.workspace.page(&handbook).expect("the page");
    assert!(part(&ws, &app(), page, &row_of(&ws, "Handbook")).is_empty());
}

#[test]
fn the_part_says_when_the_machines_were_looked_at_and_why_a_look_failed() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let dom = part_of(&ws, "Documentation");
    assert_ids(&dom, &[], &["workspace-page-looked", "workspace-page-look-error"]);
    ws.deploy_ui.looked_at = azul_appkit::update::unix_now();
    assert_ids(&part_of(&ws, "Documentation"), &["workspace-page-looked"], &["workspace-page-look-error"]);
    ws.deploy_ui.look_error = Some(azworkspace_core::words::Words::new("azworkspace-pages-backend-unreachable"));
    assert_ids(&part_of(&ws, "Documentation"), &["workspace-page-look-error"], &["workspace-page-looked"]);
}

#[test]
fn a_run_for_users_does_not_say_sample_and_a_page_without_reports_says_so() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    ws.services.backends = crate::ws_backends::Backends::unbuilt();
    let id = page_id(&ws, "Documentation");
    if let Some(page) = ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        page.reports.clear();
    }
    let dom = part_of(&ws, "Documentation");
    assert_ids(&dom, &["workspace-page-reports-none"], &["workspace-page-sample", "workspace-page-report-0"]);
}

#[test]
fn a_person_who_may_not_change_the_pages_still_sees_the_buttons_dim() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    let dom = part_of(&ws, "Company site");
    assert_ids(&dom, &["workspace-page-deploy", "workspace-page-preview", "workspace-page-rollout", "workspace-page-roll-back-net"], &[]);
}

#[test]
fn what_a_server_reported_is_one_line() {
    let _words = crate::l10n::in_english();
    let down = ProxyReport { proxy: "pages-vm-2".to_string(), reachable: false, ..ProxyReport::default() };
    assert_eq!(report_line(&down), t("azworkspace-pages-report-down"));
    let up = ProxyReport {
        proxy: "pages-vm-1".to_string(),
        reachable: true,
        live: Some("v4".to_string()),
        staged: vec!["v5".to_string(), "v6".to_string()],
        rollout: Some(("v5".to_string(), 25)),
        ..ProxyReport::default()
    };
    let line = report_line(&up);
    assert!(line.contains("v4") && line.contains("v5, v6") && line.contains("25"), "{line}");
    let bare = ProxyReport { proxy: "p".to_string(), reachable: true, ..ProxyReport::default() };
    assert!(report_line(&bare).contains('-'), "no live version: a dash");
}

#[test]
fn what_does_not_work_on_a_server_stands_under_its_line_and_is_a_chip_of_the_row() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    let page = ws.workspace.pages.list.iter_mut().find(|p| p.id == id).unwrap();
    for report in &mut page.reports {
        report.reachable = true;
        report.troubles = vec![PageTrouble::Job { name: "backup".to_string(), note: "failed: exit code 1".to_string() }];
    }
    assert!(!page.reports.is_empty());
    let dom = part_of(&ws, "Company site");
    assert_ids(&dom, &["workspace-page-trouble-0-0"], &["workspace-page-trouble-0-1"]);
    let said = said_on(&dom);
    assert!(said.contains("backup") && said.contains("exit code 1"), "{said}");
    assert!(said_on(&pieces::column("", ws_deploy_ui::chips(&row_of(&ws, "Company site")))).contains("problem"));
}

// ---- the sheets ----

#[test]
fn the_deploy_form_has_the_choice_of_source_the_field_the_switch_and_the_command() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    let form = DeploySheet::Deploy { page: id };
    open(&mut ws, form.clone());
    let (title, dom) = shown(&ws, &form);
    assert_eq!(title, "azworkspace-pages-sheet-deploy");
    assert_ids(
        &dom,
        &["workspace-deploy-source-folder", "workspace-deploy-source-sdt", "workspace-deploy-path", "workspace-deploy-staged", "workspace-deploy-command-0", "workspace-deploy-go", "workspace-sheet-cancel"],
        &["workspace-deploy-first", "workspace-deploy-command-1"],
    );
    let said = said_on(&dom);
    assert!(said.contains("Company site") && said.contains("main"), "{said}");
    assert!(said.contains("azproxy deploy FOLDER"), "the line waits for the folder: {said}");
}

#[test]
fn a_page_without_a_version_says_that_the_first_one_goes_live_at_once_and_has_no_switch() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    if let Some(page) = ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        page.versions.clear();
        page.live = None;
        page.rollout = None;
    }
    let form = DeploySheet::Deploy { page: id };
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-first"], &["workspace-deploy-staged"]);
}

#[test]
fn the_other_source_asks_for_a_file() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    let form = DeploySheet::Deploy { page: id };
    open(&mut ws, form.clone());
    press(&mut ws, act(DeployAct::Source(SourceKind::Sdt)));
    let (_, dom) = shown(&ws, &form);
    assert!(said_on(&dom).contains("azproxy deploy FILE"), "{}", said_on(&dom));
}

#[test]
fn the_form_shows_the_framework_of_the_folder_its_output_folder_and_every_other_framework_when_asked() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let form = DeploySheet::Deploy { page: page_id(&ws, "Company site") };
    open(&mut ws, form.clone());
    ws.deploy_ui.drafts.path = "/work/blog".to_string();
    let seen = |look: FolderLook| FolderState::Seen { path: "/work/blog".to_string(), look };
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &[], &["workspace-deploy-site-0", "workspace-deploy-output"]);
    ws.deploy_ui.folder = seen(FolderLook::Sites(vec![FolderSite { framework: Framework::Astro, name: "Astro 5.1.0".to_string(), output: OutputFolder::Named("dist".to_string()), pages: SitePages::NotMade }]));
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-site-0", "workspace-deploy-framework-all", "workspace-deploy-output", "workspace-deploy-workflow"], &["workspace-deploy-framework-hugo"]);
    let said = said_on(&dom);
    assert!(said.contains("Astro 5.1.0") && said.contains("--framework astro"), "{said}");
    press(&mut ws, act(DeployAct::AllFrameworks));
    press(&mut ws, act(DeployAct::Made(Made::By(Framework::Hugo))));
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-site-0", "workspace-deploy-framework-hugo", "workspace-deploy-framework-static", "workspace-deploy-output"], &["workspace-deploy-framework-all", "workspace-deploy-framework-hono", "workspace-deploy-workflow"]);
    assert!(said_on(&dom).contains("--framework hugo --output public"));
    // None is known: all of them at once, and no output folder before one is chosen.
    ws.deploy_ui.folder = seen(FolderLook::NoneKnown);
    ws.deploy_ui.made = Made::Unsaid;
    ws.deploy_ui.all_frameworks = false;
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-framework-hugo"], &["workspace-deploy-output", "workspace-deploy-framework-all"]);
    ws.deploy_ui.folder = seen(FolderLook::Php("WordPress".to_string()));
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-php"], &["workspace-deploy-framework-hugo", "workspace-deploy-output"]);
    ws.deploy_ui.folder = seen(FolderLook::HasSiteFile { workflow: None, address: None, setup: None });
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &[], &["workspace-deploy-php", "workspace-deploy-framework-hugo", "workspace-deploy-output", "workspace-deploy-workflow"]);
    ws.deploy_ui.folder = seen(FolderLook::HasSiteFile { workflow: Some(Framework::Astro), address: None, setup: None });
    let (_, dom) = shown(&ws, &form);
    assert_ids(&dom, &["workspace-deploy-workflow"], &["workspace-deploy-framework-hugo", "workspace-deploy-output"]);
}

#[test]
fn the_rollout_form_offers_the_versions_the_steps_and_the_command() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    let form = DeploySheet::Rollout { page: id };
    open(&mut ws, form.clone());
    let (title, dom) = shown(&ws, &form);
    assert_eq!(title, "azworkspace-pages-sheet-rollout");
    assert_ids(
        &dom,
        &[
            "workspace-deploy-version-v5",
            "workspace-deploy-version-v4",
            "workspace-deploy-version-v1",
            "workspace-deploy-percent-5",
            "workspace-deploy-percent-25",
            "workspace-deploy-percent-100",
            "workspace-rollout-go",
            "workspace-deploy-command-0",
        ],
        &["workspace-deploy-percent-30"],
    );
    assert!(said_on(&dom).contains("azproxy deploy --percent 25"), "{}", said_on(&dom));
    press(&mut ws, act(DeployAct::Percent(100)));
    let (_, dom) = shown(&ws, &form);
    assert!(said_on(&dom).contains("azproxy deploy --percent 100"));
}

#[test]
fn the_rollback_question_names_both_versions() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Documentation");
    let form = DeploySheet::RollBack { page: id };
    open(&mut ws, form.clone());
    let (title, dom) = shown(&ws, &form);
    assert_eq!(title, "azworkspace-pages-sheet-rollback");
    assert_ids(&dom, &["workspace-rollback-go", "workspace-deploy-command-0", "workspace-sheet-cancel"], &[]);
    let said = said_on(&dom);
    assert!(said.contains("v3") && said.contains("v2"), "{said}");
}

#[test]
fn the_preview_form_offers_the_lengths_and_the_command_that_holds_no_link() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    let form = DeploySheet::Preview { page: id };
    open(&mut ws, form.clone());
    let (title, dom) = shown(&ws, &form);
    assert_eq!(title, "azworkspace-pages-sheet-preview");
    for minutes in MINUTE_CHOICES {
        assert!(has_id(&dom, &format!("workspace-deploy-minutes-{minutes}")), "{minutes}");
    }
    assert_ids(&dom, &["workspace-preview-go", "workspace-deploy-command-0"], &[]);
    assert!(!said_on(&dom).contains("azp-preview"));
}

#[test]
fn a_form_for_a_page_that_is_gone_says_so_and_has_no_button_that_calls() {
    let _words = crate::l10n::in_english();
    let (ws, _machines) = window();
    for form in [
        DeploySheet::Deploy { page: "pag-gone".to_string() },
        DeploySheet::Rollout { page: "pag-gone".to_string() },
        DeploySheet::RollBack { page: "pag-gone".to_string() },
        DeploySheet::Preview { page: "pag-gone".to_string() },
    ] {
        let (_, dom) = shown(&ws, &form);
        assert_ids(&dom, &[], &["workspace-deploy-go", "workspace-rollout-go", "workspace-rollback-go", "workspace-preview-go"]);
    }
}

#[test]
fn the_link_is_on_the_sheet_with_a_qr_code_and_a_copy_button_until_the_sheet_is_closed() {
    let _words = crate::l10n::in_english();
    let (mut ws, _machines) = window();
    let id = page_id(&ws, "Company site");
    open(&mut ws, DeploySheet::Preview { page: id.clone() });
    press(&mut ws, act(DeployAct::Preview));
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Links { page: id.clone() }));
    let links = DeploySheet::Links { page: id };
    let (title, dom) = shown(&ws, &links);
    assert_eq!(title, "azworkspace-pages-sheet-links");
    assert_ids(&dom, &["workspace-preview-link-0", "workspace-preview-copy-0", "workspace-sheet-close"], &["workspace-preview-link-1"]);
    let said = said_on(&dom);
    assert!(said.contains("https://www.example.org/?azp-preview="), "the link is on the sheet");
    assert!(said.contains("shown once"));
    let url = ws.deploy_ui.shown[0].url.to_string();
    assert!(qr(&url).is_some(), "the QR code fits");
    ws.close_sheet();
    let (_, dom) = shown(&ws, &links);
    assert_ids(&dom, &["workspace-sheet-close"], &["workspace-preview-link-0", "workspace-preview-copy-0"]);
    let said = said_on(&dom);
    assert!(!said.contains("azp-preview"), "the link is gone");
    assert!(said.contains("shown only once"));
}

#[test]
fn a_text_too_long_for_the_code_is_left_without_one() {
    assert!(qr(&"x".repeat(10_000)).is_none());
    assert!(qr("https://www.example.org/?azp-preview=abc").is_some());
}

#[test]
fn a_dead_machine_shows_in_the_part_as_a_red_line() {
    let _words = crate::l10n::in_english();
    let (mut ws, machines) = window();
    machines.set_health("pages-vm-2", Health::Down);
    press(&mut ws, act(DeployAct::Look));
    let dom = part_of(&ws, "Company site");
    assert!(said_on(&dom).contains(&t("azworkspace-pages-report-down")), "{}", said_on(&dom));
}

#[test]
fn the_tag_of_a_live_version_has_its_words() {
    let _words = crate::l10n::in_english();
    assert!(said_on(&ws_deploy_ui::live_tag("v4")).contains("v4"));
}

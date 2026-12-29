use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    checks::Level,
    groups::day_of,
    limits::Limits,
    networks::{MemberChange, NetworkKind},
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages::PagesCtx,
    pages_backend::PagesBackend,
    pages_backend_fake::{FakePages, Health},
    pages_net::{Agreement, PREVIEW_MINUTES},
    pages_sample::sample_with_pages,
};

use super::*;
use crate::{
    ws::{Field, Services},
    ws_deploy::{SourceKind, LOOK_EVERY_SECS, SILENT_SECS},
    ws_actions::{reduce as reduce_act, Act},
    ws_backends::Backends,
    ws_e2e::press,
    ws_lines::Place,
    ws_newsite::{NewField, NewSheet, Pick},
    ws_pages::{PageField, PageSheet, PagesAct},
};

/// The sample with two networks of pages, and the stand-in machines that match it. The second machine of `main` is behind.
fn world() -> (Ws, Arc<FakePages>) {
    let (workspace, machines) = sample_world();
    let machines = Arc::new(machines);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.services.backends.pages = machines.clone();
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    (ws, machines)
}

/// The same, with every machine taking every change.
fn world_all_up() -> (Ws, Arc<FakePages>) {
    let (ws, machines) = world();
    machines.set_health("pages-vm-2", Health::Up);
    (ws, machines)
}

fn page(ws: &Ws, name: &str) -> String {
    ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn deploy(act: DeployAct) -> Act {
    Act::Deploy(act)
}

fn open(ws: &mut Ws, sheet: DeploySheet) {
    press(ws, deploy(DeployAct::Sheet(sheet)));
}

fn live_of(ws: &Ws, id: &str) -> Option<String> {
    ws.workspace.page(id).and_then(|p| p.live.clone())
}

#[test]
fn a_new_version_of_a_page_that_follows_the_newest_waits_on_the_machines() {
    let (mut ws, machines) = world();
    let docs = page(&ws, "Documentation");
    open(&mut ws, DeploySheet::Deploy { page: docs.clone() });
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Deploy { page: docs.clone() }));
    ws.deploy_ui.drafts.path = "/work/docs/out".to_string();
    press(&mut ws, deploy(DeployAct::Deploy));
    assert_eq!(ws.sheet, Sheet::None);
    let found = ws.workspace.page(&docs).expect("the page");
    assert_eq!(found.versions.last().map(|v| v.label.as_str()), Some("v4"), "the machines hold it, so the page lists it");
    assert!(!found.follow_newest, "the mode that holds the newest back is noted");
    assert_eq!(found.live.as_deref(), Some("v3"), "nobody sees it before it is rolled out");
    assert_eq!(found.staged_versions().len(), 1);
    let calls = machines.calls();
    let mode = calls.iter().position(|c| c.starts_with("mode docs.example.org staged")).expect("the mode");
    let sent = calls.iter().position(|c| c.starts_with("deploy docs.example.org v4 to main (folder)")).expect("the deploy");
    assert!(mode < sent, "the mode is set before the version comes: {calls:?}");
    assert_eq!(ws.deploy_ui.paths.get(&docs).map(String::as_str), Some("/work/docs/out"), "the form starts with it next time");
}

/// "Roll out to 5 %" of AzDrive, as far as the person's last press.
#[test]
fn a_folder_that_is_rolled_out_opens_the_form_of_the_share_when_it_is_on_the_servers() {
    let (mut ws, _machines) = world_all_up();
    let docs = page(&ws, "Documentation");
    ws.deploy_ui.paths.insert(docs.clone(), "/work/docs/out".to_string());
    press(&mut ws, deploy(DeployAct::RollOutFolder("/work/docs/out".to_string())));
    assert_eq!((ws.view(), &ws.sheet), (View::Pages, &Sheet::Deploy(DeploySheet::Deploy { page: docs.clone() })));
    press(&mut ws, deploy(DeployAct::Deploy));
    assert_eq!((&ws.sheet, ws.deploy_ui.percent), (&Sheet::Deploy(DeploySheet::Rollout { page: docs.clone() }), FIRST_SHARE));
    assert_eq!(ws.deploy_ui.version.as_deref(), Some("v4"), "the version that waits");
    press(&mut ws, deploy(DeployAct::Rollout));
    let rollout = ws.workspace.page(&docs).and_then(|page| page.rollout.clone()).expect("a rollout");
    assert_eq!((rollout.version.as_str(), rollout.percent), ("v4", FIRST_SHARE));
    assert_eq!(live_of(&ws, &docs).as_deref(), Some("v3"));
}

/// The run before this one wrote down where the pages came from.
#[test]
fn a_page_knows_its_folder_after_a_restart() {
    let dir = azul_storage::testing::TempDir::new("azworkspace-websites");
    let (mut ws, _machines) = world();
    ws.home = dir.path().to_path_buf();
    let docs = page(&ws, "Documentation");
    let host = ws.workspace.page(&docs).unwrap().address.clone();
    websites::remember(&ws.home, Path::new("/work/docs"), &host).unwrap();
    websites::remember(&ws.home, Path::new("/work/other"), "other.example").unwrap();
    read_folders(&mut ws);
    assert_eq!(ws.deploy_ui.paths.iter().collect::<Vec<_>>(), [(&docs, &"/work/docs".to_string())]);
    // a sample run writes nothing down
    made_from(&mut ws, docs.clone(), "/work/elsewhere".to_string());
    assert_eq!(websites::host_of(&ws.home, Path::new("/work/docs")), Some(host));
}

#[test]
fn the_first_version_goes_live_at_once_and_then_the_mode_is_set_so_the_next_ones_wait() {
    let (mut ws, machines) = world_all_up();
    let (actor, today, limits) = (ws.actor(), ws.today(), Limits::default());
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    let main = ws.workspace.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == "main").map(|n| n.id.clone()).expect("main");
    let added = ws.workspace.add_page(&c, "Shop", "Shop.sdt", azworkspace_core::pages::PageMode::Proxy).expect("a page");
    ws.workspace.set_page_address(&c, &added.id, "shop.example.org").expect("an address");
    ws.workspace.set_page_network(&c, &added.id, &main, true).expect("a network");
    open(&mut ws, DeploySheet::Deploy { page: added.id.clone() });
    ws.deploy_ui.drafts.path = "/work/shop".to_string();
    press(&mut ws, deploy(DeployAct::Deploy));
    let calls = machines.calls();
    let sent = calls.iter().position(|c| c.starts_with("deploy shop.example.org v1")).expect("the deploy");
    let mode = calls.iter().position(|c| c.starts_with("mode shop.example.org staged")).expect("the mode");
    assert!(sent < mode, "the first version has to be live before anything can hold the next back: {calls:?}");
    let found = ws.workspace.page(&added.id).expect("the page");
    assert_eq!(found.live.as_deref(), Some("v1"));
    assert!(!found.follow_newest);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-deploy"));
}

#[test]
fn a_form_without_a_folder_stays_open_with_words_and_calls_nothing() {
    let (mut ws, machines) = world();
    let before = machines.calls();
    let docs = page(&ws, "Documentation");
    open(&mut ws, DeploySheet::Deploy { page: docs.clone() });
    let effects = reduce_act(&mut ws, deploy(DeployAct::Deploy));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-deploy-path-empty"));
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Deploy { page: docs }));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Job(_))));
    assert_eq!(machines.calls(), before, "nothing was asked of the machines");
}

#[test]
fn a_staged_version_goes_to_a_share_of_the_visitors_and_then_to_everybody() {
    let (mut ws, _machines) = world();
    let press_kit = page(&ws, "Press kit");
    open(&mut ws, DeploySheet::Deploy { page: press_kit.clone() });
    ws.deploy_ui.drafts.path = "/work/press".to_string();
    press(&mut ws, deploy(DeployAct::Deploy));
    assert_eq!(live_of(&ws, &press_kit).as_deref(), Some("v2"));
    open(&mut ws, DeploySheet::Rollout { page: press_kit.clone() });
    assert_eq!(ws.deploy_ui.version.as_deref(), Some("v3"), "the form starts with the newest that waits");
    press(&mut ws, deploy(DeployAct::Percent(50)));
    press(&mut ws, deploy(DeployAct::Rollout));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-rollout"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("percent")), Some("50"));
    let found = ws.workspace.page(&press_kit).expect("the page");
    assert_eq!(found.rollout.as_ref().map(|r| (r.version.as_str(), r.percent)), Some(("v3", 50)));
    assert_eq!(found.live.as_deref(), Some("v2"));
    open(&mut ws, DeploySheet::Rollout { page: press_kit.clone() });
    press(&mut ws, deploy(DeployAct::Percent(100)));
    press(&mut ws, deploy(DeployAct::Rollout));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-live"));
    let found = ws.workspace.page(&press_kit).expect("the page");
    assert_eq!(found.live.as_deref(), Some("v3"));
    assert!(found.rollout.is_none());
    assert!(!found.history.is_empty(), "what was rolled out is kept for the one who watches a release");
}

#[test]
fn the_share_and_the_minutes_are_kept_inside_what_the_model_takes() {
    let (mut ws, _machines) = world();
    press(&mut ws, deploy(DeployAct::Percent(0)));
    assert_eq!(ws.deploy_ui.percent, 1);
    press(&mut ws, deploy(DeployAct::Percent(250)));
    assert_eq!(ws.deploy_ui.percent, 100);
    press(&mut ws, deploy(DeployAct::Minutes(u32::MAX)));
    assert_eq!(ws.deploy_ui.minutes, PREVIEW_MINUTES.1);
    press(&mut ws, deploy(DeployAct::Minutes(0)));
    assert_eq!(ws.deploy_ui.minutes, PREVIEW_MINUTES.0);
}

#[test]
fn a_machine_that_is_behind_is_named_and_a_new_send_brings_it_up() {
    let (mut ws, machines) = world();
    let company = page(&ws, "Company site");
    press(&mut ws, deploy(DeployAct::Resend(company.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-delivery-missed"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("done")), Some("1"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("total")), Some("2"));
    assert_eq!(ws.activity.first().map(|line| &line.words), ws.notice.as_ref(), "it can be read again when a form has opened over it");
    let found = ws.workspace.page(&company).expect("the page");
    assert!(matches!(ws.workspace.page_agreement(found), Agreement::Differs { .. }));
    machines.set_health("pages-vm-2", Health::Up);
    press(&mut ws, deploy(DeployAct::Resend(company.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-resend"));
    let found = ws.workspace.page(&company).expect("the page");
    assert!(matches!(ws.workspace.page_agreement(found), Agreement::All { count: 2 }), "the machines say the same now");
}

#[test]
fn the_visitors_go_back_to_the_version_before() {
    let (mut ws, _machines) = world();
    let press_kit = page(&ws, "Press kit");
    assert_eq!(why_not_roll_back(&ws, &press_kit), None);
    open(&mut ws, DeploySheet::RollBack { page: press_kit.clone() });
    press(&mut ws, deploy(DeployAct::RollBack));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-rollback"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("version")), Some("v1"));
    assert_eq!(live_of(&ws, &press_kit).as_deref(), Some("v1"));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_rollback_while_a_rollout_runs_gives_everybody_the_live_version() {
    let (mut ws, _machines) = world_all_up();
    let company = page(&ws, "Company site");
    open(&mut ws, DeploySheet::RollBack { page: company.clone() });
    press(&mut ws, deploy(DeployAct::RollBack));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("version")), Some("v4"));
    let found = ws.workspace.page(&company).expect("the page");
    assert_eq!(found.live.as_deref(), Some("v4"));
    assert!(found.rollout.is_none(), "no share is left on the new version");
}

#[test]
fn a_preview_link_is_shown_once_held_in_memory_and_gone_with_its_sheet() {
    let (mut ws, machines) = world();
    let company = page(&ws, "Company site");
    open(&mut ws, DeploySheet::Preview { page: company.clone() });
    press(&mut ws, deploy(DeployAct::Minutes(15)));
    press(&mut ws, deploy(DeployAct::Preview));
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Links { page: company.clone() }));
    assert_eq!(ws.deploy_ui.shown.len(), 1);
    let url = ws.deploy_ui.shown[0].url.to_string();
    assert!(url.starts_with("https://www.example.org/?azp-preview="), "{}", url.split('=').next().unwrap_or_default());
    assert_eq!(ws.deploy_ui.shown[0].until, SAMPLE_SECONDS + 15 * 60);
    assert!(!format!("{:?}", ws.deploy_ui).contains("azp-preview"), "no Debug output holds the link");
    assert!(!serde_json::to_string(&ws.workspace).expect("the file").contains("azp-preview"), "no file holds the link");
    assert!(machines.calls().iter().all(|c| !c.contains("azp-preview")), "no call line holds it");
    let effects = reduce_act(&mut ws, deploy(DeployAct::CopyLink(0)));
    assert!(effects.iter().any(|e| matches!(e, Effect::CopySecret(text) if text.as_str() == url)));
    assert!(reduce_act(&mut ws, deploy(DeployAct::CopyLink(7))).is_empty(), "a number that is no link copies nothing");
    ws.close_sheet();
    assert!(ws.deploy_ui.shown.is_empty());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn going_to_another_section_forgets_the_links_too() {
    let (mut ws, _machines) = world();
    let company = page(&ws, "Company site");
    open(&mut ws, DeploySheet::Preview { page: company });
    press(&mut ws, deploy(DeployAct::Preview));
    assert_eq!(ws.deploy_ui.shown.len(), 1);
    ws.open_section(crate::ws_nav::Section::Servers);
    assert!(ws.deploy_ui.shown.is_empty());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_previews_of_a_page_end_on_every_machine() {
    let (mut ws, machines) = world_all_up();
    let company = page(&ws, "Company site");
    assert_eq!(ws.workspace.page(&company).expect("the page").live_previews(SAMPLE_SECONDS).len(), 1);
    press(&mut ws, deploy(DeployAct::EndPreviews(company.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-revoke"));
    assert!(ws.workspace.page(&company).expect("the page").live_previews(SAMPLE_SECONDS).is_empty());
    assert!(machines.site_on("pages-vm-1", "www.example.org").expect("the site").previews.is_empty());
}

#[test]
fn a_page_is_paused_when_its_servers_say_so_and_goes_on_again() {
    let (mut ws, machines) = world_all_up();
    let company = page(&ws, "Company site");
    let state = |ws: &Ws| ws.workspace.page_rows(ws.today()).into_iter().find(|row| row.id == company).map(|row| row.state.key).expect("the row");
    let before = state(&ws);
    press(&mut ws, deploy(DeployAct::Pause { page: company.clone(), on: true }));
    assert_eq!((notice_key(&ws), state(&ws).as_str()), (Some("azworkspace-pages-done-pause"), "azworkspace-pages-state-paused"));
    assert!(machines.site_on("pages-vm-1", "www.example.org").expect("the site").paused);
    press(&mut ws, deploy(DeployAct::Pause { page: company.clone(), on: false }));
    assert_eq!((notice_key(&ws), state(&ws)), (Some("azworkspace-pages-done-go-on"), before));
    assert!(!machines.site_on("pages-vm-1", "www.example.org").expect("the site").paused);
}

#[test]
fn a_pause_that_a_server_missed_or_refused_is_not_called_done() {
    let (mut ws, _machines) = world();
    let company = page(&ws, "Company site");
    press(&mut ws, deploy(DeployAct::Pause { page: company.clone(), on: true }));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-delivery-missed"), "one server is off");
    let (mut ws, machines) = world_all_up();
    machines.fail_next(azworkspace_core::pages_backend::PagesError::Unreachable);
    press(&mut ws, deploy(DeployAct::Pause { page: company.clone(), on: true }));
    assert!(!ws.workspace.page(&company).expect("the page").is_paused(), "nothing is noted that no server said");
}

#[test]
fn a_removed_page_leaves_its_servers_first_and_then_the_list() {
    let (mut ws, machines) = world_all_up();
    let company = page(&ws, "Company site");
    assert!(machines.site_on("pages-vm-1", "www.example.org").is_some());
    press(&mut ws, deploy(DeployAct::Remove(company.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-done-remove"));
    assert!(machines.site_on("pages-vm-1", "www.example.org").is_none());
    assert!(ws.workspace.page(&company).is_none());
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.notice.as_ref().and_then(|words| words.get("host")), Some("www.example.org"));
}

#[test]
fn a_page_that_moves_to_another_address_says_that_the_old_one_still_answers_and_its_database_goes_with_the_page() {
    let (mut ws, _machines) = world_all_up();
    let company = page(&ws, "Company site");
    press(&mut ws, deploy(DeployAct::Look));
    press(&mut ws, Act::Pages(PagesAct::Sheet(PageSheet::Address { id: company.clone() })));
    ws.keep_draft(&Field::Pages(PageField::Address), "new.example.org");
    press(&mut ws, Act::Pages(PagesAct::SaveAddress));
    assert_eq!((notice_key(&ws), ws.notice.as_ref().and_then(|words| words.get("host"))), (Some("azworkspace-pages-address-old"), Some("www.example.org")));
    assert!(ws.notice.as_ref().and_then(|words| words.get("command")).is_some_and(|command| command.starts_with("azproxy site remove www.example.org --network ")), "{:?}", ws.notice);
    let (actor, today, limits) = (ws.actor(), ws.today(), Limits::default());
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    let db = ws.workspace.add_database(&c, "Shop", "mysql://db.example.net:3306/shop").expect("a database").id;
    ws.workspace.bind_site(&c, &db, "new.example.org", "main", azworkspace_core::databases::DbAccess::ReadOnly).expect("bound");
    ws.workspace.remove_page(&c, &company).expect("removed");
    assert!(ws.workspace.database(&db).expect("the database").bindings.is_empty());
}

#[test]
fn the_question_before_a_served_page_goes_offers_its_servers_and_the_list_alone() {
    let _words = crate::l10n::in_english();
    let (ws, _machines) = world();
    let company = page(&ws, "Company site");
    let (_, dom) = crate::ws_host_pages::sheet(&ws, &RefAny::new(()), &PageSheet::Remove { id: company });
    for id in ["workspace-page-remove-go", "workspace-page-remove-list", "workspace-sheet-cancel"] {
        assert!(crate::has_id(&dom, id), "{id}");
    }
}

#[test]
fn a_page_that_one_server_still_has_stays_in_the_list() {
    let (mut ws, machines) = world();
    let company = page(&ws, "Company site");
    press(&mut ws, deploy(DeployAct::Remove(company.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-delivery-missed"));
    assert!(machines.site_on("pages-vm-1", "www.example.org").is_none(), "the one that answers did it");
    assert!(ws.workspace.page(&company).is_some(), "the way to try again");
}

#[test]
fn a_form_is_refused_in_words_for_a_page_that_is_no_proxy_page_or_has_no_machine() {
    let (mut ws, _machines) = world();
    let handbook = page(&ws, "Handbook");
    assert_eq!(why_not(&ws, &handbook), Some("azworkspace-pages-rollout-needs-proxy"));
    let (actor, today, limits) = (ws.actor(), ws.today(), Limits::default());
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    let added = ws.workspace.add_page(&c, "Lonely", "Lonely.sdt", azworkspace_core::pages::PageMode::Proxy).expect("a page");
    ws.workspace.set_page_address(&c, &added.id, "lonely.example.org").expect("an address");
    assert_eq!(why_not(&ws, &added.id), Some("azworkspace-pages-rollout-needs-network"));
    press(&mut ws, deploy(DeployAct::EndPreviews(added.id.clone())));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-rollout-needs-network"));
    let company = page(&ws, "Company site");
    assert_eq!(why_not(&ws, &company), None);
}

#[test]
fn a_page_with_one_version_has_nothing_to_go_back_to() {
    let (mut ws, _machines) = world();
    let press_kit = page(&ws, "Press kit");
    if let Some(found) = ws.workspace.pages.list.iter_mut().find(|p| p.id == press_kit) {
        found.versions.truncate(1);
        found.live = found.versions.first().map(|v| v.label.clone());
    }
    assert_eq!(why_not_roll_back(&ws, &press_kit), Some("azworkspace-pages-no-older"));
}

#[test]
fn a_person_who_may_not_change_the_pages_opens_no_sheet_and_calls_nothing() {
    let (mut ws, machines) = world();
    let before = machines.calls();
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    let company = page(&ws, "Company site");
    assert_eq!(why_not(&ws, &company), Some("azworkspace-pages-not-allowed"));
    for sheet in [
        DeploySheet::Deploy { page: company.clone() },
        DeploySheet::Rollout { page: company.clone() },
        DeploySheet::RollBack { page: company.clone() },
        DeploySheet::Preview { page: company.clone() },
    ] {
        ws.notice = None;
        press(&mut ws, deploy(DeployAct::Sheet(sheet)));
        assert_eq!(notice_key(&ws), Some("azworkspace-pages-not-allowed"));
        assert_eq!(ws.sheet, Sheet::None);
    }
    press(&mut ws, deploy(DeployAct::EndPreviews(company)));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-not-allowed"));
    assert_eq!(machines.calls(), before, "nothing was asked of the machines");
}

#[test]
fn a_phone_goes_back_to_the_page_after_a_call() {
    let (mut ws, _machines) = world();
    ws.phone = true;
    let press_kit = page(&ws, "Press kit");
    ws.sheet = Sheet::Pages(PageSheet::Page { id: press_kit.clone() });
    open(&mut ws, DeploySheet::RollBack { page: press_kit.clone() });
    press(&mut ws, deploy(DeployAct::RollBack));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id: press_kit.clone() }));
    open(&mut ws, DeploySheet::Rollout { page: press_kit.clone() });
    press(&mut ws, deploy(DeployAct::Back(Some(press_kit.clone()))));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id: press_kit }));
    press(&mut ws, deploy(DeployAct::Back(None)));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_sheets_show_the_commands_that_do_the_same() {
    let (mut ws, _machines) = world();
    let company = page(&ws, "Company site");
    let sheet = DeploySheet::Deploy { page: company.clone() };
    open(&mut ws, sheet.clone());
    let placeholder = commands(&ws, &sheet);
    assert_eq!(placeholder.len(), 1, "one line for each network of the page");
    assert!(placeholder[0].starts_with("azproxy deploy FOLDER"), "{}", placeholder[0]);
    ws.deploy_ui.drafts.path = "/work/site".to_string();
    assert!(commands(&ws, &sheet)[0].contains("/work/site"));
    press(&mut ws, deploy(DeployAct::Source(SourceKind::Sdt)));
    assert!(commands(&ws, &sheet)[0].starts_with("azproxy deploy /work/site"));
    let rollout = DeploySheet::Rollout { page: company.clone() };
    open(&mut ws, rollout.clone());
    press(&mut ws, deploy(DeployAct::Percent(50)));
    let line = &commands(&ws, &rollout)[0];
    assert!(line.starts_with("azproxy deploy --percent 50 --site www.example.org --version 5 --old 4"), "{line}");
    let back = commands(&ws, &DeploySheet::RollBack { page: company.clone() });
    assert!(back[0].starts_with("azproxy deploy --percent 100"), "{back:?}");
    let preview = commands(&ws, &DeploySheet::Preview { page: company.clone() });
    assert!(preview[0].starts_with("azproxy preview --site www.example.org --version 5"), "{preview:?}");
    assert!(preview[0].contains("--minutes 60"));
    assert!(commands(&ws, &DeploySheet::Links { page: company }).is_empty());
}

#[test]
fn every_page_of_two_networks_gets_one_line_for_each() {
    let (mut ws, _machines) = world();
    let docs = page(&ws, "Documentation");
    let edge = ws.workspace.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == "edge").map(|n| n.id.clone()).expect("edge");
    let (actor, today, limits) = (ws.actor(), ws.today(), Limits::default());
    let c = PagesCtx { actor: &actor, today, limits: &limits };
    ws.workspace.set_page_network(&c, &docs, &edge, true).expect("a second network");
    let lines = commands(&ws, &DeploySheet::Deploy { page: docs });
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().any(|l| l.contains("--network main")) && lines.iter().any(|l| l.contains("--network edge")));
}

#[test]
fn a_look_shows_what_the_machines_hold_and_a_window_without_machines_says_so() {
    let (mut ws, _machines) = world();
    press(&mut ws, deploy(DeployAct::Look));
    assert!(ws.deploy_ui.looked_at > 0);
    assert!(ws.deploy_ui.look_error.is_none());
    let mut bare = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_pages(), Limits::default(), Services::sample(), None);
    let effects = reduce_act(&mut bare, deploy(DeployAct::Look));
    assert_eq!(notice_key(&bare), Some("azworkspace-pages-look-none"));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Job(_))));
}

#[test]
fn the_timer_looks_once_a_minute_and_never_in_a_sample() {
    let (mut ws, _machines) = world();
    assert_eq!(due(&ws, 10_000), None, "a sample run never looks by itself");
    ws.services.sample_dns = None;
    ws.onboarding_open = false;
    for server in &mut ws.workspace.servers {
        server.key = None;
    }
    ws.deploy_ui.looked_at = 0;
    assert_eq!(due(&ws, 10_000), Some(DeployAct::Look));
    ws.deploy_ui.looked_at = 10_000 - LOOK_EVERY_SECS + 1;
    assert_eq!(due(&ws, 10_000), None);
    ws.deploy_ui.looked_at = 10_000 - LOOK_EVERY_SECS;
    assert_eq!(due(&ws, 10_000), Some(DeployAct::Look));
    ws.running = 1;
    assert_eq!(due(&ws, 10_000), None, "not while a job runs");
    ws.running = 0;
    ws.onboarding_open = true;
    assert_eq!(due(&ws, 10_000), None, "not while the first start runs");
}

#[test]
fn a_backend_that_is_not_connected_says_so_and_the_model_keeps_what_it_had() {
    let (mut ws, _machines) = world();
    ws.services.backends = Backends::unbuilt();
    let docs = page(&ws, "Documentation");
    let before = ws.workspace.page(&docs).expect("the page").clone();
    open(&mut ws, DeploySheet::Deploy { page: docs.clone() });
    ws.deploy_ui.drafts.path = "/work/docs".to_string();
    press(&mut ws, deploy(DeployAct::Deploy));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-backend-not-built"));
    assert_eq!(ws.deploy_ui.look_error.as_ref().map(|w| w.key.as_str()), Some("azworkspace-pages-backend-not-built"));
    let after = ws.workspace.page(&docs).expect("the page");
    assert_eq!(after.versions, before.versions);
    assert_eq!(after.live, before.live);
    assert_eq!(after.follow_newest, before.follow_newest);
}

#[test]
fn a_refusal_of_the_machines_is_said_in_words_and_kept_in_the_log() {
    let (mut ws, machines) = world();
    let company = page(&ws, "Company site");
    machines.fail_next(azworkspace_core::pages_backend::PagesError::Unreachable);
    open(&mut ws, DeploySheet::Rollout { page: company });
    press(&mut ws, deploy(DeployAct::Rollout));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-backend-unreachable"));
    assert!(ws.activity.iter().any(|a| a.words.key == "azworkspace-pages-backend-unreachable"));
}

#[test]
fn a_machine_that_is_silent_for_two_minutes_is_told_once_and_forgotten_when_it_answers() {
    let (mut ws, machines) = world();
    machines.set_health("pages-vm-2", Health::Down);
    let reads = vec![azworkspace_core::pages_backend::NetworkRead { network: "main".to_string(), sites: machines.read_sites("main").expect("the sites") }];
    update_silence(&mut ws, &reads, 1_000);
    assert!(ws.outbox.is_empty(), "not yet");
    update_silence(&mut ws, &reads, 1_000 + SILENT_SECS - 1);
    assert!(ws.outbox.is_empty());
    update_silence(&mut ws, &reads, 1_000 + SILENT_SECS);
    assert_eq!(ws.outbox.len(), 1);
    assert_eq!(ws.outbox[0].id, "azworkspace-silent-pages-vm-2");
    assert_eq!(ws.outbox[0].body.get("minutes"), Some("2"));
    assert!(!ws.outbox[0].body.get("name").unwrap_or_default().is_empty());
    update_silence(&mut ws, &reads, 1_000 + 10 * SILENT_SECS);
    assert_eq!(ws.outbox.len(), 1, "once for each stretch of silence");
    ws.deploy_ui.looked_at = 1_000 + 180;
    let found = lines(&ws);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].level, Level::Fail);
    assert_eq!(found[0].words.get("minutes"), Some("3"));
    assert!(matches!(&found[0].place, Place::Server(_)));
    machines.set_health("pages-vm-2", Health::Up);
    let reads = vec![azworkspace_core::pages_backend::NetworkRead { network: "main".to_string(), sites: machines.read_sites("main").expect("the sites") }];
    update_silence(&mut ws, &reads, 5_000);
    assert!(ws.deploy_ui.silent.is_empty());
    assert!(lines(&ws).is_empty());
    machines.set_health("pages-vm-2", Health::Down);
    let reads = vec![azworkspace_core::pages_backend::NetworkRead { network: "main".to_string(), sites: machines.read_sites("main").expect("the sites") }];
    update_silence(&mut ws, &reads, 6_000);
    update_silence(&mut ws, &reads, 6_000 + SILENT_SECS);
    assert_eq!(ws.outbox.len(), 2, "a new stretch of silence is told again");
}

#[test]
fn a_silent_machine_in_less_than_two_minutes_has_no_line() {
    let (mut ws, machines) = world();
    machines.set_health("pages-vm-2", Health::Down);
    let reads = vec![azworkspace_core::pages_backend::NetworkRead { network: "main".to_string(), sites: machines.read_sites("main").expect("the sites") }];
    update_silence(&mut ws, &reads, 1_000);
    ws.deploy_ui.looked_at = 1_000 + SILENT_SECS - 1;
    assert!(lines(&ws).is_empty());
}

#[test]
fn a_network_is_made_to_match_by_a_job_for_pages_networks_only() {
    let (ws, _machines) = world();
    let main = ws.workspace.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == "main").map(|n| n.id.clone()).expect("main");
    let runners = ws.workspace.networks_of_kind(NetworkKind::Runners)[0].id.clone();
    assert!(sync_job(&ws, &main, MemberChange::Made).is_some());
    assert!(sync_job(&ws, &runners, MemberChange::Made).is_none(), "the mesh of the runners is made by the programs themselves");
    assert!(sync_job(&ws, "net-gone", MemberChange::Made).is_none());
}

#[test]
fn the_sheets_have_names_for_the_state_op() {
    let p = || "p".to_string();
    assert_eq!(ws_deploy::name(&DeploySheet::Deploy { page: p() }), "deploy");
    assert_eq!(ws_deploy::name(&DeploySheet::Rollout { page: p() }), "rollout");
    assert_eq!(ws_deploy::name(&DeploySheet::RollBack { page: p() }), "rollback");
    assert_eq!(ws_deploy::name(&DeploySheet::Preview { page: p() }), "preview");
    assert_eq!(ws_deploy::name(&DeploySheet::Links { page: p() }), "preview-links");
    assert_eq!(DeploySheet::Links { page: p() }.page(), "p");
}

// ---- a folder of another program ----

#[test]
fn a_folder_that_was_handed_over_opens_the_question_and_a_new_page_leads_to_its_form() {
    let (mut ws, _machines) = world_all_up();
    ws.open_section(Section::Settings);
    press(&mut ws, deploy(DeployAct::Folder("/home/anna/blog".to_string())));
    assert_eq!(ws.section, Section::Pages);
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Into { folder: "/home/anna/blog".to_string() }));
    press(&mut ws, deploy(DeployAct::NewPage("/home/anna/blog".to_string())));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::AddFor { folder: "/home/anna/blog".to_string(), address: None }));
    ws.pages_ui.drafts.set(PageField::Address, "blog.example.org");
    press(&mut ws, Act::Pages(PagesAct::SavePage));
    let blog = page(&ws, "blog");
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Deploy { page: blog }), "{:?}", ws.notice);
    assert_eq!(ws.deploy_ui.drafts.path, "/home/anna/blog");
}

/// A WordPress is set up on the servers: its form asks for the admin and the database, and the next version goes to the same page.
#[test]
fn the_folder_of_a_wordpress_becomes_a_new_site_and_its_page_knows_the_folder() {
    let (mut ws, machines) = world_all_up();
    // a site is made only where its page can be saved
    let home = azul_storage::testing::TempDir::new("azworkspace-new-wordpress");
    ws.home = home.path().to_path_buf();
    let folder = "/home/anna/wordpress".to_string();
    press(&mut ws, deploy(DeployAct::NewPage(folder.clone())));
    assert_eq!(ws.sheet, Sheet::NewSite(NewSheet::Form), "{:?}", ws.notice);
    let form = &ws.newsite_ui;
    assert_eq!((form.folder.as_ref(), form.title.as_str(), form.language.as_str()), (Some(&folder), "Kestrel", "de_DE_formal"));
    ws.newsite_ui.set(NewField::Address, "kestrel.example.org");
    ws.newsite_ui.set(NewField::Email, "ada@example.org");
    ws.newsite_ui.data = Some(Pick::New);
    ws.newsite_ui.set(NewField::DbAddress, "mysql://wp@db.example.org/wp");
    ws.newsite_ui.set(NewField::DbPassword, "Kestrel-Lagoon-7");
    press(&mut ws, Act::NewSite(NewAct::Make));
    assert_eq!(ws.sheet, Sheet::NewSite(NewSheet::Made), "{:?}", ws.notice);
    assert!(machines.calls().iter().any(|call| call.starts_with("make kestrel.example.org") && call.ends_with(&folder)), "{:?}", machines.calls());
    press(&mut ws, Act::NewSite(NewAct::Close));
    let made = page(&ws, "Kestrel");
    press(&mut ws, deploy(DeployAct::Folder(folder)));
    assert_eq!(ws.sheet, Sheet::Deploy(DeploySheet::Deploy { page: made }));
}

/// The look at the folder takes a moment. Whoever opens something else meanwhile keeps it.
#[test]
fn the_form_of_a_folder_does_not_open_over_what_was_opened_meanwhile() {
    let (mut ws, _machines) = world_all_up();
    let effects = reduce_act(&mut ws, deploy(DeployAct::NewPage("/home/anna/blog".to_string())));
    let Some(Effect::Job(look)) = effects.into_iter().find(|effect| matches!(effect, Effect::Job(_))) else { panic!("no look") };
    let answer = crate::ws_jobs::run(*look, &ws.limits.clone());
    press(&mut ws, Act::Open(Section::Servers));
    let _next = crate::ws_jobs::settle(&mut ws, answer);
    assert_eq!((ws.section, &ws.sheet), (Section::Servers, &Sheet::None));
}

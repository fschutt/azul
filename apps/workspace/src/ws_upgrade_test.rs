//! The upgrade of the mail server: what the look finds, the step that says what changes, the one
//! press that starts the work, the way it ends (upgraded, rolled back, rollback failed, connection
//! lost), an upgrade that was begun and not ended, and the German words of the section. The server
//! is the sample server of `ws_upgrade_fakes`; nothing here reaches a real server.

use std::{path::PathBuf, sync::Arc};

use azul::prelude::*;
use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::sample, limits::Limits, upgrade_run::{Finish, Stage}};

use super::*;
use crate::{
    ws_actions::reduce,
    ws_e2e::{made_key, press},
    ws_fakes::SampleSsh,
    ws_nav::Section,
    ws_upgrade_fakes::{Trouble, UpgradeServer, NEW, OLD},
    Manager,
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

/// What the page of the server `id` shows under Programs.
fn parts_of(m: &Manager, id: &str) -> Dom {
    let server = m.ws.workspace.server(id).expect("the server");
    Dom::create_div().with_children(DomVec::from_vec(crate::ws_versions::parts(&m.ws, &RefAny::new(()), server)))
}

/// The sample workspace with the key of its mail server, on the Versions tab after a look at the
/// versions; the server goes wrong the way `trouble` says.
fn window(trouble: Trouble) -> (Ws, Arc<UpgradeServer>, String) {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let id = workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default();
    let mut ws = Ws::with(PathBuf::from(NOWHERE), workspace, Limits::default(), Services::sample(), None);
    let server = Arc::new(UpgradeServer::new(trouble));
    ws.services.ssh = Arc::new(SampleSsh::with_upgrade(server.clone()));
    ws.open_section(Section::Servers);
    ws.tab = 1;
    press(&mut ws, Act::LookVersions);
    (ws, server, id)
}

fn open(ws: &mut Ws, id: &str) {
    press(ws, act(UpAct::Open(id.to_string())));
}

/// The jobs a press would start, without running them.
fn jobs_of(ws: &mut Ws, what: UpAct) -> Vec<String> {
    reduce(ws, act(what))
        .into_iter()
        .filter_map(|effect| if let Effect::Job(job) = effect { Some(job.name().to_string()) } else { None })
        .collect()
}

/// The list, the step that says what changes, the tick, the press that starts the work.
fn upgrade_through(ws: &mut Ws, id: &str) {
    open(ws, id);
    press(ws, act(UpAct::Ask(Plan::Upgrade)));
    press(ws, act(UpAct::Tick));
    press(ws, act(UpAct::Go));
}

fn manager(ws: Ws) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws = ws;
    m
}

fn has(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(crate::has_id(dom, id), "{id}");
    }
}

fn has_not(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(!crate::has_id(dom, id), "{id}");
    }
}

// ---- the look ----

#[test]
fn the_look_reads_the_server_and_changes_nothing() {
    let (mut ws, server, id) = window(Trouble::None);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Listed);
    assert_eq!(ws.sheet, Sheet::Upgrade(UpSheet::Run));
    assert_eq!(ws.upgrade.target.as_ref().map(|target| target.stalwart.as_str()), Some("v1.4.0"));
    assert!(can_start(&ws.upgrade));
    assert_eq!(server.count("preflight"), 1);
    for tag in ["hold", "stop", "backup", "start", "rollback", "open"] {
        assert_eq!(server.count(tag), 0, "{tag} is not run by a look");
    }
    assert_eq!(server.version(), "1.2.4");
    assert!(server.port25_open());
    assert!(!server.has_marker());
}

/// What a look at a server that runs `current` found.
fn found(current: &str) -> Preflight {
    azworkspace_core::upgrade_run::parse_preflight(&format!("ARCH=x86_64\nCURRENT={current}\nFIREWALL=ufw\n"), &Limits::default()).expect("a look")
}

#[test]
fn an_upgrade_goes_to_the_approved_version_and_never_back() {
    let (mut ws, _server, _id) = window(Trouble::None);
    // whatever the project published last, and with the tool of the approved version
    let approved = ws.services.approved.release.clone();
    assert_eq!(newest_for(&ws.services.approved.release, &found("v1.2.4-v1.0.14")), Some(approved.clone()));
    assert_eq!(newest_for(&ws.services.approved.release, &found(&dir_of(&approved))), Some(approved), "the list says that it runs already");
    // a server that has a newer one stays there, and one whose version cannot be read is left alone
    assert_eq!(newest_for(&ws.services.approved.release, &found("v9.9.9-v2.0.1")), None);
    assert_eq!(newest_for(&ws.services.approved.release, &found("")), None);
    // a signed list names a newer one
    let newer = Release { stalwart: "v1.9.0".to_string(), cli: "v2.1.0".to_string() };
    ws.services.approved = Arc::new(azworkspace_core::stalwart_approved::Approved { release: newer.clone(), ..(*ws.services.approved).clone() });
    assert_eq!(newest_for(&ws.services.approved.release, &found("v1.4.0-v2.0.1")), Some(newer));
}

#[test]
fn the_list_has_the_lines_of_what_was_found_and_all_of_them_are_fine() {
    let (mut ws, _server, id) = window(Trouble::None);
    open(&mut ws, &id);
    let rows = rows(&ws.upgrade);
    let ids: Vec<&str> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, vec!["answers", "from", "to", "space", "backup", "hold", "marker"]);
    assert!(rows.iter().all(|row| row.level == Level::Ok), "{rows:?}");
}

#[test]
fn not_enough_room_is_a_red_line_and_there_is_no_way_on() {
    let (mut ws, server, id) = window(Trouble::NoSpace);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Listed);
    let space = rows(&ws.upgrade).into_iter().find(|row| row.id == "space").expect("the line of the room");
    assert_eq!(space.level, Level::Fail);
    assert_eq!(space.words.key, "azworkspace-upgrade-space");
    assert!(!can_start(&ws.upgrade));
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    assert_eq!(ws.upgrade.step, Step::Listed, "the step that says what changes is not reached");
    assert_eq!(server.count("hold"), 0);
}

#[test]
fn a_server_that_cannot_be_reached_fails_the_look_and_nothing_was_changed() {
    let (mut ws, server, id) = window(Trouble::Unreachable);
    open(&mut ws, &id);
    assert!(matches!(ws.upgrade.step, Step::Failed(_)), "{:?}", ws.upgrade.step);
    assert!(ws.upgrade.pending.is_empty());
    assert!(server.port25_open());
    assert_eq!(server.version(), "1.2.4");
}

#[test]
fn a_server_without_its_key_is_not_looked_at() {
    let (mut ws, _server, id) = window(Trouble::None);
    ws.workspace.servers[0].key = None;
    assert!(jobs_of(&mut ws, UpAct::Open(id)).is_empty());
    assert_eq!(ws.upgrade.step, Step::Idle);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-upgrade-no-key"));
}

// ---- the press that starts the work ----

#[test]
fn nothing_starts_before_the_step_that_says_what_changes() {
    let (mut ws, server, id) = window(Trouble::None);
    open(&mut ws, &id);
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "the go of the list is no go");
    assert_eq!(ws.upgrade.step, Step::Listed);
    assert_eq!(server.count("hold"), 0);
}

#[test]
fn a_release_whose_notes_ask_to_be_read_needs_the_tick() {
    let (mut ws, server, id) = window(Trouble::None);
    open(&mut ws, &id);
    assert!(ws.upgrade.notes_first, "the sample notes ask to be read first");
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    assert_eq!(ws.upgrade.step, Step::Confirm(Plan::Upgrade));
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "no tick, no work");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-upgrade-tick-first"));
    assert_eq!(server.count("hold"), 0);
    press(&mut ws, act(UpAct::Tick));
    assert!(ws.upgrade.ticked);
    press(&mut ws, act(UpAct::Tick));
    assert!(!ws.upgrade.ticked, "the tick can be taken back");
}

#[test]
fn going_back_to_the_list_takes_the_tick_away() {
    let (mut ws, _server, id) = window(Trouble::None);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::BackToList));
    assert_eq!(ws.upgrade.step, Step::Listed);
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    assert!(!ws.upgrade.ticked);
}

#[test]
fn the_press_starts_the_work_once() {
    let (mut ws, server, id) = window(Trouble::None);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    press(&mut ws, act(UpAct::Tick));
    assert_eq!(jobs_of(&mut ws, UpAct::Go), vec!["upgrade"]);
    assert_eq!(ws.upgrade.step, Step::Running(Plan::Upgrade));
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "a second press finds the work running");
    assert!(jobs_of(&mut ws, UpAct::Open(id)).is_empty(), "so does a second look");
    assert_eq!(server.count("hold"), 0, "the job was not run in this test");
}

// ---- the way it ends ----

#[test]
fn the_upgrade_runs_every_step_once_and_the_new_version_runs() {
    let (mut ws, server, id) = window(Trouble::None);
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended(Plan::Upgrade));
    assert!(matches!(&ws.upgrade.finish, Some(Finish::Upgraded { to, .. }) if to == NEW), "{:?}", ws.upgrade.finish);
    assert_eq!(server.version(), "1.4.0");
    assert!(server.running());
    assert!(server.port25_open());
    assert!(!server.has_marker());
    for tag in ["hold", "stop", "backup", "start", "open"] {
        assert_eq!(server.count(tag), 1, "{tag} runs once");
    }
    assert_eq!(server.count("rollback"), 0);
    let done: Vec<&str> = ws.upgrade.steps.iter().map(|(step, _)| step.name()).collect();
    assert_eq!(done, vec!["preflight", "mail-before", "hold", "stop", "backup", "replace", "start", "health", "mail-after", "open"]);
    assert!(ws.upgrade.steps.iter().all(|(_, mark)| *mark == Mark::Done));
    assert!(ws.upgrade.pending.is_empty());
    assert_eq!(ws.running, 0);
}

#[test]
fn an_update_that_loses_mail_goes_back_and_says_what_failed() {
    let (mut ws, server, id) = window(Trouble::NewLosesMail);
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended(Plan::Upgrade));
    let Some(Finish::RolledBack { why, backup, mail, .. }) = &ws.upgrade.finish else { panic!("{:?}", ws.upgrade.finish) };
    assert!(!why.key.is_empty() && !backup.is_empty());
    assert!(mail.before.as_ref().is_some_and(Checked::works));
    assert_eq!(server.version(), "1.2.4");
    assert!(server.running() && server.port25_open() && !server.has_marker());
}

#[test]
fn test_mail_is_a_button_of_its_own_and_changes_no_version() {
    let (mut ws, server, id) = window(Trouble::None);
    press(&mut ws, act(UpAct::Test(id.clone())));
    assert!(matches!(ws.upgrade.check_of(&id), Some(Tested::Done { result: Ok(checked), .. }) if checked.works()), "{:?}", ws.upgrade.check_of(&id));
    assert_eq!(server.version(), "1.2.4");
    assert_eq!(server.count("hold"), 0);
    // it goes on no second time while it runs
    ws.upgrade.put_check(&id, Tested::Running);
    assert!(jobs_of(&mut ws, UpAct::Test(id)).is_empty());
}

#[test]
fn after_the_upgrade_the_card_reads_the_version_that_runs_now() {
    let (mut ws, _server, id) = window(Trouble::None);
    upgrade_through(&mut ws, &id);
    let card = card_of(&ws, &id).expect("the card");
    assert_eq!(card.state, azworkspace_core::upgrade::UpgradeState::Current, "{:?}", card.headline);
    let history = ws.workspace.server(&id).map(|server| server.history.clone()).unwrap_or_default();
    assert_eq!(history.first().map(|done| done.went), Some(azworkspace_core::admin_model::Went::Well), "the end is in the history of the server");
}

#[test]
fn a_new_version_that_does_not_start_is_rolled_back_and_not_tried_again() {
    let (mut ws, server, id) = window(Trouble::NewDoesNotStart);
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended(Plan::Upgrade));
    assert!(matches!(&ws.upgrade.finish, Some(Finish::RolledBack { back_at, .. }) if back_at.contains("1.2.4")), "{:?}", ws.upgrade.finish);
    assert_eq!(server.version(), "1.2.4");
    assert!(server.running());
    assert!(server.port25_open());
    assert!(!server.has_marker());
    assert_eq!(server.kept().len(), 1, "the data of the failed try is kept");
    assert_eq!(server.count("hold"), 1, "the app does not run the upgrade a second time");
    assert_eq!(server.count("rollback"), 1);
    assert!(ws.upgrade.steps.iter().any(|(step, mark)| *step == UpStep::Health && matches!(mark, Mark::Failed(_))));
    assert!(ws.upgrade.steps.iter().any(|(step, mark)| *step == UpStep::Rollback && *mark == Mark::Done));
    assert!(ws.upgrade.pending.is_empty());
}

#[test]
fn a_rollback_that_fails_leaves_the_marker_and_the_port_shut_and_says_so() {
    let (mut ws, server, id) = window(Trouble::RollbackFails);
    upgrade_through(&mut ws, &id);
    assert!(matches!(&ws.upgrade.finish, Some(Finish::RollbackFailed { .. })), "{:?}", ws.upgrade.finish);
    assert!(server.has_marker());
    assert!(!server.port25_open());
    assert_eq!(ws.upgrade.pending, vec![id.clone()]);
    let lines = ws.upgrade.finish.as_ref().map(Finish::lines).unwrap_or_default();
    assert!(lines.iter().any(|words| words.key == "azworkspace-upgrade-rollback-failed"));
}

#[test]
fn a_lost_connection_after_the_copy_is_not_retried_and_the_card_says_so() {
    let _words = crate::l10n::in_english();
    let (mut ws, server, id) = window(Trouble::LoseAfterBackup);
    upgrade_through(&mut ws, &id);
    assert!(matches!(ws.upgrade.step, Step::Lost(_)), "{:?}", ws.upgrade.step);
    assert_eq!(server.count("backup"), 1, "the app does not run the copy again");
    assert!(server.has_marker());
    assert_eq!(ws.upgrade.pending, vec![id.clone()]);
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "no press starts anything from here");
    // the sheet shuts; the card says that an upgrade was begun
    press(&mut ws, act(UpAct::Close));
    let m = manager(ws);
    let dom = parts_of(&m, &id);
    has(&dom, &[&format!("workspace-upgrade-card-pending-{id}")]);
    has_not(&dom, &[&format!("workspace-upgrade-card-running-{id}")]);
}

#[test]
fn after_a_lost_connection_a_new_look_finds_the_marker_and_offers_the_two_ways() {
    let (mut ws, _server, id) = window(Trouble::LoseAfterBackup);
    upgrade_through(&mut ws, &id);
    press(&mut ws, act(UpAct::Look));
    assert_eq!(ws.upgrade.step, Step::Listed);
    let marker = ws.upgrade.marker().expect("the marker is on the server");
    assert_eq!(marker.stage, Stage::BackedUp);
    assert_eq!(marker.from, OLD);
    assert_eq!(marker.to, NEW);
    assert!(!can_start(&ws.upgrade), "an upgrade cannot start over one that was not ended");
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    assert_eq!(ws.upgrade.step, Step::Listed);
}

// ---- an upgrade that was begun and not ended ----

#[test]
fn a_marker_on_the_server_offers_continue_and_go_back_and_does_nothing_by_itself() {
    let (mut ws, server, id) = window(Trouble::Unfinished);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Listed);
    assert_eq!(ws.upgrade.pending, vec![id]);
    assert_eq!(server.count("hold") + server.count("stop") + server.count("rollback") + server.count("open"), 0);
    press(&mut ws, act(UpAct::Ask(Plan::Resume)));
    assert_eq!(ws.upgrade.step, Step::Confirm(Plan::Resume));
    press(&mut ws, act(UpAct::BackToList));
    press(&mut ws, act(UpAct::Ask(Plan::Back)));
    assert_eq!(ws.upgrade.step, Step::Confirm(Plan::Back));
    assert_eq!(server.count("rollback"), 0, "the step that says what changes changes nothing");
}

#[test]
fn go_back_puts_the_old_version_back_and_lets_mail_in() {
    let (mut ws, server, id) = window(Trouble::Unfinished);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Back)));
    press(&mut ws, act(UpAct::Go));
    assert_eq!(ws.upgrade.step, Step::Ended(Plan::Back));
    assert!(matches!(&ws.upgrade.finish, Some(Finish::RolledBack { .. })), "{:?}", ws.upgrade.finish);
    assert_eq!(server.version(), "1.2.4");
    assert!(server.running());
    assert!(server.port25_open());
    assert!(!server.has_marker());
    assert!(ws.upgrade.pending.is_empty());
}

#[test]
fn continue_does_the_steps_that_are_left_and_not_the_ones_that_are_done() {
    let (mut ws, server, id) = window(Trouble::Unfinished);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Resume)));
    press(&mut ws, act(UpAct::Go));
    assert_eq!(ws.upgrade.step, Step::Ended(Plan::Resume));
    assert!(matches!(&ws.upgrade.finish, Some(Finish::Upgraded { .. })), "{:?}", ws.upgrade.finish);
    assert_eq!(server.version(), "1.4.0");
    assert!(server.port25_open());
    assert!(!server.has_marker());
    assert_eq!(server.count("hold") + server.count("stop") + server.count("backup"), 0, "what was done is not done again");
}

#[test]
fn the_tick_is_asked_only_of_an_upgrade_not_of_the_way_back() {
    let (mut ws, _server, id) = window(Trouble::Unfinished);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Back)));
    press(&mut ws, act(UpAct::Tick));
    assert!(!ws.upgrade.ticked, "there is nothing to tick on this step");
    assert_eq!(jobs_of(&mut ws, UpAct::Go), vec!["upgrade"], "the way back needs no tick");
}

// ---- the sheet and the card ----

#[test]
fn the_card_offers_the_upgrade_when_a_newer_version_is_out() {
    let _words = crate::l10n::in_english();
    let (ws, _server, id) = window(Trouble::None);
    let m = manager(ws);
    let dom = parts_of(&m, &id);
    has(&dom, &[&format!("workspace-upgrade-card-{id}"), &format!("workspace-upgrade-open-{id}")]);
    has_not(&dom, &[&format!("workspace-upgrade-show-{id}")]);
}

#[test]
fn every_step_of_the_sheet_has_the_buttons_it_needs() {
    let _words = crate::l10n::in_english();
    let (mut ws, _server, id) = window(Trouble::None);
    open(&mut ws, &id);
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-sheet", "workspace-upgrade-row-space", "workspace-upgrade-continue", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go"]);
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-change-0", "workspace-upgrade-change-4", "workspace-upgrade-tick", "workspace-upgrade-go", "workspace-upgrade-cancel", "workspace-upgrade-notes"]);
    has_not(&dom, &["workspace-upgrade-continue"]);
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::Go));
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-finish-0", "workspace-upgrade-step-open", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go"]);
}

#[test]
fn the_sheet_of_an_unfinished_upgrade_has_continue_and_go_back() {
    let _words = crate::l10n::in_english();
    let (mut ws, _server, id) = window(Trouble::Unfinished);
    open(&mut ws, &id);
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-unfinished", "workspace-upgrade-resume", "workspace-upgrade-back", "workspace-upgrade-backup", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-continue", "workspace-upgrade-go"]);
}

#[test]
fn closing_the_sheet_while_the_work_runs_keeps_the_work_and_the_card_shows_it() {
    let _words = crate::l10n::in_english();
    let (mut ws, _server, id) = window(Trouble::None);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    press(&mut ws, act(UpAct::Tick));
    let _jobs = jobs_of(&mut ws, UpAct::Go);
    press(&mut ws, act(UpAct::Close));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.upgrade.step, Step::Running(Plan::Upgrade));
    let m = manager(ws);
    let dom = parts_of(&m, &id);
    has(&dom, &[&format!("workspace-upgrade-show-{id}")]);
    has_not(&dom, &[&format!("workspace-upgrade-open-{id}")]);
}

#[test]
fn a_late_answer_for_another_server_or_step_changes_nothing() {
    let (mut ws, _server, id) = window(Trouble::None);
    open(&mut ws, &id);
    let before = ws.upgrade.clone();
    let _next = apply(&mut ws, Answer::Step { server: id.clone(), step: UpStep::Hold, mark: Mark::Done });
    assert_eq!(ws.upgrade, before, "no work runs, so a step is not kept");
    let _next = apply(&mut ws, Answer::Ended { server: id, plan: Plan::Upgrade, steps: Vec::new(), result: Err(Words::new("x")) });
    assert_eq!(ws.upgrade, before);
    let _next = apply(&mut ws, Answer::Looked { server: "other".to_string(), result: Err(Words::new("x")) });
    assert_eq!(ws.upgrade, before);
}

// ---- the German words ----

/// The lines of the section of `file` that starts with the heading `heading`.
fn section_of<'a>(file: &'a str, heading: &str) -> Vec<&'a str> {
    let mut lines = file.lines().skip_while(|line| *line != heading);
    lines.next();
    lines.take_while(|line| !line.starts_with("## ")).filter(|line| !line.trim().is_empty()).collect()
}

/// The words that address a person with "du": whole words, as written. A word that is only a possessive of a
/// third person ("ihre Formeln") is not in the list.
const INFORMAL: [&str; 26] = [
    "du", "Du", "dich", "Dich", "dir", "Dir", "dein", "Dein", "deine", "Deine", "deinen", "Deinen", "deinem", "Deinem",
    "deiner", "Deiner", "deines", "Deines", "euch", "Euch", "euer", "Euer", "eure", "Eure", "euren", "Euren",
];

fn informal_words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| INFORMAL.contains(word)).collect()
}

#[test]
fn the_german_section_of_the_upgrade_is_without_du() {
    let section = section_of(crate::l10n::DE, "## Das Upgrade des Mailservers (die Karte und das Blatt auf dem Tab Versionen)");
    assert!(section.len() > 50, "the section is there: {} lines", section.len());
    let informal: Vec<&str> = section.iter().flat_map(|line| informal_words(line)).collect();
    assert!(informal.is_empty(), "informal words in the section: {informal:?}");
}

#[test]
fn the_german_words_of_the_steps_and_the_end_of_the_upgrade_are_without_du_too() {
    let de = crate::l10n::DE;
    let words: Vec<&str> = de.lines().filter(|line| line.starts_with("azworkspace-upgrade-")).collect();
    assert!(words.len() > 100);
    let informal: Vec<&str> = words.iter().flat_map(|line| informal_words(line)).collect();
    assert!(informal.is_empty(), "informal words in the words of the upgrade: {informal:?}");
}

#[test]
fn every_key_of_the_section_is_in_both_languages() {
    fn keys(file: &str, heading: &str) -> Vec<String> {
        section_of(file, heading).iter().filter_map(|line| line.split_once(" = ").map(|(key, _)| key.to_string())).collect()
    }
    let mut en = keys(crate::l10n::EN, "## The upgrade of the mail server (the card and the sheet on the Versions tab)");
    let mut de = keys(crate::l10n::DE, "## Das Upgrade des Mailservers (die Karte und das Blatt auf dem Tab Versionen)");
    en.sort();
    de.sort();
    assert_eq!(en, de);
}

#[test]
fn the_english_words_of_the_upgrade_say_what_they_must() {
    let _words = crate::l10n::in_english();
    let say_ = |key: &str| crate::ws_look::say(&Words::new(key));
    assert_eq!(say_("azworkspace-upgrade-go"), "Upgrade now");
    assert!(say_("azworkspace-upgrade-change-once").contains("does not try again by itself"));
    assert!(say_("azworkspace-upgrade-change-pause").contains("try again by themselves"));
}

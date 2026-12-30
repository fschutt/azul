//! The upgrade of the mail server: what the look finds, the step that says what changes, the one
//! press that starts the work, the way it ends (upgraded, went back, no longer watched), an upgrade
//! that nobody watches, and the German words of the section. The mail server is a `SampleMail`;
//! nothing here reaches a real server.

use std::{path::PathBuf, sync::Arc};

use azul::prelude::*;
use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::sample,
    limits::Limits,
    mail_setup_fake::{Newer, OLD},
    server_orders::program::{Data, Order, Trouble},
    stalwart_approved::Approved,
    upgrade::UpgradeState,
};

use super::*;
use crate::{
    ws_actions::reduce,
    ws_e2e::{made_key, press},
    ws_fakes::SampleDoor,
    ws_nav::Section,
    Manager,
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";
const NEW: Version = Version { major: 1, minor: 4, patch: 0 };

/// What the page of the server `id` shows under Programs.
fn parts_of(m: &Manager, id: &str) -> Dom {
    let server = m.ws.workspace.server(id).expect("the server");
    Dom::create_div().with_children(DomVec::from_vec(crate::ws_versions::parts(&m.ws, &RefAny::new(()), server)))
}

/// The sample workspace with the key of its mail server, on the Versions tab after a look at the
/// versions. The new version is on the server already, and an upgrade to it turns out as `newer` says.
fn window(newer: Newer) -> (Ws, Arc<SampleDoor>, String) {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let id = workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default();
    let mut ws = Ws::with(PathBuf::from(NOWHERE), workspace, Limits::default(), Services::sample(), None);
    let door = Arc::new(SampleDoor::default());
    door.mail_server().turns_out(newer);
    door.mail_server().change(|stand| stand.brought = Seen::Known([OLD, NEW].into()));
    ws.services.door = door.clone();
    ws.open_section(Section::Servers);
    ws.tab = 1;
    press(&mut ws, Act::LookVersions);
    (ws, door, id)
}

fn no_answer() -> Words {
    Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")
}

/// The orders that change something, by their words.
fn changes(door: &SampleDoor) -> Vec<&'static str> {
    door.mail_server().orders().iter().filter(|order| !matches!(order, Order::Look { .. } | Order::LookAtMachine)).map(Order::word).collect()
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
    press(ws, act(UpAct::Ask));
    press(ws, act(UpAct::Tick));
    press(ws, act(UpAct::Go));
}

fn marks(ws: &Ws) -> Vec<(&'static str, Mark)> {
    ws.upgrade.steps.iter().map(|(step, mark)| (step.name(), mark.clone())).collect()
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
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Listed);
    assert_eq!(ws.sheet, Sheet::Upgrade(UpSheet::Run));
    assert_eq!(ws.upgrade.target, Some(NEW));
    assert!(can_start(&ws.upgrade));
    assert!(changes(&door).is_empty(), "{:?}", changes(&door));
    assert_eq!(door.mail_server().program(), Program::Is(OLD));
}

/// What a look at a server with this program found.
fn found(program: Program) -> Stand {
    let door = SampleDoor::default();
    door.mail_server().change(|stand| stand.program = program);
    let mut found = None;
    door.mail_server().change(|stand| found = Some(stand.clone()));
    found.expect("a look")
}

#[test]
fn an_upgrade_goes_to_the_approved_version_and_never_back() {
    let (mut ws, _door, _id) = window(Newer::Good);
    // whatever the project published last
    assert_eq!(target_of(&ws, &found(Program::Is(OLD))), Some(NEW));
    assert_eq!(target_of(&ws, &found(Program::Is(NEW))), Some(NEW), "the list says that it runs already");
    // a server that has a newer one stays there, and one whose version cannot be read is left alone
    assert_eq!(target_of(&ws, &found(Program::Is(Version { major: 9, minor: 9, patch: 9 }))), None);
    for program in [Program::None, Program::Other, Program::NotKnown] {
        assert_eq!(target_of(&ws, &found(program)), None, "{program:?}");
    }
    // a signed list names a newer one
    let mut approved: Approved = (*ws.services.approved).clone();
    approved.release.stalwart = "v1.9.0".to_string();
    ws.services.approved = Arc::new(approved);
    assert_eq!(target_of(&ws, &found(Program::Is(NEW))), Some(Version { major: 1, minor: 9, patch: 0 }));
}

#[test]
fn the_list_has_the_lines_of_what_was_found_and_all_of_them_are_fine() {
    let (mut ws, _door, id) = window(Newer::Good);
    open(&mut ws, &id);
    let rows = rows(&ws.upgrade);
    let ids: Vec<&str> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, vec!["answers", "from", "to", "backup"]);
    assert!(rows.iter().all(|row| row.level == Level::Ok), "{rows:?}");
}

/// The look at a server that `change` was done to finds the red line `id`, and there is no way on.
fn is_red(change: impl FnOnce(&mut Stand), red: &str, key: &str) {
    let (mut ws, door, id) = window(Newer::Good);
    door.mail_server().change(change);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Listed, "{key}");
    let row = rows(&ws.upgrade).into_iter().find(|row| row.level == Level::Fail).expect("a red line");
    assert_eq!((row.id, row.words.key.as_str()), (red, key));
    assert!(!can_start(&ws.upgrade), "{key}");
    press(&mut ws, act(UpAct::Ask));
    assert_eq!(ws.upgrade.step, Step::Listed, "{key}: the step that says what changes is not reached");
    assert!(changes(&door).is_empty(), "{key}");
}

#[test]
fn a_server_that_cannot_be_upgraded_has_a_red_line_and_there_is_no_way_on() {
    is_red(|stand| stand.runs = Seen::Known(Runs::No), "runs", "azworkspace-upgrade-unhealthy");
    is_red(|stand| stand.runs = Seen::NotKnown, "runs", "azworkspace-upgrade-unhealthy");
    is_red(|stand| stand.answers = Answers::No, "runs", "azworkspace-upgrade-unhealthy");
    is_red(|stand| stand.program = Program::Other, "from", "azworkspace-upgrade-no-install");
    is_red(|stand| stand.program = Program::Is(NEW), "to", "azworkspace-upgrade-same");
    is_red(|stand| stand.upgrade = Upgrade::NotKnown, "last", "azworkspace-upgrade-marker-unreadable");
}

#[test]
fn a_server_that_cannot_be_reached_fails_the_look_and_nothing_was_changed() {
    let (mut ws, door, id) = window(Newer::Good);
    door.mail_server().refuse(Some(no_answer()));
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Failed(no_answer()));
    assert!(ws.upgrade.pending.is_empty());
    assert!(changes(&door).is_empty());
}

#[test]
fn a_server_without_its_key_is_not_looked_at() {
    let (mut ws, _door, id) = window(Newer::Good);
    ws.workspace.servers[0].key = None;
    assert!(jobs_of(&mut ws, UpAct::Open(id)).is_empty());
    assert_eq!(ws.upgrade.step, Step::Idle);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-upgrade-no-key"));
}

// ---- the press that starts the work ----

#[test]
fn nothing_starts_before_the_step_that_says_what_changes() {
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "the go of the list is no go");
    assert_eq!(ws.upgrade.step, Step::Listed);
    assert!(changes(&door).is_empty());
}

#[test]
fn a_release_whose_notes_ask_to_be_read_needs_the_tick() {
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    assert!(ws.upgrade.notes_first, "the sample notes ask to be read first");
    press(&mut ws, act(UpAct::Tick));
    assert!(!ws.upgrade.ticked, "the list has no tick");
    press(&mut ws, act(UpAct::Ask));
    assert_eq!(ws.upgrade.step, Step::Confirm);
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "no tick, no work");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-upgrade-tick-first"));
    assert!(changes(&door).is_empty());
    press(&mut ws, act(UpAct::Tick));
    assert!(ws.upgrade.ticked);
    press(&mut ws, act(UpAct::Tick));
    assert!(!ws.upgrade.ticked, "the tick can be taken back");
}

#[test]
fn going_back_to_the_list_takes_the_tick_away() {
    let (mut ws, _door, id) = window(Newer::Good);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask));
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::BackToList));
    assert_eq!(ws.upgrade.step, Step::Listed);
    press(&mut ws, act(UpAct::Ask));
    assert!(!ws.upgrade.ticked);
}

#[test]
fn the_press_starts_the_work_once() {
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask));
    press(&mut ws, act(UpAct::Tick));
    assert_eq!(jobs_of(&mut ws, UpAct::Go), vec!["upgrade"]);
    assert_eq!(ws.upgrade.step, Step::Running);
    assert!(jobs_of(&mut ws, UpAct::Go).is_empty(), "a second press finds the work running");
    assert!(jobs_of(&mut ws, UpAct::Open(id)).is_empty(), "so does a second look");
    assert!(changes(&door).is_empty(), "the job was not run in this test");
}

// ---- the way it ends ----

#[test]
fn the_upgrade_is_one_order_and_the_new_version_runs() {
    let (mut ws, door, id) = window(Newer::Good);
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended);
    assert!(matches!(&ws.upgrade.finish, Some(Finish::Upgraded { to: NEW, .. })), "{:?}", ws.upgrade.finish);
    assert_eq!(door.mail_server().program(), Program::Is(NEW));
    assert_eq!(changes(&door), ["mail-upgrade"]);
    assert_eq!(marks(&ws), ["fetch", "copies", "tests", "opens"].map(|step| (step, Mark::Done)));
    assert!(ws.upgrade.pending.is_empty());
    assert_eq!(ws.running, 0);
}

#[test]
fn after_the_upgrade_the_card_reads_the_version_that_runs_now() {
    let (mut ws, _door, id) = window(Newer::Good);
    upgrade_through(&mut ws, &id);
    let card = card_of(&ws, &id).expect("the card");
    assert_eq!(card.state, UpgradeState::Current, "{:?}", card.headline);
    let history = ws.workspace.server(&id).map(|server| server.history.clone()).unwrap_or_default();
    assert_eq!(history.first().map(|done| done.went), Some(Went::Well), "the end is in the history of the server");
}

#[test]
fn after_a_new_version_that_does_not_answer_the_old_one_runs_and_the_app_does_not_try_again() {
    let (mut ws, door, id) = window(Newer::Worse([Trouble::DoesNotAnswer].into()));
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended);
    let Some(Finish::WentBack { from, why, data, .. }) = &ws.upgrade.finish else { panic!("{:?}", ws.upgrade.finish) };
    assert_eq!((from, why), (&OLD, &[Trouble::DoesNotAnswer].into()));
    assert!(matches!(data, Data::FromTheCopy { .. }), "the data of the failed try are kept");
    assert_eq!(door.mail_server().program(), Program::Is(OLD));
    assert_eq!(changes(&door), ["mail-upgrade"], "the app does not run the upgrade a second time");
    let marks = marks(&ws);
    assert!(matches!(marks.iter().find(|(step, _)| *step == "tests"), Some((_, Mark::Failed(_)))), "{marks:?}");
    assert!(marks.contains(&("goes-back", Mark::Done)), "{marks:?}");
    assert!(ws.upgrade.pending.is_empty());
    let history = ws.workspace.server(&id).map(|server| server.history.clone()).unwrap_or_default();
    assert_eq!(history.first().map(|done| done.went), Some(Went::Wrong));
    // the next look says it, and the person may try again
    press(&mut ws, act(UpAct::Look));
    let rows = rows(&ws.upgrade);
    let last: Vec<(&str, Level)> = rows.iter().filter(|row| row.id.starts_with("last")).map(|row| (row.id, row.level)).collect();
    assert_eq!(last, [("last", Level::Warn), ("last-why", Level::Warn)]);
    assert!(can_start(&ws.upgrade));
}

#[test]
fn an_upgrade_that_the_server_refuses_did_not_begin() {
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask));
    press(&mut ws, act(UpAct::Tick));
    door.mail_server().refuse(Some(no_answer()));
    press(&mut ws, act(UpAct::Go));
    assert_eq!(ws.upgrade.step, Step::Failed(no_answer()));
    assert!(ws.upgrade.pending.is_empty(), "nothing is under way");
    assert_eq!(door.mail_server().program(), Program::Is(OLD));
}

// ---- an upgrade that nobody watches ----

#[test]
fn a_server_that_gives_no_answer_goes_on_by_itself_and_the_card_says_so() {
    let _words = crate::l10n::in_english();
    let (mut ws, door, id) = window(Newer::Unwatched(no_answer()));
    upgrade_through(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Lost(no_answer()));
    assert_eq!(changes(&door), ["mail-upgrade"]);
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
fn a_new_look_finds_the_upgrade_and_watches_it_to_its_end() {
    let (mut ws, door, id) = window(Newer::Unwatched(no_answer()));
    upgrade_through(&mut ws, &id);
    press(&mut ws, act(UpAct::Close));
    door.mail_server().refuse(None);
    open(&mut ws, &id);
    assert_eq!(ws.upgrade.step, Step::Ended);
    assert!(matches!(&ws.upgrade.finish, Some(Finish::Upgraded { to: NEW, .. })), "{:?}", ws.upgrade.finish);
    assert!(ws.upgrade.pending.is_empty());
    assert_eq!(changes(&door), ["mail-upgrade"], "watching starts nothing");
}

/// Nothing is deleted before the yes, and the sheet shows the server as it is afterwards.
#[test]
fn the_data_of_an_earlier_upgrade_go_after_a_yes() {
    let _words = crate::l10n::in_english();
    let (mut ws, door, id) = window(Newer::Good);
    open(&mut ws, &id);
    assert!(rows(&ws.upgrade).iter().all(|row| row.id != "old-data"));
    press(&mut ws, act(UpAct::AskDelete));
    assert_eq!(ws.upgrade.step, Step::Listed, "there is nothing to delete");

    upgrade_through(&mut ws, &id);
    open(&mut ws, &id);
    let drawn = |ws: &Ws| crate::ws_upgrade_sheets::sheet(ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&drawn(&ws), &["workspace-upgrade-row-old-data", "workspace-upgrade-delete-old"]);
    press(&mut ws, act(UpAct::Delete));
    press(&mut ws, act(UpAct::AskDelete));
    has(&drawn(&ws), &["workspace-upgrade-delete-old-yes", "workspace-upgrade-cancel"]);
    assert_eq!(changes(&door), ["mail-upgrade"], "nobody said yes yet");
    press(&mut ws, act(UpAct::Delete));
    assert_eq!(changes(&door), ["mail-upgrade", "mail-delete-old-data"]);
    assert_eq!(ws.upgrade.step, Step::Listed);
    has_not(&drawn(&ws), &["workspace-upgrade-row-old-data"]);
    assert_eq!(ws.workspace.server(&id).unwrap().history[0].words.key, "azworkspace-upgrade-old-data-gone");
}

#[test]
fn a_look_that_still_gets_no_answer_keeps_the_card_as_it_is() {
    let (mut ws, _door, id) = window(Newer::Unwatched(no_answer()));
    upgrade_through(&mut ws, &id);
    press(&mut ws, act(UpAct::Look));
    assert_eq!(ws.upgrade.step, Step::Failed(no_answer()));
    assert_eq!(ws.upgrade.pending, vec![id]);
}

// ---- the sheet and the card ----

#[test]
fn the_card_offers_the_upgrade_when_a_newer_version_is_out() {
    let _words = crate::l10n::in_english();
    let (ws, _door, id) = window(Newer::Good);
    let m = manager(ws);
    let dom = parts_of(&m, &id);
    has(&dom, &[&format!("workspace-upgrade-card-{id}"), &format!("workspace-upgrade-open-{id}")]);
    has_not(&dom, &[&format!("workspace-upgrade-show-{id}")]);
}

#[test]
fn every_step_of_the_sheet_has_the_buttons_it_needs() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Good);
    open(&mut ws, &id);
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-sheet", "workspace-upgrade-row-backup", "workspace-upgrade-continue", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go"]);
    press(&mut ws, act(UpAct::Ask));
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-change-0", "workspace-upgrade-change-4", "workspace-upgrade-tick", "workspace-upgrade-go", "workspace-upgrade-cancel", "workspace-upgrade-notes"]);
    has_not(&dom, &["workspace-upgrade-continue"]);
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::Go));
    let dom = crate::ws_upgrade_sheets::sheet(&ws, &RefAny::new(()), &UpSheet::Run).1;
    has(&dom, &["workspace-upgrade-finish-0", "workspace-upgrade-step-opens", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go"]);
}

#[test]
fn closing_the_sheet_while_the_work_runs_keeps_the_work_and_the_card_shows_it() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Good);
    open(&mut ws, &id);
    press(&mut ws, act(UpAct::Ask));
    press(&mut ws, act(UpAct::Tick));
    let _jobs = jobs_of(&mut ws, UpAct::Go);
    press(&mut ws, act(UpAct::Close));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.upgrade.step, Step::Running);
    let m = manager(ws);
    let dom = parts_of(&m, &id);
    has(&dom, &[&format!("workspace-upgrade-show-{id}")]);
    has_not(&dom, &[&format!("workspace-upgrade-open-{id}")]);
}

#[test]
fn a_late_answer_for_another_server_or_step_changes_nothing() {
    let (mut ws, _door, id) = window(Newer::Good);
    open(&mut ws, &id);
    let before = ws.upgrade.clone();
    let _next = apply(&mut ws, Answer::Step { server: id.clone(), step: UpStep::Copies, mark: Mark::Done });
    assert_eq!(ws.upgrade, before, "no work runs, so a step is not kept");
    let _next = apply(&mut ws, Answer::Ended { server: id, steps: Vec::new(), result: Err(Not::Begun(Words::new("x"))) });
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
    assert!(section.len() > 30, "the section is there: {} lines", section.len());
    let informal: Vec<&str> = section.iter().flat_map(|line| informal_words(line)).collect();
    assert!(informal.is_empty(), "informal words in the section: {informal:?}");
}

#[test]
fn the_german_words_of_the_steps_and_the_end_of_the_upgrade_are_without_du_too() {
    let de = crate::l10n::DE;
    let words: Vec<&str> = de.lines().filter(|line| line.starts_with("azworkspace-upgrade-")).collect();
    assert!(words.len() > 60);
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
    assert!(say_("azworkspace-upgrade-change-pause").contains("The sending servers try again by themselves"));
}

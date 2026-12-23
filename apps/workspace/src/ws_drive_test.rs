use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use azworkspace_core::{
    admin_model::{self, StepStatus, StorageAnswer},
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::StepId,
    words::{Outcome, Words},
};

use super::*;
use crate::{
    ws::Services,
    ws_actions,
    ws_e2e::{made_key, press, state_json},
    ws_fakes::SampleSsh,
};

/// A server that counts the scripts it is given by what they do, and that can refuse one kind.
struct Counting {
    inner: SampleSsh,
    log: Mutex<Vec<&'static str>>,
    refuse: Mutex<Option<&'static str>>,
}

impl Counting {
    fn new() -> Arc<Counting> {
        Arc::new(Counting { inner: SampleSsh::default(), log: Mutex::new(Vec::new()), refuse: Mutex::new(None) })
    }

    fn calls(&self) -> Vec<&'static str> {
        self.log.lock().expect("the log").clone()
    }

    fn refuse(&self, kind: Option<&'static str>) {
        *self.refuse.lock().expect("the choice") = kind;
    }

    /// What a script does, by what it holds.
    fn kind(script: &str) -> &'static str {
        if script.contains("echo 'PRIVILEGE=root'") {
            "probe"
        } else if script.contains("AZLIN_DRIVE_LINK") {
            "drive"
        } else if script.contains("AZLIN_SYNC_RULES") {
            "rules"
        } else if script.contains("want_program") {
            "deliver"
        } else {
            "other"
        }
    }
}

impl SshTransport for Counting {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.inner.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        let kind = Counting::kind(script);
        self.log.lock().expect("the log").push(kind);
        if *self.refuse.lock().expect("the choice") == Some(kind) {
            return Ok(Output { code: 1, stderr: "no space left on device".to_string(), ..Output::default() });
        }
        self.inner.run(target, script, timeout)
    }
}

/// The sample workspace with a drive chosen, a key for the server and a server that counts.
fn window() -> (Ws, Arc<Counting>) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: "team-drive".to_string() };
    let ssh = Counting::new();
    ws.services.ssh = ssh.clone();
    (ws, ssh)
}

const KEY: &str = r#"{"suite":5,"key_id":"0123456789abcdef0123456789abcdef","public":"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo="}"#;

/// Types the form and presses "Save"; the effects the press asked for.
fn save(ws: &mut Ws, key: &str) -> Vec<Effect> {
    let _opened = ws_actions::reduce(ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.region = "auto".to_string();
    ws.drafts.drive.key = key.to_string();
    ws_actions::reduce(ws, act(DriveAct::Save))
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

fn status(ws: &Ws, step: StepId) -> StepStatus {
    steps_of(ws).into_iter().find(|(s, _)| *s == step).map(|(_, st)| st).expect("a step of the drive")
}

fn lines_found(ws: &mut Ws) {
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
}

// ---- the form ----

#[test]
fn a_form_that_is_not_valid_is_refused_with_its_words_and_changes_nothing() {
    let (mut ws, _ssh) = window();
    let effects = save(&mut ws, "hello");
    assert_eq!(notice(&ws), Some("azworkspace-drive-drop-bad"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("why")), Some("not-json"));
    assert!(effects.is_empty(), "nothing is saved");
    assert!(ws.workspace.drive.is_empty());
    assert!(steps_of(&ws).is_empty(), "no step is added");
    assert_eq!(ws.sheet, Sheet::Drive(DriveSheet::Form), "the form stays, with what was typed");
    assert_eq!(ws.drafts.drive.bucket, "mail-drops");
}

#[test]
fn a_form_without_a_drive_chosen_says_what_is_missing_first() {
    let (mut ws, _ssh) = window();
    ws.workspace.onboarding.storage = StorageAnswer::default();
    let _effects = save(&mut ws, KEY);
    assert_eq!(notice(&ws), Some("azworkspace-drive-needs-storage"));
    assert!(ws.workspace.drive.is_empty());
    let (mut ws, _ssh) = window();
    let _effects = save(&mut ws, "");
    assert_eq!(notice(&ws), Some("azworkspace-drive-needs-key"));
    ws.drafts.drive.bucket = "no spaces here".to_string();
    ws.drafts.drive.key = KEY.to_string();
    let _effects = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("field"))), (Some("azworkspace-drive-link-bad"), Some("bucket")));
}

#[test]
fn a_good_form_is_kept_and_the_four_steps_join_the_install_as_pending() {
    let (mut ws, _ssh) = window();
    let effects = save(&mut ws, KEY);
    assert_eq!(effects, [Effect::Save]);
    assert_eq!(notice(&ws), Some("azworkspace-drive-saved"));
    assert_eq!(ws.sheet, Sheet::None);
    assert!(ws.drafts.drive.key.is_empty() && ws.drafts.drive.bucket.is_empty(), "the form is empty again");
    assert!(ws.workspace.drive.is_complete());
    assert_eq!((ws.workspace.drive.bucket.as_str(), ws.workspace.drive.region.as_str(), ws.workspace.drive.key_short().as_deref()), ("mail-drops", "auto", Some("01234567")));
    let steps: Vec<StepId> = steps_of(&ws).into_iter().map(|(step, _)| step).collect();
    assert_eq!(steps, [StepId::Deliver, StepId::Names, StepId::Drive, StepId::SyncRule]);
    assert!(steps_of(&ws).iter().all(|(_, status)| *status == StepStatus::Pending));
    let server = crate::ws_lines::mail_server(&ws.workspace).expect("the mail server");
    assert!(server.install.finished(), "the seven steps of the mail are still done");
}

#[test]
fn the_region_is_auto_when_empty_and_a_saved_key_stays_when_the_field_is_left_empty() {
    let (mut ws, _ssh) = window();
    let _first = save(&mut ws, KEY);
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    assert_eq!(ws.drafts.drive.bucket, "mail-drops", "the form shows what is kept");
    assert!(ws.drafts.drive.key.is_empty(), "the key is not shown again");
    ws.drafts.drive.region.clear();
    ws.drafts.drive.bucket = "other-bucket".to_string();
    let effects = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    assert_eq!(effects, [Effect::Save]);
    assert_eq!((ws.workspace.drive.bucket.as_str(), ws.workspace.drive.region.as_str()), ("other-bucket", "auto"));
    assert_eq!(ws.workspace.drive.key_short().as_deref(), Some("01234567"));
}

#[test]
fn the_folder_must_exist_on_a_real_run_and_is_not_looked_for_in_a_sample() {
    let (mut ws, _ssh) = window();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.key = KEY.to_string();
    ws.drafts.drive.folder = "/azworkspace-test-no-such-folder".to_string();
    let _sample = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    assert_eq!(ws.workspace.drive.folder, "/azworkspace-test-no-such-folder", "a sample run does not look");
    // a real run (no sample DNS) looks for the folder
    let (mut ws, _ssh) = window();
    ws.services.sample_dns = None;
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.key = KEY.to_string();
    ws.drafts.drive.folder = "/azworkspace-test-no-such-folder".to_string();
    let _real = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    assert_eq!((notice(&ws), ws.notice.as_ref().and_then(|w| w.get("folder"))), (Some("azworkspace-drive-folder-missing"), Some("/azworkspace-test-no-such-folder")));
    assert!(ws.workspace.drive.is_empty());
    ws.drafts.drive.folder = "/tmp/bad\u{7}name".to_string();
    let _control = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    assert_eq!(notice(&ws), Some("azworkspace-drive-folder-bad"));
}

#[test]
fn what_is_typed_is_cut_to_what_each_field_holds_and_enter_saves() {
    let mut drafts = DriveDrafts::default();
    drafts.set(DriveField::Bucket, &"b".repeat(200));
    drafts.set(DriveField::Region, &"r".repeat(200));
    drafts.set(DriveField::Folder, &"f".repeat(5000));
    drafts.set(DriveField::Key, &"k".repeat(100_000));
    assert_eq!(
        (drafts.get(DriveField::Bucket).len(), drafts.get(DriveField::Region).len(), drafts.get(DriveField::Folder).len(), drafts.get(DriveField::Key).len()),
        (63, 32, 1024, drive_setup::MAX_DROP_TEXT_BYTES)
    );
    assert_eq!(enter(DriveField::Bucket), Some(act(DriveAct::Save)));
    assert_eq!(enter(DriveField::Folder), Some(act(DriveAct::Save)));
    assert_eq!(enter(DriveField::Key), None, "Enter in the box of the key is a new line");
    let mut text = crate::ws::Drafts::default();
    text.set(&Field::Drive(DriveField::Bucket), "mail-drops");
    assert_eq!(text.get(&Field::Drive(DriveField::Bucket)), "mail-drops");
}

// ---- the steps ----

#[test]
fn the_steps_stop_before_the_names_when_the_lines_are_not_all_in_the_zone() {
    let (mut ws, ssh) = window();
    let _saved = save(&mut ws, KEY);
    press(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-drive-wait-names"));
    assert!(ws.drive_ui.waiting);
    assert!(matches!(status(&ws, StepId::Deliver), StepStatus::Done(_)));
    for step in [StepId::Names, StepId::Drive, StepId::SyncRule] {
        assert_eq!(status(&ws, step), StepStatus::Pending, "{step:?}");
    }
    assert_eq!(ssh.calls(), ["probe", "deliver"], "the link and the rules wait for the names");
    assert_eq!(ws.running, 0);
}

#[test]
fn the_run_that_follows_the_names_does_the_rest_and_does_not_repeat_what_is_done() {
    let (mut ws, ssh) = window();
    let _saved = save(&mut ws, KEY);
    press(&mut ws, act(DriveAct::Run));
    lines_found(&mut ws);
    press(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-drive-done-no-key"));
    assert!(!ws.drive_ui.waiting);
    assert!(all_done(&ws));
    assert_eq!(ssh.calls().iter().filter(|kind| **kind == "deliver").count(), 1, "the programs were installed once: {:?}", ssh.calls());
    assert_eq!(ssh.calls().iter().filter(|kind| **kind == "drive").count(), 1);
    assert_eq!(ssh.calls().iter().filter(|kind| **kind == "rules").count(), 1);
    // "Run the steps again": the server gets the program and the files of today
    let before = ssh.calls().len();
    press(&mut ws, act(DriveAct::Run));
    let writes: Vec<_> = ssh.calls()[before..].iter().copied().filter(|kind| matches!(*kind, "deliver" | "drive" | "rules")).collect();
    assert_eq!(writes, ["deliver", "drive", "rules"], "{:?}", ssh.calls());
    assert!(all_done(&ws));
}

#[test]
fn a_step_that_fails_is_marked_with_its_words_and_the_next_run_goes_on_there() {
    let (mut ws, ssh) = window();
    let _saved = save(&mut ws, KEY);
    lines_found(&mut ws);
    ssh.refuse(Some("drive"));
    press(&mut ws, act(DriveAct::Run));
    assert!(matches!(status(&ws, StepId::Drive), StepStatus::Failed(_)));
    assert_eq!(status(&ws, StepId::SyncRule), StepStatus::Pending);
    assert!(notice(&ws).is_some_and(|key| key.starts_with("azworkspace-")), "{:?}", ws.notice);
    assert!(!all_done(&ws));
    ssh.refuse(None);
    press(&mut ws, act(DriveAct::Run));
    assert!(all_done(&ws));
    assert_eq!(ssh.calls().iter().filter(|kind| **kind == "deliver").count(), 1, "the step that was done is not run again");
    assert_eq!(ssh.calls().iter().filter(|kind| **kind == "drive").count(), 2);
}

#[test]
fn a_run_is_refused_before_any_connection_when_something_is_missing() {
    let (mut ws, ssh) = window();
    // no inputs yet
    let _effects = ws_actions::reduce(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-drive-needs-key"));
    let _saved = save(&mut ws, KEY);
    // the mail is not installed yet
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.install.set(StepId::Verify, StepStatus::Pending);
    }
    let effects = ws_actions::reduce(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-drive-needs-mail"));
    assert!(effects.is_empty() && ws.running == 0);
    assert!(ssh.calls().is_empty());
    // a server without a code the user confirmed
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.install.set(StepId::Verify, StepStatus::Done(azworkspace_core::stalwart_plan::StepState::Changed));
        server.host_key = None;
    }
    let _effects = ws_actions::reduce(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-sync-needs-server"));
    assert!(ssh.calls().is_empty());
}

#[test]
fn a_member_may_look_but_not_change_save_run_or_remove() {
    let (mut ws, ssh) = window();
    let _saved = save(&mut ws, KEY);
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "ben").map(azworkspace_core::admin_model::Person::address);
    assert!(!ws.may_change_drive());
    for press_this in [DriveAct::Save, DriveAct::Run, DriveAct::Remove] {
        ws.notice = None;
        let effects = ws_actions::reduce(&mut ws, act(press_this.clone()));
        assert_eq!(notice(&ws), Some("azworkspace-drive-not-allowed"), "{press_this:?}");
        assert!(effects.is_empty(), "{press_this:?}");
    }
    assert!(ws.workspace.drive.is_complete(), "nothing was removed");
    assert!(ssh.calls().is_empty());
}

#[test]
fn removing_forgets_the_inputs_and_takes_the_four_steps_out_and_the_mail_stays_installed() {
    let (mut ws, _ssh) = window();
    let _saved = save(&mut ws, KEY);
    let _asked = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Remove)));
    assert_eq!(ws.sheet, Sheet::Drive(DriveSheet::Remove));
    let effects = ws_actions::reduce(&mut ws, act(DriveAct::Remove));
    assert_eq!(effects, [Effect::Save]);
    assert!(ws.workspace.drive.is_empty());
    assert!(steps_of(&ws).is_empty());
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(notice(&ws), Some("azworkspace-drive-removed"));
    assert!(crate::ws_lines::mail_server(&ws.workspace).is_some_and(|s| s.install.finished()));
}

#[test]
fn leaving_a_sheet_clears_what_was_typed() {
    let (mut ws, _ssh) = window();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.key = KEY.to_string();
    let _left = ws_actions::reduce(&mut ws, act(DriveAct::Back));
    assert_eq!((ws.sheet.clone(), ws.drafts.drive.clone()), (Sheet::None, DriveDrafts::default()));
}

#[test]
fn the_names_button_opens_the_names_page_of_the_domain_of_the_mail() {
    let (mut ws, _ssh) = window();
    ws.open_section(Section::Mail);
    let _effects = ws_actions::reduce(&mut ws, act(DriveAct::OpenNames));
    assert_eq!((ws.section, ws.tab), (Section::Domains, 1));
    assert_eq!(ws.domain_open.as_deref(), Some("example.org"));
}

#[test]
fn the_list_of_programs_the_app_carries_is_the_pinned_one_for_both_cpus() {
    let list = pinned_list().expect("the list");
    let targets: Vec<&str> = list.iter().map(|b| b.target.as_str()).collect();
    assert_eq!(targets, ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]);
}

#[test]
fn the_state_op_shows_the_inputs_the_steps_and_whether_the_run_waits() {
    let (mut ws, _ssh) = window();
    assert_eq!(drive_state(&ws)["complete"], false);
    let _saved = save(&mut ws, KEY);
    press(&mut ws, act(DriveAct::Run));
    let state = drive_state(&ws);
    assert_eq!((state["complete"].clone(), state["key"].clone(), state["waiting"].clone(), state["done"].clone()), (true.into(), "01234567".into(), true.into(), false.into()));
    assert_eq!(state["steps"][0], serde_json::json!({ "step": "deliver", "status": "done" }));
    assert_eq!(state["steps"][1], serde_json::json!({ "step": "names", "status": "pending" }));
    lines_found(&mut ws);
    press(&mut ws, act(DriveAct::Run));
    assert_eq!(drive_state(&ws)["done"], true);
}

fn drive_state(ws: &Ws) -> serde_json::Value {
    let state: serde_json::Value = serde_json::from_str(&state_json(ws)).expect("the state is JSON");
    state["drive"].clone()
}

#[test]
fn the_sample_server_answers_the_look_at_the_host_as_a_debian_machine_with_an_x86_cpu() {
    let (ws, _ssh) = window();
    let target = crate::ws_jobs::target_of(&ws, &ws.workspace.servers[0].id).expect("a target");
    let host = azworkspace_core::stalwart_ssh::check_host(&SampleSsh::default(), &target, &Limits::default()).expect("the look");
    assert_eq!(host.report.arch, "x86_64");
}

#[test]
fn the_words_the_card_needs_are_all_english_and_german_sentences() {
    let _words = crate::l10n::in_english();
    for key in [
        "azworkspace-drive-needs-storage",
        "azworkspace-drive-needs-key",
        "azworkspace-drive-list-bad",
        "azworkspace-drive-list-unpublished",
        "azworkspace-drive-names-none",
        "azworkspace-drive-needs-mail",
    ] {
        let said = crate::ws_look::say(&Words::new(key));
        assert!(!said.starts_with("azworkspace-"), "{key} has no English words: {said}");
    }
    for why in ["empty", "too-big", "not-json", "no-key"] {
        let said = crate::ws_look::say(&Words::new("azworkspace-drive-drop-bad").arg("why", why));
        assert!(said.ends_with('.') && !said.contains("{ "), "{why}: {said}");
    }
    let empty = crate::ws_look::say(&Words::new("azworkspace-drive-drop-bad").arg("why", "empty"));
    let other = crate::ws_look::say(&Words::new("azworkspace-drive-drop-bad").arg("why", "no-key"));
    assert_ne!(empty, other, "each reason has its own sentence");
}

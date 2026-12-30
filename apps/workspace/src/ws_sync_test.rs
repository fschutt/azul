use std::{collections::BTreeMap, sync::Arc};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    admin_model::{sample, StorageAnswer},
    limits::Limits,
    server_orders::drive::{Order, Service, Services},
    ssh_keys::KeyRef,
};

use super::*;
use crate::{
    ws::Services as WindowServices,
    ws_actions::{reduce, Effect},
    ws_fakes::{SampleDoor, SyncSample},
    ws_jobs,
    ws_nav::View,
};

/// The sample workspace with the key of its server and a storage linked.
fn window() -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), WindowServices::sample(), None);
    ws.workspace.servers[0].key = Some(KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.azlin.io".to_string(), drive: "team-drive".to_string() };
    ws
}

/// Doors that never answer, or that write down the orders.
fn doors(ws: &mut Ws, door: SampleDoor) -> Arc<SampleDoor> {
    let door = Arc::new(door);
    ws.services.door = door.clone();
    door
}

/// The rules the servers got last, by address.
fn rules_given(door: &SampleDoor) -> BTreeMap<String, Then> {
    let last = door.drive_orders().into_iter().rev().find_map(|order| if let Order::SetRules { rules } = order { Some(rules) } else { None });
    last.expect("rules").iter().map(|(address, then)| (address.as_str().to_string(), *then)).collect()
}

/// What a server answers whose reading service wrote `status`.
fn there(status: &str) -> Services {
    let service = |status: &str| Service { runs: Seen::Known(Runs::Yes), status: Seen::Known(status.to_string()) };
    Services { reads: service(status), sends: service("null"), record: Seen::Known(String::new()), now: Seen::NotKnown, version: Seen::NotKnown }
}

fn seen(services: Services) -> Look {
    look_at(Looked::There(Box::new(services)))
}

fn json(status: &Status) -> String {
    serde_json::to_string(status).unwrap()
}

/// A press of a button with the work done at once, as the worker would; the jobs an answer asks
/// for are run too.
fn press(ws: &mut Ws, act: SyncAct) {
    let mut queue: Vec<WsJob> = reduce(ws, Act::Sync(act)).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        let next = ws_jobs::apply(ws, answer);
        ws.running += next.jobs.len();
        queue.extend(next.jobs);
    }
}

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";

fn look(ws: &Ws) -> &Look {
    let server = ws.workspace.servers[0].id.clone();
    look_of(ws, &server).and_then(|l| l.result.as_ref().ok()).expect("a look that found something")
}

#[test]
fn a_look_finds_the_two_mailboxes_and_the_log_newest_first() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    let found = look(&ws);
    let Program::Running(status) = &found.program else { panic!("the program runs: {:?}", found.program) };
    assert_eq!(status.mailboxes.len(), 2);
    assert_eq!(status.mailboxes[0].counts.deleted, 140);
    assert_eq!(status.mailboxes[0].backlog_total, 4_812);
    assert!(found.journal.len() >= 4);
    assert!(found.journal.windows(2).all(|pair| pair[0].t >= pair[1].t), "newest first: {:?}", found.journal);
    assert!(found.journal.iter().all(|e| e.s.is_message()), "no line about a mailbox");
}

#[test]
fn a_server_without_the_program_says_so() {
    let mut ws = window();
    doors(&mut ws, SampleDoor::with_sync(SyncSample::Missing));
    press(&mut ws, SyncAct::Look);
    assert_eq!(look(&ws).program, Program::Missing);
}

#[test]
fn a_program_that_wrote_no_status_yet_is_idle_and_a_damaged_status_is_no_status() {
    let idle = seen(there("null"));
    assert_eq!((&idle.program, &idle.upload, idle.stopped), (&Program::Idle, &None, false));
    assert_eq!(seen(there("{not json")).program, Program::Idle);
    let mut not_read = there("null");
    not_read.reads.status = Seen::NotKnown;
    not_read.record = Seen::NotKnown;
    assert_eq!(seen(not_read), idle);
}

#[test]
fn lines_of_the_log_that_are_damaged_or_about_a_mailbox_are_left_out() {
    let record = "{\"t\":1,\"m\":\"ab12cd34\",\"s\":\"seen\",\"h\":\"aaaaaaaa\"}\nnot a line\n{\"t\":2,\"m\":\"ab12cd34\",\"s\":\"cursor\",\"v\":\"x\"}\n{\"t\":3,\"m\":\"ab12cd34\",\"s\":\"deleted\",\"h\":\"bbbbbbbb\"}\n";
    let found = seen(Services { record: Seen::Known(record.to_string()), ..there("null") });
    let hashes: Vec<&str> = found.journal.iter().map(|e| e.h.as_str()).collect();
    assert_eq!(hashes, vec!["bbbbbbbb", "aaaaaaaa"]);
}

#[test]
fn the_log_shows_no_more_than_fifty_lines() {
    let mut record = String::new();
    for i in 0..120 {
        record.push_str(&format!("{{\"t\":{i},\"m\":\"ab12cd34\",\"s\":\"seen\",\"h\":\"aaaaaaaa\"}}\n"));
    }
    assert_eq!(seen(Services { record: Seen::Known(record), ..there("null") }).journal.len(), LOG_SHOWN);
}

#[test]
fn the_default_is_to_delete_after_a_day_when_a_storage_is_linked_and_not_to_delete_without_one() {
    let mut ws = window();
    let setting = setting_of(&ws, ANNA);
    assert!(setting.delete_after_sync);
    assert_eq!(setting.delay_seconds, 24 * 3600);
    assert_eq!(setting.backlog, OldMail::Stays, "old mail is part of the copy and is never deleted unasked");
    ws.workspace.onboarding.storage = StorageAnswer { skipped: true, ..StorageAnswer::default() };
    assert!(!linked(&ws));
    assert!(!setting_of(&ws, ANNA).delete_after_sync);
}

#[test]
fn a_rule_is_never_longer_than_thirty_days_and_a_mailbox_that_keeps_its_mail_keeps_the_old_mail() {
    let setting = Setting { address: ANNA.to_string(), delete_after_sync: true, delay_seconds: u64::MAX, backlog: OldMail::Goes };
    assert_eq!(setting.rule(), Then::Goes { after: Seconds::try_from(Seconds::MOST).unwrap(), old: OldMail::Goes });
    let keeping = Setting { delete_after_sync: false, ..setting };
    assert_eq!(keeping.rule(), Then::Stays);
}

#[test]
fn every_mailbox_has_a_rule_and_one_address_that_is_none_stops_them_all() {
    let mut ws = window();
    assert_eq!(ruled(&ws), [ANNA, BEN]);
    ws.workspace.people.iter_mut().find(|p| p.is(ANNA)).and_then(|p| p.mail.as_mut()).expect("anna").local_part = "$(reboot)".to_string();
    assert!(rules_of(&ws, &[]).is_err());
    // the page keeps the setting that the server has
    let before = ws.sync.settings.clone();
    press(&mut ws, SyncAct::Delay(BEN.to_string(), 3600));
    assert_eq!((ws.sync.settings.clone(), ws.notice.is_some()), (before, true));
}

fn ruled(ws: &Ws) -> Vec<String> {
    rules_of(ws, &[]).expect("rules").iter().map(|(address, _)| address.as_str().to_string()).collect()
}

#[test]
fn a_change_gives_the_server_all_rules_and_keeps_the_setting_only_after_the_server_took_it() {
    let dir = TempDir::create();
    let mut ws = window();
    ws.dir = dir.0.clone();
    ws.services.sample_dns = None;
    let door = doors(&mut ws, SampleDoor::default());
    press(&mut ws, SyncAct::Delete(ANNA.to_string(), false));
    let given = rules_given(&door);
    assert_eq!(given.get(ANNA), Some(&Then::Stays));
    assert!(matches!(given.get(BEN), Some(Then::Goes { .. })), "the rule of the other mailbox goes with it: {given:?}");
    assert!(!setting_of(&ws, ANNA).delete_after_sync);
    let saved = load_settings(&dir.0);
    assert_eq!(saved.len(), 1);
    assert!(!saved[0].delete_after_sync);
}

#[test]
fn a_server_that_does_not_answer_gets_no_setting_and_the_page_goes_back() {
    let dir = TempDir::create();
    let mut ws = window();
    ws.dir = dir.0.clone();
    ws.services.sample_dns = None;
    doors(&mut ws, SampleDoor::refusing(Words::new("azworkspace-ssh-unreachable").arg("host", "h")));
    press(&mut ws, SyncAct::Delay(ANNA.to_string(), 3600));
    assert_eq!(setting_of(&ws, ANNA).delay_seconds, 24 * 3600, "the setting went back");
    assert!(load_settings(&dir.0).is_empty(), "nothing was saved");
    assert!(ws.notice.is_some());
}

#[test]
fn the_choice_for_the_old_mail_is_kept_and_deleting_it_needs_deleting_to_be_on() {
    let mut ws = window();
    press(&mut ws, SyncAct::Backlog(ANNA.to_string(), OldMail::Goes));
    assert_eq!(setting_of(&ws, ANNA).backlog, OldMail::Goes);
    press(&mut ws, SyncAct::Delete(ANNA.to_string(), false));
    assert_eq!(setting_of(&ws, ANNA).backlog, OldMail::Stays, "a mailbox that keeps its mail keeps the old mail");
}

#[test]
fn a_delay_is_cut_to_thirty_days() {
    let mut ws = window();
    press(&mut ws, SyncAct::Delay(ANNA.to_string(), u64::MAX));
    assert_eq!(setting_of(&ws, ANNA).delay_seconds, Seconds::MOST);
}

#[test]
fn stopping_the_deleting_is_one_press_and_going_on_is_the_next() {
    let mut ws = window();
    press(&mut ws, SyncAct::Hold(ANNA.to_string(), Deleting::Stops));
    press(&mut ws, SyncAct::Look);
    let Program::Running(status) = &look(&ws).program else { panic!("the program runs") };
    assert!(status.mailboxes[0].held);
    assert!(!status.mailboxes[1].held, "only the mailbox that was named");
    press(&mut ws, SyncAct::Hold(ANNA.to_string(), Deleting::GoesOn));
    let Program::Running(status) = &look(&ws).program else { panic!("the program runs") };
    assert!(!status.mailboxes[0].held);
}

#[test]
fn the_tab_looks_by_itself_only_for_a_real_run_that_is_idle_with_a_storage_and_the_tab_open() {
    let mut ws = window();
    ws.section = Section::Mail;
    ws.tab = 3;
    assert_eq!(ws.view(), View::Sync);
    assert!(!due(&ws, 1_000), "a sample run never looks by itself");
    ws.services.sample_dns = None;
    assert!(due(&ws, 1_000), "it looks when it opens");
    ws.sync.at = 1_000;
    assert!(!due(&ws, 1_000 + LOOK_EVERY_SECS - 1));
    assert!(due(&ws, 1_000 + LOOK_EVERY_SECS));
    ws.running = 1;
    assert!(!due(&ws, 5_000), "not while work runs");
    ws.running = 0;
    ws.workspace.onboarding.storage = StorageAnswer::default();
    assert!(!due(&ws, 5_000), "not without a storage");
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "s".to_string(), drive: "d".to_string() };
    ws.tab = 0;
    assert!(!due(&ws, 5_000), "not on another tab");
}

#[test]
fn the_codes_of_the_program_have_words_and_a_code_nobody_knows_is_shown_as_it_is() {
    assert_eq!(code_words("storage-down").key, "azworkspace-sync-code-storage-down");
    assert_eq!(code_words("jmap-denied:ab12cd34").key, "azworkspace-sync-code-jmap-denied");
    assert_eq!(code_words("drop-suite-unknown:9").key, "azworkspace-sync-code-update");
    assert_eq!(code_words("trust-unreadable").key, "azworkspace-sync-code-trust");
    let other = code_words("something-new:1");
    assert_eq!(other.key, "azworkspace-sync-code-other");
    assert_eq!(other.get("code"), Some("something-new"));
}

#[test]
fn the_settings_file_is_read_with_care() {
    let dir = TempDir::create();
    assert!(load_settings(&dir.0).is_empty(), "no file, no settings");
    std::fs::write(dir.0.join(SETTINGS_FILE), "not json").expect("a file");
    assert!(load_settings(&dir.0).is_empty());
    let good = Setting { address: ANNA.to_string(), delete_after_sync: true, delay_seconds: u64::MAX, backlog: OldMail::Stays };
    let bad = Setting { address: "a b@example.org".to_string(), ..good.clone() };
    std::fs::write(dir.0.join(SETTINGS_FILE), serde_json::to_vec(&[good, bad]).expect("json")).expect("a file");
    let loaded = load_settings(&dir.0);
    assert_eq!(loaded.len(), 1, "an address that no rule can name is left out");
    assert_eq!(loaded[0].delay_seconds, Seconds::MOST);
    std::fs::write(dir.0.join(SETTINGS_FILE), vec![b' '; usize::try_from(SETTINGS_FILE_MAX).expect("a size") + 1]).expect("a file");
    assert!(load_settings(&dir.0).is_empty(), "a file over the cap is no answer");
}

#[test]
fn the_exported_log_has_the_time_the_hash_and_the_state_and_nothing_else() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    let text = log_text(&look(&ws).journal);
    assert!(text.lines().count() >= 4);
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 3, "{line}");
        assert_eq!(parts[1].len(), 8, "the first 8 characters of the hash: {line}");
    }
    assert!(!text.contains('@'), "no address");
    let effects = reduce(&mut ws, Act::Sync(SyncAct::Export));
    assert!(effects.iter().any(|e| matches!(e, Effect::Copy(copied) if *copied == text)));
}

#[test]
fn without_a_look_there_is_no_log_to_export_and_the_page_says_so() {
    let mut ws = window();
    assert!(reduce(&mut ws, Act::Sync(SyncAct::Export)).is_empty());
    assert_eq!(ws.notice.map(|w| w.key), Some("azworkspace-sync-log-empty".to_string()));
}

#[test]
fn add_storage_goes_to_the_settings() {
    let mut ws = window();
    ws.section = Section::Mail;
    reduce(&mut ws, Act::Sync(SyncAct::AddStorage));
    assert_eq!(ws.section, Section::Settings);
    assert_eq!(ws.view(), View::Storage);
}

#[test]
fn a_problem_of_the_copy_program_is_a_line_among_the_others() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    assert!(lines(&ws).is_empty(), "the sample program has nothing to complain about");
    let server = ws.workspace.servers[0].id.clone();
    let mut status = azlin_deliver::status::Status::new(0, 0, 1);
    status.last_error = Some("storage-down".to_string());
    ws.sync.looks = vec![SyncLook { server, at: 1, result: Ok(Look { program: Program::Running(Box::new(status)), upload: None, journal: Vec::new(), stopped: false }) }];
    let found = lines(&ws);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].words.key, "azworkspace-sync-code-storage-down");
    assert_eq!(found[0].place, Place::Mail);
    assert!(ws.lines().iter().any(|line| line.id.starts_with("sync:")), "the window's own list has it");
    ws.workspace.onboarding.storage = StorageAnswer::default();
    assert!(lines(&ws).is_empty(), "no storage, no line");
}

#[test]
fn the_upload_side_is_read_and_its_trouble_with_the_storage_is_a_line() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    let upload = look(&ws).upload.clone().expect("the sample upload side");
    assert_eq!(upload.state, "running");
    assert_eq!(upload.pending_files, 2);
    let mut services = there("null");
    services.sends.status = Seen::Known("{\"state\":\"waiting\",\"waiting\":\"credentials-expired\",\"unreachable_since\":100,\"unknown_field\":1}".to_string());
    let found = seen(services);
    assert_eq!(found.program, Program::Idle, "the deliver side wrote nothing");
    let side = found.upload.clone().expect("the upload side");
    assert_eq!(side.waiting.as_deref(), Some("credentials-expired"));
    let server = ws.workspace.servers[0].id.clone();
    ws.sync.looks = vec![SyncLook { server, at: 1, result: Ok(found) }];
    let keys: Vec<String> = lines(&ws).into_iter().map(|line| line.words.key).collect();
    assert_eq!(keys, vec!["azworkspace-sync-code-credentials", "azworkspace-sync-code-storage-down"]);
}

#[cfg(unix)]
#[test]
fn the_settings_file_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_settings_file_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let path = base.join("state").join("sync-settings.json");
            keep_settings(&path, &[]);
            assert_eq!(mode_bits(&path), 0o600, "the settings file");
            assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
        },
    );
}

/// The status file of a program that ended is still there. The page says that it does not run.
#[test]
fn a_program_that_ended_is_not_shown_as_one_that_runs() {
    let stopped = |reads: Seen<Runs>, sends: Seen<Runs>, now: Seen<u64>| {
        let mut status = Status::new(1_000_000, 1, 1);
        status.state = "running".to_string();
        let mut services = there(&json(&status));
        (services.reads.runs, services.sends.runs, services.now) = (reads, sends, now);
        seen(services).stopped
    };
    let (yes, no, soon) = (Seen::Known(Runs::Yes), Seen::Known(Runs::No), Seen::Known(1_000_030));
    assert!(!stopped(yes.clone(), yes.clone(), soon.clone()));
    assert!(stopped(yes.clone(), no.clone(), soon.clone()) && stopped(no.clone(), yes.clone(), soon.clone()) && stopped(no.clone(), no, soon.clone()));
    assert!(stopped(yes.clone(), yes, Seen::Known(1_000_000 + STILL_AFTER + 1)), "a program that hangs");
    // what the server could not find out is no alarm
    assert!(!stopped(Seen::NotKnown, Seen::NotKnown, soon) && !stopped(Seen::NotKnown, Seen::NotKnown, Seen::NotKnown));
}

/// A mailbox that was made after the rules were written has no rule on the server, so its mail is not copied: the
/// look sends the rules again, once.
#[test]
fn a_mailbox_without_a_rule_gets_one_after_the_next_look() {
    let mut ws = window();
    let door = doors(&mut ws, SampleDoor::default());
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.drive.upload = Some(azworkspace_core::server_key::KeyNote { tail: "0001".to_string(), server: id.clone(), since: 1 });
    let mut status = Status::new(1_000_000, 1, 1);
    status.state = "running".to_string();
    let looked = |ws: &mut Ws| apply(ws, Answer::Looked { server: id.clone(), result: Ok(Box::new(seen(there(&json(&status))))), at: 1 }).jobs;
    let jobs = looked(&mut ws);
    assert_eq!(jobs.len(), 1);
    for job in jobs {
        let _answer = ws_jobs::run(job, &ws.limits);
    }
    assert_eq!(rules_given(&door).into_keys().collect::<Vec<_>>(), [ANNA, BEN]);
    assert!(looked(&mut ws).is_empty(), "the program needs a moment: the same mailboxes do not ask again");
}

/// A new password that was not set does not take the mailbox out of the rules, and a status that names too few
/// mailboxes sends none.
#[test]
fn a_failed_change_or_a_cut_status_takes_no_mailbox_out_of_the_rules() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    ws.workspace.people.iter_mut().find(|p| p.is(ANNA)).and_then(|p| p.mail.as_mut()).expect("anna").mailbox = Mailbox::Failed(Words::new("azworkspace-ssh-unreachable"));
    assert_eq!(ruled(&ws), [ANNA, BEN]);
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.drive.upload = Some(azworkspace_core::server_key::KeyNote { tail: "0001".to_string(), server: id.clone(), since: 1 });
    for (state, error) in [("waiting", None), ("running", Some("spool-write")), ("running", Some("journal-write"))] {
        let mut status = Status::new(1_000_000, 1, 1);
        status.state = state.to_string();
        status.last_error = error.map(str::to_string);
        let next = apply(&mut ws, Answer::Looked { server: id.clone(), result: Ok(Box::new(seen(there(&json(&status))))), at: 1 });
        assert!(next.jobs.is_empty(), "{state} {error:?}");
        assert_eq!(ruled(&ws).len(), 2, "{state} {error:?}");
    }
}

#[test]
fn turning_the_deleting_on_asks_and_turning_it_off_does_not() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let address = addresses(&ws)[0].clone();
    assert!(matches!(asked(SyncAct::Delete(address.clone(), true)), Act::Ask(_)));
    assert_ne!(crate::ws_question::words(&ws, &Act::Sync(SyncAct::Delete(address.clone(), true))).0, "azworkspace-ask-title", "the question says what is deleted");
    press(&mut ws, SyncAct::Look);
    let own = match &look(&ws).program {
        Program::Running(status) => MailboxStatus { held: false, ..status.mailboxes[0].clone() },
        Program::Missing | Program::Idle => panic!("the sample runs"),
    };
    let list = mailbox_commands(&ws, "workspace-sync-0", &address, &own);
    assert!(list.find("workspace-sync-0-stop").is_some() && list.find("workspace-sync-0-back").is_some() && list.find("workspace-sync-0-go-on").is_none());
    let list = mailbox_commands(&ws, "workspace-sync-0", &address, &MailboxStatus { held: true, ..own });
    assert_eq!(list.main_command().map(|command| command.id.as_str()), Some("workspace-sync-0-go-on"));
}

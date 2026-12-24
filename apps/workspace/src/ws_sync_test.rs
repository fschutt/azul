use std::sync::{Arc, Mutex};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    admin_model::{sample, StorageAnswer},
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    ssh_keys::KeyRef,
    words::Outcome,
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce, Effect},
    ws_fakes::{SampleSsh, SyncSample},
    ws_jobs,
    ws_nav::View,
};

/// The sample workspace with the key of its server and a storage linked.
fn window() -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None);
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

/// A server that writes down every script and answers well (or does not answer at all).
#[derive(Default)]
struct Recording {
    scripts: Mutex<Vec<String>>,
    down: bool,
}

impl SshTransport for Recording {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", host))
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().expect("the list").push(script.to_string());
        if self.down {
            return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host));
        }
        Ok(Output { stdout: "AZ-STATE=changed\n".to_string(), ..Output::default() })
    }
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
fn the_read_script_only_reads_and_runs_the_program_as_its_own_user() {
    let script = read_script();
    assert!(script.contains("deliver status --json") && script.contains("sync status --json") && script.contains("deliver journal --tail 50"));
    assert!(script.contains("runuser -u azlin-deliver -- /usr/local/bin/azdrive deliver") && script.contains("runuser -u azlin-sync -- /usr/local/bin/azdrive sync"));
    for change in ["hold", "release", "systemctl st", "systemctl re", "able ", " rm ", "rules.json", "once", "backlog"] {
        assert!(!script.contains(change), "{change}");
    }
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
    ws.services.ssh = Arc::new(SampleSsh::with_sync(SyncSample::Missing));
    press(&mut ws, SyncAct::Look);
    assert_eq!(look(&ws).program, Program::Missing);
}

#[test]
fn a_program_that_wrote_no_status_yet_is_idle_and_a_damaged_status_is_no_status() {
    let idle = parse("AZ-SYNC=ok\nAZ-STATUS-BEGIN\nnull\nAZ-STATUS-END\nAZ-UPLOAD-BEGIN\nnull\nAZ-UPLOAD-END\nAZ-JOURNAL-BEGIN\nAZ-JOURNAL-END\n");
    assert_eq!(idle.program, Program::Idle);
    assert_eq!(idle.upload, None);
    assert_eq!(parse("AZ-SYNC=ok\nAZ-STATUS-BEGIN\n{not json\nAZ-STATUS-END\n").program, Program::Idle);
    assert_eq!(parse("").program, Program::Idle);
}

#[test]
fn lines_of_the_log_that_are_damaged_or_about_a_mailbox_are_left_out() {
    let text = "AZ-SYNC=ok\nAZ-JOURNAL-BEGIN\n{\"t\":1,\"m\":\"ab12cd34\",\"s\":\"seen\",\"h\":\"aaaaaaaa\"}\nnot a line\n{\"t\":2,\"m\":\"ab12cd34\",\"s\":\"cursor\",\"v\":\"x\"}\n{\"t\":3,\"m\":\"ab12cd34\",\"s\":\"deleted\",\"h\":\"bbbbbbbb\"}\nAZ-JOURNAL-END\n";
    let found = parse(text);
    let hashes: Vec<&str> = found.journal.iter().map(|e| e.h.as_str()).collect();
    assert_eq!(hashes, vec!["bbbbbbbb", "aaaaaaaa"]);
}

#[test]
fn the_log_shows_no_more_than_fifty_lines() {
    let mut text = String::from("AZ-SYNC=ok\nAZ-JOURNAL-BEGIN\n");
    for i in 0..120 {
        text.push_str(&format!("{{\"t\":{i},\"m\":\"ab12cd34\",\"s\":\"seen\",\"h\":\"aaaaaaaa\"}}\n"));
    }
    text.push_str("AZ-JOURNAL-END\n");
    assert_eq!(parse(&text).journal.len(), LOG_SHOWN);
}

#[test]
fn the_default_is_to_delete_after_a_day_when_a_storage_is_linked_and_not_to_delete_without_one() {
    let mut ws = window();
    let setting = setting_of(&ws, ANNA);
    assert!(setting.delete_after_sync);
    assert_eq!(setting.delay_seconds, 24 * 3600);
    assert_eq!(setting.backlog, Backlog::Copy, "old mail is part of the copy and is never deleted unasked");
    ws.workspace.onboarding.storage = StorageAnswer { skipped: true, ..StorageAnswer::default() };
    assert!(!linked(&ws));
    assert!(!setting_of(&ws, ANNA).delete_after_sync);
}

#[test]
fn a_rule_is_never_longer_than_thirty_days_and_a_mailbox_that_keeps_its_mail_keeps_the_old_mail() {
    let setting = Setting { address: ANNA.to_string(), delete_after_sync: true, delay_seconds: u64::MAX, backlog: Backlog::CopyDelete };
    assert_eq!(setting.rule().delay_seconds, MAX_DELAY_SECONDS);
    let keeping = Setting { delete_after_sync: false, ..setting };
    assert_eq!(keeping.rule().backlog, Backlog::Copy);
}

#[test]
fn the_rule_file_has_a_rule_for_every_mailbox_and_the_program_accepts_its_text() {
    let ws = window();
    let rules = rules_of(&ws, &[]);
    let addresses: Vec<&str> = rules.mailboxes.iter().map(|r| r.address.as_str()).collect();
    assert_eq!(addresses, vec![ANNA, BEN]);
    assert!(rules.text(&Limits::default()).is_ok());
}

#[test]
fn a_change_writes_the_whole_rule_file_and_keeps_the_setting_only_after_the_server_took_it() {
    let dir = TempDir::create();
    let mut ws = window();
    ws.dir = dir.0.clone();
    ws.services.sample_dns = None;
    let server = Arc::new(Recording::default());
    ws.services.ssh = server.clone();
    press(&mut ws, SyncAct::Delete(ANNA.to_string(), false));
    let scripts = server.scripts.lock().expect("the list").clone();
    let write = scripts.iter().find(|s| s.contains("AZLIN_SYNC_RULES")).expect("the rule file was written");
    assert!(write.contains("\"delete_after_sync\": false"), "{write}");
    assert!(write.contains(BEN), "the rule of the other mailbox is in the file too");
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
    ws.services.ssh = Arc::new(Recording { down: true, ..Recording::default() });
    press(&mut ws, SyncAct::Delay(ANNA.to_string(), 3600));
    assert_eq!(setting_of(&ws, ANNA).delay_seconds, 24 * 3600, "the setting went back");
    assert!(load_settings(&dir.0).is_empty(), "nothing was saved");
    assert!(ws.notice.is_some());
}

#[test]
fn the_choice_for_the_old_mail_is_kept_and_deleting_it_needs_deleting_to_be_on() {
    let mut ws = window();
    press(&mut ws, SyncAct::Backlog(ANNA.to_string(), Backlog::CopyDelete));
    assert_eq!(setting_of(&ws, ANNA).backlog, Backlog::CopyDelete);
    press(&mut ws, SyncAct::Delete(ANNA.to_string(), false));
    assert_eq!(setting_of(&ws, ANNA).backlog, Backlog::Copy, "a mailbox that keeps its mail keeps the old mail");
}

#[test]
fn a_delay_is_cut_to_thirty_days() {
    let mut ws = window();
    press(&mut ws, SyncAct::Delay(ANNA.to_string(), u64::MAX));
    assert_eq!(setting_of(&ws, ANNA).delay_seconds, MAX_DELAY_SECONDS);
}

#[test]
fn stopping_the_deleting_is_one_press_and_going_on_is_the_next() {
    let mut ws = window();
    press(&mut ws, SyncAct::Hold(ANNA.to_string(), true));
    press(&mut ws, SyncAct::Look);
    let Program::Running(status) = &look(&ws).program else { panic!("the program runs") };
    assert!(status.mailboxes[0].held);
    assert!(!status.mailboxes[1].held, "only the mailbox that was named");
    press(&mut ws, SyncAct::Hold(ANNA.to_string(), false));
    let Program::Running(status) = &look(&ws).program else { panic!("the program runs") };
    assert!(!status.mailboxes[0].held);
}

#[test]
fn an_address_with_a_quote_or_a_space_is_never_written_into_a_script() {
    assert!(hold_script("anna@example.org", true).is_some());
    for bad in ["a'b@example.org", "a b@example.org", "a;rm@example.org", "no-at-sign", "a@b@c", "", "a$(x)@example.org"] {
        assert!(hold_script(bad, true).is_none(), "{bad:?}");
    }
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
    let good = Setting { address: ANNA.to_string(), delete_after_sync: true, delay_seconds: u64::MAX, backlog: Backlog::Copy };
    let bad = Setting { address: "a b@example.org".to_string(), ..good.clone() };
    std::fs::write(dir.0.join(SETTINGS_FILE), serde_json::to_vec(&[good, bad]).expect("json")).expect("a file");
    let loaded = load_settings(&dir.0);
    assert_eq!(loaded.len(), 1, "an address that cannot go into a script is left out");
    assert_eq!(loaded[0].delay_seconds, MAX_DELAY_SECONDS);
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
    let text = "AZ-SYNC=ok\nAZ-UPLOAD-BEGIN\n{\"state\":\"waiting\",\"waiting\":\"credentials-expired\",\"unreachable_since\":100,\"unknown_field\":1}\nAZ-UPLOAD-END\n";
    let found = parse(text);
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
    let text = |units: &str, late: u64| {
        let mut status = Status::new(1_000_000, 1, 1);
        status.state = "running".to_string();
        format!("AZ-SYNC=ok\nAZ-STATUS-BEGIN\n{}\nAZ-STATUS-END\nAZ-UNITS-BEGIN\n{units}AZ-UNITS-END\nAZ-NOW={}\n", serde_json::to_string(&status).unwrap(), 1_000_000 + late)
    };
    assert!(!parse(&text("active\nactive\n", 30)).stopped);
    for units in ["active\ninactive\n", "activating\nactive\n", "failed\nfailed\n"] {
        assert!(parse(&text(units, 30)).stopped, "{units}");
    }
    assert!(parse(&text("active\nactive\n", STILL_AFTER + 1)).stopped, "a program that hangs");
    // a server that does not answer the question (an older script in a test, no systemctl) is no alarm
    assert!(!parse(&text("", 30)).stopped);
    assert!(read_script().contains("is-active"));
}

/// A mailbox that was made after the rules were written has no rule on the server, so its mail is not copied: the
/// look sends the rules again, once.
#[test]
fn a_mailbox_without_a_rule_gets_one_after_the_next_look() {
    let mut ws = window();
    let server = Arc::new(Recording::default());
    ws.services.ssh = server.clone();
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.drive.upload = Some(azworkspace_core::server_key::KeyNote { tail: "0001".to_string(), server: id.clone(), since: 1, expires: None });
    let mut status = Status::new(1_000_000, 1, 1);
    status.state = "running".to_string();
    let text = format!("AZ-SYNC=ok\nAZ-STATUS-BEGIN\n{}\nAZ-STATUS-END\n", serde_json::to_string(&status).unwrap());
    let looked = |ws: &mut Ws| apply(ws, Answer::Looked { server: id.clone(), result: Ok(Box::new(parse(&text))), at: 1 }).jobs;
    let jobs = looked(&mut ws);
    assert_eq!(jobs.len(), 1);
    for job in jobs {
        let _answer = ws_jobs::run(job, &ws.limits);
    }
    let sent = server.scripts.lock().expect("the list").join("");
    assert!(sent.contains("AZLIN_SYNC_RULES") && sent.contains(ANNA) && sent.contains(BEN), "{sent}");
    assert!(looked(&mut ws).is_empty(), "the program needs a moment: the same mailboxes do not ask again");
}

/// A new password that was not set does not take the mailbox out of the rules, and a status that names too few
/// mailboxes sends none.
#[test]
fn a_failed_change_or_a_cut_status_takes_no_mailbox_out_of_the_rules() {
    let mut ws = window();
    press(&mut ws, SyncAct::Look);
    ws.workspace.people.iter_mut().find(|p| p.address() == ANNA).expect("anna").mailbox = Mailbox::Failed(Words::new("azworkspace-ssh-unreachable"));
    assert_eq!(rules_of(&ws, &[]).mailboxes.iter().map(|r| r.address.as_str()).collect::<Vec<_>>(), vec![ANNA, BEN]);
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.drive.upload = Some(azworkspace_core::server_key::KeyNote { tail: "0001".to_string(), server: id.clone(), since: 1, expires: None });
    for (state, error) in [("waiting", None), ("running", Some("spool-write")), ("running", Some("journal-write"))] {
        let mut status = Status::new(1_000_000, 1, 1);
        status.state = state.to_string();
        status.last_error = error.map(str::to_string);
        let text = format!("AZ-SYNC=ok\nAZ-STATUS-BEGIN\n{}\nAZ-STATUS-END\n", serde_json::to_string(&status).unwrap());
        let next = apply(&mut ws, Answer::Looked { server: id.clone(), result: Ok(Box::new(parse(&text))), at: 1 });
        assert!(next.jobs.is_empty(), "{state} {error:?}");
        assert_eq!(rules_of(&ws, &[]).mailboxes.len(), 2, "{state} {error:?}");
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
    let own = match &look(&ws).result.as_ref().expect("an answer").program {
        Program::Running(status) => MailboxStatus { held: false, ..status.mailboxes[0].clone() },
        Program::Missing | Program::Idle => panic!("the sample runs"),
    };
    let list = mailbox_commands(&ws, "workspace-sync-0", &address, &own);
    assert!(list.find("workspace-sync-0-stop").is_some() && list.find("workspace-sync-0-back").is_some() && list.find("workspace-sync-0-go-on").is_none());
    let list = mailbox_commands(&ws, "workspace-sync-0", &address, &MailboxStatus { held: true, ..own });
    assert_eq!(list.main_command().map(|command| command.id.as_str()), Some("workspace-sync-0-go-on"));
}

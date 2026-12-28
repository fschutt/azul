use super::*;

use std::{collections::HashSet, path::PathBuf, sync::Mutex};

use crate::{
    mail_check_fake::{answer as mail_answer, GoodNames, Sick},
    ssh::HostKey,
};

const RSA_LINE: &str = r#"{"selector":"v1-rsa-20261209","stage":"active","publicKey":"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAxoifQE8pJ9KLIVa","domainId":"b","id":"k1"}"#;
const ED_LINE: &str = r#"{"selector":"v1-ed25519-20261209","stage":"active","publicKey":"e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=","domainId":"b","id":"k2"}"#;

const OLD: &str = "v1.2.0-v2.0.1";
const NEW: &str = "v1.4.0-v2.0.1";

/// The marker file the stand-in keeps.
#[derive(Clone, Debug, Default)]
struct File {
    stage: String,
    from: String,
    to: String,
    testers: String,
    opened: bool,
    backup: Option<String>,
    rollback: bool,
    baseline: String,
}

/// What a server holds, and what goes wrong on it.
#[derive(Default)]
struct State {
    link: String,
    running: bool,
    /// The release whose format the data is in.
    data_format: String,
    mails: u32,
    marker: Option<File>,
    /// `(link, data format, mails)` of the backup.
    backup: Option<(String, String, u32)>,
    kept: Vec<String>,
    log: Vec<String>,
    scripts: Vec<String>,
    free_kb: u64,
    /// `(tag, exit code, what the script says)`: that script fails, once.
    fail_at: Option<(&'static str, i32, &'static str)>,
    /// The connection is lost before this script runs, once.
    lose_at: Option<&'static str>,
    /// The script runs, and the connection is lost before the answer, once.
    lose_after: Option<&'static str>,
    /// The new release does not start.
    new_fails: bool,
    /// The rollback script says no.
    rollback_fails: bool,
    /// The new release has lost the second DKIM key.
    new_loses_key: bool,
    /// Something was written since the copy.
    newer: bool,
    /// What the look says of the place of the data.
    place: String,
    /// The old release has lost the second DKIM key (somebody changed it).
    old_lost_key: bool,
    /// This system cannot keep others out.
    cannot_hold: bool,
    /// The rule holds nobody out of the new release.
    leaks: bool,
    /// The old release does not answer the questions for its domains and keys.
    old_says_nothing: bool,
    /// How full the disk is, in percent (0: 20).
    disk: u8,
    /// The next this many health looks find the server not ready.
    not_ready: u32,
    /// What does not work for mail programs with the old release and with the new one.
    old_sick: Sick,
    new_sick: Sick,
    /// The test mailboxes that are on the server.
    testers: Vec<String>,
    /// Only this many looks at the new release find it sick (0: every one).
    sick_looks: u32,
    looks: u32,
    /// This script always says no.
    always_fail: Option<(&'static str, i32)>,
    /// Only the computer itself reaches the server.
    held: bool,
    /// Mail programs and other servers hand in a mail whenever they reach the new release.
    people: bool,
    /// How many mails the new release said yes to.
    accepted: u32,
    /// So many more domains.
    domains: usize,
}

struct Server {
    state: Mutex<State>,
}

fn quoted(script: &str, name: &str) -> String {
    script.lines().find_map(|l| l.strip_prefix(&format!("{name}="))).map(|v| v.trim_matches('\'').to_string()).unwrap_or_default()
}

fn tag_of(script: &str) -> &str {
    if let Some(name) = script.lines().next().and_then(|l| l.strip_prefix("# azlin-upgrade:")) {
        return name.trim();
    }
    if let Some(name) = script.lines().next().and_then(|l| l.strip_prefix("# azlin-mail-check:")) {
        return match name {
            "begin" => "mail-begin",
            "end" => "mail-end",
            "outside" => "mail-outside",
            _ => "mail-ask",
        };
    }
    if script.contains("cli query Domain") && !script.contains("healthz/ready") {
        return "domains";
    }
    if script.contains("healthz/ready") {
        "health"
    } else if script.contains("DIR=\"/opt/stalwart/releases/") {
        "download"
    } else {
        "other"
    }
}

fn ok(stdout: &str) -> Outcome<Output> {
    Ok(Output { code: 0, stdout: stdout.to_string(), ..Output::default() })
}

fn failed(code: i32, stderr: &str) -> Outcome<Output> {
    Ok(Output { code, stderr: stderr.to_string(), ..Output::default() })
}

impl State {
    fn marker_lines(&self) -> String {
        let Some(file) = &self.marker else { return String::new() };
        let mut text = format!(
            "M_AZ-UPGRADE=in-progress\nM_FROM={}\nM_TO={}\nM_STAGE={}\nM_STARTED=1700000000\nM_TESTERS={}\nM_BASELINE={}\n",
            file.from, file.to, file.stage, file.testers, file.baseline
        );
        if let Some(backup) = &file.backup {
            text.push_str(&format!("M_BACKUP={backup}\n"));
        }
        if file.opened {
            text.push_str("M_OPENED=1700000100\n");
        }
        if file.rollback {
            text.push_str("M_ROLLBACK=1\n");
        }
        text
    }

    /// What the scripts ask after the lock: the marker is there (not yet, for the first), nobody goes back, the old release is linked.
    fn somebody_else(&self, tag: &str, script: &str) -> bool {
        match &self.marker {
            None => tag != "hold" || !script.contains(&format!("OLD_RELEASE='{}'", self.link)),
            Some(marker) => tag == "hold" || marker.rollback || self.link != marker.from,
        }
    }

    /// Whoever reaches the new release hands in a mail, and it says yes.
    fn time_goes_by(&mut self) {
        if self.people && self.running && !self.held && self.link == NEW {
            self.mails += 1;
            self.accepted += 1;
        }
    }

    fn version(&self) -> String {
        self.link.split_once('-').map(|(v, _)| v.trim_start_matches('v').to_string()).unwrap_or_default()
    }

    fn health_text(&mut self) -> String {
        let version = self.version();
        if !self.running {
            return format!("SERVICE=failed\nREADY=000\nVERSION=stalwart {version}\nDISK_PCT=20\n");
        }
        if self.not_ready > 0 {
            self.not_ready -= 1;
            return format!("SERVICE=active\nREADY=000\nVERSION=stalwart {version}\nDISK_PCT=20\n");
        }
        let disk = if self.disk == 0 { 20 } else { self.disk };
        let mut text = format!("SERVICE=active\nREADY=200\nVERSION=stalwart {version}\nDISK_PCT={disk}\nCERT_SELF=1\nCERT_FRESH=1\n");
        for port in [25, 587, 465, 993, 80, 443] {
            text.push_str(&format!("LISTEN=[::]:{port} users:((\"stalwart\",pid=1,fd=9))\n"));
        }
        if self.old_says_nothing && self.link == OLD {
            return text;
        }
        text.push_str("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n");
        for n in 0..self.domains {
            text.push_str(&format!("DOMAIN={{\"name\":\"a-long-name-of-a-domain-{n}.example\",\"id\":\"d{n}\"}}\n"));
        }
        text.push_str(&format!("DKIM={RSA_LINE}\n"));
        if !(self.new_loses_key && self.link == NEW || self.old_lost_key && self.link == OLD) {
            text.push_str(&format!("DKIM={ED_LINE}\n"));
        }
        text
    }

    fn answer(&mut self, tag: &str, script: &str) -> Outcome<Output> {
        self.time_goes_by();
        if script.contains("IPAddressDeny=any") && matches!(tag, "stop" | "start") {
            self.held = true;
        }
        match tag {
            "show" => ok(&format!("{}AZ-STATE=unchanged\n", self.marker_lines())),
            "preflight" => ok(&format!(
                "ARCH=x86_64\nCURRENT={}\nDATA_KB=1000\nCONF_KB=20\nBIN_KB=200000\nFREE_BACKUP_KB={}\nFREE_OPT_KB={}\nSAME_FS=1\nHOLD={}\nSERVICE={}\nNEWER={}\nPLACE={}\n{}AZ-STATE=unchanged\n",
                self.link,
                self.free_kb,
                self.free_kb,
                if self.cannot_hold { "fails" } else { "works" },
                if self.running { "active" } else { "inactive" },
                u8::from(self.newer),
                self.place,
                self.marker_lines()
            )),
            "hold" | "stop" | "backup" if self.somebody_else(tag, script) => failed(37, "AZ-ERROR=meanwhile\n"),
            "hold" => {
                // the values the script writes: the quoted words of its printf line
                let line = script.lines().find(|l| l.starts_with("printf 'AZ-UPGRADE")).unwrap_or("");
                let pieces: Vec<&str> = line.split('\'').collect();
                self.marker = Some(File {
                    stage: "held".to_string(),
                    from: pieces.get(3).unwrap_or(&"").to_string(),
                    to: pieces.get(5).unwrap_or(&"").to_string(),
                    testers: pieces.get(7).unwrap_or(&"").to_string(),
                    opened: false,
                    backup: None,
                    rollback: false,
                    baseline: pieces.get(9).unwrap_or(&"").to_string(),
                });
                ok("AZ-STATE=changed\n")
            }
            "stop" => {
                self.running = false;
                self.set_stage("stopped");
                ok("AZ-STATE=changed\n")
            }
            "backup" => {
                assert!(!self.running, "a copy of a server that runs is no copy");
                self.newer = false;
                self.backup = Some((self.link.clone(), self.data_format.clone(), self.mails));
                let at = format!("/var/backups/azlin/{}", self.marker.as_ref().map(|f| f.from.clone()).unwrap_or_default());
                if let Some(file) = &mut self.marker {
                    file.backup = Some(at.clone());
                    file.stage = "backed-up".to_string();
                }
                ok(&format!("BACKUP_AT={at}\nAZ-STATE=changed\n"))
            }
            "download" => {
                // the script of the set-up leaves a server that has a release alone
                if !script.contains("\nREPLACE=1\n") {
                    return ok("AZ-STATE=unchanged\n");
                }
                if self.running || self.marker.as_ref().is_none_or(|m| m.stage != "backed-up" || m.rollback) {
                    return failed(25, "AZ-ERROR=not-held\n");
                }
                self.link = format!("{}-{}", quoted(script, "VER"), quoted(script, "CLI_VER"));
                ok(&format!("VERSION=stalwart {}\nAZ-STATE=changed\n", self.version()))
            }
            "stage" => {
                let name = script.rsplit("/STAGE=").next().and_then(|rest| rest.split('/').next()).unwrap_or("").to_string();
                self.set_stage(&name);
                ok("AZ-STATE=changed\n")
            }
            "start" => {
                if self.marker.as_ref().is_some_and(|file| file.stage != "opened") {
                    self.set_stage("started");
                }
                if self.new_fails && self.link == NEW {
                    self.running = false;
                } else {
                    self.running = true;
                    // a server migrates the data to its own format
                    self.data_format = self.link.clone();
                }
                ok("AZ-STATE=changed\n")
            }
            "rollback" => {
                if self.rollback_fails {
                    return failed(33, "AZ-ERROR=backup-count\n");
                }
                if script.contains("[ app = app ]") && self.marker.as_ref().is_some_and(|file| file.stage == "opened") {
                    return failed(37, "AZ-ERROR=meanwhile\n");
                }
                if let Some(file) = &mut self.marker {
                    file.rollback = true;
                }
                (self.running, self.held) = (false, false);
                let restore = script.lines().any(|l| l == "RESTORE=1") || (self.link == NEW && self.backup.is_some());
                let (backup_link, backup_format, backup_mails) = self.backup.clone().unwrap_or_else(|| (OLD.to_string(), OLD.to_string(), self.mails));
                self.link = backup_link;
                let mut text = String::new();
                if restore {
                    let kept = format!("/var/backups/azlin/failed-{NEW}-1700000000");
                    self.kept.push(kept.clone());
                    self.data_format = backup_format;
                    self.mails = backup_mails;
                    text.push_str(&format!("KEPT={kept}\n"));
                }
                self.running = true;
                text.push_str("AZ-STATE=changed\n");
                ok(&text)
            }
            "closed" => {
                if !self.held || self.leaks {
                    if let Some(file) = &mut self.marker {
                        (file.stage, file.opened) = ("opened".to_string(), true);
                    }
                    return failed(40, "AZ-ERROR=not-closed:203.0.113.7:465\n");
                }
                ok("AZ-STATE=unchanged\n")
            }
            "open" => {
                self.held = false;
                if let Some(file) = &mut self.marker {
                    (file.stage, file.opened) = ("opened".to_string(), true);
                }
                ok("OPENED_AT=1700000100\nAZ-STATE=changed\n")
            }
            "close" => {
                self.marker = None;
                ok("AZ-STATE=changed\n")
            }
            "health" => ok(&self.health_text()),
            "domains" => ok("DOMAIN={\"name\":\"example.org\",\"id\":\"b\"}\n"),
            "mail-begin" | "mail-end" | "mail-ask" | "mail-outside" => {
                if !self.running {
                    return failed(7, "no server\n");
                }
                if tag == "mail-begin" {
                    self.testers.extend(script.split("\"name\":\"").skip(1).filter_map(|rest| rest.split('"').next()).map(str::to_string));
                } else if tag == "mail-end" {
                    self.testers.retain(|name| !script.contains(name.as_str()) && !script.contains("azlin-check-[ab]"));
                }
                let mut sick = if self.link == OLD { self.old_sick } else { self.new_sick };
                if tag == "mail-ask" && self.link == NEW {
                    self.looks += 1;
                    if self.sick_looks > 0 && self.looks > self.sick_looks {
                        sick = Sick::Nothing;
                    }
                }
                // a test mailbox that somebody else took away cannot sign in
                let asked = script.lines().filter_map(|line| line.split("user = \"azlin-check-").nth(1)).filter_map(|rest| rest.split('@').next());
                if tag == "mail-ask" && asked.map(|name| format!("azlin-check-{name}")).any(|name| !self.testers.contains(&name)) {
                    sick = Sick::SignIn;
                }
                ok(&mail_answer(script, sick).unwrap())
            }
            _ => failed(99, "a script this stand-in does not know\n"),
        }
    }

    fn set_stage(&mut self, name: &str) {
        if let Some(file) = &mut self.marker {
            file.stage = name.to_string();
        }
    }
}

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let mut state = self.state.lock().unwrap();
        let tag = tag_of(script).to_string();
        state.log.push(tag.clone());
        state.scripts.push(script.to_string());
        if state.lose_at == Some(tag.as_str()) {
            state.lose_at = None;
            return Err(Words::new("azworkspace-ssh-unreachable"));
        }
        if let Some((_, code, error)) = state.fail_at.filter(|(name, ..)| *name == tag) {
            state.fail_at = None;
            return failed(code, error);
        }
        if let Some((_, code)) = state.always_fail.filter(|(name, _)| *name == tag) {
            return failed(code, "it says no\n");
        }
        let answer = state.answer(&tag, script);
        if state.lose_after == Some(tag.as_str()) {
            state.lose_after = None;
            return Err(Words::new("azworkspace-ssh-unreachable"));
        }
        answer
    }
}

impl Server {
    /// A healthy server that runs the old release.
    fn healthy() -> Server {
        Server {
            state: Mutex::new(State {
                link: OLD.to_string(),
                running: true,
                data_format: OLD.to_string(),
                mails: 42,
                free_kb: 50_000_000,
                ..State::default()
            }),
        }
    }

    fn with(self, change: impl FnOnce(&mut State)) -> Server {
        change(&mut self.state.lock().unwrap());
        self
    }

    fn with_state(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }

    fn read<T>(&self, get: impl FnOnce(&State) -> T) -> T {
        get(&self.state.lock().unwrap())
    }

    fn count(&self, tag: &str) -> usize {
        self.read(|s| s.log.iter().filter(|t| *t == tag).count())
    }
}

struct Answers(HashSet<u16>);

impl Reach for Answers {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        self.0.contains(&port)
    }
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

fn to_spec() -> Spec {
    Spec::new("example.org", Release { stalwart: "v1.4.0".to_string(), cli: "v2.0.1".to_string() }, &Limits::default()).unwrap()
}

fn answers() -> Answers {
    Answers([25, 587, 465, 993, 443].into_iter().collect())
}

/// Runs a step of an upgrade; returns what the app said.
type Events = Vec<(UpStep, Event)>;

fn run_upgrade(server: &Server) -> (Outcome<Finish>, Events) {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let upgrade = Upgrade::new(server, &target, &reach, &limits);
    let mut events = Vec::new();
    let result = upgrade.run(&to_spec(), &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

fn resume_upgrade(server: &Server) -> (Outcome<Finish>, Events) {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let upgrade = Upgrade::new(server, &target, &reach, &limits);
    let mut events = Vec::new();
    let result = upgrade.resume(&to_spec(), &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

fn go_back(server: &Server) -> (Outcome<Finish>, Events) {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let upgrade = Upgrade::new(server, &target, &reach, &limits);
    let mut events = Vec::new();
    let result = upgrade.go_back(&to_spec(), &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

fn marker_of(server: &Server) -> Option<Marker> {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    Upgrade::new(server, &target, &reach, &limits).marker().unwrap()
}

fn started_steps(events: &Events) -> Vec<UpStep> {
    events.iter().filter(|(_, e)| *e == Event::Started).map(|(s, _)| *s).collect()
}

#[test]
fn a_good_upgrade_goes_through_every_step_in_order_and_opens_port_25_again() {
    let server = Server::healthy();
    let (result, events) = run_upgrade(&server);
    let finish = result.unwrap();
    let Finish::Upgraded { from, to, health, backup, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!((from.as_str(), to.as_str()), (OLD, NEW));
    assert_eq!(backup, "/var/backups/azlin/v1.2.0-v2.0.1");
    assert_eq!(health.report.version, "stalwart 1.4.0");
    assert_eq!(
        started_steps(&events),
        [UpStep::Preflight, UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::Open]
    );
    assert!(events.iter().all(|(_, e)| !matches!(e, Event::Failed(_))));
    assert_eq!(server.read(|s| (s.link.clone(), s.running, !s.held, s.marker.is_none(), s.mails)), (NEW.to_string(), true, true, true, 42));
    assert_eq!(finish.lines().len(), 2);
    assert!(finish.server_runs());
}

#[test]
fn the_hold_comes_before_any_change_and_the_open_comes_last() {
    let server = Server::healthy();
    run_upgrade(&server).0.unwrap();
    let log = server.read(|s| s.log.clone());
    let at = |tag: &str| log.iter().position(|t| t == tag).unwrap();
    assert!(at("hold") < at("stop") && at("stop") < at("backup") && at("backup") < at("download") && at("download") < at("start") && at("start") < at("open"));
    // the look before the first change did not change anything: it is the first call, and the health the second
    assert_eq!(&log[..2], ["preflight", "health"]);
}

#[test]
fn the_look_before_an_upgrade_changes_nothing() {
    let server = Server::healthy();
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let pre = Upgrade::new(&server, &target, &reach, &limits).preflight().unwrap();
    assert_eq!((pre.current.as_str(), pre.arch.as_str(), pre.hold, pre.same_fs), (OLD, "x86_64", Hold::Works, true));
    assert!(pre.marker.is_none());
    assert_eq!(server.read(|s| s.log.clone()), ["preflight"]);
    assert_eq!(server.read(|s| (s.running, !s.held, s.link.clone())), (true, true, OLD.to_string()));
}

#[test]
fn not_enough_room_is_said_before_anything_is_changed() {
    let server = Server::healthy().with(|s| s.free_kb = 100_000);
    let (result, events) = run_upgrade(&server);
    let words = result.unwrap_err();
    assert_eq!(words.key, "azworkspace-upgrade-space");
    assert!(words.get("need_mb").is_some() && words.get("free_mb").is_some());
    assert_eq!(server.count("hold"), 0);
    assert!(matches!(events.last(), Some((UpStep::Preflight, Event::Failed(_)))));
}

#[test]
fn the_release_that_runs_already_is_not_installed_again() {
    let server = Server::healthy().with(|s| s.link = NEW.to_string());
    let words = run_upgrade(&server).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-upgrade-same");
    assert_eq!(server.count("hold"), 0);
}

#[test]
fn a_server_that_is_not_healthy_is_not_upgraded() {
    let server = Server::healthy().with(|s| s.running = false);
    let words = run_upgrade(&server).0.unwrap_err();
    assert_eq!(words.key, "azworkspace-upgrade-unhealthy");
    assert_eq!(server.count("hold"), 0);
}

#[test]
fn a_server_without_a_known_release_is_not_upgraded() {
    let server = Server::healthy().with(|s| s.link = "somewhere".to_string());
    assert_eq!(run_upgrade(&server).0.unwrap_err().key, "azworkspace-upgrade-no-install");
}

#[test]
fn an_earlier_upgrade_that_was_not_ended_stops_a_new_one() {
    let server = Server::healthy().with(|s| s.lose_at = Some("backup"));
    run_upgrade(&server).0.unwrap_err();
    let again = run_upgrade(&server).0.unwrap_err();
    assert_eq!(again.key, "azworkspace-upgrade-unfinished");
}

#[test]
fn a_failure_before_the_new_server_started_rolls_back_without_touching_the_data() {
    let server = Server::healthy().with(|s| s.fail_at = Some(("download", 21, "AZ-ERROR=checksum:stalwart.tar.gz\n")));
    let (result, events) = run_upgrade(&server);
    let Finish::RolledBack { why, back_at, kept, .. } = result.unwrap() else { panic!() };
    assert_eq!(why.key, "azworkspace-install-checksum");
    assert_eq!((back_at.as_str(), kept.as_str()), ("stalwart 1.2.0", ""));
    assert!(server.read(|s| s.kept.is_empty()));
    assert_eq!(server.read(|s| (s.link.clone(), s.running, !s.held, s.marker.is_none(), s.mails)), (OLD.to_string(), true, true, true, 42));
    assert!(server.read(|s| s.scripts.iter().any(|t| t.contains("RESTORE=0"))));
    assert_eq!(started_steps(&events).last(), Some(&UpStep::Rollback));
}

#[test]
fn a_copy_that_is_not_complete_stops_the_upgrade_and_rolls_back() {
    let server = Server::healthy().with(|s| s.fail_at = Some(("backup", 33, "AZ-ERROR=backup-count\n")));
    let finish = run_upgrade(&server).0.unwrap();
    let Finish::RolledBack { why, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-backup-count");
    assert_eq!(server.count("download"), 0);
    assert_eq!(server.read(|s| (s.link.clone(), s.running, !s.held)), (OLD.to_string(), true, true));
}

#[test]
fn a_server_that_does_not_stay_up_gets_its_old_data_back_and_the_failed_data_is_kept() {
    let server = Server::healthy().with(|s| s.new_fails = true);
    let (result, events) = run_upgrade(&server);
    let finish = result.unwrap();
    let Finish::RolledBack { why, back_at, kept, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-differs-service");
    assert_eq!(back_at, "stalwart 1.2.0");
    assert!(kept.contains("failed-v1.4.0-v2.0.1-"), "{kept}");
    assert_eq!(server.read(|s| (s.link.clone(), s.data_format.clone(), s.running, !s.held, s.marker.is_none(), s.mails)), (OLD.to_string(), OLD.to_string(), true, true, true, 42));
    assert_eq!(server.read(|s| s.kept.len()), 1);
    assert!(server.read(|s| s.scripts.iter().any(|t| t.lines().any(|l| l == "RESTORE=1"))));
    assert_eq!(finish.lines().len(), 3, "the version, the copy, the data of the failed try");
    assert!(events.iter().any(|(s, e)| *s == UpStep::Health && matches!(e, Event::Failed(_))));
    assert!(events.iter().any(|(s, e)| *s == UpStep::Rollback && matches!(e, Event::Done(_))));
}

#[test]
fn a_new_server_that_lost_a_signing_key_is_rolled_back() {
    let server = Server::healthy().with(|s| s.new_loses_key = true);
    let finish = run_upgrade(&server).0.unwrap();
    let Finish::RolledBack { why, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!((why.key.as_str(), why.get("selector")), ("azworkspace-upgrade-differs-key", Some("v1-ed25519-20261209")));
    // the server was up: it was asked once, not ten times
    assert_eq!(server.count("health"), 1 + 1 + 1);
}

/// An upgrade with a hook on every event of the app.
fn run_hooked(server: &Server, mut hook: impl FnMut(UpStep, &Event)) -> Outcome<Finish> {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    Upgrade::new(server, &target, &reach, &limits).run(&to_spec(), &mut |step, event| hook(step, event))
}

#[test]
fn a_server_that_needs_a_while_is_waited_for() {
    let server = Server::healthy();
    // after the start the server is not ready three times
    let finish = run_hooked(&server, |step, event| {
        if step == UpStep::Start && *event == Event::Done(StepState::Changed) {
            server.state.lock().unwrap().not_ready = 3;
        }
    })
    .unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }), "{finish:?}");
    // the baseline, three looks that find it not ready and one that finds it ready, the look at the end
    assert_eq!(server.count("health"), 1 + 3 + 1 + 1);
}

#[test]
fn a_server_that_never_gets_ready_is_asked_a_number_of_times_and_then_rolled_back() {
    let server = Server::healthy();
    let finish = run_hooked(&server, |step, event| {
        if step == UpStep::Start && *event == Event::Done(StepState::Changed) {
            server.state.lock().unwrap().not_ready = 1000;
        }
        if step == UpStep::Rollback && *event == Event::Started {
            server.state.lock().unwrap().not_ready = 0;
        }
    })
    .unwrap();
    let Finish::RolledBack { why, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-differs-ready");
    // the baseline, HEALTH_TRIES looks at the new server, and one look at the old one
    assert_eq!(server.count("health"), 1 + HEALTH_TRIES as usize + 1);
}

#[test]
fn a_rollback_that_fails_leaves_the_marker_and_says_that_mail_waits() {
    let server = Server::healthy().with(|s| {
        s.new_fails = true;
        s.rollback_fails = true;
    });
    let finish = run_upgrade(&server).0.unwrap();
    let Finish::RollbackFailed { why, rollback, backup, touched: true, paused: true } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-differs-service");
    assert_eq!(rollback.key, "azworkspace-upgrade-backup-count");
    assert_eq!(backup, "/var/backups/azlin/v1.2.0-v2.0.1");
    assert!(!finish.server_runs());
    assert!(!server.read(|s| !s.held));
    let marker = marker_of(&server).unwrap();
    assert_eq!((marker.stage, marker.backup.as_deref()), (Stage::Started, Some("/var/backups/azlin/v1.2.0-v2.0.1")));
    let lines = finish.lines();
    assert_eq!(lines[0].key, "azworkspace-upgrade-rollback-failed");
    assert_eq!(lines[1].get("backup"), Some("/var/backups/azlin/v1.2.0-v2.0.1"));
    assert_eq!(lines[2].key, "azworkspace-upgrade-paused");
}

#[test]
fn a_lost_connection_leaves_the_marker_and_the_upgrade_goes_on_from_where_it_stopped() {
    let server = Server::healthy().with(|s| s.lose_at = Some("backup"));
    let lost = run_upgrade(&server).0.unwrap_err();
    assert_eq!(lost.key, "azworkspace-ssh-unreachable");
    let marker = marker_of(&server).unwrap();
    assert_eq!((marker.stage, marker.from.as_str(), marker.to.as_str(), marker.backup), (Stage::Stopped, OLD, NEW, None));
    assert_eq!(marker.baseline.version, "stalwart 1.2.0");
    assert_eq!(marker.baseline.domains, ["example.org"]);
    assert!(!server.read(|s| !s.held));
    let (result, events) = resume_upgrade(&server);
    assert!(matches!(result.unwrap(), Finish::Upgraded { .. }));
    // the hold and the stop are not done again
    assert_eq!(started_steps(&events), [UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::Open]);
    assert_eq!((server.count("hold"), server.count("stop")), (1, 1));
    assert_eq!(server.read(|s| (s.link.clone(), !s.held, s.marker.is_none(), s.mails)), (NEW.to_string(), true, true, 42));
}

#[test]
fn a_start_that_ran_before_the_connection_broke_is_asked_again_and_not_skipped() {
    let server = Server::healthy().with(|s| s.lose_after = Some("start"));
    run_upgrade(&server).0.unwrap_err();
    assert_eq!(marker_of(&server).unwrap().stage, Stage::Started);
    let (result, events) = resume_upgrade(&server);
    assert!(matches!(result.unwrap(), Finish::Upgraded { .. }));
    assert_eq!(started_steps(&events), [UpStep::Start, UpStep::Health, UpStep::Open]);
}

#[test]
fn going_back_with_the_new_program_in_place_always_restores_the_copy() {
    // the marker says the new server was not started, but a restart of the computer starts it: the script does not trust that
    let server = Server::healthy().with(|s| s.lose_at = Some("start"));
    run_upgrade(&server).0.unwrap_err();
    assert_eq!(marker_of(&server).unwrap().stage, Stage::Replaced);
    let finish = go_back(&server).0.unwrap();
    assert!(matches!(&finish, Finish::RolledBack { kept, .. } if kept.contains("failed-")), "{finish:?}");
    assert_eq!(server.read(|s| (s.link.clone(), s.running, s.marker.is_none(), s.mails)), (OLD.to_string(), true, true, 42));
}

#[test]
fn going_back_before_the_program_was_replaced_leaves_the_data_where_it_is() {
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    assert_eq!(marker_of(&server).unwrap().stage, Stage::BackedUp);
    let finish = go_back(&server).0.unwrap();
    let Finish::RolledBack { why, kept, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!((why.key.as_str(), kept.as_str()), ("azworkspace-upgrade-by-user", ""));
    assert_eq!(server.read(|s| (s.link.clone(), s.running, !s.held, s.marker.is_none(), s.mails, s.kept.len())), (OLD.to_string(), true, true, true, 42, 0));
}

#[test]
fn going_back_after_the_new_server_started_puts_the_old_data_back() {
    let server = Server::healthy().with(|s| s.lose_after = Some("start"));
    run_upgrade(&server).0.unwrap_err();
    // the new server migrated the data
    assert_eq!(server.read(|s| s.data_format.clone()), NEW);
    let finish = go_back(&server).0.unwrap();
    let Finish::RolledBack { kept, .. } = &finish else { panic!("{finish:?}") };
    assert!(kept.contains("failed-"), "{kept}");
    assert_eq!(server.read(|s| (s.link.clone(), s.data_format.clone(), s.running, !s.held, s.marker.is_none(), s.mails)), (OLD.to_string(), OLD.to_string(), true, true, true, 42));
}

#[test]
fn a_rollback_that_was_interrupted_is_finished_and_not_turned_into_a_second_upgrade() {
    let server = Server::healthy().with(|s| {
        s.new_fails = true;
        s.lose_after = Some("rollback");
    });
    run_upgrade(&server).0.unwrap_err();
    assert!(marker_of(&server).unwrap().rolling_back);
    let (result, events) = resume_upgrade(&server);
    let finish = result.unwrap();
    let Finish::RolledBack { why, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-interrupted");
    assert_eq!(started_steps(&events), [UpStep::Rollback]);
    assert_eq!(server.read(|s| (s.link.clone(), s.running, !s.held, s.marker.is_none())), (OLD.to_string(), true, true, true));
}

#[test]
fn an_old_server_that_ran_again_is_stopped_and_copied_once_more() {
    // the connection breaks at the download, then the computer starts again and mail comes in. The server may run when the user
    // presses "Continue", or be stopped again and only its files tell
    for (running, newer) in [(true, false), (false, true), (true, true)] {
        let server = Server::healthy().with(|s| s.lose_at = Some("download"));
        run_upgrade(&server).0.unwrap_err();
        server.with_state(|s| {
            assert_eq!((s.marker.as_ref().unwrap().stage.as_str(), s.running, s.backup.as_ref().unwrap().2), ("backed-up", false, 42));
            (s.running, s.newer) = (running, newer);
            s.mails += 5;
            // and the new release does not work, so the copy is needed
            s.new_loses_key = true;
        });
        assert!(matches!(resume_upgrade(&server).0.unwrap(), Finish::RolledBack { .. }));
        assert_eq!((server.count("stop"), server.count("backup")), (2, 2));
        assert_eq!(server.read(|s| s.mails), 47, "no mail is lost");
    }
}

#[test]
fn a_step_that_could_not_begin_takes_nothing_back() {
    // another script of the upgrade still works, or the server has no memory for the lock: the press ends, with its words
    for (code, error, key) in [(34, "AZ-ERROR=busy\n", "azworkspace-upgrade-busy-server"), (36, "AZ-ERROR=lock\n", "azworkspace-upgrade-lock")] {
        let server = Server::healthy().with(|s| s.fail_at = Some(("backup", code, error)));
        assert_eq!(run_upgrade(&server).0.unwrap_err().key, key);
        assert_eq!((server.count("rollback"), marker_of(&server).unwrap().stage), (0, Stage::Stopped));
        // the next press goes on
        assert!(matches!(resume_upgrade(&server).0.unwrap(), Finish::Upgraded { .. }));
        // and the way back is no failed way back
        let server = Server::healthy().with(|s| s.lose_after = Some("start"));
        run_upgrade(&server).0.unwrap_err();
        server.with_state(|s| s.fail_at = Some(("rollback", code, error)));
        assert_eq!(go_back(&server).0.unwrap_err().key, key);
        assert!(matches!(go_back(&server).0.unwrap(), Finish::RolledBack { .. }));
    }
}

#[test]
fn a_way_back_that_was_refused_says_what_to_put_right_and_works_after_that() {
    for (code, error, key) in [
        (39, "AZ-ERROR=no-room:900:100\n", "azworkspace-upgrade-space"),
        (38, "AZ-ERROR=place:/var/lib/stalwart\n", "azworkspace-upgrade-place"),
        (35, "AZ-ERROR=no-copy:/x\n", "azworkspace-upgrade-no-copy"),
        (32, "AZ-ERROR=no-old-program\n", "azworkspace-upgrade-no-old-program"),
    ] {
        let server = Server::healthy().with(|s| {
            s.new_loses_key = true;
            s.fail_at = Some(("rollback", code, error));
        });
        let finish = run_upgrade(&server).0.unwrap();
        let Finish::RollbackFailed { rollback, touched: false, .. } = &finish else { panic!("{finish:?}") };
        assert_eq!((rollback.key.as_str(), finish.lines()[0].key.as_str()), (key, "azworkspace-upgrade-rollback-refused"));
        assert!(marker_of(&server).is_some() && !server.read(|s| !s.held));
        assert!(matches!(go_back(&server).0.unwrap(), Finish::RolledBack { .. }));
    }
    // the same code of another step is a failure of that step
    let server = Server::healthy().with(|s| s.fail_at = Some(("backup", 38, "AZ-ERROR=place:/var/lib/stalwart\n")));
    assert!(matches!(run_upgrade(&server).0.unwrap(), Finish::RolledBack { .. }));
}

#[test]
fn a_second_computer_that_goes_on_at_the_same_time_takes_nothing_from_the_first() {
    // both looked at the same unfinished upgrade; the first one was quicker, and the new server runs
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    let marker = marker_of(&server).unwrap();
    server.with_state(|s| s.running = true);
    let pre = parse_preflight(&server.run(&target(), "# azlin-upgrade:preflight\n", Duration::from_secs(1)).unwrap().stdout).unwrap();
    assert!(matches!(resume_upgrade(&server).0.unwrap(), Finish::Upgraded { .. }));
    server.with_state(|s| s.log.clear());
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let late = Upgrade::new(&server, &target, &reach, &limits).drive(&to_spec(), &marker, Some(Stage::Held), &pre, Around::default(), &mut |_, _| {});
    assert_eq!(late.unwrap_err().key, "azworkspace-upgrade-meanwhile");
    assert!(server.read(|s| s.running && s.link == NEW), "the server of the first one runs on");
    assert_eq!(server.count("rollback"), 0);
    // both went on from the copy: the first one replaced the program, or started it as well, before the second one asked
    for stage in ["replaced", "started"] {
        let server = Server::healthy().with(|s| s.lose_at = Some("download"));
        run_upgrade(&server).0.unwrap_err();
        let marker = marker_of(&server).unwrap();
        let pre = parse_preflight(&server.run(&target, "# azlin-upgrade:preflight\n", Duration::from_secs(1)).unwrap().stdout).unwrap();
        server.with_state(|s| s.lose_after = Some("start"));
        resume_upgrade(&server).0.unwrap_err();
        server.with_state(|s| {
            s.set_stage(stage);
            s.mails += 5;
        });
        let late = Upgrade::new(&server, &target, &reach, &limits).drive(&to_spec(), &marker, Some(Stage::BackedUp), &pre, Around::default(), &mut |_, _| {});
        assert_eq!(late.unwrap_err().key, "azworkspace-upgrade-meanwhile", "{stage}");
        assert_eq!((server.count("rollback"), server.read(|s| (s.link.clone(), s.mails))), (0, (NEW.to_string(), 47)), "{stage}: nothing is taken back");
    }
    // two first presses: the second one stops before it writes anything
    let server = Server::healthy();
    let early = parse_preflight(&server.run(&target, "# azlin-upgrade:preflight\n", Duration::from_secs(1)).unwrap().stdout).unwrap();
    assert!(matches!(run_upgrade(&server).0.unwrap(), Finish::Upgraded { .. }));
    let late = Upgrade::new(&server, &target, &reach, &limits).drive(&to_spec(), &marker, None, &early, Around::default(), &mut |_, _| {});
    assert_eq!(late.unwrap_err().key, "azworkspace-upgrade-meanwhile");
    assert!(marker_of(&server).is_none() && server.read(|s| s.running && !s.held));
}

#[test]
fn an_old_server_that_does_not_name_its_domains_does_not_make_an_empty_baseline() {
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    // the old server is in use again; the question for its domains is not answered, and the new one has lost a key
    server.with_state(|s| (s.running, s.old_says_nothing, s.new_loses_key) = (true, true, true));
    let Finish::RolledBack { why, .. } = resume_upgrade(&server).0.unwrap() else { panic!("the loss is seen") };
    assert_eq!(why.key, "azworkspace-upgrade-differs-key");
}

#[test]
fn an_old_server_that_changed_since_is_put_back_and_the_difference_is_told() {
    // a signing key was changed after the first press: the old server runs again without it
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    server.with_state(|s| s.old_lost_key = true);
    let finish = go_back(&server).0.unwrap();
    assert!(matches!(finish, Finish::RolledBack { .. }), "it runs, in the right version: {finish:?}");
    assert_eq!(finish.differences().iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["azworkspace-upgrade-differs-key"]);
    assert_eq!(server.read(|s| (!s.held, s.marker.is_none())), (true, true));
    // it was in use when the user goes on: what it is like now is the new baseline
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    server.with_state(|s| (s.old_lost_key, s.new_loses_key, s.running) = (true, true, true));
    let finish = resume_upgrade(&server).0.unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }) && finish.differences().is_empty(), "{finish:?}");
}

#[test]
fn data_the_upgrade_cannot_copy_is_refused_before_anything_is_stopped() {
    let server = Server::healthy().with(|s| s.place = "/var/lib/stalwart/data".to_string());
    let error = run_upgrade(&server).0.unwrap_err();
    assert_eq!((error.key.as_str(), error.get("what")), ("azworkspace-upgrade-place", Some("/var/lib/stalwart/data")));
    assert_eq!((server.count("hold"), server.count("stop")), (0, 0));
}

#[test]
fn a_disk_that_fills_is_told_and_is_no_reason_to_go_back() {
    let server = Server::healthy().with(|s| s.disk = 97);
    let finish = run_upgrade(&server).0.unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }));
    assert_eq!(finish.differences().iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["azworkspace-upgrade-differs-disk"]);
}

#[test]
fn a_second_copy_is_made_only_when_there_is_room_for_it() {
    let server = Server::healthy().with(|s| s.lose_at = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    server.with_state(|s| (s.running, s.free_kb) = (true, 1000));
    assert_eq!(resume_upgrade(&server).0.unwrap_err().key, "azworkspace-upgrade-space");
    assert_eq!((server.count("stop"), server.count("backup")), (1, 1), "nothing was stopped or copied");
    assert!(matches!(go_back(&server).0.unwrap(), Finish::RolledBack { .. }), "the way back needs no room");
    assert_eq!(server.read(|s| (s.mails, s.kept.len())), (42, 0));
}

#[test]
fn a_replace_whose_answer_was_lost_is_not_done_again_and_no_second_copy_is_made() {
    let server = Server::healthy().with(|s| s.lose_after = Some("download"));
    run_upgrade(&server).0.unwrap_err();
    // the computer starts again: the link names the new release, so the new program runs and changes the data
    server.with_state(|s| {
        assert_eq!((s.marker.as_ref().unwrap().stage.as_str(), s.link.as_str()), ("backed-up", NEW));
        (s.running, s.newer) = (true, true);
        s.data_format = NEW.to_string();
    });
    assert!(matches!(resume_upgrade(&server).0.unwrap(), Finish::Upgraded { .. }));
    assert_eq!((server.count("backup"), server.count("download")), (1, 1));
    assert_eq!(server.read(|s| s.backup.as_ref().unwrap().1.clone()), OLD, "the copy is the data of the old release");
}

#[test]
fn a_start_whose_answer_was_lost_is_judged_like_the_first_one_as_long_as_nobody_got_in() {
    let server = Server::healthy().with(|s| (s.lose_after, s.people) = (Some("start"), true));
    run_upgrade(&server).0.unwrap_err();
    server.with_state(|s| s.new_loses_key = true);
    let finish = resume_upgrade(&server).0.unwrap();
    assert!(matches!(finish, Finish::RolledBack { since: None, .. }), "{finish:?}");
    assert_eq!(server.read(|s| (s.mails, s.accepted)), (42, 0));
}

/// The upgrade is open, and the look from outside got no answer: people use the new version for a day.
fn in_use(server: Server) -> Server {
    server.with_state(|s| s.lose_after = Some("open"));
    run_upgrade(&server).0.unwrap_err();
    server.with_state(|s| s.mails += 100);
    server
}

#[test]
fn a_new_server_that_people_use_is_never_taken_back_by_the_app() {
    // it is well: the person says when the way back may go
    let server = in_use(Server::healthy());
    let finish = resume_upgrade(&server).0.unwrap();
    let Finish::Undecided { found: InUse::Well, since: 1_700_000_100, .. } = &finish else { panic!("{finish:?}") };
    assert!(marker_of(&server).unwrap().is_open());
    assert!(finish.lines().iter().any(|w| w.key == "azworkspace-upgrade-mail-since" && w.get("time") == Some("2023-11-14 22:15 UTC")), "{:?}", finish.lines());
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let kept = Upgrade::new(&server, &target, &reach, &limits).keep(&to_spec(), &mut |_, _| {}).unwrap();
    assert!(matches!(kept, Finish::Upgraded { .. }) && marker_of(&server).is_none());
    assert_eq!((server.count("rollback"), server.read(|s| s.mails)), (0, 142));
    // it stopped: nothing is put back by itself, and the person goes back
    let server = in_use(Server::healthy());
    server.with_state(|s| (s.new_fails, s.running) = (true, false));
    let finish = resume_upgrade(&server).0.unwrap();
    let Finish::Undecided { found: InUse::Down(why), backup, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!((why.key.as_str(), backup.as_str()), ("azworkspace-upgrade-differs-service", "/var/backups/azlin/v1.2.0-v2.0.1"));
    assert!(!finish.server_runs() && marker_of(&server).is_some());
    assert_eq!((server.count("rollback"), server.read(|s| s.mails)), (0, 142));
    let finish = go_back(&server).0.unwrap();
    assert!(matches!(&finish, Finish::RolledBack { kept, since: Some(_), .. } if kept.contains("failed-")), "{finish:?}");
    assert!(finish.lines().iter().any(|w| w.key == "azworkspace-upgrade-mail-kept"), "the page says which mail is no longer in the mailboxes");
}

#[test]
fn nobody_keeps_a_version_that_nobody_has_used() {
    let server = Server::healthy().with(|s| s.lose_at = Some("start"));
    run_upgrade(&server).0.unwrap_err();
    let (target, reach, limits) = (target(), answers(), Limits::default());
    assert_eq!(Upgrade::new(&server, &target, &reach, &limits).keep(&to_spec(), &mut |_, _| {}).unwrap_err().key, "azworkspace-upgrade-not-open");
    assert!(marker_of(&server).is_some());
}

#[test]
fn there_is_nothing_to_continue_or_to_go_back_from_when_no_upgrade_was_begun() {
    let server = Server::healthy();
    assert_eq!(resume_upgrade(&server).0.unwrap_err().key, "azworkspace-upgrade-nothing-to-continue");
    assert_eq!(go_back(&server).0.unwrap_err().key, "azworkspace-upgrade-nothing-to-continue");
    assert_eq!(server.read(|s| s.log.clone()), ["show", "show"]);
}

#[test]
fn a_connection_that_is_lost_before_anything_was_changed_says_so_and_changes_nothing() {
    let server = Server::healthy().with(|s| s.lose_at = Some("preflight"));
    assert_eq!(run_upgrade(&server).0.unwrap_err().key, "azworkspace-ssh-unreachable");
    assert_eq!(server.read(|s| (s.marker.is_none(), !s.held, s.running)), (true, true, true));
}

#[test]
fn the_baseline_is_what_the_server_showed_and_the_comparison_names_what_is_worse() {
    let limits = Limits::default();
    let server = Server::healthy();
    let text = server.state.lock().unwrap().health_text();
    let report = parse_health(&text, &limits);
    let baseline = Baseline::of(&report);
    assert_eq!((baseline.version.as_str(), baseline.domains.clone()), ("stalwart 1.2.0", vec!["example.org".to_string()]));
    assert_eq!(baseline.ports, [25, 80, 443, 465, 587, 993]);
    assert_eq!(baseline.keys.len(), 2);
    assert!(baseline.problems(&report, "v1.2.0").is_empty());

    let keys = |problems: &[Words]| problems.iter().map(|w| w.key.clone()).collect::<Vec<_>>();
    let mut worse = report.clone();
    worse.listening.retain(|(port, _)| *port != 587);
    worse.domains.clear();
    worse.keys.truncate(1);
    worse.disk_used_pct = Some(97);
    assert_eq!(
        keys(&baseline.problems(&worse, "v1.2.9")),
        ["azworkspace-upgrade-differs-port", "azworkspace-upgrade-differs-domain", "azworkspace-upgrade-differs-key", "azworkspace-upgrade-differs-version", "azworkspace-upgrade-differs-disk"]
    );
    let mut stopped = report.clone();
    stopped.service = "inactive".to_string();
    assert_eq!(keys(&baseline.problems(&stopped, "v1.2.0")), ["azworkspace-upgrade-differs-service"]);
    let mut starting = report;
    starting.ready = 503;
    let problems = baseline.problems(&starting, "v1.2.0");
    assert_eq!((problems[0].key.as_str(), problems[0].get("code")), ("azworkspace-upgrade-differs-ready", Some("503")));
}

#[test]
fn a_release_folder_name_is_read_back_into_the_release_and_nothing_else_is_taken() {
    let release = release_of_dir(OLD).unwrap();
    assert_eq!((release.stalwart.as_str(), release.cli.as_str()), ("v1.2.0", "v2.0.1"));
    assert_eq!(dir_of(&release), OLD);
    for bad in ["", "v1.2.0", "v1.2.0-2.0.1", "v1.2-v2.0.1", "v1.2.0-v2.0.1/../x", "x-v1.2.0-v2.0.1", "v1.2.0-v2.0.1; rm"] {
        assert!(release_of_dir(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn the_room_needed_counts_two_copies_and_is_per_file_system() {
    let mut pre = Preflight {
        running: true,
        newer: false,
        place: None,
        arch: "x86_64".to_string(),
        current: OLD.to_string(),
        data_kb: 1_000_000,
        conf_kb: 1000,
        bin_kb: 200_000,
        free_backup_kb: 10_000_000,
        free_opt_kb: 10_000_000,
        same_fs: true,
        hold: Hold::Works,
        marker: None,
    };
    let (backup, opt) = pre.needed_kb();
    assert_eq!((backup, opt), (2 * 1_001_000 + SPACE_MARGIN_KB, 2 * 200_000 + SPACE_MARGIN_KB));
    assert!(pre.space_problem().is_none());
    // one file system: both copies have to fit there
    pre.free_backup_kb = backup + opt - 1;
    assert_eq!(pre.space_problem().unwrap().key, "azworkspace-upgrade-space");
    // two file systems: each has its own
    pre.same_fs = false;
    assert!(pre.space_problem().is_none());
    pre.free_opt_kb = opt - 1;
    let words = pre.space_problem().unwrap();
    assert_eq!(words.get("need_mb"), Some((opt / 1024).to_string().as_str()));
    pre.free_opt_kb = opt;
    pre.free_backup_kb = backup - 1;
    assert!(pre.space_problem().is_some());
}

#[test]
fn a_marker_that_is_not_whole_is_unreadable_and_a_server_without_one_has_none() {
    let limits = Limits::default();
    assert_eq!(parse_marker("AZ-STATE=unchanged\n").unwrap(), None);
    let whole = "M_AZ-UPGRADE=in-progress\nM_FROM=v1.2.0-v2.0.1\nM_TO=v1.4.0-v2.0.1\nM_STAGE=backed-up\nM_STARTED=1700000000\nM_BASELINE={\"version\":\"x\",\"ports\":[25],\"domains\":[\"example.org\"],\"keys\":[]}\nM_BACKUP=/var/backups/azlin/v1.2.0-v2.0.1\n";
    let marker = parse_marker(whole).unwrap().unwrap();
    assert_eq!((marker.stage, marker.opened, marker.started, marker.rolling_back), (Stage::BackedUp, None, 1_700_000_000, false));
    assert!(!marker.data_may_have_changed());
    for broken in [
        whole.replace("backed-up", "dancing"),
        whole.replace("v1.4.0-v2.0.1", "../../etc"),
        whole.replace("M_BASELINE={", "M_BASELINE=not json {"),
    ] {
        assert_eq!(parse_marker(&broken).unwrap_err().key, "azworkspace-upgrade-marker-unreadable");
    }
}

#[test]
fn the_stages_are_in_the_order_of_the_steps_and_have_names_that_read_back() {
    let all = [Stage::Held, Stage::Stopped, Stage::BackedUp, Stage::Replaced, Stage::Started, Stage::Opened];
    assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
    for stage in all {
        assert_eq!(Stage::from_name(stage.name()), Some(stage));
    }
    assert_eq!(Stage::from_name("rolling-back"), None);
}

#[test]
fn no_script_of_an_upgrade_holds_a_secret_and_every_one_names_the_state_file_it_uses() {
    let server = Server::healthy().with(|s| s.new_fails = true);
    run_upgrade(&server).0.unwrap();
    let scripts = server.read(|s| s.scripts.clone());
    assert!(scripts.len() > 8);
    for script in &scripts {
        // the shape of a secret the server makes is 48 hexadecimal digits; the only long runs are the public hashes of the files
        let text = crate::stalwart_files::pinned().iter().fold(script.clone(), |text, file| text.replace(&file.sha256, "the hash of a file"));
        assert_eq!(redact_hex_runs(&text), text);
        assert!(!script.contains("STALWART_PASSWORD="), "a script names the secret");
    }
}

#[test]
fn the_marker_says_it_before_the_new_server_starts_and_before_anybody_gets_in() {
    let start = Upgrade::script(START, &[]);
    assert!(start.find("STAGE=started").unwrap() < start.find("systemctl restart").unwrap());
    let open = Upgrade::script(OPEN, &[]);
    assert!(open.find("STAGE=opened").unwrap() < open.rfind("hold_off").unwrap());
    // the old server lets nobody in before its program and its data are back
    let back = Upgrade::script(ROLLBACK, &[("FROM", "'a'"), ("TO", "'b'"), ("RESTORE", "1"), ("ASKER", "app")]);
    assert!(back.find("ln -sfn \"$OLD\"").unwrap() < back.rfind("hold_off").unwrap());
    // and the lines of the marker are on the disk before a server runs that can take mail
    assert!(start.contains("\nsync\n") && start.rfind("\nsync\n").unwrap() < start.find("systemctl restart").unwrap());
    assert!(open.rfind("hold_off").unwrap() < open.rfind("\nsync\n").unwrap() && open.rfind("\nsync\n").unwrap() < open.find("systemctl set-property").unwrap());
    assert!(back.rfind("hold_off").unwrap() < back.rfind("\nsync\n").unwrap() && back.rfind("\nsync\n").unwrap() < back.rfind("systemctl start").unwrap());
}

#[test]
fn a_release_without_a_checked_file_is_refused_before_anything_is_stopped() {
    let server = Server::healthy();
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let newer = Spec::new("example.org", Release { stalwart: "v1.9.9".to_string(), cli: "v2.0.1".to_string() }, &limits).unwrap();
    let error = Upgrade::new(&server, &target, &reach, &limits).run(&newer, &mut |_, _| {}).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("version")), ("azworkspace-install-not-checked", Some("v1.9.9")));
    assert_eq!((server.count("hold"), server.count("stop"), server.count("download")), (0, 0, 0));
}

#[test]
fn nothing_the_user_owns_is_deleted_by_an_upgrade() {
    // the backup is moved aside, the data of a failed try is moved to a folder of its own
    let backup = Upgrade::script(BACKUP, &[("FROM", "'v1.2.0-v2.0.1'")]);
    let deletes = |text: &str| text.lines().filter(|l| l.contains("rm ") && !l.contains("rm -rf \"$T\"")).map(|l| l.trim().to_string()).collect::<Vec<_>>();
    // a copy that was not finished is the only thing any of them deletes, besides its own lock: before the copy, and when it breaks off
    let unfinished = "$SUDO rm -rf \"$B.partial\"";
    assert_eq!(deletes(&backup), ["$SUDO rm -rf \"$2.azlin-partial\"", unfinished, unfinished]);
    assert!(backup.contains("mv \"$B\" \"$B-$(date +%s)\""));
    let rollback = Upgrade::script(ROLLBACK, &[("FROM", "'a'"), ("TO", "'b'"), ("RESTORE", "1")]);
    assert_eq!(deletes(&rollback), ["$SUDO rm -rf \"$2.azlin-partial\"", "$SUDO rm -rf /var/lib/stalwart.azlin-partial /etc/stalwart.azlin-partial", unfinished]);
    // and the old program stays in its folder: the replace step only flips the link
    let replace = replace_script(&to_spec(), "x86_64-unknown-linux-musl", &Upgrade::script(MAY_REPLACE, &[])).unwrap().script;
    assert!(replace.contains("\nREPLACE=1\n"), "the upgrade may take the place of the old release");
    assert!(replace.contains("ln -sfn \"$DIR\" /opt/stalwart/bin"));
    for script in [&Upgrade::script(STOP, &[]), &Upgrade::script(SHOW, &[]), &Upgrade::script(PREFLIGHT, &[])] {
        assert!(deletes(script).iter().all(|l| l.contains(".azlin-partial")), "{:?}", deletes(script));
    }
}

#[test]
fn every_step_has_a_name_and_its_own_words() {
    for step in [UpStep::Preflight, UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::Open, UpStep::Rollback] {
        assert!(step.words().key.starts_with("azworkspace-upgrade-step-"));
        assert!(!step.name().is_empty());
    }
}

// ---- mail is tried before and after ----

fn with_mail(server: &Server, act: impl FnOnce(&Upgrade, &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish>) -> (Outcome<Finish>, Events) {
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let check = MailCheck { ssh: server, target: &target, reach: &reach, names: &GoodNames, domain: "example.org", mail_host: "mail.example.org", accounts: &[], mailboxes: 3, between: Duration::ZERO, limits: &limits };
    let upgrade = Upgrade::new(server, &target, &reach, &limits).with_mail(check);
    let mut events = Vec::new();
    let result = act(&upgrade, &mut |step, event| events.push((step, event.clone())));
    (result, events)
}

#[test]
fn mail_is_tried_before_the_first_change_and_before_port_25_opens() {
    let server = Server::healthy();
    let (result, events) = with_mail(&server, |up, on| up.run(&to_spec(), on));
    let finish = result.unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }), "{finish:?}");
    assert_eq!(
        started_steps(&events),
        [UpStep::Preflight, UpStep::MailBefore, UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::MailAfter, UpStep::Open, UpStep::Outside]
    );
    let mail = finish.mail().unwrap();
    assert!(mail.before.as_ref().unwrap().works() && mail.after.as_ref().unwrap().works() && mail.silent.is_some() && mail.left.is_none());
    assert!(server.read(|s| s.testers.is_empty() && !s.held), "no test mailbox stays");
    assert_eq!(server.count("mail-begin"), 1, "the mailboxes of before sign in after it");
}

#[test]
fn mail_that_worked_and_does_not_any_more_brings_the_old_version_back() {
    for (sick, key) in [
        (Sick::Certificate, "azworkspace-mailcheck-sign-certificate"),
        (Sick::SignIn, "azworkspace-mailcheck-sign-refused"),
        (Sick::Closed, "azworkspace-mailcheck-sign-closed"),
        (Sick::Stranger, "azworkspace-mailcheck-stranger-bad"),
    ] {
        let server = Server::healthy().with(|s| s.new_sick = sick);
        let (result, events) = with_mail(&server, |up, on| up.run(&to_spec(), on));
        let finish = result.unwrap();
        let Finish::RolledBack { why, kept, .. } = &finish else { panic!("{sick:?} {finish:?}") };
        assert_eq!((why.key.as_str(), kept.is_empty()), (key, false));
        assert!(events.iter().any(|(s, e)| *s == UpStep::MailAfter && matches!(e, Event::Failed(_))));
        assert!(server.read(|s| s.link == OLD && s.running && !s.held && s.mails == 42 && s.testers.is_empty() && s.marker.is_none()), "{sick:?}");
    }
}

#[test]
fn mail_that_was_broken_before_is_not_blamed_on_the_update() {
    let server = Server::healthy().with(|s| (s.old_sick, s.new_sick) = (Sick::Arrival, Sick::Arrival));
    let finish = with_mail(&server, |up, on| up.run(&to_spec(), on)).0.unwrap();
    let Finish::Upgraded { mail, .. } = &finish else { panic!("{finish:?}") };
    assert!(!mail.before.as_ref().unwrap().works() && !mail.after.as_ref().unwrap().works());
    assert_eq!(mail.verdict, Verdict::Same);
}

#[test]
fn what_worked_is_kept_on_the_server_for_a_press_that_goes_on_later() {
    let server = Server::healthy().with(|s| (s.lose_at, s.new_sick) = (Some("start"), Sick::Certificate));
    assert!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.is_err());
    assert!(!marker_of(&server).unwrap().baseline.mail.is_empty());
    let finish = with_mail(&server, |up, on| up.resume(&to_spec(), on)).0.unwrap();
    let Finish::RolledBack { mail, .. } = &finish else { panic!("{finish:?}") };
    assert!(mail.before.is_none(), "this press did not ask before");
    assert!(server.read(|s| s.link == OLD && s.testers.is_empty()));
}

#[path = "mail_hold_test.rs"]
mod mail_hold_test;

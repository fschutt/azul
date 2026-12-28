//! The mail server of a sample run, as far as the upgrade is concerned. It keeps what the scripts of
//! `azworkspace_core::upgrade_run` change: the program that runs, the data, the marker file, the
//! copy, the firewall. A scene or a test says how it goes wrong ([`Trouble`]); nothing leaves this
//! computer.
//!
//! The server answers the scripts of the upgrade (they start with `# azlin-upgrade:`) and the
//! script that fetches the new program. Everything else is the sample server's own
//! (`ws_fakes::SampleSsh`): it asks this server which version runs and whether it runs at all.

use std::sync::Mutex;

use azworkspace_core::{
    mail_check_fake::Sick,
    ssh::Output,
    upgrade_run::Baseline,
    words::{Outcome, Words},
};

/// The folder name of the release the sample server runs: the version of `ws_fakes::sample_facts`.
pub(crate) const OLD: &str = "v1.2.4-v2.0.1";

/// The folder name of the release the upgrade goes to: the one this app has checked files for.
pub(crate) const NEW: &str = "v1.4.0-v2.0.1";

/// The version that runs, as the sample server prints it.
const OLD_VERSION: &str = "1.2.4";

/// The size of the data and of the program on the sample server, in kilobytes.
const DATA_KB: u64 = 412_000;
const BIN_KB: u64 = 180_000;

/// What goes wrong on the sample server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// Nothing: the upgrade works.
    #[default]
    None,
    /// There is not enough room for the copies.
    NoSpace,
    /// The new version does not start: the app goes back by itself.
    NewDoesNotStart,
    /// The new version runs, and nobody can sign in over TLS: the app goes back by itself.
    NewLosesMail,
    /// The new version does not start and the old one cannot be put back.
    RollbackFails,
    /// The connection breaks after the copy was made.
    LoseAfterBackup,
    /// An upgrade was begun in an earlier run and not ended: the marker is on the server.
    Unfinished,
    /// The scripts of the upgrade get no answer: the server cannot be reached.
    Unreachable,
}

/// The marker file of the server.
#[derive(Clone, Debug, Default)]
struct File {
    stage: String,
    from: String,
    to: String,
    held: String,
    backup: Option<String>,
    rollback: bool,
    baseline: String,
}

/// What the server holds.
#[derive(Debug)]
struct State {
    trouble: Trouble,
    /// The folder name of the release the link `/opt/stalwart/bin` points to.
    link: String,
    running: bool,
    marker: Option<File>,
    /// `(link, data format)` of the copy.
    backup: Option<(String, String)>,
    data_format: String,
    port25_open: bool,
    /// The folders of the data of failed tries.
    kept: Vec<String>,
    /// The scripts that ran, by tag.
    log: Vec<String>,
    /// The connection was already lost once.
    lost: bool,
}

/// The sample server of the upgrade.
#[derive(Debug)]
pub(crate) struct UpgradeServer {
    state: Mutex<State>,
}

impl Default for UpgradeServer {
    fn default() -> UpgradeServer {
        UpgradeServer::new(Trouble::None)
    }
}

/// The value of `NAME='value'` in a script.
fn quoted(script: &str, name: &str) -> String {
    script.lines().find_map(|line| line.strip_prefix(&format!("{name}="))).map(|value| value.trim_matches('\'').to_string()).unwrap_or_default()
}

/// What a script is: the tag of its first line, or the fetch of the program.
fn tag_of(script: &str) -> Option<&str> {
    if let Some(name) = script.lines().next().and_then(|line| line.strip_prefix("# azlin-upgrade:")) {
        return Some(name.trim());
    }
    script.contains("DIR=\"/opt/stalwart/releases/").then_some("download")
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
            "M_AZ-UPGRADE=in-progress\nM_FROM={}\nM_TO={}\nM_STAGE={}\nM_HELD={}\nM_STARTED=1700000000\nM_BASELINE={}\n",
            file.from, file.to, file.stage, file.held, file.baseline
        );
        if let Some(backup) = &file.backup {
            text.push_str(&format!("M_BACKUP={backup}\n"));
        }
        if file.rollback {
            text.push_str("M_ROLLBACK=1\n");
        }
        text
    }

    fn set_stage(&mut self, name: &str) {
        if let Some(file) = &mut self.marker {
            file.stage = name.to_string();
        }
    }

    fn free_kb(&self) -> u64 {
        if self.trouble == Trouble::NoSpace {
            1_200_000
        } else {
            50_000_000
        }
    }

    /// What the script `tag` does and prints.
    fn answer(&mut self, tag: &str, script: &str) -> Outcome<Output> {
        self.log.push(tag.to_string());
        match tag {
            "show" => ok(&format!("{}AZ-STATE=unchanged\n", self.marker_lines())),
            "preflight" => {
                let free = self.free_kb();
                ok(&format!(
                    "ARCH=x86_64\nCURRENT={}\nDATA_KB={DATA_KB}\nCONF_KB=20\nBIN_KB={BIN_KB}\nFREE_BACKUP_KB={free}\nFREE_OPT_KB={free}\nSAME_FS=1\nFIREWALL=ufw\nSERVICE={}\nNEWER=0\n{}AZ-STATE=unchanged\n",
                    self.link,
                    if self.running { "active" } else { "inactive" },
                    self.marker_lines()
                ))
            }
            "hold" => {
                if self.marker.is_some() {
                    return ok("AZ-STATE=unchanged\n");
                }
                // the values the script writes: the quoted words of its printf line
                let line = script.lines().find(|l| l.starts_with("printf 'AZ-UPGRADE")).unwrap_or("");
                let pieces: Vec<&str> = line.split('\'').collect();
                let word = |at: usize| pieces.get(at).copied().unwrap_or("").to_string();
                self.marker = Some(File { stage: "held".to_string(), from: word(3), to: word(5), held: "ufw".to_string(), backup: None, rollback: false, baseline: word(7) });
                self.port25_open = false;
                ok("AZ-STATE=changed\n")
            }
            "stop" => {
                self.running = false;
                self.set_stage("stopped");
                ok("AZ-STATE=changed\n")
            }
            "backup" => {
                self.backup = Some((self.link.clone(), self.data_format.clone()));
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
                self.link = format!("{}-{}", quoted(script, "VER"), quoted(script, "CLI_VER"));
                ok(&format!("VERSION=stalwart {}\nAZ-STATE=changed\n", self.version()))
            }
            "stage" => {
                let name = script.rsplit("/STAGE=").next().and_then(|rest| rest.split('/').next()).unwrap_or("").to_string();
                self.set_stage(&name);
                ok("AZ-STATE=changed\n")
            }
            "start" => {
                self.set_stage("started");
                let broken = matches!(self.trouble, Trouble::NewDoesNotStart | Trouble::RollbackFails) && self.link != OLD;
                self.running = !broken;
                if !broken {
                    // the server migrates the data to its own format
                    self.data_format = self.link.clone();
                }
                ok("AZ-STATE=changed\n")
            }
            "rollback" => {
                if self.trouble == Trouble::RollbackFails {
                    return failed(33, "AZ-ERROR=backup-count\n");
                }
                if let Some(file) = &mut self.marker {
                    file.rollback = true;
                }
                let restore = script.lines().any(|line| line == "RESTORE=1");
                let (backup_link, backup_format) = self.backup.clone().unwrap_or_else(|| (OLD.to_string(), OLD.to_string()));
                self.link = backup_link;
                let mut text = String::new();
                if restore {
                    let kept = format!("/var/backups/azlin/failed-{NEW}-1700000000");
                    self.kept.push(kept.clone());
                    self.data_format = backup_format;
                    text.push_str(&format!("KEPT={kept}\n"));
                }
                self.running = true;
                text.push_str("AZ-STATE=changed\n");
                ok(&text)
            }
            "open" => {
                self.port25_open = true;
                self.marker = None;
                ok("AZ-STATE=changed\n")
            }
            _ => failed(99, "a script the sample server does not know\n"),
        }
    }

    /// The version that runs, as `1.2.4`.
    fn version(&self) -> String {
        self.link.split_once('-').map(|(version, _)| version.trim_start_matches('v').to_string()).unwrap_or_default()
    }
}

impl UpgradeServer {
    /// A server that runs the old release, and goes wrong the way `trouble` says.
    pub(crate) fn new(trouble: Trouble) -> UpgradeServer {
        let mut state = State {
            trouble,
            link: OLD.to_string(),
            running: true,
            marker: None,
            backup: None,
            data_format: OLD.to_string(),
            port25_open: true,
            kept: Vec::new(),
            log: Vec::new(),
            lost: false,
        };
        if trouble == Trouble::Unfinished {
            // the connection broke after the copy: the marker says so, the server is stopped, port 25 is held
            let baseline = Baseline {
                version: OLD_VERSION.to_string(),
                ports: vec![25, 80, 143, 443, 465, 587, 993, 4190, 8080],
                domains: vec!["example.org".to_string()],
                keys: Vec::new(),
                mail: Vec::new(),
            };
            state.marker = Some(File {
                stage: "backed-up".to_string(),
                from: OLD.to_string(),
                to: NEW.to_string(),
                held: "ufw".to_string(),
                backup: Some(format!("/var/backups/azlin/{OLD}")),
                rollback: false,
                baseline: serde_json::to_string(&baseline).unwrap_or_default(),
            });
            state.backup = Some((OLD.to_string(), OLD.to_string()));
            state.running = false;
            state.port25_open = false;
        }
        UpgradeServer { state: Mutex::new(state) }
    }

    fn with<T>(&self, read: impl FnOnce(&mut State) -> T) -> T {
        match self.state.lock() {
            Ok(mut state) => read(&mut state),
            Err(poisoned) => read(&mut poisoned.into_inner()),
        }
    }

    /// What the script says on this server (`host` is the address it was sent to); `None` when it is
    /// not a script of the upgrade.
    pub(crate) fn answer(&self, host: &str, script: &str) -> Option<Outcome<Output>> {
        let tag = tag_of(script)?;
        Some(self.with(|state| {
            if state.trouble == Trouble::Unreachable {
                return Err(Words::new("azworkspace-ssh-unreachable").arg("host", host));
            }
            let answer = state.answer(tag, script);
            // the copy was made, and the answer to the press is lost
            if tag == "backup" && state.trouble == Trouble::LoseAfterBackup && !state.lost {
                state.lost = true;
                return Err(Words::new("azworkspace-ssh-unreachable").arg("host", host));
            }
            answer
        }))
    }

    /// The version of the mail program that runs, as `1.2.4`.
    pub(crate) fn version(&self) -> String {
        self.with(|state| state.version())
    }

    /// What does not work for mail programs with the version that runs.
    pub(crate) fn sick(&self) -> Sick {
        self.with(|state| if state.trouble == Trouble::NewLosesMail && state.link != OLD { Sick::Certificate } else { Sick::Nothing })
    }

    /// Whether the mail program runs.
    pub(crate) fn running(&self) -> bool {
        self.with(|state| state.running)
    }

    /// Whether port 25 lets mail in.
    #[cfg(test)]
    pub(crate) fn port25_open(&self) -> bool {
        self.with(|state| state.port25_open)
    }

    /// Whether the marker file is on the server.
    #[cfg(test)]
    pub(crate) fn has_marker(&self) -> bool {
        self.with(|state| state.marker.is_some())
    }

    /// The folders of the data of failed tries.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> Vec<String> {
        self.with(|state| state.kept.clone())
    }

    /// How often the script `tag` ran.
    #[cfg(test)]
    pub(crate) fn count(&self, tag: &str) -> usize {
        self.with(|state| state.log.iter().filter(|name| *name == tag).count())
    }

    /// The versions script of the sample server, with the version that runs now.
    pub(crate) fn facts(&self, sample: &str) -> String {
        sample.replace(&format!("Stalwart Mail Server {OLD_VERSION}"), &format!("Stalwart Mail Server {}", self.version()))
    }
}

#[cfg(test)]
#[path = "ws_upgrade_fakes_test.rs"]
mod ws_upgrade_fakes_test;

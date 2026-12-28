//! The upgrade of the mail server, done by the app (design 9.10). The card of [`crate::upgrade`]
//! shows that a newer version is out. This module does the upgrade, and undoes it when it goes wrong.
//!
//! The steps, each one a script on the server:
//!
//! 1. **Preflight** (changes nothing): the server answers, is healthy, has room for two copies of
//!    its data and the new program, and no earlier upgrade is half done. The state of the server
//!    is written down as the *baseline*: the version, the ports that listen, the domains, the DKIM keys.
//! 2. **Hold**: the marker file `/var/backups/azlin/upgrade.state` says `AZ-UPGRADE=in-progress` from here on, and how far the upgrade got.
//! 3. **Stop** the service. From here on the unit has a drop-in (`IPAddressDeny=any`, `IPAddressAllow=localhost`): whatever starts the
//!    service, only this server itself reaches it and is reached by it, on every port. No firewall is needed for that, and none is
//!    touched. The look of step 1 proved on this server that such a drop-in holds; where it does not, no upgrade is begun.
//! 4. **Backup** of the data, the configuration and the unit to `/var/backups/azlin/<old release>/`.
//!    A backup of that name that exists is moved aside, never deleted.
//! 5. **Replace**: the new program is downloaded, its checksum read, and the link `/opt/stalwart/bin`
//!    set to it. The old program stays in its folder.
//! 6. **Start**: the server starts and migrates its data itself. The marker says so before it starts.
//! 7. **Health**: the server is asked again and compared with the baseline, and nobody else reaches it.
//! 8. **Mail**: with a [`MailCheck`], mail is tried as a mail program does ([`crate::mail_check`]), on the server itself. It is tried
//!    before the first change as well: only what worked then, and does not now, is a failure, and only when it is red three times.
//! 9. **Open**: the marker says "opened", the drop-in goes, and the rule is lifted while the server runs. From here on people use the
//!    new version, the same process that was tested.
//! 10. **Outside**: what others see is tried. When that is well too, the marker is removed.
//!
//! Any failure from step 2 to step 8 makes the app roll back by itself: the old program is linked again,
//! the data of the failed try is moved to `failed-<new release>-<start>` (kept, never deleted) when
//! the new server had started, the backup is put back, the drop-in goes, the server starts and is compared with the
//! baseline. No mail can be lost by that: until step 9 nobody but the app has reached the new server, and the servers that wanted to
//! send try again later. **After step 9 nothing goes back by itself.** A fault is shown ([`Finish::Undecided`]), the marker and the old
//! version stay, and the person tries again ([`Upgrade::resume`]), keeps the new version ([`Upgrade::keep`]) or goes back
//! ([`Upgrade::go_back`]), and is told which mail is then only in the folder of the failed try.
//!
//! What a lost connection, a restart of the computer or a second press must not do is put an old copy over newer mail:
//!
//! - The copy counts only as long as the old server stays stopped. When it ran again, or anything was written since, "Continue" stops
//!   it and copies once more (after a look at the room), and the replace step asks the marker and the service twice ([`MAY_REPLACE`]).
//! - The app goes back by itself only as long as the marker does not say "opened". The rollback script asks that again, under the lock:
//!   another computer may have opened it in the meantime.
//! - The way back checks everything that can stop it first: the copy, the old program, the room, the place of the data. It decides once whether the data is put back and writes that down first. The copy takes the place of the data by
//!   renames, and no program is linked in between, so a run that breaks off can be run again.
//!
//! A connection that breaks in the middle leaves the marker on the server. The next look finds it
//! ([`Upgrade::marker`]) and offers "Continue" ([`Upgrade::resume`]) or "Go back"
//! ([`Upgrade::go_back`]). Every script can run again.
//!
//! The update leaves the permissions of the server's roles as they are. Version 1.4.0 can add its new ones to the default roles
//! (`STALWART_UPDATE_ROLE_PERMISSIONS=true` for one start), and they are for calendar links only: every account could then publish a
//! calendar at an address that asks for no password. The app offers no such links, and an update gives nobody more rights than before.
//! Whoever wants the links adds the permissions in the server's administration.
//!
//! No secret is in any script: the administrator's secret stays in its file on the server.

use std::{collections::BTreeSet, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    limits::{cap_text, Limits},
    mail_check::{records_changed, valid_run, AroundUpdate, Checked, Found, MailCheck, NoLook, Proof, Purpose, Side, Silence, Testers, Verdict},
    ssh::{Output, SshTransport, Target},
    stalwart_plan::{health_script, parse_health, parse_state, replace_script, sh_quote, triple_for, valid_version, values, HealthReport, Release, Spec, StepState, PRELUDE},
    stalwart_ssh::{health, Event, Health, Reach},
    upgrade::parse_version,
    words::{redact_hex_runs, Outcome, Words},
};

/// Where backups and the marker are kept.
pub const BACKUP_ROOT: &str = "/var/backups/azlin";
/// The marker of an upgrade that was begun.
pub const MARKER_FILE: &str = "/var/backups/azlin/upgrade.state";
/// Room that is kept free besides the copies, in kilobytes (256 MB).
pub const SPACE_MARGIN_KB: u64 = 256 * 1024;
/// The longest the copy of the data may take, in seconds (six hours).
pub const MAX_BACKUP_SECS: u64 = 6 * 3600;
/// The health of the new server is asked up to this many times, each time waiting up to a minute
/// for it to be ready: a server that migrates its data needs a while. A server that has failed is
/// not waited for.
pub const HEALTH_TRIES: u32 = 10;

/// The drop-in of the unit that keeps everybody else out while the new version is tried.
pub const HOLD_FILE: &str = "/etc/systemd/system/stalwart.service.d/azlin-hold.conf";
/// Where `systemctl set-property --runtime` writes down what it was told, until the computer is started again.
const LIVE_RULE: &str = "/run/systemd/system.control/stalwart.service.d";
/// The longest baseline that is written into the marker, in bytes: it is one argument of `sed`, and it has to be read back whole.
const MAX_BASELINE: usize = 96 * 1024;

/// How far an upgrade got. The order is the order of the steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Stage {
    /// It is written down, and nothing else has changed.
    Held,
    Stopped,
    BackedUp,
    Replaced,
    /// The new server was started, or was about to be: its data may have been changed. Nobody but the server itself reaches it.
    Started,
    /// Everybody reaches the new server: its mail is not in the backup.
    Opened,
}

impl Stage {
    const fn name(self) -> &'static str {
        match self {
            Stage::Held => "held",
            Stage::Stopped => "stopped",
            Stage::BackedUp => "backed-up",
            Stage::Replaced => "replaced",
            Stage::Started => "started",
            Stage::Opened => "opened",
        }
    }

    fn from_name(name: &str) -> Option<Stage> {
        [Stage::Held, Stage::Stopped, Stage::BackedUp, Stage::Replaced, Stage::Started, Stage::Opened].into_iter().find(|stage| stage.name() == name)
    }
}

/// The steps the app reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UpStep {
    Preflight,
    /// Mail is tried before anything is changed.
    MailBefore,
    Hold,
    Stop,
    Backup,
    Replace,
    Start,
    Health,
    /// The same is tried with the new version.
    MailAfter,
    Open,
    /// What others see, once everybody reaches the new version.
    Outside,
    Rollback,
}

impl UpStep {
    /// The name of the step in a log.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            UpStep::Preflight => "preflight",
            UpStep::MailBefore => "mail-before",
            UpStep::Hold => "hold",
            UpStep::Stop => "stop",
            UpStep::Backup => "backup",
            UpStep::Replace => "replace",
            UpStep::Start => "start",
            UpStep::Health => "health",
            UpStep::MailAfter => "mail-after",
            UpStep::Open => "open",
            UpStep::Outside => "outside",
            UpStep::Rollback => "rollback",
        }
    }

    /// The sentence the screen shows for the step.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            UpStep::Preflight => "azworkspace-upgrade-step-preflight",
            UpStep::MailBefore => "azworkspace-upgrade-step-mail-before",
            UpStep::Hold => "azworkspace-upgrade-step-hold",
            UpStep::Stop => "azworkspace-upgrade-step-stop",
            UpStep::Backup => "azworkspace-upgrade-step-backup",
            UpStep::Replace => "azworkspace-upgrade-step-replace",
            UpStep::Start => "azworkspace-upgrade-step-start",
            UpStep::Health => "azworkspace-upgrade-step-health",
            UpStep::MailAfter => "azworkspace-upgrade-step-mail-after",
            UpStep::Open => "azworkspace-upgrade-step-open",
            UpStep::Outside => "azworkspace-upgrade-step-outside",
            UpStep::Rollback => "azworkspace-upgrade-step-rollback",
        })
    }
}

/// What the server looked like before the upgrade: what must still be true after it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub version: String,
    /// The ports the mail server listens on.
    pub ports: Vec<u16>,
    /// The names of its domains.
    pub domains: Vec<String>,
    /// `(selector, public key)` of every DKIM key.
    pub keys: Vec<(String, String)>,
    /// What worked when mail was tried before the first change.
    #[serde(default)]
    pub mail: Vec<Proof>,
}

impl Baseline {
    /// The baseline of a server that is healthy now.
    #[must_use]
    pub fn of(report: &HealthReport) -> Baseline {
        let ports: BTreeSet<u16> = report.listening.iter().filter(|(_, program)| program.contains("stalwart")).map(|(port, _)| *port).collect();
        Baseline {
            version: report.version.clone(),
            ports: ports.into_iter().collect(),
            domains: report.domains.iter().map(|(_, name)| name.clone()).collect(),
            keys: report.keys.iter().map(|(_, key)| (key.selector.clone(), key.public_key.clone())).collect(),
            mail: Vec::new(),
        }
    }

    /// What is worse than before, in words; empty when the server is as good. `version` is the
    /// release the server must run now (`v1.2.4`).
    #[must_use]
    pub fn problems(&self, after: &HealthReport, version: &str) -> Vec<Words> {
        let mut out = Vec::new();
        if after.service != "active" {
            out.push(Words::new("azworkspace-upgrade-differs-service").arg("state", if after.service.is_empty() { "unknown" } else { &after.service }));
        } else if after.ready != 200 {
            out.push(Words::new("azworkspace-upgrade-differs-ready").arg("code", after.ready));
        }
        let listening: BTreeSet<u16> = after.listening.iter().map(|(port, _)| *port).collect();
        for port in &self.ports {
            if !listening.contains(port) {
                out.push(Words::new("azworkspace-upgrade-differs-port").arg("port", port));
            }
        }
        let names: BTreeSet<&str> = after.domains.iter().map(|(_, name)| name.as_str()).collect();
        for domain in &self.domains {
            if !names.contains(domain.as_str()) {
                out.push(Words::new("azworkspace-upgrade-differs-domain").arg("domain", domain));
            }
        }
        let keys: BTreeSet<(&str, &str)> = after.keys.iter().map(|(_, key)| (key.selector.as_str(), key.public_key.as_str())).collect();
        for (selector, public_key) in &self.keys {
            if !keys.contains(&(selector.as_str(), public_key.as_str())) {
                out.push(Words::new("azworkspace-upgrade-differs-key").arg("selector", selector));
            }
        }
        match (parse_version(version), parse_version(&after.version)) {
            (Some(want), Some(have)) if want != have => out.push(Words::new("azworkspace-upgrade-differs-version").arg("want", want).arg("have", have)),
            (Some(want), None) => out.push(Words::new("azworkspace-upgrade-differs-version").arg("want", want).arg("have", "?")),
            _ => {}
        }
        if let Some(percent) = after.disk_used_pct.filter(|pct| *pct >= 95) {
            out.push(Words::new("azworkspace-upgrade-differs-disk").arg("percent", percent));
        }
        out
    }
}

/// The marker file on the server: an upgrade that was begun and not ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub stage: Stage,
    /// The folder name of the old release (`v1.2.0-v2.0.1`).
    pub from: String,
    /// The folder name of the new release.
    pub to: String,
    /// Seconds since 1970 when it began.
    pub started: i64,
    /// The run of the test mailboxes that are on the server ([`Testers::run`]).
    pub testers: Option<String>,
    /// Seconds since 1970 when everybody reached the new server.
    pub opened: Option<i64>,
    /// Where the backup is, once it is whole.
    pub backup: Option<String>,
    /// The rollback was begun.
    pub rolling_back: bool,
    pub baseline: Baseline,
}

impl Marker {
    /// Whether the new server started, or was about to: only then may the data have been changed,
    /// and only then is the backup put back.
    #[must_use]
    pub fn data_may_have_changed(&self) -> bool {
        self.stage >= Stage::Started
    }

    /// People use the new server: nothing goes back by itself any more.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.stage == Stage::Opened
    }
}

/// Whether the unit of the server can be closed for everybody but the server itself, tried on a program of the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Works,
    /// The system takes no such rule, or it changes nothing here.
    Fails,
}

/// What the look before an upgrade found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preflight {
    pub arch: String,
    /// The folder name of the release that runs now (`v1.2.0-v2.0.1`).
    pub current: String,
    pub data_kb: u64,
    pub conf_kb: u64,
    pub bin_kb: u64,
    pub free_backup_kb: u64,
    pub free_opt_kb: u64,
    /// The backup folder and the program folder are on one file system.
    pub same_fs: bool,
    pub hold: Hold,
    /// The service runs, or is about to.
    pub running: bool,
    /// Something was written since the copy of the upgrade that was begun, or the copy is gone.
    pub newer: bool,
    /// The folder or file that keeps the data from being copied and put back: a link, a disk of its own, another place.
    pub place: Option<String>,
    /// An upgrade that was begun and not ended.
    pub marker: Option<Marker>,
}

impl Preflight {
    /// The room the copies need, for the backup folder and for the program folder: twice the data
    /// and the configuration (the backup, and the put-back), twice the program (the new one, and
    /// the old one kept), and a margin each.
    #[must_use]
    pub fn needed_kb(&self) -> (u64, u64) {
        (2 * (self.data_kb + self.conf_kb) + SPACE_MARGIN_KB, 2 * self.bin_kb + SPACE_MARGIN_KB)
    }

    /// The words when the data is not where the upgrade can copy it and put it back.
    #[must_use]
    pub fn place_problem(&self) -> Option<Words> {
        self.place.as_ref().map(|what| Words::new("azworkspace-upgrade-place").arg("what", what))
    }

    /// The words when nobody can be kept out while the new version is tried.
    #[must_use]
    pub fn hold_problem(&self) -> Option<Words> {
        match self.hold {
            Hold::Works => None,
            Hold::Fails => Some(Words::new("azworkspace-upgrade-cannot-hold")),
        }
    }

    /// The words when there is not enough room.
    #[must_use]
    pub fn space_problem(&self) -> Option<Words> {
        let (need_backup, need_opt) = self.needed_kb();
        let (need, free) = if self.same_fs {
            (need_backup + need_opt, self.free_backup_kb)
        } else if self.free_backup_kb < need_backup {
            (need_backup, self.free_backup_kb)
        } else {
            (need_opt, self.free_opt_kb)
        };
        (free < need).then(|| Words::new("azworkspace-upgrade-space").arg("need_mb", need / 1024).arg("free_mb", free / 1024))
    }
}

/// What was found of a new server that people use already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InUse {
    /// It works. The way back stays until the person ends the upgrade.
    Well,
    /// It runs, and something is worse than before, or could not be asked.
    Fault(Words),
    /// It does not run.
    Down(Words),
}

/// How an upgrade ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The new version runs, the server is as good as before, and everybody reaches it.
    Upgraded { from: String, to: String, health: Health, backup: String, differences: Vec<Words>, mail: Box<AroundUpdate> },
    /// Something failed, and the old version runs again with its old data. `kept` is the folder
    /// with the data of the failed try (empty when the data was not touched). `since`: people used the new version from then on, and
    /// their mail of that time is in `kept`.
    RolledBack { why: Words, back_at: String, backup: String, kept: String, since: Option<i64>, differences: Vec<Words>, mail: Box<AroundUpdate> },
    /// Something failed, and the rollback did not work either. The marker is
    /// on the server, and the backup is where `backup` says (empty when there was none yet). Not `touched`: the way back was refused
    /// before it changed anything (no room, no copy, no old program), and works when that is put right. `paused`: nobody reaches the
    /// server, so senders try again later.
    RollbackFailed { why: Words, rollback: Words, backup: String, touched: bool, paused: bool },
    /// People use the new version since `since`, or did until it stopped. Nothing is put back by itself, the marker stays, and the person
    /// decides: try again, keep it, or go back.
    Undecided { found: InUse, to: String, backup: String, since: i64, mail: Box<AroundUpdate> },
}

/// A time for a sentence: it is the time of the server, whose mail it is about.
fn at_time(seconds: i64) -> String {
    let (day, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil(day);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rest / 3600, rest % 3600 / 60)
}

/// The date of a day since 1970-01-01.
const fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if month <= 2 { 1 } else { 0 }, month, doy - (153 * mp + 2) / 5 + 1)
}

/// What a way back takes out of the mailboxes.
#[must_use]
pub fn mail_since(since: i64) -> Words {
    Words::new("azworkspace-upgrade-mail-since").arg("time", at_time(since))
}

impl Finish {
    /// The sentences for the end of the upgrade: what happened, then where the copies are.
    #[must_use]
    pub fn lines(&self) -> Vec<Words> {
        let mut out = Vec::new();
        let copy = |out: &mut Vec<Words>, backup: &str| {
            if !backup.is_empty() {
                out.push(Words::new("azworkspace-upgrade-backup-kept").arg("backup", backup));
            }
        };
        match self {
            Finish::Upgraded { to, backup, .. } => {
                out.push(Words::new("azworkspace-upgrade-done").arg("release", to));
                copy(&mut out, backup);
            }
            Finish::RolledBack { back_at, backup, kept, since, .. } => {
                out.push(match since {
                    None => Words::new("azworkspace-upgrade-rolled-back").arg("version", back_at),
                    Some(_) => Words::new("azworkspace-upgrade-went-back").arg("version", back_at),
                });
                if let Some(since) = since.filter(|_| !kept.is_empty()) {
                    out.push(Words::new("azworkspace-upgrade-mail-kept").arg("time", at_time(since)).arg("kept", kept));
                }
                copy(&mut out, backup);
                if !kept.is_empty() && since.is_none() {
                    out.push(Words::new("azworkspace-upgrade-kept-data").arg("kept", kept));
                }
            }
            Finish::Undecided { found, to, backup, since, .. } => {
                out.push(match found {
                    InUse::Well => Words::new("azworkspace-upgrade-open-well").arg("release", to),
                    InUse::Fault(_) => Words::new("azworkspace-upgrade-open-fault").arg("release", to),
                    InUse::Down(_) => Words::new("azworkspace-upgrade-undecided"),
                });
                out.push(mail_since(*since));
                copy(&mut out, backup);
            }
            Finish::RollbackFailed { backup, touched, paused, .. } => {
                out.push(Words::new(if *touched { "azworkspace-upgrade-rollback-failed" } else { "azworkspace-upgrade-rollback-refused" }));
                copy(&mut out, backup);
                if *paused {
                    out.push(Words::new("azworkspace-upgrade-paused"));
                }
            }
        }
        out
    }

    /// Why it did not end well, in words.
    #[must_use]
    pub fn why(&self) -> Vec<&Words> {
        match self {
            Finish::Upgraded { .. } | Finish::Undecided { found: InUse::Well, .. } => Vec::new(),
            Finish::RolledBack { why, .. } | Finish::Undecided { found: InUse::Fault(why) | InUse::Down(why), .. } => vec![why],
            Finish::RollbackFailed { why, rollback, .. } => vec![why, rollback],
        }
    }

    /// What is different from before the upgrade although the server runs, for the user to look at.
    #[must_use]
    pub fn differences(&self) -> &[Words] {
        match self {
            Finish::Upgraded { differences, .. } | Finish::RolledBack { differences, .. } => differences,
            Finish::RollbackFailed { .. } | Finish::Undecided { .. } => &[],
        }
    }

    /// What the checks of the mail found; `None` when the server does not run.
    #[must_use]
    pub fn mail(&self) -> Option<&AroundUpdate> {
        match self {
            Finish::Upgraded { mail, .. } | Finish::RolledBack { mail, .. } | Finish::Undecided { mail, .. } => Some(mail),
            Finish::RollbackFailed { .. } => None,
        }
    }

    /// The upgrade is over and the server runs: the new version, or the old one again.
    #[must_use]
    pub const fn server_runs(&self) -> bool {
        match self {
            Finish::Upgraded { .. } | Finish::RolledBack { .. } => true,
            Finish::RollbackFailed { .. } | Finish::Undecided { .. } => false,
        }
    }
}

/// The upgrade of one server.
pub struct Upgrade<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    pub reach: &'a dyn Reach,
    pub limits: &'a Limits,
    /// Tries mail before the first change and with the new version; without it only the health decides.
    pub mail: Option<MailCheck<'a>>,
}

/// What this press knows of the mail: the checks, the test mailboxes, and since when no mail is taken.
#[derive(Default)]
struct Around {
    found: AroundUpdate,
    testers: Option<Testers>,
    silence: Silence,
}

/// A failure inside the steps: the server said no, or it could not be reached.
enum Fail {
    /// A script or the health said no: roll back.
    No(Words),
    /// The way back was refused before it touched anything.
    Refused(Words),
    /// The connection broke: nothing can be done from here, the marker is on the server.
    Lost(Words),
}

impl From<NoLook> for Fail {
    fn from(why: NoLook) -> Fail {
        match why {
            NoLook::Lost(words) => Fail::Lost(words),
            NoLook::No(words) => Fail::No(words),
        }
    }
}

/// Who asks for the way back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asker {
    /// The app, after a step that failed: only while nobody else has reached the new version.
    App,
    Person,
}

impl Asker {
    const fn name(self) -> &'static str {
        match self {
            Asker::App => "app",
            Asker::Person => "person",
        }
    }
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in values {
        text = text.replace(&format!("@@{name}@@"), value);
    }
    text
}

/// The folder name of a release: `v1.2.0-v2.0.1`, as the install writes it.
#[must_use]
pub fn dir_of(release: &Release) -> String {
    format!("{}-{}", release.stalwart, release.cli)
}

/// The release of a folder name; `None` when the name is no release folder.
#[must_use]
pub fn release_of_dir(dir: &str) -> Option<Release> {
    let (stalwart, cli) = dir.split_once("-v")?;
    let release = Release { stalwart: stalwart.to_string(), cli: format!("v{cli}") };
    (valid_version(&release.stalwart) && valid_version(&release.cli)).then_some(release)
}

const SHOW: &str = r#"# azlin-upgrade:show
@@PRELUDE@@STATE=@@STATE@@
if $SUDO test -f "$STATE"; then $SUDO sed 's/^/M_/' "$STATE"; fi
echo 'AZ-STATE=unchanged'
"#;

const PREFLIGHT: &str = r#"# azlin-upgrade:preflight
@@PRELUDE@@STATE=@@STATE@@
@@LOOKS@@free_kb() { d="$1"; while [ ! -e "$d" ]; do d=$(dirname "$d"); done; df -Pk "$d" 2>/dev/null | awk 'NR==2 { print $4 }'; }
dev_of() { d="$1"; while [ ! -e "$d" ]; do d=$(dirname "$d"); done; df -Pk "$d" 2>/dev/null | awk 'NR==2 { print $1 }'; }
size_kb() { $SUDO du -sk "$1" 2>/dev/null | awk '{ print $1 }'; }
echo "ARCH=$(uname -m)"
echo "CURRENT=$(readlink /opt/stalwart/bin 2>/dev/null | sed 's#.*/##' || true)"
echo "DATA_KB=$(size_kb /var/lib/stalwart)"
echo "CONF_KB=$(size_kb /etc/stalwart)"
echo "BIN_KB=$(size_kb "$(readlink -f /opt/stalwart/bin 2>/dev/null || echo /opt/stalwart)")"
echo "FREE_BACKUP_KB=$(free_kb @@ROOT@@)"
echo "FREE_OPT_KB=$(free_kb /opt/stalwart/releases)"
if [ "$(dev_of @@ROOT@@)" = "$(dev_of /opt/stalwart/releases)" ]; then echo 'SAME_FS=1'; else echo 'SAME_FS=0'; fi
if can_hold; then echo 'HOLD=works'; else echo 'HOLD=fails'; fi
echo "SERVICE=$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)"
echo "PLACE=$(place_problem)"
# whether anything was written since the copy of an upgrade that was begun; a copy without its list is no copy
B=$($SUDO sed -n 's/^BACKUP=//p' "$STATE" 2>/dev/null | head -1 || true)
if [ -n "$B" ]; then
  if $SUDO test -f "$B/files" && files | $SUDO cmp -s - "$B/files"; then echo 'NEWER=0'; else echo 'NEWER=1'; fi
fi
if $SUDO test -f "$STATE"; then $SUDO sed 's/^/M_/' "$STATE"; fi
echo 'AZ-STATE=unchanged'
"#;

const HOLD: &str = r#"# azlin-upgrade:hold
@@PRELUDE@@STATE=@@STATE@@
OLD_RELEASE=@@FROM@@
@@LOCK@@# somebody else began an upgrade since the look
if $SUDO test -f "$STATE"; then echo 'AZ-ERROR=meanwhile' >&2; exit 37; fi
@@STILL_OLD@@$SUDO mkdir -p @@ROOT@@
$SUDO chmod 0700 @@ROOT@@
printf 'AZ-UPGRADE=in-progress\nFROM=%s\nTO=%s\nSTAGE=held\nSTARTED=%s\nTESTERS=%s\nBASELINE=%s\n' @@FROM@@ @@TO@@ "$(date +%s)" @@TESTERS@@ @@BASELINE@@ | $SUDO tee "$STATE" >/dev/null
$SUDO chmod 0600 "$STATE"
echo 'AZ-STATE=changed'
"#;

/// One script of an upgrade works at a time: one that was left over after a lost connection may still copy. The lock is a `flock` held by
/// a helper that ends with this script, however the script ends (its input is a pipe only this script holds open). Both files are in
/// memory, so a full disk does not stop it.
const LOCK: &str = r#"T=$(mktemp -d -p /dev/shm 2>/dev/null || mktemp -d)
mkfifo "$T/hold" "$T/said"
$SUDO flock -E 34 -w @@LOCK_SECONDS@@ /run/azlin-upgrade.lock sh -c 'echo held; exec cat >/dev/null' < "$T/hold" > "$T/said" &
HOLDER=$!
exec 8> "$T/hold"
SAID=''
read -r SAID < "$T/said" || true
rm -rf "$T"
if [ "$SAID" != held ]; then
  exec 8>&-
  CODE=0
  wait "$HOLDER" || CODE=$?
  if [ "$CODE" = 34 ]; then echo 'AZ-ERROR=busy' >&2; exit 34; fi
  echo 'AZ-ERROR=lock' >&2
  exit 36
fi
"#;
/// While a script waited for the lock, another computer may have ended the upgrade.
const MARKED: &str = r#"if ! $SUDO test -f "$STATE"; then echo 'AZ-ERROR=no-marker' >&2; exit 37; fi
"#;
/// The steps forward stop when somebody went back in the meantime.
const ONWARD: &str = r#"if $SUDO grep -q '^ROLLBACK=1' "$STATE"; then echo 'AZ-ERROR=meanwhile' >&2; exit 37; fi
"#;
/// The steps up to the copy work on the old release only: with another one linked, somebody else did them already, and a second copy
/// would be one of data the new server may have changed.
const STILL_OLD: &str = r#"if [ "$(readlink /opt/stalwart/bin 2>/dev/null | sed 's#.*/##')" != "$OLD_RELEASE" ]; then echo 'AZ-ERROR=meanwhile' >&2; exit 37; fi
"#;
/// How long a script waits for another one of the upgrade, in seconds.
const LOCK_SECONDS: &str = "60";

/// Shell functions that only look: the look before an upgrade uses them too.
const LOOKS: &str = r#"is_down() {
  # only a clear answer counts: "unknown" and no answer at all are not "stopped"
  case "$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)" in inactive|failed) return 0 ;; *) return 1 ;; esac
}
place_problem() {
  # why the data cannot be copied and put back by a rename: it is behind a link, a disk of its own, or not where the set-up put it
  for d in /var/lib/stalwart /var/lib/stalwart/data /etc/stalwart; do
    if $SUDO test -L "$d"; then echo "$d"; return 0; fi
    if $SUDO test -d "$d" && [ "$($SUDO stat -c %d "$d")" != "$($SUDO stat -c %d "$(dirname "$d")")" ]; then echo "$d"; return 0; fi
  done
  if $SUDO test -f /etc/stalwart/config.json && ! $SUDO grep -q '"path" *: *"/var/lib/stalwart/data"' /etc/stalwart/config.json; then echo /etc/stalwart/config.json; fi
}
files() {
  # every file with its size and time: two lists are the same only when nothing was written in between, whatever the clock does
  $SUDO find /var/lib/stalwart /etc/stalwart -printf '%p %s %T@\n' | LC_ALL=C sort
}
own_addresses() {
  # this computer as others name it; a connection to it from here is one from outside for the rule of a unit
  ip -o addr show scope global 2>/dev/null | awk '{ sub("/.*", "", $4); print ($3 == "inet6" ? "[" $4 "]" : $4) }'
}
asks() {
  # asks <address> <port>: the seconds until the connection stood, 0.000000 when it never did
  echo "curl -s -k --noproxy * --connect-timeout 4 --max-time 6 -o /dev/null -w %{time_connect} https://$1:$2/"
}
connects() {
  T=$(set -f; $(asks "$1" "$2") 2>/dev/null </dev/null) || true
  case "$T" in ''|0|0.000000|0,000000) return 1 ;; *) return 0 ;; esac
}
refused_inside() {
  # the same question of a program with the rule: it must run, and it must not get through
  T=$(set -f; $SUDO systemd-run --quiet --wait --collect --pipe -p IPAddressDeny=any -p IPAddressAllow=localhost $(asks "$1" "$2") 2>/dev/null </dev/null) || true
  case "$T" in 0|0.000000|0,000000) return 0 ;; *) return 1 ;; esac
}
can_hold() {
  # for every address of this computer on which something answers: with the rule nothing does. One has to be there to know
  SEEN=1
  for a in $(own_addresses); do
    for p in 22 25 465 443 993; do
      if connects "$a" "$p"; then
        refused_inside "$a" "$p" || return 1
        SEEN=0
        break
      fi
    done
  done
  return "$SEEN"
}
reached_from_outside() {
  # the first address and port of the mail server that answer to others
  for a in $(own_addresses); do
    for p in 25 465 443 993; do
      if connects "$a" "$p"; then echo "$a:$p"; return 0; fi
    done
  done
  return 1
}
"#;

/// The functions that change something.
const HELPERS: &str = r#"wait_until_down() {
  for _ in $(seq 1 60); do
    if is_down; then return 0; fi
    sleep 1
  done
  case "$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)" in ''|unknown) echo 'AZ-ERROR=not-known' >&2; exit 31 ;; esac
  echo 'AZ-ERROR=stop' >&2
  exit 31
}
hold_on() {
  # whatever starts the service from now on: it reaches this computer only, and is reached by it only
  $SUDO mkdir -p "$(dirname @@HOLD_FILE@@)"
  printf '[Service]\nIPAddressDeny=any\nIPAddressAllow=localhost\n' | $SUDO tee @@HOLD_FILE@@ >/dev/null
  $SUDO systemctl daemon-reload
}
hold_off() {
  $SUDO rm -f @@HOLD_FILE@@
  $SUDO rmdir "$(dirname @@HOLD_FILE@@)" 2>/dev/null || true
  $SUDO systemctl daemon-reload
}
is_put() { $SUDO grep -q "^PUT=$1\$" "$STATE"; }
put_back() {
  # put_back <copy> <folder> <name>: the copy takes the place of the folder by two renames, so a run that breaks off leaves the one or
  # the other whole. The folder of the failed try waits beside it, and a second run goes on where the first one stopped
  ASIDE="$2.failed-$STARTED"
  if is_put "$3"; then return 0; fi
  if $SUDO test -e "$ASIDE" && $SUDO test -d "$2"; then
    # it broke off between the second rename and the line that says so; the line has to be there before the folder is moved away
    printf 'PUT=%s\n' "$3" | $SUDO tee -a "$STATE" >/dev/null
    return 0
  fi
  $SUDO rm -rf "$2.azlin-partial"
  $SUDO cp -a "$1" "$2.azlin-partial"
  if [ "$($SUDO find "$1" | wc -l)" != "$($SUDO find "$2.azlin-partial" | wc -l)" ]; then echo 'AZ-ERROR=backup-count' >&2; exit 33; fi
  sync
  if ! $SUDO test -e "$ASIDE"; then
    if $SUDO test -d "$2"; then $SUDO mv "$2" "$ASIDE"; else $SUDO mkdir "$ASIDE"; fi
  fi
  $SUDO mv "$2.azlin-partial" "$2"
  printf 'PUT=%s\n' "$3" | $SUDO tee -a "$STATE" >/dev/null
}
move_aside() {
  # move_aside <folder> <name>: the folder of the failed try goes to the copies when both are on one file system
  ASIDE="$1.failed-$STARTED"
  if ! $SUDO test -e "$ASIDE"; then return 0; fi
  if [ "$($SUDO stat -c %d "$ASIDE")" = "$($SUDO stat -c %d "$FAILED")" ] && ! $SUDO test -e "$FAILED/$2"; then
    $SUDO mv "$ASIDE" "$FAILED/$2"
  elif [ "$KEPT" = "$FAILED" ]; then
    KEPT="$ASIDE"
  fi
}
"#;

/// The guard of the replace step (`may_replace`, see [`replace_script`]): the marker is the one of this upgrade, the copy was made,
/// nobody goes back, and the old server is stopped.
const MAY_REPLACE: &str = r#"STATE=@@STATE@@
may_replace() {
  $SUDO test -f "$STATE" || return 1
  [ "$($SUDO sed -n 's/^STAGE=//p' "$STATE" | head -1)" = backed-up ] || return 1
  [ "$($SUDO sed -n 's/^TO=//p' "$STATE" | head -1)" = "$VER-$CLI_VER" ] || return 1
  if $SUDO grep -q '^ROLLBACK=1' "$STATE"; then return 1; fi
  $SUDO test -f "$($SUDO sed -n 's/^BACKUP=//p' "$STATE" | head -1)/bin-target" || return 1
  case "$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)" in inactive|failed) return 0 ;; *) return 1 ;; esac
}
"#;

const STOP: &str = r#"# azlin-upgrade:stop
@@PRELUDE@@STATE=@@STATE@@
@@LOCK@@@@MARKED@@@@ONWARD@@OLD_RELEASE=$($SUDO sed -n 's/^FROM=//p' "$STATE" | head -1)
@@STILL_OLD@@@@LOOKS@@@@HELPERS@@$SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true
wait_until_down
hold_on
@@BASELINE_AGAIN@@$SUDO sed -i 's/^STAGE=.*/STAGE=stopped/' "$STATE"
echo 'AZ-STATE=changed'
"#;

const BACKUP: &str = r#"# azlin-upgrade:backup
@@PRELUDE@@STATE=@@STATE@@
FROM=@@FROM@@
OLD_RELEASE="$FROM"
@@LOCK@@@@MARKED@@@@ONWARD@@@@STILL_OLD@@@@LOOKS@@@@HELPERS@@B=@@ROOT@@/$FROM
# a copy counts only when the server was stopped all the time
if ! is_down; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
PLACE=$(place_problem)
if [ -n "$PLACE" ]; then echo "AZ-ERROR=place:$PLACE" >&2; exit 38; fi
# a backup of this name from an earlier upgrade is kept: it moves aside, it is never deleted
if $SUDO test -e "$B"; then $SUDO mv "$B" "$B-$(date +%s)"; fi
# a copy that was not finished is thrown away: it is not a backup
$SUDO rm -rf "$B.partial"
$SUDO mkdir -p "$B.partial"
if ! { $SUDO cp -a /var/lib/stalwart "$B.partial/var-lib-stalwart" && $SUDO cp -a /etc/stalwart "$B.partial/etc-stalwart" && $SUDO cp -a /etc/systemd/system/stalwart.service "$B.partial/stalwart.service"; }; then
  # it may have filled the disk, and the way back needs room for its lines in the marker
  $SUDO rm -rf "$B.partial"
  echo 'AZ-ERROR=backup-count' >&2
  exit 33
fi
WANT=$($SUDO find /var/lib/stalwart /etc/stalwart | wc -l)
GOT=$($SUDO find "$B.partial/var-lib-stalwart" "$B.partial/etc-stalwart" | wc -l)
if [ "$WANT" != "$GOT" ]; then echo 'AZ-ERROR=backup-count' >&2; exit 33; fi
files | $SUDO tee "$B.partial/files" >/dev/null
$SUDO readlink /opt/stalwart/bin | $SUDO tee "$B.partial/bin-target" >/dev/null
sync
if ! is_down; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
$SUDO mv "$B.partial" "$B"
$SUDO sed -i '/^BACKUP=/d' "$STATE"
printf 'BACKUP=%s\n' "$B" | $SUDO tee -a "$STATE" >/dev/null
$SUDO sed -i 's/^STAGE=.*/STAGE=backed-up/' "$STATE"
echo "BACKUP_AT=$B"
echo 'AZ-STATE=changed'
"#;

const STAGE: &str = r#"# azlin-upgrade:stage
@@PRELUDE@@STATE=@@STATE@@
$SUDO sed -i 's/^STAGE=.*/STAGE=@@STAGE@@/' "$STATE"
echo 'AZ-STATE=changed'
"#;

const START: &str = r#"# azlin-upgrade:start
@@PRELUDE@@STATE=@@STATE@@
@@LOCK@@@@MARKED@@@@ONWARD@@@@LOOKS@@@@HELPERS@@if ! $SUDO grep -q '^STAGE=opened' "$STATE"; then
  hold_on
  # the marker says "started" BEFORE the new server runs: from here its data may be changed
  $SUDO sed -i 's/^STAGE=.*/STAGE=started/' "$STATE"
else
  $SUDO systemctl daemon-reload
fi
sync
# the new program that runs already (the computer was started again) is left alone, it may be changing its data; any other process of
# the service is replaced
PID=$($SUDO systemctl show -p MainPID --value stalwart.service 2>/dev/null || true)
if [ "${PID:-0}" != 0 ] && [ "$($SUDO readlink "/proc/$PID/exe" 2>/dev/null || true)" = "$(readlink -f /opt/stalwart/bin/stalwart)" ]; then
  echo 'AZ-STATE=unchanged'
  exit 0
fi
$SUDO systemctl restart stalwart.service
echo 'AZ-STATE=changed'
"#;

const ROLLBACK: &str = r#"# azlin-upgrade:rollback
@@PRELUDE@@STATE=@@STATE@@
FROM=@@FROM@@
TO=@@TO@@
RESTORE=@@RESTORE@@
B=@@ROOT@@/$FROM
@@LOCK@@@@MARKED@@@@LOOKS@@@@HELPERS@@old_answers() {
  ! is_down && [ "$(curl -s -o /dev/null --max-time 10 -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null || true)" = 200 ]
}
# the app goes back by itself only as long as nobody else has reached the new version
if [ @@ASKER@@ = app ] && $SUDO grep -q '^STAGE=opened' "$STATE"; then echo 'AZ-ERROR=meanwhile' >&2; exit 37; fi
STARTED=$($SUDO sed -n 's/^STARTED=//p' "$STATE" | head -1)
FAILED=@@ROOT@@/failed-$TO-$STARTED
# everything that can be refused is refused here, before the marker, the server or a file is touched
OLD=/opt/stalwart/releases/$FROM
if $SUDO test -f "$B/bin-target"; then OLD=$($SUDO cat "$B/bin-target"); fi
if [ ! -d "$OLD" ]; then echo 'AZ-ERROR=no-old-program' >&2; exit 32; fi
# whether the data is put back is decided once: a second run does the same as the first. With the new program in place it always is, the
# program may have run (the computer was started again) and changed the data
D=$($SUDO sed -n 's/^RESTORE=//p' "$STATE" | head -1)
if [ -n "$D" ]; then
  RESTORE="$D"
elif $SUDO grep -q '^ROLLBACK=1' "$STATE" && $SUDO test -f "$FAILED/.moved" && [ "$(readlink /opt/stalwart/bin 2>/dev/null || true)" = "$OLD" ] && old_answers; then
  # an app of before had finished its way back and did not say so: the old server is in use, with the data that was put back
  RESTORE=0
elif [ "$(readlink /opt/stalwart/bin 2>/dev/null || true)" = "/opt/stalwart/releases/$TO" ] && $SUDO grep -q '^BACKUP=' "$STATE"; then
  RESTORE=1
fi
if [ "$RESTORE" = 1 ]; then
  # a folder that is in its place already needs no copy any more
  NEEDED=''
  if ! is_put var-lib-stalwart; then NEEDED='var-lib-stalwart var-lib-stalwart/data'; fi
  if ! is_put etc-stalwart; then NEEDED="$NEEDED etc-stalwart"; fi
  for d in $NEEDED; do
    if ! $SUDO test -d "$B/$d" || $SUDO test -L "$B/$d"; then echo "AZ-ERROR=no-copy:$B" >&2; exit 35; fi
  done
  for d in /var/lib/stalwart /etc/stalwart; do
    if $SUDO test -L "$d" || { $SUDO test -d "$d" && [ "$($SUDO stat -c %d "$d")" != "$($SUDO stat -c %d "$(dirname "$d")")" ]; }; then echo "AZ-ERROR=place:$d" >&2; exit 38; fi
  done
  # an unfinished copy of an earlier run goes first: it may be what fills the disk
  $SUDO rm -rf /var/lib/stalwart.azlin-partial /etc/stalwart.azlin-partial
  if ! is_put var-lib-stalwart && ! $SUDO test -e "/var/lib/stalwart.failed-$STARTED"; then
    NEED=$(( $($SUDO du -sk "$B/var-lib-stalwart" | awk '{ print $1 }') + @@ROOM_KB@@ ))
    FREE=$(df -Pk /var/lib | awk 'NR==2 { print $4 }')
    if [ "$FREE" -lt "$NEED" ]; then echo "AZ-ERROR=no-room:$((NEED / 1024)):$((FREE / 1024))" >&2; exit 39; fi
  fi
fi
# a copy that was not finished is no backup, and it may be what fills the disk; without room for the marker nothing is begun
$SUDO rm -rf "$B.partial"
if ! $SUDO sed -i '/^ROLLBACK=/d' "$STATE"; then echo 'AZ-ERROR=no-room:1:0' >&2; exit 39; fi
printf 'ROLLBACK=1\n' | $SUDO tee -a "$STATE" >/dev/null
if [ -z "$D" ]; then printf 'RESTORE=%s\n' "$RESTORE" | $SUDO tee -a "$STATE" >/dev/null; fi
$SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true
wait_until_down
if [ "$RESTORE" = 1 ]; then
  # no program is linked while the data is exchanged: a computer that starts again now starts no server on the wrong data
  $SUDO ln -sfn /opt/stalwart/releases/none-while-going-back /opt/stalwart/bin
  put_back "$B/var-lib-stalwart" /var/lib/stalwart var-lib-stalwart
  put_back "$B/etc-stalwart" /etc/stalwart etc-stalwart
  if $SUDO test -f "$B/stalwart.service"; then $SUDO cp -a "$B/stalwart.service" /etc/systemd/system/stalwart.service; fi
  $SUDO systemctl daemon-reload
fi
# the program: the old one again; the folder of the new one stays
$SUDO ln -sfn "$OLD" /opt/stalwart/bin
# only now, with the old program on the old data, may others come in again. The lines of the marker are on the disk before that: without
# them a second run after a power cut would put the copy in place of the mail that came in since
hold_off
sync
$SUDO systemctl start stalwart.service
if [ "$RESTORE" = 1 ]; then
  # the data of the failed try is kept, never deleted: with the copies when that is a rename, else where it is
  $SUDO mkdir -p "$FAILED"
  KEPT="$FAILED"
  move_aside /var/lib/stalwart var-lib-stalwart
  move_aside /etc/stalwart etc-stalwart
  echo "KEPT=$KEPT"
fi
echo 'AZ-STATE=changed'
"#;

/// Nobody but the server itself reaches the new version: asked of the real one, on the addresses others use. Where others do get in, it
/// may have taken their mail: the marker says so, and nothing goes back by itself.
const CLOSED: &str = r#"# azlin-upgrade:closed
@@PRELUDE@@STATE=@@STATE@@
@@LOCK@@@@MARKED@@@@ONWARD@@@@LOOKS@@if ! $SUDO grep -q '^STAGE=opened' "$STATE" && AT=$(reached_from_outside); then
  if ! $SUDO grep -q '^OPENED=' "$STATE"; then $SUDO sed -n 's/^STARTED=/OPENED=/p' "$STATE" | head -1 | $SUDO tee -a "$STATE" >/dev/null; fi
  $SUDO sed -i 's/^STAGE=.*/STAGE=opened/' "$STATE"
  echo "AZ-ERROR=not-closed:$AT" >&2
  exit 40
fi
echo 'AZ-STATE=unchanged'
"#;

/// Everybody reaches the new version. The marker says so first: from here on nothing goes back by itself.
const OPEN: &str = r#"# azlin-upgrade:open
@@PRELUDE@@STATE=@@STATE@@
@@LOCK@@@@MARKED@@@@ONWARD@@@@LOOKS@@@@HELPERS@@if ! $SUDO grep -q '^OPENED=' "$STATE"; then printf 'OPENED=%s\n' "$(date +%s)" | $SUDO tee -a "$STATE" >/dev/null; fi
$SUDO sed -i 's/^STAGE=.*/STAGE=opened/' "$STATE"
hold_off
sync
# the server that was tested goes on, only the rule goes: the file alone changes nothing for a service that runs, this does (seen on
# systemd 257). A new start is the second way
if ! { $SUDO systemctl set-property --runtime stalwart.service IPAddressDeny= IPAddressAllow= >/dev/null 2>&1 && reached_from_outside >/dev/null; }; then
  $SUDO systemctl restart stalwart.service
  for _ in $(seq 1 60); do
    if [ "$(curl -s -o /dev/null --max-time 5 -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null || true)" = 200 ]; then break; fi
    sleep 1
  done
fi
# what set-property wrote down for the next start says nothing any more
$SUDO rm -f @@LIVE_RULE@@/50-IPAddressDeny.conf @@LIVE_RULE@@/50-IPAddressAllow.conf
$SUDO rmdir @@LIVE_RULE@@ 2>/dev/null || true
$SUDO systemctl daemon-reload
if ! reached_from_outside >/dev/null; then echo 'AZ-ERROR=still-closed' >&2; exit 41; fi
$SUDO sed -n 's/^OPENED=/OPENED_AT=/p' "$STATE" | head -1
echo 'AZ-STATE=changed'
"#;

/// The upgrade is over, one way or the other: its marker goes. The copies and the old program stay.
const CLOSE: &str = r#"# azlin-upgrade:close
@@PRELUDE@@STATE=@@STATE@@
@@LOCK@@if $SUDO test -f "$STATE"; then
  printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" @@RESULT@@ | $SUDO tee -a @@ROOT@@/upgrades.log >/dev/null
  $SUDO rm -f "$STATE"
fi
echo 'AZ-STATE=changed'
"#;

impl<'a> Upgrade<'a> {
    /// The upgrade of the server `target`.
    #[must_use]
    pub fn new(ssh: &'a dyn SshTransport, target: &'a Target, reach: &'a dyn Reach, limits: &'a Limits) -> Upgrade<'a> {
        Upgrade { ssh, target, reach, limits, mail: None }
    }

    /// The same, and mail is tried before and after.
    #[must_use]
    pub fn with_mail(self, mail: MailCheck<'a>) -> Upgrade<'a> {
        Upgrade { mail: Some(mail), ..self }
    }

    /// The end of the check: the test mailboxes go, and what was found is handed to the result.
    fn mail_ends(&self, around: Around) -> Box<AroundUpdate> {
        let left = self.mail.as_ref().zip(around.testers.as_ref()).and_then(|(check, testers)| check.end(testers.run()).err());
        Box::new(AroundUpdate { silent: around.silence.lasted(), left, ..around.found })
    }

    /// The test mailboxes of this upgrade: the ones this press has, or new passwords for those of an earlier press.
    fn testers<'t>(&self, check: &MailCheck, run: Option<&str>, around: &'t mut Around) -> Result<&'t Testers, NoLook> {
        let testers = match around.testers.take() {
            Some(testers) => testers,
            None => check.begin(run.map_or(Purpose::New, Purpose::GoesOn))?,
        };
        Ok(around.testers.insert(testers))
    }

    fn script(template: &str, values: &[(&str, &str)]) -> String {
        // the parts first: they hold places of their own
        let mut all = vec![("PRELUDE", PRELUDE), ("LOCK", LOCK), ("MARKED", MARKED), ("ONWARD", ONWARD), ("STILL_OLD", STILL_OLD), ("LOOKS", LOOKS), ("HELPERS", HELPERS), ("LOCK_SECONDS", LOCK_SECONDS), ("HOLD_FILE", HOLD_FILE), ("LIVE_RULE", LIVE_RULE), ("ROOM_KB", "65536"), ("STATE", MARKER_FILE), ("ROOT", BACKUP_ROOT)];
        all.extend_from_slice(values);
        fill(template, &all)
    }

    /// Runs a script. `Err` is "could not run it" (no connection); a nonzero exit is in the output.
    fn exec(&self, script: &str, seconds: u64) -> Outcome<Output> {
        self.ssh.run(self.target, script, Duration::from_secs(seconds.clamp(1, MAX_BACKUP_SECS)))
    }

    /// Runs a script that must exit with 0. A script that says no is `Fail::No`, a lost connection `Fail::Lost`. A script that could not
    /// begin because another one still works, or because there is no upgrade any more, changed nothing and is no failure of the step:
    /// it ends the press like a lost connection does, and nothing is taken back for it.
    fn exec_ok(&self, step: UpStep, script: &str, seconds: u64) -> Result<Output, Fail> {
        let output = self.exec(script, seconds).map_err(Fail::Lost)?;
        if output.code == 0 {
            Ok(output)
        } else if matches!(output.code, 34 | 36 | 37) {
            Err(Fail::Lost(self.failure(step, &output)))
        } else if step == UpStep::Rollback && matches!(output.code, 32 | 35 | 38 | 39) {
            Err(Fail::Refused(self.failure(step, &output)))
        } else {
            Err(Fail::No(self.failure(step, &output)))
        }
    }

    fn failure(&self, step: UpStep, output: &Output) -> Words {
        let error = values(&output.stderr, "AZ-ERROR", 120).into_iter().next_back().unwrap_or("");
        let (code, rest) = error.split_once(':').unwrap_or((error, ""));
        let rest = redact_hex_runs(rest.trim());
        match code {
            "checksum" => Words::new("azworkspace-install-checksum").arg("file", rest),
            "download" => Words::new("azworkspace-install-download").arg("file", rest),
            "other-release" => Words::new("azworkspace-install-other-release").arg("version", rest),
            "not-checked" => Words::new("azworkspace-install-not-checked").arg("version", rest),
            "missing-tools" => Words::new("azworkspace-install-tools-missing").arg("tools", rest),
            "archive" => Words::new("azworkspace-install-archive"),
            "stop" => Words::new("azworkspace-upgrade-stop"),
            "not-known" => Words::new("azworkspace-upgrade-service-not-known"),
            "not-held" => Words::new("azworkspace-upgrade-not-held"),
            "busy" => Words::new("azworkspace-upgrade-busy-server"),
            "lock" => Words::new("azworkspace-upgrade-lock"),
            "no-marker" => Words::new("azworkspace-upgrade-nothing-to-continue"),
            "meanwhile" => Words::new("azworkspace-upgrade-meanwhile"),
            "place" => Words::new("azworkspace-upgrade-place").arg("what", rest),
            "not-closed" => Words::new("azworkspace-upgrade-not-closed").arg("at", rest),
            "still-closed" => Words::new("azworkspace-upgrade-still-closed"),
            "no-room" => {
                let (need, free) = rest.split_once(':').unwrap_or(("?", "?"));
                Words::new("azworkspace-upgrade-space").arg("need_mb", need).arg("free_mb", free)
            }
            "no-copy" => Words::new("azworkspace-upgrade-no-copy").arg("backup", rest),
            "backup-count" => Words::new("azworkspace-upgrade-backup-count"),
            "no-old-program" => Words::new("azworkspace-upgrade-no-old-program"),
            _ => Words::new("azworkspace-upgrade-step-failed").arg("step", step.name()).arg("code", output.code).arg("detail", self.last_line(&output.stderr)),
        }
    }

    /// The last line of a text, cut and blanked of the shape of a secret.
    fn last_line(&self, text: &str) -> String {
        let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        cap_text(&redact_hex_runs(line), self.limits.name_chars * 2, "azworkspace-limit-name").0
    }

    /// The marker of an upgrade that was begun and not ended, or `None`.
    ///
    /// # Errors
    ///
    /// The connection fails, or the marker cannot be read (`azworkspace-upgrade-marker-unreadable`).
    pub fn marker(&self) -> Outcome<Option<Marker>> {
        let output = self.exec(&Upgrade::script(SHOW, &[]), 60)?;
        if output.code != 0 {
            return Err(Words::new("azworkspace-upgrade-step-failed").arg("step", UpStep::Preflight.name()).arg("code", output.code).arg("detail", self.last_line(&output.stderr)));
        }
        parse_marker(&output.stdout)
    }

    /// Looks at the server and changes nothing.
    ///
    /// # Errors
    ///
    /// The connection fails, or the answer cannot be read.
    pub fn preflight(&self) -> Outcome<Preflight> {
        let output = self.exec(&Upgrade::script(PREFLIGHT, &[]), 120)?;
        if output.code != 0 {
            return Err(Words::new("azworkspace-upgrade-step-failed").arg("step", UpStep::Preflight.name()).arg("code", output.code).arg("detail", self.last_line(&output.stderr)));
        }
        parse_preflight(&output.stdout)
    }

    fn health_now(&self, spec: &Spec) -> Outcome<HealthReport> {
        let output = self.exec(&health_script(spec, true), 150)?;
        Ok(parse_health(&output.stdout, self.limits))
    }

    /// The health of the server, asked until it is ready (a server that migrates its data needs a while), with what is different from
    /// the baseline. A server that has failed is not waited for.
    ///
    /// `strict`: a domain, a signing key or a port that is gone is a failure. That is right only for a new server this press started for
    /// the first time. A server that was in use since, and the old one after the way back, only have to run in the right version: their
    /// differences are told and decide nothing. A disk that fills never decides anything.
    fn health_after_start(&self, spec: &Spec, baseline: &Baseline, version: &str, strict: bool) -> Result<(HealthReport, Vec<Words>), Fail> {
        let runs = Baseline::default();
        let mut last = Vec::new();
        for _ in 0..HEALTH_TRIES {
            let report = self.health_now(spec).map_err(Fail::Lost)?;
            let all = baseline.problems(&report, version);
            let mut decisive = if strict { all.clone() } else { runs.problems(&report, version) };
            decisive.retain(|words| words.key != "azworkspace-upgrade-differs-disk");
            if decisive.is_empty() {
                return Ok((report, all));
            }
            let failed = matches!(report.service.as_str(), "failed" | "inactive" | "dead");
            let up_and_different = report.service == "active" && report.ready == 200;
            last = decisive;
            if failed || up_and_different {
                break;
            }
        }
        Err(Fail::No(last.into_iter().next().unwrap_or_else(|| Words::new("azworkspace-upgrade-unhealthy"))))
    }

    /// The upgrade, from the first look to the last step. `to` names the new release (and the
    /// domain). Whatever goes wrong after the first change is rolled back by the app, and the
    /// result says which way it ended.
    ///
    /// # Errors
    ///
    /// Before anything was changed: the server cannot be reached, is not healthy, has no room, cannot keep others out while the new version
    /// is tried, or no test mailbox works on it, an earlier upgrade is not ended (`azworkspace-upgrade-unfinished`), or the new version is the
    /// one that runs. After the first change: the connection broke (the marker is on the server,
    /// and [`Upgrade::marker`] finds it).
    pub fn run(&self, to: &Spec, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        on_event(UpStep::Preflight, &Event::Started);
        let (pre, baseline) = match self.prepare(to) {
            Ok(done) => done,
            Err(why) => {
                on_event(UpStep::Preflight, &Event::Failed(why.clone()));
                return Err(why);
            }
        };
        on_event(UpStep::Preflight, &Event::Done(StepState::Unchanged));
        let (mut baseline, mut around) = (baseline, Around::default());
        if let Some(check) = &self.mail {
            on_event(UpStep::MailBefore, &Event::Started);
            match self.mail_before(check, &mut around) {
                Ok(good) => {
                    baseline.mail = good;
                    on_event(UpStep::MailBefore, &Event::Done(StepState::Unchanged));
                }
                Err(why) => {
                    // nothing was changed but for the test mailboxes; the reason to stop is said, and a mailbox that stays before it
                    let left = self.mail_ends(around).left;
                    on_event(UpStep::MailBefore, &Event::Failed(why.clone()));
                    return Err(left.unwrap_or(why));
                }
            }
        }
        let marker = Marker {
            stage: Stage::Held,
            from: pre.current.clone(),
            to: dir_of(&to.release),
            started: 0,
            testers: around.testers.as_ref().map(|testers| testers.run().to_string()),
            opened: None,
            backup: None,
            rolling_back: false,
            baseline,
        };
        self.drive(to, &marker, None, &pre, around, on_event)
    }

    /// Mail is tried before anything is changed. No upgrade is begun without a test mailbox that can sign in: nobody could say afterwards
    /// whether mail works.
    fn mail_before(&self, check: &MailCheck, around: &mut Around) -> Outcome<Vec<Proof>> {
        let testers = self.testers(check, None, around).map_err(NoLook::words)?.clone();
        // what is red for a moment only would be missing from the comparison afterwards
        let red = |side: Side| move |checked: &Checked| checked.lines.iter().any(|line| line.found == Found::Bad && line.proof.side() == side);
        let inside = check.settle(|| check.look(&testers), red(Side::Server)).map_err(NoLook::words)?;
        if let Err(why) = check.can_sign_in(&testers, &inside) {
            return Err(why);
        }
        let outside = check.settle(|| check.look_outside(), red(Side::Outside)).map_err(NoLook::words)?;
        let all = inside.with(outside);
        let good = all.good();
        around.found.before = Some(all);
        Ok(good)
    }

    fn prepare(&self, to: &Spec) -> Outcome<(Preflight, Baseline)> {
        let pre = self.preflight()?;
        if pre.marker.is_some() {
            return Err(Words::new("azworkspace-upgrade-unfinished"));
        }
        // a release without checked files is refused here, before anything is stopped
        to.files_for(triple_for(&pre.arch)?)?;
        let Some(from_release) = release_of_dir(&pre.current) else { return Err(Words::new("azworkspace-upgrade-no-install")) };
        if dir_of(&to.release) == pre.current {
            return Err(Words::new("azworkspace-upgrade-same").arg("version", &to.release.stalwart));
        }
        if let Some(words) = pre.place_problem().or_else(|| pre.space_problem()).or_else(|| pre.hold_problem()) {
            return Err(words);
        }
        let report = self.health_now(&Spec { release: from_release, ..to.clone() })?;
        if report.service != "active" || report.ready != 200 {
            return Err(Words::new("azworkspace-upgrade-unhealthy"));
        }
        Ok((pre, Baseline::of(&report)))
    }

    /// Goes on with an upgrade that was begun and not ended: the steps after the stage the marker
    /// names. `domain` carries the domain and the mail host; its release is not used.
    ///
    /// # Errors
    ///
    /// There is no marker (`azworkspace-upgrade-nothing-to-continue`), or the connection breaks.
    pub fn resume(&self, domain: &Spec, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        let Some(marker) = self.marker()? else { return Err(Words::new("azworkspace-upgrade-nothing-to-continue")) };
        let Some(release) = release_of_dir(&marker.to) else { return Err(Words::new("azworkspace-upgrade-marker-unreadable")) };
        let to = Spec { release, ..domain.clone() };
        if marker.rolling_back {
            return self.rollback(&to, &marker, Asker::Person, Words::new("azworkspace-upgrade-interrupted"), Around::default(), on_event);
        }
        let pre = self.preflight()?;
        let done = stage_to_go_on_from(&marker, &pre);
        let mut marker = marker;
        if done == Stage::Held && pre.running {
            // the old server was in use since: what it is like now is what the new one is compared with
            if let Some(release) = release_of_dir(&marker.from) {
                let report = self.health_now(&Spec { release, ..to.clone() })?;
                let now = Baseline::of(&report);
                // a list that came back empty is a question that was not answered
                if report.service == "active" && report.ready == 200 && (!now.domains.is_empty() || marker.baseline.domains.is_empty()) {
                    marker.baseline = Baseline { mail: std::mem::take(&mut marker.baseline.mail), ..now };
                }
            }
        }
        if done == Stage::Held {
            // a copy is made, maybe a second one beside the first: is there room for it, and for the way back?
            if let Some(words) = pre.place_problem().or_else(|| pre.space_problem()) {
                return Err(words);
            }
        }
        if done < Stage::Started {
            // the new server is about to run: others are kept out, or it does not start
            if let Some(words) = pre.hold_problem() {
                return Err(words);
            }
        }
        self.drive(&to, &marker, Some(done), &pre, Around::default(), on_event)
    }

    /// The person keeps a new version that people use already: the upgrade is over. The copy and the old program stay on the server.
    ///
    /// # Errors
    ///
    /// There is no marker (`azworkspace-upgrade-nothing-to-continue`), nobody has reached the new version yet
    /// (`azworkspace-upgrade-not-open`), or the connection breaks.
    pub fn keep(&self, domain: &Spec, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        let Some(marker) = self.marker()? else { return Err(Words::new("azworkspace-upgrade-nothing-to-continue")) };
        let Some(release) = release_of_dir(&marker.to) else { return Err(Words::new("azworkspace-upgrade-marker-unreadable")) };
        if !marker.is_open() || marker.rolling_back {
            return Err(Words::new("azworkspace-upgrade-not-open"));
        }
        self.done(&Spec { release, ..domain.clone() }, &marker, Vec::new(), Around::default(), on_event)
    }

    /// Takes an upgrade that was begun back: the old program and the old data.
    ///
    /// # Errors
    ///
    /// There is no marker (`azworkspace-upgrade-nothing-to-continue`), or the connection breaks.
    pub fn go_back(&self, domain: &Spec, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        let Some(marker) = self.marker()? else { return Err(Words::new("azworkspace-upgrade-nothing-to-continue")) };
        let Some(release) = release_of_dir(&marker.to) else { return Err(Words::new("azworkspace-upgrade-marker-unreadable")) };
        let to = Spec { release, ..domain.clone() };
        self.rollback(&to, &marker, Asker::Person, Words::new("azworkspace-upgrade-by-user"), Around::default(), on_event)
    }

    /// The steps after `done`. Any step that says no starts the rollback, as long as nobody else has reached the new server.
    fn drive(&self, to: &Spec, marker: &Marker, done: Option<Stage>, pre: &Preflight, mut around: Around, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        let triple = triple_for(&pre.arch)?;
        let past = |stage: Stage| done.is_some_and(|d| d >= stage);
        // people use it: since when
        let mut open: Option<i64> = marker.opened.filter(|_| marker.is_open());
        let mut backup_at = marker.backup.clone().unwrap_or_default();
        let baseline_json = serde_json::to_string(&marker.baseline).map_err(|_| Words::new("azworkspace-upgrade-marker-unreadable"))?;
        if baseline_json.len() > MAX_BASELINE {
            // it would not be read back whole, and then there is no way on and no way back
            self.mail_ends(around); // drop: nothing was begun, and the sentence of the baseline is the one that matters
            return Err(Words::new("azworkspace-upgrade-too-much"));
        }
        let backup_secs = (pre.data_kb / 10_000).clamp(300, MAX_BACKUP_SECS);
        let mut after_start: Option<(HealthReport, Vec<Words>)> = None;
        let baseline_again = baseline_again(&baseline_json);
        let mut failure: Option<(UpStep, Words)> = None;
        for step in [UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::MailAfter, UpStep::Open, UpStep::Outside] {
            // a step that was done is not done again; the start and the health are always run:
            // the marker says "started" before the server did, and the server is asked again
            let skip = match step {
                UpStep::Hold => past(Stage::Held),
                UpStep::Stop => past(Stage::Stopped),
                UpStep::Backup => past(Stage::BackedUp),
                UpStep::Replace => past(Stage::Replaced),
                UpStep::Open => past(Stage::Opened),
                UpStep::MailAfter | UpStep::Outside => self.mail.is_none(),
                _ => false,
            };
            if skip {
                continue;
            }
            on_event(step, &Event::Started);
            if step == UpStep::Stop {
                around.silence.begins();
            }
            let result: Result<StepState, Fail> = match step {
                UpStep::Hold => {
                    let testers = marker.testers.as_deref().unwrap_or_default();
                    let held = self.exec_ok(step, &Upgrade::script(HOLD, &[("FROM", &sh_quote(&marker.from)), ("TO", &sh_quote(&marker.to)), ("TESTERS", &sh_quote(testers)), ("BASELINE", &sh_quote(&baseline_json))]), 120);
                    if matches!(held, Err(Fail::Lost(_))) {
                        // no marker names the test mailboxes of this press, or the connection is gone: then nobody can do more from here
                        around.found.left = self.mail.as_ref().zip(around.testers.take()).and_then(|(check, testers)| check.end(testers.run()).err());
                    }
                    held.map(|o| parse_state(&o.stdout))
                }
                UpStep::Stop => self.exec_ok(step, &Upgrade::script(STOP, &[("BASELINE_AGAIN", &baseline_again)]), 180).map(|o| parse_state(&o.stdout)),
                UpStep::Backup => self.exec_ok(step, &Upgrade::script(BACKUP, &[("FROM", &sh_quote(&marker.from))]), backup_secs).map(|o| {
                    if let Some(at) = values(&o.stdout, "BACKUP_AT", 300).first() {
                        backup_at = (*at).to_string();
                    }
                    parse_state(&o.stdout)
                }),
                UpStep::Replace => match replace_script(to, triple, &Upgrade::script(MAY_REPLACE, &[])) {
                    Ok(replace) => self.exec_ok(step, &replace.script, self.limits.command_seconds.max(900)).and_then(|o| {
                        self.exec_ok(step, &Upgrade::script(STAGE, &[("STAGE", Stage::Replaced.name())]), 60).map(|_| parse_state(&o.stdout))
                    }),
                    Err(why) => Err(Fail::No(why)),
                },
                UpStep::Start => self.exec_ok(step, &Upgrade::script(START, &[]), 120).map(|o| parse_state(&o.stdout)),
                UpStep::MailAfter => self.mail_after(marker, &mut around),
                UpStep::Open => self.exec_ok(step, &Upgrade::script(OPEN, &[]), 180).map(|o| {
                    around.silence.ends();
                    open = Some(i64::try_from(number(&o.stdout, "OPENED_AT")).unwrap_or(0));
                    parse_state(&o.stdout)
                }),
                UpStep::Outside => self.outside(marker, &mut around),
                _ => self.health_after_start(to, &marker.baseline, &to.release.stalwart, open.is_none()).and_then(|report| {
                    after_start = Some(report);
                    if open.is_none() {
                        self.exec_ok(step, &Upgrade::script(CLOSED, &[]), 180)?;
                    }
                    Ok(StepState::Unchanged)
                }),
            };
            match result {
                Ok(state) => on_event(step, &Event::Done(state)),
                Err(Fail::No(why) | Fail::Refused(why)) => {
                    on_event(step, &Event::Failed(why.clone()));
                    failure = Some((step, why));
                    break;
                }
                Err(Fail::Lost(why)) => {
                    on_event(step, &Event::Failed(why.clone()));
                    return Err(why);
                }
            }
        }
        if let Some((step, why)) = failure {
            // the marker on the server says how far this got
            let now = self.marker()?.unwrap_or_else(|| marker.clone());
            if let Some(since) = now.opened.filter(|_| now.is_open()).or(open) {
                let found = match step {
                    UpStep::Start => InUse::Down(why),
                    // it answered well, and others got in
                    UpStep::Health if after_start.is_none() => InUse::Down(why),
                    _ => InUse::Fault(why),
                };
                return Ok(Finish::Undecided { found, to: marker.to.clone(), backup: backup_at, since, mail: self.mail_ends(around) });
            }
            if now.stage >= Stage::Replaced && matches!(step, UpStep::Hold | UpStep::Stop | UpStep::Backup | UpStep::Replace) {
                // this press did not get that far: another computer did, and goes on with it. So nothing is taken back
                return Err(Words::new("azworkspace-upgrade-meanwhile"));
            }
            return self.rollback(to, &now, Asker::App, why, around, on_event);
        }
        let (_, differences) = after_start.unwrap_or_default();
        if let Some(since) = marker.opened.filter(|_| marker.is_open()) {
            // people used it before this press: it is well now, and whether it stays is theirs to say
            return Ok(Finish::Undecided { found: InUse::Well, to: marker.to.clone(), backup: backup_at, since, mail: self.mail_ends(around) });
        }
        self.done(to, &Marker { backup: Some(backup_at), ..marker.clone() }, differences, around, on_event)
    }

    /// The upgrade is over, and the new version stays: the test mailboxes and the marker go, and the server is looked at once more.
    fn done(&self, to: &Spec, marker: &Marker, mut differences: Vec<Words>, around: Around, _on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        let mail = self.mail_ends(around);
        self.close(&format!("upgraded {} -> {}", marker.from, marker.to)).map_err(|why| match why {
            Fail::No(words) | Fail::Refused(words) | Fail::Lost(words) => words,
        })?;
        if let (Some(before), Some(after)) = (&mail.before, &mail.after) {
            differences.extend(records_changed(before, after));
        }
        let looked = health(self.ssh, self.target, to, self.reach, self.limits).unwrap_or(Health { report: HealthReport::default(), checks: Vec::new() });
        Ok(Finish::Upgraded { from: marker.from.clone(), to: marker.to.clone(), health: looked, backup: marker.backup.clone().unwrap_or_default(), differences, mail })
    }

    fn close(&self, result: &str) -> Result<Output, Fail> {
        self.exec_ok(UpStep::Open, &Upgrade::script(CLOSE, &[("RESULT", &sh_quote(result))]), 120)
    }

    /// Mail is tried with the new server, on the server itself. What worked before and does not now, three times in a row, is a failure;
    /// so is a question that gets no answer, for then nobody knows whether mail works.
    fn mail_after(&self, marker: &Marker, around: &mut Around) -> Result<StepState, Fail> {
        let Some(check) = &self.mail else { return Ok(StepState::Unchanged) };
        let good = &marker.baseline.mail;
        let testers = self.testers(check, marker.testers.as_deref(), around)?.clone();
        let checked = check.settle(|| check.look(&testers), |all| matches!(all.against(good, Side::Server), Verdict::Worse(_) | Verdict::NotAsked(_)))?;
        let verdict = checked.against(good, Side::Server);
        around.found.after = Some(checked);
        around.found.verdict = verdict.clone();
        judged(verdict)
    }

    /// What others see of the new server. It decides nothing by itself: people are in already.
    fn outside(&self, marker: &Marker, around: &mut Around) -> Result<StepState, Fail> {
        let Some(check) = &self.mail else { return Ok(StepState::Unchanged) };
        let good = &marker.baseline.mail;
        let seen = check.settle(|| check.look_outside(), |all| matches!(all.against(good, Side::Outside), Verdict::Worse(_)))?;
        let verdict = seen.against(good, Side::Outside);
        around.found.after = Some(match around.found.after.take() {
            Some(inside) => inside.with(seen),
            None => seen,
        });
        judged(verdict)
    }

    /// Puts the old program (and, when the new server had started, the old data) back, lets everybody in again, starts the
    /// server, compares it with the baseline, and tries its mail once more.
    fn rollback(&self, to: &Spec, marker: &Marker, asker: Asker, why: Words, mut around: Around, on_event: &mut dyn FnMut(UpStep, &Event)) -> Outcome<Finish> {
        on_event(UpStep::Rollback, &Event::Started);
        let from_release = release_of_dir(&marker.from).ok_or_else(|| Words::new("azworkspace-upgrade-marker-unreadable"))?;
        let from_spec = Spec { release: from_release, ..to.clone() };
        let restore = if marker.backup.is_some() && marker.data_may_have_changed() { "1" } else { "0" };
        let script = Upgrade::script(ROLLBACK, &[("FROM", &sh_quote(&marker.from)), ("TO", &sh_quote(&marker.to)), ("RESTORE", restore), ("ASKER", asker.name())]);
        let backup = marker.backup.clone().unwrap_or_default();
        let broken = |rollback: Words, touched: bool, on_event: &mut dyn FnMut(UpStep, &Event)| {
            on_event(UpStep::Rollback, &Event::Failed(rollback.clone()));
            // the marker names the test mailboxes: the next press takes them away
            Ok(Finish::RollbackFailed { why: why.clone(), rollback, backup: backup.clone(), touched, paused: touched || !marker.is_open() })
        };
        let output = match self.exec_ok(UpStep::Rollback, &script, MAX_BACKUP_SECS) {
            Ok(output) => output,
            Err(Fail::Lost(lost)) => {
                on_event(UpStep::Rollback, &Event::Failed(lost.clone()));
                return Err(lost);
            }
            Err(Fail::Refused(rollback)) => return broken(rollback, false, on_event),
            Err(Fail::No(rollback)) => return broken(rollback, true, on_event),
        };
        let kept = values(&output.stdout, "KEPT", 300).first().map(|k| (*k).to_string()).unwrap_or_default();
        let (report, mut differences) = match self.health_after_start(&from_spec, &marker.baseline, &from_spec.release.stalwart, false) {
            Ok(found) => found,
            Err(Fail::Lost(lost)) => {
                on_event(UpStep::Rollback, &Event::Failed(lost.clone()));
                return Err(lost);
            }
            Err(Fail::No(rollback) | Fail::Refused(rollback)) => return broken(rollback, true, on_event),
        };
        around.silence.ends();
        if let Some(check) = &self.mail {
            // the old version runs: what its mail says is told, and decides nothing
            let good = &marker.baseline.mail;
            let run = marker.testers.as_deref();
            let again = self.testers(check, run, &mut around).map(Clone::clone).and_then(|testers| {
                check.settle(|| Ok(check.look(&testers)?.with(check.look_outside()?)), |all| matches!(all.against(good, Side::Server), Verdict::Worse(_)))
            });
            match again {
                Ok(again) => around.found.again = Some(again),
                Err(why) => differences.push(Words::new("azworkspace-upgrade-not-tried").arg("why", why.words())),
            }
        }
        let mail = self.mail_ends(around);
        match self.close(&format!("rolled back {} <- {}", marker.from, marker.to)) {
            Ok(_) => {}
            Err(Fail::No(rollback) | Fail::Refused(rollback)) => return broken(rollback, true, on_event),
            Err(Fail::Lost(lost)) => {
                on_event(UpStep::Rollback, &Event::Failed(lost.clone()));
                return Err(lost);
            }
        }
        on_event(UpStep::Rollback, &Event::Done(StepState::Changed));
        Ok(Finish::RolledBack { why, back_at: report.version, backup, kept, since: marker.opened.filter(|_| marker.is_open()), differences, mail })
    }
}

/// A verdict as the end of a step.
fn judged(verdict: Verdict) -> Result<StepState, Fail> {
    match verdict {
        Verdict::Better | Verdict::Same => Ok(StepState::Unchanged),
        Verdict::Worse(why) | Verdict::NotAsked(why) => Err(Fail::No(why.into_iter().next().unwrap_or_else(|| Words::new("azworkspace-mailcheck-no-answer")))),
    }
}

/// The line of the Stop step that writes the baseline into the marker again. `sed` writes a new file and renames it: a script that
/// breaks off here leaves a marker with the one baseline or the other, never one without.
fn baseline_again(json: &str) -> String {
    let text = json.replace('\\', "\\\\").replace('&', "\\&").replace('|', "\\|");
    format!("$SUDO sed -i {} \"$STATE\"\n", sh_quote(&format!("s|^BASELINE=.*|BASELINE={text}|")))
}

/// The stage "Continue" goes on from: the one of the marker, unless the server says otherwise.
///
/// - The link names the new release already: the answer to the replace step was lost, and it is not done again (a second copy would be
///   a copy of data the new program may have changed).
/// - The old server runs again, or wrote something since the copy: it is stopped and copied once more.
fn stage_to_go_on_from(marker: &Marker, pre: &Preflight) -> Stage {
    match marker.stage {
        Stage::Stopped | Stage::BackedUp if pre.current == marker.to => Stage::Replaced,
        Stage::Stopped if pre.running => Stage::Held,
        Stage::BackedUp if pre.running || pre.newer => Stage::Held,
        stage => stage,
    }
}

fn number(stdout: &str, key: &str) -> u64 {
    values(stdout, key, 40).first().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

fn one(stdout: &str, key: &str, max: usize) -> String {
    values(stdout, key, max).first().map(|v| v.trim().to_string()).unwrap_or_default()
}

/// The marker the script printed (each line of the file with `M_` in front), or `None`.
///
/// # Errors
///
/// `azworkspace-upgrade-marker-unreadable`: a file that says an upgrade is in progress but is not whole.
pub fn parse_marker(stdout: &str) -> Outcome<Option<Marker>> {
    if values(stdout, "M_AZ-UPGRADE", 40).is_empty() {
        return Ok(None);
    }
    let bad = || Words::new("azworkspace-upgrade-marker-unreadable");
    let stage = Stage::from_name(&one(stdout, "M_STAGE", 40)).ok_or_else(bad)?;
    let from = one(stdout, "M_FROM", 80);
    let to = one(stdout, "M_TO", 80);
    if release_of_dir(&from).is_none() || release_of_dir(&to).is_none() {
        return Err(bad());
    }
    let baseline: Baseline = serde_json::from_str(&one(stdout, "M_BASELINE", MAX_BASELINE)).map_err(|_| bad())?;
    let backup = Some(one(stdout, "M_BACKUP", 300)).filter(|b| !b.is_empty());
    Ok(Some(Marker {
        stage,
        from,
        to,
        testers: Some(one(stdout, "M_TESTERS", 60)).filter(|run| valid_run(run)),
        opened: Some(number(stdout, "M_OPENED")).filter(|at| *at > 0).and_then(|at| i64::try_from(at).ok()),
        started: i64::try_from(number(stdout, "M_STARTED")).unwrap_or(0),
        backup,
        rolling_back: one(stdout, "M_ROLLBACK", 4) == "1",
        baseline,
    }))
}

/// What the preflight script printed.
///
/// # Errors
///
/// The marker is not readable.
pub fn parse_preflight(stdout: &str) -> Outcome<Preflight> {
    Ok(Preflight {
        arch: one(stdout, "ARCH", 40),
        current: one(stdout, "CURRENT", 80),
        data_kb: number(stdout, "DATA_KB"),
        conf_kb: number(stdout, "CONF_KB"),
        bin_kb: number(stdout, "BIN_KB"),
        free_backup_kb: number(stdout, "FREE_BACKUP_KB"),
        free_opt_kb: number(stdout, "FREE_OPT_KB"),
        same_fs: one(stdout, "SAME_FS", 4) == "1",
        hold: if one(stdout, "HOLD", 10) == "works" { Hold::Works } else { Hold::Fails },
        // no clear answer is not "stopped": it is then stopped and copied once more
        running: !matches!(one(stdout, "SERVICE", 20).as_str(), "inactive" | "failed"),
        newer: one(stdout, "NEWER", 4) == "1",
        place: Some(one(stdout, "PLACE", 200)).filter(|p| !p.is_empty()),
        marker: parse_marker(stdout)?,
    })
}

#[cfg(all(test, target_os = "linux"))]
#[path = "upgrade_scripts_test.rs"]
mod upgrade_scripts_test;

#[cfg(test)]
#[path = "upgrade_run_test.rs"]
mod upgrade_run_test;

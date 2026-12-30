//! What the app knows about a mail server that it sets up: the domain and the version ([`Spec`]), the steps, the look at a computer before the first
//! one ([`host_checks`]), and the words for what differs from the plan.
//!
//! ```text
//! a computer without the program for orders:  crate::stalwart_ssh::check_host -> PROBE -> parse_probe -> host_checks
//! one that has it:                            crate::mail_setup::look_at_host          -> host_checks
//! ```
//!
//! The set-up itself is a few signed orders ([`crate::mail_setup`]). The server makes its own secrets, for example that of the administrator, and keeps
//! them. The app sees it only when a person asks for it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    checks::{Check, Fix, Level},
    dns::normalize_name,
    dns_records::mail_host,
    limits::Limits,
    stalwart_approved::Approved,
    stalwart_files::{self, Program, ReleaseFile},
    words::{Outcome, Words},
};

/// The server version the install uses unless the caller names another. Its hashes are in
/// [`crate::stalwart_files`]: change both together. Versions before 1.4.0 have known holes, and the project took the
/// files of 1.2.0 to 1.3.1 away.
pub const DEFAULT_STALWART: &str = "v1.4.0";
/// The command line tool version the install uses. (2.0.1 cannot start a device sign-in at a server from 1.3.2 on. The scripts
/// sign in with the administrator's secret and need none.)
pub const DEFAULT_CLI: &str = "v2.0.1";
/// The certificate authority the server asks for its certificate unless the caller names another.
pub const ACME_LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";

/// A password the user typed, or one the server made and gave once: never shown, never logged,
/// never saved in the workspace's data. The app makes none itself (secrets of a server are made on
/// the server).
///
/// The text is overwritten with zeros when the value is dropped; each copy ([`Clone`]) is wiped
/// on its own drop. A secret has no `Serialize` and prints as `Secret(***)`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

impl Secret {
    /// A secret of the given text (the text is copied; the caller's own copy is the caller's to wipe).
    #[must_use]
    pub fn new(text: &str) -> Secret {
        Secret(text.to_string())
    }

    /// A secret that takes the text itself: no second copy is made, and the text is wiped when the
    /// secret is dropped.
    #[must_use]
    pub fn from_string(text: String) -> Secret {
        Secret(text)
    }

    /// The text. Only for the one place that writes it to a script or a file, or shows it once.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// The two versions to install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub stalwart: String,
    pub cli: String,
}

impl Default for Release {
    fn default() -> Release {
        Release { stalwart: DEFAULT_STALWART.to_string(), cli: DEFAULT_CLI.to_string() }
    }
}

/// Whether `version` is a release tag (`v1.2.4`) and nothing else: it is put into a download
/// address.
#[must_use]
pub fn valid_version(version: &str) -> bool {
    let Some(rest) = version.strip_prefix('v') else { return false };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The release file name part of a server's CPU, or why the CPU is not supported.
///
/// # Errors
///
/// `azworkspace-install-cpu` with the CPU.
pub fn triple_for(arch: &str) -> Outcome<&'static str> {
    match arch.trim() {
        "x86_64" | "amd64" => Ok("x86_64-unknown-linux-musl"),
        "aarch64" | "arm64" => Ok("aarch64-unknown-linux-musl"),
        other => Err(Words::new("azworkspace-install-cpu").arg("cpu", other)),
    }
}

/// `text` as one word of shell: in single quotes, every single quote escaped.
#[must_use]
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// What the install is told.
#[derive(Clone, Debug)]
pub struct Spec {
    /// The domain the mail is for (`example.org`).
    pub domain: String,
    /// The name of the mail server (`mail.example.org`).
    pub mail_host: String,
    pub release: Release,
    /// The address of the certificate authority's directory (ACME).
    pub acme_directory: String,
    /// The files that may be downloaded, with their hashes ([`stalwart_files::pinned`]).
    pub files: Vec<ReleaseFile>,
}

impl Spec {
    /// A checked spec.
    ///
    /// # Errors
    ///
    /// The domain is no domain name, or a version is no release tag
    /// (`azworkspace-install-version`).
    pub fn new(domain: &str, release: Release, limits: &Limits) -> Outcome<Spec> {
        let domain = normalize_name(domain, limits)?;
        for version in [&release.stalwart, &release.cli] {
            if !valid_version(version) {
                return Err(Words::new("azworkspace-install-version").arg("version", version));
            }
        }
        Ok(Spec { mail_host: mail_host(&domain), domain, release, acme_directory: ACME_LETS_ENCRYPT.to_string(), files: stalwart_files::pinned() })
    }

    /// A checked spec of the release Azlin approved, with its files.
    ///
    /// # Errors
    ///
    /// As [`Spec::new`].
    pub fn approved(domain: &str, approved: &Approved, limits: &Limits) -> Outcome<Spec> {
        Spec::of(domain, approved.release.clone(), approved, limits)
    }

    /// A checked spec of `release`, with the files `approved` knows.
    ///
    /// # Errors
    ///
    /// As [`Spec::new`].
    pub fn of(domain: &str, release: Release, approved: &Approved, limits: &Limits) -> Outcome<Spec> {
        Ok(Spec { files: approved.files.clone(), ..Spec::new(domain, release, limits)? })
    }

    /// The two files of the release for `triple`: the server and the tool.
    ///
    /// # Errors
    ///
    /// No checked file is known for one of them (`azworkspace-install-not-checked`): nothing may be downloaded.
    pub fn files_for(&self, triple: &str) -> Outcome<(&ReleaseFile, &ReleaseFile)> {
        let file = |program: Program, version: &str| {
            stalwart_files::find(&self.files, program, version, triple).ok_or_else(|| Words::new("azworkspace-install-not-checked").arg("version", version))
        };
        Ok((file(Program::Server, &self.release.stalwart)?, file(Program::Tool, &self.release.cli)?))
    }
}

/// The steps of the install, in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StepId {
    /// Sign in over SSH.
    Connect,
    /// Look at the server: system, space, ports.
    HostCheck,
    /// Download the server software and check its checksum.
    Download,
    /// The service: user, folders, certificate for the start, the systemd unit.
    Service,
    /// The domain, the listeners and the first start.
    Configure,
    /// Open the mail ports in a firewall that is on.
    Firewall,
    /// Look whether it all works, and read the DKIM keys the server made.
    Verify,
    /// Install `azdrive` (mail to the drive: one program, two sides) with a pinned checksum, the
    /// users `azlin-deliver` and `azlin-sync`, and the two units. The units are installed and not
    /// started.
    Deliver,
    /// Write the DNS records of the domain through a DNS writer (Cloudflare, Domain Connect, or rows to copy). Not a script
    /// on the server: the rows are read back from the zone's own name servers.
    Names,
    /// Write the link to the drive (`/etc/azlin/drive.json`) and the public drop key
    /// (`/etc/azlin/drop.json`) on the server, and start the two units.
    Drive,
    /// Write the rules of the mail sync (`/etc/azlin/rules.json`).
    SyncRule,
}

impl StepId {
    /// Every step, in order.
    pub const ALL: [StepId; 7] = [
        StepId::Connect,
        StepId::HostCheck,
        StepId::Download,
        StepId::Service,
        StepId::Configure,
        StepId::Firewall,
        StepId::Verify,
    ];

    /// Every step of the set-up in the order it runs: the seven of the Stalwart install, then the
    /// mail to the drive. Certificate and mailboxes are not steps of this list (they are asked for
    /// when the names resolve, and per address).
    pub const FLOW: [StepId; 11] = [
        StepId::Connect,
        StepId::HostCheck,
        StepId::Download,
        StepId::Service,
        StepId::Configure,
        StepId::Firewall,
        StepId::Verify,
        StepId::Deliver,
        StepId::Names,
        StepId::Drive,
        StepId::SyncRule,
    ];

    /// A stable name (for the saved progress and for the tests).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            StepId::Connect => "connect",
            StepId::HostCheck => "host-check",
            StepId::Download => "download",
            StepId::Service => "service",
            StepId::Configure => "configure",
            StepId::Firewall => "firewall",
            StepId::Verify => "verify",
            StepId::Deliver => "deliver",
            StepId::Names => "names",
            StepId::Drive => "drive",
            StepId::SyncRule => "sync-rule",
        }
    }

    /// What the step does, in plain words.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            StepId::Connect => "azworkspace-install-step-connect",
            StepId::HostCheck => "azworkspace-install-step-host-check",
            StepId::Download => "azworkspace-install-step-download",
            StepId::Service => "azworkspace-install-step-service",
            StepId::Configure => "azworkspace-install-step-configure",
            StepId::Firewall => "azworkspace-install-step-firewall",
            StepId::Verify => "azworkspace-install-step-verify",
            // these four say in a second sentence how the step is undone
            StepId::Deliver => "azworkspace-install-step-deliver",
            StepId::Names => "azworkspace-install-step-names",
            StepId::Drive => "azworkspace-install-step-drive",
            StepId::SyncRule => "azworkspace-install-step-sync-rule",
        })
    }
}

/// What a script says about itself on its last line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    /// It changed something on the server.
    Changed,
    /// It found everything as wanted and did nothing.
    Unchanged,
}

/// The values of the lines `KEY=value` of `stdout` for `key`, in order. The text of a value is
/// cut at `max` characters.
#[must_use]
pub fn values<'a>(stdout: &'a str, key: &str, max: usize) -> Vec<&'a str> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
        .map(|v| match v.char_indices().nth(max) {
            Some((at, _)) => &v[..at],
            None => v,
        })
        .collect()
}

/// Looks at a computer and changes nothing there. It has no value of the app in it.
const PROBE: &str = r#"set -u
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
echo "KERNEL=$(uname -s)"
echo "ARCH=$(uname -m)"
echo "OS=$( ( . /etc/os-release 2>/dev/null && printf '%s' "${PRETTY_NAME:-Linux}" ) || uname -sr )"
echo "RAM_KB=$(awk '/MemTotal:/ { print $2 }' /proc/meminfo 2>/dev/null)"
echo "DISK_KB=$(df -Pk /var/lib 2>/dev/null | awk 'NR==2 { print $4 }')"
IP=$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{ for (i = 1; i <= NF; i++) if ($i == "src") { print $(i + 1); exit } }')
[ -n "$IP" ] || IP=$(hostname -I 2>/dev/null | awk '{ print $1 }')
echo "IPV4=$IP"
if [ "$(id -u)" = 0 ]; then echo 'PRIVILEGE=root'; elif sudo -n true 2>/dev/null; then echo 'PRIVILEGE=sudo'; else echo 'PRIVILEGE=none'; fi
if [ -d /run/systemd/system ]; then echo 'SYSTEMD=1'; else echo 'SYSTEMD=0'; fi
$SUDO ss -ltnpH 2>/dev/null | awk '{ print "LISTEN=" $4 " " $NF }'
echo "INSTALLED=$(/opt/stalwart/bin/stalwart --version 2>/dev/null | head -1)"
echo "SERVICE=$(systemctl is-active stalwart.service 2>/dev/null || true)"
echo "OPENSSH=$( { /usr/sbin/sshd -V 2>&1; sshd -V 2>&1; ssh -V 2>&1; } | grep -m1 -o 'OpenSSH_[0-9][0-9.p]*' || true)"
"#;

/// The public ports of the mail server, with what each is for (the words key is the check's).
pub static MAIL_PORTS: [(u16, &str); 6] = [
    (25, "smtp"),
    (587, "submission"),
    (465, "submissions"),
    (993, "imaps"),
    (80, "http"),
    (443, "https"),
];

/// What a look at one step found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CheckState {
    /// Done and as wanted.
    Unchanged,
    /// Not done.
    Needed,
    /// Done, but different from what this version of the app would write.
    Drift,
}

/// What a look at one step says: the state, what is different, and what is not there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    /// `None` when the server printed no state (a failed look is no answer, not "unchanged").
    pub state: Option<CheckState>,
    /// The `AZ-DRIFT=` codes, in order (`file:/etc/stalwart/config.json`).
    pub drift: Vec<String>,
    /// The `AZ-MISSING=` codes, in order (`port:25`).
    pub missing: Vec<String>,
}

impl CheckReport {
    /// The step is done and as wanted.
    #[must_use]
    pub fn is_unchanged(&self) -> bool {
        self.state == Some(CheckState::Unchanged)
    }

    /// The words of every difference, one line each.
    #[must_use]
    pub fn drift_words(&self) -> Vec<Words> {
        self.drift.iter().map(|code| drift_word(code)).collect()
    }

    /// The words of every missing part, one line each.
    #[must_use]
    pub fn missing_words(&self) -> Vec<Words> {
        self.missing.iter().map(|code| missing_word(code)).collect()
    }
}

/// `kind:detail` of a code.
fn split_code(code: &str) -> (&str, &str) {
    code.split_once(':').unwrap_or((code, ""))
}

/// The words of one `AZ-DRIFT=` code. A code this version does not know is shown as it is.
#[must_use]
pub fn drift_word(code: &str) -> Words {
    let (kind, detail) = split_code(code);
    let key = match kind {
        "file" => "azworkspace-drift-file",
        "dir" => "azworkspace-drift-dir",
        "binary" => "azworkspace-drift-binary",
        "unit" => "azworkspace-drift-unit",
        "version" => "azworkspace-drift-version",
        "checksum" => "azworkspace-drift-checksum",
        "listener" => "azworkspace-drift-listener",
        "domain" => "azworkspace-drift-domain",
        "names" => "azworkspace-drift-names",
        "dkim" => "azworkspace-drift-dkim",
        "account" => "azworkspace-drift-account",
        "doors" => "azworkspace-drift-doors",
        "drive" => "azworkspace-drift-drive",
        "rules" => "azworkspace-drift-rules",
        "credentials" => "azworkspace-drift-credentials",
        _ => return Words::new("azworkspace-drift-other").arg("code", code),
    };
    Words::new(key).arg("what", detail)
}

/// The words of one `AZ-MISSING=` code.
#[must_use]
pub fn missing_word(code: &str) -> Words {
    let (kind, detail) = split_code(code);
    let key = match kind {
        "file" => "azworkspace-missing-file",
        "dir" => "azworkspace-missing-dir",
        "user" => "azworkspace-missing-user",
        "port" => "azworkspace-missing-port",
        "binary" => "azworkspace-missing-binary",
        "unit" => "azworkspace-missing-unit",
        "running" => "azworkspace-missing-running",
        _ => return Words::new("azworkspace-missing-other").arg("code", code),
    };
    Words::new(key).arg("what", detail)
}

/// The script of the host check: it only looks.
#[must_use]
pub fn probe_script() -> String {
    PROBE.to_string()
}

/// What the host check found out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostReport {
    pub kernel: String,
    pub arch: String,
    pub os: String,
    pub ram_mb: u64,
    pub disk_free_mb: u64,
    pub ipv4: String,
    /// `root`, `sudo` or `none`.
    pub privilege: String,
    pub systemd: bool,
    /// What listens: `(port, program)`.
    pub listening: Vec<(u16, String)>,
    /// The Stalwart version already installed.
    pub installed: Option<String>,
    pub service: String,
    /// The OpenSSH version of the server (`OpenSSH_9.6p1`); empty when it could not be told.
    #[serde(default)]
    pub openssh: String,
}

fn number(text: &str) -> u64 {
    text.trim().parse::<u64>().unwrap_or(0)
}

/// The port and the program of one `LISTEN=` line (`0.0.0.0:25 users:(("master",pid=1,fd=13))`).
fn listen_entry(line: &str) -> Option<(u16, String)> {
    let mut parts = line.split_whitespace();
    let local = parts.next()?;
    let port: u16 = local.rsplit(':').next()?.parse().ok()?;
    let program = parts
        .next()
        .and_then(|users| users.split('"').nth(1))
        .unwrap_or("")
        .to_string();
    Some((port, program))
}

/// Reads what the probe script printed.
#[must_use]
pub fn parse_probe(stdout: &str, limits: &Limits) -> HostReport {
    let one = |key: &str| values(stdout, key, limits.name_chars).first().map(|s| s.trim().to_string()).unwrap_or_default();
    let mut listening: Vec<(u16, String)> = values(stdout, "LISTEN", 200).into_iter().filter_map(listen_entry).collect();
    listening.sort();
    listening.dedup();
    let installed = one("INSTALLED");
    HostReport {
        kernel: one("KERNEL"),
        arch: one("ARCH"),
        os: one("OS"),
        ram_mb: number(&one("RAM_KB")) / 1024,
        disk_free_mb: number(&one("DISK_KB")) / 1024,
        ipv4: one("IPV4"),
        privilege: one("PRIVILEGE"),
        systemd: one("SYSTEMD") == "1",
        listening,
        installed: Some(installed).filter(|v| !v.is_empty()),
        service: one("SERVICE"),
        openssh: one("OPENSSH"),
    }
}

/// The ports of [`MAIL_PORTS`] that another program than Stalwart holds.
#[must_use]
pub fn ports_in_the_way(report: &HostReport) -> Vec<(u16, String)> {
    MAIL_PORTS
        .iter()
        .filter_map(|(port, _)| report.listening.iter().find(|(p, program)| p == port && !program.starts_with("stalwart")))
        .cloned()
        .collect()
}

/// The checks of the host check: what stops the install (`Fail`), what is worth a word (`Warn`),
/// and the plain facts (`Ok`).
#[must_use]
pub fn host_checks(report: &HostReport) -> Vec<Check> {
    let mut checks = Vec::new();
    if report.kernel != "Linux" {
        checks.push(Check::new("system", Level::Fail, Words::new("azworkspace-check-not-linux").arg("system", &report.kernel)));
    } else {
        checks.push(Check::new("system", Level::Ok, Words::new("azworkspace-check-system").arg("os", &report.os).arg("cpu", &report.arch)));
    }
    if let Err(words) = triple_for(&report.arch) {
        checks.push(Check::new("cpu", Level::Fail, words));
    }
    if report.privilege == "none" {
        checks.push(Check::new("privilege", Level::Fail, Words::new("azworkspace-check-no-privilege")));
    }
    if !report.systemd {
        checks.push(Check::new("systemd", Level::Fail, Words::new("azworkspace-check-no-systemd")));
    }
    if report.disk_free_mb > 0 && report.disk_free_mb < 2048 {
        checks.push(Check::new("disk", Level::Fail, Words::new("azworkspace-check-disk-small").arg("free", report.disk_free_mb)));
    } else {
        checks.push(Check::new("disk", Level::Ok, Words::new("azworkspace-check-disk").arg("free", report.disk_free_mb / 1024)));
    }
    if report.ram_mb > 0 && report.ram_mb < 1024 {
        checks.push(Check::new("memory", Level::Warn, Words::new("azworkspace-check-memory-small").arg("ram", report.ram_mb)));
    }
    for (port, program) in ports_in_the_way(report) {
        checks.push(Check::new(
            &format!("port-{port}"),
            Level::Fail,
            Words::new("azworkspace-check-port-taken").arg("port", port).arg("program", if program.is_empty() { "?" } else { &program }),
        ));
    }
    if let Some(version) = &report.installed {
        checks.push(Check::new("installed", Level::Ok, Words::new("azworkspace-check-installed").arg("version", version)).fixed_by(Fix::InstallAgain));
    }
    checks
}

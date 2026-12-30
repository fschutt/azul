//! Stalwart on a server, as a plan: the scripts of the install (small steps, each safe to run
//! again), the configuration Stalwart is given, and the readers of what the server prints.
//!
//! This module does nothing: it builds text and reads text. [`crate::stalwart_ssh`] runs the
//! scripts over a connection. A script prints `KEY=value` lines and ends with `AZ-STATE=changed`
//! or `AZ-STATE=unchanged`, so a second run says "nothing to do" and the app can show it.
//!
//! What a script may rely on: a Linux server with systemd and either root or `sudo` without a
//! password. What it does not do: touch other software, open a port that is closed in a firewall
//! that is switched off, or delete data.
//!
//! The server's own secrets (the administrator's secret, a generated mailbox password) are made
//! ON the server, from its random source, and stay there: the app never makes one and never sees
//! the administrator's secret unless the user asks for it ([`reveal_script`]). A script goes to
//! the standard input of `sh -s`, never into an argument list. A password the user typed is the
//! only secret that is ever in a script; [`StepScript::shown`] is the same text with it blanked:
//! that is what the app shows and logs.

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    checks::{Check, Fix, Level},
    dns::normalize_name,
    dns_records::{mail_host, DkimAlgorithm, DkimKey},
    limits::Limits,
    mail_admin::{place_of_password, Place, PUT_PASSWORD},
    stalwart_approved::Approved,
    stalwart_files::{self, Program, ReleaseFile},
    words::{redact_hex_runs, Outcome, Words},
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
/// Where the install puts its files on the server.
pub const ROOT: &str = "/opt/stalwart";
/// The loopback address of the server's administration (the tool talks to it, nothing else).
pub const ADMIN_URL: &str = "http://127.0.0.1:8080";

/// A password the user typed, or one the server made and printed once: never shown, never logged,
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

/// One step: its script, and the same script with every secret blanked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepScript {
    pub id: StepId,
    pub script: String,
    pub shown: String,
}

/// What a script says about itself on its last line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepState {
    /// It changed something on the server.
    Changed,
    /// It found everything as wanted and did nothing.
    Unchanged,
}

/// The state a script printed (`Changed` when it printed none: that is the careful answer).
#[must_use]
pub fn parse_state(stdout: &str) -> StepState {
    match stdout.lines().rev().find_map(|l| l.trim().strip_prefix("AZ-STATE=")) {
        Some("unchanged") => StepState::Unchanged,
        _ => StepState::Changed,
    }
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

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in values {
        text = text.replace(&format!("@@{name}@@"), value);
    }
    text
}

/// A shell function: 192 bits from the server's random source as 48 hexadecimal digits. Empty when
/// the source is not there (the caller checks).
const MAKE_SECRET: &str = "make_secret() { head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \\n'; }";

/// A shell function: the line of the server's environment for a secret of the administrator. The server gets its hash and never the secret, so nobody
/// who reads its environment or its file signs in with it. (192 random bits need no slow hash.) It fails when there is no hash.
pub const ADMIN_LINE: &str = r#"admin_line() {
  HASH=$(printf '%s' "$1" | openssl dgst -sha256 -binary | openssl base64 -A)
  if [ "${#HASH}" != 44 ]; then echo 'AZ-ERROR=no-hash' >&2; return 1; fi
  printf 'STALWART_RECOVERY_ADMIN=admin:{SHA256}%s\n' "$HASH"
}"#;

/// What stands in a mailbox plan where the server puts the password it made.
pub const PASSWORD_PLACEHOLDER: &str = "@@PASSWORD@@";

/// The first lines of every script: `$SUDO` is empty for root and `sudo -n` for another user. What a script writes can be read by its own user
/// alone. Example: the plan of a new mailbox, with the password in it. A file or folder that others have to read gets its mode by name
/// (`install -m 0644`).
pub(crate) const PRELUDE: &str = "umask 077\nset -eu\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n";

pub use crate::mail_admin::CLI_FUNCTION;

/// The walls of the mail server, which reads letters from everyone: each line stands in its unit, and the short run in recovery mode has the same
/// ones. A system call that is missing answers as in a kernel that has none.
pub(crate) const WALLS: [&str; 32] = [
    "AmbientCapabilities=CAP_NET_BIND_SERVICE",
    "CapabilityBoundingSet=CAP_NET_BIND_SERVICE",
    "NoNewPrivileges=true",
    "LockPersonality=true",
    "MemoryDenyWriteExecute=true",
    "SystemCallArchitectures=native",
    "SystemCallFilter=@system-service",
    "SystemCallFilter=~@aio @keyring @setuid splice vmsplice tee userfaultfd process_vm_readv process_vm_writev process_madvise kcmp pidfd_getfd name_to_handle_at personality remap_file_pages",
    "SystemCallErrorNumber=ENOSYS",
    "RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX",
    "RestrictNamespaces=true",
    "RestrictRealtime=true",
    "RestrictSUIDSGID=true",
    "RemoveIPC=true",
    "PrivateDevices=true",
    "PrivateTmp=true",
    "ProtectClock=true",
    "ProtectControlGroups=true",
    "ProtectHome=true",
    "ProtectHostname=true",
    "ProtectKernelLogs=true",
    "ProtectKernelModules=true",
    "ProtectKernelTunables=true",
    "ProtectProc=invisible",
    "ProtectSystem=strict",
    "ReadWritePaths=/var/lib/stalwart",
    "LogsDirectory=stalwart",
    "UMask=0027",
    "LimitCORE=0",
    "LimitNOFILE=65536",
    "TasksMax=4096",
    "MemoryMax=80%",
];

fn walls_of_the_unit() -> String {
    WALLS.join("\n")
}

fn walls_of_the_recovery() -> String {
    WALLS.map(|line| format!("-p '{line}'")).join(" ")
}

/// Runs a block with the server in recovery mode, and starts it normally again however the block
/// ends.
const RECOVERY_SESSION: &str = r#"$SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true
$SUDO systemctl stop stalwart-recovery.service >/dev/null 2>&1 || true
finish() {
  $SUDO systemctl stop stalwart-recovery.service >/dev/null 2>&1 || true
  $SUDO systemctl start stalwart.service
}
trap finish EXIT
$SUDO systemd-run --quiet --collect --unit=stalwart-recovery -p User=stalwart @@WALLS@@ -p EnvironmentFile=/etc/stalwart/stalwart.env -p Environment=STALWART_RECOVERY_MODE=1 -p Environment=STALWART_RECOVERY_MODE_PORT=8080 /opt/stalwart/bin/stalwart --config=/etc/stalwart/config.json
for _ in $(seq 1 90); do
  curl -s -o /dev/null http://127.0.0.1:8080/healthz/live && break
  sleep 1
done
if ! curl -s -o /dev/null http://127.0.0.1:8080/healthz/live; then
  echo 'AZ-ERROR=recovery-mode-not-up' >&2
  $SUDO journalctl -u stalwart-recovery.service -n 20 --no-pager >&2 || true
  exit 30
fi
# something answers: it has to be the mail server
mail_server_listens
"#;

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
for t in curl tar xz sha256sum openssl; do command -v "$t" >/dev/null 2>&1 || echo "MISSING=$t"; done
for p in apt-get dnf; do command -v "$p" >/dev/null 2>&1 && { echo "PACKAGES=$p"; break; }; done
$SUDO ss -ltnpH 2>/dev/null | awk '{ print "LISTEN=" $4 " " $NF }'
echo "INSTALLED=$(/opt/stalwart/bin/stalwart --version 2>/dev/null | head -1)"
echo "SERVICE=$(systemctl is-active stalwart.service 2>/dev/null || true)"
echo "OPENSSH=$( { /usr/sbin/sshd -V 2>&1; sshd -V 2>&1; ssh -V 2>&1; } | grep -m1 -o 'OpenSSH_[0-9][0-9.p]*' || true)"
"#;

/// Shell functions the steps that write files share. They read `MODE`, `SUDO`, `TMP` and the
/// counters `CHANGED`, `MISSING` and `DRIFT` (set to 0 before the first call). A look reports what
/// would be done and does none of it. `put` takes its text from a FILE (`put ... < file`): a pipe
/// would run it in a subshell and lose the counters.
pub(crate) const FILE_FUNCTIONS: &str = r#"want_dir() {
  # want_dir <mode> <owner> <group> <path>...: a folder with that mode and owner; a look only reports
  mode=$1; owner=$2; group=$3; shift 3
  for d in "$@"; do
    if [ "${MODE:-apply}" = check ]; then
      if ! $SUDO test -d "$d"; then
        echo "AZ-MISSING=dir:$d"; MISSING=$((MISSING + 1))
      elif [ "$($SUDO stat -c '%a %U:%G' "$d" 2>/dev/null || true)" != "${mode#0} $owner:$group" ]; then
        echo "AZ-DRIFT=dir:$d"; DRIFT=$((DRIFT + 1))
      fi
    else
      $SUDO install -d -m "$mode" -o "$owner" -g "$group" "$d"
    fi
  done
}
put() {
  # put <mode> <owner:group> <file>: the new text is on the standard input; the file is written only when it differs
  cat > "$TMP/new"
  if ! $SUDO test -f "$3"; then
    if [ "${MODE:-apply}" = check ]; then
      echo "AZ-MISSING=file:$3"; MISSING=$((MISSING + 1))
    else
      $SUDO install -m "$1" -o "${2%%:*}" -g "${2##*:}" "$TMP/new" "$3"
      CHANGED=1
    fi
  elif ! $SUDO cmp -s "$TMP/new" "$3" || [ "$($SUDO stat -c '%a %U:%G' "$3" 2>/dev/null || true)" != "${1#0} $2" ]; then
    if [ "${MODE:-apply}" = check ]; then
      echo "AZ-DRIFT=file:$3"; DRIFT=$((DRIFT + 1))
    else
      $SUDO install -m "$1" -o "${2%%:*}" -g "${2##*:}" "$TMP/new" "$3"
      CHANGED=1
    fi
  fi
}
"#;

const DOWNLOAD: &str = r#"@@PRELUDE@@VER=@@VERSION@@
CLI_VER=@@CLI_VERSION@@
TRIPLE=@@TRIPLE@@
DIR="/opt/stalwart/releases/$VER-$CLI_VER"
REPLACE=@@REPLACE@@
CUR=$(readlink /opt/stalwart/bin 2>/dev/null || true)
# the checksums of the two files, written when they were installed; a file that was changed since is drift
BAD=''
if [ -n "$CUR" ] && [ -f "$CUR/SHA256SUMS" ]; then
  BAD=$( (cd "$CUR" && sha256sum -c SHA256SUMS 2>/dev/null | sed -n 's/: FAILED.*$//p') || true )
fi
# a server that has another release keeps it: a new server program changes the data when it starts, so only the upgrade replaces it
if [ -n "$CUR" ] && [ "$CUR" != "$DIR" ] && [ "$REPLACE" != 1 ]; then
  if [ -x "$CUR/stalwart" ] && [ -x "$CUR/stalwart-cli" ] && [ -z "$BAD" ]; then
    echo "VERSION=$("$CUR/stalwart" --version | head -1)"
    echo 'AZ-STATE=unchanged'
    exit 0
  fi
  if [ "${MODE:-apply}" = check ]; then
    echo "AZ-DRIFT=version:${CUR##*/}"
    for f in $BAD; do echo "AZ-DRIFT=checksum:$f"; done
    echo 'AZ-STATE=drift'
    exit 0
  fi
  echo "AZ-ERROR=other-release:${CUR##*/}" >&2
  exit 24
fi
if [ -x "$DIR/stalwart" ] && [ -x "$DIR/stalwart-cli" ] && [ "$CUR" = "$DIR" ] && [ -z "$BAD" ]; then
  echo "VERSION=$("$DIR/stalwart" --version | head -1)"
  echo 'AZ-STATE=unchanged'
  exit 0
fi
if [ "${MODE:-apply}" = check ]; then
  if [ -n "$BAD" ]; then
    for f in $BAD; do echo "AZ-DRIFT=checksum:$f"; done
    echo 'AZ-STATE=drift'
  else
    echo 'AZ-STATE=needed'
  fi
  exit 0
fi
# the hashes are known before the download, or nothing is downloaded
if [ @@SERVER_COUNT@@ = 0 ]; then echo "AZ-ERROR=not-checked:$VER" >&2; exit 23; fi
if [ @@TOOL_COUNT@@ = 0 ]; then echo "AZ-ERROR=not-checked:$CLI_VER" >&2; exit 23; fi
@@GUARD@@if ! may_replace; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
MISSING=''
for t in curl tar xz sha256sum openssl; do command -v "$t" >/dev/null 2>&1 || MISSING="$MISSING $t"; done
if [ -n "$MISSING" ]; then
  if command -v apt-get >/dev/null 2>&1; then
    (umask 022; $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq curl xz-utils openssl ca-certificates tar coreutils >/dev/null)
  elif command -v dnf >/dev/null 2>&1; then
    (umask 022; $SUDO dnf install -y -q curl xz openssl ca-certificates tar coreutils >/dev/null)
  else
    echo "AZ-ERROR=missing-tools:$MISSING" >&2
    exit 20
  fi
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
get() {
  # get <file> (<sha256> <size> <address>)...: the first address that has a file with its hash
  file=$1; shift
  code=download
  while [ $# -ge 3 ]; do
    want=$1; size=$2; url=$3; shift 3
    rm -f "$TMP/$file"
    curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 --connect-timeout 20 --max-time 900 --max-filesize "$size" -o "$TMP/$file" "$url" || continue
    got=$(sha256sum "$TMP/$file" | awk '{ print $1 }')
    if [ "$want" = "$got" ]; then return 0; fi
    code=checksum
  done
  rm -f "$TMP/$file"
  echo "AZ-ERROR=$code:$file" >&2
  exit 21
}
get stalwart.tar.gz @@SERVER_FILES@@
get cli.tar.xz @@TOOL_FILES@@
mkdir "$TMP/s" "$TMP/c"
tar -xzf "$TMP/stalwart.tar.gz" -C "$TMP/s"
tar -xJf "$TMP/cli.tar.xz" -C "$TMP/c"
S=$(find "$TMP/s" -type f -name stalwart | head -1)
C=$(find "$TMP/c" -type f -name stalwart-cli | head -1)
if [ -z "$S" ] || [ -z "$C" ]; then echo 'AZ-ERROR=archive' >&2; exit 22; fi
# the service runs the program as a user of its own, so the folders are open to all
$SUDO install -d -m 0755 /opt/stalwart /opt/stalwart/releases "$DIR"
$SUDO install -m 0755 "$S" "$DIR/stalwart"
$SUDO install -m 0755 "$C" "$DIR/stalwart-cli"
(cd "$DIR" && sha256sum stalwart stalwart-cli) | $SUDO tee "$DIR/SHA256SUMS" >/dev/null
$SUDO chmod 0644 "$DIR/SHA256SUMS"
# the download took a while: is it still allowed?
if ! may_replace; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
$SUDO ln -sfn "$DIR" /opt/stalwart/bin
echo "VERSION=$("$DIR/stalwart" --version | head -1)"
echo 'AZ-STATE=changed'
"#;

const SERVICE: &str = r#"@@PRELUDE@@MAIL_HOST=@@MAIL_HOST@@
@@MAKE_SECRET@@
@@ADMIN_LINE@@
# the administrator's secret is made on this server once and kept in its file; a second run reads it back
SECRET=''
if $SUDO test -r /etc/stalwart/cli.env; then
  SECRET=$($SUDO sed -n 's/^STALWART_PASSWORD=//p' /etc/stalwart/cli.env | head -n 1)
fi
if [ -z "$SECRET" ]; then
  # a look makes no secret: the stand-in is never written anywhere
  if [ "${MODE:-apply}" = check ]; then SECRET=$(printf '%032d' 0); else SECRET=$(make_secret); fi
fi
if [ "${#SECRET}" -lt 32 ]; then echo 'AZ-ERROR=no-random' >&2; exit 1; fi
CHANGED=0
MISSING=0
DRIFT=0
if ! id -u stalwart >/dev/null 2>&1; then
  if [ "${MODE:-apply}" = check ]; then
    echo 'AZ-MISSING=user:stalwart'
    MISSING=$((MISSING + 1))
  else
    NOLOGIN=$(command -v nologin || echo /bin/false)
    $SUDO useradd --system --home-dir /var/lib/stalwart --shell "$NOLOGIN" stalwart
  fi
  CHANGED=1
fi
@@FILE_FUNCTIONS@@want_dir 0750 stalwart stalwart /var/lib/stalwart /var/lib/stalwart/data
want_dir 0750 root stalwart /etc/stalwart /etc/stalwart/tls
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
# put reads its text from a file, not from a pipe: a pipe runs it in a subshell and the counters would be lost
printf '%s\n' '{"@type":"RocksDb","path":"/var/lib/stalwart/data"}' > "$TMP/text"
put 0640 root:stalwart /etc/stalwart/config.json < "$TMP/text"
admin_line "$SECRET" > "$TMP/text"
printf 'STALWART_PUBLIC_URL=https://%s\n' "$MAIL_HOST" >> "$TMP/text"
put 0640 root:stalwart /etc/stalwart/stalwart.env < "$TMP/text"
printf 'STALWART_URL=http://127.0.0.1:8080\nSTALWART_USER=admin\nSTALWART_PASSWORD=%s\n' "$SECRET" > "$TMP/text"
put 0600 root:root /etc/stalwart/cli.env < "$TMP/text"
if ! $SUDO test -s /etc/stalwart/tls/cert.pem; then
  if [ "${MODE:-apply}" = check ]; then
    echo 'AZ-MISSING=file:/etc/stalwart/tls/cert.pem'; MISSING=$((MISSING + 1))
  else
    $SUDO openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 90 \
      -keyout "$TMP/key.pem" -out "$TMP/cert.pem" -subj "/CN=$MAIL_HOST" -addext "subjectAltName=DNS:$MAIL_HOST" >/dev/null 2>&1
    $SUDO install -m 0644 -o root -g stalwart "$TMP/cert.pem" /etc/stalwart/tls/cert.pem
    $SUDO install -m 0640 -o root -g stalwart "$TMP/key.pem" /etc/stalwart/tls/key.pem
    CHANGED=1
  fi
fi
put 0644 root:root /etc/systemd/system/stalwart.service <<'UNIT'
[Unit]
Description=Stalwart Mail Server (set up by Azlin Workspace)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=stalwart
Group=stalwart
EnvironmentFile=/etc/stalwart/stalwart.env
ExecStart=/opt/stalwart/bin/stalwart --config=/etc/stalwart/config.json
@@WALLS@@
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
UNIT
if [ "${MODE:-apply}" = check ]; then
  if [ "$DRIFT" -gt 0 ]; then echo 'AZ-STATE=drift'
  elif [ "$MISSING" -gt 0 ]; then echo 'AZ-STATE=needed'
  else echo 'AZ-STATE=unchanged'; fi
  exit 0
fi
if [ "$CHANGED" = 1 ]; then
  $SUDO systemctl daemon-reload
  $SUDO systemctl enable stalwart.service >/dev/null 2>&1
  echo 'AZ-STATE=changed'
else
  echo 'AZ-STATE=unchanged'
fi
"#;

const CONFIGURE: &str = r#"@@PRELUDE@@@@CLI@@DOMAIN=@@DOMAIN@@
# somebody else listens where the server is administered: this is said, and the server keeps running
if [ "$(admin_port)" = other ]; then mail_server_listens; fi
if [ "$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)" = active ] && cli query NetworkListener --json --fields name 2>/dev/null | grep -q '"https"'; then
  if [ "${MODE:-apply}" = check ]; then
    # done; the rest of the plan is read back, so that a listener or the domain taken away is seen
    LISTENERS=$(cli query NetworkListener --json --fields name 2>/dev/null || true)
    DRIFT=0
    for n in @@LISTENER_NAMES@@; do
      if ! printf '%s\n' "$LISTENERS" | grep -q "\"$n\""; then echo "AZ-DRIFT=listener:$n"; DRIFT=$((DRIFT + 1)); fi
    done
    if ! cli query Domain --json --fields name 2>/dev/null | grep -q "\"$DOMAIN\""; then echo "AZ-DRIFT=domain:$DOMAIN"; DRIFT=$((DRIFT + 1)); fi
    if [ -z "$(cli query DkimSignature --json --fields selector 2>/dev/null || true)" ]; then echo 'AZ-DRIFT=dkim:none'; DRIFT=$((DRIFT + 1)); fi
@@POSTMASTER_LOOK@@@@DOORS_LOOK@@    if [ "$DRIFT" -gt 0 ]; then echo 'AZ-STATE=drift'; else echo 'AZ-STATE=unchanged'; fi
    exit 0
  fi
  REPAIRED=0
@@POSTMASTER_REPAIR@@@@DOORS_REPAIR@@  if [ "$REPAIRED" = 1 ]; then echo 'AZ-STATE=changed'; else echo 'AZ-STATE=unchanged'; fi
  exit 0
fi
if [ "${MODE:-apply}" = check ]; then
  echo 'AZ-STATE=needed'
  exit 0
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
cat > "$TMP/with-certificate.ndjson" <<'PLAN'
@@PLAN_WITH_CERTIFICATE@@PLAN
cat > "$TMP/without-certificate.ndjson" <<'PLAN'
@@PLAN_WITHOUT_CERTIFICATE@@PLAN
@@RECOVERY@@
if [ -z "$(cli query Certificate --json --fields id 2>/dev/null)" ]; then PLAN="$TMP/with-certificate.ndjson"; else PLAN="$TMP/without-certificate.ndjson"; fi
cli apply --file "$PLAN" --dry-run >/dev/null
cli apply --file "$PLAN"
@@DOORS_FIRST@@echo 'AZ-STATE=changed'
"#;

const FIREWALL: &str = r#"@@PRELUDE@@PORTS='@@PORTS@@'
FW=none
if command -v ufw >/dev/null 2>&1 && $SUDO ufw status 2>/dev/null | grep -q 'Status: active'; then
  FW=ufw
elif command -v firewall-cmd >/dev/null 2>&1 && $SUDO firewall-cmd --state >/dev/null 2>&1; then
  FW=firewalld
fi
echo "FIREWALL=$FW"
port_open() {
  case "$FW" in
    ufw) $SUDO ufw status 2>/dev/null | grep -Eq "^$1/tcp[[:space:]]+ALLOW" ;;
    firewalld) $SUDO firewall-cmd --query-port="$1/tcp" >/dev/null 2>&1 ;;
    *) return 0 ;;
  esac
}
STATE=unchanged
RELOAD=0
for p in $PORTS; do
  if port_open "$p"; then continue; fi
  if [ "${MODE:-apply}" = check ]; then
    echo "AZ-MISSING=port:$p"
    STATE=needed
    continue
  fi
  if [ "$FW" = ufw ]; then
    $SUDO ufw allow "$p/tcp" >/dev/null
  else
    $SUDO firewall-cmd --permanent --add-port="$p/tcp" >/dev/null
    RELOAD=1
  fi
  STATE=changed
done
if [ "$RELOAD" = 1 ]; then $SUDO firewall-cmd --reload >/dev/null; fi
echo "AZ-STATE=$STATE"
"#;

const HEALTH: &str = r#"set -u
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
@@CLI@@
echo "SERVICE=$($SUDO systemctl is-active stalwart.service 2>/dev/null || true)"
CODE=000
for _ in $(seq 1 @@WAIT@@); do
  # an answer counts only when it comes from the mail server
  if [ "$(admin_port)" = own ]; then CODE=$(curl -s --noproxy '*' -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null); fi
  [ "$CODE" = 200 ] && break
  sleep 1
done
echo "READY=$CODE"
echo "VERSION=$(/opt/stalwart/bin/stalwart --version 2>/dev/null | head -1)"
$SUDO ss -ltnpH 2>/dev/null | awk '{ print "LISTEN=" $4 " " $NF }'
echo "DISK_PCT=$(df -Pk /var/lib 2>/dev/null | awk 'NR==2 { gsub("%", "", $5); print $5 }')"
CERT=$(echo | openssl s_client -connect 127.0.0.1:443 -servername @@MAIL_HOST@@ 2>/dev/null | openssl x509 2>/dev/null || true)
if [ -n "$CERT" ]; then
  if [ "$(printf '%s\n' "$CERT" | openssl x509 -noout -issuer 2>/dev/null | sed 's/^issuer= *//')" = "$(printf '%s\n' "$CERT" | openssl x509 -noout -subject 2>/dev/null | sed 's/^subject= *//')" ]; then echo 'CERT_SELF=1'; else echo 'CERT_SELF=0'; fi
  if printf '%s\n' "$CERT" | openssl x509 -noout -checkend 1209600 >/dev/null 2>&1; then echo 'CERT_FRESH=1'; else echo 'CERT_FRESH=0'; fi
else
  echo 'CERT_NONE=1'
fi
@@KEYS@@"#;

/// Reading the keys and the domains out of the server: one JSON object per line, each line with a prefix.
const KEYS: &str = r#"cli query Domain --json --fields name 2>/dev/null | sed 's/^/DOMAIN=/' || true
for _ in $(seq 1 20); do
  OUT=$(cli query DkimSignature --json --fields selector,publicKey,stage,domainId 2>/dev/null || true)
  [ -n "$OUT" ] && break
  sleep 1
done
printf '%s\n' "$OUT" | sed 's/^/DKIM=/'
"#;

/// A listener the server gets: name, protocol, the address it binds to, TLS from the first byte.
struct Listener {
    name: &'static str,
    protocol: &'static str,
    bind: &'static str,
    implicit_tls: bool,
    /// The port is open to the world (and in the firewall); the administration one is not.
    public: bool,
}

static LISTENERS: [Listener; 7] = [
    Listener { name: "smtp", protocol: "smtp", bind: "[::]:25", implicit_tls: false, public: true },
    Listener { name: "submission", protocol: "smtp", bind: "[::]:587", implicit_tls: false, public: true },
    Listener { name: "submissions", protocol: "smtp", bind: "[::]:465", implicit_tls: true, public: true },
    Listener { name: "imaps", protocol: "imap", bind: "[::]:993", implicit_tls: true, public: true },
    Listener { name: "http", protocol: "http", bind: "[::]:80", implicit_tls: false, public: true },
    Listener { name: "https", protocol: "http", bind: "[::]:443", implicit_tls: true, public: true },
    Listener { name: "admin", protocol: "http", bind: "127.0.0.1:8080", implicit_tls: false, public: false },
];

/// The public ports of the mail server, with what each is for (the words key is the check's).
pub static MAIL_PORTS: [(u16, &str); 6] = [
    (25, "smtp"),
    (587, "submission"),
    (465, "submissions"),
    (993, "imaps"),
    (80, "http"),
    (443, "https"),
];

fn public_ports() -> String {
    LISTENERS
        .iter()
        .filter(|l| l.public)
        .filter_map(|l| l.bind.rsplit(':').next())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The configuration Stalwart is given in recovery mode, one JSON object per line. The domain
/// signs with keys the server makes itself (`dkimManagement: Automatic`) and its DNS is ours to
/// manage (`Manual`): the app puts the records where the user's provider takes them.
#[must_use]
pub fn config_plan(spec: &Spec, with_certificate: bool) -> String {
    let mut lines = vec![serde_json::json!({
        "@type": "upsert", "object": "Domain", "matchOn": ["name"],
        "value": { "dom": {
            "name": spec.domain,
            "certificateManagement": { "@type": "Manual" },
            "dkimManagement": { "@type": "Automatic" },
            "dnsManagement": { "@type": "Manual" },
        } },
    })];
    let mut settings = serde_json::json!({ "defaultDomainId": "#dom", "defaultHostname": spec.mail_host });
    if with_certificate {
        lines.push(serde_json::json!({
            "@type": "create", "object": "Certificate",
            "value": { "cert": {
                "certificate": { "@type": "File", "filePath": "/etc/stalwart/tls/cert.pem" },
                "privateKey": { "@type": "File", "filePath": "/etc/stalwart/tls/key.pem" },
            } },
        }));
        settings["defaultCertificateId"] = serde_json::json!("#cert");
    }
    lines.push(serde_json::json!({ "@type": "update", "object": "SystemSettings", "value": settings }));
    for listener in &LISTENERS {
        lines.push(serde_json::json!({
            "@type": "upsert", "object": "NetworkListener", "matchOn": ["name"],
            "value": { format!("ln-{}", listener.name): {
                "name": listener.name,
                "protocol": listener.protocol,
                "bind": { listener.bind: true },
                "implicitTls": listener.implicit_tls,
            } },
        }));
    }
    // The address the DMARC line of the app names for the reports (`rua=mailto:postmaster@...`) has to
    // take mail, or every report bounces. A group has an address and no password, and the server
    // watches `postmaster@*` by default and reads the reports that come in there.
    lines.push(crate::stalwart_postmaster::group_line("#dom"));
    let mut text = String::new();
    for line in lines {
        text.push_str(&line.to_string());
        text.push('\n');
    }
    text
}

/// The local part of the address the reports and the notes of other servers go to.
pub const POSTMASTER: &str = "postmaster";

/// The plan that adds one mailbox to the domain with the id `domain_id`. An account is the same one only when its name AND its domain are
/// the same: matched by the name alone, a new `anna@second.example` took `anna@first.example` over, with a new password (seen on a real
/// 1.3.2). With no `password` the
/// server makes one ([`mailbox_script`] puts it in and prints it once); with one, it is the one
/// the user typed.
#[must_use]
pub fn mailbox_plan(local_part: &str, domain_id: &str, password: Option<&Secret>) -> String {
    let secret = password.map_or(PASSWORD_PLACEHOLDER, Secret::expose);
    let line = serde_json::json!({
        "@type": "upsert", "object": "Account", "matchOn": ["name", "domainId"],
        "value": { format!("usr-{local_part}"): {
            "@type": "User", "name": local_part, "domainId": domain_id,
            "credentials": { "0": { "@type": "Password", "secret": secret } },
        } },
    });
    format!("{line}\n")
}

/// A heredoc body must not hold its own end marker.
fn heredoc_safe(text: &str) -> bool {
    !text.lines().any(|l| l.trim() == "PLAN" || l.trim() == "UNIT")
}

/// A step's script. No secret of the app is in it (the server makes its own), so the shown text is
/// the script itself.
fn secured(id: StepId, script: String) -> StepScript {
    StepScript { id, shown: script.clone(), script }
}

/// Whether a script changes the server or only looks at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mode {
    /// Does the step (what the install runs).
    Apply,
    /// Changes nothing and ends with `AZ-STATE=unchanged`, `needed` or `drift`: the question "is it
    /// done?", asked of the real server.
    Check,
}

/// The first lines of a script for `mode`. A look sets `MODE=check`; the scripts read
/// `${MODE:-apply}`, so the text of an apply script is the same as it always was.
fn prelude(mode: Mode) -> String {
    match mode {
        Mode::Apply => PRELUDE.to_string(),
        Mode::Check => format!("{PRELUDE}MODE=check\n"),
    }
}

/// The script of one step. `triple` comes from the host check ([`triple_for`]).
///
/// # Errors
///
/// A text that cannot be put into a script.
pub fn script_for(step: StepId, spec: &Spec, triple: &str) -> Outcome<StepScript> {
    script_for_mode(step, spec, triple, Mode::Apply)
}

/// The script of one step, as an apply or as a look. In a look the step changes nothing on the
/// server (no file, no user, no secret, no firewall rule) and prints `AZ-STATE=` with
/// `unchanged` (done and as wanted), `needed` (not done) or `drift` (done, but different), and one
/// `AZ-DRIFT=<code>:<detail>` line for each difference and `AZ-MISSING=<code>:<detail>` line for
/// each part that is not there. The lines name files, folders, ports and versions, never a value.
///
/// # Errors
///
/// A text that cannot be put into a script, or a step that has no script on the server
/// (`azworkspace-install-step-has-no-script`): `Deliver`, `Drive` and `SyncRule` need what the
/// caller has ([`crate::server_files`]), `Names` is not on the server.
pub fn script_for_mode(step: StepId, spec: &Spec, triple: &str, mode: Mode) -> Outcome<StepScript> {
    let plan_with = config_plan(spec, true);
    let plan_without = config_plan(spec, false);
    if !heredoc_safe(&plan_with) || !heredoc_safe(&plan_without) {
        return Err(Words::new("azworkspace-install-script-unsafe"));
    }
    let prelude = prelude(mode);
    let looks = matches!(mode, Mode::Check);
    // a step that only reads says so in a look
    let unchanged = if looks { "echo 'AZ-STATE=unchanged'\n" } else { "" };
    let script = match step {
        StepId::Connect => "echo 'AZ-STATE=unchanged'\n".to_string(),
        StepId::HostCheck => format!("{}{unchanged}", probe_script()),
        StepId::Download => download_script(spec, triple, &prelude, None),
        StepId::Service => fill(SERVICE, &[("PRELUDE", &prelude), ("MAIL_HOST", &sh_quote(&spec.mail_host)), ("MAKE_SECRET", MAKE_SECRET), ("ADMIN_LINE", ADMIN_LINE), ("FILE_FUNCTIONS", FILE_FUNCTIONS), ("WALLS", &walls_of_the_unit())]),
        StepId::Configure => fill(
            CONFIGURE,
            &[
                ("PRELUDE", &prelude),
                ("CLI", CLI_FUNCTION),
                ("DOMAIN", &sh_quote(&spec.domain)),
                ("LISTENER_NAMES", &listener_names()),
                ("POSTMASTER_LOOK", &crate::stalwart_postmaster::look()),
                ("POSTMASTER_REPAIR", &crate::stalwart_postmaster::repair()),
                ("DOORS_LOOK", &crate::stalwart_doors::look()),
                ("DOORS_REPAIR", &crate::stalwart_doors::repair()),
                ("DOORS_FIRST", &crate::stalwart_doors::first()),
                ("RECOVERY", &fill(RECOVERY_SESSION, &[("WALLS", &walls_of_the_recovery())])),
                ("PLAN_WITH_CERTIFICATE", &plan_with),
                ("PLAN_WITHOUT_CERTIFICATE", &plan_without),
            ],
        ),
        StepId::Firewall => fill(FIREWALL, &[("PRELUDE", &prelude), ("PORTS", &public_ports())]),
        StepId::Verify => format!("{}{unchanged}", health_script(spec, true)),
        StepId::Deliver | StepId::Names | StepId::Drive | StepId::SyncRule => {
            return Err(Words::new("azworkspace-install-step-has-no-script").arg("step", step.name()));
        }
    };
    Ok(secured(step, script))
}

/// The script that puts the release of `spec` in the place of the one the server has. Only the upgrade runs it, after its steps
/// Stop and Backup. `guard` is the text of the shell function `may_replace`, which says whether the server is still stopped with its
/// data copied: the script asks it before the download and again before it changes the link, and stops with `AZ-ERROR=not-held` when
/// it says no.
///
/// # Errors
///
/// No checked file of the release is known for `triple` (`azworkspace-install-not-checked`).
pub fn replace_script(spec: &Spec, triple: &str, guard: &str) -> Outcome<StepScript> {
    spec.files_for(triple)?;
    Ok(secured(StepId::Download, download_script(spec, triple, PRELUDE, Some(guard))))
}

/// What a script of the set-up says to "may the program be replaced": it only gets there when there is nothing to replace.
const NO_GUARD: &str = "may_replace() { return 0; }\n";

/// The script of the Download step. On a server that has another release it changes nothing, unless it is the replace of an upgrade
/// (`replace` is its guard). A release without a checked file still gets a script: on a server that has the release it
/// says `unchanged`, on any other it stops with `AZ-ERROR=not-checked` before it fetches anything.
fn download_script(spec: &Spec, triple: &str, prelude: &str, replace: Option<&str>) -> String {
    let texts = |program: Program, version: &str| {
        let builds = stalwart_files::find_all(&spec.files, program, version, triple);
        let each = builds.iter().flat_map(|file| file.addresses.iter().map(move |a| format!("{} {} {}", file.sha256, file.size, sh_quote(a))));
        (builds.len().to_string(), each.collect::<Vec<_>>().join(" "))
    };
    let (server_count, server_files) = texts(Program::Server, &spec.release.stalwart);
    let (tool_count, tool_files) = texts(Program::Tool, &spec.release.cli);
    fill(
        DOWNLOAD,
        &[
            ("PRELUDE", prelude),
            ("REPLACE", if replace.is_some() { "1" } else { "0" }),
            ("GUARD", replace.unwrap_or(NO_GUARD)),
            ("VERSION", &sh_quote(&spec.release.stalwart)),
            ("CLI_VERSION", &sh_quote(&spec.release.cli)),
            ("TRIPLE", &sh_quote(triple)),
            ("SERVER_COUNT", &server_count),
            ("SERVER_FILES", &server_files),
            ("TOOL_COUNT", &tool_count),
            ("TOOL_FILES", &tool_files),
        ],
    )
}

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

/// Reads what a look printed. Codes are cut to `limits.name_chars * 2` characters and at most
/// `limits.dns_records_per_answer` of each kind are kept (a server must not make the app hold a
/// megabyte).
#[must_use]
pub fn parse_check(stdout: &str, limits: &Limits) -> CheckReport {
    let state = stdout.lines().rev().find_map(|l| l.trim().strip_prefix("AZ-STATE=")).and_then(|state| match state.trim() {
        "unchanged" => Some(CheckState::Unchanged),
        "needed" => Some(CheckState::Needed),
        "drift" => Some(CheckState::Drift),
        _ => None,
    });
    let keep = |key: &str| -> Vec<String> {
        values(stdout, key, limits.name_chars * 2).into_iter().take(limits.dns_records_per_answer).map(|v| redact_codes(v.trim())).collect()
    };
    CheckReport { state, drift: keep("AZ-DRIFT"), missing: keep("AZ-MISSING") }
}

/// A code from a server, blanked of anything that looks like a secret.
fn redact_codes(code: &str) -> String {
    redact_hex_runs(code)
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

/// The first step of `reports` (in the order given) whose look is not `Unchanged`: where a resumed
/// set-up goes on. A step with no answer counts as not done.
#[must_use]
pub fn resume_point(reports: &[(StepId, CheckReport)]) -> Option<StepId> {
    reports.iter().find(|(_, report)| !report.is_unchanged()).map(|(step, _)| *step)
}

fn listener_names() -> String {
    LISTENERS.iter().map(|l| l.name).collect::<Vec<_>>().join(" ")
}

/// The script of the host check: it only looks.
#[must_use]
pub fn probe_script() -> String {
    PROBE.to_string()
}

/// The scripts of the install in order (every step, host check included).
///
/// # Errors
///
/// As [`script_for`].
pub fn install_scripts(spec: &Spec, triple: &str) -> Outcome<Vec<StepScript>> {
    StepId::ALL.iter().map(|&step| script_for(step, spec, triple)).collect()
}

/// The script that looks at a running server. With `keys` it also reads the domains and the DKIM
/// keys.
#[must_use]
pub fn health_script(spec: &Spec, keys: bool) -> String {
    fill(
        HEALTH,
        &[
            ("CLI", CLI_FUNCTION),
            ("MAIL_HOST", &sh_quote(&spec.mail_host)),
            ("WAIT", if keys { "60" } else { "3" }),
            ("KEYS", if keys { KEYS } else { "" }),
        ],
    )
}

/// The script that adds one mailbox: the plan goes in on the standard input of the tool. When a secret of the
/// plan is [`PASSWORD_PLACEHOLDER`], the server makes the password and the script prints it once
/// as `AZ-SECRET=...` after the tool has accepted the plan.
#[must_use]
pub fn mailbox_script(plan: &str) -> Option<String> {
    let password = match place_of_password(&objects(plan)?) {
        Place::Nowhere => PasswordFrom::Plan,
        Place::Once { .. } | Place::Several => PasswordFrom::Server,
    };
    build_mailbox_script(plan, password, "")
}

/// The same script, and when the mailbox is accepted it also writes the password into its file for
/// the deliver side of `azdrive` (`/etc/azlin/mailboxes/<address>.secret`, owner `azlin-deliver`,
/// mode 0600), if that user is on the server. `typed` is the password the user typed; without it the server's own
/// password is written. `None` when the plan or the address is not safe to write into a script, or when the server shall make the password and
/// the plan has no place or several places for it.
#[must_use]
pub fn mailbox_script_for(plan: &str, address: &str, typed: Option<&Secret>) -> Option<String> {
    let snippet = crate::server_files::mailbox_secret_snippet(address)?;
    build_mailbox_script(plan, typed.map_or(PasswordFrom::Server, PasswordFrom::Person), &snippet)
}

/// Where the password of a plan comes from.
#[derive(Clone, Copy)]
enum PasswordFrom<'a> {
    /// The plan is complete. Example: the plan of a relay, with the password of the relay in it.
    Plan,
    /// A person typed it. It is in the plan, and what follows the plan has it as `$PASSWORD`.
    Person(&'a Secret),
    /// The server makes it, and the script prints it once.
    Server,
}

/// The objects of a plan, one on each line. `None`: a line is no JSON.
fn objects(plan: &str) -> Option<Vec<serde_json::Value>> {
    plan.lines().filter(|line| !line.trim().is_empty()).map(|line| serde_json::from_str(line).ok()).collect()
}

/// `after_apply` runs when the tool accepted the plan.
fn build_mailbox_script(plan: &str, password: PasswordFrom<'_>, after_apply: &str) -> Option<String> {
    let (plan, before_apply, print) = match password {
        PasswordFrom::Plan => (plan.to_string(), String::new(), ""),
        PasswordFrom::Person(typed) => (plan.to_string(), format!("PASSWORD={}\n", sh_quote(typed.expose())), ""),
        PasswordFrom::Server => match place_of_password(&objects(plan)?) {
            Place::Once { text, mark } => {
                let make = format!(
                    "{MAKE_SECRET}\nPASSWORD=$(make_secret)\nif [ \"${{#PASSWORD}}\" -lt 32 ]; then echo 'AZ-ERROR=no-random' >&2; exit 1; fi\n{PUT_PASSWORD}put_password '{mark}' \"$TMP/mailbox.ndjson\"\n"
                );
                (text, make, "echo \"AZ-SECRET=$PASSWORD\"\n")
            }
            Place::Nowhere | Place::Several => return None,
        },
    };
    heredoc_safe(&plan).then(|| {
        format!(
            "{PRELUDE}{CLI_FUNCTION}TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\ntrap 'exit 1' HUP INT TERM PIPE\ncat > \"$TMP/mailbox.ndjson\" <<'PLAN'\n{plan}PLAN\n{before_apply}cli apply --file \"$TMP/mailbox.ndjson\"\n{after_apply}{print}echo 'AZ-STATE=changed'\n"
        )
    })
}

/// The script that prints the administrator's secret from its file on the server, once, as
/// `AZ-SECRET=...`. The app runs it only when the user asks to see the secret, shows the answer
/// and keeps nothing.
#[must_use]
pub fn reveal_script() -> String {
    format!("{PRELUDE}$SUDO sed -n 's/^STALWART_PASSWORD=/AZ-SECRET=/p' /etc/stalwart/cli.env | head -n 1\n")
}

/// The secret a script printed as `AZ-SECRET=...`, if it printed one.
#[must_use]
pub fn parse_secret(stdout: &str, limits: &Limits) -> Option<Secret> {
    values(stdout, "AZ-SECRET", limits.name_chars * 4).first().filter(|v| !v.is_empty()).map(|v| Secret::new(v))
}

/// The script that lists the server's domains and certificate authorities with their ids.
#[must_use]
pub fn domains_script() -> String {
    format!(
        "{PRELUDE}{CLI_FUNCTION}cli query Domain --json --fields name | sed 's/^/DOMAIN=/'\ncli query AcmeProvider --json --fields directory | sed 's/^/ACME=/' || true\n"
    )
}

/// The ids of the certificate authorities the server knows, with their directory addresses.
#[must_use]
pub fn parse_acme_providers(stdout: &str, limits: &Limits) -> Vec<(String, String)> {
    values(stdout, "ACME", limits.dns_txt_bytes)
        .into_iter()
        .take(limits.domains)
        .filter_map(|l| json_line(l, limits))
        .filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v.get("directory")?.as_str()?.to_string())))
        .collect()
}

/// The plan that makes the server ask for the domain's certificate by itself (ACME). `existing` is
/// the id of a provider with the same directory that the server has already, if it has one.
/// `contact` is the address the authority writes to about the certificate.
#[must_use]
pub fn acme_plan(spec: &Spec, existing: Option<&str>, contact: &str) -> String {
    let mut lines = Vec::new();
    let provider = match existing {
        Some(id) => id.to_string(),
        None => {
            lines.push(serde_json::json!({
                "@type": "create", "object": "AcmeProvider",
                "value": { "acme": {
                    "description": "Certificates for the mail server",
                    "directory": spec.acme_directory,
                    "challengeType": "TlsAlpn01",
                    "contact": { contact: true },
                    "renewBefore": "R23",
                    "reuseKey": false,
                } },
            }));
            "#acme".to_string()
        }
    };
    lines.push(serde_json::json!({
        "@type": "upsert", "object": "Domain", "matchOn": ["name"],
        "value": { "dom": {
            "name": spec.domain,
            "certificateManagement": { "@type": "Automatic", "acmeProviderId": provider },
        } },
    }));
    let mut text = String::new();
    for line in lines {
        text.push_str(&line.to_string());
        text.push('\n');
    }
    text
}

/// The line after a plan that changes settings. Saving an object only stores it. The routes, the
/// strategies and the TLS strategies of the outgoing mail are compiled into the running server, and
/// `ReloadSettings` builds them again without a restart. Found on a real server (Stalwart 1.2.4,
/// `azworkspace-vmrelay`): without this line the mail kept leaving by the MX records after the relay was
/// switched on, and by the relay after it was switched off. When the reload finds an error in the
/// settings it changes nothing, and the tool exits with an error. The tool wants an input for every
/// object, so the action gets an empty JSON object (`cli create Action/ReloadSettings` alone says
/// `no input provided`).
const RELOAD_SETTINGS: &str = "cli create Action/ReloadSettings --json '{}'\n";

/// The script that applies a plan to the running server (the plan is on the script's own lines), and
/// then reloads the settings so that the running server uses the plan.
#[must_use]
pub fn apply_script(plan: &str) -> Option<String> {
    build_mailbox_script(plan, PasswordFrom::Plan, RELOAD_SETTINGS)
}

/// The script that starts the service again (it stops first, so a stuck one is replaced).
#[must_use]
pub fn restart_script() -> String {
    format!("{PRELUDE}$SUDO systemctl restart stalwart.service\necho 'AZ-STATE=changed'\n")
}

/// The script that stops the service and takes its unit away. The data stays.
#[must_use]
pub fn undo_script() -> String {
    format!(
        "{PRELUDE}$SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true\n$SUDO systemctl disable stalwart.service >/dev/null 2>&1 || true\n$SUDO rm -f /etc/systemd/system/stalwart.service\n$SUDO systemctl daemon-reload >/dev/null 2>&1 || true\necho 'AZ-STATE=changed'\n"
    )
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
    /// Tools the install needs that are not there.
    pub missing: Vec<String>,
    /// A package manager the install can use to fetch them.
    pub packages: Option<String>,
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
        missing: values(stdout, "MISSING", 20).into_iter().map(str::to_string).collect(),
        packages: Some(one("PACKAGES")).filter(|p| !p.is_empty()),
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
    if !report.missing.is_empty() && report.packages.is_none() {
        checks.push(Check::new("tools", Level::Fail, Words::new("azworkspace-check-tools-missing").arg("tools", report.missing.join(", "))));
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

/// What the health script printed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthReport {
    pub service: String,
    pub ready: u16,
    pub version: String,
    pub listening: Vec<(u16, String)>,
    pub disk_used_pct: Option<u8>,
    /// What the server shows on port 443: nothing / its own certificate / a certificate of someone else.
    pub certificate: CertificateState,
    /// Domains the server holds: `(id, name)`.
    pub domains: Vec<(String, String)>,
    /// The keys: `(domain id, key)`.
    pub keys: Vec<(String, DkimKey)>,
}

/// The certificate the server shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CertificateState {
    /// None: nothing answered on port 443.
    #[default]
    None,
    /// The one made at the install: it names itself as its maker. Mail programs warn about it.
    Temporary,
    /// One from a certificate authority, with at least two weeks left.
    Trusted,
    /// One from a certificate authority, with less than two weeks left.
    Expiring,
}

fn json_line(line: &str, limits: &Limits) -> Option<serde_json::Value> {
    if line.len() > limits.dns_txt_bytes * 2 {
        return None;
    }
    serde_json::from_str(line.trim()).ok()
}

/// The algorithm of a DKIM key: by the type the server names when it names one (`Dkim1Ed25519Sha256`),
/// otherwise by the key itself (an Ed25519 public key is 32 bytes; an RSA one is a DER structure).
fn algorithm_of(type_name: Option<&str>, public_key: &str) -> DkimAlgorithm {
    if let Some(name) = type_name {
        return if name.contains("Ed25519") { DkimAlgorithm::Ed25519 } else { DkimAlgorithm::Rsa };
    }
    match STANDARD.decode(public_key) {
        Ok(bytes) if bytes.len() == 32 => DkimAlgorithm::Ed25519,
        _ => DkimAlgorithm::Rsa,
    }
}

/// The domains a server holds, from the `DOMAIN=` lines of a script: `(id, name)`.
#[must_use]
pub fn parse_domains(stdout: &str, limits: &Limits) -> Vec<(String, String)> {
    values(stdout, "DOMAIN", limits.dns_txt_bytes * 2)
        .into_iter()
        .take(limits.domains)
        .filter_map(|l| json_line(l, limits))
        .filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v.get("name")?.as_str()?.to_string())))
        .collect()
}

/// Reads what the health script printed. A line that does not read is left out.
#[must_use]
pub fn parse_health(stdout: &str, limits: &Limits) -> HealthReport {
    let one = |key: &str| values(stdout, key, limits.name_chars).first().map(|s| s.trim().to_string()).unwrap_or_default();
    let certificate = if one("CERT_NONE") == "1" || (one("CERT_SELF").is_empty() && one("CERT_FRESH").is_empty()) {
        CertificateState::None
    } else if one("CERT_SELF") == "1" {
        CertificateState::Temporary
    } else if one("CERT_FRESH") == "1" {
        CertificateState::Trusted
    } else {
        CertificateState::Expiring
    };
    let domains = parse_domains(stdout, limits);
    let keys = values(stdout, "DKIM", limits.dns_txt_bytes * 2)
        .into_iter()
        .take(limits.dns_records_per_answer)
        .filter_map(|l| json_line(l, limits))
        .filter_map(|v| {
            let stage = v.get("stage")?.as_str()?;
            if !matches!(stage, "active" | "pending") {
                return None;
            }
            let public_key = v.get("publicKey")?.as_str()?.trim().to_string();
            let algorithm = algorithm_of(v.get("@type").and_then(serde_json::Value::as_str), &public_key);
            let key = DkimKey { selector: v.get("selector")?.as_str()?.to_string(), algorithm, public_key };
            Some((v.get("domainId")?.as_str()?.to_string(), key))
        })
        .collect();
    let mut listening: Vec<(u16, String)> = values(stdout, "LISTEN", 200).into_iter().filter_map(listen_entry).collect();
    listening.sort();
    listening.dedup();
    HealthReport {
        service: one("SERVICE"),
        ready: one("READY").parse().unwrap_or(0),
        version: one("VERSION"),
        listening,
        disk_used_pct: one("DISK_PCT").parse().ok(),
        certificate,
        domains,
        keys,
    }
}

/// The checks of a running server.
#[must_use]
pub fn health_checks(report: &HealthReport) -> Vec<Check> {
    let mut checks = Vec::new();
    if report.service == "active" {
        checks.push(Check::new("service", Level::Ok, Words::new("azworkspace-check-service-running").arg("version", &report.version)));
    } else {
        let state = if report.service.is_empty() { "unknown" } else { &report.service };
        checks.push(Check::new("service", Level::Fail, Words::new("azworkspace-check-service-stopped").arg("state", state)).fixed_by(Fix::RestartService));
    }
    if report.service == "active" {
        if report.ready == 200 {
            checks.push(Check::new("ready", Level::Ok, Words::new("azworkspace-check-ready")));
        } else {
            checks.push(Check::new("ready", Level::Warn, Words::new("azworkspace-check-not-ready").arg("code", report.ready)).fixed_by(Fix::RestartService));
        }
    }
    for (port, name) in &MAIL_PORTS {
        let up = report.listening.iter().any(|(p, program)| p == port && program.starts_with("stalwart"));
        let level = if up { Level::Ok } else if report.service == "active" { Level::Fail } else { Level::Warn };
        let words = if up {
            Words::new("azworkspace-check-port-open").arg("port", port).arg("name", name)
        } else {
            Words::new("azworkspace-check-port-closed").arg("port", port).arg("name", name)
        };
        let check = Check::new(&format!("port-{port}"), level, words);
        checks.push(if up { check } else { check.fixed_by(Fix::OpenPorts) });
    }
    match report.certificate {
        CertificateState::Trusted => checks.push(Check::new("certificate", Level::Ok, Words::new("azworkspace-check-certificate-ok"))),
        CertificateState::Temporary => checks.push(Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-temporary")).fixed_by(Fix::GetCertificate)),
        CertificateState::Expiring => checks.push(Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-expiring")).fixed_by(Fix::GetCertificate)),
        CertificateState::None => checks.push(Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-none")).fixed_by(Fix::GetCertificate)),
    }
    match report.disk_used_pct {
        Some(pct) if pct >= 97 => checks.push(Check::new("disk", Level::Fail, Words::new("azworkspace-check-disk-full").arg("used", pct))),
        Some(pct) if pct >= 90 => checks.push(Check::new("disk", Level::Warn, Words::new("azworkspace-check-disk-filling").arg("used", pct))),
        Some(pct) => checks.push(Check::new("disk", Level::Ok, Words::new("azworkspace-check-disk-fine").arg("used", pct))),
        None => {}
    }
    checks
}

/// The id of the domain `name` among the server's domains.
#[must_use]
pub fn domain_id<'a>(report: &'a HealthReport, name: &str) -> Option<&'a str> {
    report.domains.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(id, _)| id.as_str())
}

#[cfg(test)]
#[path = "stalwart_postmaster_test.rs"]
mod stalwart_postmaster_test;

/// The keys of the domain with the id `domain_id`.
#[must_use]
pub fn keys_of(report: &HealthReport, domain_id: &str) -> Vec<DkimKey> {
    report.keys.iter().filter(|(id, _)| id == domain_id).map(|(_, key)| key.clone()).collect()
}

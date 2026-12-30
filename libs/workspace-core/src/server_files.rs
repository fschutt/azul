//! The program that copies the mail into the drive, on a server: what the step `Deliver` puts there.
//!
//! The program is one file, `azdrive`, with two sides that run as two units under two users: the
//! deliver side (`azlin-deliver`) sees the plain mail and holds no storage credential, the sync
//! side (`azlin-sync`) holds the storage credential and sees only sealed files.
//!
//! What the two read, and the key of the storage, goes there with signed orders ([`crate::server_orders::drive`]).
//! The step here is still a script: a look and an apply in one text (see [`crate::stalwart_plan::Mode`]); a look
//! prints `AZ-STATE=` and the lines of what differs.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::hash::{HashAlg, Hasher};
use serde::{Deserialize, Serialize};

use crate::{
    stalwart_plan::{sh_quote, Mode, StepId, StepScript},
    words::{Outcome, Words},
};

/// The program and where it goes: one file with two sides.
pub static PROGRAMS: [&str; 1] = ["azdrive"];
/// Where the program is installed.
pub static BIN_DIR: &str = "/usr/local/bin";
/// The folder of the files the program reads: owner root, mode 0755 (each file has its own owner).
pub static ETC_DIR: &str = "/etc/azlin";
/// The user of the deliver side: sees the plain mail, holds the Stalwart passwords.
pub static DELIVER_USER: &str = "azlin-deliver";
/// The user of the sync side: holds the storage credential, sees only sealed files.
pub static SYNC_USER: &str = "azlin-sync";
/// The group both users are members of: it owns the spool.
pub static SHARED_GROUP: &str = "azlin";
/// The unit of the deliver side.
pub static DELIVER_UNIT: &str = "azlin-deliver";
/// The unit of the sync side.
pub static SYNC_UNIT: &str = "azlin-sync";
/// The largest program the app downloads to a server: 256 MiB.
pub const MAX_PROGRAM_BYTES: u64 = 256 * 1024 * 1024;

use crate::stalwart_plan::{FILE_FUNCTIONS, PRELUDE};

/// The program at a pinned version, for one CPU. The table comes from the release of the program;
/// the checksum is pinned in the app, so a download that differs is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerBinary {
    /// `azdrive`.
    pub name: String,
    /// `0.2.0`.
    pub version: String,
    /// `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`.
    pub target: String,
    /// The address of the file (https). May be empty when `local_path` is set.
    #[serde(default)]
    pub url: String,
    /// The SHA-256 of the file, 64 hexadecimal digits.
    pub sha256: String,
    pub size: u64,
    /// A file on the machine of the app, for a test on a local computer (no publication). A
    /// relative path is read from the folder of the list. When it is set it wins over `url`: the
    /// app compares the size and the hash, copies the file to the server and installs that copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
}

impl ServerBinary {
    pub(crate) fn check(&self) -> Outcome<()> {
        let bad = |what: &str| Err(Words::new("azworkspace-deliver-binary-bad").arg("name", &self.name).arg("field", what));
        if !PROGRAMS.contains(&self.name.as_str()) {
            return bad("name");
        }
        let parts: Vec<&str> = self.version.split('.').collect();
        if parts.len() != 3 || !parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit())) {
            return bad("version");
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return bad("sha256");
        }
        let url_ok = |url: &str| url.starts_with("https://") && url.len() <= 512 && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\'' && b != b'"' && b != b'\\' && b != b'`' && b != b'$');
        if let Some(path) = &self.local_path {
            if path.is_empty() || path.len() > 512 || path.bytes().any(|b| b < 0x20 || b == 0x7f) {
                return bad("local_path");
            }
        }
        // the local file wins over an address; an address that is there as well is still checked
        if (self.local_path.is_none() || !self.url.is_empty()) && !url_ok(&self.url) {
            return bad("url");
        }
        if self.size == 0 || self.size > MAX_PROGRAM_BYTES {
            return bad("size");
        }
        Ok(())
    }
}

/// The script of the `Deliver` step for the program of one CPU: the two users and their group, the
/// folders, the one program at its pinned checksum, and the two units (the text each side prints
/// with `print-unit`). The units are installed and not started; one that runs goes on with the new
/// program. A server whose program is newer than the list's keeps it (`AZ-ERROR=program-newer`).
///
/// # Errors
///
/// A binary is not valid (`azworkspace-deliver-binary-bad`), the list has no entry for the program
/// and that CPU (`azworkspace-deliver-binaries`).
pub fn deliver_script(binaries: &[ServerBinary], triple: &str, mode: Mode) -> Outcome<StepScript> {
    deliver_script_staged(binaries, triple, mode, &[])
}

/// The entry of the program for `triple` (a list in the order of [`PROGRAMS`]).
///
/// # Errors
///
/// `azworkspace-deliver-binaries` when the list has no entry for that CPU.
pub fn chosen_binaries<'a>(binaries: &'a [ServerBinary], triple: &str) -> Outcome<Vec<&'a ServerBinary>> {
    let chosen: Vec<&ServerBinary> = PROGRAMS.iter().filter_map(|name| binaries.iter().find(|b| b.name == *name && b.target == triple)).collect();
    if chosen.len() == PROGRAMS.len() {
        Ok(chosen)
    } else {
        Err(Words::new("azworkspace-deliver-binaries").arg("target", triple))
    }
}

/// The folder on the server where the files of the local path mode are put first.
pub const STAGE_PREFIX: &str = "/tmp/azlin-stage.";

/// Whether `path` is a file in a stage folder: only characters that need no quoting.
#[must_use]
pub fn stage_path_ok(path: &str) -> bool {
    path.starts_with(STAGE_PREFIX) && path.len() <= 200 && !path.contains("..") && path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/' | b'-' | b'_'))
}

/// The users, the group and the folders of the server: the part of the script that does not
/// depend on the list. Which user owns which folder is the table of the contract (section 1).
fn users_and_folders() -> String {
    format!(
        r#"TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
if ! getent group {group} >/dev/null 2>&1; then
  if [ "${{MODE:-apply}}" = check ]; then
    echo 'AZ-MISSING=group:{group}'; MISSING=$((MISSING + 1))
  else
    $SUDO groupadd --system {group}
    CHANGED=1
  fi
fi
want_user() {{
  # want_user <name>: a system user with no login, a group of its own and the group {group}
  if ! id -u "$1" >/dev/null 2>&1; then
    if [ "${{MODE:-apply}}" = check ]; then
      echo "AZ-MISSING=user:$1"; MISSING=$((MISSING + 1))
    else
      NOLOGIN=$(command -v nologin || echo /bin/false)
      $SUDO useradd --system --user-group --home-dir /var/lib/azlin --shell "$NOLOGIN" --groups {group} "$1"
      CHANGED=1
    fi
  elif ! id -nG "$1" | tr ' ' '\n' | grep -qx {group}; then
    if [ "${{MODE:-apply}}" = check ]; then
      echo "AZ-DRIFT=group:$1"; DRIFT=$((DRIFT + 1))
    else
      $SUDO usermod --append --groups {group} "$1"
      CHANGED=1
    fi
  fi
}}
want_user {deliver}
want_user {sync}
want_dir 0755 root root /etc/azlin /var/lib/azlin
# {deliver} reads its files in there, and nobody but root puts one there or lists them
want_dir 0711 root root /etc/azlin/mailboxes
want_dir 0700 {deliver} {deliver} /var/lib/azlin/state
want_dir 2770 {deliver} {group} /var/lib/azlin/spool
want_dir 0700 {sync} {sync} /var/lib/azlin/sync
"#,
        group = SHARED_GROUP,
        deliver = DELIVER_USER,
        sync = SYNC_USER,
    )
}

/// [`deliver_script`] with the files of the local path mode: `staged` holds, for the program
/// whose entry has a `local_path`, the path of its copy on the server (`(name, path)`). The script
/// installs that copy where it would download the address. A look needs no copy.
///
/// # Errors
///
/// As [`deliver_script`], and `azworkspace-deliver-binary-bad` (field `local_path`) for an entry
/// with a local file that was not staged, or a staged path that is not in a stage folder.
pub fn deliver_script_staged(binaries: &[ServerBinary], triple: &str, mode: Mode, staged: &[(String, String)]) -> Outcome<StepScript> {
    let chosen = chosen_binaries(binaries, triple)?;
    for binary in &chosen {
        binary.check()?;
    }
    let mut script = String::from(PRELUDE);
    if mode == Mode::Check {
        script.push_str("MODE=check\n");
    }
    script.push_str("CHANGED=0\nMISSING=0\nDRIFT=0\n");
    script.push_str(FILE_FUNCTIONS);
    script.push_str(&users_and_folders());
    script.push_str(
        r#"fetch_program() {
  # fetch_program <name> <address> <sha256>: copy the staged file (file:<path>) or download the address, compare with the pinned checksum, install
  case "$2" in
    file:*) cp "${2#file:}" "$TMP/$1" || { echo "AZ-ERROR=stage-missing:$1" >&2; exit 22; } ;;
    *) curl -fsSL --retry 3 --connect-timeout 20 --max-time 900 -o "$TMP/$1" "$2" ;;
  esac
  got=$(sha256sum "$TMP/$1" | awk '{ print $1 }')
  if [ "$got" != "$3" ]; then echo "AZ-ERROR=checksum:$1" >&2; exit 21; fi
  $SUDO install -m 0755 -o root -g root "$TMP/$1" "@@BIN@@/$1"
  CHANGED=1
}
want_program() {
  # want_program <name> <address> <sha256> <version>
  have=$($SUDO sha256sum "@@BIN@@/$1" 2>/dev/null | awk '{ print $1 }' || true)
  if [ "$have" = "$3" ]; then return 0; fi
  if [ -n "$have" ]; then
    # a newer app was here: its program is not replaced with an older one. One that says no version is
    runs=$("@@BIN@@/$1" version 2>/dev/null | sed -n "1s/^$1 \([0-9][0-9.]*\)$/\1/p" || true)
    if [ -n "$runs" ] && [ "$runs" != "$4" ] && [ "$(printf '%s\n%s\n' "$runs" "$4" | sort -V | tail -n 1)" = "$runs" ]; then
      echo "AZ-ERROR=program-newer:$runs" >&2; exit 23
    fi
  fi
  if [ "${MODE:-apply}" = check ]; then
    if [ -n "$have" ]; then echo "AZ-DRIFT=binary:$1"; DRIFT=$((DRIFT + 1)); else echo "AZ-MISSING=binary:$1"; MISSING=$((MISSING + 1)); fi
    return 0
  fi
  case "$2" in
    file:*) ;;
    *) if ! command -v curl >/dev/null 2>&1; then echo 'AZ-ERROR=missing-tools: curl' >&2; exit 20; fi ;;
  esac
  fetch_program "$1" "$2" "$3"
}
want_unit() {
  # want_unit <unit> <side> <program> <sha256>: the unit is the text the program prints for that side (when the program is the pinned one); it is not started here
  if ! $SUDO test -x "@@BIN@@/$3" || [ "$($SUDO sha256sum "@@BIN@@/$3" 2>/dev/null | awk '{ print $1 }')" != "$4" ]; then
    echo "AZ-MISSING=unit:$1"; MISSING=$((MISSING + 1)); return 0
  fi
  $SUDO "@@BIN@@/$3" "$2" print-unit > "$TMP/text"
  put 0644 root:root "/etc/systemd/system/$1.service" < "$TMP/text"
}
"#
        .replace("@@BIN@@", BIN_DIR)
        .as_str(),
    );
    for binary in &chosen {
        let address = match &binary.local_path {
            // a look compares the installed file with the pinned hash and fetches nothing
            Some(_) if mode == Mode::Check => String::new(),
            Some(_) => {
                let path = staged.iter().find(|(name, _)| *name == binary.name).map(|(_, path)| path.as_str()).filter(|p| stage_path_ok(p));
                let path = path.ok_or_else(|| Words::new("azworkspace-deliver-binary-bad").arg("name", &binary.name).arg("field", "local_path"))?;
                format!("file:{path}")
            }
            None => binary.url.clone(),
        };
        let (name, sha256, version) = (sh_quote(&binary.name), sh_quote(&binary.sha256.to_ascii_lowercase()), sh_quote(&binary.version));
        script.push_str(&format!("want_program {name} {} {sha256} {version}\n", sh_quote(&address)));
    }
    for binary in &chosen {
        for (unit, side) in [(DELIVER_UNIT, "deliver"), (SYNC_UNIT, "sync")] {
            script.push_str(&format!("want_unit {unit} {side} {} {}\n", sh_quote(&binary.name), sh_quote(&binary.sha256.to_ascii_lowercase())));
        }
    }
    script.push_str(&format!(
        "if [ \"${{MODE:-apply}}\" != check ] && [ \"$CHANGED\" = 1 ]; then\n  $SUDO systemctl daemon-reload\n  # only a side that runs: the old program would go on in it\n  $SUDO systemctl try-restart {DELIVER_UNIT}.service {SYNC_UNIT}.service\nfi\n"
    ));
    script.push_str(FINISH);
    Ok(StepScript { id: StepId::Deliver, shown: script.clone(), script })
}

/// The local file of an entry that has a `local_path`: the path (a relative one is read from
/// `list_dir`, the folder of the list), after its size and its SHA-256 were compared with the
/// entry. The size is compared first, so a file that is not the one of the entry is never read.
/// The file is read in pieces: it is never held whole.
///
/// # Errors
///
/// `azworkspace-deliver-binary-bad` with the field `local_path` when the entry has none, the file
/// cannot be read, or its size or hash differs. Nothing is sent to a server then.
pub fn local_file(binary: &ServerBinary, list_dir: &Path) -> Outcome<PathBuf> {
    use std::io::Read;
    let bad = || Words::new("azworkspace-deliver-binary-bad").arg("name", &binary.name).arg("field", "local_path");
    let given = Path::new(binary.local_path.as_deref().ok_or_else(bad)?);
    let path = if given.is_absolute() { given.to_path_buf() } else { list_dir.join(given) };
    let mut file = fs::File::open(&path).map_err(|_| bad())?;
    let size = file.metadata().map_err(|_| bad())?.len();
    if size != binary.size || size == 0 || size > MAX_PROGRAM_BYTES {
        return Err(bad());
    }
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut read: u64 = 0;
    loop {
        let n = file.read(&mut buffer).map_err(|_| bad())?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        read += n as u64;
        // a file that grows while it is read is not the one of the entry
        if read > size {
            return Err(bad());
        }
    }
    let got: String = hasher.finalize().bytes.iter().map(|b| format!("{b:02x}")).collect();
    if read != size || got != binary.sha256.to_ascii_lowercase() {
        return Err(bad());
    }
    Ok(path)
}

/// The last lines of a file step: a look prints its state; an apply prints `changed` or `unchanged`.
const FINISH: &str = r#"if [ "${MODE:-apply}" = check ]; then
  if [ "$DRIFT" -gt 0 ]; then echo 'AZ-STATE=drift'
  elif [ "$MISSING" -gt 0 ]; then echo 'AZ-STATE=needed'
  else echo 'AZ-STATE=unchanged'; fi
  exit 0
fi
if [ "$CHANGED" = 1 ]; then echo 'AZ-STATE=changed'; else echo 'AZ-STATE=unchanged'; fi
"#;

/// The public drop key of the drive (the audit's header: a suite id and the key id).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropKey {
    pub suite: u16,
    /// The first 16 bytes of the SHA-384 of the bundle, 32 hexadecimal digits.
    pub key_id: String,
    /// The public bundle, in base64 (1600 bytes for suite 5).
    pub public: String,
}

/// The path of the file that holds the password of `address` (the `Mailbox` step writes it).
#[must_use]
pub fn mailbox_secret_path(address: &str) -> String {
    format!("{ETC_DIR}/mailboxes/{address}.secret")
}

/// Whether `address` may be written into a path and a script: one `@`, letters, digits and
/// `. _ % + -`, at most 254 bytes.
fn safe_address(address: &str) -> bool {
    let mut parts = address.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && address.len() <= 254
        && address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-' | b'@'))
        && !address.contains("..")
        && !local.starts_with('.')
}

/// The lines that put the mailbox password (the shell variable `PASSWORD`) into its file for
/// the deliver side: owner `azlin-deliver`, mode 0600, no newline. They do nothing when that user
/// is not there yet (the `Deliver` step has not run: nothing reads the file). `None` when `address`
/// is not safe to write into a script.
#[must_use]
pub fn mailbox_secret_snippet(address: &str) -> Option<String> {
    if !safe_address(address) {
        return None;
    }
    let path = sh_quote(&mailbox_secret_path(address));
    Some(format!(
        "if id -u {DELIVER_USER} >/dev/null 2>&1; then\n  $SUDO install -d -m 0755 -o root -g root {ETC_DIR}\n  $SUDO install -d -m 0711 -o root -g root {ETC_DIR}/mailboxes\n  printf '%s' \"$PASSWORD\" | $SUDO install -m 0600 -o {DELIVER_USER} -g {DELIVER_USER} /dev/stdin {path}\nfi\n"
    ))
}

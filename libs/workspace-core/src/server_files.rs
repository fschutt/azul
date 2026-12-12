//! The files and the program of the mail to the drive on a server: what the steps `Deliver`,
//! `Drive` and `SyncRule` write, in the shape that `azdrive` reads (its contract is
//! `examples/azlin-deliver/CONTRACT.md`).
//!
//! The program is one file, `azdrive`, with two sides that run as two units under two users: the
//! deliver side (`azlin-deliver`) sees the plain mail and holds no storage credential, the sync
//! side (`azlin-sync`) holds the storage credential and sees only sealed files. The files are
//! split the same way: `drive.json` and the credential file belong to the sync user, `drop.json`
//! (the public drop key) and `rules.json` and the mailbox secrets to the deliver user.
//!
//! The core crate writes the JSON files from the types here and does not depend on the program. A
//! test in `azul-workspace-testbeds` reads the files with the program's own types, so a field that
//! drifts fails there. Every script is a look and an apply in one text (see
//! [`crate::stalwart_plan::Mode`]); a look prints `AZ-STATE=` and the lines of what differs.
//!
//! The drive's upload credential lives in its own file that is read again before every pass, so a
//! refresh rewrites one small file ([`credentials_script`]). `drive.json` holds no secret.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::hash::{HashAlg, Hasher};
use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    stalwart_plan::{sh_quote, Mode, Secret, StepId, StepScript},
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
/// The link to the drive (the `Drive` step): endpoint, bucket and the way to the credential.
/// Owner [`SYNC_USER`], mode 0600.
pub static DRIVE_FILE: &str = "/etc/azlin/drive.json";
/// The public drop key of the drive (the `Drive` step). Owner [`DELIVER_USER`], mode 0600.
pub static DROP_FILE: &str = "/etc/azlin/drop.json";
/// The upload credential of the drive (rewritten when it changes). Owner [`SYNC_USER`], 0600.
pub static CREDENTIALS_FILE: &str = "/etc/azlin/drive.credentials.json";
/// The rules of the sync (the `SyncRule` step). Owner [`DELIVER_USER`], mode 0600.
pub static RULES_FILE: &str = "/etc/azlin/rules.json";
/// The format version of `drive.json`, `drop.json` and `rules.json` this crate writes.
pub const FILE_VERSION: u32 = 1;
/// A delay is cut to 30 days (the contract's cap).
pub const MAX_DELAY_SECONDS: u64 = 30 * 24 * 3600;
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
/// with `print-unit`). The units are installed and not started.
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
want_dir 0700 {deliver} {deliver} /etc/azlin/mailboxes /var/lib/azlin/state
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
  # want_program <name> <address> <sha256>
  have=$($SUDO sha256sum "@@BIN@@/$1" 2>/dev/null | awk '{ print $1 }' || true)
  if [ "$have" = "$3" ]; then return 0; fi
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
        script.push_str(&format!("want_program {} {} {}\n", sh_quote(&binary.name), sh_quote(&address), sh_quote(&binary.sha256.to_ascii_lowercase())));
    }
    for binary in &chosen {
        for (unit, side) in [(DELIVER_UNIT, "deliver"), (SYNC_UNIT, "sync")] {
            script.push_str(&format!("want_unit {unit} {side} {} {}\n", sh_quote(&binary.name), sh_quote(&binary.sha256.to_ascii_lowercase())));
        }
    }
    script.push_str(&finish(true));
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

/// The last lines of a file step: a look prints its state; an apply reloads the units when `units`
/// is set and a file changed, and prints `changed` or `unchanged`.
fn finish(units: bool) -> String {
    let reload = if units { "  $SUDO systemctl daemon-reload\n" } else { "" };
    format!(
        "if [ \"${{MODE:-apply}}\" = check ]; then\n  if [ \"$DRIFT\" -gt 0 ]; then echo 'AZ-STATE=drift'\n  elif [ \"$MISSING\" -gt 0 ]; then echo 'AZ-STATE=needed'\n  else echo 'AZ-STATE=unchanged'; fi\n  exit 0\nfi\nif [ \"$CHANGED\" = 1 ]; then\n{reload}  echo 'AZ-STATE=changed'\nelse\n  echo 'AZ-STATE=unchanged'\nfi\n"
    )
}

/// The public drop key of the drive (the audit's header: a suite id and the key id).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropKey {
    pub suite: u16,
    /// The first 16 bytes of the SHA-384 of the bundle, 32 hexadecimal digits.
    pub key_id: String,
    /// The public bundle, in base64 (1600 bytes for suite 5).
    pub public: String,
}

/// `drive.json`: how the server reaches the drive. It holds no secret and no drop key. The sync
/// side reads it ([`SYNC_USER`] owns it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveLink {
    pub version: u32,
    pub drive: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    /// Always null in the file the app writes: the credential is in [`CREDENTIALS_FILE`].
    pub credentials: Option<serde_json::Value>,
    pub credentials_file: Option<String>,
    pub credentials_expire: Option<u64>,
}

fn drive_word(text: &str, limits: &Limits) -> bool {
    !text.is_empty() && text.len() <= limits.name_chars && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
}

impl DriveLink {
    /// A link with the credential in its own file.
    #[must_use]
    pub fn new(drive: &str, endpoint: &str, region: &str, bucket: &str) -> DriveLink {
        DriveLink {
            version: FILE_VERSION,
            drive: drive.to_string(),
            endpoint: endpoint.to_string(),
            region: region.to_string(),
            bucket: bucket.to_string(),
            path_style: true,
            credentials: None,
            credentials_file: Some(CREDENTIALS_FILE.to_string()),
            credentials_expire: None,
        }
    }

    /// Checks every field and writes the file's text.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-link-bad` with the field.
    pub fn text(&self, limits: &Limits) -> Outcome<String> {
        let bad = |field: &str| Err(Words::new("azworkspace-drive-link-bad").arg("field", field));
        if self.version != FILE_VERSION {
            return bad("version");
        }
        if !drive_word(&self.drive, limits) {
            return bad("drive");
        }
        if !drive_word(&self.bucket, limits) {
            return bad("bucket");
        }
        if !drive_word(&self.region, limits) {
            return bad("region");
        }
        if !self.endpoint.starts_with("https://") || self.endpoint.len() > 256 || !self.endpoint.bytes().all(|b| b.is_ascii_graphic()) {
            return bad("endpoint");
        }
        let mut text = serde_json::to_string_pretty(self).map_err(|_| Words::new("azworkspace-drive-link-bad").arg("field", "json"))?;
        text.push('\n');
        Ok(text)
    }
}

/// `drop.json`: the drive's PUBLIC drop key. The deliver side reads it ([`DELIVER_USER`] owns
/// it); nothing in it is secret. It is a file of its own so that the deliver side never needs the
/// storage credential.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropFile {
    pub version: u32,
    pub drive: String,
    pub drop: DropKey,
}

impl DropFile {
    /// The file for the drive `drive` and its drop key.
    #[must_use]
    pub fn new(drive: &str, drop: DropKey) -> DropFile {
        DropFile { version: FILE_VERSION, drive: drive.to_string(), drop }
    }

    /// Checks every field and writes the file's text.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-link-bad` with the field (`version`, `drive`, `drop.key_id`,
    /// `drop.public`).
    pub fn text(&self, limits: &Limits) -> Outcome<String> {
        let bad = |field: &str| Err(Words::new("azworkspace-drive-link-bad").arg("field", field));
        if self.version != FILE_VERSION {
            return bad("version");
        }
        if !drive_word(&self.drive, limits) {
            return bad("drive");
        }
        if self.drop.key_id.len() != 32 || !self.drop.key_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return bad("drop.key_id");
        }
        if self.drop.public.is_empty() || self.drop.public.len() > 8192 || !self.drop.public.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=') {
            return bad("drop.public");
        }
        let mut text = serde_json::to_string_pretty(self).map_err(|_| Words::new("azworkspace-drive-link-bad").arg("field", "json"))?;
        text.push('\n');
        Ok(text)
    }
}

/// The upload credential of the drive. It is a secret: it is never in a log or in a shown script.
#[derive(Clone, PartialEq, Eq)]
pub struct DriveCredentials {
    pub access_key_id: Secret,
    pub secret_access_key: Secret,
    pub session_token: Option<Secret>,
    /// Unix seconds: when the credential stops working.
    pub expires: u64,
}

impl std::fmt::Debug for DriveCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DriveCredentials(***)")
    }
}

impl DriveCredentials {
    /// The text of the credential file: the shape of `drive.json`'s `credentials`, which carries its own `expire` (the name `azdrive` reads).
    fn text(&self) -> Outcome<String> {
        let piece = |s: &Secret| s.expose().to_string();
        let value = serde_json::json!({
            "version": FILE_VERSION,
            "access_key_id": piece(&self.access_key_id),
            "secret_access_key": piece(&self.secret_access_key),
            "session_token": self.session_token.as_ref().map(piece),
            "expire": self.expires,
        });
        let mut text = serde_json::to_string_pretty(&value).map_err(|_| Words::new("azworkspace-drive-link-bad").arg("field", "credentials"))?;
        text.push('\n');
        Ok(text)
    }
}

/// A file written by `put` from a text on a heredoc. The marker cannot be in the text.
fn heredoc(marker: &str, text: &str) -> Outcome<String> {
    if text.lines().any(|l| l.trim() == marker) {
        return Err(Words::new("azworkspace-install-script-unsafe"));
    }
    Ok(format!("cat > \"$TMP/text\" <<'{marker}'\n{text}{marker}\n"))
}

/// The script of the `Drive` step: writes `drive.json` and `drop.json` (and, when `credentials`
/// are given, their file), each for its own user, and starts the two units. A look compares the
/// files with what would be written, looks at the expiry of the credential and at whether the
/// units run.
///
/// The shown text has the credential blanked. The credential is never an argument of a command.
///
/// # Errors
///
/// A file is not valid ([`DriveLink::text`], [`DropFile::text`]), or the two name different
/// drives (`azworkspace-drive-link-bad`, field `drop.drive`).
pub fn drive_script(link: &DriveLink, drop: &DropFile, credentials: Option<&DriveCredentials>, now: u64, mode: Mode, limits: &Limits) -> Outcome<StepScript> {
    // a look never carries the credential: the file is judged by its expiry only
    let credentials = if mode == Mode::Check { None } else { credentials };
    let link_text = link.text(limits)?;
    let drop_text = drop.text(limits)?;
    if link.drive != drop.drive {
        return Err(Words::new("azworkspace-drive-link-bad").arg("field", "drop.drive"));
    }
    let build = |credential_text: Option<String>| -> Outcome<String> {
        let mut script = String::from(PRELUDE);
        if mode == Mode::Check {
            script.push_str("MODE=check\n");
        }
        script.push_str("CHANGED=0\nMISSING=0\nDRIFT=0\n");
        script.push_str(FILE_FUNCTIONS);
        script.push_str("TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\n");
        script.push_str(&heredoc("AZLIN_DRIVE_LINK", &link_text)?);
        script.push_str(&format!("put 0600 {SYNC_USER}:{SYNC_USER} {} < \"$TMP/text\"\n", sh_quote(DRIVE_FILE)));
        script.push_str(&heredoc("AZLIN_DROP_FILE", &drop_text)?);
        script.push_str(&format!("put 0600 {DELIVER_USER}:{DELIVER_USER} {} < \"$TMP/text\"\n", sh_quote(DROP_FILE)));
        if let Some(text) = credential_text {
            script.push_str(&heredoc("AZLIN_DRIVE_CREDENTIALS", &text)?);
            script.push_str(&format!("put 0600 {SYNC_USER}:{SYNC_USER} {} < \"$TMP/text\"\n", sh_quote(CREDENTIALS_FILE)));
        } else {
            script.push_str(&credential_look(now));
        }
        script.push_str(&format!(
            "for u in {DELIVER_UNIT} {SYNC_UNIT}; do\n  if [ \"${{MODE:-apply}}\" = check ]; then\n    if ! $SUDO systemctl is-active --quiet \"$u.service\"; then echo \"AZ-MISSING=running:$u\"; MISSING=$((MISSING + 1)); fi\n  elif [ \"$CHANGED\" = 1 ]; then\n    $SUDO systemctl enable \"$u.service\" >/dev/null 2>&1\n    $SUDO systemctl restart \"$u.service\"\n  else\n    $SUDO systemctl enable --now \"$u.service\" >/dev/null 2>&1\n  fi\ndone\n"
        ));
        script.push_str(&finish(false));
        Ok(script)
    };
    let real = build(credentials.map(DriveCredentials::text).transpose()?)?;
    let shown = build(credentials.map(|_| "{\n  \"credentials\": \"***\"\n}\n".to_string()))?;
    Ok(StepScript { id: StepId::Drive, script: real, shown })
}

/// The part of a look that reads the expiry of the credential file.
fn credential_look(now: u64) -> String {
    format!(
        "if [ \"${{MODE:-apply}}\" = check ]; then\n  if ! $SUDO test -f {file}; then\n    echo 'AZ-MISSING=file:{file_plain}'; MISSING=$((MISSING + 1))\n  else\n    EXP=$($SUDO sed -n 's/.*\"expire\": *\\([0-9][0-9]*\\).*/\\1/p' {file} | head -n 1)\n    if [ -z \"$EXP\" ] || [ \"$EXP\" -le {now} ]; then echo 'AZ-DRIFT=credentials:expired'; DRIFT=$((DRIFT + 1)); fi\n  fi\nfi\n",
        file = sh_quote(CREDENTIALS_FILE),
        file_plain = CREDENTIALS_FILE,
    )
}

/// The script that only rewrites the credential file (the refresh every twelve hours, or when the
/// user is asked for a new one). The programs read the file again before every pass.
///
/// # Errors
///
/// The credential cannot be written as text.
pub fn credentials_script(credentials: &DriveCredentials) -> Outcome<StepScript> {
    let mut script = String::from(PRELUDE);
    script.push_str("CHANGED=0\nMISSING=0\nDRIFT=0\n");
    script.push_str(FILE_FUNCTIONS);
    script.push_str("TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\n");
    let mut shown = script.clone();
    script.push_str(&heredoc("AZLIN_DRIVE_CREDENTIALS", &credentials.text()?)?);
    shown.push_str("cat > \"$TMP/text\" <<'AZLIN_DRIVE_CREDENTIALS'\n***\nAZLIN_DRIVE_CREDENTIALS\n");
    let tail = format!("put 0600 {SYNC_USER}:{SYNC_USER} {} < \"$TMP/text\"\n{}", sh_quote(CREDENTIALS_FILE), finish(false));
    script.push_str(&tail);
    shown.push_str(&tail);
    Ok(StepScript { id: StepId::Drive, script, shown })
}

/// What happens to old mail when the rule is first written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backlog {
    /// The user has not decided: old mail is neither copied nor deleted.
    Undecided,
    /// Old mail is copied and kept on the server.
    Copy,
    /// Old mail is copied, then deleted like new mail.
    CopyDelete,
}

/// The sync rule of one mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxRule {
    pub address: String,
    pub login: String,
    pub password_file: String,
    pub delete_after_sync: bool,
    pub delay_seconds: u64,
    pub backlog: Backlog,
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
        "if id -u {DELIVER_USER} >/dev/null 2>&1; then\n  $SUDO install -d -m 0755 -o root -g root {ETC_DIR}\n  $SUDO install -d -m 0700 -o {DELIVER_USER} -g {DELIVER_USER} {ETC_DIR}/mailboxes\n  printf '%s' \"$PASSWORD\" | $SUDO install -m 0600 -o {DELIVER_USER} -g {DELIVER_USER} /dev/stdin {path}\nfi\n"
    ))
}

impl MailboxRule {
    /// A rule for `address`, which logs in with the address itself. Mail is deleted after it is in
    /// the drive, after a day.
    #[must_use]
    pub fn new(address: &str) -> MailboxRule {
        MailboxRule {
            address: address.to_string(),
            login: address.to_string(),
            password_file: mailbox_secret_path(address),
            delete_after_sync: true,
            delay_seconds: 24 * 3600,
            backlog: Backlog::Undecided,
        }
    }
}

/// `rules.json`: what is read from Stalwart and what is done with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub version: u32,
    pub jmap: String,
    pub poll_seconds: u64,
    pub spool_max_bytes: u64,
    pub min_free_bytes: u64,
    pub max_message_bytes: u64,
    pub mailboxes: Vec<MailboxRule>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            version: FILE_VERSION,
            jmap: crate::stalwart_plan::ADMIN_URL.to_string(),
            poll_seconds: 20,
            spool_max_bytes: 1024 * 1024 * 1024,
            min_free_bytes: 512 * 1024 * 1024,
            max_message_bytes: 50 * 1024 * 1024,
            mailboxes: Vec::new(),
        }
    }
}

impl Rules {
    /// Checks every field and writes the file's text.
    ///
    /// # Errors
    ///
    /// `azworkspace-rules-bad` with the field, or `azworkspace-rules-delete-without-rule` for a
    /// backlog that is deleted when the mailbox does not delete.
    pub fn text(&self, limits: &Limits) -> Outcome<String> {
        let bad = |field: &str| Err(Words::new("azworkspace-rules-bad").arg("field", field));
        if self.version != FILE_VERSION {
            return bad("version");
        }
        if !(5..=3600).contains(&self.poll_seconds) {
            return bad("poll_seconds");
        }
        if self.max_message_bytes == 0 || self.max_message_bytes > 64 * 1024 * 1024 {
            return bad("max_message_bytes");
        }
        if self.mailboxes.len() > 1000 {
            return bad("mailboxes");
        }
        for rule in &self.mailboxes {
            let safe = |text: &str| {
                text.len() <= limits.address_chars
                    && text.matches('@').count() == 1
                    && !text.starts_with('@')
                    && !text.ends_with('@')
                    && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b'@' | b'+'))
            };
            if !safe(&rule.address) {
                return bad("mailboxes.address");
            }
            if !safe(&rule.login) {
                return bad("mailboxes.login");
            }
            if rule.password_file != mailbox_secret_path(&rule.address) {
                return bad("mailboxes.password_file");
            }
            if rule.delay_seconds > MAX_DELAY_SECONDS {
                return bad("mailboxes.delay_seconds");
            }
            if rule.backlog == Backlog::CopyDelete && !rule.delete_after_sync {
                return Err(Words::new("azworkspace-rules-delete-without-rule"));
            }
        }
        let mut text = serde_json::to_string_pretty(self).map_err(|_| Words::new("azworkspace-rules-bad").arg("field", "json"))?;
        text.push('\n');
        Ok(text)
    }
}

/// The script of the `SyncRule` step: writes `rules.json`; a look compares it with what would be
/// written. When the file changes and the sync runs, it is restarted so that it reads the rule.
///
/// # Errors
///
/// The rules are not valid ([`Rules::text`]).
pub fn rules_script(rules: &Rules, mode: Mode, limits: &Limits) -> Outcome<StepScript> {
    let text = rules.text(limits)?;
    let mut script = String::from(PRELUDE);
    if mode == Mode::Check {
        script.push_str("MODE=check\n");
    }
    script.push_str("CHANGED=0\nMISSING=0\nDRIFT=0\n");
    script.push_str(FILE_FUNCTIONS);
    script.push_str("TMP=$(mktemp -d)\ntrap 'rm -rf \"$TMP\"' EXIT\n");
    script.push_str(&heredoc("AZLIN_SYNC_RULES", &text)?);
    script.push_str(&format!("put 0600 {DELIVER_USER}:{DELIVER_USER} {} < \"$TMP/text\"\n", sh_quote(RULES_FILE)));
    script.push_str("if [ \"${MODE:-apply}\" != check ] && [ \"$CHANGED\" = 1 ] && $SUDO systemctl is-active --quiet azlin-deliver.service; then\n  $SUDO systemctl restart azlin-deliver.service\nfi\n");
    script.push_str(&finish(false));
    Ok(StepScript { id: StepId::SyncRule, shown: script.clone(), script })
}

/// The script that reads what `azdrive deliver check` and `azdrive sync check` say on the server.
/// Both end with `AZ-STATE=` and one `AZ-DRIFT=<code>` per problem (the codes of the contract);
/// this script runs the deliver side as its user and the sync side as its own, and prints every
/// code, the deliver side's then the sync side's, and one `STATE-deliver=` and `STATE-sync=` line.
/// With `online` they also ask Stalwart and the storage. Exit 2 of a side is a normal answer.
#[must_use]
pub fn program_check_script(online: bool) -> String {
    let flag = if online { " --online" } else { "" };
    format!(
        "{PRELUDE}run_check() {{\n  # run_check <side> <user>: the answer of that side of the program, as its user; exit 2 is a normal answer\n  out=$($SUDO runuser -u \"$2\" -- \"{BIN_DIR}/azdrive\" \"$1\" check{flag} 2>/dev/null || true)\n  printf '%s\\n' \"$out\" | grep '^AZ-DRIFT=' || true\n  STATE=$(printf '%s\\n' \"$out\" | sed -n 's/^AZ-STATE=//p' | tail -n 1)\n  echo \"STATE-$1=${{STATE:-none}}\"\n}}\nrun_check deliver {DELIVER_USER}\nrun_check sync {SYNC_USER}\n"
    )
}

/// What the two sides of the program said about themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramCheck {
    /// The state each side printed (`unchanged`, `needed`, `drift`), or none.
    pub deliver: Option<String>,
    pub sync: Option<String>,
    /// The codes of the problems, in order.
    pub codes: Vec<String>,
}

/// Reads what [`program_check_script`] printed.
#[must_use]
pub fn parse_program_check(stdout: &str, limits: &Limits) -> ProgramCheck {
    let state = |name: &str| {
        crate::stalwart_plan::values(stdout, &format!("STATE-{name}"), 16)
            .into_iter()
            .next()
            .filter(|s| matches!(*s, "unchanged" | "needed" | "drift"))
            .map(str::to_string)
    };
    let codes = crate::stalwart_plan::values(stdout, "AZ-DRIFT", limits.name_chars * 2)
        .into_iter()
        .take(limits.dns_records_per_answer)
        .map(crate::words::redact_hex_runs)
        .collect();
    ProgramCheck { deliver: state("deliver"), sync: state("sync"), codes }
}

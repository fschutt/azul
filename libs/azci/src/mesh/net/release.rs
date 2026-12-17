//! A new azci for the machines of one person. The founder signs a record with the owner key: the version, the target (the kind of
//! machine the file is for), the hash and the size of the file. A member that asks takes the record and the file over the mesh,
//! checks the signature against the owner key of its list, the size and the hash, runs the new file once with `--version`, and
//! only then swaps it for the running one. The old file stays beside it as `azci.prev`.
//!
//! A file for x86_64 is made for one processor level (`artifact.rs`), and its kind is the target with the level:
//! `x86_64-unknown-linux-musl-x86-64-v3`. A member asks for the kinds its processor runs, the best first, asks every member for each kind,
//! and takes the newest record that is newer than its program. When the new file stops on an illegal instruction it asks for the next lower kind.
//!
//! Nothing is installed by itself: `azci update` shows what is there, `azci update --apply` swaps the file of this machine. A file
//! that a package manager owns is never touched. Every member that has a record serves it onward, so a machine that cannot reach
//! the founder takes it from another member. A record of an older version than the one running is not applied (no downgrade).

use crate::fsio::write_private;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::Duration,
};

use serde_json::{json, Value};

use crate::{artifact, clock::now_s, fsio::read_capped};

use super::{
    blobs,
    keys::{self, Owner, DOMAIN_RELEASE},
    limits::*,
    util::{hex, unhex, Home},
};

/// What a record says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub target: String,
    /// `sha384:` and 96 hex digits: the name of the file.
    pub id: String,
    pub size: u64,
    pub issued: u64,
}

/// What `install` says when the new file stopped on an illegal instruction (the processor lacks a feature the file needs): the caller
/// takes the next lower processor level.
pub const ILLEGAL_INSTRUCTION: &str = "an illegal instruction";

/// The kind of machine this program is for.
pub fn target() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64", target_env = "musl")) {
        "x86_64-unknown-linux-musl"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64", target_env = "musl")) {
        "aarch64-unknown-linux-musl"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else {
        "unknown"
    }
}

/// The target a file name says: `azci-x86_64-unknown-linux-musl` is for `x86_64-unknown-linux-musl`.
pub fn target_of_file_name(name: &str) -> Option<String> {
    name.strip_prefix("azci-").filter(|t| valid_target(t)).map(str::to_string)
}

/// The version without its build part: `0.1.1+g1a2b3c4d5e6f` is `0.1.1`. `azci --version` says the build (the commit) after a `+`, a record
/// of a release names the version only.
pub fn base_version(version: &str) -> &str {
    version.split('+').next().unwrap_or("")
}

/// Runs `file --version`. A file that was just written is busy for a moment when another thread of this program started a program
/// at that time (the copy of the write handle lives until that program has started), so a busy file is tried again.
fn run_version(file: &Path) -> io::Result<Output> {
    let mut tries = 0;
    loop {
        match Command::new(file).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < 40 => {
                tries += 1;
                thread::sleep(Duration::from_millis(25));
            }
            other => return other,
        }
    }
}

/// What a program says with `--version` (`azci 0.1.1` and `azci 0.1.1+g1a2b3c4d5e6f` are both `0.1.1`). It is run, so it must be a file
/// for this machine.
pub fn version_of(file: &Path) -> Result<String, String> {
    let out = run_version(file).map_err(|e| format!("{} does not run here ({e}); make it executable, or name its version with --version", file.display()))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    said.strip_prefix("azci ").filter(|v| valid_version(v)).map(|v| base_version(v).to_string()).ok_or_else(|| format!("{} says {said:?} to --version, not `azci <version>`", file.display()))
}

/// Whether `target` can be a name of a kind of machine and a part of a file name: 3 to 64 of `a-z 0-9 _ -`.
pub fn valid_target(target: &str) -> bool {
    (3..=64).contains(&target.len()) && target.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Whether `version` is a version: 1 to 32 characters of `0-9 a-z A-Z . - +`, starting with a digit.
pub fn valid_version(version: &str) -> bool {
    (1..=32).contains(&version.len())
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

/// Whether a machine of system `os` and cpu `arch` (as `std::env::consts` names them) runs the file of `target`.
pub fn target_fits(os: &str, arch: &str, target: &str) -> bool {
    match os {
        "linux" => target.starts_with(&format!("{arch}-unknown-linux-")),
        "macos" => target == format!("{arch}-apple-darwin"),
        "windows" => target.starts_with(&format!("{arch}-pc-windows-")),
        _ => false,
    }
}

/// The records that members offered, newest first: the higher version goes first, and of two records of one version the later issued
/// goes first. Equal records keep the order in which the members answered. `T` stands for what the caller keeps
/// with a record (the member that gave it).
pub fn newest_first<T>(mut offers: Vec<(Release, T)>) -> Vec<(Release, T)> {
    offers.sort_by(|(a, _), (b, _)| {
        if newer(&a.version, &b.version) {
            std::cmp::Ordering::Less
        } else if newer(&b.version, &a.version) {
            std::cmp::Ordering::Greater
        } else {
            b.issued.cmp(&a.issued)
        }
    });
    offers
}

/// Whether version `candidate` is newer than `than`: the numbers before the first `-` or `+` compare one by one (missing ones are 0),
/// and a version with a `-` suffix is older than the same numbers without it.
pub fn newer(candidate: &str, than: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> { v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect() };
    let (a, b) = (numbers(candidate), numbers(than));
    for at in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(at).copied().unwrap_or(0), b.get(at).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    !candidate.contains('-') && than.contains('-')
}

impl Release {
    fn body(&self, owner_suite: u16, owner_keys: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "v": 1, "kind": "azci-release", "version": self.version, "target": self.target, "id": self.id, "size": self.size,
            "issued": self.issued, "owner": {"suite": owner_suite, "keys": owner_keys},
        }))
        .unwrap_or_default()
    }

    /// The record, signed by the owner: `{"v":1,"body":<hex>,"sig":<hex>}`.
    pub fn sign(&self, owner: &Owner) -> Result<Value, String> {
        let body = self.body(owner.verify.suite.0, &hex(&owner.verify.to_bytes()));
        let signature = owner.sign(DOMAIN_RELEASE, &body)?;
        Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
    }

    /// Reads a signed record and checks it: the signature is the owner's, whose keys are exactly `pinned_owner_keys` (the owner of this
    /// mesh), and every field is of its kind and under its cap.
    pub fn open(envelope: &Value, pinned_owner_keys: &str) -> Result<Release, String> {
        if envelope.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the record of the release is of a version this AzCI does not read".to_string());
        }
        let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the record has no body")?;
        let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the record has no signature")?;
        let body = unhex(body_hex, MAX_RELEASE_RECORD)?;
        let signature = unhex(sig_hex, keys::MAX_SIG_BYTES)?;
        let value: Value = serde_json::from_slice(&body).map_err(|e| format!("the body of the record is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(1) || value.get("kind").and_then(Value::as_str) != Some("azci-release") {
            return Err("the body of the record is not a release of azci that this AzCI reads".to_string());
        }
        let owner = value.get("owner").ok_or("the record names no owner")?;
        let suite = owner.get("suite").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("the owner of the record has no suite")?;
        let owner_keys = owner.get("keys").and_then(Value::as_str).ok_or("the owner of the record has no keys")?;
        if owner_keys != pinned_owner_keys {
            return Err("the record is signed by another owner than the one of this mesh".to_string());
        }
        keys::verify(&keys::verify_keys_of(suite, owner_keys)?, DOMAIN_RELEASE, &body, &signature)?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the record has no {key}"));
        let number = |key: &str| value.get(key).and_then(Value::as_u64).ok_or_else(|| format!("the record has no {key}"));
        let release = Release { version: text("version")?, target: text("target")?, id: text("id")?, size: number("size")?, issued: number("issued")? };
        if !valid_version(&release.version) {
            return Err(format!("{:?} is not a version", release.version));
        }
        if !valid_target(&release.target) {
            return Err(format!("{:?} is not a target", release.target));
        }
        if !blobs::valid_id(&release.id) {
            return Err(format!("{:?} is not the name of a file", release.id));
        }
        if !(MIN_RELEASE_BYTES..=MAX_RELEASE_BYTES).contains(&release.size) {
            return Err(format!("a release of {} bytes; a file of AzCI is {} to {} MiB", release.size, MIN_RELEASE_BYTES >> 20, MAX_RELEASE_BYTES >> 20));
        }
        Ok(release)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what this machine holds

/// The file of the record for `target`.
pub fn record_file(home: &Home, target: &str) -> PathBuf {
    home.releases_dir().join(format!("{target}.json"))
}

/// The file of a release, by its name.
pub fn blob_file(home: &Home, id: &str) -> PathBuf {
    home.releases_dir().join(id.replace(':', "-"))
}

/// The record this machine holds for `target` and what it says; `None` when it holds none. A record that does not check is an error.
pub fn load(home: &Home, pinned_owner_keys: &str, target: &str) -> Result<Option<(Value, Release)>, String> {
    if !valid_target(target) {
        return Err(format!("{target:?} is not a target"));
    }
    let path = record_file(home, target);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = read_capped(&path, MAX_RELEASE_RECORD * 3)?;
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let release = Release::open(&envelope, pinned_owner_keys).map_err(|why| format!("{}: {why}", path.display()))?;
    if release.target != target {
        return Err(format!("{}: the record is for {}", path.display(), release.target));
    }
    Ok(Some((envelope, release)))
}

/// Keeps a record that checked (and, when `file` is given, its file) unless this machine holds one that is as new or newer. True when kept.
pub fn keep(home: &Home, envelope: &Value, release: &Release, file: Option<&Path>) -> Result<bool, String> {
    let owner_keys = envelope_owner_keys(envelope)?;
    if let Ok(Some((_, held))) = load(home, &owner_keys, &release.target) {
        let same = held.version == release.version && held.issued >= release.issued;
        if same || newer(&held.version, &release.version) {
            return Ok(false);
        }
    }
    fs::create_dir_all(home.releases_dir()).map_err(|e| format!("{}: {e}", home.releases_dir().display()))?;
    if let Some(file) = file {
        let to = blob_file(home, &release.id);
        if !to.is_file() {
            let part = to.with_extension("part");
            fs::copy(file, &part).map_err(|e| format!("{}: {e}", part.display()))?;
            fs::rename(&part, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    let text = serde_json::to_vec(envelope).map_err(|e| e.to_string())?;
    write_private(&record_file(home, &release.target), &text)?;
    Ok(true)
}

/// The owner keys that the body of a record names (the record is checked against the pinned ones elsewhere).
fn envelope_owner_keys(envelope: &Value) -> Result<String, String> {
    let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the record has no body")?;
    let body = unhex(body_hex, MAX_RELEASE_RECORD)?;
    let value: Value = serde_json::from_slice(&body).map_err(|e| format!("the body of the record is no JSON: {e}"))?;
    value.get("owner").and_then(|o| o.get("keys")).and_then(Value::as_str).map(str::to_string).ok_or_else(|| "the record names no owner".to_string())
}

/// What this machine holds, for the answer to a ping: `{target: {"version":..,"id":..}}`, only the records that check, at most
/// [`MAX_RELEASES`].
pub fn summary(home: &Home, pinned_owner_keys: &str) -> Value {
    let mut all: BTreeMap<String, Value> = BTreeMap::new();
    if let Ok(entries) = fs::read_dir(home.releases_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(target) = name.strip_suffix(".json") else { continue };
            if all.len() >= MAX_RELEASES {
                break;
            }
            if let Ok(Some((_, release))) = load(home, pinned_owner_keys, target) {
                if blob_file(home, &release.id).is_file() {
                    all.insert(release.target, json!({"version": release.version, "id": release.id}));
                }
            }
        }
    }
    json!(all)
}

/// The founder publishes `file`: it is kept by its hash, and the record for `target` is signed and kept. `version` is what the file
/// says with `--version`; a file for another kind of machine cannot be asked, so its version is the one the founder names.
pub fn publish(home: &Home, owner: &Owner, file: &Path, version: &str, target: &str) -> Result<(Value, Release), String> {
    if !valid_version(version) {
        return Err(format!("{version:?} is not a version (digits and dots, like 0.1.1)"));
    }
    if !valid_target(target) {
        return Err(format!("{target:?} is not a target (like x86_64-unknown-linux-musl)"));
    }
    let meta = fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if !meta.is_file() || !(MIN_RELEASE_BYTES..=MAX_RELEASE_BYTES).contains(&meta.len()) {
        return Err(format!("{} is not a file of {} to {} MiB", file.display(), MIN_RELEASE_BYTES >> 20, MAX_RELEASE_BYTES >> 20));
    }
    let mut head = [0u8; 4];
    fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| format!("{}: {e}", file.display()))?;
    if !program_magic_fits(&head, target) {
        return Err(format!("{} does not start like a program for {target}", file.display()));
    }
    let id = blobs::id_of_file(file)?;
    let signed = super::devices::load(home)?.ok_or("this machine is in no network")?;
    if hex(&owner.verify.to_bytes()) != signed.list.owner_keys {
        return Err("this is not the owner key of this mesh".to_string());
    }
    let release = Release { version: version.to_string(), target: target.to_string(), id, size: meta.len(), issued: now_s() };
    if let Some((_, held)) = load(home, &signed.list.owner_keys, target).ok().flatten() {
        if newer(&held.version, version) {
            return Err(format!("the mesh holds {} for {target} already; {version} is older", held.version));
        }
    }
    let envelope = release.sign(owner)?;
    // the same version published again replaces the file (a rebuilt file of one version)
    let _ = fs::remove_file(record_file(home, target));
    keep(home, &envelope, &release, Some(file))?;
    Ok((envelope, release))
}

/// Whether the first four bytes of a file are those of a program for `target`: ELF for Linux, Mach-O for macOS, `MZ` for Windows.
pub fn program_magic_fits(head: &[u8; 4], target: &str) -> bool {
    if target.contains("linux") {
        head == b"\x7fELF"
    } else if target.contains("apple") {
        matches!(head, [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe] | [0xfe, 0xed, 0xfa, 0xcf])
    } else if target.contains("windows") {
        head.starts_with(b"MZ")
    } else {
        false
    }
}

// ---------------------------------------------------------------------------------------------------------------
// applying

/// Who owns the file at `exe`, when a package manager does: its file is not replaced, the package manager updates it.
pub fn owned_by(exe: &Path) -> Option<&'static str> {
    let resolved = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let text = resolved.to_string_lossy().replace('\\', "/");
    const OWNERS: [(&str, &str); 12] = [
        ("/usr/bin/", "the packages of the system"),
        ("/usr/sbin/", "the packages of the system"),
        ("/usr/lib/", "the packages of the system"),
        ("/bin/", "the packages of the system"),
        ("/opt/homebrew/", "Homebrew"),
        ("/usr/local/Cellar/", "Homebrew"),
        ("/home/linuxbrew/", "Homebrew"),
        ("/nix/store/", "Nix"),
        ("/snap/", "snap"),
        ("/var/lib/flatpak/", "flatpak"),
        ("/Applications/", "an app bundle"),
        ("/usr/share/", "the packages of the system"),
    ];
    OWNERS.iter().find(|(prefix, _)| text.starts_with(prefix)).map(|(_, who)| *who)
}

/// Whether the process was stopped by the signal SIGILL (4).
fn stopped_by_illegal_instruction(status: &std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal() == Some(4)
    }
    #[cfg(not(unix))]
    {
        status.code() == Some(0xC000_001Du32 as i32)
    }
}

/// Swaps the program at `exe` for `file`: the file is copied beside it, run once with `--version` (which must say `azci <version>`,
/// with or without the build part `+g<commit>` after the version),
/// the running one becomes `<exe>.prev`, the new one takes its name. Any failure leaves `exe` as it was. The path of the old file is
/// the result.
pub fn install(file: &Path, exe: &Path, release: &Release) -> Result<PathBuf, String> {
    if cfg!(windows) {
        return Err("a running program cannot be replaced on Windows; the update is not built there".to_string());
    }
    if let Some(who) = owned_by(exe) {
        return Err(format!("{} belongs to {who}; update it with that, not with `azci update`", exe.display()));
    }
    let name = exe.file_name().ok_or("the program has no file name")?.to_string_lossy().to_string();
    let dir = exe.parent().ok_or("the program has no folder")?;
    let (new, prev) = (dir.join(format!("{name}.new")), dir.join(format!("{name}.prev")));
    let _ = fs::remove_file(&new);
    fs::copy(file, &new).map_err(|e| format!("{}: {e} (is the folder writable?)", new.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&new, fs::Permissions::from_mode(program_mode(exe))).map_err(|e| format!("{}: {e}", new.display()))?;
    }
    let ran = run_version(&new);
    let said = match ran {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Ok(out) => {
            let _ = fs::remove_file(&new);
            if stopped_by_illegal_instruction(&out.status) {
                return Err(format!("the new file stopped on {ILLEGAL_INSTRUCTION}: its processor level is above this one; the program is unchanged"));
            }
            return Err(format!("the new file does not run here (exit {}); nothing was changed", out.status));
        }
        Err(e) => {
            let _ = fs::remove_file(&new);
            return Err(format!("the new file does not run here ({e}); nothing was changed"));
        }
    };
    if said.strip_prefix("azci ").map(base_version) != Some(base_version(&release.version)) {
        let _ = fs::remove_file(&new);
        return Err(format!("the new file says {said:?}, the record says azci {}; nothing was changed", release.version));
    }
    let _ = fs::remove_file(&prev);
    fs::rename(exe, &prev).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = fs::rename(&new, exe) {
        let _ = fs::rename(&prev, exe);
        return Err(format!("{}: {e}; the old file is back", exe.display()));
    }
    Ok(prev)
}

/// The mode of the new program: the mode of the program it replaces, with the execute bit set wherever the read bit is (0755 for a
/// program that is new). The accounts that run the old program run the new one, whatever the umask of this process is.
#[cfg(unix)]
pub fn program_mode(exe: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(exe) {
        Ok(meta) => {
            let mode = meta.permissions().mode() & 0o777;
            mode | ((mode & 0o444) >> 2) | 0o100
        }
        Err(_) => 0o755,
    }
}

/// Puts the file that `install` kept as `<exe>.prev` back; the file that runs now becomes the new `.prev`.
pub fn rollback(exe: &Path) -> Result<PathBuf, String> {
    if cfg!(windows) {
        return Err("a running program cannot be replaced on Windows".to_string());
    }
    if let Some(who) = owned_by(exe) {
        return Err(format!("{} belongs to {who}", exe.display()));
    }
    let name = exe.file_name().ok_or("the program has no file name")?.to_string_lossy().to_string();
    let dir = exe.parent().ok_or("the program has no folder")?;
    let (prev, swap) = (dir.join(format!("{name}.prev")), dir.join(format!("{name}.swap")));
    if !prev.is_file() {
        return Err(format!("there is no {} to go back to", prev.display()));
    }
    let _ = fs::remove_file(&swap);
    fs::rename(exe, &swap).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = fs::rename(&prev, exe) {
        let _ = fs::rename(&swap, exe);
        return Err(format!("{}: {e}; nothing was changed", prev.display()));
    }
    fs::rename(&swap, &prev).map_err(|e| format!("{}: {e}", prev.display()))?;
    Ok(prev)
}

// ---------------------------------------------------------------------------------------------------------------
// what the machines of a mesh have

/// For each machine of a view (the JSON objects of `cli::view`) whether its azci is the newest release the mesh holds for its target:
/// `{"name","azci","target","latest","state","why","this_machine"}`. `state` is `current`, `behind`, `offline`, `unknown` (the machine
/// does not say its target: an older azci) or `no-release` (no member holds a record for that target). `holders` names a member
/// that holds the latest.
pub fn states(machines: &[Value]) -> Vec<Value> {
    // the newest version of each target, and who holds it
    let mut latest: BTreeMap<String, (String, String)> = BTreeMap::new();
    for m in machines {
        let Some(held) = m.get("releases").and_then(Value::as_object) else { continue };
        let name = m.get("name").and_then(Value::as_str).unwrap_or("?").to_string();
        for (target, what) in held {
            let Some(version) = what.get("version").and_then(Value::as_str) else { continue };
            let better = latest.get(target).is_none_or(|(have, _)| newer(version, have));
            if better {
                latest.insert(target.clone(), (version.to_string(), name.clone()));
            }
        }
    }
    machines
        .iter()
        .map(|m| {
            let text = |key: &str| m.get(key).and_then(Value::as_str);
            let (name, azci, target) = (text("name").unwrap_or("?"), text("azci"), text("target"));
            let this = m.get("this_machine").and_then(Value::as_bool) == Some(true);
            // the newest of the kinds of this machine's target: the file of each processor level has the version of the release
            let held = target.and_then(|t| {
                latest
                    .iter()
                    .filter(|(kind, _)| artifact::split_kind(kind).0 == t)
                    .map(|(_, held)| held)
                    .fold(None::<&(String, String)>, |best, held| match best {
                        Some(best) if !newer(&held.0, &best.0) => Some(best),
                        _ => Some(held),
                    })
            });
            let (state, why) = if m.get("online").and_then(Value::as_bool) != Some(true) {
                ("offline", text("why").map(str::to_string))
            } else if target.is_none() {
                ("unknown", Some("this machine does not say which file it is; its azci is older than the update".to_string()))
            } else {
                match (held, azci) {
                    (None, _) => ("no-release", Some(format!("no member holds a release for {}", target.unwrap_or("?")))),
                    (Some((version, who)), Some(azci)) if newer(version, azci) => ("behind", Some(format!("{version} is held by {who}"))),
                    (Some(_), _) => ("current", None),
                }
            };
            json!({
                "name": name, "azci": azci, "target": target, "latest": held.map(|(v, _)| v.clone()), "state": state, "why": why,
                "this_machine": this,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "release_test.rs"]
mod tests;

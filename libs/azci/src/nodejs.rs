//! Node for the steps of a node that run the real Node: the pinned archives of nodejs.org, one for each major version of [`MAJORS`], the check
//! of `node --version`, and the folders `node24` and `node22` of the store that hold the unpacked archives.
//!
//! The row `nodeMAJOR` of `tools.json` pins one archive for each linux processor, x86_64 and aarch64: its file name, its address and its
//! SHA-256, as nodejs.org lists them in SHASUMS256.txt. The archive goes into the folder of the same name in the store: the digest is checked ahead of the unpack, the
//! folders and files get their modes explicitly (0700 and 0600), and the digest of the archive is written last, so that a folder with a
//! digest is a complete one.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use azlin_run_program::{Env, Output, Program, Run, Time, SYSTEM};
use azul_crypto::hash::{HashAlg, Hasher};
use serde_json::Value;

use crate::{private, runtime};

/// The major versions that have a pinned archive. The first is the one for whoever names no version.
pub static MAJORS: [u32; 2] = [24, 22];
/// The file of that folder that holds the digest of the archive that was unpacked. It is written last.
pub(crate) const DIGEST_FILE: &str = "archive.sha256";
/// The file of that folder that holds the digest of the unpacked tree. It is written ahead of the digest of the archive.
pub(crate) const TREE_FILE: &str = "tree.sha256";
/// The archives have about 30 MiB; a larger one is cut.
const MOST_ARCHIVE_BYTES: u64 = 128 << 20;
/// The download of the archive takes at most this long.
const DOWNLOAD_SECONDS: u64 = 600;
/// A tree of more files than this is a tree other than Node: the digest of it stops.
const MOST_FILES: usize = 100_000;
/// A tree of more bytes than this is another tree too.
const MOST_BYTES: u64 = 2 << 30;
/// The first bytes of the digest of a tree: what the digest is of. They are the same for every major version, so a tree of before stays good.
const TREE_TAG: &[u8] = b"azci node22 tree 1\n";
/// The only address a pin may have: the downloads of nodejs.org.
const ADDRESS: &str = "https://nodejs.org/dist/";
/// The ending of the archive, which the folder at the top of the archive shares its name with.
const ENDING: &str = ".tar.xz";

/// The pinned archive of one major version of Node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// `22.24.0`
    pub version: String,
    pub major: u32,
    /// `node-v22.24.0-linux-x64.tar.xz`
    pub file: String,
    pub url: String,
    /// 64 lower-case hex digits.
    pub sha256: String,
}

/// The row of `tools.json` for a major version, and the name of the folder of its unpacked archive below the store.
fn row_of(major: u32) -> String {
    format!("node{major}")
}

impl Pin {
    /// The folder of the unpacked archive, below `store`.
    pub fn folder(&self, store: &Path) -> PathBuf {
        store.join(self.name())
    }

    /// The name of that folder: `node24`.
    pub fn name(&self) -> String {
        row_of(self.major)
    }

    /// The folder at the top of the archive: the file name with the ending cut off.
    pub fn top(&self) -> &str {
        self.file.strip_suffix(ENDING).unwrap_or(&self.file)
    }

    /// The `node` program of its folder in `store`.
    pub fn program(&self, store: &Path) -> PathBuf {
        self.folder(store).join(self.top()).join("bin").join("node")
    }
}

/// The key of the pin for a system: `linux_amd64` for linux x86_64, `linux_aarch64` for linux aarch64. Other systems have no approved archive.
pub fn platform_key(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("linux_amd64"),
        ("linux", "aarch64") => Some("linux_aarch64"),
        _ => None,
    }
}

/// The pin of a major version for the system `key`, from the manifest `tools.json`.
pub fn pin_of(manifest: &str, major: u32, key: &str) -> Result<Pin, String> {
    let json: Value = serde_json::from_str(manifest).map_err(|e| format!("tools.json: {e}"))?;
    let name = row_of(major);
    let row = json.get(&name).ok_or_else(|| format!("tools.json: the row {name} is missing"))?;
    let text = |field: &str| -> Result<String, String> {
        row.get(field).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("tools.json {name}: {field} is missing"))
    };
    let (file, url, sha256) = (text(&format!("{key}_file"))?, text(&format!("{key}_url"))?, text(&format!("{key}_sha256"))?);
    let version = text("version")?;
    if !version_of(&version).is_some_and(|[found, ..]| found == u64::from(major)) {
        return Err(format!("tools.json {name}: version is a version of Node {major}"));
    }
    let plain = !file.is_empty() && file.ends_with(ENDING) && file.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !file.starts_with('.');
    if !plain {
        return Err(format!("tools.json {name}: {key}_file is a file name that ends in {ENDING}"));
    }
    if !url.starts_with(ADDRESS) || !url.ends_with(&format!("/{file}")) {
        return Err(format!("tools.json {name}: {key}_url is an address of {ADDRESS} that ends in the file name"));
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        return Err(format!("tools.json {name}: {key}_sha256 is 64 lower-case hex digits"));
    }
    Ok(Pin { version, major, file, url, sha256 })
}

/// The pins for the system this program runs on, from the manifest of the program, in the order of [`MAJORS`]; the error is the blocker of a
/// system whose archives are unapproved.
pub fn pins_here(manifest: &str) -> Result<Vec<Pin>, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    match platform_key(os, arch) {
        Some(key) => MAJORS.iter().map(|major| pin_of(manifest, *major, key)).collect(),
        None => Err(format!(
            "Node comes as an archive for linux x86_64 and aarch64 only, and this node is {os} {arch}"
        )),
    }
}

/// The numbers of `v22.24.0`, `22.24.0` or `v22.24.0-nightly2026`: major, minor and patch.
pub fn version_of(text: &str) -> Option<[u64; 3]> {
    let word = text.split_whitespace().next()?;
    let core = word.strip_prefix('v').unwrap_or(word).split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let found = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    parts.next().is_none().then_some(found)
}

/// What `node --version` said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// A version of the major version that is wanted.
    Ready(String),
    /// A version of another one.
    Other(String),
    /// An answer other than a version.
    Unclear(String),
}

/// The judgement of the answer of `node --version`.
pub fn judge(answer: &str, major: u32) -> Seen {
    match version_of(answer) {
        Some([found, ..]) if found == u64::from(major) => Seen::Ready(answer.trim().to_string()),
        Some(_) => Seen::Other(answer.trim().to_string()),
        None => Seen::Unclear(answer.trim().chars().take(80).collect()),
    }
}

/// The answer of `node --version` of the program that the path of this node finds, `None` when the program is absent or fails.
pub fn system_answer() -> Option<String> {
    says(Program::on_path("node"))
}

/// The answer of `--version` of the program at `program`.
pub fn answer_of(program: &Path) -> Option<String> {
    says(Program::file(program))
}

/// How long a node may think about its version.
static ANSWERS_WITHIN: Duration = Duration::from_secs(60);

/// It gets the plain variables of the system: `NODE_OPTIONS` of the person could load other code, and no key of azci is for it.
fn says(program: Program) -> Option<String> {
    let ran = Run::new(program, ["--version"], Env::ours(&[SYSTEM]), Time::AtMost(ANSWERS_WITHIN)).err(Output::Dropped).run().ok()?;
    ran.went_well().then(|| ran.out.text().trim().to_string())
}

/// Whether the folder of the pin in `store` holds the unpacked pinned archive: the digest file names the digest of the pin, and the
/// program is a file. The digest file is written last, so that a folder with it is complete.
pub fn own_copy_is_pinned(store: &Path, pin: &Pin) -> bool {
    // drop: a digest that cannot be read proves nothing, and the archive is fetched and checked anew
    let digest = fs::read_to_string(pin.folder(store).join(DIGEST_FILE)).unwrap_or_default();
    digest.split_whitespace().next() == Some(pin.sha256.as_str()) && pin.program(store).is_file()
}

/// The programs that unpack the archive: `tar` by its name or its path, and the folders of the path of the node, where `tar` looks
/// for `xz`.
#[derive(Clone, Debug)]
pub struct Host {
    pub tar: String,
    pub path: Vec<PathBuf>,
}

impl Host {
    pub fn here() -> Host {
        let path = std::env::var_os("PATH").map(|text| std::env::split_paths(&text).collect()).unwrap_or_default();
        Host { tar: "tar".to_string(), path }
    }

    /// `tar` with an environment of its own: the path of the node and the locale C.
    fn tar_command(&self) -> Result<Command, String> {
        let path = std::env::join_paths(&self.path).map_err(|e| format!("the path of the node: {e}"))?;
        let mut command = Command::new(&self.tar);
        command.env_clear().env("PATH", path).env("LC_ALL", "C").stdin(std::process::Stdio::null());
        Ok(command)
    }
}

/// The blocker of a node whose `tar` lacks the xz that an xz archive takes.
pub static XZ_BLOCKER: &str = "xz is missing for the archive of Node";
/// The blocker of a node whose `tar` is absent.
pub static TAR_BLOCKER: &str = "tar is missing for the archive of Node";

/// Whether the node can unpack the archive: `Some(blocker)` names what is missing. `tar --version` says which tar it is. A bsdtar holds liblzma
/// and unpacks xz itself; another tar starts the program `xz` of the path of the node.
pub fn archive_blocker(host: &Host) -> Option<String> {
    let mut tar = host.tar_command().ok()?;
    tar.arg("--version");
    let probe = crate::system::when_free(|| tar.output());
    let said = match probe {
        Ok(said) if said.status.success() => said,
        _ => return Some(TAR_BLOCKER.to_string()),
    };
    if String::from_utf8_lossy(&said.stdout).contains("liblzma") || host.path.iter().any(|folder| is_program(&folder.join("xz"))) {
        return None;
    }
    Some(XZ_BLOCKER.to_string())
}

/// Whether `path` is a file that its owner can run.
fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o100 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Fetches the archive of the pin from nodejs.org to the file `to`: the download of the apt indexes, with its retry.
pub fn fetch_archive(pin: &Pin, to: &Path) -> Result<(), String> {
    crate::apt_index::download_with("curl", &pin.url, to, MOST_ARCHIVE_BYTES, DOWNLOAD_SECONDS)
}

/// A scratch folder that goes when the install ends, whatever way it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Puts the pinned archive into its folder of `store` and returns the path of its `node` program. The archive is fetched into
/// a scratch folder of the store, its SHA-256 is checked, and only an archive of the pinned digest is unpacked: into a fresh empty
/// folder of mode 0700, with `--no-same-owner`. The folders and files then get their modes explicitly: 0700 for each folder
/// and each program (a file below a folder `bin`, or a file that the archive makes runnable), 0600 for every other file. The digest of
/// the tree and, last, the digest of the archive are written. A copy that the folder holds is replaced.
pub fn install(store: &Path, pin: &Pin, host: &Host, fetch: &dyn Fn(&Pin, &Path) -> Result<(), String>) -> Result<PathBuf, String> {
    if let Some(blocker) = archive_blocker(host) {
        return Err(blocker);
    }
    let folder = pin.folder(store);
    private::make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let scratch = Scratch(folder.join(format!("incoming.{}", std::process::id())));
    let _ = fs::remove_dir_all(&scratch.0);
    private::make_folder(&scratch.0).map_err(|e| format!("{}: {e}", scratch.0.display()))?;
    let archive = scratch.0.join(&pin.file);
    fetch(pin, &archive)?;
    let digest = runtime::sha256(&archive)?;
    if digest != pin.sha256 {
        return Err(format!("{}: the archive has the digest {digest} and the pin says {}; the archive stays packed", pin.file, pin.sha256));
    }
    let tree = scratch.0.join("tree");
    private::make_folder(&tree).map_err(|e| format!("{}: {e}", tree.display()))?;
    unpack(host, &archive, &tree)?;
    let top = tree.join(pin.top());
    if !top.join("bin").join("node").is_file() {
        return Err(format!("{}: the archive lacks the folder {} with bin/node", pin.file, pin.top()));
    }
    set_modes(&top)?;
    let tree_digest = tree_digest(&top)?;
    let place = folder.join(pin.top());
    // the digest of the archive goes last: a stop in between leaves a folder that the next start replaces
    let _ = fs::remove_file(folder.join(DIGEST_FILE));
    if fs::symlink_metadata(&place).is_ok() {
        fs::rename(&place, scratch.0.join("replaced")).map_err(|e| format!("{}: {e}", place.display()))?;
    }
    fs::rename(&top, &place).map_err(|e| format!("{}: {e}", place.display()))?;
    private::write(&folder.join(TREE_FILE), format!("{tree_digest}\n")).map_err(|e| format!("{}: {e}", folder.join(TREE_FILE).display()))?;
    private::write(&folder.join(DIGEST_FILE), format!("{}  {}\n", pin.sha256, pin.file)).map_err(|e| format!("{}: {e}", folder.join(DIGEST_FILE).display()))?;
    Ok(pin.program(store))
}

/// Unpacks `archive` into the empty folder `into`: `tar -xJf ARCHIVE -C INTO --no-same-owner`, in an environment of its own that holds
/// the path of the node.
fn unpack(host: &Host, archive: &Path, into: &Path) -> Result<(), String> {
    let mut tar = host.tar_command()?;
    tar.arg("-xJf").arg(archive).arg("-C").arg(into).arg("--no-same-owner");
    let output = crate::system::when_free(|| tar.output()).map_err(|e| format!("{}: {e}", host.tar))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    // a tar that is told to unpack xz starts the program xz, and says so when that program is absent
    if said.contains("xz") && ["Cannot exec", "not found", "No such file"].iter().any(|words| said.contains(words)) {
        return Err(XZ_BLOCKER.to_string());
    }
    Err(format!("{} failed to unpack {}: {}", host.tar, archive.display(), said.trim().chars().take(300).collect::<String>()))
}

/// The modes of the unpacked tree: 0700 for a folder and for a program (a file below a folder `bin`, or a file that the archive made
/// runnable for its owner), 0600 for every other file. A link keeps what it is, and a thing other than a folder, file or link is an error.
#[cfg(unix)]
fn set_modes(root: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    fn walk(dir: &Path, below_bin: bool) -> Result<(), String> {
        let set = |path: &Path, mode: u32| fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| format!("{}: {e}", path.display()));
        set(dir, 0o700)?;
        let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.is_dir() {
                let bin = below_bin || path.file_name().is_some_and(|name| name == "bin");
                walk(&path, bin)?;
            } else if meta.is_file() {
                set(&path, if below_bin || meta.mode() & 0o100 != 0 { 0o700 } else { 0o600 })?;
            } else if !meta.file_type().is_symlink() {
                return Err(format!("{}: the archive holds a thing other than a folder, file or link", path.display()));
            }
        }
        Ok(())
    }
    walk(root, false)
}

#[cfg(not(unix))]
fn set_modes(_: &Path) -> Result<(), String> {
    Err("Node is unpacked on a Linux node".to_string())
}

/// The digest of a tree: SHA-256 over the names, the kinds, the modes, the contents of the files and the targets of the links, in the
/// order of the names. A file that is added, removed, changed or given another mode changes it.
pub fn tree_digest(root: &Path) -> Result<String, String> {
    let mut hasher = Hasher::new(HashAlg::Sha256);
    hasher.update(TREE_TAG);
    let (mut files, mut bytes) = (0usize, 0u64);
    digest_folder(root, root, &mut hasher, &mut files, &mut bytes)?;
    Ok(azul_crypto::vectors::encode_hex(&hasher.finalize().bytes))
}

fn digest_folder(root: &Path, dir: &Path, hasher: &mut Hasher, files: &mut usize, bytes: &mut u64) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let mut names: Vec<std::ffi::OsString> = fs::read_dir(dir).map_err(|e| failed(dir, e))?.filter_map(|entry| entry.ok().map(|entry| entry.file_name())).collect();
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let meta = fs::symlink_metadata(&path).map_err(|e| failed(&path, e))?;
        *files += 1;
        if *files > MOST_FILES {
            return Err(format!("{}: over {MOST_FILES} files, and a tree of Node has fewer", root.display()));
        }
        let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
        let kind: u8 = if meta.is_dir() {
            b'd'
        } else if meta.is_file() {
            b'f'
        } else if meta.file_type().is_symlink() {
            b'l'
        } else {
            return Err(format!("{}: a thing other than a folder, file or link", path.display()));
        };
        hasher.update(&[kind]);
        hasher.update(&mode_of(&meta).to_be_bytes());
        hasher.update(&(relative.len() as u32).to_be_bytes());
        hasher.update(relative.as_bytes());
        match kind {
            b'd' => digest_folder(root, &path, hasher, files, bytes)?,
            b'l' => {
                let target = fs::read_link(&path).map_err(|e| failed(&path, e))?.to_string_lossy().into_owned();
                hasher.update(&(target.len() as u32).to_be_bytes());
                hasher.update(target.as_bytes());
            }
            _ => {
                *bytes = bytes.saturating_add(meta.len());
                if *bytes > MOST_BYTES {
                    return Err(format!("{}: over {} MiB of files, and a tree of Node has fewer", root.display(), MOST_BYTES >> 20));
                }
                hasher.update(&meta.len().to_be_bytes());
                let mut file = fs::File::open(&path).map_err(|e| failed(&path, e))?;
                let mut chunk = vec![0u8; 1 << 20];
                loop {
                    let n = file.read(&mut chunk).map_err(|e| failed(&path, e))?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&chunk[..n]);
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> u32 {
    0
}

/// The program of the folder of the pin in `store`, when the folder is the pinned archive and its tree is the one that was unpacked:
/// the digest file names the pin, and the digest of the tree is the one that the install wrote. The tree is read in full on every call.
pub fn verified_program(store: &Path, pin: &Pin) -> Result<PathBuf, String> {
    let folder = pin.folder(store);
    if !own_copy_is_pinned(store, pin) {
        return Err(format!("{}: the folder lacks the unpacked archive {}", folder.display(), pin.file));
    }
    let wanted = fs::read_to_string(folder.join(TREE_FILE)).map_err(|e| format!("{}: {e}", folder.join(TREE_FILE).display()))?;
    let found = tree_digest(&folder.join(pin.top()))?;
    if wanted.trim() != found {
        return Err(format!("{}: the tree has the digest {found} and the install wrote {}", folder.join(pin.top()).display(), wanted.trim()));
    }
    Ok(pin.program(store))
}

#[cfg(test)]
#[path = "nodejs_test.rs"]
mod tests;

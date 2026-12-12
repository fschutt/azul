//! A place AzCI copies from and to: a database, a folder on disk or on an Azlin Drive, or
//! a web address, which can only be read. Tools are copied this way today. What a run takes
//! in and gives out can be later.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::Duration,
};

use crate::tools::Database;

/// `azdrive get` ends with this when the drive has no such file.
const NOT_ON_DRIVE: i32 = 66;
/// The most bytes one request to a web store asks for.
pub const LARGEST_PART: u64 = 1 << 20;
/// A longer answer is refused.
const LARGEST_ANSWER: u64 = 16 << 20;
/// How often a web store that says "too many requests" is asked, and the longest wait.
const TRIES: u32 = 5;
const LONGEST_WAIT: u64 = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    Disk(PathBuf),
    /// A folder of the Azlin Drive that `azdrive` is logged in to. `program`: how
    /// `azdrive` is started.
    Drive { program: Vec<String>, folder: String },
}

pub enum Location {
    Database(Database),
    Folder(Folder),
    /// A folder's layout behind a web address. It can only be read.
    Web(String),
}

impl Location {
    /// `drive:<folder>` is on the Azlin Drive. `libsql://…` is a database server,
    /// `https://…` a web store. A path that is a file, or is named like a database, is a
    /// database. Any other path is a folder.
    pub fn parse(text: &str, token: Option<String>) -> Location {
        if let Some(folder) = text.strip_prefix("drive:") {
            let program = std::env::var("AZCI_AZDRIVE")
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "azdrive".to_string());
            return Location::Folder(Folder::Drive {
                program: vec![program],
                folder: folder.trim_matches('/').to_string(),
            });
        }
        if text.starts_with("https://") || text.starts_with("http://") {
            return Location::Web(text.trim_end_matches('/').to_string());
        }
        if text.contains("://") {
            return Location::Database(Database::at(text, token));
        }
        let path = PathBuf::from(text);
        let like_a_database = [".db", ".sqlite", ".sqlite3"]
            .iter()
            .any(|end| text.ends_with(end));
        if path.is_file() || (like_a_database && !path.is_dir()) {
            Location::Database(Database::File(path))
        } else {
            Location::Folder(Folder::Disk(path))
        }
    }

    /// As it can be typed again, from any folder.
    pub fn name(&self) -> String {
        let whole = |path: &Path| {
            std::path::absolute(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .display()
                .to_string()
        };
        match self {
            Location::Database(Database::File(file)) => whole(file),
            Location::Database(Database::Server { url, .. }) => url.clone(),
            Location::Folder(Folder::Disk(folder)) => whole(folder),
            Location::Folder(Folder::Drive { folder, .. }) => format!("drive:{folder}"),
            Location::Web(url) => url.clone(),
        }
    }

    /// The name of this place is a web address, which no log line holds.
    pub fn names_an_address(&self) -> bool {
        matches!(self, Location::Web(_) | Location::Database(Database::Server { .. }))
    }

    pub fn same_as(&self, other: &Location) -> bool {
        match (self, other) {
            (Location::Database(a), Location::Database(b)) => a.same_as(b),
            _ => self.name() == other.name(),
        }
    }
}

struct Answer {
    status: u16,
    /// Seconds, from `Retry-After`.
    wait: Option<u64>,
    body: Vec<u8>,
}

/// The status and `Retry-After` of the headers `curl` printed.
fn read_headers(headers: &str) -> Option<(u16, Option<u64>)> {
    let mut status = None;
    let mut wait = None;
    for line in headers.lines() {
        if line.starts_with("HTTP/") {
            status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok());
            wait = None;
        } else if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("retry-after") {
                wait = value.trim().parse().ok();
            }
        }
    }
    status.map(|status| (status, wait))
}

/// What a message may say of a store: not its address. The text with the address, and then
/// the name of the host, replaced by "the tool store".
pub(crate) fn hidden(text: &str, address: &str) -> String {
    let mut out = text.replace(address, "the tool store");
    if let Some(host) = host_of(address) {
        out = out.replace(host, "the tool store");
        if let Some((name, _port)) = host.rsplit_once(':').filter(|(name, _)| !name.is_empty()) {
            out = out.replace(name, "the tool store");
        }
    }
    out
}

/// `host:port` of an address.
fn host_of(address: &str) -> Option<&str> {
    let rest = address.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|host| !host.is_empty())
}

/// How a message names one file of a store: the last part of its address.
fn file_of(address: &str) -> &str {
    address.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("a file")
}

/// A double-quoted string of a curl config file.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The config that `curl` reads on its standard input: the address and the part wanted. They
/// are on no command line, where every user of the machine could read them. An address with
/// a control character, a space, or a user name or password in it is refused.
fn curl_config(address: &str, part: Option<(u64, u64)>) -> Result<String, String> {
    if address.chars().any(|c| c.is_control() || c == ' ' || c == '"' || c == '\\') {
        return Err("an address of a tool store may hold no space, quote, backslash or control character".to_string());
    }
    if host_of(address).is_some_and(|host| host.contains('@')) {
        return Err("an address of a tool store holds no user name or password".to_string());
    }
    let mut config = format!("url = {}\n", quoted(address));
    if let Some((first, last)) = part {
        config.push_str(&format!("range = \"{first}-{last}\"\n"));
    }
    Ok(config)
}

/// The `curl` of one request. Everything that names the store goes to it on stdin.
fn curl_command(body: &Path) -> Command {
    let mut curl = Command::new("curl");
    curl.args(["--silent", "--show-error", "--max-time", "120", "--max-filesize"])
        .arg(LARGEST_ANSWER.to_string())
        .args(["--dump-header", "-", "--output"])
        .arg(body)
        .args(["--config", "-"]);
    curl
}

/// One GET with the system's `curl`. `part`: the first and the last byte wanted.
fn request(url: &str, part: Option<(u64, u64)>, scratch: &Path) -> Result<Answer, String> {
    fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let body = scratch.join("answer");
    // curl writes no file for an empty answer: the last one must not be read again
    let _ = fs::remove_file(&body);
    let config = curl_config(url, part)?;
    let name = file_of(url);
    let mut child = curl_command(&body)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("curl: no stdin")?;
    let writer = thread::spawn(move || stdin.write_all(config.as_bytes()));
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    let _ = writer.join();
    if !out.status.success() {
        let said = hidden(String::from_utf8_lossy(&out.stderr).trim(), url);
        return Err(format!("the tool store ({name}): {said}"));
    }
    let (status, wait) = read_headers(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| format!("the tool store ({name}): no answer"))?;
    Ok(Answer { status, wait, body: fs::read(&body).unwrap_or_default() })
}

/// What is at `url`, or the part of it from byte `first` to byte `last`. A store that says
/// it is asked too often is waited for. No message holds the address.
pub fn fetch(url: &str, part: Option<(u64, u64)>, scratch: &Path) -> Result<Vec<u8>, String> {
    // http:// only to this machine
    let allowed = ["https://", "http://127.0.0.1:", "http://localhost:"];
    if !allowed.iter().any(|start| url.starts_with(start)) {
        return Err("the address of a web store starts with https://".to_string());
    }
    let wanted = if part.is_some() { 206 } else { 200 };
    let mut tries = 1;
    loop {
        let answer = request(url, part, scratch)?;
        if answer.status == wanted {
            return Ok(answer.body);
        }
        if answer.status != 429 || tries >= TRIES {
            return Err(format!("the tool store ({}) answered HTTP {}", file_of(url), answer.status));
        }
        let wait = answer.wait.unwrap_or(60).min(LONGEST_WAIT);
        eprintln!("AzCI: the tool store asks to wait {wait} s");
        thread::sleep(Duration::from_secs(wait));
        tries += 1;
    }
}

fn azdrive(program: &[String], args: &[&str]) -> Result<Output, String> {
    let (first, rest) = program.split_first().ok_or("there is no azdrive program")?;
    Command::new(first)
        .args(rest)
        .args(args)
        .output()
        .map_err(|e| {
            format!("{first}: {e} (a drive: folder needs azdrive, logged in with `azdrive login`)")
        })
}

fn complaint(out: &Output) -> String {
    format!("azdrive: {}", String::from_utf8_lossy(&out.stderr).trim())
}

fn on_drive(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

impl Folder {
    /// The file `name` of the folder as a file on this machine; `None` when the folder
    /// has none. A drive's file is downloaded into `scratch`.
    pub fn get(&self, name: &str, scratch: &Path) -> Result<Option<PathBuf>, String> {
        match self {
            Folder::Disk(root) => Ok(Some(root.join(name)).filter(|file| file.is_file())),
            Folder::Drive { program, folder } => {
                fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
                let here = scratch.join(name.replace('/', "-"));
                let to = here.display().to_string();
                let remote = on_drive(folder, name);
                let out = azdrive(program, &["get", &remote, &to, "--raw", "--force"])?;
                match out.status.code() {
                    Some(0) => Ok(Some(here)),
                    Some(NOT_ON_DRIVE) => Ok(None),
                    _ => Err(complaint(&out)),
                }
            }
        }
    }

    /// [`Self::get`] for a file that never changes: one downloaded before is used again.
    pub fn get_once(&self, name: &str, scratch: &Path) -> Result<Option<PathBuf>, String> {
        let before = scratch.join(name.replace('/', "-"));
        match self {
            Folder::Drive { .. } if before.is_file() => Ok(Some(before)),
            _ => self.get(name, scratch),
        }
    }

    /// Writes a file of this machine into the folder as `name`.
    pub fn put(&self, name: &str, file: &Path) -> Result<(), String> {
        match self {
            Folder::Disk(root) => {
                let to = root.join(name);
                let failed = |e: std::io::Error| format!("{}: {e}", to.display());
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent).map_err(failed)?;
                }
                // beside it and renamed: nobody reads half a file
                let part = PathBuf::from(format!("{}.{}.part", to.display(), std::process::id()));
                fs::copy(file, &part).map_err(failed)?;
                fs::rename(&part, &to).map_err(failed)
            }
            Folder::Drive { program, folder } => {
                let from = file.display().to_string();
                let remote = on_drive(folder, name);
                let out = azdrive(program, &["put", &from, &remote, "--plain"])?;
                if out.status.success() {
                    Ok(())
                } else {
                    Err(complaint(&out))
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "location_test.rs"]
mod tests;

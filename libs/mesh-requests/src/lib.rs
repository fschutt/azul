//! The folder of the requests to join the mesh of AzCI, the one way AzCI and AzWorkspace both use it.
//!
//! A machine that serves the mesh (`azci mesh serve`) holds the requests to join in memory and mirrors each open one into the
//! folder as `<handle>.json`. A person decides with a command, the console or a window: the decision is a file `<handle>.accept`,
//! `<handle>.refuse` or `<handle>.ask` that names who decided and the digits of the code that person compared. The serving machine
//! reads it within half a second, acts, and leaves `<handle>.result` (`ok: ...` or `error: ...`) for a command or a window that
//! waits for it. Nothing in the folder is trusted: every file is read with a cap and a request that does not parse is skipped.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde_json::Value;

/// The most open requests that are read.
pub const MAX_REQUESTS: usize = 8;

/// The largest file of a request that is read.
pub const MAX_REQUEST_BYTES: usize = 64 << 10;

/// The largest answer that is read.
pub const MAX_RESULT_BYTES: usize = 16 << 10;

/// The longest name of a machine, in bytes: a member of the network, a machine that is added over ssh, and what AzWorkspace shows.
pub const MACHINE_NAME_MAX: usize = 48;

/// The longest handle of a request, in bytes: the name of the machine, and the number behind it when two have the same.
pub const MAX_NAME_BYTES: usize = 64;

/// The decisions a person can write.
pub const VERBS: [&str; 3] = ["accept", "refuse", "ask"];

/// The folder of the mesh's files from a way to read the variables: `AZCI_MESH_HOME`, else the node folder ([`node_dir_in`]).
///
/// # Errors
///
/// When no variable names a folder and `HOME` is not set.
pub fn mesh_dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    match get("AZCI_MESH_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => std::path::absolute(dir).map_err(|e| format!("AZCI_MESH_HOME: {e}")),
        None => node_dir_in(get),
    }
}

/// The node folder of AzCI from a way to read the variables: `AZCI_NODE_HOME`, else `AZCI_HOME/node`, else `~/.azlin/ci`.
///
/// # Errors
///
/// When no variable names a folder and `HOME` is not set.
pub fn node_dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let var = |name: &str| get(name).filter(|v| !v.is_empty());
    let absolute = |text: String, name: &str| std::path::absolute(text).map_err(|e| format!("{name}: {e}"));
    if let Some(dir) = var("AZCI_NODE_HOME") {
        return absolute(dir, "AZCI_NODE_HOME");
    }
    if let Some(home) = var("AZCI_HOME") {
        return Ok(absolute(home, "AZCI_HOME")?.join("node"));
    }
    let home = home_folder_in(get).ok_or("HOME is not set: set AZCI_HOME")?;
    Ok(home.join(".azlin").join("ci"))
}

/// The home folder of the person, from a way to read the variables: `HOME`, else `USERPROFILE`.
pub fn home_folder_in(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].iter().find_map(|name| get(name).filter(|v| !v.is_empty())).map(PathBuf::from)
}

/// A name of a machine as a file name: letters, digits, `-`, `_` and `.`, every other character a `-`, at most
/// [`MAX_NAME_BYTES`], never empty.
#[must_use]
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).take(MAX_NAME_BYTES).collect();
    let cleaned = cleaned.trim_matches(|c: char| c == '-' || c == '.').to_string();
    if cleaned.is_empty() {
        "machine".to_string()
    } else {
        cleaned
    }
}

/// The handle of a request from the name a person typed: [`clean_name`] without dots.
#[must_use]
pub fn handle_of(name: &str) -> String {
    clean_name(name).replace('.', "-")
}

/// What stands in front of the code in the text that `azci join` prints.
const CODE_LINE: &str = "  code:         ";

/// The line of `azci join` with the code of its request, as [`code_in`] reads it.
#[must_use]
pub fn code_line(code: &str) -> String {
    format!("{CODE_LINE}{code}")
}

/// The six digits of the code when `line` is the one of [`code_line`]: AzWorkspace reads them from a machine that it set up, and accepts the request with
/// the same code.
#[must_use]
pub fn code_in(line: &str) -> Option<String> {
    let digits = digits_of(line.trim_end().strip_prefix(CODE_LINE)?);
    (digits.len() == 6).then_some(digits)
}

/// The digits of a code as typed: `123 456` and `123456` are the same code.
#[must_use]
pub fn digits_of(code: &str) -> String {
    code.chars().filter(char::is_ascii_digit).collect()
}

/// The text of `key` of a request, `?` when it has none.
#[must_use]
pub fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("?")
}

/// The bytes of a file of at most `most` bytes.
///
/// # Errors
///
/// When it cannot be read or is larger.
pub fn read_capped(path: &Path, most: usize) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(most as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > most {
        return Err(format!("{} is larger than {most} bytes", path.display()));
    }
    Ok(bytes)
}

/// Makes a folder and the folders above it that are missing, each for this user alone: azci refuses a node folder that other accounts can
/// write in, and a window has the umask of the user, often 002.
fn make_folder(folder: &Path) -> std::io::Result<()> {
    let mut maker = fs::DirBuilder::new();
    maker.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        maker.mode(0o700);
    }
    maker.create(folder)
}

/// Writes `bytes` to `file` whole, readable by its owner only: a part file renamed over it, so a reader sees the old bytes or the
/// new ones. The folder is made when it is missing.
///
/// # Errors
///
/// When the folder or the file cannot be written.
pub fn write_private(file: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = file.parent().ok_or_else(|| format!("{}: no folder", file.display()))?;
    make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let name = file.file_name().and_then(|name| name.to_str()).ok_or_else(|| format!("{}: no file name", file.display()))?;
    let part = parent.join(format!(".{name}.part"));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    out.write_all(bytes).and_then(|()| out.sync_all()).map_err(|e| format!("{}: {e}", part.display()))?;
    drop(out);
    fs::rename(&part, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// The folder of the requests of one mesh folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requests {
    dir: PathBuf,
}

impl Requests {
    /// The requests of the mesh folder `mesh_dir`: its folder `requests`.
    #[must_use]
    pub fn of_mesh(mesh_dir: &Path) -> Requests {
        Requests { dir: mesh_dir.join("requests") }
    }

    /// The folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file of a request, of a decision (`accept`, `refuse`, `ask`) or of the answer (`result`).
    #[must_use]
    pub fn file(&self, handle: &str, ending: &str) -> PathBuf {
        self.dir.join(format!("{handle}.{ending}"))
    }

    /// The open requests at `now` (seconds since 1970), at most [`MAX_REQUESTS`], the one that ends first first. A file that is too
    /// large or does not parse is skipped.
    #[must_use]
    pub fn open(&self, now: u64) -> Vec<Value> {
        let mut all = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                if entry.path().extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Ok(bytes) = read_capped(&entry.path(), MAX_REQUEST_BYTES) else { continue };
                let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { continue };
                if value.get("expires").and_then(Value::as_u64).is_some_and(|at| at > now) {
                    all.push(value);
                }
                if all.len() >= MAX_REQUESTS {
                    break;
                }
            }
        }
        all.sort_by_key(|v| v.get("expires").and_then(Value::as_u64).unwrap_or(0));
        all
    }

    /// The open request `handle` at `now`.
    #[must_use]
    pub fn find(&self, handle: &str, now: u64) -> Option<Value> {
        self.open(now).into_iter().find(|r| text_of(r, "handle") == handle)
    }

    /// Writes the decision `verb` for the request `handle`: who decided (`cli`, `window`, `console`) and the digits of the code
    /// that person compared. An answer of before is taken away first, so that the next answer is the one of this decision.
    ///
    /// # Errors
    ///
    /// For a verb that is not one of [`VERBS`], and when the file cannot be written.
    pub fn write_decision(&self, handle: &str, verb: &str, from: &str, code: &str) -> Result<(), String> {
        if !VERBS.contains(&verb) {
            return Err(format!("no decision called {verb:?}"));
        }
        let handle = handle_of(handle);
        let _ = fs::remove_file(self.file(&handle, "result"));
        write_private(&self.file(&handle, verb), format!("{from}\n{}", digits_of(code)).as_bytes())
    }

    /// The decision that waits for the request `handle`, taken away: the verb, who decided, the digits of the code.
    #[must_use]
    pub fn take_decision(&self, handle: &str) -> Option<(&'static str, String, String)> {
        for verb in VERBS {
            let file = self.file(handle, verb);
            if !file.is_file() {
                continue;
            }
            let text = read_capped(&file, MAX_RESULT_BYTES).map(|bytes| String::from_utf8_lossy(&bytes).to_string()).unwrap_or_default();
            let _ = fs::remove_file(&file);
            let (from, given) = text.split_once('\n').unwrap_or((text.as_str(), ""));
            return Some((verb, from.trim().to_string(), given.to_string()));
        }
        None
    }

    /// Leaves the answer to a decision for the one that waits: `ok: TEXT` or `error: TEXT`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn write_result(&self, handle: &str, outcome: &Result<String, String>) -> Result<(), String> {
        let text = match outcome {
            Ok(done) => format!("ok: {done}"),
            Err(why) => format!("error: {why}"),
        };
        write_private(&self.file(handle, "result"), text.as_bytes())
    }

    /// The answer of the serving machine to a decision, once it is there, taken away: whether it said ok, and the text.
    #[must_use]
    pub fn take_result(&self, handle: &str) -> Option<(bool, String)> {
        let path = self.file(handle, "result");
        let bytes = read_capped(&path, MAX_RESULT_BYTES).ok()?;
        let _ = fs::remove_file(&path);
        let answer = String::from_utf8_lossy(&bytes).to_string();
        Some(match answer.split_once(": ") {
            Some(("ok", message)) => (true, message.to_string()),
            Some((_, message)) => (false, message.to_string()),
            None => (false, answer),
        })
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

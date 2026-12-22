//! What belongs to the repository of a job, at the hosts that take things from everybody (`door.rs`).
//!
//! A host that a secret may go to can take foreign data too: a gist, an issue of another repository, a package under another name. So with a secret
//! the door lets a request that writes through only for the repository itself, and for the packages that it has.

use std::{
    collections::BTreeSet,
    io::{self, Read},
    path::Path,
};

use serde_json::Value;

/// How much of a body is read to find the name of a package in it.
pub const FRONT: u64 = 256 * 1024;
const MOST_FILES: usize = 2000;
const LARGEST: u64 = 4 << 20;

/// The names that the files of a repository carry. They are read before the job starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// `owner/name` at GitHub.
    pub github: Option<String>,
    pub npm: BTreeSet<String>,
    pub crates: BTreeSet<String>,
    pub python: BTreeSet<String>,
}

/// `My.Project_x` and `my-project-x` are one project of Python.
fn python_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// The line that divides the parts of a form.
pub fn divider(kind: &str) -> Option<String> {
    let rest = kind.strip_prefix("multipart/form-data;")?.trim().strip_prefix("boundary=")?.trim_matches('"');
    (!rest.is_empty() && rest.len() <= 70 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_'()+,./:=?".contains(&b))).then(|| format!("--{rest}"))
}

/// The field `name` of a form. Its parts are read as the server reads them: by the divider, each with one plain line that names it. A second field of
/// this name, or a part that could be read in two ways, is an error. The parts have to begin in `front`: [`NoMoreParts`] looks at the rest.
fn name_in_form(kind: &str, front: &[u8]) -> Result<String, String> {
    let divider = divider(kind).ok_or("the form has no divider that can be read")?;
    let text = String::from_utf8_lossy(front);
    let divider = format!("{divider}\r\n");
    let mut parts = text.split(divider.as_str());
    if parts.next() != Some("") {
        return Err("the form does not begin with its divider".to_string());
    }
    let mut found = None;
    for part in parts {
        let (head, body) = part.split_once("\r\n\r\n").ok_or("a part of the form has no head")?;
        let mut lines = head.split("\r\n").filter(|line| line.to_ascii_lowercase().starts_with("content-disposition"));
        let line = lines.next().filter(|_| lines.next().is_none()).ok_or("a part of the form is named in two ways or in none")?;
        let rest = line.strip_prefix("Content-Disposition: form-data; name=\"").or_else(|| line.strip_prefix("content-disposition: form-data; name=\"")).ok_or("a part of the form has no plain name")?;
        let (name, behind) = rest.split_once('"').ok_or("a part of the form has no plain name")?;
        let plain = behind.is_empty() || (behind.starts_with("; filename=\"") && behind.ends_with('"') && behind.matches('"').count() == 2);
        if !plain || name.contains(['\\', '%', '&']) || name.trim() != name {
            return Err("a part of the form has no plain name".to_string());
        }
        if name.eq_ignore_ascii_case("name") && found.replace(body.split("\r\n").next().unwrap_or("").to_string()).is_some() {
            return Err("the form has two names of a package".to_string());
        }
    }
    found.ok_or_else(|| "the name of the package is not at the beginning of the form".to_string())
}

/// Reads the rest of a form and ends with an error when another part begins there: nobody has looked at its name.
pub struct NoMoreParts<R> {
    from: R,
    divider: Vec<u8>,
    /// The end of what was read, where a divider could have begun.
    tail: Vec<u8>,
}

impl<R: Read> NoMoreParts<R> {
    pub fn new(from: R, divider: &str, front: &[u8]) -> NoMoreParts<R> {
        let divider = format!("{divider}\r\n").into_bytes();
        NoMoreParts { from, tail: front[front.len().saturating_sub(divider.len() - 1)..].to_vec(), divider }
    }
}

impl<R: Read> Read for NoMoreParts<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let got = self.from.read(into)?;
        self.tail.extend_from_slice(&into[..got]);
        if self.tail.windows(self.divider.len()).any(|part| part == self.divider) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "another part of the form begins too late"));
        }
        let kept = self.tail.len().saturating_sub(self.divider.len() - 1);
        self.tail.drain(..kept);
        Ok(got)
    }
}

impl Own {
    pub fn of(root: &Path) -> Own {
        let mut own = Own { github: crate::native_policy::repo_of_remote(root).map(|name| name.to_ascii_lowercase()), ..Own::default() };
        let files = crate::runner::checkout_files(root).unwrap_or_default();
        let named = files.iter().filter(|file| matches!(file.rsplit('/').next(), Some("package.json" | "Cargo.toml" | "pyproject.toml")) && !file.contains("node_modules/"));
        for file in named.take(MOST_FILES) {
            let Ok(text) = crate::fsio::read_text_capped(&root.join(file), LARGEST) else { continue };
            if file.ends_with("package.json") {
                own.npm.extend(serde_json::from_str::<Value>(&text).ok().and_then(|value| value["name"].as_str().map(str::to_string)));
                continue;
            }
            let Ok(table) = text.parse::<toml::Table>() else { continue };
            let name = |part: &str| table.get(part).and_then(|part| part.get("name")).and_then(toml::Value::as_str).map(str::to_string);
            if file.ends_with("Cargo.toml") {
                own.crates.extend(name("package"));
            } else {
                own.python.extend(name("project").map(|name| python_name(&name)));
            }
        }
        own
    }

    /// Whether a request that carries a secret, or writes, may go to the host. `kind` is its `Content-Type`, `front` the beginning of its body.
    pub fn allows(&self, host: &str, method: &str, path: &str, kind: &str, front: &[u8]) -> Result<(), String> {
        let reads = matches!(method, "GET" | "HEAD" | "OPTIONS");
        if matches!(host, "github.com" | "gist.github.com") && !reads {
            // a clone asks with POST; a push takes the other name
            let clones = host == "github.com" && path.ends_with("/git-upload-pack") && !path.contains(['%', '?']);
            return if clones { Ok(()) } else { Err("it writes to something else than the repository of the job".to_string()) };
        }
        if !matches!(host, "api.github.com" | "uploads.github.com" | "registry.npmjs.org" | "crates.io" | "upload.pypi.org" | "test.pypi.org") || (reads && !host.ends_with("github.com")) {
            return Ok(());
        }
        // `/repos/acme/site/../../other/x` is another repository for a server that tidies it up
        let clean = crate::door_http::decoded(path, false).filter(|path| !path.contains(['\\', '\0']) && !path.split('/').any(|part| part == "." || part == "..") && !path.contains("//")).ok_or("its address is not a plain one")?;
        let parts: Vec<&str> = clean.trim_start_matches('/').split('/').collect();
        match host {
            "api.github.com" | "uploads.github.com" => self.github(reads, &parts, front),
            "registry.npmjs.org" => {
                let name = match &parts[..] {
                    // what npm asks about packages, without writing one
                    ["-", "npm", "v1", "security", ..] | ["-", "v1", "search"] => return Ok(()),
                    ["-", "package", scope, name, ..] if scope.starts_with('@') => format!("{scope}/{name}"),
                    ["-", "package", name, ..] => (*name).to_string(),
                    [scope, name, ..] if scope.starts_with('@') => format!("{scope}/{name}"),
                    [name, ..] => (*name).to_string(),
                    [] => String::new(),
                };
                self.has(&self.npm, &name, "package.json")
            }
            "crates.io" => {
                let name = match &parts[..] {
                    // the body begins with the length of a JSON text, and the text
                    ["api", "v1", "crates", "new"] => {
                        let size = front.first_chunk::<4>().map_or(0, |bytes| u32::from_le_bytes(*bytes)) as usize;
                        front.get(4..4usize.saturating_add(size)).and_then(|text| crate::github_api::small_json(text)).and_then(|value| value["name"].as_str().map(str::to_string)).unwrap_or_default()
                    }
                    ["api", "v1", "crates", name, ..] => (*name).to_string(),
                    _ => return Err("this address of crates.io is not known".to_string()),
                };
                self.has(&self.crates, &name, "Cargo.toml")
            }
            _ => {
                let name = name_in_form(kind, front)?;
                self.has(&self.python, &python_name(&name), "pyproject.toml")
            }
        }
    }

    fn has(&self, names: &BTreeSet<String>, name: &str, file: &str) -> Result<(), String> {
        if names.contains(name) {
            return Ok(());
        }
        let shown = crate::textfmt::cut(&name.replace(char::is_control, "?"), 80);
        Err(if name.is_empty() { "the name of the package is not in the request".to_string() } else { format!("{shown} is not a package of this repository (no {file} names it)") })
    }

    /// Reading is open but for the gists; writing is for the repository itself.
    fn github(&self, reads: bool, parts: &[&str], front: &[u8]) -> Result<(), String> {
        match parts {
            ["graphql"] => {
                // a change names what it changes by a number that says nothing about its repository
                let query = crate::github_api::small_json(front).and_then(|value| value["query"].as_str().map(str::to_string)).ok_or("the question to GraphQL cannot be read")?;
                let changes = query.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|word| word == "mutation" || word == "subscription");
                if changes { Err("a change by GraphQL does not say which repository it is for".to_string()) } else { Ok(()) }
            }
            ["gists", ..] | ["user", "repos"] => Err("it is not about the repository of the job".to_string()),
            _ if reads => Ok(()),
            ["repos", owner, name, ..] if self.github.as_deref() == Some(format!("{owner}/{name}").to_ascii_lowercase().as_str()) => Ok(()),
            _ => Err("it writes to something else than the repository of the job".to_string()),
        }
    }
}

#[cfg(test)]
#[path = "door_own_test.rs"]
mod tests;

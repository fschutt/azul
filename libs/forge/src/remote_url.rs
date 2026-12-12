//! What a git remote or a pasted repository address names: a host and a path. One parser for the
//! `origin` of a clone, the `host` and `path` of git's credential protocol, and an address the
//! user pastes into the app. It never keeps a password or a user name: the result has a host and
//! path segments only, so nothing here can leak a secret into a log.
//!
//! Forms read: `https://host/owner/repo(.git)`, `git@host:owner/repo.git` (scp style),
//! `ssh://git@host[:port]/owner/repo.git`, `git://host/owner/repo`. Paths of GitLab nest
//! (`group/sub/repo`); the web routes of GitLab (`/-/issues`) and GitHub (`/tree/main`) are cut
//! off by [`parse_web`]. A local path or a `file://` URL is not a forge.

use crate::limits::{MAX_HOST_LEN, MAX_PATH_SEGMENTS, MAX_URL_LEN};
use crate::model::ForgeKind;
use crate::transport::valid_host;

/// How the remote reaches the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Https,
    Http,
    Ssh,
    Git,
    /// `user@host:path`
    Scp,
}

/// A repository: host and path segments, lower-case as GitHub and GitLab compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRef {
    /// The host, with a port only when it is not the scheme's default (an HTTPS port; an SSH port
    /// is not the API's).
    pub host: String,
    /// The path segments without a trailing `.git`: at least two (owner and name).
    pub segments: Vec<String>,
    pub scheme: Scheme,
}

impl RemoteRef {
    /// The namespace: every segment but the last (`acme`, or `group/sub` on GitLab).
    #[must_use]
    pub fn owner(&self) -> String {
        self.segments
            .get(..self.segments.len().saturating_sub(1))
            .unwrap_or_default()
            .join("/")
    }

    /// The repository's own name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.segments.last().map_or("", String::as_str)
    }

    /// `owner/name` (or `group/sub/name`).
    #[must_use]
    pub fn repo_path(&self) -> String {
        self.segments.join("/")
    }

    /// `host/owner/name`: what a pin pattern is matched against.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}/{}", self.host, self.repo_path())
    }
}

/// Why an address names no repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteError {
    Empty,
    TooLong,
    /// A local path, a `file://` URL or a scheme that is no forge.
    NotAForge,
    BadHost,
    /// The host with no path, or one segment only.
    NoRepository,
    TooDeep,
    /// Spaces, control characters, backslashes, `..`.
    BadPath,
}

impl RemoteError {
    /// A stable code the UI maps to its words.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            RemoteError::Empty => "remote-empty",
            RemoteError::TooLong => "remote-too-long",
            RemoteError::NotAForge => "remote-not-a-forge",
            RemoteError::BadHost => "remote-bad-host",
            RemoteError::NoRepository => "remote-no-repository",
            RemoteError::TooDeep => "remote-too-deep",
            RemoteError::BadPath => "remote-bad-path",
        }
    }
}

/// Reads a git remote URL.
///
/// # Errors
///
/// [`RemoteError`] for an address that names no repository on a host.
pub fn parse(url: &str) -> Result<RemoteRef, RemoteError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(RemoteError::Empty);
    }
    if url.len() > MAX_URL_LEN {
        return Err(RemoteError::TooLong);
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return Err(RemoteError::BadPath);
    }
    let (scheme, authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = match scheme.to_ascii_lowercase().as_str() {
                "https" => Scheme::Https,
                "http" => Scheme::Http,
                "ssh" | "git+ssh" | "ssh+git" => Scheme::Ssh,
                "git" => Scheme::Git,
                _ => return Err(RemoteError::NotAForge),
            };
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (scheme, authority, path)
        }
        None => {
            // `user@host:path`: the part before the first `:` has no `/` and names a host.
            let (head, path) = url.split_once(':').ok_or(RemoteError::NotAForge)?;
            if head.contains('/') || head.len() < 2 {
                return Err(RemoteError::NotAForge);
            }
            (Scheme::Scp, head, path)
        }
    };
    let host = host_of(authority, scheme)?;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut segments = segments_of(path)?;
    cut_git_suffix(&mut segments);
    finish(host, segments, scheme)
}

/// Reads an address pasted from a browser: the repository page or any page below it
/// (`/-/issues/3` on GitLab, `/tree/main/src` on GitHub). The kind of forge says where the
/// repository path ends; an unknown kind reads the whole path as a repository.
///
/// # Errors
///
/// As [`parse`].
pub fn parse_web(url: &str, forge: ForgeKind) -> Result<RemoteRef, RemoteError> {
    let mut found = parse(url)?;
    match forge {
        ForgeKind::Github | ForgeKind::Forgejo | ForgeKind::Bitbucket => {
            found.segments.truncate(2);
        }
        ForgeKind::Gitlab => {
            // The web routes of GitLab start at the segment `-`; `parse` kept it as a segment.
            if let Some(at) = found.segments.iter().position(|s| s == "-") {
                found.segments.truncate(at);
            }
        }
    }
    if found.segments.len() < 2 {
        return Err(RemoteError::NoRepository);
    }
    Ok(found)
}

/// The host (and a non-default HTTPS port) of an authority, without user info.
fn host_of(authority: &str, scheme: Scheme) -> Result<String, RemoteError> {
    // User info ends at the last `@` (a password may hold one; it is dropped, never read).
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, rest)| rest);
    if host_port.starts_with('[') {
        return Err(RemoteError::BadHost);
    }
    let (name, port) = match host_port.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host_port, None),
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() || name.len() > MAX_HOST_LEN || !valid_host(&name) {
        return Err(RemoteError::BadHost);
    }
    let keep_port = match (scheme, port) {
        (Scheme::Https, Some(p)) if p != "443" && !p.is_empty() => Some(p),
        (Scheme::Http, Some(p)) if p != "80" && !p.is_empty() => Some(p),
        _ => None,
    };
    let host = match keep_port {
        Some(port) => format!("{name}:{port}"),
        None => name,
    };
    if valid_host(&host) {
        Ok(host)
    } else {
        Err(RemoteError::BadHost)
    }
}

/// The path split into lower-case segments: empty segments (a trailing or double `/`) are dropped.
fn segments_of(path: &str) -> Result<Vec<String>, RemoteError> {
    let mut out = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." || segment == ".." || segment.contains('%') {
            return Err(RemoteError::BadPath);
        }
        out.push(segment.to_ascii_lowercase());
        if out.len() > MAX_PATH_SEGMENTS {
            return Err(RemoteError::TooDeep);
        }
    }
    Ok(out)
}

/// `repo.git` is `repo`.
fn cut_git_suffix(segments: &mut [String]) {
    if let Some(last) = segments.last_mut() {
        if let Some(stem) = last.strip_suffix(".git") {
            *last = stem.to_string();
        }
    }
}

fn finish(host: String, segments: Vec<String>, scheme: Scheme) -> Result<RemoteRef, RemoteError> {
    if segments.len() < 2 || segments.iter().any(String::is_empty) {
        return Err(RemoteError::NoRepository);
    }
    Ok(RemoteRef {
        host,
        segments,
        scheme,
    })
}

/// The `host` and `path` of git's credential protocol as a repository: the path may be missing
/// (git sends none unless `credential.useHttpPath` is set) and carries `.git`.
///
/// # Errors
///
/// [`RemoteError`] for a host that is none, or a path that names no repository.
pub fn from_credential(host: &str, path: Option<&str>) -> Result<(String, Option<RemoteRef>), RemoteError> {
    let host = host_of(host.trim(), Scheme::Https)?;
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok((host, None));
    };
    let mut segments = segments_of(path)?;
    cut_git_suffix(&mut segments);
    let found = finish(host.clone(), segments, Scheme::Https)?;
    Ok((host, Some(found)))
}

#[cfg(test)]
#[path = "remote_url_test.rs"]
mod remote_url_test;

//! The files a forge keeps beside a repository: which address in a text is one, where it is read, and
//! how a text of the copy names it.
//!
//! An issue is written by anybody, so an address in it is not trusted. Only the places a forge itself
//! puts uploads count ([`place_of`]): the host of the repository and the hosts GitHub serves uploads
//! from. Any other link stays a link and is never opened. The account's token goes to the host of
//! the account alone, and only to the paths where Forgejo needs it.
//!
//! The packs of the copy keep the texts as the forge gave them, so the copy can be compared with its
//! source. [`rewrite`] puts the copy's own names ([`COPY_SCHEME`]) into a text when the copy is read.

use crate::limits::{MAX_PATH_SEGMENTS, MAX_URL_LEN};
use crate::model::ForgeKind;
use crate::provider::RepoPath;
use crate::urlenc::encode_component;

/// A file of the copy in a text: `azlin-file:<file id>/<name>`.
pub const COPY_SCHEME: &str = "azlin-file:";
/// The most links one text is searched for.
pub const MAX_LINKS_PER_TEXT: usize = 10_000;

/// Where a file is read.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    /// The address in full, without a fragment: the name of the file in the copy's list.
    pub url: String,
    /// The host to ask (with its port).
    pub host: String,
    /// The path on it, relative, with its query.
    pub path: String,
    /// The account's token goes along: a private file of the account's own Forgejo.
    pub signed: bool,
}

/// Without the query: that of a signed address is a key.
impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Place")
            .field("url", &self.url.split('?').next().unwrap_or_default())
            .field("signed", &self.signed)
            .finish_non_exhaustive()
    }
}

/// The places GitHub serves uploads and pictures from, beside its own host.
static GITHUB_HOSTS: [&str; 3] = [
    "user-images.githubusercontent.com",
    "private-user-images.githubusercontent.com",
    "avatars.githubusercontent.com",
];
/// Where GitLab's default pictures of people are.
static AVATAR_HOSTS: [&str; 2] = ["secure.gravatar.com", "www.gravatar.com"];

/// What a file belongs to. It decides which addresses may be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileUse {
    /// A file of a release.
    Release,
    /// An upload in a text, or a file that hangs on an item.
    Attachment,
    /// The picture of a person.
    Avatar,
}

fn hex_name(text: &str, min: usize) -> bool {
    text.len() >= min && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn github_path(use_: FileUse, repo: &RepoPath, parts: &[&str]) -> bool {
    let own = |rest: &[&str]| -> bool {
        parts.first().is_some_and(|o| o.eq_ignore_ascii_case(&repo.owner))
            && parts.get(1).is_some_and(|n| n.eq_ignore_ascii_case(&repo.name))
            && parts.get(2..2 + rest.len()).is_some_and(|p| p == rest)
    };
    match use_ {
        FileUse::Release => own(&["releases", "download"]) && parts.len() >= 6,
        FileUse::Attachment => {
            // An upload is under the site itself; older ones are under a repository.
            (parts.first() == Some(&"user-attachments")
                && matches!(parts.get(1), Some(&"assets" | &"files"))
                && parts.len() >= 3)
                || (matches!(parts.get(2), Some(&"assets" | &"files")) && (4..=5).contains(&parts.len()))
        }
        FileUse::Avatar => parts.first() == Some(&"avatars") || parts.first() == Some(&"identicons"),
    }
}

fn gitlab_path(use_: FileUse, repo: &RepoPath, parts: &[&str]) -> bool {
    let project = repo.full();
    let joined = parts.join("/");
    let under = |rest: &str| {
        joined
            .get(..project.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(&project))
            && joined.get(project.len()..).is_some_and(|r| r.starts_with(rest))
    };
    match use_ {
        FileUse::Release => {
            under("/-/releases/") || under("/-/package_files/") || under("/-/jobs/") || under("/uploads/")
        }
        FileUse::Attachment => {
            under("/uploads/")
                || (parts.first() == Some(&"-")
                    && parts.get(1) == Some(&"project")
                    && parts.get(3) == Some(&"uploads"))
        }
        FileUse::Avatar => parts.first() == Some(&"uploads") && parts.get(1) == Some(&"-"),
    }
}

fn forgejo_path(use_: FileUse, repo: &RepoPath, parts: &[&str]) -> bool {
    match use_ {
        FileUse::Release => {
            // The tag may hold slashes (`release/1.0`).
            matches!(parts, [owner, name, "releases", "download", _, _, ..]
                if owner.eq_ignore_ascii_case(&repo.owner) && name.eq_ignore_ascii_case(&repo.name))
                || forgejo_path(FileUse::Attachment, repo, parts)
        }
        FileUse::Attachment => {
            // Under the site, or (as the web editor writes it) under the repository.
            match parts {
                ["attachments", id] => hex_name(id, 32),
                [_, _, "attachments", id] => hex_name(id, 32),
                _ => false,
            }
        }
        FileUse::Avatar => parts.first() == Some(&"avatars") && parts.len() == 2,
    }
}

/// Where the file at `link` is read, when it is a file `forge` keeps for `repo`. A link without a host
/// is one on `host`. `None` for every other address.
#[must_use]
pub fn place_of(forge: ForgeKind, host: &str, repo: &RepoPath, link: &str, use_: FileUse) -> Option<Place> {
    if link.len() > MAX_URL_LEN || link.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let link = link.split('#').next().unwrap_or_default();
    let (at, path) = if let Some(rest) = link.strip_prefix("https://") {
        rest.split_once('/')?
    } else if link.starts_with('/') && !link.starts_with("//") {
        (host, link.strip_prefix('/')?)
    } else {
        return None;
    };
    if !crate::transport::valid_host(at) {
        return None;
    }
    let at = at.to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    let bare = path.split('?').next().unwrap_or_default();
    let mut parts: Vec<&str> = bare.split('/').collect();
    // GitLab writes an upload relative to the project.
    let mut full_path = path.to_string();
    if forge == ForgeKind::Gitlab && link.starts_with("/uploads/") && parts.get(1) != Some(&"-") {
        full_path = format!("{}/{path}", repo.full());
        parts = full_path.split('?').next().unwrap_or_default().split('/').collect();
    }
    let climbs = parts.iter().any(|p| {
        p.is_empty() || *p == "." || *p == ".." || {
            // What the server sees after it decoded the part. Only the tag of a release has a slash.
            let seen = crate::urlenc::decode(p);
            seen.contains('\\')
                || (seen.contains('/') && use_ != FileUse::Release)
                || seen.split('/').any(|x| x.is_empty() || x == "." || x == "..")
        }
    });
    if climbs || parts.len() > MAX_PATH_SEGMENTS + 6 {
        return None;
    }
    let own_host = at == host;
    let allowed = match forge {
        ForgeKind::Github => {
            (own_host && github_path(use_, repo, &parts))
                || (use_ != FileUse::Release
                    && host == "github.com"
                    && GITHUB_HOSTS.contains(&at.as_str()))
        }
        ForgeKind::Gitlab => {
            (own_host && gitlab_path(use_, repo, &parts))
                || (use_ == FileUse::Avatar && AVATAR_HOSTS.contains(&at.as_str()))
        }
        ForgeKind::Forgejo => own_host && forgejo_path(use_, repo, &parts),
        ForgeKind::Bitbucket => false,
    };
    // What follows a `?` is a key at the signed host and a version at a picture. At an upload it is
    // nothing, and `?1`, `?2` would be the same file many times.
    if use_ == FileUse::Attachment && at != "private-user-images.githubusercontent.com" {
        full_path.truncate(full_path.find('?').unwrap_or(full_path.len()));
    }
    allowed.then(|| Place {
        url: format!("https://{at}/{full_path}"),
        signed: forge == ForgeKind::Forgejo && own_host && use_ != FileUse::Avatar,
        host: at,
        path: full_path,
    })
}

/// Whether an address is on `host` itself: a file of the forge, though none of the places known here. Only
/// the name counts: a server behind a proxy often writes `http://` or another port.
#[must_use]
pub fn is_on_host(host: &str, url: &str) -> bool {
    let name = |at: &str| at.split(':').next().unwrap_or_default().to_ascii_lowercase();
    match url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) {
        Some(rest) => rest.split(['/', '?', '#']).next().is_some_and(|at| name(at) == name(host)),
        None => url.starts_with('/') && !url.starts_with("//"),
    }
}

/// The name of the file at the end of an address.
#[must_use]
pub fn name_in(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    plain_name(&crate::urlenc::decode(path.rsplit('/').next().unwrap_or_default()))
}

/// A file name a host sent, safe to show and to save under: no folder in it, no control character,
/// at most 255 bytes, never empty.
#[must_use]
pub fn plain_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    let clean = crate::limits::cap_text(clean.trim(), 255).0;
    if clean.is_empty() || clean == "." || clean == ".." {
        String::from("file")
    } else {
        clean
    }
}

/// The places in `text` where an address starts and ends (byte offsets): everything that begins with
/// `https://`, or with a relative upload path at the start of a link.
fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut starts: Vec<usize> = text.match_indices("https://").map(|(i, _)| i).collect();
    for relative in ["/attachments/", "/uploads/"] {
        // `x/uploads/` is the middle of another address, not the start of one.
        starts.extend(text.match_indices(relative).map(|(i, _)| i).filter(|i| {
            text.get(..*i)
                .and_then(|before| before.chars().next_back())
                .is_none_or(|c| matches!(c, '(' | '"' | '\'' | '<' | '=') || c.is_whitespace())
        }));
    }
    starts.sort_unstable();
    let ends = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, ')' | '"' | '\'' | '<' | '>' | ']' | '`' | '|' | '\\')
    };
    let mut out = Vec::new();
    let mut done = 0;
    for start in starts {
        if start < done || out.len() >= MAX_LINKS_PER_TEXT {
            continue;
        }
        let tail = text.get(start..).unwrap_or_default();
        let link = tail.get(..tail.find(ends).unwrap_or(tail.len())).unwrap_or_default();
        done = start + link.len();
        let kept = link.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']).len();
        if kept > 0 {
            out.push((start, start + kept));
        }
    }
    out
}

/// The uploads a text links, in order, each once.
#[must_use]
pub fn uploads_in(forge: ForgeKind, host: &str, repo: &RepoPath, text: &str) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (from, to) in spans(text) {
        let link = text.get(from..to).unwrap_or_default();
        if let Some(place) = place_of(forge, host, repo, link, FileUse::Attachment) {
            if seen.insert(place.url.clone()) {
                out.push(place);
            }
        }
    }
    out
}

/// `text` with every upload that `find` knows replaced by its name in the copy. `find` gets the full
/// address and gives the file's id and name. Everything else stays byte for byte.
#[must_use]
pub fn rewrite(
    forge: ForgeKind,
    host: &str,
    repo: &RepoPath,
    text: &str,
    find: &dyn Fn(&str) -> Option<(String, String)>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (from, to) in spans(text) {
        let link = text.get(from..to).unwrap_or_default();
        let Some((id, name)) =
            place_of(forge, host, repo, link, FileUse::Attachment).and_then(|p| find(&p.url))
        else {
            continue;
        };
        out.push_str(text.get(copied..from).unwrap_or_default());
        out.push_str(&copy_link(&id, &name));
        copied = to;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    out
}

/// The address of a file of the copy.
#[must_use]
pub fn copy_link(id: &str, name: &str) -> String {
    format!("{COPY_SCHEME}{id}/{}", encode_component(name))
}

/// The file id in an address made by [`copy_link`].
#[must_use]
pub fn copy_link_id(link: &str) -> Option<&str> {
    link.strip_prefix(COPY_SCHEME)?.split('/').next().filter(|id| !id.is_empty())
}

#[cfg(test)]
#[path = "filelinks_test.rs"]
mod filelinks_test;

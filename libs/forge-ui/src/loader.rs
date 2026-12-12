//! Fills a [`CodeView`] from a provider. Blocking: the app calls it from a worker thread, never
//! from a window callback. It asks for the repository first (a failure there is the whole answer),
//! then each part; a part that fails is left out and the first such failure is kept in the view
//! so the page can say it (with a "Try again"), while everything that did arrive is shown.

use azul_forge::{
    error::ForgeError,
    model::{RefKind, TreeEntry},
    provider::{pick_readme, Provider, RepoPath},
};

use crate::{
    code::{subject, CodeView, FileRow},
    strip::{quota_of, Source},
};

/// The most rows of a folder the table shows; the rest is left out (the page says how many).
pub const MAX_ROWS: usize = 500;
/// How many rows ask for the commit that last touched them: one call each, so the number is
/// bounded. Rows past it show no message and no time.
pub const MAX_LAST_COMMITS: usize = 60;
/// The README is read up to this many bytes.
pub const MAX_README_BYTES: usize = 512 * 1024;

/// What to show.
#[derive(Debug, Clone)]
pub struct CodeRequest {
    pub repo: RepoPath,
    /// A branch, tag or commit; `None` is the repository's default branch.
    pub rev: Option<String>,
    /// The folder, from the root; empty is the root.
    pub path: String,
    /// What the strip says when this succeeds. A live or public source gets the request limits
    /// the answers reported and `now_ms` as the time of the load.
    pub source: Source,
    /// The time of the load (UTC ms).
    pub now_ms: i64,
}

pub(crate) fn keep(slot: &mut Option<ForgeError>, error: ForgeError) {
    if slot.is_none() {
        *slot = Some(error);
    }
}

/// A part that may be missing: `NotFound` is a fact (no README, no releases yet), anything else
/// is kept as the page's error.
pub(crate) fn part<T>(result: Result<T, ForgeError>, error: &mut Option<ForgeError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(ForgeError::NotFound) => None,
        Err(other) => {
            keep(error, other);
            None
        }
    }
}

fn row_of(entry: &TreeEntry) -> FileRow {
    FileRow {
        kind: entry.kind,
        name: entry.path.rsplit('/').next().unwrap_or(&entry.path).to_string(),
        path: entry.path.clone(),
        last: None,
    }
}

/// The strip after the calls: the quota the host reported, the time of the load. A live or
/// public `source` gets both; any other stays as it is.
#[must_use]
pub fn source_after(source: &Source, now_ms: i64, provider: &dyn Provider) -> Source {
    match source.clone() {
        Source::Live { host, login, via_cli, .. } => Source::Live {
            host,
            login,
            via_cli,
            loaded_ms: now_ms,
            quota: quota_of(&provider.rate()),
        },
        Source::Public { host, .. } => Source::Public {
            host,
            quota: quota_of(&provider.rate()),
        },
        other => other,
    }
}

/// The page of the Code tab for `request`.
#[must_use]
pub fn load_code(provider: &mut dyn Provider, request: &CodeRequest) -> CodeView {
    let mut error: Option<ForgeError> = None;
    let repo = match provider.repo(&request.repo) {
        Ok(repo) => repo,
        Err(e) => {
            return CodeView {
                source: source_after(&request.source, request.now_ms, provider),
                repo: azul_forge::model::Repo {
                    owner: request.repo.owner.clone(),
                    name: request.repo.name.clone(),
                    ..azul_forge::model::Repo::default()
                },
                rev: request.rev.clone().unwrap_or_default(),
                branches: Vec::new(),
                tags: Vec::new(),
                path: request.path.clone(),
                rows: Vec::new(),
                latest: None,
                commit_total: None,
                readme: None,
                readme_open: false,
                languages: Vec::new(),
                release: None,
                release_total: None,
                loading: false,
                error: Some(e),
            };
        }
    };
    let rev = request
        .rev
        .clone()
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| repo.default_branch.clone());
    let refs = part(provider.refs(&request.repo), &mut error).unwrap_or_default();
    let names = |kind: RefKind| -> Vec<String> {
        refs.iter().filter(|r| r.kind == kind).map(|r| r.name.clone()).collect()
    };
    let (branches, tags) = (names(RefKind::Branch), names(RefKind::Tag));

    let entries = part(provider.tree(&request.repo, &rev, &request.path), &mut error).unwrap_or_default();
    let mut rows: Vec<FileRow> = entries.iter().take(MAX_ROWS).map(row_of).collect();
    for row in rows.iter_mut().take(MAX_LAST_COMMITS) {
        let page = part(provider.commits(&request.repo, &rev, Some(&row.path), 1), &mut error);
        row.last = page
            .and_then(|p| p.items.into_iter().next())
            .map(|c| (subject(&c.message).to_string(), c.committed_at));
    }
    let latest_path = Some(request.path.as_str()).filter(|p| !p.is_empty());
    let latest = part(provider.commits(&request.repo, &rev, latest_path, 1), &mut error)
        .and_then(|p| p.items.into_iter().next());
    let commit_total = part(provider.commit_count(&request.repo, &rev), &mut error).flatten();

    let readme = pick_readme(&entries).cloned().and_then(|entry| {
        let file = part(provider.file(&request.repo, &rev, &entry.path), &mut error)?;
        let mut bytes = file.bytes;
        bytes.truncate(MAX_README_BYTES);
        Some((
            entry.path.rsplit('/').next().unwrap_or(&entry.path).to_string(),
            String::from_utf8_lossy(&bytes).into_owned(),
        ))
    });
    let languages = part(provider.languages(&request.repo), &mut error).unwrap_or_default();
    let releases = part(provider.releases(&request.repo, 1), &mut error);
    let (release, release_total) = match releases {
        Some(page) => {
            let total = (!page.has_next).then_some(page.items.len() as u64);
            (page.items.into_iter().find(|r| !r.draft), total)
        }
        None => (None, None),
    };
    CodeView {
        source: source_after(&request.source, request.now_ms, provider),
        repo,
        rev,
        branches,
        tags,
        path: request.path.clone(),
        rows,
        latest,
        commit_total,
        readme,
        readme_open: false,
        languages,
        release,
        release_total,
        loading: false,
        error,
    }
}

#[cfg(test)]
#[path = "loader_test.rs"]
mod loader_test;

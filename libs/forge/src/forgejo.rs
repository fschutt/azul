//! Forgejo and Gitea (Codeberg and self-hosted servers) through their REST API, `/api/v1`, mapped to
//! the neutral model.
//!
//! The API looks like GitHub's and differs in the details. [`plain`] turns an entry into the shape
//! [`crate::github`] reads, so there is one mapping. The differences, read from a Forgejo 17.0.3:
//!
//! - A page is `limit`, not `per_page`. `pull_request` is `null` on an issue, not absent.
//! - A person's display name is `full_name`. A record that came from another forge names its first
//!   author in `original_author`; that login is the author here. Email addresses are in the
//!   answers and are never taken.
//! - A draft is a pull request whose title starts with `WIP:`.
//! - Review comments hang under their review. They are grouped into threads by file and line. The
//!   server says who resolved a thread.
//! - The files of a pull request and of a commit come without their diffs; the diffs are one text
//!   (`.diff`), split here.
//! - `sort` on the issues list is newer than some servers. A server that ignores it is found with
//!   two small requests, and its list is read whole and sorted here: a copy that trusts an order the
//!   server did not keep would miss items.
//! - No GraphQL.
//!
//! The writes are in [`crate::forgejo_write`], the inbox and the rest in
//! [`crate::forgejo_extras`]. What the API cannot do is refused with [`lacks`].

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::ForgeError;
use crate::extras::document;
use crate::github::{
    self, changed_file_from, comment_from, flag, id_text, nonempty, number, parse_err, ref_from,
    text, tree_entry_from, when, MAX_FILE_VIEW, MAX_LOG_VIEW, MAX_PATCH,
};
use crate::http::{json, RateState, Session};
use crate::limits::{cap_text, Notes, MAX_PAGES};
use crate::link;
use crate::model::{
    Anchor, Check, CheckState, Comment, Commit, Item, ItemKind, Job, MergeState, RefEntry,
    RefKind, Release, Repo, Review, Run, RunKind, Side, Thread, TreeEntry,
};
use crate::provider::{
    Attached, AttachedTo, ChangedFile, CommitDetail, FileContent, ItemFilter, JobLog, Page, Provider, RepoPath, SortBy,
    StateFilter, MAX_COMMIT_FILES,
};
use crate::transport::ApiRequest;
use crate::urlenc::{encode_component, encode_path};

/// Items of one page. A server's default maximum is 50.
pub const PER_PAGE: u32 = 50;
/// Pages read of a list the server cannot sort (50 items a page).
const MAX_UNSORTED_PAGES: u32 = 2000;
/// The lists whose page size is remembered.
const MAX_KNOWN_LISTS: usize = 4096;
/// The longest one-text diff that is split into files.
const MAX_DIFF: usize = 8 * 1024 * 1024;

/// The refusal for something the API of this forge does not have.
#[must_use]
pub fn lacks(what: &str) -> ForgeError {
    ForgeError::Limit(format!("Forgejo has no API for {what}; do it on the website"))
}

fn plain_user(user: &mut Value) {
    let name = nonempty(user, "full_name");
    let bot = nonempty(user, "login")
        .is_some_and(|l| l == "forgejo-actions" || l == "gitea-actions" || l.ends_with("[bot]"));
    if let Some(map) = user.as_object_mut() {
        map.insert(String::from("name"), name.map_or(Value::Null, Value::String));
        if bot {
            map.insert(String::from("type"), Value::from("Bot"));
        }
    }
}

/// An entry of Forgejo in the shape the GitHub mapping reads.
#[must_use]
pub(crate) fn plain(mut v: Value) -> Value {
    let author = nonempty(&v, "original_author");
    let locked = flag(&v, "is_locked");
    let merged_at = v.get("pull_request").and_then(|p| nonempty(p, "merged_at"));
    let Some(map) = v.as_object_mut() else {
        return v;
    };
    if map.get("pull_request").is_some_and(Value::is_null) {
        map.remove("pull_request");
    }
    if let Some(at) = merged_at {
        map.entry("merged_at").or_insert(Value::String(at));
    }
    if locked {
        map.insert(String::from("locked"), Value::Bool(true));
    }
    if let Some(login) = author {
        // A record another forge brought here: the person is the one it names, with no id.
        map.insert(String::from("user"), serde_json::json!({ "login": login }));
    } else if let Some(user) = map.get_mut("user") {
        plain_user(user);
    }
    for key in ["assignees", "requested_reviewers"] {
        if let Some(list) = map.get_mut(key).and_then(Value::as_array_mut) {
            list.iter_mut().for_each(plain_user);
        }
    }
    if let Some(user) = map.get_mut("merged_by") {
        plain_user(user);
    }
    if let Some(list) = map.get_mut("labels").and_then(Value::as_array_mut) {
        for label in list {
            let bare = text(label, "color").map(|c| c.trim_start_matches('#').to_string());
            if let (Some(l), Some(color)) = (label.as_object_mut(), bare) {
                l.insert(String::from("color"), Value::String(color));
            }
        }
    }
    v
}

/// An issue or a pull request.
///
/// # Errors
///
/// [`ForgeError::Parse`] for an entry with no number or no dates.
pub fn item_from(v: Value, kind: ItemKind, notes: &mut Notes) -> Result<Item, ForgeError> {
    let v = plain(v);
    let mut item = github::item_from(&v, kind, notes)?;
    // The size of a pull request is there; whether it may be merged now is one flag.
    if let Some(change) = &mut item.change {
        if change.draft {
            change.merge_state = MergeState::Draft;
        } else if change.mergeable == Some(false) && item.state == crate::model::ItemState::Open {
            change.merge_state = MergeState::Conflicts;
        }
    }
    Ok(item)
}

/// A review. The server's words are `APPROVED`, `REQUEST_CHANGES`, `COMMENT`, `PENDING` and
/// `REQUEST_REVIEW`; the last is a request, not a review.
#[must_use]
pub fn review_from(v: Value, notes: &mut Notes) -> Option<Review> {
    let state = match nonempty(&v, "state")?.as_str() {
        "REQUEST_REVIEW" => return None,
        _ if flag(&v, "dismissed") => "DISMISSED",
        "APPROVED" => "APPROVED",
        "REQUEST_CHANGES" => "CHANGES_REQUESTED",
        "PENDING" => "PENDING",
        _ => "COMMENTED",
    };
    let mut v = plain(v);
    v.as_object_mut()?.insert(String::from("state"), Value::from(state));
    github::review_from(&v, notes)
}

/// The review comments of a pull request as threads: the comments on one line of one file are one
/// discussion. `list` holds the comments of all reviews.
#[must_use]
pub fn threads_from(mut list: Vec<Value>, notes: &mut Notes) -> Vec<Thread> {
    list.sort_by_key(|v| number(v, "id"));
    let mut threads: Vec<Thread> = Vec::new();
    let mut place: BTreeMap<(String, u64, u64), usize> = BTreeMap::new();
    for v in list {
        let v = plain(v);
        let Some(comment) = comment_from(&v, notes) else {
            continue;
        };
        let new_line = number(&v, "position").unwrap_or(0);
        let old_line = number(&v, "original_position").unwrap_or(0);
        let resolved = v.get("resolver").is_some_and(|r| !r.is_null());
        let path = nonempty(&v, "path");
        if let Some(thread) = path
            .as_ref()
            .and_then(|p| place.get(&(p.clone(), new_line, old_line)))
            .and_then(|i| threads.get_mut(*i))
        {
            thread.comments.push(comment);
            thread.resolved = Some(thread.resolved == Some(true) || resolved);
            continue;
        }
        let (line, side) = if new_line > 0 {
            (new_line, Side::New)
        } else {
            (old_line, Side::Old)
        };
        let anchor = path.clone().filter(|_| line > 0).map(|path| {
            let end = u32::try_from(line).unwrap_or(u32::MAX);
            let more = number(&v, "extra_lines_count").unwrap_or(0);
            Anchor {
                commit: nonempty(&v, "original_commit_id")
                    .or_else(|| nonempty(&v, "commit_id"))
                    .unwrap_or_default(),
                path,
                side,
                start_line: Some(end.saturating_sub(u32::try_from(more).unwrap_or(0)).max(1)),
                end_line: Some(end),
                context: Vec::new(),
            }
        });
        if let Some(path) = path {
            place.insert((path, new_line, old_line), threads.len());
        }
        threads.push(Thread {
            id: comment.id.clone(),
            origin: anchor.clone(),
            anchor,
            resolved: Some(resolved),
            outdated: None,
            comments: vec![comment],
        });
    }
    threads
}

/// The state of a run, a job or a commit status.
#[must_use]
pub fn state_from(word: &str) -> CheckState {
    match word.to_ascii_lowercase().as_str() {
        "success" => CheckState::Success,
        "failure" | "error" => CheckState::Failure,
        "warning" => CheckState::Neutral,
        "cancelled" => CheckState::Cancelled,
        "skipped" => CheckState::Skipped,
        "running" => CheckState::InProgress,
        "blocked" => CheckState::ActionRequired,
        _ => CheckState::Queued,
    }
}

/// A time the server did not set comes as the year 1970 or 1.
fn real_time(v: &Value, key: &str) -> Option<i64> {
    when(v, key).filter(|t| *t > 0)
}

/// A run of Forgejo Actions.
#[must_use]
pub fn run_from(v: &Value) -> Option<Run> {
    let created_at = real_time(v, "created")?;
    let actor = v.get("trigger_user").cloned().map(|mut u| {
        plain_user(&mut u);
        u
    });
    let title = nonempty(v, "title").map(|t| cap_text(&t, crate::limits::MAX_TITLE_LEN).0);
    Some(Run {
        id: id_text(v, "id")?,
        kind: RunKind::Workflow,
        name: nonempty(v, "workflow_id").unwrap_or_default(),
        number: number(v, "index_in_repo"),
        state: state_from(&text(v, "status").unwrap_or_default()),
        branch: nonempty(v, "prettyref"),
        sha: nonempty(v, "commit_sha"),
        event: text(v, "event").unwrap_or_default(),
        actor: actor.as_ref().and_then(github::user_from),
        created_at,
        started_at: real_time(v, "started"),
        updated_at: real_time(v, "updated").unwrap_or(created_at),
        url: nonempty(v, "html_url"),
        stages: Vec::new(),
        extra: title
            .map(|t| (String::from("display_title"), Value::String(t)))
            .into_iter()
            .collect(),
    })
}

fn job_from(v: &Value) -> Option<Job> {
    Some(Job {
        id: id_text(v, "id")?,
        name: nonempty(v, "name")?,
        state: state_from(&text(v, "status").unwrap_or_default()),
        url: nonempty(v, "html_url"),
        steps: v
            .get("steps")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        Some(crate::model::Step {
                            name: nonempty(s, "name")?,
                            state: state_from(&text(s, "status").unwrap_or_default()),
                            number: number(s, "number")
                                .and_then(|n| u32::try_from(n).ok())
                                .unwrap_or_else(|| u32::try_from(i + 1).unwrap_or(u32::MAX)),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        ..Job::default()
    })
}

fn check_from(v: &Value) -> Option<Check> {
    let state = text(v, "status").or_else(|| text(v, "state")).unwrap_or_default();
    Some(Check {
        name: nonempty(v, "context")?,
        state: state_from(&state),
        url: nonempty(v, "target_url"),
        started_at: real_time(v, "created_at"),
        completed_at: real_time(v, "updated_at").filter(|_| state != "pending"),
        summary: nonempty(v, "description").map(|s| cap_text(&s, 2000).0),
    })
}

/// The path a `+++` or `---` line names, without the `b/` or `a/` before it. `None`: `/dev/null`.
fn header_path(line: &str, prefix: &str) -> Option<String> {
    let name = line.trim_end_matches(['\r', '\t']);
    let name = match name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) {
        Some(quoted) => unquote(quoted),
        None => name.to_string(),
    };
    name.strip_prefix(prefix).map(str::to_string)
}

/// git's quoting of a path: `\303\274` for the bytes of a letter, `\"`, `\\`, `\t`, `\n`.
fn unquote(quoted: &str) -> String {
    let mut out: Vec<u8> = Vec::new();
    let mut rest = quoted.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        rest = tail;
        if *first != b'\\' {
            out.push(*first);
            continue;
        }
        if let Some(octal) = rest.get(..3).filter(|o| o.iter().all(|b| (b'0'..=b'7').contains(b))) {
            let value = octal.iter().fold(0u32, |n, b| n * 8 + u32::from(b - b'0'));
            out.push(u8::try_from(value).unwrap_or(b'?'));
            rest = rest.get(3..).unwrap_or_default();
        } else if let Some((c, tail)) = rest.split_first() {
            out.push(match c {
                b't' => b'\t',
                b'n' => b'\n',
                b'r' => b'\r',
                other => *other,
            });
            rest = tail;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The hunks of a many-file diff by the path of the file (the new one; the old one of a file that
/// was deleted). Only `---` and `+++` lines before a file's first hunk are headers: inside a hunk
/// they are removed and added lines.
#[must_use]
pub fn split_diff(diff: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let (mut old, mut new): (Option<String>, Option<String>) = (None, None);
    let mut hunks = String::new();
    let mut left = (0u64, 0u64);
    let mut finish = |old: &mut Option<String>, new: &mut Option<String>, hunks: &mut String| {
        let path = new.take().or(old.take());
        *old = None;
        let body = std::mem::take(hunks);
        if let Some(path) = path.filter(|_| !body.is_empty()) {
            out.insert(path, body);
        }
    };
    for line in diff.split_inclusive('\n') {
        let bare = line.trim_end_matches('\n');
        if left.0 > 0 || left.1 > 0 {
            match line.as_bytes().first() {
                Some(b'+') => left.1 = left.1.saturating_sub(1),
                Some(b'-') => left.0 = left.0.saturating_sub(1),
                Some(b'\\') => {}
                _ => left = (left.0.saturating_sub(1), left.1.saturating_sub(1)),
            }
            hunks.push_str(line);
        } else if bare.starts_with("diff --git ") {
            finish(&mut old, &mut new, &mut hunks);
        } else if let Some(name) = bare.strip_prefix("--- ") {
            old = header_path(name, "a/");
        } else if let Some(name) = bare.strip_prefix("+++ ") {
            new = header_path(name, "b/");
        } else if let Some(counts) = hunk_counts(bare) {
            left = counts;
            hunks.push_str(line);
        } else if bare.starts_with('\\') && !hunks.is_empty() {
            hunks.push_str(line);
        }
    }
    finish(&mut old, &mut new, &mut hunks);
    out
}

/// How many old and new lines the hunk `@@ -a,b +c,d @@` holds.
fn hunk_counts(line: &str) -> Option<(u64, u64)> {
    let inner = line.strip_prefix("@@ ")?;
    let mut parts = inner.split(' ');
    let count = |part: &str, sign: char| -> Option<u64> {
        let part = part.strip_prefix(sign)?;
        match part.split_once(',') {
            Some((_, n)) => n.parse().ok(),
            None => Some(1),
        }
    };
    Some((count(parts.next()?, '-')?, count(parts.next()?, '+')?))
}

/// The number of the issue or pull request a comment of the repository's list belongs to.
fn number_of_comment(v: &Value) -> Option<u64> {
    ["issue_url", "pull_request_url"]
        .iter()
        .filter_map(|k| nonempty(v, k))
        .find_map(|u| crate::extras::number_in_url(&u))
}

/// A Forgejo or Gitea server through one [`Session`].
pub struct ForgejoProvider {
    session: Session,
    host: String,
    notes: Notes,
    /// Whether the server sorts the list of a kind by update; asked once.
    /// The key is the repository and whether it is the list of pull requests.
    sorts: BTreeMap<(String, bool), bool>,
    /// The whole list of a repository and kind, sorted here because the server cannot.
    sorted: Option<(RepoPath, ItemKind, StateFilter, Vec<Item>)>,
    /// How many entries the first page of a list had, by its address without the page.
    full_page: BTreeMap<String, usize>,
    /// The id of each release file of the pages that were read, by address: the server gives a new one
    /// when a file is replaced.
    assets: BTreeMap<String, String>,
}

impl ForgejoProvider {
    /// A provider for `host` over `session`.
    #[must_use]
    pub fn new(session: Session, host: &str) -> Self {
        ForgejoProvider {
            session,
            host: host.to_ascii_lowercase(),
            notes: Notes::default(),
            sorts: BTreeMap::new(),
            sorted: None,
            full_page: BTreeMap::new(),
            assets: BTreeMap::new(),
        }
    }

    pub(crate) fn parts_mut(&mut self) -> (&mut Session, &mut Notes) {
        (&mut self.session, &mut self.notes)
    }

    pub(crate) fn base(repo: &RepoPath) -> String {
        format!("repos/{}/{}", encode_path(&repo.owner), encode_component(&repo.name))
    }

    /// One page of a list, and whether another follows. The server names the next page in `Link` on some
    /// lists; on others (the comments of a repository, reviews, notifications) it only gives the total
    /// in `X-Total-Count`. How many entries a full page has is what the first page showed: a server may
    /// give fewer than it was asked for.
    pub(crate) fn page_of(&mut self, path: &str) -> Result<(Vec<Value>, bool), ForgeError> {
        let reply = self.session.get(&ApiRequest::get(path).listing())?;
        let Value::Array(items) = json::<Value>(&reply)? else {
            return Err(ForgeError::Parse(String::from("a list is no array")));
        };
        let total = reply
            .header("x-total-count")
            .and_then(|n| n.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let page = github::page_number(path).and_then(|p| usize::try_from(p).ok()).unwrap_or(1).max(1);
        let list = path.split("&page=").next().unwrap_or_default().to_string();
        if page == 1 {
            if self.full_page.len() >= MAX_KNOWN_LISTS {
                self.full_page.clear();
            }
            self.full_page.insert(list.clone(), items.len());
        }
        if reply.header("link").is_some_and(|h| link::parse(h).next.is_some()) {
            return Ok((items, true));
        }
        let full = self.full_page.get(&list).copied().unwrap_or(0).max(items.len());
        let more = !items.is_empty() && page.saturating_mul(full) < total;
        Ok((items, more))
    }

    /// Every entry of a list; `path` has a `limit` and no `page`.
    fn all(&mut self, path: &str) -> Result<Vec<Value>, ForgeError> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let (items, more) = self.page_of(&format!("{path}&page={page}"))?;
            out.extend(items);
            if !more {
                return Ok(out);
            }
        }
        self.notes.add("pages", MAX_PAGES as u64, MAX_PAGES as u64 + 1);
        Ok(out)
    }

    fn text_at(&mut self, path: &str, max: usize, what: &'static str) -> Result<(Vec<u8>, u64), ForgeError> {
        let reply = self.session.get(&ApiRequest::get(path).listing())?;
        let size = reply.body.len() as u64;
        let mut bytes = reply.body;
        if bytes.len() > max {
            self.notes.add(what, max as u64, size);
            bytes.truncate(max);
        }
        Ok((bytes, size))
    }

    /// The address of an attached file on the host of the account. The server writes the address with the
    /// name from its settings, which is often another one (`http://`, `localhost`, an old name). Only a
    /// file that is marked as external is really somewhere else.
    fn own_address(&self, asset: &Value) -> Option<String> {
        let url = nonempty(asset, "browser_download_url")?;
        if text(asset, "type").as_deref() == Some("external") {
            return Some(url);
        }
        let path = match url.split_once("://") {
            Some((_, rest)) => rest.split_once('/').map(|(_, p)| p.to_string())?,
            None => url.trim_start_matches('/').to_string(),
        };
        Some(format!("https://{}/{path}", self.host))
    }

    /// The diffs of the files behind `path` (a `.diff`), by file. A diff that cannot be read
    /// leaves the files without one.
    fn diffs(&mut self, path: &str) -> BTreeMap<String, String> {
        match self.text_at(path, MAX_DIFF, "diff bytes") {
            Ok((bytes, _)) => split_diff(&String::from_utf8_lossy(&bytes)),
            Err(_) => BTreeMap::new(),
        }
    }

    fn with_patches(&mut self, mut files: Vec<ChangedFile>, diff_path: &str) -> Vec<ChangedFile> {
        if files.is_empty() {
            return files;
        }
        let mut diffs = self.diffs(diff_path);
        for file in &mut files {
            file.patch = diffs.remove(&file.path).map(|p| {
                let (kept, cut) = cap_text(&p, MAX_PATCH);
                if cut {
                    self.notes.add("a diff", MAX_PATCH as u64, p.len() as u64);
                }
                kept
            });
        }
        files
    }

    fn list_path(repo: &RepoPath, kind: ItemKind, filter: &ItemFilter, sort: &str, limit: u32, page: u32) -> String {
        let state = match filter.state {
            StateFilter::Open => "open",
            StateFilter::Closed => "closed",
            StateFilter::All => "all",
        };
        let base = Self::base(repo);
        let mut path = match kind {
            ItemKind::Issue => format!("{base}/issues?type=issues&state={state}&limit={limit}&page={page}"),
            ItemKind::Change => format!("{base}/pulls?state={state}&limit={limit}&page={page}"),
        };
        if !sort.is_empty() {
            path.push_str(&format!("&sort={sort}"));
        }
        if kind == ItemKind::Issue {
            if !filter.labels.is_empty() {
                let labels: Vec<String> = filter.labels.iter().map(|l| encode_component(l)).collect();
                path.push_str(&format!("&labels={}", labels.join(",")));
            }
            if let Some(who) = &filter.assignee {
                path.push_str(&format!("&assigned_by={}", encode_component(who)));
            }
            if let Some(who) = &filter.author {
                path.push_str(&format!("&created_by={}", encode_component(who)));
            }
        }
        path
    }

    fn read_items(&mut self, path: &str, kind: ItemKind, filter: &ItemFilter) -> Result<Page<Item>, ForgeError> {
        let (raw, has_next) = self.page_of(path)?;
        let mut items = Vec::new();
        for v in raw {
            let Ok(item) = item_from(v, kind, &mut self.notes) else {
                self.notes.add("unreadable items", 0, 1);
                continue;
            };
            // The pulls list has no filter by name for a label, an author or an assignee.
            if item.kind == kind && github::matches_filter(&item, filter) {
                items.push(item);
            }
        }
        Ok(Page { items, has_next })
    }

    /// Whether the server sorts this list by update: the first entry of the two orders differs
    /// and the times agree with the order. One entry, or none, needs no order.
    fn sorts_by_update(&mut self, repo: &RepoPath, kind: ItemKind) -> Result<bool, ForgeError> {
        let key = (repo.full(), kind == ItemKind::Change);
        if let Some(known) = self.sorts.get(&key) {
            return Ok(*known);
        }
        let all = ItemFilter {
            state: StateFilter::All,
            ..ItemFilter::default()
        };
        let mut first = |sort: &str| -> Result<Option<(u64, i64)>, ForgeError> {
            let page = self.read_items(&Self::list_path(repo, kind, &all, sort, 1, 1), kind, &all)?;
            Ok(page.items.first().map(|i| (i.number, i.updated_at)))
        };
        let (newest, oldest) = (first("recentupdate")?, first("leastupdate")?);
        let sorts = match (newest, oldest) {
            (Some(n), Some(o)) => n.0 != o.0 && n.1 >= o.1,
            _ => true,
        };
        self.sorts.insert(key, sorts);
        Ok(sorts)
    }

    /// One page of a list the server cannot sort: page 1 reads all of it.
    fn sorted_page(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError> {
        let have = self
            .sorted
            .as_ref()
            .is_some_and(|(r, k, s, _)| r == repo && *k == kind && *s == filter.state);
        if page <= 1 || !have {
            let all = ItemFilter {
                state: filter.state,
                ..ItemFilter::default()
            };
            let mut items: BTreeMap<u64, Item> = BTreeMap::new();
            for n in 1..=MAX_UNSORTED_PAGES {
                let got = self.read_items(&Self::list_path(repo, kind, &all, "", PER_PAGE, n), kind, &all)?;
                items.extend(got.items.into_iter().map(|i| (i.number, i)));
                if !got.has_next {
                    break;
                }
                if n == MAX_UNSORTED_PAGES {
                    return Err(ForgeError::Limit(String::from(
                        "this server cannot sort its list and the list is too long to sort here",
                    )));
                }
            }
            let mut items: Vec<Item> = items.into_values().collect();
            items.sort_by_key(|i| std::cmp::Reverse((i.updated_at, i.number)));
            self.sorted = Some((repo.clone(), kind, filter.state, items));
        }
        let all = self.sorted.as_ref().map(|(_, _, _, l)| l.as_slice()).unwrap_or_default();
        let mut wanted: Vec<&Item> = all.iter().filter(|i| github::matches_filter(i, filter)).collect();
        if filter.ascending {
            wanted.reverse();
        }
        let size = PER_PAGE as usize;
        let from = (page.max(1) as usize - 1).saturating_mul(size);
        Ok(Page {
            has_next: wanted.len() > from.saturating_add(size),
            items: wanted.into_iter().skip(from).take(size).cloned().collect(),
        })
    }
}

impl Provider for ForgejoProvider {
    fn repo(&mut self, repo: &RepoPath) -> Result<Repo, ForgeError> {
        let v = document(&mut self.session, &Self::base(repo))?;
        let mut out = github::repo_from(&v, &self.host, &mut self.notes)?;
        let n = |key: &str| u32::try_from(number(&v, key).unwrap_or(0)).unwrap_or(u32::MAX);
        out.stars = n("stars_count");
        out.forks = n("forks_count");
        out.open_issues = n("open_issues_count");
        out.language = nonempty(&v, "language");
        out.updated_at = real_time(&v, "updated_at");
        Ok(out)
    }

    fn refs(&mut self, repo: &RepoPath) -> Result<Vec<RefEntry>, ForgeError> {
        let base = Self::base(repo);
        let mut out = Vec::new();
        for (path, kind) in [("branches", RefKind::Branch), ("tags", RefKind::Tag)] {
            for mut v in self.all(&format!("{base}/{path}?limit={PER_PAGE}"))? {
                // A branch names its commit `id`, a tag `sha`.
                let id = v.pointer("/commit/id").cloned();
                if let (Some(id), Some(commit)) = (id, v.get_mut("commit").and_then(Value::as_object_mut)) {
                    commit.insert(String::from("sha"), id);
                }
                out.extend(ref_from(&v, kind));
            }
        }
        Ok(out)
    }

    fn tree(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<Vec<TreeEntry>, ForgeError> {
        let path = path.trim_matches('/');
        let slash = if path.is_empty() { "" } else { "/" };
        let path = format!(
            "{}/contents{slash}{}?ref={}",
            Self::base(repo),
            encode_path(path),
            encode_component(rev)
        );
        match document(&mut self.session, &path)? {
            Value::Array(list) => Ok(list.iter().filter_map(tree_entry_from).collect()),
            _ => Err(ForgeError::Parse(String::from("the path is a file, not a folder"))),
        }
    }

    fn file(&mut self, repo: &RepoPath, rev: &str, path: &str) -> Result<FileContent, ForgeError> {
        let request = format!(
            "{}/raw/{}?ref={}",
            Self::base(repo),
            encode_path(path.trim_matches('/')),
            encode_component(rev)
        );
        let (bytes, size) = self.text_at(&request, MAX_FILE_VIEW, "file bytes")?;
        Ok(FileContent {
            path: path.to_string(),
            truncated: (bytes.len() as u64) < size,
            bytes,
            size,
        })
    }

    fn languages(&mut self, repo: &RepoPath) -> Result<Vec<(String, u64)>, ForgeError> {
        let value = document(&mut self.session, &format!("{}/languages", Self::base(repo)))?;
        let mut out: Vec<(String, u64)> = value
            .as_object()
            .map(|o| o.iter().filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n))).collect())
            .unwrap_or_default();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(out)
    }

    fn releases(&mut self, repo: &RepoPath, page: u32) -> Result<Page<Release>, ForgeError> {
        let (mut items, has_next) = self.page_of(&format!(
            "{}/releases?limit={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        for a in items.iter_mut().filter_map(|v| v.get_mut("assets").and_then(Value::as_array_mut)).flatten() {
            if let (Some(url), Some(map)) = (self.own_address(a), a.as_object_mut()) {
                map.insert(String::from("browser_download_url"), Value::String(url));
            }
        }
        for a in items.iter().filter_map(|v| v.get("assets").and_then(Value::as_array)).flatten() {
            if let (Some(url), Some(id)) = (nonempty(a, "browser_download_url"), nonempty(a, "uuid")) {
                if self.assets.len() >= crate::files::MAX_FILES {
                    self.assets.clear();
                }
                self.assets.insert(url, format!("id:{id}"));
            }
        }
        let items = items.iter().filter_map(|v| github::release_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commits(
        &mut self,
        repo: &RepoPath,
        rev: &str,
        path: Option<&str>,
        page: u32,
    ) -> Result<Page<Commit>, ForgeError> {
        let mut request = format!(
            "{}/commits?sha={}&stat=false&verification=false&files=false&limit={PER_PAGE}&page={}",
            Self::base(repo),
            encode_component(rev),
            page.max(1)
        );
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            request.push_str(&format!("&path={}", encode_component(path)));
        }
        let (items, has_next) = self.page_of(&request)?;
        let items = items.iter().filter_map(|v| github::commit_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commit(&mut self, repo: &RepoPath, sha: &str) -> Result<CommitDetail, ForgeError> {
        let path = format!("{}/git/commits/{}", Self::base(repo), encode_component(sha));
        let value = document(&mut self.session, &format!("{path}?verification=false"))?;
        let commit = github::commit_from(&value, &mut self.notes)
            .ok_or_else(|| ForgeError::Parse(String::from("the host sent no sha for the commit")))?;
        let files: Vec<ChangedFile> = value
            .get("files")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|v| changed_file_from(v, &mut self.notes)).collect())
            .unwrap_or_default();
        let files_cut = files.len() > MAX_COMMIT_FILES;
        let mut files = self.with_patches(files, &format!("{path}.diff"));
        files.truncate(MAX_COMMIT_FILES);
        // The commit's answer has no line counts per file: the diff has.
        for file in &mut files {
            if let Some(patch) = file.patch.as_deref().filter(|_| file.additions + file.deletions == 0) {
                let rows = crate::diff::parse_patch(patch);
                let count = |kind: crate::diff::RowKind| {
                    u32::try_from(rows.rows.iter().filter(|r| r.kind == kind).count()).unwrap_or(u32::MAX)
                };
                file.additions = count(crate::diff::RowKind::Add);
                file.deletions = count(crate::diff::RowKind::Delete);
            }
        }
        Ok(CommitDetail { commit, files, files_cut })
    }

    fn change_commits(&mut self, repo: &RepoPath, number: u64, page: u32) -> Result<Page<Commit>, ForgeError> {
        let (items, has_next) = self.page_of(&format!(
            "{}/pulls/{number}/commits?verification=false&files=false&limit={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        let items = items.iter().filter_map(|v| github::commit_from(v, &mut self.notes)).collect();
        Ok(Page { items, has_next })
    }

    fn commit_count(&mut self, repo: &RepoPath, rev: &str) -> Result<Option<u64>, ForgeError> {
        let reply = self.session.get(&ApiRequest::get(&format!(
            "{}/commits?sha={}&stat=false&verification=false&files=false&limit=1&page=1",
            Self::base(repo),
            encode_component(rev)
        )))?;
        Ok(reply.header("x-total-count").and_then(|n| n.trim().parse().ok()))
    }

    fn items(
        &mut self,
        repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError> {
        let page = page.max(1);
        if filter.sort == SortBy::Updated && !self.sorts_by_update(repo, kind)? {
            return self.sorted_page(repo, kind, filter, page);
        }
        let sort = match (filter.sort, filter.ascending) {
            (SortBy::Updated, false) => "recentupdate",
            (SortBy::Updated, true) => "leastupdate",
            // The newest first is what a list with no `sort` is.
            (SortBy::Created, false) => "",
            (SortBy::Created, true) => "oldest",
            (SortBy::Comments, false) => "mostcomment",
            (SortBy::Comments, true) => "leastcomment",
        };
        self.read_items(&Self::list_path(repo, kind, filter, sort, PER_PAGE, page), kind, filter)
    }

    fn item(&mut self, repo: &RepoPath, kind: ItemKind, number: u64) -> Result<Item, ForgeError> {
        let segment = match kind {
            ItemKind::Issue => "issues",
            ItemKind::Change => "pulls",
        };
        let value = document(&mut self.session, &format!("{}/{segment}/{number}", Self::base(repo)))?;
        item_from(value, kind, &mut self.notes)
    }

    fn comments(
        &mut self,
        repo: &RepoPath,
        _kind: ItemKind,
        number: u64,
        page: u32,
    ) -> Result<Page<Comment>, ForgeError> {
        // The whole conversation is one answer, so it may be long.
        let reply = self.session.get(
            &ApiRequest::get(&format!("{}/issues/{number}/comments?page={}", Self::base(repo), page.max(1)))
                .listing(),
        )?;
        let has_next = reply.header("link").is_some_and(|h| link::parse(h).next.is_some());
        let Value::Array(list) = json::<Value>(&reply)? else {
            return Err(parse_err("comments"));
        };
        let items = list
            .into_iter()
            .filter_map(|v| comment_from(&plain(v), &mut self.notes))
            .collect();
        Ok(Page { items, has_next })
    }

    fn change_files(
        &mut self,
        repo: &RepoPath,
        number: u64,
        page: u32,
    ) -> Result<Page<ChangedFile>, ForgeError> {
        let base = Self::base(repo);
        let (items, has_next) =
            self.page_of(&format!("{base}/pulls/{number}/files?limit={PER_PAGE}&page={}", page.max(1)))?;
        let mut files = Vec::new();
        for mut v in items {
            // The server's words are `changed` and `deleted`, GitHub's `modified` and `removed`.
            if text(&v, "status").as_deref() == Some("deleted") {
                if let Some(map) = v.as_object_mut() {
                    map.insert(String::from("status"), Value::from("removed"));
                }
            }
            files.extend(changed_file_from(&v, &mut self.notes));
        }
        let items = self.with_patches(files, &format!("{base}/pulls/{number}.diff"));
        Ok(Page { items, has_next })
    }

    fn reviews(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Review>, ForgeError> {
        let list = self.all(&format!("{}/pulls/{number}/reviews?limit={PER_PAGE}", Self::base(repo)))?;
        Ok(list.into_iter().filter_map(|v| review_from(v, &mut self.notes)).collect())
    }

    fn threads(&mut self, repo: &RepoPath, number: u64) -> Result<Vec<Thread>, ForgeError> {
        let base = Self::base(repo);
        let reviews = self.all(&format!("{base}/pulls/{number}/reviews?limit={PER_PAGE}"))?;
        let mut all = Vec::new();
        for review in &reviews {
            // A review nobody sent yet is the person's own.
            if text(review, "state").as_deref() == Some("PENDING")
                || crate::github::number(review, "comments_count") == Some(0)
            {
                continue;
            }
            if let Some(id) = id_text(review, "id") {
                // All of them in one answer.
                all.extend(self.page_of(&format!("{base}/pulls/{number}/reviews/{id}/comments"))?.0);
            }
        }
        Ok(threads_from(all, &mut self.notes))
    }

    fn checks(&mut self, repo: &RepoPath, sha: &str) -> Result<Vec<Check>, ForgeError> {
        let value = document(
            &mut self.session,
            &format!("{}/commits/{}/status?limit={PER_PAGE}", Self::base(repo), encode_component(sha)),
        )?;
        Ok(value
            .get("statuses")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(check_from).collect())
            .unwrap_or_default())
    }

    fn runs(&mut self, repo: &RepoPath, branch: Option<&str>, page: u32) -> Result<Page<Run>, ForgeError> {
        let mut path = format!("{}/actions/runs?limit={PER_PAGE}&page={}", Self::base(repo), page.max(1));
        if let Some(branch) = branch.filter(|b| !b.is_empty()) {
            path.push_str(&format!("&ref={}", encode_component(&format!("refs/heads/{branch}"))));
        }
        let value: Value = json(&self.session.get(&ApiRequest::get(&path).listing())?)?;
        let list = value.get("workflow_runs").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        // The answer has a total and no `Link` on some versions.
        let seen = u64::from(page.max(1)).saturating_mul(u64::from(PER_PAGE));
        Ok(Page {
            items: list.iter().filter_map(run_from).collect(),
            has_next: !list.is_empty() && number(&value, "total_count").is_some_and(|t| t > seen),
        })
    }

    fn run_jobs(&mut self, repo: &RepoPath, run_id: &str) -> Result<Vec<Job>, ForgeError> {
        crate::write::check_numeric_id("the run id", run_id)?;
        let value = document(&mut self.session, &format!("{}/actions/runs/{run_id}/jobs", Self::base(repo)))?;
        let list = match &value {
            Value::Array(list) => list.as_slice(),
            other => other.get("jobs").and_then(Value::as_array).map_or(&[][..], Vec::as_slice),
        };
        Ok(list.iter().filter_map(job_from).collect())
    }

    fn job_log(&mut self, repo: &RepoPath, job_id: &str) -> Result<JobLog, ForgeError> {
        crate::write::check_numeric_id("the job id", job_id)?;
        let request = ApiRequest::get(&format!("{}/actions/jobs/{job_id}/logs", Self::base(repo))).download();
        let mut bytes = self.session.get(&request)?.body;
        let size = bytes.len() as u64;
        if bytes.len() > MAX_LOG_VIEW {
            self.notes.add("log bytes", MAX_LOG_VIEW as u64, size);
            bytes.truncate(MAX_LOG_VIEW);
        }
        Ok(JobLog {
            truncated: (bytes.len() as u64) < size,
            text: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    fn notes(&self) -> Notes {
        let mut all = self.notes.clone();
        all.0.extend(self.session.notes().0.iter().cloned());
        all
    }

    fn rate(&self) -> RateState {
        self.session.rate().clone()
    }

    fn writer(&mut self) -> Option<&mut dyn crate::write::Writer> {
        Some(self)
    }

    fn extras(&mut self) -> Option<&mut dyn crate::extras::Extras> {
        Some(self)
    }

    fn commented_since(&mut self, repo: &RepoPath, since_ms: i64, page: u32) -> Result<Page<(u64, i64)>, ForgeError> {
        // An edited comment does not move the `updated_at` of its issue here (seen on 17.0.3).
        let since = encode_component(&crate::time::format_iso8601_ms(since_ms.max(0)));
        let (list, has_next) = self.page_of(&format!(
            "{}/issues/comments?since={since}&limit={PER_PAGE}&page={}",
            Self::base(repo),
            page.max(1)
        ))?;
        Ok(Page {
            items: list
                .iter()
                .filter_map(|v| Some((number_of_comment(v)?, when(v, "updated_at")?)))
                .collect(),
            has_next,
        })
    }

    fn file_version(&self, url: &str) -> Option<String> {
        self.assets.get(url).cloned()
    }

    fn attached(&mut self, repo: &RepoPath, place: AttachedTo, page: u32) -> Result<Page<Attached>, ForgeError> {
        // A file hangs on an issue, a pull request or a comment, whether the text links it or not.
        let base = Self::base(repo);
        let page = page.max(1);
        let path = match place {
            // This list holds the issues and the pull requests.
            AttachedTo::Items => format!("{base}/issues?state=all&limit={PER_PAGE}&page={page}"),
            AttachedTo::Comments => format!("{base}/issues/comments?limit={PER_PAGE}&page={page}"),
        };
        let (list, has_next) = self.page_of(&path)?;
        let mut items = Vec::new();
        for v in &list {
            let on = match place {
                AttachedTo::Items => number(v, "number"),
                AttachedTo::Comments => number_of_comment(v),
            };
            let (Some(on), Some(assets)) = (on, v.get("assets").and_then(Value::as_array)) else {
                continue;
            };
            for a in assets {
                if let (Some(name), Some(url)) = (nonempty(a, "name"), self.own_address(a)) {
                    items.push(Attached {
                        number: on,
                        name,
                        size: number(a, "size"),
                        url,
                    });
                }
            }
        }
        Ok(Page { items, has_next })
    }
}

#[cfg(test)]
#[path = "forgejo_test.rs"]
mod forgejo_test;

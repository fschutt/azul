//! A stand-in Forgejo: one made-up repository, `mia/shop` on `git.example`, in the shapes a real Forgejo
//! 17.0.3 sent (`fixtures/forgejo17`, recorded from a test server with made-up data; a test compares
//! the keys and types). It serves the API and the files beside it, can be changed while a test runs,
//! and can be told to break.
//!
//! Known deviations, kept short: writes answer 404 but for the few a test asks for; filters by label
//! and person are not applied; a time zone is always `Z`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::time::format_iso8601_ms;
use crate::transport::{ApiMethod, ApiReply, ApiRequest, ApiTransport, TransportKind};

/// The host the stand-in answers for.
pub const FORGEJO_HOST: &str = "git.example";
/// The repository.
pub const FORGEJO_REPO: (&str, &str) = ("mia", "shop");
const BASE: &str = "repos/mia/shop";
const WEB: &str = "https://git.example";

/// What the server holds. A test may change it between two calls.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub now_ms: i64,
    /// Issues and pull requests as the API sends them.
    pub items: Vec<Value>,
    pub comments: BTreeMap<u64, Vec<Value>>,
    /// Reviews with their comments on code.
    pub reviews: BTreeMap<u64, Vec<(Value, Vec<Value>)>>,
    pub releases: Vec<Value>,
    /// Files by their path on the website. One that is linked and not here is a deleted one.
    pub files: BTreeMap<String, Vec<u8>>,
    pub runs: Vec<Value>,
    /// `false`: an older server that ignores `sort`.
    pub sorts: bool,
    /// The most entries of a page this server gives; 0 for the usual 50.
    pub most_a_page: usize,
    /// The issues and pull requests are switched off: their lists are not there.
    pub no_items: bool,
    /// Answers that go out before anything else: `(part of the path, the answer)`, each once.
    pub broken: Vec<(String, ApiReply)>,
    /// After this many calls every call is refused by a limit that ends at `reset`.
    pub quota: Option<Quota>,
}

/// A request limit like GitHub's, for the tests of the waiting.
#[derive(Debug, Clone, Copy)]
pub struct Quota {
    pub left: u64,
    pub each: u64,
    /// UTC milliseconds: the window opens again.
    pub reset_ms: i64,
}

/// The server.
#[derive(Debug, Default)]
pub struct ForgejoStandIn {
    world: Mutex<World>,
    asked: Mutex<Vec<String>>,
}

/// A door to the server: its API, or its website with or without the account's token.
pub struct Door {
    server: Arc<ForgejoStandIn>,
    web: bool,
    signed: bool,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An answer with a JSON body.
#[must_use]
pub fn answer(status: u16, headers: &[(&str, &str)], body: &Value) -> ApiReply {
    ApiReply {
        status,
        headers: headers
            .iter()
            .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
            .chain([(String::from("Content-Type"), String::from("application/json;charset=utf-8"))])
            .collect(),
        body: serde_json::to_vec(body).unwrap_or_default(),
    }
}

fn missing() -> ApiReply {
    answer(404, &[], &json!({"errors": [], "message": "The target couldn't be found.", "url": format!("{WEB}/api/swagger")}))
}

/// A person as Forgejo sends one (with an address that must never be taken).
#[must_use]
pub fn person(id: i64, login: &str, name: &str) -> Value {
    json!({
        "id": id, "login": login, "login_name": "", "source_id": 0, "full_name": name,
        "email": format!("{login}@private.example"), "avatar_url": format!("{WEB}/avatars/{login}hash"),
        "html_url": format!("{WEB}/{login}"), "language": "", "is_admin": false,
        "last_login": "0001-01-01T00:00:00Z", "created": "2026-01-01T00:00:00Z", "restricted": false,
        "active": false, "prohibit_login": false, "location": "", "pronouns": "", "website": "",
        "description": "", "visibility": "public", "followers_count": 0, "following_count": 0,
        "starred_repos_count": 0, "username": login,
    })
}

/// The uuid of upload `n`.
#[must_use]
pub fn uuid(n: u64) -> String {
    format!("00000000-0000-4000-8000-{n:012x}")
}

/// An attached file as an issue, a comment or a release lists it.
#[must_use]
pub fn asset(n: u64, name: &str, size: usize, url: &str) -> Value {
    json!({
        "id": n, "name": name, "size": size, "download_count": 0,
        "created_at": "2026-02-01T00:00:00Z", "uuid": uuid(n),
        "browser_download_url": url, "type": "attachment",
    })
}

fn iso(ms: i64) -> String {
    format_iso8601_ms(ms)
}

fn bytes_of(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()[0]
        })
        .collect()
}

impl World {
    /// An issue. The caller changes what it wants in the value.
    #[must_use]
    pub fn issue(number: u64, who: &Value, body: &str, at: i64, updated: i64) -> Value {
        json!({
            "id": 1000 + number, "url": format!("{WEB}/api/v1/{BASE}/issues/{number}"),
            "html_url": format!("{WEB}/mia/shop/issues/{number}"), "number": number, "user": who,
            "original_author": "", "original_author_id": 0, "title": format!("Issue {number}"),
            "body": body, "ref": "", "assets": [], "labels": [], "milestone": null, "assignee": null,
            "assignees": null, "state": "open", "is_locked": false, "comments": 0,
            "created_at": iso(at), "updated_at": iso(updated), "closed_at": null, "due_date": null,
            "pull_request": null,
            "repository": {"id": 1, "name": "shop", "owner": "mia", "full_name": "mia/shop"}, "pin_order": 0,
        })
    }

    /// A comment on an item.
    #[must_use]
    pub fn comment(id: u64, on: u64, who: &Value, body: &str, at: i64) -> Value {
        json!({
            "id": id, "html_url": format!("{WEB}/mia/shop/issues/{on}#issuecomment-{id}"),
            "pull_request_url": "", "issue_url": format!("{WEB}/mia/shop/issues/{on}"), "user": who,
            "original_author": "", "original_author_id": 0, "body": body, "assets": [],
            "created_at": iso(at), "updated_at": iso(at),
        })
    }

    /// A repository with `issues` issues, `pulls` pull requests and `releases` releases, the same for
    /// the same numbers. In it: comments, labels, a milestone, uploads linked relative, in full and
    /// not at all, links to a deleted upload and to other places, a person who was renamed, one whose
    /// account is gone, an author another forge brought, several items in one second, reviews with
    /// threads, release files with two of the same content and an empty one.
    #[must_use]
    pub fn big(now_ms: i64, issues: u64, pulls: u64, releases: u64) -> World {
        let mia = person(1, "mia", "Mia K.");
        // Renamed: the old login is still in the older texts, the id is the same everywhere.
        let ben = person(2, "ben-new", "Ben");
        let ghost = person(-1, "Ghost", "");
        let people = [&mia, &ben, &ghost];
        let mut w = World {
            now_ms,
            sorts: true,
            ..World::default()
        };
        for login in ["mia", "ben-new"] {
            w.files.insert(format!("avatars/{login}hash"), bytes_of(login.len() as u64, 700));
        }
        let start = now_ms - 400 * 24 * 3600 * 1000;
        let mut next_comment = 1;
        for n in 1..=issues {
            // Five items share each second, as after an import.
            let at = start + i64::try_from(n / 5).unwrap_or(0) * 60_000;
            let who = people[usize::try_from(n % 7).unwrap_or(0).min(2)];
            let upload = uuid(n);
            let body = match n % 6 {
                0 => format!("See ![shot](/attachments/{upload}) and {WEB}/attachments/{upload}."),
                1 => format!("Gone: [log]({WEB}/attachments/{}) by @ben", uuid(900_000 + n)),
                2 => String::from("Elsewhere: https://evil.example/attachments/x and http://169.254.169.254/latest"),
                3 => String::new(),
                4 => format!("```\n/attachments/{}\n``` äöü 🚀", uuid(1)),
                _ => format!("Text {n} with [a page]({WEB}/mia/shop/issues/1)"),
            };
            let mut v = World::issue(n, who, &body, at, at + 30_000);
            if n % 6 == 0 {
                let bytes = bytes_of(n, 900 + usize::try_from(n).unwrap_or(0));
                v["assets"] = json!([asset(n, &format!("shot {n}.png"), bytes.len(), &format!("{WEB}/attachments/{upload}"))]);
                w.files.insert(format!("attachments/{upload}"), bytes);
            }
            if n % 4 == 0 {
                v["labels"] = json!([{"id": 1, "name": "bug", "color": "d73a4a", "description": "", "url": ""}]);
                v["milestone"] = json!({"id": 3, "title": "1.0", "description": "", "state": "open", "due_on": "2027-02-01T00:00:00Z"});
                v["assignees"] = json!([ben]);
            }
            if n % 5 == 0 {
                v["state"] = json!("closed");
                v["closed_at"] = json!(iso(at + 30_000));
            }
            if n % 50 == 0 {
                v["original_author"] = json!("old-hand");
                v["is_locked"] = json!(true);
            }
            let said = n % 4;
            for k in 0..said {
                let mut c = World::comment(next_comment, n, people[usize::try_from(k % 2).unwrap_or(0)], &format!("Comment {k} on {n}"), at + 1000 * (1 + i64::try_from(k).unwrap_or(0)));
                if n % 25 == 1 {
                    // A file that hangs on a comment and is in no text.
                    let id = 500_000 + n;
                    let bytes = bytes_of(id, 300);
                    c["assets"] = json!([asset(id, "log.txt", bytes.len(), &format!("{WEB}/attachments/{}", uuid(id)))]);
                    w.files.insert(format!("attachments/{}", uuid(id)), bytes);
                }
                w.comments.entry(n).or_default().push(c);
                next_comment += 1;
            }
            v["comments"] = json!(said);
            w.items.push(v);
        }
        for i in 1..=pulls {
            let n = issues + i;
            let at = start + i64::try_from(n).unwrap_or(0) * 61_000;
            let mut v = World::issue(n, &mia, &format!("Adds file {i}"), at, at + 50_000);
            let head = format!("{i:040x}");
            // What the real server sends with an issue and not with a pull request.
            if let Some(map) = v.as_object_mut() {
                for key in ["assets", "original_author", "original_author_id", "pull_request", "ref", "repository"] {
                    map.remove(key);
                }
            }
            v["title"] = json!(if i % 5 == 0 { format!("WIP: Change {i}") } else { format!("Change {i}") });
            v["draft"] = json!(i % 5 == 0);
            v["html_url"] = json!(format!("{WEB}/mia/shop/pulls/{n}"));
            v["merged"] = json!(i % 3 == 0);
            v["mergeable"] = json!(true);
            v["merged_at"] = if i % 3 == 0 { json!(iso(at + 50_000)) } else { Value::Null };
            v["state"] = json!(if i % 3 == 0 { "closed" } else { "open" });
            v["requested_reviewers"] = json!([ben]);
            v["additions"] = json!(20);
            v["deletions"] = json!(0);
            v["changed_files"] = json!(1);
            v["base"] = json!({"label": "main", "ref": "main", "sha": "b".repeat(40), "repo_id": 1, "repo": {"full_name": "mia/shop"}});
            v["head"] = json!({"label": format!("feature/{i}"), "ref": format!("feature/{i}"), "sha": head, "repo_id": 1, "repo": {"full_name": "mia/shop"}});
            if i % 2 == 0 {
                let review = |id: u64, state: &str, dismissed: bool, comments: usize| {
                    json!({
                        "id": id, "user": ben, "team": null, "state": state, "body": format!("review {id}"),
                        "commit_id": head, "stale": false, "official": true, "dismissed": dismissed,
                        "comments_count": comments, "submitted_at": iso(at + 20_000), "updated_at": iso(at + 20_000),
                        "html_url": "", "pull_request_url": format!("{WEB}/mia/shop/pulls/{n}"),
                    })
                };
                let on_code = |id: u64, line: u64, who: &Value, body: &str, resolved: bool| {
                    json!({
                        "id": id, "body": body, "user": who, "resolver": if resolved { mia.clone() } else { Value::Null },
                        "pull_request_review_id": n, "created_at": iso(at + 20_000 + i64::try_from(id % 10).unwrap_or(0) * 1000),
                        "updated_at": iso(at + 20_000), "path": format!("src/file{i}.txt"), "commit_id": head,
                        "original_commit_id": "", "diff_hunk": "@@ -0,0 +1,20 @@\n+line 0", "position": line,
                        "original_position": 0, "extra_lines_count": 0, "html_url": "",
                        "pull_request_url": format!("{WEB}/mia/shop/pulls/{n}"),
                    })
                };
                let base = 700_000 + i * 100;
                w.reviews.insert(
                    n,
                    vec![
                        (review(base, if i % 4 == 0 { "APPROVED" } else { "REQUEST_CHANGES" }, false, 2), vec![
                            on_code(base + 1, 3, &ben, "why line 3?", true),
                            on_code(base + 2, 7, &ben, "and 7?", false),
                        ]),
                        (review(base + 10, "COMMENT", false, 1), vec![on_code(base + 11, 3, &mia, "because", true)]),
                        (review(base + 20, "REQUEST_REVIEW", false, 0), Vec::new()),
                        (review(base + 30, "APPROVED", true, 0), Vec::new()),
                    ],
                );
                w.comments.insert(n, vec![World::comment(next_comment, n, &ben, "talk", at + 25_000)]);
                next_comment += 1;
                v["comments"] = json!(1);
            }
            w.items.push(v);
        }
        for r in 1..=releases {
            let tag = format!("v0.{r}");
            let mut assets = Vec::new();
            for k in 0..=(r % 3) {
                // `sums.txt` has the same bytes in every release, `empty` has none.
                let (name, bytes) = match k {
                    0 => (format!("shop-{r}.tar.gz"), bytes_of(9000 + r, 2000 + usize::try_from(r).unwrap_or(0) * 10)),
                    1 => (String::from("sums.txt"), b"the same everywhere\n".to_vec()),
                    _ => (String::from("empty"), Vec::new()),
                };
                let path = format!("mia/shop/releases/download/{tag}/{name}");
                assets.push(asset(800_000 + r * 10 + k, &name, bytes.len(), &format!("{WEB}/{path}")));
                w.files.insert(path, bytes);
            }
            let at = iso(start + i64::try_from(r).unwrap_or(0) * 3_600_000);
            w.releases.push(json!({
                "id": r, "tag_name": tag, "target_commitish": "main", "name": format!("Release {r}"),
                "body": format!("Notes {r}"), "url": format!("{WEB}/api/v1/{BASE}/releases/{r}"),
                "html_url": format!("{WEB}/mia/shop/releases/tag/{tag}"), "tarball_url": "", "zipball_url": "",
                "hide_archive_links": false, "upload_url": "", "draft": false, "prerelease": r == releases,
                "created_at": at, "published_at": at, "author": mia, "assets": assets,
                "archive_download_count": {"zip": 0, "tar_gz": 0},
            }));
        }
        w
    }

    fn page(&self, mut list: Vec<Value>, path: &str, query: &BTreeMap<String, String>) -> ApiReply {
        let most = if self.most_a_page == 0 { 50 } else { self.most_a_page };
        let size: usize = query.get("limit").and_then(|n| n.parse().ok()).unwrap_or(30).clamp(1, most);
        let page: usize = query.get("page").and_then(|n| n.parse().ok()).unwrap_or(1).max(1);
        let total = list.len();
        let rest = list.split_off(((page - 1) * size).min(total));
        let items: Vec<Value> = rest.into_iter().take(size).collect();
        let mut out = answer(200, &[("X-Total-Count", &total.to_string())], &Value::Array(items));
        // The real server names the next page on some lists only; on these it gives the total.
        let silent = path.ends_with("/issues/comments") || path.ends_with("/reviews") || path == "notifications";
        if page * size < total && !silent {
            let mut keep: Vec<String> = query
                .iter()
                .filter(|(k, _)| k.as_str() != "page")
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            keep.push(format!("page={}", page + 1));
            let next = format!("{WEB}/api/v1/{path}?{}", keep.join("&"));
            out.headers.push((String::from("Link"), format!("<{next}>; rel=\"next\"")));
        }
        out
    }

    fn listed(&self, pulls: Option<bool>, query: &BTreeMap<String, String>) -> Vec<Value> {
        let is_pull = |v: &Value| v.get("head").is_some();
        let state = query.get("state").map_or("open", String::as_str);
        let mut list: Vec<&Value> = self
            .items
            .iter()
            .filter(|v| pulls.is_none_or(|p| is_pull(v) == p))
            .filter(|v| state == "all" || v["state"] == state)
            .collect();
        let updated = |v: &Value| v["updated_at"].as_str().unwrap_or_default().to_string();
        let number = |v: &Value| v["number"].as_u64().unwrap_or(0);
        match query.get("sort").map(String::as_str).filter(|_| self.sorts) {
            Some("recentupdate") => {
                list.sort_by(|a, b| (updated(b), number(b)).cmp(&(updated(a), number(a))));
            }
            Some("leastupdate") => list.sort_by_key(|v| (updated(v), number(v))),
            Some("oldest") => list.sort_by_key(|v| number(v)),
            _ => list.sort_by_key(|v| std::cmp::Reverse(number(v))),
        }
        list.into_iter()
            .map(|v| {
                let mut v = v.clone();
                if pulls != Some(true) && is_pull(&v) {
                    // The issues list shows a pull request as an issue with this field.
                    let merged = v["merged"].clone();
                    if let Some(map) = v.as_object_mut() {
                        map.remove("head");
                        map.remove("base");
                        map.insert(String::from("pull_request"), json!({"merged": merged, "merged_at": null}));
                    }
                }
                v
            })
            .collect()
    }

    fn api(&self, path: &str, query: &BTreeMap<String, String>) -> ApiReply {
        let ok = |v: &Value| answer(200, &[], v);
        if path == "user" {
            return ok(&person(1, "mia", "Mia K."));
        }
        if path == "user/orgs" {
            return ok(&json!([{"id": 9, "username": "guild", "full_name": "The Guild"}]));
        }
        let Some(rest) = path.strip_prefix(BASE) else {
            return missing();
        };
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        let num = |text: &str| text.parse::<u64>().unwrap_or(0);
        let find = |n: &str, pull: bool| {
            self.items
                .iter()
                .find(|v| v["number"] == num(n) && v.get("head").is_some() == pull)
        };
        if self.no_items && matches!(parts.first(), Some(&"issues" | &"pulls")) {
            return missing();
        }
        match parts.as_slice() {
            [] => ok(&json!({
                "id": 1, "name": "shop", "full_name": "mia/shop", "description": "A shop", "private": true,
                "fork": false, "archived": false, "html_url": format!("{WEB}/mia/shop"),
                "clone_url": format!("{WEB}/mia/shop.git"), "ssh_url": "ssh://git@git.example/mia/shop.git",
                "default_branch": "main", "stars_count": 3, "forks_count": 1, "open_issues_count": 7,
                "language": "Rust", "updated_at": iso(self.now_ms), "owner": person(1, "mia", "Mia K."),
                "permissions": {"admin": true, "push": true, "pull": true},
            })),
            ["issues"] => {
                let pulls = match query.get("type").map(String::as_str) {
                    Some("issues") => Some(false),
                    Some("pulls") => Some(true),
                    _ => None,
                };
                self.page(self.listed(pulls, query), path, query)
            }
            ["pulls"] => self.page(self.listed(Some(true), query), path, query),
            ["issues", "comments"] => {
                let since = query.get("since").cloned().unwrap_or_default();
                let list = self.comments.values().flatten();
                let list = list.filter(|c| c["updated_at"].as_str().unwrap_or_default() >= since.as_str());
                self.page(list.cloned().collect(), path, query)
            }
            ["issues", n] => find(n, false).map_or_else(missing, ok),
            ["pulls", n] => find(n, true).map_or_else(missing, ok),
            ["issues", n, "comments"] => ok(&json!(self.comments.get(&num(n)).cloned().unwrap_or_default())),
            ["pulls", n, "reviews"] => {
                let list = self.reviews.get(&num(n)).cloned().unwrap_or_default();
                self.page(list.into_iter().map(|(r, _)| r).collect(), path, query)
            }
            ["pulls", n, "reviews", id, "comments"] => self
                .reviews
                .get(&num(n))
                .and_then(|l| l.iter().find(|(r, _)| r["id"] == num(id)))
                .map_or_else(missing, |(_, c)| ok(&json!(c))),
            ["releases"] => self.page(self.releases.iter().rev().cloned().collect(), path, query),
            ["actions", "runs"] => ok(&json!({"workflow_runs": self.runs, "total_count": self.runs.len()})),
            _ => missing(),
        }
    }

    /// A file of the website, whole or a part.
    fn web(&self, request: &ApiRequest, signed: bool) -> ApiReply {
        let path = request.path.split('?').next().unwrap_or_default();
        // The files of a private repository are not there for a stranger.
        let file = self.files.get(path).filter(|_| signed || path.starts_with("avatars/"));
        let Some(bytes) = file else {
            return missing();
        };
        let get = |name: &str| {
            request
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        let tag = format!("\"{}-{:x}\"", bytes.len(), bytes.iter().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(*b))));
        let mut out = ApiReply {
            status: 200,
            headers: vec![
                (String::from("ETag"), tag.clone()),
                (String::from("Content-Type"), String::from("application/octet-stream")),
            ],
            body: bytes.clone(),
        };
        let range = get("range")
            .and_then(|r| {
                let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
                Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
            });
        if let Some((from, to)) = range {
            if from >= bytes.len() {
                out.status = 416;
                out.body = Vec::new();
                return out;
            }
            let end = (to + 1).min(bytes.len());
            out.status = 206;
            out.body = bytes[from..end].to_vec();
            out.headers.push((
                String::from("Content-Range"),
                format!("bytes {from}-{}/{}", end - 1, bytes.len()),
            ));
        }
        out
    }
}

impl ForgejoStandIn {
    #[must_use]
    pub fn new(world: World) -> Arc<Self> {
        Arc::new(ForgejoStandIn {
            world: Mutex::new(world),
            asked: Mutex::new(Vec::new()),
        })
    }

    /// The door to the API.
    #[must_use]
    pub fn api(self: &Arc<Self>) -> Door {
        Door {
            server: Arc::clone(self),
            web: false,
            signed: true,
        }
    }

    /// The door to the website.
    #[must_use]
    pub fn web(self: &Arc<Self>, signed: bool) -> Door {
        Door {
            server: Arc::clone(self),
            web: true,
            signed,
        }
    }

    /// Changes what the server holds.
    pub fn change(&self, f: impl FnOnce(&mut World)) {
        f(&mut held(&self.world));
    }

    /// The paths asked so far. A website path starts with `/`.
    #[must_use]
    pub fn asked(&self) -> Vec<String> {
        held(&self.asked).clone()
    }
}

impl ApiTransport for Door {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        request.validate()?;
        let mark = if self.web { "/" } else { "" };
        held(&self.server.asked).push(format!("{mark}{}", request.path));
        let mut world = held(&self.server.world);
        if let Some(i) = world.broken.iter().position(|(part, _)| request.path.contains(part.as_str())) {
            return Ok(world.broken.remove(i).1);
        }
        if let Some(q) = &mut world.quota {
            if q.left == 0 {
                return Ok(answer(
                    403,
                    &[("X-RateLimit-Limit", &q.each.to_string()), ("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", &(q.reset_ms / 1000).to_string())],
                    &json!({"message": "API rate limit exceeded"}),
                ));
            }
            q.left -= 1;
        }
        if request.method != ApiMethod::Get {
            return Ok(missing());
        }
        if self.web {
            return Ok(world.web(request, self.signed));
        }
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let query: BTreeMap<String, String> = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), crate::urlenc::decode(v)))
            .collect();
        Ok(world.api(path, &query))
    }
}

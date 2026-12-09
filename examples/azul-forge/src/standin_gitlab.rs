//! A stand-in GitLab: the same synthetic repository as [`StandIn`], `acme/payments-api`, served in
//! the shapes of the GitLab REST API (v4). It reads the data of the GitHub stand-in, so a test can
//! ask both hosts the same question and compare the answers.
//!
//! The shapes were read from GitLab's REST documentation (the same facts as [`crate::gitlab`]).
//! Known deviations from the real host, kept short:
//! - Nothing is written: a POST, PUT, PATCH or DELETE is a 404.
//! - Issue and merge request numbers are those of the GitHub stand-in, so no `iid` is used by an
//!   issue and a merge request at once (a real project can have issue #12 and merge request !12).
//! - The commits list sends no total and no `rel="last"` link, as the real one does not. Other
//!   lists send `X-Total` and `rel="last"`.
//! - `updated_at` equals `created_at`. The ETag is a hash of the body from the standard library.
//! - Merge request 431 is approved by `lena-w` (the review of the GitHub data), and has two
//!   system notes that the conversation must not show. The review comments are two discussions on
//!   code; the first is open, the second is resolved.
//! - A job's trace has the ANSI colours and the `section_start:` markers of a real one.

use super::*;

/// The host name the stand-in answers for: `ApiRoot::gitlab(GITLAB_HOST)`.
pub const GITLAB_HOST: &str = "gitlab.example";
const GL_API: &str = "https://gitlab.example/api/v4/";
const PROJECT_ID: u64 = 42;
/// The stages of the jobs of a pipeline, by place.
static STAGES: [&str; 5] = ["build", "test", "test", "lint", "scan"];

/// The stand-in GitLab. `now_ms` is the time the data is relative to.
pub struct GitlabStandIn {
    now_ms: i64,
    asked: Mutex<Asked>,
}

fn person_json(login: &str) -> Value {
    let id = PEOPLE
        .iter()
        .find(|p| p.login == login)
        .map_or(999, |p| p.id);
    json!({
        "id": id, "username": login, "name": login, "state": "active",
        "avatar_url": format!("https://avatars.example/u/{id}"),
        "web_url": format!("https://{GITLAB_HOST}/{login}"),
    })
}

fn web(rest: &str) -> String {
    format!("https://{GITLAB_HOST}/{OWNER}/{NAME}{rest}")
}

fn gl_not_found(message: &str) -> ApiReply {
    reply(
        404,
        &[("Content-Type", "application/json")],
        serde_json::to_vec(&json!({ "message": message })).unwrap_or_default(),
    )
}

/// One page of `items` by `per_page` and `page`, with the headers GitLab sends. `counted` says
/// whether the host knows the total (the commits list does not).
fn gl_paged(items: Vec<Value>, query: &Query, request_path: &str, counted: bool) -> ApiReply {
    let per_page = query.number("per_page", 20).clamp(1, 100);
    let page = query.number("page", 1).max(1);
    let total = items.len();
    let slice: Vec<Value> = items
        .into_iter()
        .skip((page - 1) * per_page)
        .take(per_page)
        .collect();
    let mut out = json_reply(&Value::Array(slice));
    out.headers.push((String::from("X-Page"), page.to_string()));
    out.headers
        .push((String::from("X-Per-Page"), per_page.to_string()));
    let more = page * per_page < total;
    out.headers.push((
        String::from("X-Next-Page"),
        if more {
            (page + 1).to_string()
        } else {
            String::new()
        },
    ));
    if counted {
        out.headers
            .push((String::from("X-Total"), total.to_string()));
        out.headers.push((
            String::from("X-Total-Pages"),
            total.div_ceil(per_page).max(1).to_string(),
        ));
    }
    if more {
        let next = next_page_path(request_path, page + 1);
        let mut link = format!("<{GL_API}{next}>; rel=\"next\"");
        if counted {
            let last = next_page_path(request_path, total.div_ceil(per_page));
            link.push_str(&format!(", <{GL_API}{last}>; rel=\"last\""));
        }
        out.headers.push((String::from("Link"), link));
    }
    out
}

fn is_project(segment: &str) -> bool {
    decode(segment) == format!("{OWNER}/{NAME}") || segment == PROJECT_ID.to_string()
}

fn status_of(conclusion: &str) -> &'static str {
    match conclusion {
        "failure" => "failed",
        "skipped" => "skipped",
        _ => "success",
    }
}

/// The `diff` entry of a file of a commit.
fn diff_json(path: &str) -> Value {
    let patch = commit_file_json(path)
        .get("patch")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    json!({
        "old_path": path, "new_path": path, "a_mode": "100644", "b_mode": "100644",
        "new_file": false, "renamed_file": false, "deleted_file": false, "diff": patch,
    })
}

impl GitlabStandIn {
    /// The `acme/payments-api` data, relative to `now_ms`.
    #[must_use]
    pub fn payments_api(now_ms: i64) -> Self {
        GitlabStandIn {
            now_ms,
            asked: Mutex::new(Asked { paths: Vec::new() }),
        }
    }

    /// The request paths asked so far, in order.
    #[must_use]
    pub fn asked(&self) -> Vec<String> {
        held(&self.asked).paths.clone()
    }

    fn iso(&self, ago_secs: i64) -> String {
        format_iso8601_ms(self.now_ms - ago_secs * 1000)
    }

    fn label_json(name: &str, detailed: bool) -> Value {
        if !detailed {
            return json!(name);
        }
        let (color, description) = LABELS
            .iter()
            .find(|(n, _, _)| *n == name)
            .map_or(("ededed", ""), |(_, c, d)| (*c, *d));
        json!({
            "id": 1, "name": name, "color": format!("#{color}"),
            "description": if description.is_empty() { Value::Null } else { json!(description) },
        })
    }

    // ---- the project

    fn project(&self) -> Value {
        json!({
            "id": PROJECT_ID, "name": "Payments API", "path": NAME,
            "path_with_namespace": format!("{OWNER}/{NAME}"),
            "namespace": {"id": 800, "name": OWNER, "path": OWNER, "kind": "group", "full_path": OWNER},
            "description": "Payment API of the platform team. Go, gRPC, Postgres.",
            "default_branch": "main", "visibility": "private", "archived": false,
            "web_url": web(""), "http_url_to_repo": format!("{}.git", web("")),
            "ssh_url_to_repo": format!("git@{GITLAB_HOST}:{OWNER}/{NAME}.git"),
            "star_count": 318, "forks_count": 41, "open_issues_count": 49,
            "topics": ["go", "k8s", "helm"],
            "license": {"key": "apache-2.0", "name": "Apache License 2.0", "nickname": "Apache 2.0"},
            "last_activity_at": self.iso(2 * HOUR),
            "permissions": {"project_access": {"access_level": 30}, "group_access": Value::Null},
        })
    }

    // ---- the repository

    fn commit_json(&self, row: &CommitRow) -> Value {
        let index = COMMITS
            .iter()
            .position(|c| c.short == row.short)
            .unwrap_or(0);
        let parents: Vec<Value> = COMMITS
            .get(index + 1)
            .map(|p| json!(full(p.short)))
            .into_iter()
            .collect();
        let when = self.iso(row.ago);
        json!({
            "id": full(row.short), "short_id": row.short,
            "title": row.message, "message": format!("{}\n", row.message),
            "author_name": row.by, "author_email": format!("{}@example.org", row.by),
            "authored_date": when, "committer_name": row.by,
            "committer_email": format!("{}@example.org", row.by), "committed_date": when,
            "created_at": when, "parent_ids": parents,
            "web_url": web(&format!("/-/commit/{}", full(row.short))),
        })
    }

    fn tree(query: &Query, request_path: &str) -> ApiReply {
        let rev = query.get("ref").unwrap_or("main");
        if !known_rev(rev) {
            return gl_not_found("404 Tree Not Found");
        }
        let path = query.get("path").unwrap_or("").trim_matches('/');
        let list = StandIn::entries(path);
        if list.is_empty() {
            return gl_not_found("404 Tree Not Found");
        }
        let entries: Vec<Value> = list
            .iter()
            .map(|e| {
                let dir = e.get("type").and_then(Value::as_str) == Some("dir");
                json!({
                    "id": e.get("sha"), "name": e.get("name"), "path": e.get("path"),
                    "type": if dir { "tree" } else { "blob" },
                    "mode": if dir { "040000" } else { "100644" },
                })
            })
            .collect();
        gl_paged(entries, query, request_path, true)
    }

    fn file(path: &str, query: &Query) -> ApiReply {
        let rev = query.get("ref").unwrap_or("");
        if !known_rev(rev) {
            return gl_not_found("404 File Not Found");
        }
        match FILES.iter().find(|(p, _)| *p == path) {
            Some((_, text)) => reply(
                200,
                &[("Content-Type", "text/plain")],
                text.as_bytes().to_vec(),
            ),
            None => gl_not_found("404 File Not Found"),
        }
    }

    fn releases(&self) -> Vec<Value> {
        TAGS.iter()
            .chain(OLD_RELEASES.iter())
            .enumerate()
            .map(|(i, t)| {
                let links = if i == 0 {
                    json!([
                        {"id": 1, "name": "payments-api_linux_amd64.tar.gz", "url": web("/-/releases/download/payments-api_linux_amd64.tar.gz"), "direct_asset_url": web("/-/releases/v1.14.2/downloads/payments-api_linux_amd64.tar.gz"), "link_type": "package"},
                        {"id": 2, "name": "checksums.txt", "url": web("/-/releases/download/checksums.txt"), "direct_asset_url": web("/-/releases/v1.14.2/downloads/checksums.txt"), "link_type": "other"},
                    ])
                } else {
                    json!([])
                };
                let at = self.iso((i as i64 + 1) * 9 * DAY);
                json!({
                    "tag_name": t, "name": t, "description": format!("Release notes for {t}."),
                    "created_at": at, "released_at": at, "upcoming_release": false,
                    "assets": {"count": 2, "sources": [], "links": links},
                    "_links": {"self": web(&format!("/-/releases/{t}"))},
                })
            })
            .collect()
    }

    fn commits(&self, query: &Query, request_path: &str) -> ApiReply {
        let rev = query.get("ref_name").unwrap_or("main");
        if !known_rev(rev) {
            return gl_not_found("404 Commit Not Found");
        }
        let path = query.get("path").unwrap_or("");
        let rows: Vec<Value> = COMMITS
            .iter()
            .filter(|c| {
                path.is_empty()
                    || c.files.iter().any(|f| {
                        *f == path || f.starts_with(&format!("{}/", path.trim_end_matches('/')))
                    })
            })
            .map(|c| self.commit_json(c))
            .collect();
        gl_paged(rows, query, request_path, false)
    }

    fn commit_row(sha: &str) -> Option<&'static CommitRow> {
        COMMITS
            .iter()
            .chain(PR_COMMITS.iter())
            .find(|c| full(c.short) == sha || c.short == sha)
    }

    fn statuses(&self, sha: &str) -> Value {
        let failing = full("a3f9c1d").starts_with(sha) && !sha.is_empty();
        let running = full("b7a2e90").starts_with(sha) && !sha.is_empty();
        let rows: Vec<Value> = CHECKS
            .iter()
            .enumerate()
            .map(|(i, (name, secs))| {
                let (status, finished) = if running && i == 3 {
                    ("running", Value::Null)
                } else if failing && i == 1 {
                    ("failed", json!(self.iso(HOUR - secs)))
                } else {
                    ("success", json!(self.iso(HOUR - secs)))
                };
                json!({
                    "id": 7000 + i, "name": name, "status": status, "ref": "main", "sha": sha,
                    "target_url": web(&format!("/-/jobs/{}", 7000 + i)),
                    "started_at": self.iso(HOUR), "finished_at": finished,
                    "description": if status == "failed" { json!("FAIL acme/payments-api/internal/ledger") } else { Value::Null },
                })
            })
            .collect();
        Value::Array(rows)
    }

    // ---- issues and merge requests

    fn row_of(iid: u64, merge_request: bool) -> Option<&'static ItemRow> {
        ITEMS
            .iter()
            .find(|r| r.number == iid && r.pull.is_some() == merge_request)
    }

    fn item_json(&self, row: &ItemRow, detailed: bool, single: bool) -> Value {
        let at = self.iso(row.ago);
        let merged = row.pull.as_ref().is_some_and(|p| p.merged);
        let state = if merged {
            "merged"
        } else if row.open {
            "opened"
        } else {
            "closed"
        };
        let kind = if row.pull.is_some() {
            "merge_requests"
        } else {
            "issues"
        };
        let assignees: Vec<Value> = row.assignees.iter().map(|a| person_json(a)).collect();
        let mut v = json!({
            "id": 5000 + row.number, "iid": row.number, "project_id": PROJECT_ID,
            "title": row.title, "description": row.body, "state": state,
            "labels": row.labels.iter().map(|l| Self::label_json(l, detailed)).collect::<Vec<_>>(),
            "assignees": assignees, "assignee": assignees.first().cloned().unwrap_or(Value::Null),
            "author": person_json(row.by),
            "milestone": row.milestone.map_or(Value::Null, |title| json!({
                "id": if title == "v1.15" { 3 } else { 4 }, "iid": if title == "v1.15" { 3 } else { 4 },
                "title": title, "state": "active", "due_date": Value::Null,
            })),
            "created_at": at, "updated_at": at,
            "closed_at": if !row.open && !merged { json!(at) } else { Value::Null },
            "user_notes_count": row.comments, "upvotes": 2, "downvotes": 0,
            "web_url": web(&format!("/-/{kind}/{}", row.number)), "discussion_locked": false,
        });
        let Some(map) = v.as_object_mut() else {
            return v;
        };
        match &row.pull {
            None => {
                map.insert(String::from("issue_type"), json!("issue"));
                map.insert(String::from("type"), json!("ISSUE"));
            }
            Some(pull) => {
                let status = match pull.mergeable_state {
                    "clean" => "mergeable",
                    "dirty" => "conflict",
                    "behind" => "need_rebase",
                    "unstable" => "ci_must_pass",
                    "draft" => "draft_status",
                    _ => "not_approved",
                };
                map.insert(String::from("draft"), json!(pull.draft));
                map.insert(String::from("source_branch"), json!(pull.head));
                map.insert(String::from("target_branch"), json!("main"));
                map.insert(String::from("sha"), json!(full(pull.head_short)));
                map.insert(String::from("source_project_id"), json!(PROJECT_ID));
                map.insert(String::from("target_project_id"), json!(PROJECT_ID));
                map.insert(String::from("detailed_merge_status"), json!(status));
                map.insert(
                    String::from("has_conflicts"),
                    json!(pull.mergeable_state == "dirty"),
                );
                map.insert(String::from("merge_when_pipeline_succeeds"), json!(false));
                map.insert(String::from("squash"), json!(false));
                map.insert(String::from("reviewers"), json!([]));
                map.insert(
                    String::from("merged_at"),
                    if pull.merged { json!(at) } else { Value::Null },
                );
                map.insert(
                    String::from("merge_user"),
                    if pull.merged {
                        person_json(row.by)
                    } else {
                        Value::Null
                    },
                );
                if single {
                    map.insert(String::from("changes_count"), json!(pull.files.to_string()));
                    map.insert(
                        String::from("diff_refs"),
                        json!({"base_sha": full("a3f9c1d"), "start_sha": full("a3f9c1d"), "head_sha": full(pull.head_short)}),
                    );
                }
            }
        }
        v
    }

    fn list_items(&self, merge_requests: bool, query: &Query) -> Vec<Value> {
        let state = query.get("state").unwrap_or("all");
        let labels: Vec<&str> = query
            .get("labels")
            .map(|l| l.split(',').collect())
            .unwrap_or_default();
        let assignee = query.get("assignee_username");
        let author = query.get("author_username");
        let detailed = query.get("with_labels_details") == Some("true");
        let mut rows: Vec<&ItemRow> = ITEMS
            .iter()
            .filter(|r| r.pull.is_some() == merge_requests)
            .filter(|r| {
                let merged = r.pull.as_ref().is_some_and(|p| p.merged);
                match state {
                    "opened" => r.open,
                    "closed" => !r.open && !merged,
                    "merged" => merged,
                    _ => true,
                }
            })
            .filter(|r| labels.iter().all(|l| r.labels.iter().any(|x| x == l)))
            .filter(|r| assignee.is_none_or(|a| r.assignees.iter().copied().any(|x| x == a)))
            .filter(|r| author.is_none_or(|a| r.by == a))
            .collect();
        rows.sort_by_key(|r| (Reverse(r.ago), r.number));
        if query.get("sort") != Some("asc") {
            rows.reverse();
        }
        rows.iter()
            .map(|r| self.item_json(r, detailed, false))
            .collect()
    }

    fn note_json(
        &self,
        id: u64,
        by: &str,
        ago: i64,
        body: &str,
        merge_request: bool,
        iid: u64,
    ) -> Value {
        json!({
            "id": id, "type": Value::Null, "body": body, "author": person_json(by),
            "created_at": self.iso(ago), "updated_at": self.iso(ago), "system": false,
            "noteable_id": 5000 + iid, "noteable_type": if merge_request { "MergeRequest" } else { "Issue" },
            "project_id": PROJECT_ID, "noteable_iid": iid, "resolvable": false, "internal": false,
        })
    }

    fn system_note(
        &self,
        id: u64,
        by: &str,
        ago: i64,
        body: &str,
        merge_request: bool,
        iid: u64,
    ) -> Value {
        let mut note = self.note_json(id, by, ago, body, merge_request, iid);
        if let Some(map) = note.as_object_mut() {
            map.insert(String::from("system"), json!(true));
        }
        note
    }

    fn position(line: u32) -> Value {
        let end = json!({"line_code": format!("c1_{line}_{line}"), "type": "new", "old_line": Value::Null, "new_line": line});
        json!({
            "base_sha": full("a3f9c1d"), "start_sha": full("a3f9c1d"), "head_sha": full("9d41c07"),
            "old_path": "internal/client.go", "new_path": "internal/client.go",
            "position_type": "text", "old_line": Value::Null, "new_line": line,
            "line_range": {"start": end.clone(), "end": end},
        })
    }

    fn diff_note(&self, row: &ReviewCommentRow, resolved: bool) -> Value {
        let (id, by, ago, text, _, _) = *row;
        let mut note = self.note_json(id, by, ago, text, true, 431);
        if let Some(map) = note.as_object_mut() {
            map.insert(String::from("type"), json!("DiffNote"));
            map.insert(String::from("resolvable"), json!(true));
            map.insert(String::from("resolved"), json!(resolved));
            map.insert(String::from("position"), Self::position(47));
        }
        note
    }

    /// Every note of an item, oldest first: the comments, the notes on code (merge request 431)
    /// and the system notes.
    fn notes(&self, merge_request: bool, iid: u64) -> Vec<Value> {
        let mut all: Vec<(i64, Value)> = COMMENTS
            .iter()
            .filter(|c| c.0 == iid)
            .map(|(_, id, by, ago, text, _)| {
                (
                    *ago,
                    self.note_json(*id, by, *ago, text, merge_request, iid),
                )
            })
            .collect();
        if merge_request && iid == 431 {
            all.extend(
                REVIEW_COMMENTS
                    .iter()
                    .map(|row| (row.2, self.diff_note(row, row.0 == 8003))),
            );
            all.push((
                3 * HOUR,
                self.system_note(
                    9001,
                    "lena-w",
                    3 * HOUR,
                    "approved this merge request",
                    true,
                    iid,
                ),
            ));
        }
        if !merge_request && iid == 412 {
            all.push((
                DAY + 2 * HOUR,
                self.system_note(
                    9002,
                    "mia-k",
                    DAY + 2 * HOUR,
                    "changed the description",
                    false,
                    iid,
                ),
            ));
        }
        all.sort_by_key(|(ago, _)| Reverse(*ago));
        all.into_iter().map(|(_, v)| v).collect()
    }

    /// The discussions of merge request 431: every comment alone, and the two threads on code.
    fn discussions(&self) -> Vec<Value> {
        let mut all: Vec<(i64, Value)> = COMMENTS
            .iter()
            .filter(|c| c.0 == 431)
            .map(|(_, id, by, ago, text, _)| {
                (
                    *ago,
                    json!({
                        "id": format!("{:040x}", id), "individual_note": true,
                        "notes": [self.note_json(*id, by, *ago, text, true, 431)],
                    }),
                )
            })
            .collect();
        for root in REVIEW_COMMENTS.iter().filter(|r| r.4.is_none()) {
            let resolved = root.0 == 8003;
            let mut notes = vec![self.diff_note(root, resolved)];
            notes.extend(
                REVIEW_COMMENTS
                    .iter()
                    .filter(|r| r.4 == Some(root.0))
                    .map(|r| self.diff_note(r, resolved)),
            );
            all.push((
                root.2,
                json!({"id": format!("{:040x}", root.0), "individual_note": false, "notes": notes}),
            ));
        }
        all.sort_by_key(|(ago, _)| Reverse(*ago));
        all.into_iter().map(|(_, v)| v).collect()
    }

    fn approvals(&self, iid: u64) -> Value {
        let by: Vec<Value> = if iid == 431 {
            vec![json!({"user": person_json("lena-w"), "approved_at": self.iso(3 * HOUR)})]
        } else {
            Vec::new()
        };
        json!({
            "iid": iid, "approved": !by.is_empty(), "approvals_required": 1,
            "approvals_left": if by.is_empty() { 1 } else { 0 },
            "approved_by": by, "user_has_approved": false,
        })
    }

    fn mr_diffs(iid: u64) -> Vec<Value> {
        if iid != 431 {
            return Vec::new();
        }
        let hunk = |text: &str| json!(text);
        vec![
            json!({"old_path": "internal/client.go", "new_path": "internal/client.go", "new_file": false, "renamed_file": false, "deleted_file": false,
                   "diff": hunk("@@ -41,7 +41,10 @@ func (c *Client) Do(ctx context.Context, r *Request) (*Response, error) {\n-\tfor i := 0; i < maxRetries; i++ {\n+\tdelay := c.base\n+\tfor i := 0; i < maxRetries; i++ {\n+\t\tresp, err := c.send(ctx, r)\n \t\tif err == nil && resp.StatusCode != 503 {\n \t\t\treturn resp, nil\n+\t\tdelay = jitter(delay, maxDelay) // cap: 30 s\n \t}\n")}),
            json!({"old_path": "internal/retry.go", "new_path": "internal/retry.go", "new_file": true, "renamed_file": false, "deleted_file": false,
                   "diff": hunk("@@ -0,0 +1,3 @@\n+package internal\n+\n+const maxDelay = 30 * time.Second\n")}),
            json!({"old_path": "internal/retry_test.go", "new_path": "internal/retry_test.go", "new_file": true, "renamed_file": false, "deleted_file": false,
                   "diff": hunk("@@ -0,0 +1,3 @@\n+package internal\n+\n+func TestBackoffCap(t *testing.T) {}\n")}),
            json!({"old_path": "docs/retry.md", "new_path": "docs/backoff.md", "new_file": false, "renamed_file": true, "deleted_file": false, "diff": ""}),
            json!({"old_path": "go.mod", "new_path": "go.mod", "new_file": false, "renamed_file": false, "deleted_file": false,
                   "diff": hunk("@@ -3,1 +3,1 @@\n-go 1.22\n+go 1.23\n")}),
        ]
    }

    // ---- pipelines

    fn pipeline_json(&self, row: &RunRow) -> Value {
        let (id, number, workflow, short, _title, branch, _by, ago, conclusion) = *row;
        json!({
            "id": id, "iid": number, "project_id": PROJECT_ID, "name": workflow,
            "status": status_of(conclusion), "source": "push", "ref": branch, "sha": full(short),
            "web_url": web(&format!("/-/pipelines/{id}")),
            "created_at": self.iso(ago), "updated_at": self.iso(ago - 7 * 60),
        })
    }

    fn jobs(&self, pipeline_id: u64) -> Option<Vec<Value>> {
        let row = RUNS.iter().find(|r| r.0 == pipeline_id)?;
        let failing = row.8 == "failure";
        Some(
            CHECKS
                .iter()
                .take(5)
                .enumerate()
                .map(|(i, (name, secs))| {
                    let status = if row.8 == "skipped" {
                        "skipped"
                    } else if failing && i == 1 {
                        "failed"
                    } else {
                        "success"
                    };
                    let id = pipeline_id * 10 + i as u64;
                    json!({
                        "id": id, "name": name, "stage": STAGES.get(i).copied().unwrap_or("test"),
                        "status": status, "created_at": self.iso(row.7 + 60),
                        "started_at": self.iso(row.7), "finished_at": self.iso(row.7 - secs),
                        "web_url": web(&format!("/-/jobs/{id}")),
                        "runner": {"description": "gitlab-runner-1"},
                        "pipeline": {"id": pipeline_id, "project_id": PROJECT_ID, "ref": row.5, "sha": full(row.3), "status": status_of(row.8)},
                        "allow_failure": false, "duration": *secs,
                    })
                })
                .collect(),
        )
    }

    /// The trace of a job: ANSI colours and the section markers of a real runner.
    fn trace(job_id: u64) -> Option<String> {
        let (run_id, place) = (job_id / 10, usize::try_from(job_id % 10).ok()?);
        let row = RUNS.iter().find(|r| r.0 == run_id)?;
        let (name, _) = CHECKS.iter().take(5).nth(place)?;
        let failing = row.8 == "failure" && place == 1;
        let mut text = String::new();
        text.push_str("\u{1b}[0KRunning with gitlab-runner 17.6.0 (abc123)\u{1b}[0;m\n");
        text.push_str("section_start:1733745848:prepare_executor\r\u{1b}[0K\u{1b}[0K\u{1b}[36;1mPreparing the \"docker\" executor\u{1b}[0;m\u{1b}[0;m\n");
        text.push_str("Using Docker executor with image golang:1.23 ...\n");
        text.push_str("section_end:1733745849:prepare_executor\r\u{1b}[0K\n");
        text.push_str("section_start:1733745850:step_script\r\u{1b}[0K\u{1b}[0K\u{1b}[36;1mExecuting \"step_script\" stage of the job script\u{1b}[0;m\u{1b}[0;m\n");
        text.push_str("\u{1b}[32;1m$ go test ./...\u{1b}[0;m\n");
        if failing {
            text.push_str("--- FAIL: TestClientBackoffCap (1.92s)\n");
            text.push_str("FAIL\tacme/payments-api/internal/ledger\t2.113s\n");
        } else {
            text.push_str("ok  \tacme/payments-api/internal/ledger\t0.402s\n");
        }
        text.push_str("section_end:1733745856:step_script\r\u{1b}[0K\n");
        if failing {
            text.push_str("\u{1b}[31;1mERROR: Job failed: exit code 1\u{1b}[0;m\n");
        } else {
            text.push_str("\u{1b}[32;1mJob succeeded\u{1b}[0;m\n");
        }
        text.push_str(&format!("job: {name}\n"));
        Some(text)
    }

    // ---- the router

    fn route(&self, request: &ApiRequest) -> ApiReply {
        let (path, query) = request
            .path
            .split_once('?')
            .unwrap_or((request.path.as_str(), ""));
        let query = Query::parse(query);
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            ["user"] => json_reply(&person_json(SIGNED_IN_AS)),
            ["groups"] => gl_paged(
                vec![json!({"id": 800, "full_path": OWNER})],
                &query,
                &request.path,
                true,
            ),
            ["projects", project, rest @ ..] if is_project(project) => {
                self.project_route(rest, &query, &request.path)
            }
            _ => gl_not_found("404 Not Found"),
        }
    }

    fn project_route(&self, rest: &[&str], query: &Query, request_path: &str) -> ApiReply {
        let number = |s: &&str| s.parse::<u64>().ok();
        let paged = |items: Vec<Value>| gl_paged(items, query, request_path, true);
        match rest {
            [] => json_reply(&self.project()),
            ["repository", "branches"] => paged(
                BRANCHES
                    .iter()
                    .map(|(n, tip, prot)| {
                        json!({"name": n, "commit": {"id": full(tip)}, "protected": prot, "default": *n == "main", "merged": false, "web_url": web(&format!("/-/tree/{n}"))})
                    })
                    .collect(),
            ),
            ["repository", "tags"] => paged(
                TAGS.iter()
                    .map(|t| json!({"name": t, "commit": {"id": fake_sha(&format!("tag:{t}"))}, "protected": false}))
                    .collect(),
            ),
            ["languages"] => {
                let total: u64 = LANGUAGES.iter().map(|(_, b)| *b).sum();
                let mut map = Map::new();
                for (name, bytes) in &LANGUAGES {
                    map.insert((*name).to_string(), json!(*bytes as f64 * 100.0 / total as f64));
                }
                json_reply(&Value::Object(map))
            }
            ["repository", "tree"] => Self::tree(query, request_path),
            ["repository", "files", file, "raw"] => Self::file(&decode(file), query),
            ["releases"] => paged(self.releases()),
            ["repository", "commits"] => self.commits(query, request_path),
            ["repository", "commits", sha] => match Self::commit_row(sha) {
                Some(row) => json_reply(&self.commit_json(row)),
                None => gl_not_found("404 Commit Not Found"),
            },
            ["repository", "commits", sha, "diff"] => match Self::commit_row(sha) {
                Some(row) => paged(row.files.iter().map(|f| diff_json(f)).collect()),
                None => gl_not_found("404 Commit Not Found"),
            },
            ["repository", "commits", sha, "statuses"] => {
                if !known_rev(sha) && StandIn::tip_of(sha).is_none() {
                    return gl_not_found("404 Commit Not Found");
                }
                let list = self.statuses(sha);
                paged(list.as_array().cloned().unwrap_or_default())
            }
            ["issues"] => paged(self.list_items(false, query)),
            ["merge_requests"] => paged(self.list_items(true, query)),
            ["issues", iid] => match number(iid).and_then(|n| Self::row_of(n, false)) {
                Some(row) => json_reply(&self.item_json(row, query.get("with_labels_details") == Some("true"), true)),
                None => gl_not_found("404 Not found"),
            },
            ["merge_requests", iid] => match number(iid).and_then(|n| Self::row_of(n, true)) {
                Some(row) => json_reply(&self.item_json(row, query.get("with_labels_details") == Some("true"), true)),
                None => gl_not_found("404 Not found"),
            },
            [kind @ ("issues" | "merge_requests"), iid, "notes"] => {
                let merge_request = *kind == "merge_requests";
                let Some(iid) = number(iid).filter(|n| Self::row_of(*n, merge_request).is_some()) else {
                    return gl_not_found("404 Not found");
                };
                let mut notes = self.notes(merge_request, iid);
                if query.get("sort") == Some("desc") {
                    notes.reverse();
                }
                paged(notes)
            }
            ["merge_requests", iid, "discussions"] => match number(iid).filter(|n| Self::row_of(*n, true).is_some()) {
                Some(431) => paged(self.discussions()),
                Some(_) => paged(Vec::new()),
                None => gl_not_found("404 Not found"),
            },
            ["merge_requests", iid, "approvals"] => match number(iid).filter(|n| Self::row_of(*n, true).is_some()) {
                Some(n) => json_reply(&self.approvals(n)),
                None => gl_not_found("404 Not found"),
            },
            ["merge_requests", iid, "commits"] => match number(iid).filter(|n| Self::row_of(*n, true).is_some()) {
                // GitLab lists them newest first.
                Some(431) => paged(PR_COMMITS.iter().rev().map(|c| self.commit_json(c)).collect()),
                Some(_) => paged(Vec::new()),
                None => gl_not_found("404 Not found"),
            },
            ["merge_requests", iid, "diffs"] => match number(iid).filter(|n| Self::row_of(*n, true).is_some()) {
                Some(n) => paged(Self::mr_diffs(n)),
                None => gl_not_found("404 Not found"),
            },
            ["pipelines"] => {
                let branch = query.get("ref");
                paged(
                    RUNS.iter()
                        .filter(|r| branch.is_none_or(|b| r.5 == b))
                        .map(|r| self.pipeline_json(r))
                        .collect(),
                )
            }
            ["pipelines", id, "jobs"] => match number(id).and_then(|id| self.jobs(id)) {
                Some(list) => paged(list),
                None => gl_not_found("404 Pipeline Not Found"),
            },
            ["jobs", id, "trace"] => match number(id).and_then(Self::trace) {
                Some(text) => reply(200, &[("Content-Type", "text/plain")], text.into_bytes()),
                None => gl_not_found("404 Job Not Found"),
            },
            _ => gl_not_found("404 Not Found"),
        }
    }
}

impl ApiTransport for GitlabStandIn {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        request.validate()?;
        let count = {
            let mut asked = held(&self.asked);
            asked.paths.push(request.path.clone());
            asked.paths.len() as u64
        };
        let mut answer = if request.method == crate::transport::ApiMethod::Get {
            self.route(request)
        } else {
            gl_not_found("404 Not Found")
        };
        let remaining = RATE_START.saturating_sub(count);
        let reset = self.now_ms / 1000 + 3000;
        answer
            .headers
            .push((String::from("RateLimit-Limit"), RATE_LIMIT.to_string()));
        answer
            .headers
            .push((String::from("RateLimit-Remaining"), remaining.to_string()));
        answer
            .headers
            .push((String::from("RateLimit-Reset"), reset.to_string()));
        if answer.status == 200 {
            let mut hasher = DefaultHasher::new();
            answer.body.hash(&mut hasher);
            let tag = format!("W/\"{:016x}\"", hasher.finish());
            let wanted = request
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("if-none-match"))
                .map(|(_, v)| v.as_str());
            if wanted == Some(tag.as_str()) {
                answer.status = 304;
                answer.body = Vec::new();
            }
            answer.headers.push((String::from("ETag"), tag));
        }
        Ok(answer)
    }
}

/// A stand-in that several holders share, as [`StandIn`] is.
impl ApiTransport for std::sync::Arc<GitlabStandIn> {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        GitlabStandIn::send(self, request)
    }
}

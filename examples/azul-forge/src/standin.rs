//! A stand-in GitHub: an [`ApiTransport`] that serves one synthetic repository, `acme/payments-api`
//! (the data of the pictures in `design/forge`), in the shapes of the GitHub REST API.
//!
//! What it is for: the tests of the provider and the views, the screenshot scenes and the
//! end-to-end runs, with no network and no account. Every shape below was read from GitHub's REST
//! documentation (the same facts as [`crate::github`]); the data is made up.
//!
//! What it answers: the user and their organisations, the repository, branches, tags, the contents
//! of folders and files (JSON and raw), languages, releases, commits (with a path filter), the
//! issues list (pull requests inside it), issues, the pulls list, one pull request, conversation
//! comments, the files of a pull request, reviews, review comments, check runs of a commit,
//! workflow runs, the jobs of a run and a job's log. Lists page with `per_page` / `page` and a `Link` header; an
//! answer carries the rate-limit headers and a weak `ETag`, and a repeated request with that tag
//! gets a 304.
//!
//! Known deviations from the real host (kept short on purpose):
//! - Nothing is written: a POST, PUT, PATCH or DELETE is a 404.
//! - The `ref` of `contents` and `sha` of `commits` must name a branch, a tag or a known commit;
//!   all of them show the same files.
//! - `updated_at` equals `created_at`; `updated` and `created` sort alike.
//! - The ETag is a hash of the body from the standard library, not GitHub's.
//! - No search, no GraphQL (the pull request threads have no `resolved` here, as in REST), no job
//!   logs.

use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{json, Map, Value};

use crate::error::ForgeError;
use crate::time::format_iso8601_ms;
use crate::transport::{ApiReply, ApiRequest, ApiTransport, TransportKind};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const OWNER: &str = "acme";
const NAME: &str = "payments-api";
/// The account the stand-in signs in as.
pub const SIGNED_IN_AS: &str = "acme-dev";
/// The hourly quota of the stand-in and what is left before the first call.
const RATE_LIMIT: u64 = 5000;
const RATE_START: u64 = 4812;
const API: &str = "https://api.github.com/";

// ---------------------------------------------------------------- the data

struct Person {
    login: &'static str,
    id: u64,
    bot: bool,
}

static PEOPLE: [Person; 6] = [
    Person { login: "mia-k", id: 101, bot: false },
    Person { login: "tom-r", id: 102, bot: false },
    Person { login: "ana-p", id: 103, bot: false },
    Person { login: "lena-w", id: 104, bot: false },
    Person { login: "bot-renovate", id: 105, bot: true },
    Person { login: SIGNED_IN_AS, id: 900, bot: false },
];

struct CommitRow {
    short: &'static str,
    message: &'static str,
    by: &'static str,
    ago: i64,
    files: &'static [&'static str],
}

static COMMITS: [CommitRow; 11] = [
    CommitRow { short: "a3f9c1d", message: "fix: retry on 503 from ledger", by: "mia-k", ago: 2 * HOUR, files: &["internal/client.go", "internal/retry.go"] },
    CommitRow { short: "7be02f4", message: "test: golden file for the backoff cap", by: "tom-r", ago: 5 * HOUR, files: &["internal/retry_test.go"] },
    CommitRow { short: "1c88d0a", message: "Backoff with jitter on ledger retries (#431)", by: "tom-r", ago: DAY, files: &["internal/retry.go", "internal/client.go", "go.mod"] },
    CommitRow { short: "e4a1177", message: "chore(deps): grpc 1.68", by: "bot-renovate", ago: DAY, files: &["go.mod"] },
    CommitRow { short: "c91f3b2", message: "chore(helm): bump the chart to 0.9.4", by: "ana-p", ago: 2 * DAY, files: &["deploy/helm/Chart.yaml"] },
    CommitRow { short: "5d3be90", message: "feat: add the refund worker", by: "mia-k", ago: 3 * DAY, files: &["cmd/refund-worker/main.go"] },
    CommitRow { short: "08ab6e5", message: "refactor: split the money package", by: "mia-k", ago: 21 * DAY, files: &["pkg/money/money.go"] },
    CommitRow { short: "3e77c40", message: "docs: how to run the worker locally", by: "mia-k", ago: 21 * DAY, files: &["README.md"] },
    CommitRow { short: "f2d4a19", message: "ci: add a vet target", by: "mia-k", ago: 35 * DAY, files: &["Makefile"] },
    CommitRow { short: "ee1f0a2", message: "ci: enable errorlint", by: "mia-k", ago: 36 * DAY, files: &[".golangci.yml"] },
    CommitRow { short: "7a90bd3", message: "build: distroless base", by: "tom-r", ago: 60 * DAY, files: &["Dockerfile"] },
];

/// The three commits of pull request 431, oldest first.
static PR_COMMITS: [CommitRow; 3] = [
    CommitRow { short: "4e1b9a2", message: "feat: exponential backoff with full jitter", by: "tom-r", ago: DAY + 3 * HOUR, files: &["internal/client.go", "internal/retry.go"] },
    CommitRow { short: "77c3d10", message: "test: the cap of 30 s", by: "tom-r", ago: DAY + HOUR, files: &["internal/retry_test.go"] },
    CommitRow { short: "9d41c07", message: "docs: rename the retry page", by: "tom-r", ago: DAY, files: &["docs/backoff.md", "go.mod"] },
];

/// Branches: name, tip, protected.
static BRANCHES: [(&str, &str, bool); 4] = [
    ("main", "a3f9c1d", false),
    ("tom-r/backoff", "9d41c07", false),
    ("release/1.14", "33be5aa", true),
    ("lena/grpc-deadline", "b7a2e90", false),
];

static TAGS: [&str; 12] = [
    "v1.14.2", "v1.14.1", "v1.14.0", "v1.13.4", "v1.13.3", "v1.13.2", "v1.13.1", "v1.13.0",
    "v1.12.1", "v1.12.0", "v1.11.0", "v1.10.0",
];

/// Releases besides the twelve of the tags.
static OLD_RELEASES: [&str; 2] = ["v1.9.0", "v1.8.0"];

static LANGUAGES: [(&str, u64); 3] = [("Go", 82_000), ("Dockerfile", 11_000), ("Makefile", 7_000)];

/// Label name, colour, description.
static LABELS: [(&str, &str, &str); 8] = [
    ("bug", "d9534f", "Something is not working"),
    ("k8s", "326ce5", ""),
    ("go", "00a7c7", ""),
    ("helm", "0f1689", ""),
    ("enhancement", "2e9e5b", "New feature or request"),
    ("docs", "0075ca", "Documentation"),
    ("security", "b60205", ""),
    ("good first issue", "7057ff", "Good for newcomers"),
];

struct PullRow {
    head: &'static str,
    head_short: &'static str,
    draft: bool,
    merged: bool,
    additions: u32,
    deletions: u32,
    files: u32,
    commits: u32,
    mergeable_state: &'static str,
}

struct ItemRow {
    number: u64,
    title: &'static str,
    open: bool,
    by: &'static str,
    labels: &'static [&'static str],
    assignees: &'static [&'static str],
    milestone: Option<&'static str>,
    comments: u32,
    ago: i64,
    body: &'static str,
    pull: Option<PullRow>,
}

const NO_LABELS: &[&str] = &[];

static ITEMS: [ItemRow; 17] = [
    ItemRow { number: 431, title: "Backoff with jitter on ledger retries", open: true, by: "tom-r", labels: &["bug"], assignees: &["tom-r"], milestone: Some("v1.15"), comments: 2, ago: DAY, body: "Adds exponential backoff with full jitter and a cap of 30 s.\n\nCloses #412.", pull: Some(PullRow { head: "tom-r/backoff", head_short: "9d41c07", draft: false, merged: false, additions: 120, deletions: 14, files: 5, commits: 3, mergeable_state: "clean" }) },
    ItemRow { number: 430, title: "docs: the idempotency key header", open: true, by: "mia-k", labels: &["docs"], assignees: &[], milestone: Some("v1.16"), comments: 0, ago: 2 * DAY, body: "Draft of the page for #398.", pull: Some(PullRow { head: "mia-k/idem-docs", head_short: "4c1be27", draft: true, merged: false, additions: 64, deletions: 0, files: 1, commits: 1, mergeable_state: "draft" }) },
    ItemRow { number: 428, title: "Pin the golang base image", open: true, by: "bot-renovate", labels: NO_LABELS, assignees: &[], milestone: None, comments: 0, ago: 3 * DAY, body: "This PR pins the base image by digest.", pull: Some(PullRow { head: "renovate/golang-1.x", head_short: "6a09e11", draft: false, merged: false, additions: 2, deletions: 2, files: 1, commits: 1, mergeable_state: "unstable" }) },
    ItemRow { number: 427, title: "gRPC deadline per call", open: true, by: "lena-w", labels: &["bug", "go"], assignees: &["lena-w"], milestone: Some("v1.15"), comments: 3, ago: 5 * DAY, body: "Sets the deadline per call, not per batch. Part of #391.", pull: Some(PullRow { head: "lena/grpc-deadline", head_short: "b7a2e90", draft: false, merged: false, additions: 31, deletions: 9, files: 2, commits: 1, mergeable_state: "behind" }) },
    ItemRow { number: 420, title: "refund worker: drain on SIGTERM", open: false, by: "mia-k", labels: &["go"], assignees: &["mia-k"], milestone: None, comments: 1, ago: 9 * DAY, body: "The worker finishes the running refunds before it stops.", pull: Some(PullRow { head: "mia-k/drain", head_short: "d00d1e5", draft: false, merged: true, additions: 48, deletions: 6, files: 3, commits: 2, mergeable_state: "clean" }) },
    ItemRow { number: 415, title: "chore(deps): grpc 1.68", open: false, by: "bot-renovate", labels: NO_LABELS, assignees: &[], milestone: None, comments: 0, ago: 12 * DAY, body: "Bumps grpc to 1.68.", pull: Some(PullRow { head: "renovate/grpc-1.x", head_short: "e4a1177", draft: false, merged: true, additions: 3, deletions: 3, files: 1, commits: 1, mergeable_state: "clean" }) },
    ItemRow { number: 410, title: "Revert the cache change", open: false, by: "tom-r", labels: NO_LABELS, assignees: &[], milestone: None, comments: 4, ago: 16 * DAY, body: "Reverts #402. Superseded.", pull: Some(PullRow { head: "tom-r/revert-cache", head_short: "ba5eba1", draft: false, merged: false, additions: 0, deletions: 51, files: 2, commits: 1, mergeable_state: "dirty" }) },
    ItemRow { number: 412, title: "Retry storms when ledger returns 503", open: true, by: "mia-k", labels: &["bug", "k8s"], assignees: &["mia-k", "tom-r"], milestone: Some("v1.15"), comments: 6, ago: 2 * DAY, body: "When the ledger answers 503 every client retries at once.\n\nExpected: the retries spread out.", pull: None },
    ItemRow { number: 409, title: "Refund worker leaks a goroutine on context cancel", open: true, by: "tom-r", labels: &["bug", "go"], assignees: &["tom-r"], milestone: Some("v1.15"), comments: 3, ago: 4 * DAY, body: "A cancelled context leaves the sender goroutine blocked.", pull: None },
    ItemRow { number: 401, title: "Helm chart: make the PodDisruptionBudget configurable", open: true, by: "ana-p", labels: &["enhancement", "helm"], assignees: &[], milestone: None, comments: 9, ago: 6 * DAY, body: "Today the budget is fixed at one.", pull: None },
    ItemRow { number: 398, title: "Document the idempotency key header", open: true, by: "mia-k", labels: &["docs"], assignees: &["mia-k"], milestone: Some("v1.16"), comments: 2, ago: 7 * DAY, body: "Clients do not know the header exists.", pull: None },
    ItemRow { number: 391, title: "gRPC deadline too short for batch refunds", open: true, by: "lena-w", labels: &["bug", "go", "k8s"], assignees: &["lena-w", "tom-r"], milestone: Some("v1.15"), comments: 14, ago: 14 * DAY, body: "A batch of 500 refunds needs more than the default deadline.", pull: None },
    ItemRow { number: 377, title: "Rotate the Postgres credentials without a restart", open: true, by: "ana-p", labels: &["security"], assignees: &["ana-p"], milestone: Some("v1.16"), comments: 5, ago: 21 * DAY, body: "The pool should pick up new credentials on the next connection.", pull: None },
    ItemRow { number: 366, title: "Add a golden test for the money rounding", open: true, by: "tom-r", labels: &["good first issue", "go"], assignees: &[], milestone: None, comments: 1, ago: 21 * DAY, body: "Rounding of the third decimal is untested.", pull: None },
    ItemRow { number: 380, title: "Readiness probe fails during a rollout", open: false, by: "ana-p", labels: &["bug", "k8s"], assignees: &["ana-p"], milestone: None, comments: 7, ago: 28 * DAY, body: "Fixed by the probe delay in the chart.", pull: None },
    ItemRow { number: 372, title: "Log the idempotency key", open: false, by: "mia-k", labels: &["enhancement"], assignees: &[], milestone: None, comments: 2, ago: 30 * DAY, body: "Done in #373.", pull: None },
    ItemRow { number: 360, title: "Typo in the README", open: false, by: "lena-w", labels: &["docs", "good first issue"], assignees: &[], milestone: None, comments: 0, ago: 40 * DAY, body: "make rn should be make run.", pull: None },
];

/// A conversation comment: item number, id, by, ago, text, reply to.
type CommentRow = (u64, u64, &'static str, i64, &'static str, Option<u64>);

/// Conversation comments.
static COMMENTS: [CommentRow; 6] = [
    (431, 6001, "ana-p", 20 * HOUR, "Does this respect the Retry-After of the ledger?", None),
    (431, 6002, "tom-r", 19 * HOUR, "Yes. The cap is 30 s and Retry-After wins when it is longer.", None),
    (412, 6003, "tom-r", 2 * DAY - HOUR, "I can reproduce it with the load test.", None),
    (412, 6004, "mia-k", DAY, "The fix is in #431.", None),
    (412, 6005, "lena-w", 20 * HOUR, "Thanks. Closing once #431 is in.", None),
    (409, 6006, "tom-r", 3 * DAY, "The sender goroutine never reads ctx.Done().", None),
];

/// A review comment: id, by, ago, text, reply to, line (None: outdated).
type ReviewCommentRow = (u64, &'static str, i64, &'static str, Option<u64>, Option<u32>);

/// Review comments of pull request 431.
static REVIEW_COMMENTS: [ReviewCommentRow; 3] = [
    (8001, "lena-w", 3 * HOUR, "Should the cap be configurable?", None, Some(47)),
    (8002, "tom-r", 2 * HOUR, "A constant for now. It is one line to change.", Some(8001), Some(47)),
    (8003, "ana-p", 20 * HOUR, "This loop reads better with the early return.", None, None),
];

/// Files of the repository: path and text.
static FILES: [(&str, &str); 14] = [
    (".golangci.yml", "linters:\n  enable:\n    - errorlint\n    - govet\n"),
    ("Dockerfile", "FROM gcr.io/distroless/static-debian12\nCOPY payments-api /payments-api\nENTRYPOINT [\"/payments-api\"]\n"),
    ("Makefile", ".PHONY: run test vet\n\nrun:\n\tgo run ./cmd/payments-api\n\ntest:\n\tgo test ./...\n\nvet:\n\tgo vet ./...\n"),
    ("README.md", "# payments-api\n\nThe HTTP and gRPC front of the payment service. It talks to ledger and the refund worker.\n\n```\nmake run  # needs a kubeconfig and LEDGER_ADDR\nmake test\n```\n"),
    ("go.mod", "module acme/payments-api\n\ngo 1.23\n\nrequire google.golang.org/grpc v1.68.0\n"),
    ("cmd/payments-api/main.go", "package main\n\nfunc main() {\n\t// serve HTTP and gRPC\n}\n"),
    ("cmd/refund-worker/main.go", "package main\n\nfunc main() {\n\t// drain the refund queue\n}\n"),
    ("deploy/helm/Chart.yaml", "apiVersion: v2\nname: payments-api\nversion: 0.9.4\n"),
    ("deploy/helm/values.yaml", "replicas: 3\npodDisruptionBudget:\n  minAvailable: 1\n"),
    ("internal/client.go", "package internal\n\nfunc (c *Client) Do(ctx context.Context, r *Request) (*Response, error) {\n\tdelay := c.base\n\tfor i := 0; i < maxRetries; i++ {\n\t\tresp, err := c.send(ctx, r)\n\t\tif err == nil && resp.StatusCode != 503 {\n\t\t\treturn resp, nil\n\t\t}\n\t\tdelay = jitter(delay, maxDelay) // cap: 30 s\n\t}\n\treturn nil, errRetries\n}\n"),
    ("internal/retry.go", "package internal\n\nconst maxDelay = 30 * time.Second\n"),
    ("internal/retry_test.go", "package internal\n\nfunc TestBackoffCap(t *testing.T) {}\n"),
    ("internal/ledger/ledger.go", "package ledger\n\ntype Ledger struct{}\n"),
    ("pkg/money/money.go", "package money\n\ntype Amount int64\n"),
];

/// Check names of a commit with their length in seconds.
static CHECKS: [(&str, i64); 6] = [
    ("build", 102),
    ("test (go 1.23)", 190),
    ("test (go 1.24)", 185),
    ("lint", 48),
    ("helm-lint", 21),
    ("image scan", 122),
];

/// A workflow run: id, number, workflow, commit short, title, branch, by, ago, conclusion.
type RunRow = (u64, u64, &'static str, &'static str, &'static str, &'static str, &'static str, i64, &'static str);

/// Workflow runs.
static RUNS: [RunRow; 5] = [
    (9893, 1893, "CI", "a3f9c1d", "fix: retry on 503 from ledger", "main", "tom-r", 12 * 60, "failure"),
    (9892, 1892, "CI", "1c88d0a", "Backoff with jitter on ledger retries", "main", "tom-r", HOUR, "success"),
    (9891, 1891, "Release", "c91f3b2", "chore(helm): bump the chart to 0.9.4", "main", "ana-p", 2 * DAY, "success"),
    (9890, 1890, "CI", "5d3be90", "feat: add the refund worker", "main", "mia-k", 3 * DAY, "success"),
    (9889, 1889, "CI", "ee1f0a2", "ci: enable errorlint", "main", "mia-k", 35 * DAY, "skipped"),
];

// ---------------------------------------------------------------- small helpers

/// A 40-digit hex id made from a seed (made up, stable).
fn fake_sha(seed: &str) -> String {
    let mut out = String::with_capacity(48);
    let mut round = 0u8;
    while out.len() < 40 {
        let mut hasher = DefaultHasher::new();
        round.hash(&mut hasher);
        seed.hash(&mut hasher);
        out.push_str(&format!("{:016x}", hasher.finish()));
        round += 1;
    }
    out.truncate(40);
    out
}

/// The full id of a short commit id of the data.
fn full(short: &str) -> String {
    let mut out = String::from(short);
    out.push_str(&fake_sha(short)[..40 - short.len().min(40)]);
    out
}

/// Whether `rev` names something in the repository: a branch, a tag, or a (short or full) commit.
fn known_rev(rev: &str) -> bool {
    BRANCHES.iter().any(|(n, _, _)| *n == rev)
        || TAGS.iter().copied().any(|t| t == rev)
        || OLD_RELEASES.iter().copied().any(|t| t == rev)
        || ITEMS.iter().any(|r| r.pull.as_ref().is_some_and(|p| !rev.is_empty() && full(p.head_short).starts_with(rev)))
        || COMMITS.iter().any(|c| !rev.is_empty() && full(c.short).starts_with(rev))
        || BRANCHES.iter().any(|(_, tip, _)| !rev.is_empty() && full(tip).starts_with(rev))
}

fn person(login: &str) -> Value {
    let known = PEOPLE.iter().find(|p| p.login == login);
    let (id, bot) = known.map_or((999, false), |p| (p.id, p.bot));
    json!({
        "login": login,
        "id": id,
        "avatar_url": format!("https://avatars.example/u/{id}"),
        "type": if bot { "Bot" } else { "User" },
    })
}

fn label(name: &str) -> Value {
    let (color, description) = LABELS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map_or(("ededed", ""), |(_, c, d)| (*c, *d));
    json!({
        "name": name,
        "color": color,
        "description": if description.is_empty() { Value::Null } else { json!(description) },
    })
}

fn milestone(title: &str) -> Value {
    let number = if title == "v1.15" { 3 } else { 4 };
    json!({"title": title, "number": number, "state": "open", "due_on": Value::Null})
}

/// RFC 4648 base64 with padding (a file's `content`).
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(char::from(ABC[(n >> 18) as usize & 63]));
        out.push(char::from(ABC[(n >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 { char::from(ABC[(n >> 6) as usize & 63]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(ABC[n as usize & 63]) } else { '=' });
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        };
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Query(Vec<(String, String)>);

impl Query {
    fn parse(text: &str) -> Query {
        Query(
            text.split('&')
                .filter(|p| !p.is_empty())
                .map(|pair| {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    (decode(k), decode(v))
                })
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn number(&self, key: &str, default: usize) -> usize {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

// ---------------------------------------------------------------- the stand-in

struct Asked {
    paths: Vec<String>,
}

/// The stand-in GitHub. `now_ms` is the time the data is relative to (so "2 hours ago" is 2 hours
/// before it); it is a parameter because this crate never reads a clock.
pub struct StandIn {
    now_ms: i64,
    asked: Mutex<Asked>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StandIn {
    /// The `acme/payments-api` data, relative to `now_ms`.
    #[must_use]
    pub fn payments_api(now_ms: i64) -> Self {
        StandIn {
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
        let ms = self.now_ms - ago_secs * 1000;
        format_iso8601_ms(ms - ms.rem_euclid(1000)).replace(".000Z", "Z")
    }

    fn url(rest: &str) -> String {
        format!("https://github.com/{OWNER}/{NAME}{rest}")
    }

    // ---- repository

    fn repo(&self) -> Value {
        json!({
            "name": NAME, "full_name": format!("{OWNER}/{NAME}"), "owner": person(OWNER),
            "description": "Payment API of the platform team. Go, gRPC, Postgres.",
            "default_branch": "main", "private": true, "archived": false, "fork": false,
            "html_url": Self::url(""), "clone_url": format!("{}.git", Self::url("")),
            "ssh_url": format!("git@github.com:{OWNER}/{NAME}.git"),
            "stargazers_count": 318, "forks_count": 41, "open_issues_count": 49,
            "topics": ["go", "k8s", "helm"],
            "license": {"spdx_id": "Apache-2.0", "name": "Apache License 2.0"},
            "language": "Go",
            "pushed_at": self.iso(2 * HOUR), "updated_at": self.iso(2 * HOUR),
            "permissions": {"admin": false, "push": true, "pull": true},
        })
    }

    // ---- code

    fn commit_json(&self, row: &CommitRow) -> Value {
        let index = COMMITS.iter().position(|c| c.short == row.short).unwrap_or(0);
        let parents: Vec<Value> = COMMITS
            .get(index + 1)
            .map(|p| json!({"sha": full(p.short)}))
            .into_iter()
            .collect();
        json!({
            "sha": full(row.short),
            "html_url": Self::url(&format!("/commit/{}", full(row.short))),
            "commit": {
                "message": row.message,
                "author": {"name": row.by, "date": self.iso(row.ago)},
                "committer": {"name": row.by, "date": self.iso(row.ago)},
            },
            "author": person(row.by),
            "parents": parents,
        })
    }

    fn entries(path: &str) -> Vec<Value> {
        let prefix = if path.is_empty() { String::new() } else { format!("{path}/") };
        let mut dirs: Vec<String> = Vec::new();
        let mut files: Vec<(&str, &str)> = Vec::new();
        for (p, text) in &FILES {
            let Some(rest) = p.strip_prefix(prefix.as_str()) else { continue };
            match rest.split_once('/') {
                Some((dir, _)) => {
                    if !dirs.iter().any(|d| d == dir) {
                        dirs.push(dir.to_string());
                    }
                }
                None => files.push((*p, *text)),
            }
        }
        dirs.sort_by_key(|d| d.to_lowercase());
        files.sort_by_key(|(p, _)| p.to_lowercase());
        let mut out: Vec<Value> = dirs
            .iter()
            .map(|d| {
                let full_path = format!("{prefix}{d}");
                json!({"name": d, "path": full_path, "type": "dir", "sha": fake_sha(&full_path), "size": 0})
            })
            .collect();
        out.extend(files.iter().map(|(p, text)| {
            let name = p.rsplit('/').next().unwrap_or(p);
            json!({"name": name, "path": p, "type": "file", "sha": fake_sha(p), "size": text.len()})
        }));
        out
    }

    fn contents(&self, path: &str, query: &Query, raw: bool) -> ApiReply {
        let rev = query.get("ref").unwrap_or("main");
        if !known_rev(rev) {
            return not_found(&format!("No commit found for the ref {rev}"));
        }
        let path = path.trim_matches('/');
        if let Some((_, text)) = FILES.iter().find(|(p, _)| *p == path) {
            if raw {
                return reply(200, &[("Content-Type", "application/vnd.github.raw")], text.as_bytes().to_vec());
            }
            let name = path.rsplit('/').next().unwrap_or(path);
            return json_reply(&json!({
                "name": name, "path": path, "type": "file", "sha": fake_sha(path),
                "size": text.len(), "encoding": "base64", "content": base64(text.as_bytes()),
            }));
        }
        let list = Self::entries(path);
        if list.is_empty() {
            return not_found("Not Found");
        }
        json_reply(&Value::Array(list))
    }

    fn tip_of(rev: &str) -> Option<&'static str> {
        BRANCHES.iter().find(|(n, _, _)| *n == rev).map(|(_, tip, _)| *tip)
    }

    // ---- items

    fn item_json(&self, row: &ItemRow, as_pull: bool, single: bool) -> Value {
        let state = if row.open { "open" } else { "closed" };
        let at = self.iso(row.ago);
        let mut v = json!({
            "number": row.number, "title": row.title, "state": state, "user": person(row.by),
            "labels": row.labels.iter().map(|l| label(l)).collect::<Vec<_>>(),
            "assignees": row.assignees.iter().map(|a| person(a)).collect::<Vec<_>>(),
            "milestone": row.milestone.map_or(Value::Null, milestone),
            "created_at": at, "updated_at": at,
            "closed_at": if row.open { Value::Null } else { json!(at) },
            "body": row.body, "comments": row.comments, "locked": false,
            "html_url": Self::url(&format!("/{}/{}", if row.pull.is_some() { "pull" } else { "issues" }, row.number)),
            "reactions": {"url": "", "total_count": 3, "+1": 2, "heart": 1, "laugh": 0},
        });
        let Some(map) = v.as_object_mut() else { return v };
        if let Some(pull) = &row.pull {
            if as_pull {
                let merged_at = if pull.merged { json!(at) } else { Value::Null };
                map.insert(String::from("draft"), json!(pull.draft));
                map.insert(String::from("merged_at"), merged_at);
                map.insert(
                    String::from("head"),
                    json!({"ref": pull.head, "sha": full(pull.head_short), "repo": {"full_name": "acme/payments-api"}}),
                );
                map.insert(String::from("base"), json!({"ref": "main", "sha": full("a3f9c1d"), "repo": {"full_name": "acme/payments-api"}}));
                map.insert(String::from("requested_reviewers"), json!([]));
                map.insert(String::from("auto_merge"), Value::Null);
                if single {
                    map.insert(String::from("merged"), json!(pull.merged));
                    map.insert(String::from("mergeable"), if pull.merged { Value::Null } else { json!(pull.mergeable_state == "clean") });
                    map.insert(String::from("mergeable_state"), json!(if pull.merged { "unknown" } else { pull.mergeable_state }));
                    map.insert(String::from("additions"), json!(pull.additions));
                    map.insert(String::from("deletions"), json!(pull.deletions));
                    map.insert(String::from("changed_files"), json!(pull.files));
                    map.insert(String::from("commits"), json!(pull.commits));
                }
            } else {
                map.insert(
                    String::from("pull_request"),
                    json!({"url": format!("{API}repos/{OWNER}/{NAME}/pulls/{}", row.number), "merged_at": if pull.merged { json!(at) } else { Value::Null }}),
                );
            }
        }
        v
    }

    fn filtered(&self, rows: Vec<&ItemRow>, query: &Query, pulls: bool) -> Vec<Value> {
        let state = query.get("state").unwrap_or("open");
        let labels: Vec<&str> = query.get("labels").map(|l| l.split(',').collect()).unwrap_or_default();
        let assignee = query.get("assignee");
        let creator = query.get("creator");
        let mut rows: Vec<&ItemRow> = rows
            .into_iter()
            .filter(|r| match state {
                "closed" => !r.open,
                "all" => true,
                _ => r.open,
            })
            .filter(|r| labels.iter().all(|l| r.labels.iter().any(|x| x == l)))
            .filter(|r| assignee.is_none_or(|a| r.assignees.iter().copied().any(|x| x == a)))
            .filter(|r| creator.is_none_or(|c| r.by == c))
            .collect();
        let sort = query.get("sort").unwrap_or("created");
        let descending = query.get("direction") != Some("asc");
        match sort {
            "comments" | "popularity" => rows.sort_by_key(|r| (r.comments, Reverse(r.number))),
            _ => rows.sort_by_key(|r| (Reverse(r.ago), r.number)),
        }
        if descending {
            rows.reverse();
        }
        rows.iter().map(|r| self.item_json(r, pulls, false)).collect()
    }

    // ---- checks, runs

    fn check_runs(&self, sha: &str) -> Value {
        let failing = full("a3f9c1d").starts_with(sha) && !sha.is_empty();
        let running = full("b7a2e90").starts_with(sha) && !sha.is_empty();
        let runs: Vec<Value> = CHECKS
            .iter()
            .enumerate()
            .map(|(i, (name, secs))| {
                let (status, conclusion) = if running && i == 3 {
                    ("in_progress", Value::Null)
                } else if failing && i == 1 {
                    ("completed", json!("failure"))
                } else {
                    ("completed", json!("success"))
                };
                json!({
                    "name": name, "status": status, "conclusion": conclusion,
                    "html_url": Self::url(&format!("/runs/{}", 7000 + i)),
                    "started_at": self.iso(HOUR), "completed_at": self.iso(HOUR - secs),
                    "output": {"summary": if conclusion == json!("failure") { "FAIL acme/payments-api/internal/ledger" } else { "" }},
                })
            })
            .collect();
        json!({"total_count": runs.len(), "check_runs": runs})
    }

    fn run_json(&self, row: &RunRow) -> Value {
        let (id, number, workflow, short, title, branch, by, ago, conclusion) = *row;
        json!({
            "id": id, "name": workflow, "display_title": title, "run_number": number,
            "status": "completed", "conclusion": conclusion, "head_branch": branch, "head_sha": full(short),
            "event": "push", "actor": person(by),
            "created_at": self.iso(ago), "run_started_at": self.iso(ago), "updated_at": self.iso(ago - 7 * 60),
            "html_url": Self::url(&format!("/actions/runs/{id}")),
        })
    }

    fn jobs(&self, run_id: u64) -> Option<Value> {
        let row = RUNS.iter().find(|r| r.0 == run_id)?;
        let failing = row.8 == "failure";
        let jobs: Vec<Value> = CHECKS
            .iter()
            .take(5)
            .enumerate()
            .map(|(i, (name, secs))| {
                let bad = failing && i == 1;
                let conclusion = if row.8 == "skipped" { "skipped" } else if bad { "failure" } else { "success" };
                json!({
                    "id": run_id * 10 + i as u64, "name": name, "status": "completed", "conclusion": conclusion,
                    "runner_name": "ubuntu-latest", "html_url": Self::url(&format!("/actions/runs/{run_id}/job/{i}")),
                    "started_at": self.iso(row.7), "completed_at": self.iso(row.7 - secs),
                    "steps": [
                        {"name": "Set up job", "status": "completed", "conclusion": "success", "number": 1},
                        {"name": "Run tests", "status": "completed", "conclusion": conclusion, "number": 2},
                    ],
                })
            })
            .collect();
        Some(json!({"total_count": jobs.len(), "jobs": jobs}))
    }

    // ---- the router

    fn route(&self, request: &ApiRequest) -> ApiReply {
        let (path, query) = request.path.split_once('?').unwrap_or((request.path.as_str(), ""));
        let query = Query::parse(query);
        let raw = request
            .headers
            .iter()
            .any(|(n, v)| n.eq_ignore_ascii_case("accept") && v.contains("raw"));
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let paged = |items: Vec<Value>| paged_reply(items, &query, &request.path);
        match parts.as_slice() {
            ["user"] => {
                let mut r = json_reply(&person(SIGNED_IN_AS));
                r.headers.push((String::from("X-OAuth-Scopes"), String::from("repo, read:org")));
                r
            }
            ["user", "orgs"] => paged(vec![json!({"login": OWNER, "id": 800})]),
            ["repos", OWNER, NAME, rest @ ..] => self.repo_route(rest, &query, raw, &paged, request),
            _ => not_found("Not Found"),
        }
    }

    fn repo_route(
        &self,
        rest: &[&str],
        query: &Query,
        raw: bool,
        paged: &dyn Fn(Vec<Value>) -> ApiReply,
        request: &ApiRequest,
    ) -> ApiReply {
        let number = |s: &&str| s.parse::<u64>().ok();
        match rest {
            [] => json_reply(&self.repo()),
            ["branches"] => paged(
                BRANCHES
                    .iter()
                    .map(|(n, tip, prot)| json!({"name": n, "commit": {"sha": full(tip)}, "protected": prot}))
                    .collect(),
            ),
            ["tags"] => paged(
                TAGS.iter()
                    .map(|t| json!({"name": t, "commit": {"sha": fake_sha(&format!("tag:{t}"))}}))
                    .collect(),
            ),
            ["languages"] => {
                let mut map = Map::new();
                for (name, bytes) in &LANGUAGES {
                    map.insert((*name).to_string(), json!(bytes));
                }
                json_reply(&Value::Object(map))
            }
            ["contents", tail @ ..] => {
                let path: Vec<String> = tail.iter().map(|s| decode(s)).collect();
                self.contents(&path.join("/"), query, raw)
            }
            ["releases"] => paged(
                TAGS.iter()
                    .chain(OLD_RELEASES.iter())
                    .enumerate()
                    .map(|(i, t)| {
                        let assets = if i == 0 {
                            json!([
                                {"name": "payments-api_linux_amd64.tar.gz", "size": 8_421_377, "browser_download_url": Self::url(&format!("/releases/download/{t}/payments-api_linux_amd64.tar.gz"))},
                                {"name": "checksums.txt", "size": 1200, "browser_download_url": Self::url(&format!("/releases/download/{t}/checksums.txt"))},
                            ])
                        } else {
                            json!([])
                        };
                        json!({
                            "tag_name": t, "name": t, "body": format!("Release notes for {t}."),
                            "draft": false, "prerelease": false,
                            "created_at": self.iso((i as i64 + 1) * 9 * DAY), "published_at": self.iso((i as i64 + 1) * 9 * DAY),
                            "html_url": Self::url(&format!("/releases/tag/{t}")), "assets": assets,
                        })
                    })
                    .collect(),
            ),
            ["commits"] => {
                let rev = query.get("sha").unwrap_or("main");
                if !known_rev(rev) {
                    return not_found(&format!("No commit found for SHA: {rev}"));
                }
                let path = query.get("path").unwrap_or("");
                paged(
                    COMMITS
                        .iter()
                        .filter(|c| path.is_empty() || c.files.iter().any(|f| *f == path || f.starts_with(&format!("{}/", path.trim_end_matches('/')))))
                        .map(|c| self.commit_json(c))
                        .collect(),
                )
            }
            ["commits", sha] => {
                let Some(row) = COMMITS.iter().chain(PR_COMMITS.iter()).find(|c| full(c.short) == *sha || c.short == *sha) else {
                    return not_found(&format!("No commit found for SHA: {sha}"));
                };
                let mut value = self.commit_json(row);
                if let Some(map) = value.as_object_mut() {
                    let files: Vec<Value> = row.files.iter().map(|f| commit_file_json(f)).collect();
                    map.insert(String::from("files"), Value::Array(files));
                }
                json_reply(&value)
            }
            ["commits", sha, "check-runs"] => {
                if !known_rev(sha) && Self::tip_of(sha).is_none() {
                    return not_found("Not Found");
                }
                json_reply(&self.check_runs(sha))
            }
            ["issues"] => paged(self.filtered(ITEMS.iter().collect(), query, false)),
            ["issues", n] => match number(n).and_then(|n| ITEMS.iter().find(|r| r.number == n)) {
                Some(row) => json_reply(&self.item_json(row, false, true)),
                None => not_found("Not Found"),
            },
            ["issues", n, "comments"] => {
                let Some(n) = number(n).filter(|n| ITEMS.iter().any(|r| r.number == *n)) else {
                    return not_found("Not Found");
                };
                paged(
                    COMMENTS
                        .iter()
                        .filter(|c| c.0 == n)
                        .map(|(_, id, by, ago, text, _)| {
                            json!({
                                "id": id, "user": person(by), "body": text,
                                "created_at": self.iso(*ago), "updated_at": self.iso(*ago),
                                "html_url": Self::url(&format!("/issues/{n}#issuecomment-{id}")),
                                "reactions": {"total_count": 0},
                            })
                        })
                        .collect(),
                )
            }
            ["pulls"] => paged(self.filtered(ITEMS.iter().filter(|r| r.pull.is_some()).collect(), query, true)),
            ["pulls", n] => match number(n).and_then(|n| ITEMS.iter().find(|r| r.number == n && r.pull.is_some())) {
                Some(row) => json_reply(&self.item_json(row, true, true)),
                None => not_found("Not Found"),
            },
            ["pulls", n, "files"] => {
                if number(n) != Some(431) {
                    return paged(Vec::new());
                }
                paged(vec![
                    json!({"filename": "internal/client.go", "status": "modified", "additions": 6, "deletions": 2,
                           "patch": "@@ -41,7 +41,10 @@ func (c *Client) Do(ctx context.Context, r *Request) (*Response, error) {\n-\tfor i := 0; i < maxRetries; i++ {\n+\tdelay := c.base\n+\tfor i := 0; i < maxRetries; i++ {\n+\t\tresp, err := c.send(ctx, r)\n \t\tif err == nil && resp.StatusCode != 503 {\n \t\t\treturn resp, nil\n+\t\tdelay = jitter(delay, maxDelay) // cap: 30 s\n \t}\n"}),
                    json!({"filename": "internal/retry.go", "status": "added", "additions": 40, "deletions": 0, "patch": "@@ -0,0 +1,3 @@\n+package internal\n+\n+const maxDelay = 30 * time.Second\n"}),
                    json!({"filename": "internal/retry_test.go", "status": "added", "additions": 60, "deletions": 0, "patch": "@@ -0,0 +1,3 @@\n+package internal\n+\n+func TestBackoffCap(t *testing.T) {}\n"}),
                    json!({"filename": "docs/backoff.md", "previous_filename": "docs/retry.md", "status": "renamed", "additions": 0, "deletions": 0}),
                    json!({"filename": "go.mod", "status": "modified", "additions": 14, "deletions": 12, "patch": "@@ -3,1 +3,1 @@\n-go 1.22\n+go 1.23\n"}),
                ])
            }
            ["pulls", n, "commits"] => {
                if number(n) != Some(431) {
                    return paged(Vec::new());
                }
                paged(PR_COMMITS.iter().map(|c| self.commit_json(c)).collect())
            }
            ["pulls", n, "reviews"] => {
                if number(n) != Some(431) {
                    return paged(Vec::new());
                }
                paged(vec![json!({
                    "id": 7001, "user": person("lena-w"), "state": "APPROVED",
                    "body": "Looks good. One nit about the cap, see the thread in client.go.",
                    "submitted_at": self.iso(3 * HOUR), "commit_id": full("9d41c07"),
                })])
            }
            ["pulls", n, "comments"] => {
                if number(n) != Some(431) {
                    return paged(Vec::new());
                }
                paged(
                    REVIEW_COMMENTS
                        .iter()
                        .map(|(id, by, ago, text, reply_to, line)| {
                            let mut v = json!({
                                "id": id, "user": person(by), "body": text,
                                "created_at": self.iso(*ago), "updated_at": self.iso(*ago),
                                "path": "internal/client.go", "commit_id": full("9d41c07"), "side": "RIGHT",
                                "original_commit_id": full("9d41c07"),
                                "line": line, "original_line": 47,
                                "html_url": Self::url(&format!("/pull/431#discussion_r{id}")),
                                "reactions": {"total_count": 0},
                            });
                            if let (Some(map), Some(parent)) = (v.as_object_mut(), reply_to) {
                                map.insert(String::from("in_reply_to_id"), json!(parent));
                            }
                            v
                        })
                        .collect(),
                )
            }
            ["actions", "runs"] => {
                let branch = query.get("branch");
                let rows: Vec<Value> = RUNS
                    .iter()
                    .filter(|r| branch.is_none_or(|b| r.5 == b))
                    .map(|r| self.run_json(r))
                    .collect();
                let total = rows.len();
                let mut out = paged_reply(rows, query, &request.path);
                out.body = serde_json::to_vec(&json!({
                    "total_count": total,
                    "workflow_runs": serde_json::from_slice::<Value>(&out.body).unwrap_or(Value::Null),
                }))
                .unwrap_or_default();
                out
            }
            ["actions", "runs", id, "jobs"] => match number(id).and_then(|id| self.jobs(id)) {
                Some(v) => json_reply(&v),
                None => not_found("Not Found"),
            },
            ["actions", "jobs", id, "logs"] => match number(id).and_then(job_log) {
                Some(text) => reply(200, &[("Content-Type", "text/plain")], text.into_bytes()),
                None => not_found("Not Found"),
            },
            _ => not_found("Not Found"),
        }
    }
}

/// The log of a job (`run id * 10 + the job's place`): GitHub's timestamps, its `##[group]`
/// lines, and for the failing job of run 9893 the failure of the pictures.
fn job_log(job_id: u64) -> Option<String> {
    let (run_id, place) = (job_id / 10, usize::try_from(job_id % 10).ok()?);
    let row = RUNS.iter().find(|r| r.0 == run_id)?;
    let (name, _) = CHECKS.iter().take(5).nth(place)?;
    let at = |second: u32| format!("2026-12-09T12:04:{second:02}.1234567Z");
    let mut lines = vec![
        format!("{} ##[group]Set up job", at(8)),
        format!("{} Current runner version: '2.321.0'", at(8)),
        format!("{} ##[endgroup]", at(9)),
        format!("{} ##[group]Run actions/checkout@v4", at(9)),
        format!("{} Syncing repository: acme/payments-api", at(10)),
        format!("{} ##[endgroup]", at(10)),
        format!("{} ##[group]Run go test ./...", at(11)),
        format!("{} === RUN   TestClientRetry", at(11)),
        format!("{} --- PASS: TestClientRetry (0.00s)", at(11)),
        format!("{} === RUN   TestClientBackoffCap", at(12)),
    ];
    if row.8 == "failure" && place == 1 {
        lines.extend([
            format!("{} client_test.go:88: delay 41s exceeds cap 30s", at(14)),
            format!("{} --- FAIL: TestClientBackoffCap (1.92s)", at(14)),
            format!("{} FAIL", at(14)),
            format!("{} FAIL\tacme/payments-api/internal/ledger\t2.113s", at(14)),
            format!("{} ##[error]Process completed with exit code 1.", at(15)),
        ]);
    } else {
        lines.extend([
            format!("{} --- PASS: TestClientBackoffCap (0.31s)", at(12)),
            format!("{} PASS", at(13)),
            format!("{} ok  \tacme/payments-api/internal/ledger\t0.402s", at(13)),
            format!("{} ##[endgroup]", at(13)),
        ]);
    }
    lines.push(format!("{} job: {name}", at(15)));
    Some(lines.join("\n") + "\n")
}

fn reply(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> ApiReply {
    ApiReply {
        status,
        headers: headers.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect(),
        body,
    }
}

/// One file of a commit's answer: the real-looking diff for the client, a one-line change for
/// every other file.
fn commit_file_json(path: &str) -> Value {
    if path == "internal/client.go" {
        return json!({"filename": path, "status": "modified", "additions": 4, "deletions": 1,
            "patch": "@@ -41,7 +41,10 @@ func (c *Client) Do(ctx context.Context, r *Request) (*Response, error) {\n-\tfor i := 0; i < maxRetries; i++ {\n+\tdelay := c.base\n+\tfor i := 0; i < maxRetries; i++ {\n+\t\tresp, err := c.send(ctx, r)\n \t\tif err == nil && resp.StatusCode != 503 {\n \t\t\treturn resp, nil\n+\t\tdelay = jitter(delay, maxDelay) // cap: 30 s\n \t}\n"});
    }
    json!({"filename": path, "status": "modified", "additions": 1, "deletions": 1,
        "patch": format!("@@ -1,2 +1,2 @@\n-// before\n+// after: {path}\n unchanged\n")})
}

fn json_reply(value: &Value) -> ApiReply {
    reply(
        200,
        &[("Content-Type", "application/json; charset=utf-8")],
        serde_json::to_vec(value).unwrap_or_default(),
    )
}

fn not_found(message: &str) -> ApiReply {
    reply(
        404,
        &[("Content-Type", "application/json; charset=utf-8")],
        serde_json::to_vec(&json!({"message": message})).unwrap_or_default(),
    )
}

/// One page of `items` by `per_page` and `page`, with the `Link` header GitHub sends.
fn paged_reply(items: Vec<Value>, query: &Query, request_path: &str) -> ApiReply {
    let per_page = query.number("per_page", 30).clamp(1, 100);
    let page = query.number("page", 1).max(1);
    let total = items.len();
    let slice: Vec<Value> = items.into_iter().skip((page - 1) * per_page).take(per_page).collect();
    let mut out = json_reply(&Value::Array(slice));
    if page * per_page < total {
        let next = next_page_path(request_path, page + 1);
        let last = next_page_path(request_path, total.div_ceil(per_page));
        out.headers.push((
            String::from("Link"),
            format!("<{API}{next}>; rel=\"next\", <{API}{last}>; rel=\"last\""),
        ));
    }
    out
}

/// `request_path` with its `page` parameter set to `page`.
fn next_page_path(request_path: &str, page: usize) -> String {
    let (path, query) = request_path.split_once('?').unwrap_or((request_path, ""));
    let mut parts: Vec<String> = query
        .split('&')
        .filter(|p| !p.is_empty() && !p.starts_with("page="))
        .map(str::to_string)
        .collect();
    parts.push(format!("page={page}"));
    format!("{path}?{}", parts.join("&"))
}

impl ApiTransport for StandIn {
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
            not_found("Not Found")
        };
        let remaining = RATE_START.saturating_sub(count);
        let reset = self.now_ms / 1000 + 3000;
        answer.headers.push((String::from("X-RateLimit-Limit"), RATE_LIMIT.to_string()));
        answer.headers.push((String::from("X-RateLimit-Remaining"), remaining.to_string()));
        answer.headers.push((String::from("X-RateLimit-Reset"), reset.to_string()));
        answer.headers.push((String::from("X-RateLimit-Resource"), String::from("core")));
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

/// A stand-in that several holders share (the window state, a worker's provider): each gets
/// its own `Box::new(standin.clone())` as the door of a session.
impl ApiTransport for std::sync::Arc<StandIn> {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        StandIn::send(self, request)
    }
}

#[path = "standin_gitlab.rs"]
mod gitlab_standin;
pub use gitlab_standin::{GitlabStandIn, GITLAB_HOST};

#[cfg(test)]
#[path = "standin_test.rs"]
mod standin_test;

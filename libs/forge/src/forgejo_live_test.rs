//! The provider and the move against a REAL Forgejo in user space (17.0.3 on loopback, made-up data).
//! Ignored: a person starts them where the server runs, with `AZFORGE_BED` naming its folder (it holds
//! the file `token`), and with git for the store:
//!
//! `AZFORGE_BED=~/forge-bed cargo test -p azlin-forge forgejo_live_test -- --ignored --test-threads 1`
//!
//! The server says it is `https://forge.bed`; the door here sends to 127.0.0.1:47300 through `curl`,
//! with the token on its standard input, never in an argument.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use crate::cli::ProcessSpawner;
use crate::connect::{AccountSource, Connector, RealDoors};
use crate::accounts::{Account, GrantStore, Index, IndexFile};
use crate::drain::DrainContext;
use crate::error::ForgeError;
use crate::extras::SearchScope;
use crate::files::LinkReason;
use crate::gitrepo::GitRepo;
use crate::hasher::CryptoHasher;
use crate::migrate_run::{migrate, plan_files, MigrateOptions, Source, Watch};
use crate::model::{ForgeKind, ItemKind, ItemState, MergeMethod, ReviewState, Side};
use crate::proof::{prove, Depth};
use crate::provider::RepoPath;
use crate::signin::add_pasted;
use crate::store::ShardStore;
use crate::write::{ItemEdit, MergeOutcome, MergeRequest, NewChange, NewIssue, NewReview, Openness, ReviewComment};
use azul_storage::{HttpCall, HttpReply, Transport};

const HOST: &str = "forge.bed";
const NOW: i64 = 1_800_000_000_000;

fn bed() -> PathBuf {
    PathBuf::from(std::env::var_os("AZFORGE_BED").expect("AZFORGE_BED names the folder of the server"))
}

/// HTTPS to `forge.bed`, as `curl` to the loopback port behind it.
struct Curl;

impl Transport for Curl {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let path = call.url.strip_prefix("https://forge.bed/").ok_or("another host was asked")?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (body, head) = (dir.path().join("body"), dir.path().join("head"));
        let sent = dir.path().join("sent");
        std::fs::write(&sent, &call.body).map_err(|e| e.to_string())?;
        let mut config = format!("url = \"http://127.0.0.1:47300/{path}\"\nrequest = \"{}\"\n", call.method.as_str());
        for (name, value) in &call.headers {
            config.push_str(&format!("header = \"{name}: {}\"\n", value.replace('\\', "\\\\").replace('"', "\\\"")));
        }
        if !call.body.is_empty() {
            config.push_str(&format!("header = \"Content-Type: {}\"\ndata-binary = \"@{}\"\n", call.content_type, sent.display()));
        }
        let mut child = Command::new("curl")
            .args(["-sS", "-m", "60", "-K", "-", "-D"])
            .arg(&head)
            .arg("-o")
            .arg(&body)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        child
            .stdin
            .take()
            .ok_or("no input")?
            .write_all(config.as_bytes())
            .map_err(|e| e.to_string())?;
        if !child.wait().map_err(|e| e.to_string())?.success() {
            return Err(String::from("curl failed"));
        }
        let head = std::fs::read_to_string(&head).map_err(|e| e.to_string())?;
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .and_then(|s| s.parse().ok())
            .ok_or("no status")?;
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.to_string(), v.trim().to_string()))
            .collect();
        let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let mut reply = crate::testkit::http_reply(status, &headers, "");
        reply.body = std::fs::read(&body).unwrap_or_default();
        Ok(reply)
    }

    // Without `-L` curl gives the redirect itself.
    fn send_once(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.send(call)
    }
}

struct Now;
impl Watch for Now {
    fn now_ms(&self) -> i64 {
        NOW
    }
    fn sleep(&self, secs: u64) -> bool {
        std::thread::sleep(std::time::Duration::from_secs(secs));
        true
    }
}

/// The account, added the way the dialog adds one: a pasted token.
struct World {
    index: Index,
    account: Account,
    grants: GrantStore,
    doors: RealDoors,
    _dir: tempfile::TempDir,
}

fn world() -> World {
    let dir = tempfile::tempdir().expect("folder");
    let token = std::fs::read_to_string(bed().join("token")).expect("token");
    let file = IndexFile::at(&dir.path().join("accounts.json"));
    let grants = crate::testkit::memory_grants();
    let account = add_pasted(Arc::new(Curl), &file, &grants, ForgeKind::Forgejo, HOST, token.trim(), NOW).expect("sign in");
    World {
        index: file.read().expect("index"),
        account,
        grants,
        doors: RealDoors::new(Arc::new(Curl), Arc::new(ProcessSpawner::default())),
        _dir: dir,
    }
}

fn source<'a>(w: &'a World, now: &'a dyn Fn() -> i64) -> AccountSource<'a> {
    AccountSource {
        connector: Connector {
            index: &w.index,
            grants: &w.grants,
            doors: &w.doors,
            refresher: None,
        },
        account: Some(w.account.id.clone()),
        forge: ForgeKind::Forgejo,
        host: String::from(HOST),
        now_ms: now,
    }
}

fn repo() -> RepoPath {
    RepoPath::new("mia", "shop")
}

#[test]
#[cfg_attr(not(feature = "real-forgejo-tests"), ignore = "needs a Forgejo test server (AZFORGE_BED)")]
fn a_real_repository_goes_in_and_comes_out_equal() {
    let w = world();
    assert_eq!(w.account.login, "mia");
    let now = || NOW;
    let mut source = source(&w, &now);
    let ctx = DrainContext::new(ForgeKind::Forgejo, HOST, repo());
    let mut provider = source.open().expect("open");
    let options = MigrateOptions::default();
    let plan = plan_files(provider.as_mut(), &ctx, 100, &options.files).expect("plan");
    println!("plan: {} releases, {} files, {} bytes", plan.releases, plan.files, plan.bytes);

    let dir = tempfile::tempdir().expect("folder");
    let path = dir.path().to_str().expect("path");
    assert!(Command::new("git").args(["init", "-q", path]).status().expect("git").success());
    let mut store = ShardStore::new(GitRepo::open(path, Arc::new(ProcessSpawner::default())).expect("the new repository"));
    let done = migrate(&mut source, &ctx, &mut store, &CryptoHasher, &options, &Now).expect("store");
    println!(
        "copied: {} issues, {} pull requests, {} releases, {} files, {} bytes; links {:?}",
        done.issues.items,
        done.changes.items,
        done.releases,
        done.files_copied,
        done.bytes_copied,
        done.links.iter().map(|l| (&l.name, l.reason)).collect::<Vec<_>>()
    );
    assert_eq!(done.stopped, None);
    assert!(done.issues.failed.is_empty() && done.changes.failed.is_empty());
    assert!(done.issues.items >= 60 && done.changes.items >= 6 && done.releases == 4);
    assert!(done.links.iter().all(|l| l.reason == LinkReason::Gone), "only the deleted uploads are links");
    assert_eq!(done.links.len(), 3);
    // Neither of these lists names its next page: a file on a comment past the 50th, and 55 reviews.
    let index = store.file_index(&CryptoHasher).expect("index");
    assert!(index.files.values().any(|r| r.name == "late.txt" && r.state.is_ok()));
    assert!(provider.reviews(&repo(), 64).expect("reviews").len() >= 55);

    let report = prove(&mut source, &ctx, &store, &CryptoHasher, Depth::Full, &Now)
        .expect("store")
        .expect("source");
    println!("{}", String::from_utf8(report.to_json().expect("json")).expect("text"));
    assert!(report.proves_the_copy(), "{:#?}", report.findings);
    assert_eq!(report.source_digest, report.copy_digest);

    let again = migrate(&mut source, &ctx, &mut store, &CryptoHasher, &options, &Now).expect("store");
    assert_eq!((again.files_copied, again.issues.created, again.stopped), (0, 0, None));
}

#[test]
#[cfg_attr(not(feature = "real-forgejo-tests"), ignore = "needs a Forgejo test server (AZFORGE_BED)")]
fn the_reads_of_the_views_and_the_writes_work_on_a_real_server() {
    let w = world();
    let now = || NOW;
    let mut p = source(&w, &now).open().expect("open");
    let p = p.as_mut();
    let repo = repo();

    assert_eq!(p.repo(&repo).expect("repo").default_branch, "main");
    let refs = p.refs(&repo).expect("refs");
    assert!(refs.iter().any(|r| r.name == "feature/2" && r.sha.len() == 40) && refs.iter().any(|r| r.name == "v0.1"));
    assert!(p.tree(&repo, "main", "").expect("tree").iter().any(|e| e.path == "README.md"));
    assert_eq!(p.file(&repo, "main", "README.md").expect("file").bytes, b"# shop\n\n");
    let commits = p.commits(&repo, "main", None, 1).expect("commits").items;
    assert_eq!(p.commit_count(&repo, "main").expect("count"), Some(commits.len() as u64));
    let sha = &refs.iter().find(|r| r.name == "feature/2").expect("branch").sha;
    let detail = p.commit(&repo, sha).expect("commit");
    assert_eq!((detail.files[0].path.as_str(), detail.files[0].additions), ("src/file2.txt", 20));
    let files = p.change_files(&repo, 62, 1).expect("files").items;
    assert!(files[0].patch.as_deref().is_some_and(|d| d.starts_with("@@ -0,0 +1,20 @@")));
    assert_eq!(p.change_commits(&repo, 62, 1).expect("commits").items.len(), 1);
    let runs = p.runs(&repo, None, 1).expect("runs").items;
    let run = runs.first().expect("a run").id.clone();
    assert_eq!(p.run_jobs(&repo, &run).expect("jobs")[0].name, "one");
    assert!(p.checks(&repo, "main").is_ok());

    // The writes, on a branch and items of their own.
    let writer = p.writer().expect("writes");
    let made = writer
        .create_issue(
            &repo,
            &NewIssue {
                title: String::from("From the app"),
                body: String::from("text"),
                labels: vec![String::from("bug")],
                assignees: vec![String::from("ben")],
                milestone: None,
            },
        )
        .expect("issue");
    assert_eq!((made.labels.len(), made.assignees.len()), (1, 1));
    let comment = writer.comment(&repo, ItemKind::Issue, made.number, "one").expect("comment");
    assert_eq!(writer.edit_comment(&repo, ItemKind::Issue, made.number, &comment.id, "two").expect("edit").body, "two");
    writer.delete_comment(&repo, ItemKind::Issue, made.number, &comment.id).expect("delete");
    let edited = writer
        .edit_item(
            &repo,
            ItemKind::Issue,
            made.number,
            &ItemEdit {
                state: Some(Openness::Closed),
                labels: Some(Vec::new()),
                ..ItemEdit::default()
            },
        )
        .expect("edit");
    assert_eq!((edited.state, edited.labels.len()), (ItemState::Closed, 0));

    let open = p.items(&repo, ItemKind::Change, &crate::provider::ItemFilter::default(), 1).expect("list").items;
    let branch = open
        .iter()
        .filter_map(|i| i.change.as_ref())
        .find(|c| c.head.name == "feature/6")
        .map(|c| c.head.clone());
    if let Some(head) = branch {
        let number = open
            .iter()
            .find(|i| i.change.as_ref().is_some_and(|c| c.head.name == head.name))
            .expect("the change")
            .number;
        let writer = p.writer().expect("writes");
        writer.set_draft(&repo, number, true).expect("draft");
        writer.set_draft(&repo, number, false).expect("ready");
        writer
            .submit_review(
                &repo,
                number,
                &NewReview {
                    verdict: ReviewState::Commented,
                    body: String::from("from the app"),
                    commit_sha: None,
                    comments: vec![ReviewComment {
                        path: String::from("src/file6.txt"),
                        line: 5,
                        start_line: None,
                        side: Side::New,
                        body: String::from("line five"),
                    }],
                },
            )
            .expect("review");
        let old_head = MergeRequest {
            method: MergeMethod::Squash,
            expected_head: Some("0".repeat(40)),
            ..MergeRequest::default()
        };
        assert!(writer.merge(&repo, number, &old_head).is_err(), "a head nobody has is refused");
        let how = MergeRequest {
            expected_head: Some(head.sha.clone()),
            ..old_head
        };
        assert!(matches!(writer.merge(&repo, number, &how).expect("merge"), MergeOutcome::Merged { sha: Some(_) }));
        writer.delete_branch(&repo, "feature/6").expect("branch");
        let threads = p.threads(&repo, number).expect("threads");
        assert!(threads.iter().any(|t| t.comments.iter().any(|c| c.body == "line five")));
        assert_eq!(p.item(&repo, ItemKind::Change, number).expect("item").state, ItemState::Merged);
    }
    let bad = NewChange {
        title: String::from("x"),
        head: String::from("no-such-branch"),
        base: String::from("main"),
        ..NewChange::default()
    };
    assert!(p.writer().expect("writes").create_change(&repo, &bad).is_err());
    let extras = p.extras().expect("extras");
    let hits = extras.search(Some(&repo), SearchScope::Issues, "Issue 12", 1).expect("search");
    assert!(hits.hits.iter().any(|h| h.number == Some(12)), "{hits:?}");
    assert!(extras.notifications(true, 1).is_ok());
    assert!(!extras.protection(&repo, "main").expect("protection").protected);
    assert!(extras.run_artifacts(&repo, &run).expect("artifacts").is_empty());
    assert!(matches!(p.api_file(&repo, "https://forge.bed/x", 0, 1), None));
    assert!(matches!(p.item(&repo, ItemKind::Issue, 99_999), Err(ForgeError::NotFound)));
}

#[test]
#[cfg_attr(not(feature = "real-forgejo-tests"), ignore = "needs a Forgejo test server (AZFORGE_BED)")]
fn the_browser_sign_in_and_a_refresh_work_on_a_real_server() {
    use crate::accounts::SignIn;
    use crate::oauth::{authorize_url, clients_of, endpoints, exchange_code, pkce, refresh_tokens, scopes_for, OAuthRefresher, Returned};
    use crate::signin::{add_oauth, Landing};
    const REDIRECT: &str = "http://127.0.0.1:47171/forge/test";
    // `browser.py` is the person: it signs in on the page and agrees.
    let browser = |args: &[&str], input: &str| -> String {
        let mut child = Command::new("python3")
            .arg("-I")
            .arg(bed().join("browser.py"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start");
        child.stdin.take().expect("input").write_all(input.as_bytes()).expect("write");
        let out = child.wait_with_output().expect("wait");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stdout).expect("text").trim().to_string()
    };
    let client = browser(&["app"], "");
    let ep = endpoints(ForgeKind::Forgejo, HOST).expect("endpoints");
    let mut rng = azul_crypto::rng::testing::SeqRng::counting(3, 48);
    let pair = pkce(&mut rng).expect("pkce");
    let url = authorize_url(&ep, &client, REDIRECT, scopes_for(ForgeKind::Forgejo, true), &pair).expect("url");
    let back = browser(&[], &url);
    let query = back.split_once('?').expect("query").1;
    let field = |name: &str| {
        query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| crate::urlenc::decode(v))
            .unwrap_or_default()
    };
    assert_eq!(field("state"), pair.state);
    let tokens = exchange_code(&Curl, &ep, &client, REDIRECT, Returned { code: &field("code"), state: &field("state") }, &pair).expect("tokens");
    assert!(tokens.refresh.is_some() && tokens.expires_in.is_some());
    let first_refresh = tokens.refresh.clone().expect("refresh");
    assert!(
        exchange_code(&Curl, &ep, &client, REDIRECT, Returned { code: &field("code"), state: &field("state") }, &pair).is_err(),
        "a code works once"
    );

    let dir = tempfile::tempdir().expect("folder");
    let index = IndexFile::at(&dir.path().join("accounts.json"));
    let grants = crate::testkit::memory_grants();
    let landing = Landing {
        index: &index,
        grants: &grants,
        forge: ForgeKind::Forgejo,
        host: HOST,
        now_ms: NOW,
    };
    let account = add_oauth(Arc::new(Curl), &landing, tokens, SignIn::Pkce).expect("account");
    assert_eq!(account.login, "mia");
    println!("scopes and life: {:?} {:?}", account.scopes, account.expires_at.map(|e| (e - NOW) / 1000));
    // A day later the token is over: the store renews it, and the new one works.
    let later = NOW + 24 * 3600 * 1000;
    let clients = clients_of(&[(String::from(HOST), ForgeKind::Forgejo, client.clone())]);
    let refresher = OAuthRefresher::new(Arc::new(Curl), clients, Arc::new(move || later));
    let before = grants.load(&account.id).expect("grant").expect("grant").access;
    // Its tokens are signed texts with a time in seconds: two of one second are the same text.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let after = grants.access_token(&account.id, later, Some(&refresher)).expect("renewed");
    assert_ne!(before, after);
    let doors = RealDoors::new(Arc::new(Curl), Arc::new(ProcessSpawner::default()));
    let index = index.read().expect("index");
    let mut source = AccountSource {
        connector: Connector {
            index: &index,
            grants: &grants,
            doors: &doors,
            refresher: Some(&refresher),
        },
        account: Some(account.id.clone()),
        forge: ForgeKind::Forgejo,
        host: String::from(HOST),
        now_ms: &|| later,
    };
    assert!(source.open().expect("open").repo(&repo()).expect("the private repository").private);
    println!("a used refresh token: {:?}", refresh_tokens(&Curl, &ep, &client, &first_refresh).map(|_| "still works"));
}

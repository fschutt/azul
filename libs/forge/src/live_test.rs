//! Reads against the real GitHub, through the `gh` of the machine. They need the network and a login
//! (or a `GH_TOKEN`), so they are ignored; the live step of the CI run starts them with `--ignored`,
//! and a person with a login runs them with `cargo test -p azlin-forge --features real-github-tests`.
//! They read one public repository and write nothing.
//!
//! What they prove is what the stand-ins cannot say: that the mapping of the provider holds for what
//! GitHub really sends.

use std::sync::Arc;

use crate::{
    cli::{CliTool, CliTransport, ProcessSpawner},
    github::GithubProvider,
    http::Session,
    model::ItemKind,
    provider::{ItemFilter, Provider, RepoPath, StateFilter},
    transport::ApiRoot,
};

fn provider() -> GithubProvider {
    let door = CliTransport::new(CliTool::Gh, "github.com", Arc::new(ProcessSpawner::default())).expect("a door");
    GithubProvider::new(Session::new(Box::new(door), ApiRoot::github_com()), "github.com")
}

fn repo() -> RepoPath {
    RepoPath::new("fschutt", "azul")
}

#[test]
#[cfg_attr(not(feature = "real-github-tests"), ignore = "needs gh with a login and the network (feature real-github-tests)")]
fn the_code_of_a_public_repository_reads_from_the_real_github() {
    let mut p = provider();
    let repo = repo();
    let info = p.repo(&repo).expect("the repository");
    assert!(!info.default_branch.is_empty(), "{info:?}");
    let rev = info.default_branch.clone();
    let tree = p.tree(&repo, &rev, "").expect("the tree");
    assert!(!tree.is_empty(), "the top folder has entries");
    let readme = p.file(&repo, &rev, "README.md").expect("the README");
    assert!(!readme.bytes.is_empty(), "{readme:?}");
    let refs = p.refs(&repo).expect("branches and tags");
    assert!(!refs.is_empty());
    p.languages(&repo).expect("languages");
    p.releases(&repo, 1).expect("releases");
    p.commit_count(&repo, &rev).expect("the commit count");
    let commits = p.commits(&repo, &rev, None, 1).expect("commits");
    let first = commits.items.first().expect("a commit");
    assert!(!first.sha.is_empty() && first.committed_at > 0, "{first:?}");
    p.commit(&repo, &first.sha).expect("one commit");
    p.checks(&repo, &first.sha).expect("the checks of a commit");
}

#[test]
#[cfg_attr(not(feature = "real-github-tests"), ignore = "needs gh with a login and the network (feature real-github-tests)")]
fn issues_and_pull_requests_read_from_the_real_github() {
    let mut p = provider();
    let repo = repo();
    let filter = ItemFilter { state: StateFilter::All, ..ItemFilter::default() };
    for kind in [ItemKind::Issue, ItemKind::Change] {
        let page = p.items(&repo, kind, &filter, 1).expect("the list");
        let Some(first) = page.items.first() else {
            continue;
        };
        let item = p.item(&repo, kind, first.number).expect("one item");
        assert_eq!(item.number, first.number);
        assert!(!item.title.is_empty() && item.created_at > 0, "{item:?}");
        p.comments(&repo, kind, first.number, 1).expect("comments");
        if kind == ItemKind::Change {
            p.change_files(&repo, first.number, 1).expect("the files of a change");
            p.change_commits(&repo, first.number, 1).expect("the commits of a change");
            p.reviews(&repo, first.number).expect("reviews");
            p.threads(&repo, first.number).expect("threads");
            if let Some(change) = item.change.as_ref() {
                p.checks(&repo, &change.head.sha).expect("the checks of the head");
            }
        }
    }
}

#[test]
#[cfg_attr(not(feature = "real-github-tests"), ignore = "needs gh with a login and the network (feature real-github-tests)")]
fn runs_and_their_jobs_read_from_the_real_github() {
    let mut p = provider();
    let repo = repo();
    let runs = p.runs(&repo, None, 1).expect("runs");
    let run = runs.items.first().expect("a run");
    let jobs = p.run_jobs(&repo, &run.id).expect("the jobs of a run");
    println!("run {} has {} jobs", run.id, jobs.len());
    // A log needs more rights than a read-only token has: the answer is printed, not asserted.
    if let Some(job) = jobs.first() {
        println!("log of job {}: {:?}", job.id, p.job_log(&repo, &job.id).map(|log| log.text.len()));
    }
}

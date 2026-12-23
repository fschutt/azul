//! The offline copy read through a real git repository: what the app does. It needs git.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{path::PathBuf, process::Command, sync::Arc};

use super::*;
use crate::cli::ProcessSpawner;
use crate::drain::DrainOptions;
use crate::github::GithubProvider;
use crate::gitrepo::GitRepo;
use crate::hasher::CryptoHasher;
use crate::http::Session;
use crate::migrate::copy;
use crate::provider::{ItemFilter, RepoPath};
use crate::standin::StandIn;
use crate::time::parse_iso8601_ms;
use crate::transport::ApiRoot;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn ctx() -> DrainContext {
    DrainContext::new(
        ForgeKind::Github,
        "github.com",
        RepoPath::new("acme", "payments-api"),
    )
}

/// An empty bare repository of this test's own; `None` when git is not installed.
fn bare(name: &str) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join(format!("azforge-offline-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let made = Command::new("git")
        .args(["init", "--quiet", "--bare"])
        .arg(&dir)
        .status();
    match made {
        Ok(made) => made.success().then_some(dir),
        Err(why) => {
            leave_out(Needs::Git, &why.to_string());
            None
        }
    }
}

fn open(dir: &std::path::Path) -> ShardStore<GitRepo> {
    let repo = GitRepo::new(
        &dir.display().to_string(),
        Arc::new(ProcessSpawner::default()),
    )
    .with_fixed_time(1_700_000_000);
    ShardStore::new(repo)
}

#[test]
fn a_copy_written_to_git_reads_back_through_a_second_handle() {
    let Some(dir) = bare("copy") else {
        return;
    };
    let mut host = GithubProvider::new(
        Session::new(
            Box::new(Arc::new(StandIn::payments_api(now()))),
            ApiRoot::github_com(),
        ),
        "github.com",
    );
    let mut writer = open(&dir);
    let report = copy(
        &mut host,
        &ctx(),
        &mut writer,
        &CryptoHasher,
        &DrainOptions::default(),
        5_000,
    )
    .expect("copy");
    assert!(report.written.written > 0, "{report:?}");

    // What the app does when it opens the repository later: a new handle, nothing in memory.
    let reader = open(&dir);
    let mut offline = OfflineProvider::load(&reader, &CryptoHasher, &ctx()).expect("load");
    assert_eq!(offline.drained_ms(), Some(5_000));
    let (issues, pulls) = offline.counts();
    assert!(issues > 0 && pulls > 0, "{issues} issues, {pulls} pulls");

    // The same answers as the host for the first page of issues.
    let filter = ItemFilter::default();
    let mut live = Vec::new();
    for page in 1..=10 {
        let got = host
            .items(
                &RepoPath::new("acme", "payments-api"),
                ItemKind::Issue,
                &filter,
                page,
            )
            .expect("page");
        live.extend(got.items);
        if !got.has_next {
            break;
        }
    }
    let mut copied = Vec::new();
    for page in 1..=10 {
        let got = offline
            .items(
                &RepoPath::new("acme", "payments-api"),
                ItemKind::Issue,
                &filter,
                page,
            )
            .expect("page");
        copied.extend(got.items);
        if !got.has_next {
            break;
        }
    }
    let numbers = |items: &[Item]| {
        let mut n: Vec<u64> = items.iter().map(|i| i.number).collect();
        n.sort_unstable();
        n
    };
    assert_eq!(numbers(&copied), numbers(&live));
    let _ = std::fs::remove_dir_all(&dir);
}

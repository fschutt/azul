//! The copy read through git: a repository that has none gives an empty one, and a host of no
//! known kind is refused before anything is read.

use azul_forge::{
    cli::ProcessSpawner,
    model::ItemKind,
    provider::{ItemFilter, RepoPath},
    remote_url::{RemoteRef, Scheme},
};

use super::*;

fn remote(host: &str) -> RemoteRef {
    RemoteRef {
        host: host.to_string(),
        segments: vec![String::from("acme"), String::from("payments-api")],
        scheme: Scheme::Https,
    }
}

fn reader() -> GitCopy {
    GitCopy::new(Arc::new(ProcessSpawner::default()))
}

#[test]
fn a_repository_with_no_copy_reads_as_an_empty_one() {
    let dir = std::env::temp_dir().join(format!("azforge-copy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let made = std::process::Command::new("git").arg("init").arg("-q").arg(&dir).status().expect("git runs");
    assert!(made.success());
    let folder = dir.to_string_lossy().into_owned();
    let mut opened = reader().open(&remote("github.com"), &folder, None).expect("an empty copy");
    assert_eq!(opened.drained_ms, None, "never read from the host");
    let page = opened
        .provider
        .items(&RepoPath::new("acme", "payments-api"), ItemKind::Issue, &ItemFilter::default(), 1)
        .expect("a list");
    assert!(page.items.is_empty());
}

#[test]
fn a_host_of_no_known_kind_is_refused_unless_an_answer_named_its_kind() {
    let error = reader().open(&remote("git.corp.example"), "/nowhere", None).expect_err("no kind");
    assert!(matches!(error, ForgeError::Limit(_)), "{error:?}");
}

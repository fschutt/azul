use std::{collections::BTreeMap, path::Path, sync::Arc};

use super::{
    gather::{self, Env},
    source::Part,
    source_domains::NoExpiry,
    source_other::{NoPages, NoRunners, NoStorage, NoWatch},
    testkit::{Ports, Server, NOW},
};
use crate::{
    admin_model::{self, Workspace},
    dns::StaticDns,
    server_orders::watch::Asks,
    ssh_keys::KeyRef,
};

fn env(workspace: &Workspace) -> Env {
    let asks: Arc<dyn Asks> = Arc::new(Server::down());
    Env {
        servers: gather::reachable(workspace, Path::new("/h")).into_iter().map(|(id, _)| (id, asks.clone())).collect(),
        reach: Arc::new(Ports(vec![25])),
        dns: Arc::new(StaticDns::new()),
        expiry: Arc::new(NoExpiry),
        pages: Arc::new(NoPages),
        runners: Arc::new(NoRunners),
        watch: Arc::new(NoWatch),
        storage: Arc::new(NoStorage),
    }
}

fn ids(workspace: &Workspace) -> Vec<String> {
    gather::sources(workspace, &env(workspace)).iter().map(|s| s.id()).collect()
}

fn with_key(mut workspace: Workspace) -> Workspace {
    let id = workspace.servers[0].id.clone();
    workspace.server_mut(&id).unwrap().key = Some(KeyRef {
        label: "one".to_string(),
        path: "/keys/one".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    workspace
}

#[test]
fn a_server_without_a_key_is_not_asked_and_no_zero_is_written_for_it() {
    let found = ids(&admin_model::sample());
    assert!(!found.iter().any(|id| id.starts_with("server:") || id.starts_with("mail:") || id.starts_with("drive:")), "{found:?}");
    for part in ["domains", "pages", "runners", "watch", "storage", "workspace"] {
        assert!(found.iter().any(|id| id == part), "{part} is looked at without a server: {found:?}");
    }
}

#[test]
fn a_mail_server_with_its_key_and_its_confirmed_code_is_looked_at_three_ways() {
    let workspace = with_key(admin_model::sample());
    let id = workspace.servers[0].id.clone();
    let found = ids(&workspace);
    for part in ["server", "mail", "drive"] {
        assert!(found.contains(&format!("{part}:{id}")), "{part}: {found:?}");
    }
}

#[test]
fn a_server_whose_code_was_not_confirmed_is_not_asked() {
    let mut workspace = with_key(admin_model::sample());
    let id = workspace.servers[0].id.clone();
    workspace.server_mut(&id).unwrap().host_key = None;
    assert!(!ids(&workspace).iter().any(|s| s.starts_with("server:")));
    assert!(gather::reachable(&workspace, Path::new("/h")).is_empty());
}

#[test]
fn the_mail_of_a_server_is_for_the_domain_of_the_setup_or_else_the_first_one_that_names_it() {
    let workspace = admin_model::sample();
    let id = workspace.servers[0].id.clone();
    assert_eq!(gather::mail_domain(&workspace, &id).as_deref(), Some("example.org"));
    let mut loose = workspace.clone();
    loose.onboarding.server = None;
    assert_eq!(gather::mail_domain(&loose, &id).as_deref(), Some("example.org"));
    assert_eq!(gather::mail_domain(&Workspace::default(), "x"), None);
}

#[test]
fn a_source_is_due_when_its_cadence_is_over_and_the_slow_parts_wait_five_minutes() {
    let sources = gather::sources(&admin_model::sample(), &env(&admin_model::sample()));
    let mut last: BTreeMap<String, u64> = BTreeMap::new();
    assert_eq!(gather::due(sources.clone(), &last, NOW, 60).len(), sources.len(), "never looked at: all are due");
    for source in &sources {
        last.insert(source.id(), NOW - 61);
    }
    let due = gather::due(sources.clone(), &last, NOW, 60);
    assert!(due.iter().all(|s| !matches!(s.part(), Part::Domains | Part::Storage | Part::Pages)), "the slow parts are not due after 61 s");
    assert!(due.iter().any(|s| s.part() == Part::Runners));
    for source in &sources {
        last.insert(source.id(), NOW - 301);
    }
    assert_eq!(gather::due(sources.clone(), &last, NOW, 60).len(), sources.len());
    for source in &sources {
        last.insert(source.id(), NOW - 30);
    }
    assert!(gather::due(sources, &last, NOW, 60).is_empty());
}

#[test]
fn the_cadence_never_goes_below_the_base_step_of_the_settings() {
    assert_eq!(gather::cadence(Part::Servers, 60), 60);
    assert_eq!(gather::cadence(Part::Domains, 60), 300);
    assert_eq!(gather::cadence(Part::Pages, 60), 300, "the numbers of a page come in steps of five minutes");
    assert_eq!(gather::cadence(Part::Domains, 900), 900);
}

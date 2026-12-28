use std::sync::Arc;

use azworkspace_core::{
    admin_model::sample,
    limits::Limits,
    ssh_keys::KeyRef,
    upgrade::{RefreshState, ServerFacts, Version},
};

use super::*;
use crate::{
    ws::{Services, Ws},
    ws_actions::{reduce, versions_due, Effect, HEALTH_EVERY_SECS},
    ws_fakes::{Offline, UnreachableSsh, SAMPLE_NEWEST},
    ws_jobs::{self, WsJob},
    ws_nav::Section,
    ws_servers::ServerTab,
};

/// The sample workspace with the key of its server.
fn window() -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None);
    ws.workspace.servers[0].key = Some(KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    ws
}

/// A press of a button with the work done at once, as the worker would.
fn press(ws: &mut Ws, act: Act) -> Vec<String> {
    let jobs: Vec<WsJob> = reduce(ws, act).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    let names = jobs.iter().map(|job| job.name().to_string()).collect();
    for job in jobs {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        ws_jobs::apply(ws, answer);
    }
    names
}

#[test]
fn a_look_reads_the_server_and_asks_for_the_newest_version() {
    let mut ws = window();
    assert_eq!(press(&mut ws, Act::LookVersions), vec!["releases", "facts"]);
    let look = ws.versions.first().expect("a look at the server");
    let facts = look.facts.as_ref().expect("the server answered");
    assert_eq!(facts.stalwart, Some(Version { major: 1, minor: 2, patch: 4 }));
    assert_eq!(facts.updates, Some(12));
    assert!(facts.restart_needed);
    let newest = ws.releases.cache.as_ref().and_then(|c| c.newest.as_ref()).expect("the newest version");
    assert_eq!(newest.tag, SAMPLE_NEWEST);
    assert!(newest.notes_first, "the sample notes have the heading to read first");
    assert_eq!(ws.releases.last, Some(RefreshState::Fresh));
}

#[test]
fn a_second_look_with_the_tag_of_the_list_is_not_modified_and_costs_nothing() {
    let mut ws = window();
    press(&mut ws, Act::LookVersions);
    press(&mut ws, Act::LookVersions);
    assert_eq!(ws.releases.last, Some(RefreshState::Unchanged));
    assert!(ws.releases.cache.as_ref().and_then(|c| c.newest.as_ref()).is_some());
    assert_eq!(ws.versions.len(), 1, "one look per server");
}

#[test]
fn being_offline_keeps_the_last_answer_and_is_no_error() {
    let mut ws = window();
    press(&mut ws, Act::LookVersions);
    let before = ws.releases.cache.clone();
    ws.services.http = Arc::new(Offline);
    press(&mut ws, Act::LookVersions);
    assert!(matches!(ws.releases.last, Some(RefreshState::Offline(_))));
    assert_eq!(ws.releases.cache, before);
    assert!(ws.notice.is_none(), "nothing is shown as an error");
}

#[test]
fn a_server_without_its_key_is_not_looked_at_and_the_page_says_so() {
    let mut ws = window();
    ws.workspace.servers[0].key = None;
    assert_eq!(press(&mut ws, Act::LookVersions), vec!["releases"]);
    assert!(ws.versions.is_empty());
    assert!(ws_jobs::facts_job(&ws, &ws.workspace.servers[0].id.clone()).is_none());
}

#[test]
fn a_server_that_cannot_be_reached_is_a_calm_line_with_its_reason() {
    let mut ws = window();
    let id = ws.workspace.servers[0].id.clone();
    let job = ws_jobs::facts_job(&ws, &id).expect("a job");
    let WsJob::Facts { target, domain, mut services, .. } = job else { panic!("a facts job") };
    services.ssh = Arc::new(UnreachableSsh);
    let answer = ws_jobs::run(WsJob::Facts { server: id.clone(), target, domain, services }, &ws.limits);
    ws_jobs::apply(&mut ws, answer);
    assert!(ws.versions[0].facts.is_err());
}

#[test]
fn the_programs_are_looked_at_when_their_tab_opens_and_then_every_six_hours_and_no_sooner_than_fifteen_minutes_after_a_failed_try() {
    let mut ws = window();
    ws.services.sample_dns = None;
    let id = ws.workspace.servers[0].id.clone();
    ws.open_section(Section::Servers);
    assert!(!versions_due(&ws, 1_000_000), "not on the list");
    ws.show_server(&id, ServerTab::State);
    assert!(!versions_due(&ws, 1_000_000), "not on another tab");
    ws.show_server(&id, ServerTab::Programs);
    assert!(versions_due(&ws, 1_000_000), "it never looked");
    ws.versions_at = 1_000_000;
    ws.releases.cache = Some(azworkspace_core::upgrade::ReleaseCache { etag: None, checked_at: 1_000_000, newest: None });
    assert!(!versions_due(&ws, 1_000_000 + 6 * 3600 - 1));
    assert!(versions_due(&ws, 1_000_000 + 6 * 3600));
    // a try that failed leaves the answer as old as it was; the page waits a quarter of an hour
    ws.releases.cache = Some(azworkspace_core::upgrade::ReleaseCache { etag: None, checked_at: 1_000, newest: None });
    ws.versions_at = 2_000_000;
    assert!(!versions_due(&ws, 2_000_000 + HEALTH_EVERY_SECS - 1));
    assert!(versions_due(&ws, 2_000_000 + HEALTH_EVERY_SECS));
    ws.running = 1;
    assert!(!versions_due(&ws, 9_000_000), "not while work runs");
}

#[test]
fn a_sample_run_never_looks_by_itself() {
    let mut ws = window();
    let id = ws.workspace.servers[0].id.clone();
    ws.show_server(&id, ServerTab::Programs);
    assert!(!versions_due(&ws, 1_000_000));
}

#[test]
fn the_lines_of_the_certificate_are_told_from_the_lines_of_the_system() {
    let facts = ServerFacts { updates: Some(2), security: Some(0), restart_needed: true, cert_end: Some(1_800_000_000 + 40 * 86_400), ..ServerFacts::default() };
    let refresh = Refresh { cache: azworkspace_core::upgrade::ReleaseCache::default(), state: RefreshState::Offline(Words::new("azworkspace-upgrade-offline")) };
    let full = upgrade::card(&refresh, &Default::default(), Some(&facts), 1_800_000_000, true);
    let (cert, system): (Vec<CardLine>, Vec<CardLine>) = full.system.iter().cloned().partition(is_cert);
    assert_eq!(cert.len(), 2, "the days left and that it renews by itself");
    assert_eq!(system.len(), 2, "the updates and the restart");
    assert!(system.iter().all(|line| !line.words.key.contains(CERT_MARK)));
}

#[test]
fn a_card_is_yellow_for_a_newer_version_and_grey_when_nothing_is_known() {
    let facts = ServerFacts { stalwart: Some(Version { major: 1, minor: 2, patch: 4 }), ..ServerFacts::default() };
    let known = Refresh {
        cache: azworkspace_core::upgrade::ReleaseCache {
            etag: None,
            checked_at: 1_800_000_000,
            newest: Some(azworkspace_core::upgrade::Newest {
                tag: "v1.2.5".to_string(),
                version: Version { major: 1, minor: 2, patch: 5 },
                published: Some("2026-12-14".to_string()),
                notes_url: "https://github.com/stalwartlabs/stalwart/releases/tag/v1.2.5".to_string(),
                notes_first: false,
            }),
        },
        state: RefreshState::Fresh,
    };
    // an approved list that names no hole: the newer version alone makes it yellow
    let approved = azworkspace_core::stalwart_approved::Approved { holes: Vec::new(), ..Default::default() };
    assert_eq!(mail_level(&upgrade::card(&known, &approved, Some(&facts), 1_800_000_000, false)), Some(Level::Warn));
    let unknown = Refresh { cache: azworkspace_core::upgrade::ReleaseCache::default(), state: RefreshState::Offline(Words::new("azworkspace-upgrade-offline")) };
    assert_eq!(mail_level(&upgrade::card(&unknown, &approved, Some(&ServerFacts::default()), 1_800_000_000, false)), None, "the version of the server is not known");
    // with its holes known the card says so, whatever the web answers
    let full = upgrade::card(&unknown, &Default::default(), Some(&facts), 1_800_000_000, false);
    assert!(full.security.is_some() && mail_level(&full) == full.security.as_ref().map(|line| line.level));
}

#[test]
fn the_last_answer_of_an_earlier_run_is_read_back_and_a_bad_file_is_left_out() {
    let dir = std::env::temp_dir().join(format!("azworkspace-releases-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    assert_eq!(crate::ws::load_releases(&dir), None, "no file, no answer");
    let file = dir.join(crate::ws::RELEASES_FILE);
    let good = r#"{"etag":"\"a\"","checked_at":1800000000,"newest":{"tag":"v1.2.5","version":{"major":1,"minor":2,"patch":5},"published":"2026-12-14","notes_url":"https://github.com/stalwartlabs/stalwart/releases/tag/v1.2.5","notes_first":false}}"#;
    std::fs::write(&file, good).expect("a file");
    assert_eq!(crate::ws::load_releases(&dir).map(|c| c.checked_at), Some(1_800_000_000));
    std::fs::write(&file, good.replace("https://github.com/", "https://evil.example/")).expect("a file");
    assert_eq!(crate::ws::load_releases(&dir), None, "a link anywhere but GitHub is left out");
    std::fs::write(&file, "{ not json").expect("a file");
    assert_eq!(crate::ws::load_releases(&dir), None);
    std::fs::write(&file, vec![b' '; 70 * 1024]).expect("a file");
    assert_eq!(crate::ws::load_releases(&dir), None, "a file that is too big is not read");
    std::fs::remove_dir_all(&dir).expect("the test folder goes");
}

#[test]
fn a_server_with_known_holes_is_a_line_of_the_overview_that_opens_its_programs() {
    use azworkspace_core::admin_model::{NewServer, ServerRole};
    let mut ws = window();
    let first = ws.workspace.servers[0].id.clone();
    let add = |ws: &mut Ws, host: &str| {
        let server = NewServer { name: host.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] };
        ws.workspace.add_server(server, &Limits::default()).expect("a server").id
    };
    let (lower, serious) = (add(&mut ws, "203.0.113.41"), add(&mut ws, "203.0.113.42"));
    let install = |ws: &mut Ws, id: &str, version: &str| ws.workspace.server_mut(id).expect("the server").install.version = Some(format!("stalwart {version}"));
    install(&mut ws, &first, "1.4.0");
    install(&mut ws, &lower, "1.3.1");
    install(&mut ws, &serious, "1.1.1");
    // a version with the lesser holes only
    let mut approved = (*ws.services.approved).clone();
    approved.holes.retain(|hole| hole.severity == azworkspace_core::stalwart_holes::Severity::Lower || hole.fixed_in < Version { major: 1, minor: 3, patch: 2 });
    ws.services.approved = Arc::new(approved);
    let newest_of = |id: &str| newest(&ws, ws.workspace.server(id).expect("the server"));
    assert_eq!((newest_of(&serious), newest_of(&first)), (Newest::No, Newest::Unknown), "nobody looked at the first one");
    let found = lines(&ws);
    assert_eq!(found.iter().map(|l| (l.id.clone(), l.level)).collect::<Vec<_>>(), vec![
        (format!("server:{lower}:security-update"), Level::Warn),
        (format!("server:{serious}:security-update"), Level::Fail),
    ]);
    let _effects = reduce(&mut ws, Act::Fix(format!("server:{serious}:security-update")));
    assert_eq!((ws.section, ws.server_open.as_deref(), ws.shows_programs()), (Section::Servers, Some(serious.as_str()), true));
}

#[test]
fn a_serious_hole_is_told_once_for_each_version() {
    let mut ws = window();
    let id = ws.workspace.servers[0].id.clone();
    let count = |ws: &Ws| ws.outbox.iter().filter(|notice| notice.id == format!("mail-update-{id}")).count();
    ws.workspace.servers[0].install.version = Some("stalwart 1.4.0".to_string());
    tell(&mut ws);
    assert_eq!(count(&ws), 0, "this version has no known hole");
    ws.workspace.servers[0].install.version = Some("stalwart 1.1.1".to_string());
    tell(&mut ws);
    tell(&mut ws);
    assert_eq!(count(&ws), 1);
    ws.workspace.servers[0].install.version = Some("stalwart 1.2.0".to_string());
    tell(&mut ws);
    assert_eq!(count(&ws), 2, "another version with holes is news");
}

#[test]
fn a_look_saves_the_version_that_runs() {
    let mut ws = window();
    ws.workspace.servers[0].install.version = Some("stalwart 1.1.1".to_string());
    press(&mut ws, Act::LookVersions);
    assert_eq!(ws.workspace.servers[0].install.version.as_deref(), Some("stalwart 1.2.4"));
}

#[test]
fn the_app_asks_by_itself_every_few_hours_when_there_is_a_mail_server() {
    use crate::ws_actions::releases_due;
    let mut ws = window();
    ws.services.sample_dns = None;
    ws.workspace.servers[0].install.version = None;
    assert!(!releases_due(&ws, 2_000_000_000), "no mail server");
    ws.workspace.servers[0].install.version = Some("stalwart 1.4.0".to_string());
    assert!(releases_due(&ws, 2_000_000_000));
    ws.releases.asked_at = 2_000_000_000 - 60;
    assert!(!releases_due(&ws, 2_000_000_000), "a try a minute ago");
    ws.releases.asked_at = 0;
    ws.releases.cache = Some(azworkspace_core::upgrade::ReleaseCache { etag: None, checked_at: 2_000_000_000 - 3600, newest: None });
    assert!(!releases_due(&ws, 2_000_000_000), "an answer an hour ago");
    ws.releases.cache = Some(azworkspace_core::upgrade::ReleaseCache { etag: None, checked_at: 2_000_000_000 - 5 * 3600, newest: None });
    assert!(releases_due(&ws, 2_000_000_000));
}

use std::sync::Arc;

use super::*;
use crate::drain::survey;
use crate::github::GithubProvider;
use crate::http::Session;
use crate::limits::MAX_PAGES;
use crate::model::ForgeKind;
use crate::provider::RepoPath;
use crate::standin::StandIn;
use crate::testkit::{api_reply, FakeHasher, MemRepo, MemServer};
use crate::time::parse_iso8601_ms;
use crate::transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind};

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

/// The stand-in, with a way to make some paths fail.
struct Door {
    inner: Arc<StandIn>,
    fail: Vec<(&'static str, u16)>,
}

impl ApiTransport for Door {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        for (path, status) in &self.fail {
            if request.path.contains(path) {
                return Ok(api_reply(*status, &[], "{\"message\":\"nope\"}"));
            }
        }
        self.inner.send(request)
    }
}

fn provider_with(fail: Vec<(&'static str, u16)>) -> GithubProvider {
    let door = Door {
        inner: Arc::new(StandIn::payments_api(now())),
        fail,
    };
    GithubProvider::new(
        Session::new(Box::new(door), ApiRoot::github_com()),
        "github.com",
    )
}

fn provider() -> GithubProvider {
    provider_with(Vec::new())
}

fn ctx() -> DrainContext {
    DrainContext::new(
        ForgeKind::Github,
        "github.com",
        RepoPath::new("acme", "payments-api"),
    )
}

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

#[test]
fn the_links_to_uploads_are_counted_by_the_places_the_hosts_keep_them() {
    assert_eq!(attachment_links(""), 0);
    assert_eq!(attachment_links("no links here, only /usr/files"), 0);
    assert_eq!(
        attachment_links("![a](https://github.com/user-attachments/assets/1) and ![b](https://user-images.githubusercontent.com/2/x.png)"),
        2
    );
    assert_eq!(
        attachment_links("see https://gitlab.example/g/p/uploads/abc/log.txt"),
        1
    );
    assert_eq!(
        attachment_links(
            "https://host/acme/r/files/12/a.zip and https://host/acme/r/files/13/b.zip"
        ),
        2
    );
}

#[test]
fn the_dry_run_agrees_with_the_survey_and_counts_each_kind_by_state() {
    let mut p = provider();
    let run = dry_run(&mut p, &ctx(), MAX_PAGES, now()).expect("dry run");
    let counted = survey(&mut p, &ctx(), MAX_PAGES).expect("survey");
    assert_eq!(run.survey, counted, "one pass gives what the survey gives");
    assert_eq!(run.issues.total, counted.issues);
    assert_eq!(run.changes.total, counted.changes);
    for counts in [run.issues, run.changes] {
        assert_eq!(counts.open + counts.closed + counts.merged, counts.total);
    }
    assert_eq!(run.issues.merged, 0, "an issue is never merged");
    assert!(run.changes.merged > 0 && run.issues.open > 0 && run.issues.closed > 0);
    assert!(run.labels > 0 && run.milestones > 0 && run.people > 0);
    assert_eq!(run.read_at_ms, now());
    assert_eq!(run.estimate, estimate(&run.survey, &run.rate));
    assert!(run.estimate.requests >= run.survey.list_requests);
}

#[test]
fn the_dry_run_adds_up_the_files_of_the_releases() {
    let mut p = provider();
    let run = dry_run(&mut p, &ctx(), MAX_PAGES, now()).expect("dry run");
    assert!(run.releases > 0);
    assert_eq!(
        run.release_files, 2,
        "the stand-in's newest release has two files"
    );
    assert_eq!(run.release_bytes, 8_421_377 + 1_200);
}

#[test]
fn a_list_the_host_refuses_is_the_error_and_a_release_list_it_refuses_is_only_left_out() {
    let mut p = provider_with(vec![("pulls", 404)]);
    assert_eq!(
        dry_run(&mut p, &ctx(), MAX_PAGES, now()).unwrap_err(),
        ForgeError::NotFound
    );
    let mut p = provider_with(vec![("releases", 404)]);
    let run = dry_run(&mut p, &ctx(), MAX_PAGES, now()).expect("the items are read");
    assert_eq!(
        (run.releases, run.release_files, run.release_bytes),
        (0, 0, 0)
    );
    assert!(run.survey.issues > 0);
}

#[test]
fn the_dry_run_says_when_it_stopped_at_the_page_bound() {
    let mut p = provider();
    let run = dry_run(&mut p, &ctx(), 1, now()).expect("dry run");
    assert!(run.survey.list_requests >= 2, "one page of each kind");
    assert!(run.notes.0.len() <= 1);
}

#[test]
fn a_copy_writes_the_packs_the_people_and_the_state() {
    let mut p = provider();
    let mut st = store();
    let out = copy(
        &mut p,
        &ctx(),
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        1_000,
    )
    .expect("copy");
    let counted = survey(&mut p, &ctx(), MAX_PAGES).expect("survey");
    assert_eq!(out.items() as u64, counted.issues + counted.changes);
    assert!(out.created() > 0);
    assert_eq!(out.failed(), 0);
    assert!(out.stopped().is_none());
    assert_eq!(
        out.packs().len(),
        out.written.written,
        "every pack is a file in a shard"
    );
    assert!(out.people_written > 0);

    let book = st.identities(&hasher()).expect("identities");
    assert!(out
        .run
        .issues
        .people
        .iter()
        .all(|person| book.get(&person.id).is_some()));

    let key = source_key(&ctx());
    let saved = st
        .load_source_state(&key, &hasher())
        .expect("state")
        .state
        .expect("saved");
    assert_eq!(saved, out.state);
    assert_eq!(saved.at_ms, 1_000);
    assert!(saved.issues.watermark.is_some() && saved.changes.watermark.is_some());

    let loaded = st
        .load(&hasher(), &[ShardKind::Issues, ShardKind::Pulls])
        .expect("load");
    assert!(loaded.skipped.is_empty());
}

#[test]
fn a_second_copy_with_nothing_new_writes_no_pack() {
    let mut p = provider();
    let mut st = store();
    let first = copy(
        &mut p,
        &ctx(),
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        1_000,
    )
    .expect("copy");
    let loaded = st
        .load(&hasher(), &[ShardKind::Issues, ShardKind::Pulls])
        .expect("load")
        .set;
    let second = copy(
        &mut p,
        &ctx(),
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        2_000,
    )
    .expect("copy");
    assert_eq!(second.created(), 0);
    assert!(second.packs().is_empty());
    assert_eq!(second.written.written, 0);
    assert!(
        second.items() < first.items(),
        "the state said these were done"
    );
    let after = st
        .load(&hasher(), &[ShardKind::Issues, ShardKind::Pulls])
        .expect("load")
        .set;
    assert_eq!(after, loaded);
    let key = source_key(&ctx());
    assert_eq!(
        st.load_source_state(&key, &hasher())
            .unwrap()
            .state
            .unwrap()
            .at_ms,
        2_000
    );
}

#[test]
fn two_devices_that_copy_apart_hold_the_same_packs() {
    let (mut a, mut b) = (store(), store());
    copy(
        &mut provider(),
        &ctx(),
        &mut a,
        &hasher(),
        &DrainOptions::default(),
        1_000,
    )
    .expect("a");
    copy(
        &mut provider(),
        &ctx(),
        &mut b,
        &hasher(),
        &DrainOptions::default(),
        9_000,
    )
    .expect("b");
    let kinds = [ShardKind::Issues, ShardKind::Pulls];
    let (set_a, set_b) = (
        a.load(&hasher(), &kinds).unwrap().set,
        b.load(&hasher(), &kinds).unwrap().set,
    );
    assert_eq!(set_a, set_b);
}

#[test]
fn a_copy_that_a_rate_limit_stopped_keeps_what_it_made_and_the_next_one_goes_on() {
    let mut limited = provider_with(vec![("pulls/427", 429)]);
    let mut st = store();
    let first = copy(
        &mut limited,
        &ctx(),
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        1_000,
    )
    .expect("copy");
    assert!(matches!(
        first.stopped(),
        Some(ForgeError::RateLimited { .. })
    ));
    assert!(
        first.state.changes.resume.is_some(),
        "a place to start again"
    );
    assert!(
        first.written.written > 0,
        "the packs made before the stop are kept"
    );

    let mut healthy = provider();
    let second = copy(
        &mut healthy,
        &ctx(),
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        2_000,
    )
    .expect("copy");
    assert!(second.stopped().is_none());
    assert!(second.state.changes.resume.is_none());
    assert!(second.state.changes.watermark.is_some());
}

#[test]
fn a_source_with_no_plain_name_is_refused_before_the_forge_is_read() {
    let mut p = provider();
    let odd = DrainContext::new(
        ForgeKind::Gitlab,
        "gitlab.com",
        RepoPath::new("group/su b", "p"),
    );
    let mut st = store();
    let err = copy(
        &mut p,
        &odd,
        &mut st,
        &hasher(),
        &DrainOptions::default(),
        1,
    )
    .unwrap_err();
    assert!(matches!(err, StoreError::Limit(_)), "{err:?}");
}

#[test]
fn copies_to_a_repository_that_syncs_reach_the_other_clone() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    let mut b = ShardStore::new(MemRepo::with_remote(&server));
    copy(
        &mut provider(),
        &ctx(),
        &mut a,
        &hasher(),
        &DrainOptions::default(),
        1_000,
    )
    .expect("copy");
    a.sync("origin").expect("push");
    b.sync("origin").expect("fetch");
    let kinds = [ShardKind::Issues, ShardKind::Pulls];
    assert_eq!(
        a.load(&hasher(), &kinds).unwrap().set,
        b.load(&hasher(), &kinds).unwrap().set
    );
    let state = b
        .load_source_state(&source_key(&ctx()), &hasher())
        .unwrap()
        .state;
    assert!(
        state.is_some(),
        "the second clone knows where the first stopped"
    );
}

use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    hasher::CryptoHasher,
    http::Session,
    standin::StandIn,
    testkit::{api_reply, MemRepo},
    time::parse_iso8601_ms,
    transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind},
};

use super::*;
use crate::l10n::in_english;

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

fn view() -> MigrateView {
    MigrateView::new(
        Source::Public {
            host: String::from("github.com"),
            quota: None,
        },
        ForgeKind::Github,
        "github.com",
        "acme-dev",
        RepoPath::new("acme", "payments-api"),
    )
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

#[test]
fn the_steps_come_in_order_and_each_has_its_own_name() {
    assert_eq!(MigrateStep::default(), MigrateStep::Source);
    assert_eq!(
        MigrateStep::ALL,
        [
            MigrateStep::Source,
            MigrateStep::Check,
            MigrateStep::Copy,
            MigrateStep::CutOver
        ]
    );
    let mut keys: Vec<&str> = MigrateStep::ALL.iter().map(|s| s.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 4);
}

#[test]
fn a_size_reads_in_the_unit_that_fits() {
    assert_eq!(size_text(0), "0 B");
    assert_eq!(size_text(1023), "1023 B");
    assert_eq!(size_text(1024), "1.0 KB");
    assert_eq!(size_text(1536), "1.5 KB");
    assert_eq!(size_text(8_421_377), "8.0 MB");
    assert_eq!(size_text(3 * 512 * 1024 * 1024), "1.5 GB");
    assert!(
        size_text(u64::MAX).ends_with(" GB"),
        "no unit past the gigabyte, no crash"
    );
}

#[test]
fn a_time_reads_in_minutes_then_in_hours_rounded_up() {
    let _words = in_english();
    assert_eq!(time_text(0), "1 min");
    assert_eq!(time_text(1), "1 min");
    assert_eq!(time_text(60), "1 min");
    assert_eq!(time_text(61), "2 min");
    assert_eq!(time_text(90 * 60), "90 min");
    assert_eq!(time_text(90 * 60 + 1), "2 h");
    assert_eq!(time_text(5 * 3600), "5 h");
    assert!(!time_text(u64::MAX).is_empty());
}

#[test]
fn a_page_that_has_read_nothing_has_no_numbers() {
    let v = view();
    assert_eq!(
        (v.step, v.dry.is_none(), v.copied.is_none()),
        (MigrateStep::Source, true, true)
    );
    assert!(v.error.is_none() && v.store_failed.is_none());
}

#[test]
fn the_check_reads_the_lists_and_moves_to_the_check_step() {
    let mut v = view();
    v.check(&mut provider_with(Vec::new()), now());
    assert_eq!(v.step, MigrateStep::Check);
    assert!(v.error.is_none(), "{:?}", v.error);
    let dry = v.dry.as_ref().expect("the dry run");
    assert!(dry.survey.issues > 0 && dry.survey.changes > 0);
    assert_eq!(dry.read_at_ms, now());
    assert!(v.copied.is_none(), "a check writes nothing");
}

#[test]
fn a_check_that_the_host_refuses_is_the_pages_error_and_no_numbers() {
    let mut v = view();
    v.check(&mut provider_with(vec![("pulls", 404)]), now());
    assert_eq!(v.step, MigrateStep::Check);
    assert!(v.dry.is_none());
    assert_eq!(v.error, Some(ForgeError::NotFound));
    // Asking again after the host answers clears the error.
    v.check(&mut provider_with(Vec::new()), now());
    assert!(v.error.is_none() && v.dry.is_some());
}

#[test]
fn a_copy_reports_what_it_did_and_a_second_copy_adds_nothing() {
    let mut v = view();
    let mut st = store();
    v.run_copy(
        &mut provider_with(Vec::new()),
        &mut st,
        &CryptoHasher,
        now(),
    );
    assert_eq!(v.step, MigrateStep::Copy);
    assert!(v.error.is_none() && v.store_failed.is_none());
    let first = v.copied.clone().expect("the summary");
    assert!(first.items > 0 && first.created > 0 && first.written > 0 && first.people > 0);
    assert_eq!(
        (first.failed_total, first.stopped.clone(), first.at_ms),
        (0, None, now())
    );

    v.run_copy(
        &mut provider_with(Vec::new()),
        &mut st,
        &CryptoHasher,
        now() + 1_000,
    );
    let second = v.copied.clone().expect("the summary");
    assert_eq!(
        (second.created, second.written),
        (0, 0),
        "nothing new, nothing written"
    );
    assert_eq!(second.at_ms, now() + 1_000);
}

#[test]
fn an_item_that_fails_is_listed_and_does_not_stop_the_copy() {
    let mut v = view();
    v.run_copy(
        &mut provider_with(vec![("pulls/427", 404)]),
        &mut store(),
        &CryptoHasher,
        now(),
    );
    let done = v.copied.expect("the summary");
    assert!(done.stopped.is_none());
    assert!(done.failed_total >= 1);
    assert_eq!(done.failed.len(), done.failed_total.min(MAX_FAILED_SHOWN));
    assert!(done
        .failed
        .iter()
        .all(|(key, code)| key.contains("427") && !code.is_empty()));
    assert!(done.items > 0, "the other items were copied");
}

#[test]
fn a_rate_limit_stops_the_copy_with_its_error_and_the_next_copy_goes_on() {
    let mut v = view();
    let mut st = store();
    v.run_copy(
        &mut provider_with(vec![("pulls/427", 429)]),
        &mut st,
        &CryptoHasher,
        now(),
    );
    let stopped = v.copied.clone().expect("the summary");
    assert!(matches!(
        stopped.stopped,
        Some(ForgeError::RateLimited { .. })
    ));
    assert_eq!(v.error, stopped.stopped, "the page shows why it stopped");

    v.run_copy(
        &mut provider_with(Vec::new()),
        &mut st,
        &CryptoHasher,
        now() + 5_000,
    );
    assert!(v.error.is_none());
    assert!(v.copied.expect("the summary").stopped.is_none());
}

#[test]
fn the_list_of_failures_is_cut_to_its_bound_and_counted() {
    use azul_forge::drain::{DrainReport, Failure, RepoDrain};
    use azul_forge::migrate::CopyOutcome;
    use azul_forge::sources::SourceState;
    use azul_forge::store::AppendReport;
    let failure = |n: u64| Failure {
        number: n,
        key: format!("acme/payments-api#{n}"),
        code: "not-found",
    };
    let many: Vec<Failure> = (0..MAX_FAILED_SHOWN as u64 + 7).map(failure).collect();
    let outcome = CopyOutcome {
        run: RepoDrain {
            issues: DrainReport {
                failed: many,
                ..DrainReport::default()
            },
            changes: DrainReport::default(),
        },
        written: AppendReport::default(),
        people_written: 0,
        state: SourceState {
            issues: Default::default(),
            changes: Default::default(),
            at_ms: 0,
        },
    };
    let summary = CopySummary::of(&outcome, 5);
    assert_eq!(summary.failed.len(), MAX_FAILED_SHOWN);
    assert_eq!(summary.failed_total, MAX_FAILED_SHOWN + 7);
    assert_eq!(summary.at_ms, 5);
}

#[test]
fn a_failure_code_has_a_sentence_when_the_forge_has_one_and_shows_itself_when_not() {
    let _words = in_english();
    assert_eq!(why("not-found"), error_text(&ForgeError::NotFound));
    assert_eq!(why("hash-unknown"), "hash-unknown");
}

#[test]
fn the_price_of_a_request_count_reads_in_the_singular_too() {
    let _words = in_english();
    assert_eq!(requests(1), "1 request");
    assert_eq!(requests(56), "56 requests");
}

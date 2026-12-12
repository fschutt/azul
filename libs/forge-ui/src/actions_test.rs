use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
    model::User,
    standin::StandIn,
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;
use crate::l10n::in_english;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn provider() -> GithubProvider {
    let standin = Arc::new(StandIn::payments_api(now()));
    GithubProvider::new(Session::new(Box::new(standin), ApiRoot::github_com()), "github.com")
}

fn ask() -> ActionsRequest {
    ActionsRequest {
        repo: RepoPath::new("acme", "payments-api"),
        branch: None,
        run: None,
        job: None,
        source: Source::Public { host: String::from("github.com"), quota: None },
        now_ms: now(),
    }
}

fn job(id: &str, state: CheckState) -> Job {
    Job { id: id.to_string(), name: format!("job {id}"), state, ..Job::default() }
}

#[test]
fn the_durations_of_the_picture() {
    assert_eq!(duration_text(102), "1m 42s");
    assert_eq!(duration_text(190), "3m 10s");
    assert_eq!(duration_text(185), "3m 05s");
    assert_eq!(duration_text(48), "48s");
    assert_eq!(duration_text(21), "21s");
    assert_eq!(duration_text(0), "0s");
    assert_eq!(duration_text(60), "1m 00s");
    assert_eq!(duration_text(3_600), "60m 00s");
    assert_eq!(duration_text(-5), "0s", "a clock that went backwards is no negative time");
}

#[test]
fn a_job_has_a_duration_only_when_it_has_both_times() {
    let mut j = job("1", CheckState::Success);
    assert_eq!(job_duration(&j), None);
    j.started_at = Some(1_000);
    assert_eq!(job_duration(&j), None);
    j.completed_at = Some(1_000 + 102_000);
    assert_eq!(job_duration(&j).as_deref(), Some("1m 42s"));
}

#[test]
fn the_job_to_open_is_the_first_failure_else_the_first() {
    let jobs = [job("a", CheckState::Success), job("b", CheckState::Failure), job("c", CheckState::Failure)];
    assert_eq!(default_job(&jobs).map(|j| j.id.as_str()), Some("b"));
    assert_eq!(default_job(&jobs[..1]).map(|j| j.id.as_str()), Some("a"));
    assert_eq!(default_job(&[job("t", CheckState::TimedOut), job("f", CheckState::Failure)]).map(|j| j.id.as_str()), Some("t"));
    assert!(default_job(&[]).is_none());
}

#[test]
fn every_state_has_an_icon_a_colour_and_a_word() {
    let _words = in_english();
    let all = [
        CheckState::Queued, CheckState::InProgress, CheckState::Success, CheckState::Failure, CheckState::Neutral,
        CheckState::Skipped, CheckState::Cancelled, CheckState::TimedOut, CheckState::ActionRequired,
    ];
    for state in all {
        let (icon, color) = state_icon(state);
        assert!(icons::ALL.contains(&icon) && color.starts_with('#'), "{state:?}");
        assert!(!t(state_key(state)).is_empty());
    }
    assert_eq!(t(state_key(CheckState::Failure)), "Failed");
    assert_eq!(state_icon(CheckState::Queued), state_icon(CheckState::InProgress));
}

#[test]
fn the_subline_of_a_run() {
    let _words = in_english();
    let run = Run {
        name: String::from("CI"),
        number: Some(1893),
        actor: Some(User { login: String::from("tom-r"), ..User::default() }),
        created_at: now() - 12 * 60_000,
        ..Run::default()
    };
    assert_eq!(run_subline(&run, now()), "CI #1893 - tom-r, 12 minutes ago");
    let bare = Run { name: String::from("Release"), created_at: now(), ..Run::default() };
    assert_eq!(run_subline(&bare, now()), "Release - someone, just now");
}

#[test]
fn the_runs_of_the_pictures_open_the_newest_with_its_failing_job_and_its_log() {
    let view = load_actions(&mut provider(), &ask());
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.runs.len(), 5);
    assert_eq!(view.run.as_deref(), Some("9893"));
    assert_eq!(view.jobs.len(), 5);
    assert_eq!(view.job.as_deref(), Some("98931"), "the failing job, not the first");
    let LogState::Loaded(log) = &view.log else {
        panic!("{:?}", view.log);
    };
    assert!(log.has_error());
    assert!(log.lines.iter().any(|l| l.text.contains("delay 41s exceeds cap 30s")));
    assert!(!view.active());
    assert_eq!(view.refresh_secs(), 60);
}

#[test]
fn another_run_and_another_job_can_be_asked_for() {
    let mut request = ask();
    request.run = Some(String::from("9892"));
    request.job = Some(String::from("98920"));
    let view = load_actions(&mut provider(), &request);
    assert_eq!(view.run.as_deref(), Some("9892"));
    assert_eq!(view.job.as_deref(), Some("98920"));
    let LogState::Loaded(log) = &view.log else {
        panic!("{:?}", view.log);
    };
    assert!(!log.has_error(), "a passing run has no error line");
}

#[test]
fn a_run_or_job_that_is_not_in_the_list_falls_back_to_the_default() {
    let mut request = ask();
    request.run = Some(String::from("1"));
    request.job = Some(String::from("2"));
    let view = load_actions(&mut provider(), &request);
    assert_eq!(view.run.as_deref(), Some("9893"));
    assert_eq!(view.job.as_deref(), Some("98931"));
}

#[test]
fn a_branch_with_no_runs_is_an_empty_list_with_nothing_selected() {
    let mut request = ask();
    request.branch = Some(String::from("no-such-branch"));
    let view = load_actions(&mut provider(), &request);
    assert!(view.error.is_none());
    assert!(view.runs.is_empty() && view.run.is_none() && view.jobs.is_empty() && view.job.is_none());
    assert_eq!(view.log, LogState::None);
}

#[test]
fn a_missing_repository_is_the_whole_answer() {
    let mut request = ask();
    request.repo = RepoPath::new("acme", "nope");
    let view = load_actions(&mut provider(), &request);
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert!(view.runs.is_empty());
}

#[test]
fn the_strip_of_a_live_tab_gets_the_time() {
    let mut request = ask();
    request.source = Source::Live {
        host: String::from("github.com"),
        login: String::from("acme-dev"),
        via_cli: false,
        loaded_ms: 0,
        quota: None,
    };
    let view = load_actions(&mut provider(), &request);
    assert!(matches!(view.source, Source::Live { loaded_ms, .. } if loaded_ms == now()));
}

#[test]
fn a_run_that_is_going_makes_the_tab_ask_sooner() {
    let mut view = load_actions(&mut provider(), &ask());
    view.runs[1].state = CheckState::InProgress;
    assert!(view.active());
    assert_eq!(view.refresh_secs(), 15);
}

#[test]
fn the_next_page_of_runs_is_added_without_a_repeat() {
    let mut view = load_actions(&mut provider(), &ask());
    let again = view.runs[..2].to_vec();
    view.append(again, Some(3));
    assert_eq!(view.runs.len(), 5);
    assert_eq!(view.next_page, Some(3));
    view.append(vec![Run { id: String::from("9000"), ..Run::default() }], None);
    assert_eq!(view.runs.len(), 6);
    assert_eq!(view.next_page, None);
}

#[test]
fn a_fold_flips_and_flips_back() {
    let mut view = load_actions(&mut provider(), &ask());
    view.toggle(3);
    assert_eq!(view.toggled, vec![3]);
    view.toggle(3);
    assert!(view.toggled.is_empty());
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    for icon in icons::ALL {
        assert!(names.contains(&icon), "{icon} is no Material icon");
    }
}

#[test]
fn the_source_draws_icons_from_the_icons_module() {
    let source = include_str!("actions.rs");
    let code = source.split("#[cfg(test)]").next().unwrap_or(source);
    assert!(!code.contains("create_icon(AzString::from(\""), "draw an icon of the icons module");
}

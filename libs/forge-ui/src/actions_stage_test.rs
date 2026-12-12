//! The jobs of a run under their stages (GitLab names them; GitHub does not).

use std::sync::Arc;

use azul_forge::{
    gitlab::GitlabProvider,
    http::Session,
    standin::{GitlabStandIn, GITLAB_HOST},
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn staged(id: &str, stage: Option<&str>) -> Job {
    Job {
        id: id.to_string(),
        name: format!("job {id}"),
        state: CheckState::Success,
        stage: stage.map(str::to_string),
        ..Job::default()
    }
}

fn ids<'a>(members: &[&'a Job]) -> Vec<&'a str> {
    members.iter().map(|j| j.id.as_str()).collect()
}

#[test]
fn stages_come_in_the_order_they_first_show_and_keep_their_jobs_in_order() {
    let jobs = vec![
        staged("1", Some("build")),
        staged("2", Some("test")),
        staged("3", Some("test")),
        staged("4", Some("deploy")),
        staged("5", Some("test")),
    ];
    let groups = job_groups(&jobs);
    let names: Vec<Option<&str>> = groups.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, vec![Some("build"), Some("test"), Some("deploy")]);
    assert_eq!(ids(&groups[0].1), vec!["1"]);
    assert_eq!(ids(&groups[1].1), vec!["2", "3", "5"]);
    assert_eq!(ids(&groups[2].1), vec!["4"]);
}

#[test]
fn jobs_with_no_stage_are_one_group_without_a_name() {
    let jobs = vec![staged("1", None), staged("2", None), staged("3", Some(""))];
    let groups = job_groups(&jobs);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, None);
    assert_eq!(ids(&groups[0].1), vec!["1", "2", "3"]);
}

#[test]
fn no_jobs_are_no_groups() {
    assert!(job_groups(&[]).is_empty());
}

#[test]
fn the_jobs_of_a_gitlab_pipeline_group_under_their_stages() {
    let stand = Arc::new(GitlabStandIn::payments_api(now()));
    let root = ApiRoot::gitlab(GITLAB_HOST).expect("host");
    let mut provider = GitlabProvider::new(Session::new(Box::new(stand), root), GITLAB_HOST);
    let request = ActionsRequest {
        repo: RepoPath::new("acme", "payments-api"),
        branch: None,
        run: Some(String::from("9893")),
        job: None,
        source: Source::Public { host: GITLAB_HOST.to_string(), quota: None },
        now_ms: now(),
    };
    let view = load_actions(&mut provider, &request);
    assert!(view.error.is_none(), "{:?}", view.error);
    let groups = job_groups(&view.jobs);
    let names: Vec<Option<&str>> = groups.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, vec![Some("build"), Some("test"), Some("lint"), Some("scan")]);
    assert_eq!(groups[1].1.len(), 2);
    assert_eq!(groups.iter().map(|(_, m)| m.len()).sum::<usize>(), view.jobs.len());
}

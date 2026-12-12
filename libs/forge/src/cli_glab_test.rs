//! The CLI door with `glab`: what it is told, how its status is read, how its failures are told.
//! The texts are from glab's documentation as remembered. glab is not installed on the development
//! machine, so none of this is checked against a real one.

use std::sync::Arc;

use super::*;
use crate::testkit::ScriptedSpawner;

const HOST: &str = "gitlab.example";

const STATUS_OK: &str = "gitlab.example\n  \u{2713} Logged in to gitlab.example as fschutt (/home/u/.config/glab-cli/config.yml)\n  \u{2713} Git operations for gitlab.example configured to use ssh protocol.\n  \u{2713} API calls for gitlab.example are made over https protocol\n  \u{2713} REST API Endpoint: https://gitlab.example/api/v4/\n  \u{2713} GraphQL Endpoint: https://gitlab.example/api/graphql/\n  \u{2713} Token found: **************************\n";

const STATUS_REFUSED: &str = "gitlab.example\n  x gitlab.example: API call failed: GET https://gitlab.example/api/v4/user: 401 {message: 401 Unauthorized}\n  \u{2713} Git operations for gitlab.example configured to use ssh protocol.\n  \u{2713} Token found: **************************\n";

fn door(spawner: &Arc<ScriptedSpawner>) -> CliTransport {
    CliTransport::new(CliTool::Glab, HOST, spawner.clone()).expect("a valid host")
}

fn probe_with(
    version: &str,
    status: &str,
    host: &str,
    want: Option<&str>,
) -> Result<CliLogin, DoorProblem> {
    let spawner = ScriptedSpawner::new();
    spawner.push_output(0, version, "");
    spawner.push_output(0, status, "");
    probe(&spawner, CliTool::Glab, "glab", host, want)
}

#[test]
fn glab_status_tells_the_one_login_of_the_host() {
    let accounts = parse_glab_status(STATUS_OK);
    assert_eq!(
        accounts,
        vec![CliAccount {
            host: String::from(HOST),
            login: String::from("fschutt"),
            active: true,
            ok: true,
        }]
    );
}

#[test]
fn glab_status_tells_a_token_the_host_refuses() {
    let accounts = parse_glab_status(STATUS_REFUSED);
    assert_eq!(accounts.len(), 1);
    assert!(!accounts[0].ok);
    assert!(accounts[0].active);
    assert_eq!(accounts[0].host, HOST);
    assert!(accounts[0].login.is_empty());
}

#[test]
fn glab_status_with_no_login_has_no_account() {
    assert!(parse_glab_status("").is_empty());
    assert!(parse_glab_status("gitlab.example\n  x No token provided\n").is_empty());
}

#[test]
fn the_status_text_of_glab_is_read_on_stderr_too() {
    let spawner = ScriptedSpawner::new();
    spawner.push_output(0, "glab 1.50.0 (2025-01-01)\n", "");
    spawner.push_output(0, "", STATUS_OK);
    let login = probe(&spawner, CliTool::Glab, "glab", HOST, None).expect("signed in");
    assert_eq!(login.version, (1, 50, 0));
    assert_eq!(login.active().map(|a| a.login.as_str()), Some("fschutt"));
}

#[test]
fn a_glab_probe_asks_for_the_version_and_the_status_of_the_host() {
    let spawner = ScriptedSpawner::new();
    spawner.push_output(0, "glab 1.50.0\n", "");
    spawner.push_output(0, STATUS_OK, "");
    probe(&spawner, CliTool::Glab, "glab", HOST, None).expect("signed in");
    let jobs = spawner.jobs();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].program, "glab");
    assert_eq!(jobs[0].args, vec!["--version"]);
    assert_eq!(jobs[1].args, vec!["auth", "status", "--hostname", HOST]);
    assert!(jobs[1]
        .env
        .iter()
        .any(|(k, v)| k == "NO_PROMPT" && v == "1"));
}

#[test]
fn a_glab_probe_reports_signed_out_refused_and_another_host() {
    assert_eq!(
        probe_with("glab 1.50.0", "", HOST, None),
        Err(DoorProblem::NotSignedIn)
    );
    assert_eq!(
        probe_with("glab 1.50.0", STATUS_REFUSED, HOST, None),
        Err(DoorProblem::LoginRejected)
    );
    assert_eq!(
        probe_with("glab 1.50.0", STATUS_OK, "gitlab.other.example", None),
        Err(DoorProblem::NotSignedIn)
    );
    assert_eq!(
        probe_with("glab 1.50.0", STATUS_OK, HOST, Some("someone")),
        Err(DoorProblem::WrongAccount {
            active: String::from("fschutt")
        })
    );
    assert!(probe_with("glab 1.50.0", STATUS_OK, HOST, Some("FSCHUTT")).is_ok());
}

#[test]
fn a_get_becomes_glab_api_with_the_host_and_the_encoded_project() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(
        0,
        "HTTP/2.0 200 OK\r\nRatelimit-Limit: 500\r\nRatelimit-Remaining: 499\r\n\r\n[]",
        "",
    );
    let reply = door(&spawner)
        .send(&ApiRequest::get(
            "projects/acme%2Fpayments-api/issues?per_page=100",
        ))
        .expect("a reply");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("ratelimit-remaining"), Some("499"));
    let jobs = spawner.jobs();
    assert_eq!(jobs[0].program, "glab");
    assert_eq!(
        jobs[0].args,
        vec![
            "api",
            "--include",
            "--hostname",
            HOST,
            "-X",
            "GET",
            "projects/acme%2Fpayments-api/issues?per_page=100"
        ]
    );
    assert!(jobs[0].env.iter().any(|(k, _)| k == "NO_COLOR"));
}

#[test]
fn what_glab_says_when_it_cannot_ask_is_a_door_problem() {
    let cases = [
        ("glab: 401 Unauthorized", DoorProblem::LoginRejected),
        (
            "ERROR: unknown flag: --include",
            DoorProblem::TooOld {
                found: String::new(),
            },
        ),
    ];
    for (stderr, want) in cases {
        let spawner = Arc::new(ScriptedSpawner::new());
        spawner.push_output(1, "", stderr);
        match door(&spawner).send(&ApiRequest::get("user")) {
            Err(ForgeError::DoorClosed(problem)) => assert_eq!(problem, want, "{stderr}"),
            other => panic!("{stderr}: {other:?}"),
        }
    }
}

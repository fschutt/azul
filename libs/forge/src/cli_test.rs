//! The CLI door: what a child is told, how `--include` output is read, how a failure is told
//! apart, how `gh auth status` is parsed, and that no token and no shell are involved.

use std::sync::Arc;

use super::*;
use crate::testkit::ScriptedSpawner;

const OK_200: &str = "HTTP/2.0 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nEtag: W/\"abc\"\r\nX-Ratelimit-Remaining: 2884\r\n\r\n{\"login\":\"x\"}";

fn door(spawner: &Arc<ScriptedSpawner>) -> CliTransport {
    CliTransport::new(CliTool::Gh, "github.com", spawner.clone()).expect("a valid host")
}

#[test]
fn a_get_becomes_gh_api_with_the_host_and_the_method() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, OK_200, "");
    let reply = door(&spawner).send(&ApiRequest::get("repos/acme/api").with_header("Accept", "application/vnd.github+json"));
    assert_eq!(reply.as_ref().map(|r| r.status), Ok(200));
    let jobs = spawner.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].program, "gh");
    assert_eq!(
        jobs[0].args,
        vec![
            "api", "--include", "--hostname", "github.com", "-X", "GET", "-H",
            "Accept: application/vnd.github+json", "repos/acme/api"
        ]
    );
    assert!(jobs[0].stdin.is_empty());
}

#[test]
fn the_reply_has_status_headers_and_body() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, OK_200, "");
    let reply = door(&spawner).send(&ApiRequest::get("user")).expect("a reply");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("etag"), Some("W/\"abc\""));
    assert_eq!(reply.header("X-RateLimit-Remaining"), Some("2884"));
    assert_eq!(reply.body, b"{\"login\":\"x\"}".to_vec());
}

#[test]
fn a_body_goes_on_stdin_never_on_the_command_line() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, "HTTP/2.0 201 Created\n\n{}", "");
    let body = b"{\"title\":\"a secret-looking title\"}".to_vec();
    let request = ApiRequest {
        method: ApiMethod::Post,
        path: String::from("repos/acme/api/issues"),
        headers: Vec::new(),
        body: Some(body.clone()),
        size: crate::transport::ReplySize::Document,
    };
    assert_eq!(door(&spawner).send(&request).map(|r| r.status), Ok(201));
    let jobs = spawner.jobs();
    assert_eq!(jobs[0].stdin, body);
    assert!(jobs[0].args.iter().all(|a| !a.contains("secret-looking")));
    let joined = jobs[0].args.join(" ");
    assert!(joined.contains("--input -"), "{joined}");
    assert!(joined.contains("Content-Type: application/json"), "{joined}");
}

#[test]
fn graphql_goes_to_the_graphql_endpoint_of_gh() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, "HTTP/2.0 200 OK\n\n{\"data\":{}}", "");
    let request = ApiRequest::graphql(b"{\"query\":\"{viewer{login}}\"}".to_vec());
    assert!(door(&spawner).send(&request).is_ok());
    let jobs = spawner.jobs();
    assert_eq!(jobs[0].args.last().map(String::as_str), Some("graphql"));
    assert_eq!(jobs[0].stdin, b"{\"query\":\"{viewer{login}}\"}".to_vec());
}

#[test]
fn an_etag_condition_is_passed_through_and_a_304_comes_back() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, "HTTP/2.0 304 Not Modified\nEtag: W/\"abc\"\n\n", "");
    let request = ApiRequest::get("repos/acme/api").with_header("If-None-Match", "W/\"abc\"");
    let reply = door(&spawner).send(&request).expect("a reply");
    assert!(reply.is_not_modified());
    assert!(spawner.jobs()[0].args.contains(&String::from("If-None-Match: W/\"abc\"")));
}

#[test]
fn a_4xx_is_a_reply_with_its_body_even_though_gh_exits_nonzero() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(
        1,
        "HTTP/2.0 404 Not Found\nContent-Type: application/json\n\n{\"message\":\"Not Found\"}",
        "gh: Not Found (HTTP 404)\n",
    );
    let reply = door(&spawner).send(&ApiRequest::get("repos/none/none")).expect("a reply");
    assert_eq!(reply.status, 404);
    assert_eq!(reply.body, b"{\"message\":\"Not Found\"}".to_vec());
}

#[test]
fn every_child_gets_the_no_prompt_environment_and_no_token() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(0, OK_200, "");
    assert!(door(&spawner).send(&ApiRequest::get("user")).is_ok());
    let jobs = spawner.jobs();
    let env = &jobs[0].env;
    let has = |k: &str, v: &str| env.iter().any(|(ek, ev)| ek == k && ev == v);
    assert!(has("GH_PROMPT_DISABLED", "1"));
    assert!(has("GH_NO_UPDATE_NOTIFIER", "1"));
    assert!(has("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"));
    assert!(has("GH_SPINNER_DISABLED", "1"));
    assert!(has("NO_COLOR", "1"));
    for (name, _) in env {
        for banned in ["TOKEN", "PASSWORD", "SECRET"] {
            assert!(!name.contains(banned), "{name}");
        }
    }
}

#[test]
fn a_missing_program_is_a_closed_door_not_a_crash() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push(Err(SpawnError::NotFound));
    assert_eq!(
        door(&spawner).send(&ApiRequest::get("user")),
        Err(ForgeError::DoorClosed(DoorProblem::NotInstalled))
    );
}

#[test]
fn failures_before_a_request_are_told_apart() {
    let cases = [
        ("To get started with GitHub CLI, please run:  gh auth login", DoorProblem::NotSignedIn),
        ("You are not logged into any GitHub hosts.", DoorProblem::NotSignedIn),
        ("gh: Bad credentials (HTTP 401)", DoorProblem::LoginRejected),
        ("unknown flag: --include", DoorProblem::TooOld { found: String::new() }),
        ("cannot prompt: stdin is not a terminal", DoorProblem::WantedInput),
    ];
    for (stderr, expected) in cases {
        let spawner = Arc::new(ScriptedSpawner::new());
        spawner.push_output(1, "", stderr);
        assert_eq!(
            door(&spawner).send(&ApiRequest::get("user")),
            Err(ForgeError::DoorClosed(expected)),
            "{stderr}"
        );
    }
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(1, "", "something else went wrong");
    assert_eq!(
        door(&spawner).send(&ApiRequest::get("user")),
        Err(ForgeError::DoorClosed(DoorProblem::Failed(String::from("something else went wrong"))))
    );
}

#[test]
fn a_long_error_text_is_capped() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push_output(1, "", &"x".repeat(5000));
    let err = door(&spawner).send(&ApiRequest::get("user"));
    match err {
        Err(ForgeError::DoorClosed(DoorProblem::Failed(text))) => assert!(text.len() <= MAX_MESSAGE_LEN),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_timeout_a_cancel_and_an_overflow_are_their_own_errors() {
    let spawner = Arc::new(ScriptedSpawner::new());
    spawner.push(Ok(CliOutput::silent(End::OverTime(Duration::from_secs(1)))));
    assert!(matches!(door(&spawner).send(&ApiRequest::get("user")), Err(ForgeError::Transport(_))));
    spawner.push(Err(SpawnError::Cancelled));
    assert_eq!(door(&spawner).send(&ApiRequest::get("user")), Err(ForgeError::Cancelled));
    spawner.push(Ok(CliOutput::silent(End::TooMuch)));
    assert!(matches!(door(&spawner).send(&ApiRequest::get("user")), Err(ForgeError::Limit(_))));
}

#[test]
fn a_bad_host_or_request_never_starts_a_child() {
    let spawner = Arc::new(ScriptedSpawner::new());
    assert!(CliTransport::new(CliTool::Gh, "evil.com; rm -rf /", spawner.clone()).is_err());
    assert!(door(&spawner).send(&ApiRequest::get("repos/../x")).is_err());
    assert!(door(&spawner).send(&ApiRequest::get("x").with_header("authorization", "t")).is_err());
    assert!(spawner.jobs().is_empty());
}

#[test]
fn parse_include_handles_lf_crlf_and_no_body() {
    let lf = parse_include(b"HTTP/2.0 200 OK\nA: b\n\nbody").expect("lf");
    assert_eq!((lf.status, lf.header("a"), lf.body.as_slice()), (200, Some("b"), b"body".as_slice()));
    let crlf = parse_include(b"HTTP/1.1 201 Created\r\nA: b\r\n\r\nbody").expect("crlf");
    assert_eq!(crlf.status, 201);
    assert_eq!(crlf.body, b"body".to_vec());
    let empty = parse_include(b"HTTP/2.0 204 No Content\nA: b\n").expect("no blank line");
    assert_eq!(empty.status, 204);
    assert!(empty.body.is_empty());
    // A body with a blank line in it stays whole.
    let blank = parse_include(b"HTTP/2.0 200 OK\n\nline1\n\nline2").expect("blank in body");
    assert_eq!(blank.body, b"line1\n\nline2".to_vec());
    // Not an HTTP answer.
    assert!(parse_include(b"gh: something").is_none());
    assert!(parse_include(b"").is_none());
    assert!(parse_include(b"HTTP/2.0 abc\n\n").is_none());
}

#[test]
fn versions_are_read_from_the_first_line() {
    assert_eq!(parse_version("gh version 2.103.3 (2026-10-26)\nhttps://github.com/cli/cli/releases/tag/v2.103.3"), Some((2, 103, 3)));
    assert_eq!(parse_version("glab 1.50.0 (2025-01-01)"), Some((1, 50, 0)));
    assert_eq!(parse_version("gh version 2.40.0-beta.1"), Some((2, 40, 0)));
    assert_eq!(parse_version("nothing"), None);
    assert_eq!(parse_version(""), None);
}

const STATUS_OK: &str = "github.com\n  \u{2713} Logged in to github.com account octo-work (/home/u/.config/gh/hosts.yml)\n  - Active account: true\n  - Git operations protocol: ssh\n  - Token: gho_************************************\n  - Token scopes: 'gist', 'read:org', 'repo'\n  \u{2713} Logged in to github.com account octo-home (keyring)\n  - Active account: false\n";

#[test]
fn gh_status_lists_the_accounts_and_the_active_one() {
    let accounts = parse_gh_status(STATUS_OK);
    assert_eq!(accounts.len(), 2);
    assert_eq!(accounts[0].login, "octo-work");
    assert!(accounts[0].active && accounts[0].ok);
    assert_eq!(accounts[1].login, "octo-home");
    assert!(!accounts[1].active);
    assert_eq!(accounts[0].host, "github.com");
}

#[test]
fn gh_status_tells_a_failed_login() {
    let text = "github.com\n  X Failed to log in to github.com account octo-work (default)\n  - Active account: true\n  - The token in default is invalid.\n";
    let accounts = parse_gh_status(text);
    assert_eq!(accounts.len(), 1);
    assert!(!accounts[0].ok);
    assert!(accounts[0].active);
    assert!(parse_gh_status("You are not logged into any GitHub hosts.").is_empty());
}

fn probe_with(version: &str, status: &str, host: &str, want: Option<&str>) -> Result<CliLogin, DoorProblem> {
    let spawner = ScriptedSpawner::new();
    spawner.push_output(0, version, "");
    spawner.push_output(0, status, "");
    probe(&spawner, CliTool::Gh, "gh", host, want)
}

#[test]
fn a_probe_finds_the_active_account() {
    let login = probe_with("gh version 2.103.3 (2026-10-26)", STATUS_OK, "github.com", None).expect("signed in");
    assert_eq!(login.version, (2, 103, 3));
    assert_eq!(login.active().map(|a| a.login.as_str()), Some("octo-work"));
    assert_eq!(login.accounts.len(), 2);
}

#[test]
fn a_probe_for_a_non_active_account_says_which_one_is_active() {
    let result = probe_with("gh version 2.103.3", STATUS_OK, "github.com", Some("octo-home"));
    assert_eq!(result, Err(DoorProblem::WrongAccount { active: String::from("octo-work") }));
    assert!(probe_with("gh version 2.103.3", STATUS_OK, "github.com", Some("OCTO-WORK")).is_ok());
}

#[test]
fn a_probe_reports_old_missing_and_signed_out() {
    assert_eq!(
        probe_with("gh version 2.12.0", STATUS_OK, "github.com", None),
        Err(DoorProblem::TooOld { found: String::from("2.12.0") })
    );
    assert_eq!(
        probe_with("gh version 2.103.3", "You are not logged into any GitHub hosts.", "github.com", None),
        Err(DoorProblem::NotSignedIn)
    );
    // The host has no account: another host's account does not count.
    assert_eq!(
        probe_with("gh version 2.103.3", STATUS_OK, "ghe.corp.example", None),
        Err(DoorProblem::NotSignedIn)
    );
    let spawner = ScriptedSpawner::new();
    spawner.push(Err(SpawnError::NotFound));
    assert_eq!(probe(&spawner, CliTool::Gh, "gh", "github.com", None), Err(DoorProblem::NotInstalled));
    let failed = "github.com\n  X Failed to log in to github.com account a (default)\n  - Active account: true\n";
    assert_eq!(
        probe_with("gh version 2.103.3", failed, "github.com", None),
        Err(DoorProblem::LoginRejected)
    );
    assert_eq!(
        probe_with("garbled", STATUS_OK, "github.com", None),
        Err(DoorProblem::TooOld { found: String::new() })
    );
}

#[test]
fn a_probe_refuses_a_host_that_is_no_host() {
    let spawner = ScriptedSpawner::new();
    assert!(probe(&spawner, CliTool::Gh, "gh", "a b", None).is_err());
    assert!(spawner.jobs().is_empty());
}

#[cfg(unix)]
mod real_children {
    //! The real spawner on small programs every Unix has: input closed, output capped, time
    //! limited, cancel honoured, a missing program told.

    use std::{sync::atomic::AtomicBool, time::Instant};

    use super::*;

    static ONLY_SYSTEM: &[&[&str]] = &[SYSTEM];

    fn job(program: &str, args: &[&str]) -> CliJob {
        CliJob {
            program: program.to_string(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            ours: ONLY_SYSTEM,
            env: Vec::new(),
            stdin: Vec::new(),
            timeout: Duration::from_secs(10),
            max_stdout: 1024,
            max_stderr: 1024,
        }
    }

    #[test]
    fn a_child_runs_and_its_output_is_read() {
        let out = ProcessSpawner::default().run(&job("sh", &["-c", "printf hello; printf oops >&2; exit 3"])).expect("ran");
        assert_eq!(out.stdout, b"hello".to_vec());
        assert_eq!(out.stderr, b"oops".to_vec());
        assert_eq!(out.end, End::Code(3));
    }

    #[test]
    fn the_body_arrives_on_stdin_and_stdin_is_closed_after_it() {
        let mut j = job("cat", &[]);
        j.stdin = b"line one\nline two\n".to_vec();
        let out = ProcessSpawner::default().run(&j).expect("ran");
        // `cat` ends only because its input was closed: a child never waits for more.
        assert_eq!(out.stdout, b"line one\nline two\n".to_vec());
        assert_eq!(out.end, End::Code(0));
    }

    #[test]
    fn a_child_that_reads_input_gets_the_end_at_once() {
        let out = ProcessSpawner::default().run(&job("sh", &["-c", "read x; echo got:$x"])).expect("ran");
        assert_eq!(out.stdout, b"got:\n".to_vec());
    }

    #[test]
    fn too_much_output_stops_the_child_and_says_so() {
        let mut j = job("sh", &["-c", "yes | head -c 10000000"]);
        j.max_stdout = 100;
        let out = ProcessSpawner::default().run(&j).expect("ran");
        assert_eq!(out.end, End::TooMuch);
        assert_eq!(out.stdout.len(), 100);
    }

    #[test]
    fn a_child_past_its_time_is_stopped() {
        let mut j = job("sleep", &["30"]);
        j.timeout = Duration::from_millis(200);
        let started = Instant::now();
        let out = ProcessSpawner::default().run(&j).expect("ran");
        assert_eq!(out.end, End::OverTime(Duration::from_millis(200)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// `gh` starts git and ssh. They hold its output open, so without their end nobody would come back from here for 30 seconds.
    #[test]
    fn a_child_past_its_time_takes_its_own_children_along() {
        let mut j = job("sh", &["-c", "sleep 30 & sleep 30"]);
        j.timeout = Duration::from_millis(200);
        let started = Instant::now();
        let out = ProcessSpawner::default().run(&j).expect("ran");
        assert_eq!(out.end, End::OverTime(Duration::from_millis(200)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancel_stops_the_child() {
        let flag = Arc::new(AtomicBool::new(true));
        let spawner = ProcessSpawner::with_cancel(flag);
        let started = Instant::now();
        assert_eq!(spawner.run(&job("sleep", &["30"])), Err(SpawnError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_program_that_is_not_there_is_not_found() {
        assert_eq!(
            ProcessSpawner::default().run(&job("azlin-no-such-program-xyz", &[])),
            Err(SpawnError::NotFound)
        );
    }
}

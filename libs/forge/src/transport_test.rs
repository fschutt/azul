//! The seam: what a request may hold, the API roots, and what the HTTP door puts on the wire.

use std::sync::Arc;

use azul_storage::Method;

use super::*;
use crate::testkit::{http_reply, ScriptedHttp};

#[test]
fn a_normal_request_passes_validation() {
    let request = ApiRequest::get("repos/acme/api/issues?state=open&per_page=100")
        .with_header("Accept", "application/vnd.github+json")
        .with_header("If-None-Match", "\"abc\"");
    assert_eq!(request.validate(), Ok(()));
}

#[test]
fn what_must_never_reach_a_wire_is_refused() {
    let bad_paths = [
        "https://evil.example/x",
        "//evil.example/x",
        "repos/../admin",
        "repos/a b",
        "repos/a\nb",
    ];
    for path in bad_paths {
        assert!(
            matches!(ApiRequest::get(path).validate(), Err(ForgeError::Limit(_))),
            "{path}"
        );
    }
    let long = "a".repeat(MAX_URL_LEN + 1);
    assert!(ApiRequest::get(&long).validate().is_err());
    // A header with a line break would split the request.
    let injected = ApiRequest::get("x").with_header("Accept", "a\r\nX-Evil: 1");
    assert!(injected.validate().is_err());
    let bad_name = ApiRequest::get("x").with_header("Bad Name", "v");
    assert!(bad_name.validate().is_err());
    // The door owns Authorization.
    let auth = ApiRequest::get("x").with_header("authorization", "Bearer x");
    assert!(auth.validate().is_err());
    // A `..` inside a query value is not a climbing path.
    assert_eq!(ApiRequest::get("search/code?q=a..b").validate(), Ok(()));
}

#[test]
fn hosts_are_checked_before_they_reach_a_url_or_a_command_line() {
    for good in ["github.com", "git.corp.example", "gitlab.example.com:8443", "ghe-1.corp"] {
        assert!(valid_host(good), "{good}");
    }
    for bad in [
        "",
        "-bad.com",
        ".bad.com",
        "a b.com",
        "evil.com/x",
        "user@evil.com",
        "evil.com:",
        "evil.com:port",
        "evil.com:123456",
        "ex ample.com",
        "a;rm -rf.com",
    ] {
        assert!(!valid_host(bad), "{bad}");
    }
    assert!(!valid_host(&"a".repeat(MAX_HOST_LEN + 1)));
}

#[test]
fn roots_make_the_urls_of_each_host_kind() {
    let gh = ApiRoot::github_com();
    assert_eq!(gh.url_for("repos/a/b"), "https://api.github.com/repos/a/b");
    assert_eq!(gh.url_for("/user"), "https://api.github.com/user");
    assert_eq!(gh.url_for(GRAPHQL_PATH), "https://api.github.com/graphql");

    let ghes = ApiRoot::github_enterprise("ghe.corp.example").map(|r| r.url_for("user"));
    assert_eq!(ghes.as_deref(), Ok("https://ghe.corp.example/api/v3/user"));
    let ghes_gql = ApiRoot::github_enterprise("ghe.corp.example").map(|r| r.url_for(GRAPHQL_PATH));
    assert_eq!(ghes_gql.as_deref(), Ok("https://ghe.corp.example/api/graphql"));
    let cloud = ApiRoot::github_enterprise("acme.ghe.com").map(|r| r.url_for("user"));
    assert_eq!(cloud.as_deref(), Ok("https://api.acme.ghe.com/user"));

    let gl = ApiRoot::gitlab("gitlab.com").map(|r| r.url_for("projects/1/issues"));
    assert_eq!(gl.as_deref(), Ok("https://gitlab.com/api/v4/projects/1/issues"));
    let gl_gql = ApiRoot::gitlab("gitlab.com").map(|r| r.url_for(GRAPHQL_PATH));
    assert_eq!(gl_gql.as_deref(), Ok("https://gitlab.com/api/graphql"));

    assert!(ApiRoot::gitlab("evil.com/x").is_err());
    assert!(ApiRoot::github_enterprise("a b").is_err());
}

#[test]
fn a_link_is_followed_only_on_the_same_root() {
    let gh = ApiRoot::github_com();
    assert_eq!(
        gh.relative_of("https://api.github.com/repositories/1/issues?page=2").as_deref(),
        Some("repositories/1/issues?page=2")
    );
    assert_eq!(
        gh.relative_of("https://api.github.com/graphql").as_deref(),
        Some(GRAPHQL_PATH)
    );
    // Another host, a look-alike host, another scheme: never.
    assert_eq!(gh.relative_of("https://evil.example/repositories/1"), None);
    assert_eq!(gh.relative_of("https://api.github.com.evil.example/x"), None);
    assert_eq!(gh.relative_of("http://api.github.com/x"), None);
    assert_eq!(gh.relative_of("https://api.github.com"), None);
    let gl = ApiRoot::gitlab("gitlab.com");
    assert_eq!(
        gl.as_ref().ok().and_then(|r| r.relative_of("https://gitlab.com/api/v4/projects/1/issues?page=2")).as_deref(),
        Some("projects/1/issues?page=2")
    );
    assert_eq!(
        gl.as_ref().ok().and_then(|r| r.relative_of("https://gitlab.com/other")),
        None
    );
}

fn door(http: &Arc<ScriptedHttp>, token: Option<&str>) -> HttpTransport {
    HttpTransport::new(http.clone(), ApiRoot::github_com(), token.map(Secret::new))
}

#[test]
fn the_http_door_sends_the_token_as_a_bearer_and_names_itself() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[("ETag", "\"e1\"")], "{}")));
    let transport = door(&http, Some("tok-123"));
    let request = ApiRequest::get("user").with_header("Accept", "application/vnd.github+json");
    let reply = transport.send(&request);
    assert_eq!(reply.as_ref().map(|r| r.status), Ok(200));
    assert_eq!(reply.ok().and_then(|r| r.header("etag").map(str::to_string)).as_deref(), Some("\"e1\""));
    let calls = http.calls();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.method, Method::Get);
    assert_eq!(call.url, "https://api.github.com/user");
    let header = |name: &str| call.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    assert_eq!(header("Authorization"), Some("Bearer tok-123"));
    assert!(header("User-Agent").is_some_and(|ua| ua.starts_with("azlin-forge/")));
    assert_eq!(header("Accept"), Some("application/vnd.github+json"));
    assert!(call.body.is_empty());
    assert!(call.content_type.is_empty());
}

#[test]
fn the_read_only_door_sends_no_authorization() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[], "[]")));
    let transport = door(&http, None);
    assert!(transport.send(&ApiRequest::get("repos/a/b")).is_ok());
    let calls = http.calls();
    assert!(calls[0].headers.iter().all(|(n, _)| !n.eq_ignore_ascii_case("authorization")));
}

#[test]
fn a_body_goes_as_json_and_graphql_goes_to_its_endpoint() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[], "{\"data\":{}}")));
    let transport = door(&http, Some("t"));
    let request = ApiRequest::graphql(b"{\"query\":\"{viewer{login}}\"}".to_vec());
    assert!(transport.send(&request).is_ok());
    let calls = http.calls();
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, "https://api.github.com/graphql");
    assert_eq!(calls[0].content_type, "application/json");
    assert_eq!(calls[0].body, b"{\"query\":\"{viewer{login}}\"}".to_vec());
}

#[test]
fn an_error_status_is_a_reply_and_no_answer_is_a_transport_error() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(404, &[], "{\"message\":\"Not Found\"}")));
    http.push(Err(String::from("the name did not resolve")));
    let transport = door(&http, Some("t"));
    assert_eq!(transport.send(&ApiRequest::get("x")).map(|r| r.status), Ok(404));
    assert_eq!(
        transport.send(&ApiRequest::get("x")),
        Err(ForgeError::Transport(String::from("the name did not resolve")))
    );
}

#[test]
fn a_refused_request_never_reaches_the_wire() {
    let http = Arc::new(ScriptedHttp::new());
    let transport = door(&http, Some("t"));
    let request = ApiRequest::get("x").with_header("Authorization", "Bearer other");
    assert!(transport.send(&request).is_err());
    assert!(http.calls().is_empty());
}

#[test]
fn the_token_never_shows_in_debug_output() {
    let http = Arc::new(ScriptedHttp::new());
    http.push(Ok(http_reply(200, &[], "{}")));
    let transport = door(&http, Some("sekrit-token-value"));
    let shown = format!("{transport:?}");
    assert!(!shown.contains("sekrit-token-value"), "{shown}");
    assert!(transport.send(&ApiRequest::get("user")).is_ok());
    let call_shown = format!("{:?}", http.calls());
    assert!(!call_shown.contains("sekrit-token-value"), "{call_shown}");
    assert_eq!(format!("{:?}", Secret::new("sekrit-token-value")), "SecretText(..)");
}

#[test]
fn the_kind_says_which_door() {
    let http = Arc::new(ScriptedHttp::new());
    assert_eq!(door(&http, None).kind(), TransportKind::Http);
}

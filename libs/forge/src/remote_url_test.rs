//! Remote URLs in every form, and the ones that are no repository.

use super::*;

fn ok(url: &str) -> RemoteRef {
    parse(url).unwrap_or_else(|e| panic!("{url}: {e:?}"))
}

#[test]
fn https_with_and_without_git_and_slash() {
    for url in [
        "https://github.com/acme/api",
        "https://github.com/acme/api.git",
        "https://github.com/acme/api/",
        "HTTPS://GitHub.com/Acme/API.git",
        "  https://github.com/acme/api.git\n",
    ] {
        let r = ok(url);
        assert_eq!(r.host, "github.com", "{url}");
        assert_eq!(r.repo_path(), "acme/api", "{url}");
        assert_eq!(r.owner(), "acme");
        assert_eq!(r.name(), "api");
        assert_eq!(r.key(), "github.com/acme/api");
    }
}

#[test]
fn scp_style_and_ssh_urls() {
    let r = ok("git@github.com:acme/api.git");
    assert_eq!((r.host.as_str(), r.repo_path().as_str(), r.scheme), ("github.com", "acme/api", Scheme::Scp));
    let r = ok("ssh://git@gitlab.example.com:2222/group/sub/api.git");
    assert_eq!(r.host, "gitlab.example.com", "the SSH port is not the API's");
    assert_eq!(r.owner(), "group/sub");
    assert_eq!(r.scheme, Scheme::Ssh);
    assert_eq!(ok("git://github.com/acme/api").scheme, Scheme::Git);
    assert_eq!(ok("git@github.com:/acme/api").repo_path(), "acme/api");
}

#[test]
fn user_info_and_passwords_are_dropped_and_never_kept() {
    let r = ok("https://mia:ghp_SECRET@github.com/acme/api.git");
    assert_eq!(r.host, "github.com");
    assert!(!format!("{r:?}").contains("SECRET"));
    let r = ok("https://user@pass@github.com/acme/api");
    assert_eq!(r.host, "github.com");
}

#[test]
fn an_https_port_is_kept_unless_it_is_the_default() {
    assert_eq!(ok("https://git.example.com:8443/a/b").host, "git.example.com:8443");
    assert_eq!(ok("https://git.example.com:443/a/b").host, "git.example.com");
    assert_eq!(ok("http://git.example.com:80/a/b").host, "git.example.com");
    assert_eq!(ok("http://git.example.com:3000/a/b").host, "git.example.com:3000");
}

#[test]
fn gitlab_groups_nest() {
    let r = ok("https://gitlab.com/group/sub/deeper/api.git");
    assert_eq!(r.owner(), "group/sub/deeper");
    assert_eq!(r.name(), "api");
    assert_eq!(r.segments.len(), 4);
}

#[test]
fn query_and_fragment_are_cut() {
    assert_eq!(ok("https://github.com/acme/api.git?x=1#y").repo_path(), "acme/api");
}

#[test]
fn what_names_no_repository_is_refused_with_its_own_code() {
    assert_eq!(parse(""), Err(RemoteError::Empty));
    assert_eq!(parse("   "), Err(RemoteError::Empty));
    assert_eq!(parse("/home/mia/code/api"), Err(RemoteError::NotAForge));
    assert_eq!(parse("./api"), Err(RemoteError::NotAForge));
    assert_eq!(parse("file:///home/mia/api"), Err(RemoteError::NotAForge));
    assert_eq!(parse("C:\\Users\\mia\\api"), Err(RemoteError::BadPath));
    assert_eq!(parse("C:/Users/mia/api"), Err(RemoteError::NotAForge));
    assert_eq!(parse("https://github.com"), Err(RemoteError::NoRepository));
    assert_eq!(parse("https://github.com/acme"), Err(RemoteError::NoRepository));
    assert_eq!(parse("https://github.com/.git"), Err(RemoteError::NoRepository));
    assert_eq!(parse("https://[::1]/a/b"), Err(RemoteError::BadHost));
    assert_eq!(parse("https:///a/b"), Err(RemoteError::BadHost));
    assert_eq!(parse("https://bad host/a/b"), Err(RemoteError::BadPath));
    assert_eq!(parse("https://github.com/a/../b"), Err(RemoteError::BadPath));
    assert_eq!(parse("https://github.com/a/b%2Fc"), Err(RemoteError::BadPath));
    assert_eq!(parse("ftp://github.com/a/b"), Err(RemoteError::NotAForge));
}

#[test]
fn length_and_depth_are_capped_not_crashed() {
    let long = format!("https://github.com/acme/{}", "a".repeat(MAX_URL_LEN));
    assert_eq!(parse(&long), Err(RemoteError::TooLong));
    let deep = format!("https://gitlab.com/{}", vec!["g"; MAX_PATH_SEGMENTS + 2].join("/"));
    assert_eq!(parse(&deep), Err(RemoteError::TooDeep));
    let at_limit = format!("https://gitlab.com/{}", vec!["g"; MAX_PATH_SEGMENTS].join("/"));
    assert!(parse(&at_limit).is_ok());
}

#[test]
fn a_browser_address_is_cut_where_the_repository_ends() {
    let gh = parse_web("https://github.com/acme/api/tree/main/src/lib.rs", ForgeKind::Github).expect("github page");
    assert_eq!(gh.repo_path(), "acme/api");
    let gh_issue = parse_web("https://github.com/acme/api/issues/12", ForgeKind::Github).expect("issue page");
    assert_eq!(gh_issue.repo_path(), "acme/api");
    // GitLab pages below a repository start at `-`.
    let gl = parse_web("https://gitlab.com/group/sub/api/-/issues/3", ForgeKind::Gitlab).expect("gitlab page");
    assert_eq!(gl.repo_path(), "group/sub/api");
    assert_eq!(parse_web("https://gitlab.com/group/api", ForgeKind::Gitlab).map(|r| r.repo_path()), Ok(String::from("group/api")));
}

#[test]
fn git_credential_input_carries_a_host_and_maybe_a_path() {
    assert_eq!(from_credential("github.com", None), Ok((String::from("github.com"), None)));
    assert_eq!(from_credential("github.com", Some("")), Ok((String::from("github.com"), None)));
    let (host, repo) = from_credential("GitHub.com", Some("Acme/API.git")).expect("with a path");
    assert_eq!(host, "github.com");
    assert_eq!(repo.map(|r| r.repo_path()), Some(String::from("acme/api")));
    assert_eq!(from_credential("", None), Err(RemoteError::BadHost));
    // A path that names one segment only is no repository.
    assert_eq!(from_credential("github.com", Some("acme")), Err(RemoteError::NoRepository));
    // A port in the host stays for a non-default one.
    assert_eq!(from_credential("git.example.com:8443", None).map(|(h, _)| h), Ok(String::from("git.example.com:8443")));
}

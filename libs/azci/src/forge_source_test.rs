use super::*;
use crate::forge_bed::Bed;

/// The place `me/thing` on the stand-in, of a kind.
pub(super) fn place(bed: &Bed, kind: &str) -> Place {
    Place::of(&format!("http://{}/me/thing.git", bed.address), &format!("[forge.\"{}\"]\nkind = \"{kind}\"\n", bed.address)).unwrap()
}

fn host(bed: &Bed, kind: &str) -> Host<'static> {
    let place = place(bed, kind);
    let door = Rest::new(&place, Some(Zeroizing::new("tok-en".to_string()))).unwrap();
    Host { place, door: Box::new(door) }
}

fn status(mark: Mark, text: &str) -> Status {
    Status { context: "azci / CI (push)".to_string(), mark, text: text.to_string(), link: None }
}

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn a_server_is_known_by_its_name_or_by_the_settings() {
    let of = |address: &str, settings: &str| Place::of(address, settings).map(|place| format!("{} {}", place.kind.word(), place.api()));
    assert_eq!(of("git@github.com:me/thing.git", "").unwrap(), "GitHub https://api.github.com");
    assert_eq!(of("https://x-token:abc@gitlab.com/group/sub/thing", "").unwrap(), "GitLab https://gitlab.com/api/v4");
    assert_eq!(of("https://codeberg.org/me/thing", "").unwrap(), "Forgejo https://codeberg.org/api/v1");
    assert_eq!(of("ssh://git@git.example.org:2222/me/thing", "[forge.\"git.example.org\"]\nkind = \"github\"\n").unwrap(), "GitHub https://git.example.org/api/v3");
    let why = of("https://user:pass@git.example.org/me/thing", "").unwrap_err();
    assert!(why.contains("git.example.org") && why.contains("ci.toml") && !why.contains("pass"), "{why}");
    assert!(of("http://git.example.org/me/thing", "[forge.\"git.example.org\"]\nkind = \"forgejo\"\n").unwrap_err().contains("https only"));
    assert!(of("/home/me/thing.git", "").is_err() && of("https://github.com/one", "").is_err());
    assert!(of("https://a.example/me/x", "[forge.\"a.example\"]\nkind = \"svn\"\n").unwrap_err().contains("github, gitlab or forgejo"));
    // only GitHub's own servers, and the ones that the person names, are asked with the older key exchange
    let classical = |address: &str, settings: &str| Place::of(address, settings).unwrap().classical;
    assert!(classical("https://github.com/a/b", "") && !classical("https://gitlab.com/a/b", ""));
    assert!(classical("https://a.example/a/b", "[forge.\"a.example\"]\nkind = \"forgejo\"\nclassical = true\n"));
}

#[test]
fn an_address_gives_its_host_and_path() {
    let place = |url: &str| place_of(url).map(|(host, path)| format!("{host} {path}"));
    assert_eq!(place("https://gitlab.com/group/sub/thing.git").as_deref(), Some("gitlab.com group/sub/thing"));
    assert_eq!(place("ssh://git@codeberg.org:2222/me/thing").as_deref(), Some("codeberg.org me/thing"));
    assert_eq!(place("git@git.example.test:me/thing.git").as_deref(), Some("git.example.test me/thing"));
    for none in ["file:///home/me/thing", "/home/me/thing", "https://github.com/one", "https://x/a/../b", "https://a b/c/d", "me/thing", "https://-x/a/b"] {
        assert_eq!(place(none), None, "{none}");
    }
}

#[test]
fn each_server_gets_the_status_in_its_own_words_and_the_token_in_a_header() {
    for (kind, path, header, value, state) in [
        ("github", "/api/v3/repos/me/thing/statuses/", "authorization", "Bearer tok-en", "error"),
        ("forgejo", "/api/v1/repos/me/thing/statuses/", "authorization", "token tok-en", "error"),
        ("gitlab", "/api/v4/projects/me%2Fthing/statuses/", "private-token", "tok-en", "failed"),
    ] {
        let bed = Bed::start();
        let host = host(&bed, kind);
        host.send(SHA, &Status { link: Some("https://ci.example.org/x".to_string()), ..status(Mark::Error, &"long ".repeat(100)) }).unwrap();
        let asked = bed.with(|inside| inside.asked.clone());
        assert_eq!((asked[0].path.as_str(), asked[0].header(header)), (format!("{path}{SHA}").as_str(), Some(value)), "{kind}");
        assert_eq!((asked[0].body["state"].as_str(), asked[0].body["target_url"].as_str()), (Some(state), Some("https://ci.example.org/x")));
        let length = asked[0].body["description"].as_str().unwrap().chars().count();
        assert!(length <= if kind == "github" { 140 } else { 255 }, "{length}");
        // without a link there is none, not an empty one
        host.send(SHA, &status(Mark::Success, "x")).unwrap();
        assert!(bed.with(|inside| inside.asked[1].body.get("target_url").is_none()));
        assert_eq!(host.sent(SHA).unwrap().len(), 2, "{kind}");
        assert_eq!(host.sent(SHA).unwrap()[1].text, "x", "the oldest first, whatever the order of the server is");
    }
}

#[test]
fn a_state_that_gitlab_has_already_is_no_failure() {
    let bed = Bed::start();
    bed.with(|inside| inside.strict = true);
    let host = host(&bed, "gitlab");
    host.send(SHA, &status(Mark::Pending, "one")).unwrap();
    host.send(SHA, &status(Mark::Pending, "two")).unwrap();
    assert_eq!(bed.all(SHA), ["pending"]);
}

#[test]
fn an_answer_that_is_no_yes_is_told_apart() {
    let bed = Bed::start();
    let host = host(&bed, "github");
    let mut ask = |code: u16, headers: Vec<(&'static str, &'static str)>, body: &str| {
        bed.with(|inside| inside.next.push((code, headers, body.to_string())));
        host.send(SHA, &status(Mark::Pending, "x")).unwrap_err()
    };
    assert_eq!(ask(429, vec![("Retry-After", "17")], ""), Trouble::Wait(17));
    assert_eq!(ask(403, vec![("X-RateLimit-Remaining", "0"), ("X-RateLimit-Reset", "1")], "{}"), Trouble::Wait(1));
    assert_eq!(ask(403, vec![], r#"{"message": "You have exceeded a secondary rate limit"}"#), Trouble::Wait(60));
    assert!(matches!(ask(403, vec![], r#"{"message": "Resource not accessible"}"#), Trouble::Refused(why) if why.contains("may not do this (Resource not accessible)")));
    assert!(matches!(ask(401, vec![], "{}"), Trouble::Refused(why) if why.contains("does not take the token") && !why.contains("tok-en")));
    assert!(matches!(ask(404, vec![], "{}"), Trouble::Refused(_)));
    assert!(matches!(ask(422, vec![], r#"{"message": "No commit found"}"#), Trouble::Refused(why) if why.contains("No commit found")));
    assert!(matches!(ask(502, vec![], "<html>"), Trouble::Down(_)));
    assert!(matches!(ask(200, vec![], "<html>"), Trouble::Down(why) if why.contains("no JSON")));
    // a move is not followed: the token would go to another server
    assert!(matches!(ask(302, vec![("Location", "https://evil.example/")], ""), Trouble::Refused(why) if why.contains("has moved")));
    assert_eq!(bed.with(|inside| inside.asked.len()), 10);
}

#[test]
fn a_pull_request_names_its_author_its_head_and_its_branches() {
    let bed = Bed::start();
    let github = json!({
        "number": 7, "title": "t", "user": {"login": "guest", "node_id": "U_guest", "id": 5},
        "head": {"sha": SHA, "ref": "topic", "repo": {"owner": {"login": "guest", "node_id": "U_guest", "id": 5}}},
        "base": {"ref": "main", "repo": {"full_name": "me/thing"}}
    });
    bed.with(|inside| inside.pages.push(("/pulls/7", github.clone())));
    for (kind, id) in [("github", "U_guest"), ("forgejo", "5")] {
        let pull = host(&bed, kind).pull(7).unwrap();
        assert_eq!((pull.author.who.id.as_str(), pull.author.head.login.as_str(), pull.head.as_str()), (id, "guest", SHA));
        assert_eq!((pull.payload["pull_request"]["base"]["ref"].as_str(), pull.payload["repository"]["full_name"].as_str()), (Some("main"), Some("me/thing")));
    }
    // the repository of the head was deleted: nobody vouches for it
    let mut gone = github;
    gone["head"]["repo"] = Value::Null;
    bed.with(|inside| inside.pages = vec![("/pulls/7", gone)]);
    assert!(host(&bed, "github").pull(7).unwrap_err().text().contains("the repository of its head"));
}

#[test]
fn a_merge_request_of_gitlab_reads_like_a_pull_request() {
    let bed = Bed::start();
    bed.with(|inside| {
        inside.pages = vec![
            ("/merge_requests/3", json!({"iid": 3, "sha": SHA, "author": {"id": 9, "username": "guest.name"}, "source_project_id": 22, "target_project_id": 1, "source_branch": "topic", "target_branch": "main", "labels": ["bug"], "title": "t", "draft": false, "state": "opened"})),
            ("/projects/22", json!({"namespace": {"kind": "user", "path": "guest.name", "id": 40}})),
            ("/users?username=guest.name", json!([{"id": 9, "username": "guest.name"}])),
            ("/projects/me%2Fthing", json!({"namespace": {"kind": "group", "full_path": "me", "id": 77}})),
        ];
    });
    let host = host(&bed, "gitlab");
    let pull = host.pull(3).unwrap();
    assert_eq!((pull.author.who.id.as_str(), pull.author.head.id.as_str()), ("9", "9"));
    let of = &pull.payload["pull_request"];
    assert_eq!((of["head"]["ref"].as_str(), of["base"]["ref"].as_str(), of["head"]["repo"]["fork"].as_bool(), of["labels"][0]["name"].as_str()), (Some("topic"), Some("main"), Some(true), Some("bug")));
    // a group has an id of its own kind: it is no person with that number
    assert_eq!(host.owner().unwrap().id, "group-77");
    host.comment(3, "text").unwrap();
    assert_eq!(bed.with(|inside| inside.asked.last().unwrap().path.clone()), "/api/v4/projects/me%2Fthing/merge_requests/3/notes");
}

#[test]
fn gh_is_asked_with_words_that_hold_no_secret() {
    let words = std::cell::RefCell::new(Vec::new());
    let place = Place::of("https://github.com/me/thing", "").unwrap();
    let door = Gh {
        host: "github.com".to_string(),
        run: Box::new(|given: &[&str]| {
            words.borrow_mut().push(given.join(" "));
            match words.borrow().len() {
                1 => Ok("{}".to_string()),
                2 => Err("gh: Not Found (HTTP 404)".to_string()),
                3 => Err("gh: API rate limit exceeded (HTTP 403)".to_string()),
                _ => Err("gh: error connecting".to_string()),
            }
        }),
    };
    let host = Host { place, door: Box::new(door) };
    host.send(SHA, &status(Mark::Success, "2 passed")).unwrap();
    let first = words.borrow()[0].clone();
    assert!(first.starts_with(&format!("api --hostname github.com --method POST repos/me/thing/statuses/{SHA} --raw-field ")), "{first}");
    for field in ["context=azci / CI (push)", "description=2 passed", "state=success"] {
        assert!(first.contains(&format!("--raw-field {field}")), "{first}");
    }
    assert!(matches!(host.send(SHA, &status(Mark::Success, "x")), Err(Trouble::Refused(_))));
    assert_eq!(host.send(SHA, &status(Mark::Success, "x")), Err(Trouble::Wait(60)));
    assert!(matches!(host.send(SHA, &status(Mark::Success, "x")), Err(Trouble::Down(_))));
}

#[test]
fn the_number_of_a_pull_request_is_in_its_ref() {
    assert_eq!((number_of("refs/pull/7/head"), number_of("refs/merge-requests/8/head")), (Some(7), Some(8)));
    for none in ["refs/pull/7/merge", "refs/pull//head", "refs/pull/x/head", "refs/heads/7/head", "refs/pull/-1/head", "refs/pull/+1/head"] {
        assert_eq!(number_of(none), None, "{none}");
    }
}

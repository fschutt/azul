use super::*;

#[test]
fn a_github_address_gives_owner_and_name() {
    for url in [
        "https://github.com/someone/thing.git",
        "https://github.com/someone/thing/",
        "git@github.com:someone/thing.git",
        "ssh://git@github.com/someone/thing",
        "https://x-access-token:not-a-token@github.com/someone/thing.git",
    ] {
        assert_eq!(repository(url).as_deref(), Some("someone/thing"), "{url}");
    }
    for url in [
        "https://example.org/someone/thing.git",
        "https://github.com/someone",
        "../thing",
        "",
    ] {
        assert_eq!(repository(url), None, "{url}");
    }
}

#[test]
fn a_variable_that_was_asked_for_stays() {
    let mut variables = vec![("CI".to_string(), "mine".to_string())];
    add(&mut variables, Path::new("."));
    let value = |name: &str| {
        variables
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(value("CI"), ["mine"]);
    assert_eq!(value("GITHUB_ENV"), [ENV_FILE]);
    assert_eq!(value("GITHUB_OUTPUT"), [OUTPUT_FILE]);
}

#[test]
fn the_name_of_a_ref_drops_its_kind() {
    assert_eq!(ref_name("refs/heads/master"), "master");
    assert_eq!(ref_name("refs/heads/ci-wip/x"), "ci-wip/x");
    assert_eq!(ref_name("refs/tags/v1.2"), "v1.2");
    assert_eq!(ref_name("refs/pull/7/merge"), "7/merge");
    assert_eq!(ref_name("a1b2c3d"), "a1b2c3d");
}

#[test]
fn the_event_of_a_carrier_is_not_the_event_of_the_job() {
    let of = |list: &[(&str, &str)]| {
        let mut facts = crate::expr::Context::new();
        put_given(&mut facts, &|name| list.iter().find(|(there, _)| *there == name).map(|(_, value)| value.to_string()));
        facts
    };
    // a runner of GitHub that carries one job of a workflow: its own event and branch say nothing of that file
    let carrier = of(&[("GITHUB_EVENT_NAME", "workflow_dispatch"), ("GITHUB_REF", "refs/heads/carrier")]);
    assert!(carrier.get("github.event_name").is_unknown() && carrier.get("github.ref").is_unknown());
    let there = |list: Vec<(&'static str, &'static str)>| move |name: &str| list.iter().find(|(there, _)| *there == name).map(|(_, value)| value.to_string());
    let carrier = there(vec![("GITHUB_EVENT_NAME", "workflow_dispatch"), ("GITHUB_HEAD_REF", "x"), ("GITHUB_REPOSITORY", "me/thing")]);
    assert_eq!((of_a_run("GITHUB_EVENT_NAME", &carrier), of_a_run("GITHUB_HEAD_REF", &carrier), of_a_run("GITHUB_REPOSITORY", &carrier)), (None, None, Some("me/thing".to_string())));
    let own = there(vec![(OF_A_RUN, "1"), ("GITHUB_EVENT_NAME", "push")]);
    assert_eq!(of_a_run("GITHUB_EVENT_NAME", &own).as_deref(), Some("push"));
    let run = of(&[(OF_A_RUN, "1"), ("GITHUB_EVENT_NAME", "push"), ("GITHUB_REF", "refs/heads/main")]);
    assert_eq!(run.get("github.event_name").text().as_deref(), Some("push"));
    assert_eq!(run.get("github.ref_name").text().as_deref(), Some("main"));
}

#[test]
fn another_host_is_not_github() {
    // the owner of a repository decides what may run natively: another host is not GitHub
    assert_eq!(repository("https://evil.example/github.com/owner"), None);
    assert_eq!(repository("https://github.com.evil.example/owner/name"), None);
}

fn facts(variables: &[(&str, &str)]) -> Facts {
    let git = |args: &[&str]| match args[0] {
        "remote" => Some("git@github.com:me/thing.git".to_string()),
        "rev-parse" => Some("a".repeat(40)),
        "symbolic-ref" => Some("refs/heads/main".to_string()),
        "log" => Some("fix: it\n\nbody [skip ci]".to_string()),
        _ => None,
    };
    let variables: Vec<(String, String)> = variables.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    Facts::read(&git, &|name| variables.iter().find(|(there, _)| there == name).map(|(_, value)| value.clone()))
}

#[test]
fn a_run_knows_what_its_checkout_says() {
    let known = facts(&[]);
    for (name, value) in [("repository", "me/thing"), ("repository_owner", "me"), ("ref_name", "main"), ("ref_type", "branch"), ("api_url", "https://api.github.com"), ("run_attempt", "1")] {
        assert_eq!(known.field(name), Some(value), "{name}");
    }
    assert_eq!(known.event_name(), "push");
    assert!(known.field("run_number").is_none() && known.field("actor").is_none());
    let mut context = Context::new();
    known.put(&mut context);
    let is = |source: &str| crate::expr::condition(source, &context);
    use crate::expr::Tri;
    assert_eq!(is("contains(github.event.head_commit.message, '[skip ci]') && github.event.ref == 'refs/heads/main'"), Tri::True);
    assert_eq!(is("github.event.pull_request.head.repo.fork"), Tri::False);
    assert_eq!(is("github.event.before != ''"), Tri::Unknown);
    let payload = known.payload(&[]);
    assert_eq!((payload["after"].as_str(), payload["repository"]["owner"]["login"].as_str()), (Some("a".repeat(40).as_str()), Some("me")));
    // what the run was given wins over the checkout
    assert_eq!(facts(&[("GITHUB_REF", "refs/tags/v1"), ("GITHUB_EVENT_NAME", "release")]).field("ref_type"), Some("tag"));
}

#[test]
fn a_pull_request_without_its_payload_says_so() {
    let bare = facts(&[("GITHUB_EVENT_NAME", "pull_request")]);
    assert!(bare.lacks_payload());
    let mut context = Context::new();
    bare.put(&mut context);
    assert!(context.get("github.event.pull_request.number").is_unknown() && context.get("github.head_ref").is_unknown());
    assert_eq!(context.get("github.event.release.tag_name"), Expr::Null);
    let folder = crate::action_bed::scratch("payload");
    let file = folder.join("event.json");
    std::fs::write(&file, r#"{"pull_request": {"number": 7, "head": {"ref": "topic"}, "base": {"ref": "main"}}, "sender": {"login": "you"}}"#).unwrap();
    let whole = facts(&[("GITHUB_EVENT_NAME", "pull_request"), (EVENT_FILE, file.to_str().unwrap())]);
    assert!(!whole.lacks_payload());
    assert_eq!((whole.field("head_ref"), whole.field("base_ref"), whole.field("actor")), (Some("topic"), Some("main"), Some("you")));
}

#[test]
fn an_event_that_is_not_in_the_table_has_no_part_that_is_said_to_be_missing() {
    let queue = facts(&[("GITHUB_EVENT_NAME", "merge_group")]);
    let mut context = Context::new();
    queue.put(&mut context);
    assert!(context.get("github.event.action").is_unknown() && context.get("github.event.comment.body").is_unknown());
    // the message of a commit cannot name a secret
    let git = |args: &[&str]| (args[0] == "log").then(|| "fix \u{1}KEY\u{2}".to_string());
    let mut context = Context::new();
    Facts::read(&git, &|_| None).put(&mut context);
    let message = context.get("github.event.head_commit.message").text().unwrap();
    assert!(!crate::expr::holds_secret(&message) && message.contains("KEY"), "{message:?}");
}

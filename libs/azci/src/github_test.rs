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
    let run = of(&[(OF_A_RUN, "1"), ("GITHUB_EVENT_NAME", "push"), ("GITHUB_REF", "refs/heads/main")]);
    assert_eq!(run.get("github.event_name").text().as_deref(), Some("push"));
    assert_eq!(run.get("github.ref_name").text().as_deref(), Some("main"));
}

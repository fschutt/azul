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

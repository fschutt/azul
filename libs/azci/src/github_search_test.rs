use serde_json::json;

use super::*;

fn fits(search: &str, state: &str, labels: &[&str]) -> bool {
    let one = json!({"number": 7, "pull": true, "title": "Update 7 of Kernel", "body": "A long text", "draft": false, "head": "version-bump/7", "base": "main", "author": "tryghost-renovate[bot]", "at": "2026-12-20T10:00:00Z", "updated": "2026-12-22T09:00:00Z"});
    read(&format!("repo:Acme/Site {search}"), "acme/site").unwrap().fits(&one, state, &labels.iter().map(|name| (*name).to_string()).collect::<Vec<_>>(), &["ada".to_string()])
}

#[test]
fn every_word_of_a_search_has_to_fit() {
    for (search, is) in [
        ("", true),
        ("update kernel", true),
        ("\"7 of kernel\" in:title", true),
        ("long in:title", false),
        ("(long in:body)", true),
        ("is:pr is:open", true),
        ("type:issue", false),
        ("-is:draft -label:bug", true),
        ("head:version-bump/ base:main", true),
        ("base:next", false),
        ("author:app/tryghost-renovate", true),
        ("author:tryghost-renovate assignee:Ada", true),
        ("label:one,WEB", true),
        ("label:one", false),
        ("label:\"web\" no:label", false),
        ("created:>=2026-12-20", true),
        ("created:>2026-12-20", false),
        ("created:<2026-12-20", false),
        ("created:<=2026-12-20 updated:>2026-12-21", true),
        ("updated:<2026-12-22", false),
        ("author:@me", false),
        ("created:2026-12-01..2026-12-31", true),
        ("created:2026-12-20", true),
        ("fix: x", false),
    ] {
        assert_eq!(fits(search, "OPEN", &["web"]), is, "{search}");
    }
    assert!(fits("is:closed", "MERGED", &[]) && fits("is:merged", "MERGED", &[]) && !fits("is:merged", "CLOSED", &[]) && fits("no:label", "OPEN", &[]));
}

#[test]
fn a_word_that_is_not_known_is_an_error_and_never_more_results() {
    for (search, why) in [
        ("repo:acme/site milestone:one", "milestone:one of a search"),
        ("repo:acme/site a OR b", "the word OR"),
        ("repo:acme/site is:locked", "is:locked"),
        ("repo:acme/site in:comments", "in:comments"),
        ("repo:acme/site created:yesterday", "no date"),
        ("repo:other/site", "another repository"),
        ("is:pr", "beyond this repository"),
        (&"x ".repeat(2_000), "too long"),
    ] {
        let said = read(search, "acme/site").err().unwrap();
        assert!(said.contains(why), "{search}: {said}");
    }
    // nothing a guest writes ends in a panic
    for odd in ["\"", "::", ":", "a:", ":b", "-", "-:", "<", "created:>", "created:..", "label:", "\u{e4}\u{f6}:x", "in:"] {
        let _ = read(&format!("repo:acme/site {odd}"), "acme/site");
    }
}

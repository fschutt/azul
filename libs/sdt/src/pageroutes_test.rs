use super::*;

/// The lines of the table: the patterns, the path, and the pattern that takes it.
fn cases() -> Vec<(Vec<&'static str>, &'static str, Option<&'static str>)> {
    CASES
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let parts: Vec<&str> = line.split(" | ").collect();
            assert_eq!(parts.len(), 3, "{line}");
            (parts[0].split(' ').collect(), parts[1], Some(parts[2]).filter(|winner| *winner != "-"))
        })
        .collect()
}

#[test]
fn every_case_of_the_table_holds() {
    let all = cases();
    assert!(all.len() >= 45, "{} cases", all.len());
    for (patterns, path, winner) in all {
        let read: Vec<RoutePattern> = patterns.iter().map(|text| RoutePattern::parse(text).unwrap()).collect();
        assert_eq!(best(&read, path).map(|at| patterns[at]), winner, "{patterns:?} {path}");
    }
}

#[test]
fn the_names_are_what_stands_in_their_places() {
    let pattern = RoutePattern::parse("/shop/:item/*").unwrap();
    assert_eq!(pattern.names("/shop/map/a/b").unwrap(), [("item", "map")]);
    assert_eq!(pattern.names("/shop"), None);
    assert_eq!(RoutePattern::parse("/:a/x/:b").unwrap().names("//1/x//2/").unwrap(), [("a", "1"), ("b", "2")]);
}

#[test]
fn a_pattern_that_is_none_says_why() {
    for (text, part) in [
        ("blog", "does not start with /"),
        ("", "does not start with /"),
        ("*.html", "does not start with /"),
        ("/wp-*", "a star that is not its whole last part"),
        ("/*/x", "a star that is not its whole last part"),
        ("/a/**", "a star that is not its whole last part"),
        ("/:", "has the name \":\""),
        ("/:1a", "a name is 1 to 32 letters"),
        ("/:a/:a", "has the name :a twice"),
        ("/a b", "holds ' '"),
        ("/a?x", "holds '?'"),
        ("/a\\b", "holds"),
    ] {
        let why = RoutePattern::parse(text).unwrap_err();
        assert!(why.contains(part), "{text}: {why}");
    }
    assert!(RoutePattern::parse(&format!("/{}", "a".repeat(MAX_ROUTE_BYTES))).is_err());
    assert!(RoutePattern::parse(&"/a".repeat(MAX_ROUTE_PARTS + 1)).is_err());
    assert!(RoutePattern::parse("/:userId/:post_id/:x-y").is_ok());
}

#[test]
fn one_page_is_a_pattern_without_a_name_and_a_star() {
    for (text, one) in [("/", true), ("/about", true), ("/a/b/", true), ("/*", false), ("/a/*", false), ("/:a", false)] {
        assert_eq!(RoutePattern::parse(text).unwrap().is_one_page(), one, "{text}");
    }
}

#[test]
fn covers_says_whether_every_path_of_the_other_is_taken() {
    let paths = ["/", "/a", "/a/", "/b", "/a/b", "/a/c", "/b/c", "/x/b", "/a/b/c", "/x/y/z/w"];
    let patterns = ["/", "/*", "/a", "/a/*", "/:p", "/:p/*", "/a/b", "/a/:q", "/:p/b", "/:p/:q", "/a/b/*"];
    for left in patterns {
        for right in patterns {
            let (one, two) = (RoutePattern::parse(left).unwrap(), RoutePattern::parse(right).unwrap());
            let seen = paths.iter().all(|path| !two.takes(path) || one.takes(path));
            if one.covers(&two) {
                assert!(seen, "{left} is said to cover {right}");
            } else {
                assert!(!seen, "{left} covers {right} on every path of the test and is said not to");
            }
        }
    }
}

use super::*;

fn suffix(name: &str) -> (usize, bool) {
    of(&name.split('.').map(str::to_string).collect::<Vec<_>>())
}

#[test]
fn the_list_is_sorted_and_complete() {
    let rules: Vec<&str> = body(RULES).lines().collect();
    assert!(rules.len() > 10_000, "{} rules", rules.len());
    assert!(
        rules
            .windows(2)
            .all(|w| w[0].split(' ').next().unwrap().as_bytes()
                < w[1].split(' ').next().unwrap().as_bytes()),
        "sorted, each once"
    );
    // each one is found by the search, the first and the last too
    for rule in rules {
        assert_eq!(
            line_of(body(RULES), rule.split(' ').next().unwrap()),
            Some(rule)
        );
    }
    assert_eq!(line_of(body(RULES), "nosuchrule"), None);
    assert_eq!(line_of("", "de"), None);
}

#[test]
fn the_longest_rule_wins_and_an_exception_beats_it() {
    // the cases of https://github.com/publicsuffix/list/blob/main/tests/test_psl.txt that differ in kind
    assert_eq!(suffix("example.com"), (1, false));
    assert_eq!(suffix("b.example.co.uk"), (2, false));
    assert_eq!(suffix("c.kobe.jp"), (3, false), "*.kobe.jp");
    assert_eq!(suffix("city.kobe.jp"), (2, false), "!city.kobe.jp");
    assert_eq!(suffix("www.ck"), (1, false), "!www.ck");
    assert_eq!(
        suffix("example.local"),
        (1, false),
        "no rule: the last label"
    );
    assert_eq!(
        suffix("shop.pages.dev"),
        (2, true),
        "a company rents names here"
    );
    assert_eq!(
        suffix("example.com.de"),
        (2, false),
        "works like a public one"
    );
}

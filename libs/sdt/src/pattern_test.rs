use super::*;

fn p(text: &str) -> Pattern {
    Pattern::parse(text).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_four_forms_match_their_paths() {
    assert!(p("/about").matches("/about").is_some());
    assert!(p("/about").matches("/about/").is_none());
    assert_eq!(p("/guide/*").matches("/guide/a/b").and_then(|c| c.star), Some("a/b".to_string()));
    assert!(p("/guide/*").matches("/guide").is_none());
    assert!(p("/*").matches("/").is_some());
    assert_eq!(p("*.html").matches("/a/b.html").and_then(|c| c.star), Some("/a/b".to_string()));
    assert!(p("*.html").matches("/a/b.css").is_none());
    let c = p("/blog/:slug").matches("/blog/hello").unwrap();
    assert_eq!(c.params, vec![("slug".to_string(), "hello".to_string())]);
    assert!(p("/blog/:slug").matches("/blog/hello/more").is_none());
    assert!(p("/blog/:slug").matches("/blog/").is_none());
    let c = p("/docs/:lang/*").matches("/docs/de/a/b").unwrap();
    assert_eq!((c.params[0].1.as_str(), c.star.as_deref()), ("de", Some("a/b")));
}

#[test]
fn a_pattern_that_is_not_read_gets_the_nearest_form() {
    for (text, part) in [
        ("/a/*/b", "star in the middle"),
        ("/a*b", "star in the middle"),
        ("/*/*", "more than one star"),
        ("guide", "starts with neither"),
        ("", "empty"),
        ("/a/:Bad", "name :Bad"),
        ("/a/:x/:x", "twice"),
        ("*.x/:y", "mixes a suffix"),
        ("/a\n", "control character"),
    ] {
        let e = Pattern::parse(text).unwrap_err();
        assert!(e.contains(part), "{text:?}: {e}");
    }
}

#[test]
fn a_target_takes_the_star_and_the_names() {
    let c = p("/guide/*").matches("/guide/intro").unwrap();
    assert_eq!(expand("/docs/*", &c), "/docs/intro");
    let c = p("/blog/:year/:slug").matches("/blog/2026/hi").unwrap();
    assert_eq!(expand("/posts/:slug-:year", &c), "/posts/hi-2026");
    assert_eq!(expand("https://example.org/a:b", &c), "https://example.org/a:b");
}

use super::*;

#[test]
fn the_names_that_build_tools_make_are_hashed() {
    for path in [
        "/app.3f9c1e2a.js",
        "/_astro/x.4b8d1c7e.css",
        "/assets/index-B3xK9aZq.js",
        "/_next/static/chunks/chunk-0123456789abcdef.js",
        "/static/js/main.3f9c1e2a.chunk.js",
        "/app.3f9c1e2a.js.map",
        "/entry/start.Dg3Wj6e9.js",
        "/media/logo_9c1e2a3f4b.svg",
    ] {
        assert!(is_hashed_name(path), "{path}");
    }
}

#[test]
fn names_that_stay_the_same_are_not_hashed() {
    for path in [
        "/index.html",
        "/app.js",
        "/jquery-3.7.1.min.js",
        "/report-2024-12-17.pdf",
        "/20241217.html",
        "/3f9c1e2a.js",
        "/some-javascript-library.js",
        "/assets/logo.svg",
        "/README",
        "/.well-known/security.txt",
        "/a1b2c3d4e5.",
        "/app.abcdefgh.js",
        "/app.12345678.js",
    ] {
        assert!(!is_hashed_name(path), "{path}");
    }
}

#[test]
fn a_token_must_have_8_to_40_characters() {
    assert!(!is_hashed_name("/app.3f9c1e2.js"));
    assert!(is_hashed_name("/app.3f9c1e2a.js"));
    assert!(is_hashed_name(&format!("/app.{}.js", "a1".repeat(20))));
    assert!(!is_hashed_name(&format!("/app.{}.js", "a1".repeat(21))));
}

#[test]
fn the_rule_detect_off_and_patterns_decide() {
    assert!(is_hashed("/app.3f9c1e2a.js", &Hashed::Detect));
    assert!(!is_hashed("/app.3f9c1e2a.js", &Hashed::Off));
    let patterns = Hashed::Patterns(vec!["/assets/*".to_string(), "/v1.css".to_string()]);
    assert!(is_hashed("/assets/a.js", &patterns));
    assert!(is_hashed("/v1.css", &patterns));
    assert!(!is_hashed("/app.3f9c1e2a.js", &patterns));
    assert!(!is_hashed("/other/a.js", &patterns));
}

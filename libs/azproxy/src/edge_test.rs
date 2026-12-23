use azlin_sdt::{
    app::Declared,
    sitemeta::{self, Mode, Options},
    Limits as SdtLimits,
};

use super::*;
use crate::fixtures::{authored, PROGRAM};

fn rules_of(more: &str) -> Rules {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let meta = sitemeta::parse(&authored(more), &options, &SdtLimits::default()).unwrap();
    Rules::of(&meta)
}

#[test]
fn a_cache_rule_is_written_as_the_header_it_stands_for() {
    let rule = |ttl: u64, immutable: bool, revalidate: bool, swr: Option<u64>, sie: Option<u64>| CacheRule { pattern: "/*".to_string(), ttl, immutable, revalidate, stale_while_revalidate: swr, stale_if_error: sie };
    assert_eq!(render_cache(&rule(31_536_000, true, false, None, None)), "public, max-age=31536000, immutable");
    assert_eq!(render_cache(&rule(3600, false, true, None, None)), "public, max-age=3600, must-revalidate");
    assert_eq!(render_cache(&rule(60, false, false, Some(30), Some(86_400))), "public, max-age=60, stale-while-revalidate=30, stale-if-error=86400");
    assert_eq!(render_cache(&rule(0, false, true, None, None)), "no-cache, must-revalidate");
}

#[test]
fn a_denied_path_is_the_one_a_rule_names() {
    // `deny` is a rule of a site that has an app (kind = "wasix"); the rules are read from the table, whatever kind wrote it.
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    meta.routes.deny = vec!["/.git*".to_string(), "/private/*".to_string()];
    meta.routes.error_403 = Some("/403.html".to_string());
    let rules = Rules::of(&meta);
    assert!(rules.denies("/.git/config") && rules.denies("/.gitignore") && rules.denies("/private/a.txt"));
    assert!(!rules.denies("/index.html") && !rules.denies("/public/a.txt"));
    assert_eq!(rules.error_403.as_deref(), Some("403.html"));
    assert!(rules.has_first_rules());
    assert!(!rules_of("").has_first_rules());
}

/// An app takes `//`, `/./`, `/x/../`, a folder without its slash and a rest behind a file for the same thing, so a rule holds for them too.
#[test]
fn a_denied_path_is_denied_in_every_spelling_an_app_understands() {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    let texts = |list: &[&str]| list.iter().map(|text| (*text).to_string()).collect::<Vec<_>>();
    meta.routes.deny = texts(&["/xmlrpc.php", "/wp-admin/includes/*", "/private/*", "*.inc", "*.sql", "/azrun.ini", "/dir.php/secret.php", "/office/index.php"]);
    meta.routes.preview_only = texts(&["/wp-admin/install.php", "/installation/*", "/private/step.php"]);
    let rules = Rules::of(&meta);
    for path in [
        "/xmlrpc.php", "/./xmlrpc.php", "/x/../xmlrpc.php", "/../xmlrpc.php", "/xmlrpc.php/", "/xmlrpc.php/x", "/xmlrpc.php//x/.", "/a/..//xmlrpc.php/b.php", "/xmlrpc.php/x:80",
        "/wp-admin//includes/a.php", "/wp-admin/./includes/a.php", "/wp-admin/x/../includes/a.php", "/wp-admin/includes/", "/wp-admin/includes", "/private", "/private/", "/./private",
        "/lib/db.inc/", "/lib/db.inc/.", "/lib/db.inc/x.css", "/dump.sql/x", "/data/dump.sql/x:80", "/dump.sql/index.php", "/azrun.ini/x", "/dir.php/secret.php/x",
        "/office/index.php", "/office/", "/office", "/office//", "/wp-admin//install.php", "/wp-admin/install.php/x", "/installation", "/installation/index.php/x",
    ] {
        assert!(rules.denies(path), "{path}");
    }
    for path in [
        "/", "//", "/.", "/..", "/index.php", "/index.php/news/1", "/index.php/xmlrpc.php", "/wp-admin/", "/wp-admin", "/wp-admin//index.php", "/xmlrpc.phpx", "/xmlrpc", "/a/xmlrpc.php",
        "/ä.php/ö", "/\u{e4}php", "/.well-known/x", "/privately", "/office/desk", "/dir.php/other.php", "/go/https://example.org/x.php/y", "/2026/12/a-post/", "/a.b/c.d/e",
    ] {
        assert!(!rules.denies(path) && !rules.preview_only(path), "{path}");
    }
    // A preview link opens the same path in every spelling, and nothing that a `deny` refuses.
    for path in ["/wp-admin/install.php", "/wp-admin//install.php", "/wp-admin/install.php/", "/installation", "/installation/", "/installation/index.php"] {
        assert!(rules.preview_only(path), "{path}");
    }
    for path in ["/xmlrpc.php", "/wp-admin/install.php/../../xmlrpc.php", "/installation/../xmlrpc.php", "/office", "/private/other.php"] {
        assert!(!rules.preview_only(path), "{path}");
    }
    assert!(rules.preview_only("/private/step.php"), "a path that both lists name is open with the link, as before");
}

/// The longest path a head can hold is judged in no time, whatever it is made of, and `/` stays the page of the site.
#[test]
fn a_long_path_is_judged_at_once_and_the_top_page_is_no_index_file() {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    meta.routes.deny = (0..100).map(|n| if n % 2 == 0 { format!("/a.php/{n}") } else { format!("*.x{n}") }).chain(["/index.php", "/b/:id", "/:one/:two/last"].map(str::to_string)).collect();
    let rules = Rules::of(&meta);
    assert!(!rules.denies("/") && rules.denies("/index.php") && rules.denies("/index.php/x"));
    let started = std::time::Instant::now();
    for path in [format!("/b/x{}", "/.a".repeat(2_650)), "/a.php".repeat(1_300), "/..".repeat(2_700), "/".repeat(8_000), "/.a".repeat(2_700)] {
        assert!(!rules.denies(&path));
    }
    // A debug build on a busy host: a quadratic walk over the path takes ten times as long.
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
}

#[test]
fn a_redirect_fills_in_the_star_and_the_names_and_keeps_the_query() {
    let rules = rules_of("\n[[redirect]]\nfrom = \"/old/*\"\nto = \"/new/*\"\nstatus = 301\n\n[[redirect]]\nfrom = \"/blog/:slug\"\nto = \"/posts/:slug/\"\nstatus = 308\n\n[[redirect]]\nfrom = \"/away\"\nto = \"https://other.example.org/\"\nstatus = 302\n");
    assert_eq!(rules.redirect("/old/a/b.html", None), Some(("/new/a/b.html".to_string(), 301)));
    assert_eq!(rules.redirect("/old/a", Some("x=1")), Some(("/new/a?x=1".to_string(), 301)));
    assert_eq!(rules.redirect("/blog/hello", None), Some(("/posts/hello/".to_string(), 308)));
    assert_eq!(rules.redirect("/away", None), Some(("https://other.example.org/".to_string(), 302)));
    assert_eq!(rules.redirect("/elsewhere", None), None);
    // What came from the request is written as %XX where it must be.
    assert_eq!(rules.redirect("/old/a b", None).unwrap().0, "/new/a%20b");
}

#[test]
fn a_redirect_never_starts_with_two_slashes_whatever_the_request_was() {
    let rules = rules_of("\n[[redirect]]\nfrom = \"/go/*\"\nto = \"/*\"\nstatus = 302\n");
    // `/go//evil.example/x` has the star `/evil.example/x`: put in `/*` it would be `//evil.example/x`, another host.
    assert_eq!(rules.redirect("/go//evil.example/x", None).unwrap().0, "/evil.example/x");
    assert!(rules.redirect("/go/\\evil.example", None).unwrap().0.starts_with("/%5C"));
    assert_eq!(rules.redirect("/go/a", None).unwrap().0, "/a");
}

#[test]
fn a_rewrite_is_first_or_only_when_no_file_is_there() {
    let rules = rules_of("\n[[rewrite]]\nfrom = \"/app/*\"\nto = \"/shell.html\"\nonly_if_missing = false\n\n[[rewrite]]\nfrom = \"/user/:id\"\nto = \"/user.html\"\nonly_if_missing = true\n\n[[rewrite]]\nfrom = \"/*\"\nto = \"/index.html\"\nonly_if_missing = true\n");
    assert_eq!(rules.rewrites("/app/x", false).collect::<Vec<_>>(), ["/shell.html"]);
    assert_eq!(rules.rewrites("/user/42", true).collect::<Vec<_>>(), ["/user.html", "/index.html"], "the rules apply in the order they are written");
    assert_eq!(rules.rewrites("/other", true).collect::<Vec<_>>(), ["/index.html"]);
    assert_eq!(rules.rewrites("/other", false).count(), 0);
    assert!(rules.has_first_rules());
}

#[test]
fn the_cache_policy_is_the_first_rule_then_the_name_then_no_cache() {
    let rules = rules_of("\n[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n\n[[cache]]\nmatch = \"*.png\"\nttl = \"1d\"\n\n[optimize]\nhashed_names = \"detect\"\n");
    assert_eq!(rules.dress("/assets/app.js", "assets/app.js").cache_control, "public, max-age=31536000, immutable");
    assert_eq!(rules.dress("/logo.png", "logo.png").cache_control, "public, max-age=86400");
    assert_eq!(rules.dress("/chunk.3f9c1e2a7b.js", "chunk.3f9c1e2a7b.js").cache_control, IMMUTABLE, "a name that carries its hash is kept for a year");
    assert_eq!(rules.dress("/index.html", "index.html").cache_control, REVALIDATE);
    let off = rules_of("\n[optimize]\nhashed_names = \"off\"\n");
    assert_eq!(off.dress("/chunk.3f9c1e2a7b.js", "chunk.3f9c1e2a7b.js").cache_control, REVALIDATE);
}

#[test]
fn the_framework_and_the_runtime_are_kept_for_good_and_a_worker_has_no_policy_of_a_page() {
    let rules = rules_of("\n[[cache]]\nmatch = \"/*\"\nttl = \"1h\"\n\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'\", Cross-Origin-Embedder-Policy = \"require-corp\", Cache-Control = \"no-store\" }\n");
    for (path, policy) in [("/_azl/rt/0a1b/host.js", false), ("/_azl/app/77.pak", false), ("/az/fw/engine-0a1b2c3d.wasm", true)] {
        let dress = rules.dress(path, &path[1..]);
        assert_eq!(dress.cache_control, IMMUTABLE, "{path}");
        assert_eq!(dress.extra.iter().any(|(name, _)| name == "Content-Security-Policy"), policy, "{path}");
        assert!(dress.extra.iter().any(|(name, _)| name == "Cross-Origin-Embedder-Policy"), "{path}");
    }
    assert_eq!(rules.dress("/app.js", "app.js").cache_control, "no-store");
}

/// The page of an app that takes every address is sent in the place of a script that is gone: kept for a year, the address would be lost.
#[test]
fn a_page_and_what_stands_in_for_a_missing_file_are_never_kept_for_a_year() {
    let cache = "\n[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n\n[[cache]]\nmatch = \"/\"\nttl = \"1y\"\nimmutable = true\n\n[[cache]]\nmatch = \"/shop/*\"\nttl = \"1h\"\n";
    for rules in [rules_of(&format!("{cache}\n[optimize]\nhashed_names = [\"/assets/*\"]\n")), rules_of(cache)] {
        for path in ["/assets/index-B3xK9aZq.js", "/", "/az/fw/engine-0a1b2c3d.wasm", "/_azl/rt/0a1b/host.js"] {
            assert_eq!(rules.dress(path, "index.html").cache_control, REVALIDATE, "{path}");
        }
        assert_eq!(rules.dress("/assets/demo.html", "assets/demo.html").cache_control, REVALIDATE);
        assert_eq!(rules.dress("/assets/latest.js", "assets/index-B3xK9aZq.js").cache_control, REVALIDATE, "the address stays and the file changes");
        assert_eq!(rules.dress("/assets/index-B3xK9aZq.js", "assets/index-B3xK9aZq.js").cache_control, "public, max-age=31536000, immutable");
        assert_eq!(rules.dress("/shop/a", "index.html").cache_control, "public, max-age=3600", "a time that the site gives its pages is its own choice");
    }
    let header = rules_of("\n[[header]]\nmatch = \"/*\"\nset = { Cache-Control = \"public, max-age=31536000, immutable\" }\n");
    assert_eq!(header.dress("/", "index.html").cache_control, "public, max-age=31536000, immutable", "and a header rule says what it says");
}

#[test]
fn header_rules_apply_in_order_and_a_later_one_replaces_an_earlier_one() {
    let rules = rules_of("\n[[header]]\nmatch = \"/*\"\nset = { Referrer-Policy = \"same-origin\", X-Robots-Tag = \"all\" }\n\n[[header]]\nmatch = \"/docs/*\"\nset = { X-Robots-Tag = \"noindex\", Cache-Control = \"public, max-age=5\" }\n");
    let page = rules.dress("/docs/a.html", "docs/a.html");
    assert_eq!(page.cache_control, "public, max-age=5", "a rule for Cache-Control replaces the cache policy");
    assert_eq!(page.extra, [("Referrer-Policy".to_string(), "same-origin".to_string()), ("X-Robots-Tag".to_string(), "noindex".to_string())]);
    let other = rules.dress("/a.html", "a.html");
    assert_eq!(other.extra, [("Referrer-Policy".to_string(), "same-origin".to_string()), ("X-Robots-Tag".to_string(), "all".to_string())]);
    assert_eq!(other.cache_control, REVALIDATE);
}

#[test]
fn an_app_that_needs_isolation_gets_the_two_headers_on_every_answer() {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    assert!(Rules::of(&meta).always().is_empty(), "a site that asks for no isolation gets no header for it");
    meta.client = Some(Declared { app: None, runtimes: Vec::new(), requires: vec!["opfs".to_string()] });
    assert!(Rules::of(&meta).always().is_empty(), "the other words are features of the browser, and the proxy adds no header for them");
    meta.client = Some(Declared { app: None, runtimes: Vec::new(), requires: vec!["opfs".to_string(), ISOLATION_WORD.to_string()] });
    let rules = Rules::of(&meta);
    assert_eq!(rules.always(), [("Cross-Origin-Opener-Policy".to_string(), "same-origin".to_string()), ("Cross-Origin-Embedder-Policy".to_string(), "require-corp".to_string())]);
    assert_eq!(rules.dress("/", "index.html").extra.len(), 2);
}

/// What the fast way asks before it answers from memory.
#[test]
fn a_path_with_a_limit_at_the_door_is_counted_and_one_for_the_app_is_not() {
    let options = Options { mode: Mode::Author, program_version: PROGRAM.to_string() };
    let mut meta = sitemeta::parse(&authored(""), &options, &SdtLimits::default()).unwrap();
    let rule = |pattern: &str, method: Option<&str>, app_only: bool| LimitRule {
        pattern: pattern.to_string(),
        method: method.map(str::to_string),
        per_address: Some(azlin_sdt::sitemeta_run::Rate { count: 5, per_seconds: 60 }),
        per_site: None,
        app_only,
    };
    meta.limits = vec![rule("/wp-login.php", Some("POST"), false), rule("/*", None, true)];
    let app = Rules::of(&meta);
    assert!(app.has_door_limits() && !app.is_counted("GET", "/wp-login.php") && !app.is_counted("GET", "/a") && app.is_counted("POST", "/wp-login.php"));
    assert_eq!(app.limits(At::App, "GET", "/a").iter().filter_map(|limit| Some(limit.per_address.as_ref()?.name.clone())).collect::<Vec<_>>(), ["/* (the app), 5 in 60 s for one address"]);
    assert_eq!(app.limits(At::Door, "POST", "/wp-login.php/x").iter().filter_map(|limit| Some(limit.per_address.as_ref()?.name.clone())).collect::<Vec<_>>(), ["POST /wp-login.php, 5 in 60 s for one address"]);
    meta.limits.push(rule("/downloads/*", Some("GET"), false));
    let downloads = Rules::of(&meta);
    for path in ["/downloads/a.zip", "/%64ownloads/a.zip", "//downloads/a.zip", "/x/../downloads/a.zip", "/downloads", "/bad%zz"] {
        assert!(downloads.is_counted("GET", path), "{path}");
    }
    assert!(!downloads.is_counted("GET", "/a.css") && !downloads.is_counted("POST", "/downloads/a.zip"));
    assert!(downloads.is_counted("HEAD", "/downloads/a.zip"), "the same work as a GET");
    meta.limits.remove(0);
    meta.limits.pop();
    assert!(!Rules::of(&meta).has_door_limits());
}

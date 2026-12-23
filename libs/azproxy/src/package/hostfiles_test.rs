use super::*;

const HOST: &str = "docs.example.org";

fn redirects(text: &str) -> HostRules {
    read(Some(text), None, HOST, &[], 0)
}

fn headers(text: &str, pages: &[&str]) -> HostRules {
    let pages: Vec<String> = pages.iter().map(|page| (*page).to_string()).collect();
    read(None, Some(text), HOST, &pages, 0)
}

fn row(rule: &Redirect) -> (&str, &str, u16) {
    (rule.from.as_str(), rule.to.as_str(), rule.status)
}

fn whys(rules: &HostRules) -> Vec<(usize, &str, &Why)> {
    rules.left.iter().map(|left| (left.line, left.what.as_str(), &left.why)).collect()
}

#[test]
fn the_example_of_the_makers_is_translated_whole() {
    let rules = redirects(
        "# comment\n/home301 / 301\n/home302 / 302\n/querystrings /?query=string 301\n/twitch https://twitch.tv\n/trailing /trailing/ 301\n/page/ /page2/#fragment 301\n/blog/* https://blog.my.domain/:splat\n/products/:code/:Name /products?code=:code&name=:Name\n",
    );
    assert_eq!(rules.left, []);
    let rows: Vec<(&str, &str, u16)> = rules.redirects.iter().map(row).collect();
    assert_eq!(
        rows,
        [
            ("/home301", "/", 301),
            ("/home302", "/", 302),
            ("/querystrings", "/?query=string", 301),
            ("/twitch", "https://twitch.tv", 302),
            ("/trailing", "/trailing/", 301),
            ("/page/", "/page2/#fragment", 301),
            ("/blog/*", "https://blog.my.domain/*", 302),
            ("/products/:code/:name", "/products?code=:code&name=:name", 302),
        ]
    );
}

#[test]
fn every_line_that_has_no_equal_is_named_with_its_reason() {
    let rules = redirects(
        "/blog/* /blog/404.html 404\n/shop id=:id /blog/:id 301\n/ /us 302 Country=us\n/* /preview/:splat 302 Cookie=preview\nother.example.com/* /blog/:splat 301\nhttps://docs.example.org/old /new 301\n/a/*/b /c\n/api/* https://api.example.com/:splat 200\n/x /y/:who\n/gone / 410\n/lonely\n/pre-:id /p\n/z nowhere\n",
    );
    assert_eq!(
        whys(&rules),
        [
            (1, "/blog/*", &Why::Status(404)),
            (2, "/shop", &Why::Query),
            (3, "/", &Why::Visitor),
            (4, "/*", &Why::Visitor),
            (5, "other.example.com/*", &Why::OtherHost),
            (7, "/a/*/b", &Why::Pattern),
            (8, "/api/*", &Why::Proxy),
            (9, "/x", &Why::Placeholder),
            (10, "/gone", &Why::Status(410)),
            (11, "/lonely", &Why::NotARule),
            (12, "/pre-:id", &Why::Pattern),
            (13, "/z", &Why::Target),
        ]
    );
    assert_eq!(rules.redirects.iter().map(row).collect::<Vec<_>>(), [("/old", "/new", 301)], "an address of the site itself is a path");
    assert_eq!(rules.left[1].text(), "_redirects line 2 (/shop) is not used: a rule does not look at the query of an address");
}

#[test]
fn a_page_for_every_address_and_one_for_missing_addresses() {
    let text = "/app/* /app/index.html 200!\n/* /404.html 404\n/* /index.html 200 # the app\n";
    let rules = read(Some(text), None, HOST, &["/404.html".to_string()], 0);
    assert_eq!(rules.rewrites, [("/app/*".to_string(), "/app/index.html".to_string()), ("/*".to_string(), "/index.html".to_string())]);
    assert_eq!((rules.not_found.as_deref(), rules.left.len()), (Some("/404.html"), 0));
    assert_eq!(whys(&redirects(text)), [(2, "/*", &Why::NoPage("/404.html".to_string()))], "a page that the site does not have");
}

#[test]
fn redirects_that_lead_in_a_circle_are_taken_out_and_named() {
    let rules = redirects("/a /b\n/c /d\n/b /a\n");
    assert_eq!(rules.redirects.iter().map(row).collect::<Vec<_>>(), [("/c", "/d", 302), ("/b", "/a", 302)]);
    assert_eq!(whys(&rules), [(1, "/a", &Why::Circle)]);
    assert_eq!(follow_redirects(&rules.redirects), Ok(()));
}

#[test]
fn more_rules_than_a_site_takes_are_named_one_by_one() {
    let text: String = (0..5).map(|at| format!("/a{at} /b\n")).collect();
    let rules = read(Some(&text), None, HOST, &[], MAX_RULES - 3);
    assert_eq!(rules.redirects.len(), 3);
    assert_eq!(whys(&rules), [(4, "/a3", &Why::TooMany), (5, "/a4", &Why::TooMany)]);
}

#[test]
fn headers_become_rules_and_the_others_are_named_without_their_value() {
    let rules = headers(
        "# all\n/*\n  X-Frame-Options: DENY\n  Strict-Transport-Security: max-age=1\n  Basic-Auth: anna:secret\n/secure/page\n\tReferrer-Policy: no-referrer\nhttps://docs.example.org/*.pdf\n  X-Robots-Tag: noindex\nhttps://:project.pages.dev/*\n  X-Robots-Tag: noindex\n",
        &[],
    );
    let set = |pattern: &str, name: &str, value: &str| (pattern.to_string(), vec![(name.to_string(), value.to_string())]);
    assert_eq!(rules.headers, [set("/*", "X-Frame-Options", "DENY"), set("/secure/page", "Referrer-Policy", "no-referrer"), set("*.pdf", "X-Robots-Tag", "noindex")]);
    assert_eq!(
        whys(&rules),
        [(4, "Strict-Transport-Security", &Why::HeaderName), (5, "Basic-Auth", &Why::HeaderName), (10, "https://:project.pages.dev/*", &Why::OtherHost), (11, "X-Robots-Tag", &Why::OtherHost)]
    );
    assert!(rules.left.iter().all(|left| !left.text().contains("secret")));
}

#[test]
fn values_that_are_joined_there_are_joined_here_where_a_rule_lies_inside_the_other() {
    let rules = headers("/*\n  X-Robots-Tag: noindex\n/static/*\n  X-Robots-Tag: nosnippet\n/static/a.css\n  ! X-Robots-Tag\n  X-Robots-Tag: all\n", &[]);
    let values: Vec<(&str, &str)> = rules.headers.iter().map(|(pattern, set)| (pattern.as_str(), set[0].1.as_str())).collect();
    assert_eq!(values, [("/*", "noindex"), ("/static/*", "noindex, nosnippet"), ("/static/a.css", "all")]);
    assert_eq!(rules.left, []);
    let rules = headers("/static/*\n  X-Robots-Tag: nosnippet\n/*\n  X-Robots-Tag: noindex\n/*.jpg\n  ! Content-Security-Policy\n", &[]);
    assert_eq!(whys(&rules), [(4, "X-Robots-Tag", &Why::Overlap), (6, "Content-Security-Policy", &Why::Detach)]);
}

#[test]
fn a_page_is_never_kept_for_good() {
    let good = "Cache-Control: public, max-age=31556952, immutable";
    let pages = ["/index.html", "/docs/start.html"];
    let rules = headers(&format!("/*\n  {good}\n/static/*\n  {good}\n/docs/:page\n  {good}\n/docs/start\n  Cache-Control: max-age=31536000\n/index.html\n  Cache-Control: max-age=60\n"), &pages);
    let kept: Vec<&str> = rules.headers.iter().map(|(pattern, _)| pattern.as_str()).collect();
    assert_eq!(kept, ["/static/*", "/index.html"], "files that are no pages, and a short time for a page");
    let page = |path: &str| Why::PageKept(path.to_string());
    assert_eq!(whys(&rules), [(2, "Cache-Control", &page("/index.html")), (6, "Cache-Control", &page("/docs/start.html")), (8, "Cache-Control", &page("/docs/start.html"))]);
    let empty = headers(&format!("/*\n  {good}\n"), &[]);
    assert_eq!(whys(&empty), [(2, "Cache-Control", &page("/*"))], "the whole site has pages, whether one is seen or not");
    // The later rule wins for the time, it is not joined.
    let rules = headers("/*\n  Cache-Control: max-age=0\n/fonts/*\n  Cache-Control: public, max-age=86400\n", &pages);
    assert_eq!(rules.headers[1].1[0].1, "public, max-age=86400");
}

#[test]
fn an_address_with_escapes_is_the_text_it_stands_for() {
    assert_eq!(pattern_of("/caf%C3%A9").unwrap().0, "/caf\u{e9}");
    assert_eq!(pattern_of("/a%2Fb").unwrap_err(), Why::Pattern);
    assert_eq!(target_of("/caf\u{e9}", "/x", &[]).unwrap(), "/caf%C3%A9");
    assert_eq!(target_of("https://example.com:8443/:splat", "/x/*", &[]).unwrap(), "https://example.com:8443/*");
    assert_eq!(target_of("//evil.example", "/x", &[]).unwrap_err(), Why::Target);
}

#[test]
fn what_no_file_says_is_no_rule_and_a_broken_file_is_no_panic() {
    assert_eq!(read(None, None, HOST, &[], 0), HostRules::default());
    for text in ["", "\u{0}\u{1}", "%%%%% %%%%", ":::: ::::", "/%zz /%", "/*:a /:", "! \n", "/x\n  :\n  : v\n  ! \n", "/a :splat 301\n"] {
        let rules = read(Some(text), Some(text), HOST, &["/%.html".to_string()], 0);
        assert!(rules.left.len() <= 12, "{text:?}");
    }
    let long = format!("/a {}\n", "/x".repeat(MAX_FILE_BYTES));
    assert!(redirects(&long).left.iter().any(|left| left.why == Why::TooMany));
}

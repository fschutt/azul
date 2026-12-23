use super::*;

fn rules() -> Rules {
    Rules::rows(
        &[("/", Again::Every(300), false), ("/blog/*", Again::Every(3600), true), ("/impressum", Again::Deploy, false), ("/konto/*", Again::Never, false)],
        Again::Every(3600),
        &["/", "/impressum", "/shop?cat=2"],
        200,
    )
}

fn none(_: &str) -> bool {
    false
}

#[test]
fn a_page_is_kept_as_its_rule_says() {
    let rules = rules();
    let again = |path: &str| rules.keeps(path, "", &none).map(|plan| plan.again);
    assert_eq!(again("/"), Some(Again::Every(300)));
    assert_eq!(again("/blog/x"), Some(Again::Every(3600)));
    assert_eq!(again("/impressum"), Some(Again::Deploy));
    assert_eq!(again("/konto/orders"), None);
    assert_eq!(again("/shop"), Some(Again::Every(3600)));
}

#[test]
fn a_query_makes_a_page_when_the_publisher_or_a_link_of_the_site_says_so() {
    let rules = rules();
    let linked = |name: &str| name == "page" || name == "s";
    assert!(rules.keeps("/blog/", "page=2", &linked).is_some());
    assert!(rules.keeps("/blog/", "page=2", &none).is_none());
    assert!(rules.keeps("/blog/", "page=2&x=1", &linked).is_none(), "a name that nobody links to");
    assert!(rules.keeps("/blog/", "page=1&page=2", &linked).is_none(), "one name twice");
    assert!(rules.keeps("/blog/", "s=x", &linked).is_none(), "a search is no page, also when a tag cloud links to one");
    assert!(rules.keeps("/shop", "cat=2", &none).is_some(), "the publisher wrote it");
    assert!(rules.keeps("/shop", "cat=3", &none).is_none());
    for name in ["_wpnonce", "preview_id", "csrf_token", "add-to-cart", "azp-preview", ""] {
        assert!(!rules.may_make_a_page(name), "{name}");
    }
}

#[test]
fn an_older_package_keeps_its_rules() {
    let cache = AppCache {
        ttl: 60,
        stale_while_revalidate: 600,
        stale_if_error: 3600,
        max_entry_kb: 512,
        max_mb: 8,
        max_variants_per_path: 8,
        ignore_query: vec!["utm_*".to_string()],
        bypass: vec!["/wp-admin/*".to_string(), "/wp-login.php".to_string()],
        bypass_query: vec!["s".to_string(), "preview*".to_string()],
        allow_cookies: vec!["azp-bucket".to_string()],
        warm: vec!["/".to_string(), "/?p=2".to_string(), "/".to_string()],
    };
    let rules = Rules::of_app_cache(&cache);
    let linked = |name: &str| ["x", "y", "add-to-cart"].contains(&name);
    let kept = Some(Plan { again: Again::Every(60), on_write: true });
    assert_eq!((rules.keeps("/a", "x=1&y=2", &linked), rules.keeps("/a", "", &none), rules.keeps("/", "p=2", &none)), (kept, kept, kept));
    assert_eq!((rules.keeps("/a", "x=1&vote=2", &linked), rules.keeps("/", "add-to-cart=20", &linked)), (None, None), "no page has a link to it, or it does something");
    for (path, query) in [("/wp-admin/edit.php", ""), ("/wp-login.php", ""), ("/", "s=hello"), ("/", "p=1&preview_id=3"), ("/", "add-to-cart=20"), ("/", "_wpnonce=1"), ("/cart/", "remove_item=x")] {
        assert_eq!(rules.keeps(path, query, &none), None, "{path}?{query}");
    }
    assert_eq!(rules.listed, ["/", "/?p=2"]);
    assert_eq!((rules.given_for(Again::Every(60)), rules.most_entry, rules.most_bytes, rules.pick), (600, 512 * 1024, 8 * 1024 * 1024, 0));
}

#[test]
fn an_old_copy_is_given_for_a_day_or_eight_times_its_time() {
    let rules = rules();
    assert_eq!(rules.given_for(Again::Every(300)), 86_400);
    assert_eq!(rules.given_for(Again::Every(86_400)), 8 * 86_400);
    assert_eq!(rules.given_for(Again::Deploy), u64::MAX);
}

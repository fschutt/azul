use super::*;

/// The plan of a page that no visitors spoke for.
fn keeps(rules: &Rules, path: &str, query: &str, linked: &dyn Fn(&str) -> bool) -> Option<Plan> {
    rules.keeps(path, query, &Known { linked, left_alone: &none, shared: false, named: false }).ok().map(|(plan, _)| plan)
}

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
    let again = |path: &str| keeps(&rules, path, "", &none).map(|plan| plan.again);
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
    assert!(keeps(&rules, "/blog/", "page=2", &linked).is_some());
    assert!(keeps(&rules, "/blog/", "page=2", &none).is_none());
    assert!(keeps(&rules, "/blog/", "page=2&x=1", &linked).is_none(), "a name that nobody links to");
    assert!(keeps(&rules, "/blog/", "page=1&page=2", &linked).is_none(), "one name twice");
    assert!(keeps(&rules, "/blog/", "s=x", &linked).is_none(), "a search is no page, also when a tag cloud links to one");
    assert!(keeps(&rules, "/shop", "cat=2", &none).is_some(), "the publisher wrote it");
    assert!(keeps(&rules, "/shop", "cat=3", &none).is_none());
    for name in ["_wpnonce", "preview_id", "csrf_token", "azp-preview", ""] {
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
        bypass_query: vec!["s".to_string(), "preview*".to_string(), "add-to-cart".to_string(), "remove_item".to_string()],
        allow_cookies: vec!["azp-bucket".to_string()],
        warm: vec!["/".to_string(), "/?p=2".to_string(), "/".to_string()],
    };
    let rules = Rules::of_app_cache(&cache);
    let linked = |name: &str| ["x", "y", "add-to-cart"].contains(&name);
    let kept = Some(Plan { again: Again::Every(60), on_write: true });
    assert_eq!((keeps(&rules, "/a", "x=1&y=2", &linked), keeps(&rules, "/a", "", &none), keeps(&rules, "/", "p=2", &none)), (kept, kept, kept));
    assert_eq!((keeps(&rules, "/a", "x=1&vote=2", &linked), keeps(&rules, "/", "add-to-cart=20", &linked)), (None, None), "no page has a link to it, or it does something");
    for (path, query) in [("/wp-admin/edit.php", ""), ("/wp-login.php", ""), ("/", "s=hello"), ("/", "p=1&preview_id=3"), ("/", "add-to-cart=20"), ("/", "_wpnonce=1"), ("/cart/", "remove_item=x")] {
        assert_eq!(keeps(&rules, path, query, &none), None, "{path}?{query}");
    }
    assert_eq!(rules.listed, ["/", "/?p=2"]);
    assert_eq!((rules.given_for(Again::Every(60)), rules.most_entry, rules.most_bytes, rules.pick), (600, 512 * 1024, 8 * 1024 * 1024, 0));
}

/// The names of one app stand in its template and not in this program: they have to hold there, whoever asks and whatever links to them.
#[test]
fn the_template_of_wordpress_keeps_no_page_of_its_admin_area() {
    let (_, text) = azlin_sdt::templates::render(azlin_sdt::templates::find("wordpress").unwrap(), "shop", None).into_iter().find(|(path, _)| path == azlin_sdt::sitefile::FILE).unwrap();
    let rules = Rules::of(&azlin_sdt::sitefile::parse(&text, env!("CARGO_PKG_VERSION")).unwrap().meta).expect("it keeps pages");
    let of = |path: &str, query: &str| rules.keeps(path, query, &Known { linked: &|_| true, left_alone: &none, shared: true, named: false }).is_ok();
    for path in ["/wp-admin/", "/wp-admin/edit.php", "/%77p-admin/edit.php", "/wp-login.php", "/wp-json/wp/v2/posts"] {
        assert!(!of(path, "") && !of(path, "x=1"), "{path}");
    }
    assert!(of("/2026/12/hello-world/", "") && of("/product/chair/", "size=2"), "its pages for everybody are kept");
}

#[test]
fn an_old_copy_is_given_for_a_day_or_eight_times_its_time() {
    let rules = rules();
    assert_eq!(rules.given_for(Again::Every(300)), 86_400);
    assert_eq!(rules.given_for(Again::Every(86_400)), 8 * 86_400);
    assert_eq!(rules.given_for(Again::Deploy), u64::MAX);
}

/// What the owner lists is a page, whatever its name says.
#[test]
fn a_deed_that_the_owner_lists_is_a_page() {
    let rules = Rules::rows(&[], Again::Every(60), &["/club/join"], 0);
    assert!(keeps(&rules, "/club/join", "", &none).is_some());
    assert!(keeps(&rules, "/club/invite", "", &none).is_none());
}

/// Several visitors make a page of one address, and of nothing that the publisher, the site or its sign-in keeps for itself.
#[test]
fn several_visitors_speak_for_one_address_and_for_no_name() {
    let rules = rules();
    let linked = |name: &str| name == "page";
    let alone = |name: &str| name == "wish";
    let says = |path: &str, query: &str, shared: bool| rules.keeps(path, query, &Known { linked: &linked, left_alone: &alone, shared, named: false }).map(|(_, says)| says);
    assert_eq!((says("/item", "id=7", false), says("/item", "id=7", true)), (Err(Why::NobodyLinks), Ok(Says::Visitors)));
    assert_eq!((says("/item", "page=2", true), says("/item", "", true), says("/shop", "cat=2", true)), (Ok(Says::Site), Ok(Says::Site), Ok(Says::Owner)));
    assert_eq!(says("/konto/orders", "id=7", true), Err(Why::Settings));
    assert_eq!(says("/item", "id=7&s=x", true), Err(Why::query("s")), "a search");
    assert_eq!(says("/item", "id=7&id=8", true), Err(Why::twice("id")));
    assert_eq!(says("/item", "id=7&wish=1", true), Err(Why::left_alone("wish")), "the site says that it does something");
    assert_eq!((says("/cart/", "id=7", true), says("/en/login", "to=x", true)), (Err(Why::NoLook), Err(Why::NoLook)));
    assert_eq!(says("/item/5/delete", "id=7", true), Err(Why::NoLook));
}

/// An app reads `%73` as `s`, and PHP a point as `_`: no other spelling makes a page of what is none.
#[test]
fn an_address_is_judged_as_the_app_reads_it() {
    let mut rules = rules();
    rules.bypass_names.extend(["add-to-cart".to_string(), "rest_route".to_string(), "tx_shop[add]".to_string()]);
    let alone = |name: &str| name == "wish";
    let says = |path: &str, query: &str| rules.keeps(path, query, &Known { linked: &none, left_alone: &alone, shared: true, named: false }).map(|(_, says)| says);
    for query in ["%73=x", "add%2Dto%2Dcart=20", "rest.route=/x", "rest%5Froute=/x", "+s=x", "%20s=x", "%ff=1", "_wp%6Eonce=1", "tx_shop[add]=5", "tx_shop%5Badd%5D=5"] {
        assert!(matches!(says("/item", query), Err(Why::Query(_))), "{query}");
    }
    assert!(["wi%73h=1", "wish[0]=1", "wish%5B0%5D=1"].iter().all(|query| matches!(says("/item", query), Err(Why::LeftAlone(_)))));
    assert_eq!((says("/c%61rt/", "id=7"), says("/k%6Fnto/orders", "id=7"), says("/%ff", "id=7")), (Err(Why::NoLook), Err(Why::Settings), Err(Why::Settings)));
    assert_eq!(says("/item", "tx_shop%5Bid%5D=5"), Ok(Says::Visitors), "only what the list has");
    assert_eq!((says("/caf%C3%A9", "id=7"), says("/item", "gr%C3%B6%C3%9Fe=7")), (Ok(Says::Visitors), Ok(Says::Visitors)));
}

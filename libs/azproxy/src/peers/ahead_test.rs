use std::sync::Arc;

use super::*;
use crate::answers::{ahead::Plain, Answers, Question};

fn request(target: &str, cookie: &str) -> Request {
    Request { method: "GET".to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: vec![("Cookie".to_string(), cookie.to_string())] }
}

fn texts(list: &[&str]) -> Vec<String> {
    list.iter().map(|text| (*text).to_string()).collect()
}

/// A site that says something of its cookies.
fn site(person: &[&str], visitor: &[&str]) -> Said {
    Said { harmless: Vec::new(), cookies: Cookies { person: texts(person), visitor: texts(visitor) } }
}

/// What the template of WordPress says.
fn wordpress() -> Said {
    let template = azlin_sdt::templates::find("wordpress").unwrap();
    let (_, text) = azlin_sdt::templates::render(template, "blog", None).into_iter().find(|(path, _)| path == azlin_sdt::sitefile::FILE).unwrap();
    Said::of(Some(&azlin_sdt::sitefile::parse(&text, "0.3.2").unwrap().meta))
}

#[test]
fn a_person_is_known_by_every_cookie_that_may_be_a_sign_in() {
    let said = Said::default();
    let of = |cookie: &str| Jar::of(&request("/", cookie), &said).map(|jar| jar.name());
    assert_eq!((of(""), of("_ga=1; CookieConsent=yes; azp-bucket=7; azp-fresh=1; azp-preview=x; __Host-azl-session=x"), of("sid=")), (None, None, None));
    let ann = of("sid=ann");
    assert!(ann.is_some());
    assert_eq!((of("_ga=2; sid=ann; azp-fresh=1"), of("sid=ann; sid=ann")), (ann, ann));
    assert_ne!(ann, of("sid=bob"));
    assert_ne!(ann, of("dis=ann"));
    assert_eq!(of("sid=ann; theme=dark"), of("theme=dark; sid=ann"), "in any order");
    assert_ne!(ann, of("sid=ann; theme=dark"), "nobody said that this one says nothing");
    let mut signed = request("/", "");
    signed.headers.push(("Authorization".to_string(), "Bearer ann".to_string()));
    let by_header = Jar::of(&signed, &said).map(|jar| jar.name());
    assert!(by_header.is_some() && by_header != ann);
    let allowed = Said { harmless: texts(&["theme"]), ..Said::default() };
    assert_eq!(Jar::of(&request("/", "theme=dark; sid=ann"), &allowed).map(|jar| jar.name()), ann);
}

#[test]
fn a_site_that_names_the_cookie_of_its_sign_in_knows_a_person_by_that_alone() {
    let said = site(&["sid"], &["currency"]);
    let of = |cookie: &str| Jar::of(&request("/", cookie), &said).map(|jar| jar.name());
    assert_eq!(of("sid=ann; mp_1_mixpanel=3; currency=EUR"), of("sid=ann; mp_1_mixpanel=4"));
    assert_eq!(of("mp_1_mixpanel=3"), None);
    assert!(!is_of_a_visitor(&request("/", "mp_1_mixpanel=3"), &said), "nobody knows this one, so nothing that is kept is for him");
    assert!(is_of_a_visitor(&request("/", "currency=EUR"), &said));
    // Said twice, the more careful one counts.
    let both = Said { harmless: texts(&["sid"]), cookies: Cookies { person: texts(&["sid"]), visitor: texts(&["sid"]) } };
    assert!(Jar::of(&request("/", "sid=ann"), &both).is_some() && !is_of_a_visitor(&request("/", "sid=ann"), &both));
}

#[test]
fn a_person_of_a_wordpress_is_known_by_the_cookie_of_the_sign_in_alone() {
    let said = wordpress();
    let of = |cookie: &str| Jar::of(&request("/", cookie), &said).map(|jar| jar.name());
    assert_eq!((of(""), of("wp-settings-time-1=2; wordpress_test_cookie=x")), (None, None));
    let ann = of("wordpress_logged_in_1=ann; wp-settings-time-1=2");
    assert!(ann.is_some());
    assert_eq!(ann, of("wp-settings-time-1=3; wordpress_logged_in_1=ann"));
    assert_ne!(ann, of("wordpress_logged_in_1=bob"));
}

#[test]
fn a_page_is_the_same_with_another_nonce_and_its_path_with_another_number() {
    let of = |target: &str| page(&request(target, ""));
    assert_eq!(of("/wp-admin/edit.php?post_type=page&_wpnonce=1").0, of("/wp-admin/edit.php?post_type=page&_wpnonce=2").0);
    assert_eq!(of("/list?csrf_token=1&_=5").0, of("/list?csrf_token=2&_=6").0);
    assert_ne!(of("/wp-admin/edit.php?post_type=page").0, of("/wp-admin/edit.php").0);
    assert_eq!(of("/wp-admin/post.php?post=1&action=edit").1, of("/wp-admin/post.php?post=2&action=edit").1);
    assert_eq!(of("/wp-admin/edit.php?_wp_http_referer=%2Fwp-admin%2Fedit.php").1, of("/wp-admin/edit.php").1);
    for route in ["/?rest_route=/wp/v2/", "/?rest_route=%2Fwp%2Fv2%2F", "/index.php?route=shop/"] {
        assert_eq!(of(&format!("{route}posts/6")).1, of(&format!("{route}posts/17")).1, "{route}");
        assert_ne!(of(&format!("{route}posts/6")).1, of(&format!("{route}users/6")).1, "{route}");
    }
}

#[test]
fn a_visitor_with_a_cart_is_nobody_and_one_who_may_be_signed_in_is_not() {
    let wordpress = wordpress();
    let is = |target: &str, cookie: &str| is_of_a_visitor(&request(target, cookie), &wordpress);
    assert!(is("/", "") && is("/?p=6", "sbjs_session=pgs%3D2") && is("/cart/", "woocommerce_cart_hash=1; wp_woocommerce_session_0a=t_1; cookie_notice_accepted=true"));
    assert!(is("/checkout/order-received/7/?key=wc_order_1", "") && is("/?s=login", ""), "the site says how a person is known");
    let mut watched = request("/", "");
    watched.headers.push(("X-Monitor".to_string(), "1".to_string()));
    assert!(is_of_a_visitor(&watched, &wordpress));
    for cookie in ["wordpress_logged_in_1=ann", "PHPSESSID=1", "session=1", "azp-fresh=1", "woocommerce_cart_hash=1; member=7", "wp-postpass_1=x", "__Host-azl-session=1"] {
        assert!(!is("/", cookie), "{cookie}");
    }
}

/// A WordPress that was packaged before a site could name its cookies, and an app that nobody knows.
#[test]
fn a_site_that_says_nothing_gives_nobody_a_kept_answer_who_may_be_signed_in() {
    let nothing = Said::default();
    let is = |target: &str, cookie: &str| is_of_a_visitor(&request(target, cookie), &nothing);
    assert!(is("/", "") && is("/?p=6", "_ga=1; sbjs_session=2; CookieConsent=yes"));
    for cookie in ["wordpress_logged_in_1=ann", "wordpress_sec_1=ann", "wp-postpass_1=x", "PHPSESSID=1", "sid=1", "laravel_session=1", "member=7", "flag"] {
        assert!(!is("/", cookie), "{cookie}");
    }
    for target in ["/wp-admin/admin-ajax.php?action=x", "/wp-admin", "/wp-login.php", "/xmlrpc.php", "/wp-cron.php?doing_wp_cron", "/wp-json/wp/v2/posts", "/?rest_route=/wp/v2/posts", "/blog/wp-json/wp/v2/posts", "/index.php/wp-json/", "/blog/wp%2Dcron.php", "/?p=1&rest%5Froute=/wp", "/?rest.route=/wp", "/?x[rest_route]=%2Fwp", "/%zz", "/?a=%zz", "/api/orders", "/shop-admin/", "/account/sign-in"] {
        assert!(!is(target, ""), "{target}");
    }
    assert!(is("/wp-administration/", "") && is("/how-to-login-to-your-account/", "") && is("/?p=1&utm_source=a", ""), "pages of the site");
    assert!(is("/list?page=2&orderby=price&keyword=shoes&design=7", ""));
    // Some apps have the session in the address, all paths in the query, or a page behind the site as a value.
    for target in ["/?sid=1", "/?osCsid=1", "/?zenid=1", "/?PHPSESSID=1", "/?%73id=1", "/?access_token=x", "/?apikey=1", "/order?key=wc_1", "/back?code=1&state=2", "/?user=ann", "/?mode=login", "/?page=admin", "/index.php?/orders/7", "/?%2Forders", "/?%zz=1"] {
        assert!(!is(target, ""), "{target}");
    }
    let mut post = request("/", "");
    post.method = "POST".to_string();
    assert!(!is_of_a_visitor(&post, &nothing));
    let mut plain = request("/", "");
    for header in ["Host", "User-Agent", "Accept", "Accept-Language", "Referer", "Sec-Fetch-Mode", "Sec-CH-UA-Platform", "Upgrade-Insecure-Requests", "If-None-Match", "CF-Connecting-IP", "CF-IPCountry", "X-Forwarded-For", "X-Real-IP", "Via", "DNT", "Alt-Used", "X-Amzn-Trace-Id", "X-Forwarded-Ssl"] {
        plain.headers.push((header.to_string(), "x".to_string()));
    }
    assert!(is_of_a_visitor(&plain, &nothing));
    for header in ["Authorization", "Proxy-Authorization", "X-WP-Nonce", "X-CSRF-Token", "X-Api-Key", "X-Forwarded-User", "X-Forwarded-Email", "Cf-Access-Authenticated-User-Email", "X-User-Id", "Sec-WebSocket-Protocol"] {
        let mut signed = request("/", "");
        signed.headers.push((header.to_string(), "x".to_string()));
        assert!(!is_of_a_visitor(&signed, &nothing), "{header}");
    }
}

#[test]
fn the_answer_says_how_a_person_is_known_from_now_on() {
    let said = Said::default();
    let of = |cookie: &str| Jar::of(&request("/", cookie), &said).unwrap();
    let after = |cookie: &str, lines: &str| of(cookie).after(format!("HTTP/1.1 200 OK\r\n{lines}\r\nSet-Cookie: sid=in the page\r\n").as_bytes());
    let new = Names::Also(of("sid=2; theme=dark").name());
    assert_eq!(after("sid=1; theme=dark", "Content-Type: text/html\r\n"), Names::Same);
    assert_eq!(after("sid=1; theme=dark", "Set-Cookie: sid=1; Path=/\r\n"), Names::Same);
    assert_eq!(after("sid=1; theme=dark", "set-cookie: sid=2; Path=/; Max-Age=7200; HttpOnly\r\n"), new);
    assert_eq!(after("sid=1; theme=dark", "Set-Cookie: sid=; Max-Age=0\r\nSet-Cookie: sid=2; Expires=Thu, 24 Dec 2026 10:00:00 GMT\r\n"), new, "the last line counts");
    assert_eq!(after("sid=1", "Set-Cookie: remember=me\r\n"), Names::Same, "with another cookie he may be somebody else");
    for over in ["sid=", "sid=x; Max-Age=0", "sid=x; max-age=-1", "sid=deleted; expires=Thu, 01-Jan-1970 00:00:01 GMT; path=/", "sid=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT"] {
        assert_eq!(after("sid=1; theme=dark", &format!("Set-Cookie: {over}\r\n")), Names::Ended, "{over}");
    }
    assert_eq!(of("sid=1").after(b"HTTP/1.1 200 OK"), Names::Same);
}

/// An app that is made up: its cookie is `sid`, it has another value in each answer, and nobody told the proxy of it.
#[test]
fn a_person_of_an_app_whose_cookie_changes_with_each_answer_has_his_questions_asked_ahead() {
    let answers = Arc::new(Answers::new(1 << 20));
    let said = Said::default();
    // Opens the page with a cookie: how many questions were asked ahead for it. The answer has the head that is given.
    let open = |cookie: &str, head: &str| {
        let request = request("/orders", cookie);
        let jar = Jar::of(&request, &said).unwrap();
        let (page, path) = page(&request);
        let who = Who { name: jar.name(), from: [192, 0, 2, 7].into() };
        let whose = Whose::Person(Ahead::begin(&answers, cookie.to_string(), who, page, path, false).unwrap(), jar);
        let visit = answers.ahead.visit(whose.name().unwrap()).unwrap();
        let waiting = visit.waiting();
        let question = Question { flags: 0, charset: 45, sets: Vec::new(), text: "SELECT 1 FROM orders".to_string(), counts: false };
        visit.saw(Plain { key: key_of([&b"orders"[..]].into_iter()), question, tables: vec!["orders".to_string()] });
        let mut out: Vec<u8> = Vec::new();
        let mut heard = Heard::new(&mut out, Some(&whose));
        [&b"HTTP/1.1 100 Continue\r\n\r\n"[..], head.as_bytes(), b"Set-Cookie: sid=9\r\n\r\n"].iter().for_each(|piece| heard.write_all(piece).unwrap());
        assert!(out.ends_with(b"sid=9\r\n\r\n"), "all of it goes on");
        waiting
    };
    let new = |value: u32| format!("HTTP/1.1 200 OK\r\nSet-Cookie: sid={value}; Path=/; HttpOnly\r\n\r\n");
    assert_eq!(open("sid=1", &new(2)), 0, "the first time");
    assert_eq!((open("sid=2", &new(3)), open("sid=3", &new(4)), open("sid=2", &new(5))), (1, 1, 1), "he is the same person, also with a request that was on its way");
    assert_eq!(open("sid=77", "HTTP/1.1 403 Forbidden\r\n\r\n"), 0);
    assert_eq!(open("sid=77", &new(78)), 0, "an answer that refuses is no page of somebody");
    assert_eq!(open("sid=4", "HTTP/1.1 302 Found\r\nSet-Cookie: sid=; Max-Age=0\r\n\r\n"), 1);
    assert_eq!(open("sid=5", &new(6)), 0, "he signed out");
}

use super::*;

fn request(method: &str, target: &str, cookie: &str) -> Request {
    let headers = if cookie.is_empty() { Vec::new() } else { vec![("cookie".to_string(), cookie.to_string())] };
    Request { method: method.to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers }
}

fn sets(names: &[&str]) -> Vec<(String, String)> {
    names.iter().map(|name| ("Set-Cookie".to_string(), format!("{name}=x; Path=/; HttpOnly"))).collect()
}

/// An app that nobody knows: the cookie that it gave for a sign-in counts, whatever its name is.
#[test]
fn who_writes_or_did_goes_first() {
    let people = People::new(&Cookies::default());
    assert_eq!(people.rank(&request("GET", "/list", "sid=1; _ga=2")), Rank::Reader);
    assert_eq!(people.rank(&request("POST", "/login", "")), Rank::First);
    // A cookie that everybody gets with a page says nothing of anybody.
    people.answered(&request("GET", "/", ""), &sets(&["lang"]));
    people.answered(&request("POST", "/login", ""), &sets(&["sid", "remember_82"]));
    for cookie in ["sid=1", "_ga=2; sid=7", "remember_82=z"] {
        assert_eq!(people.rank(&request("GET", "/list", cookie)), Rank::First, "{cookie}");
    }
    for cookie in ["", "lang=de", "_ga=1; x=sid", "sid2=1", "SID=1"] {
        assert_eq!(people.rank(&request("GET", "/list", cookie)), Rank::Reader, "{cookie}");
    }
    let mut program = request("GET", "/api/list", "");
    program.headers.push(("Authorization".to_string(), "Bearer x".to_string()));
    assert_eq!(people.rank(&program), Rank::First);
}

/// The runner started anew: nobody signed in since, and the ones who are signed in go first.
#[test]
fn the_cookies_that_a_site_names_count_from_the_first_request_on() {
    let people = People::new(&Cookies { person: vec!["wordpress_logged_in_*".to_string()], visitor: vec!["pll_language".to_string()] });
    assert_eq!(people.rank(&request("GET", "/wp-admin/", "a=1; wordpress_logged_in_0a=x")), Rank::First);
    assert_eq!(people.rank(&request("GET", "/", "pll_language=de; wordpress_test_cookie=1")), Rank::Reader);
    // A cart: its cookies come with the first thing that is put into it.
    let cart = request("GET", "/cart", "woocommerce_items_in_cart=1");
    assert_eq!(people.rank(&cart), Rank::Reader);
    people.answered(&request("POST", "/?wc-ajax=add_to_cart", ""), &sets(&["woocommerce_items_in_cart", "wp_woocommerce_session_0a"]));
    assert_eq!(people.rank(&cart), Rank::First);
}

#[test]
fn names_that_are_new_each_time_do_not_grow_the_list() {
    let people = People::new(&Cookies::default());
    let post = request("POST", "/", "");
    for number in 0..3 * MOST_NAMES {
        people.answered(&post, &sets(&["sid", &format!("form_{number}")]));
    }
    people.answered(&post, &sets(&[&"n".repeat(LONGEST + 1)]));
    assert_eq!(people.given.lock().unwrap().len(), MOST_NAMES);
    assert_eq!(people.rank(&request("GET", "/", "sid=1")), Rank::First, "the one that comes again and again stays");
    assert_eq!(people.rank(&request("GET", "/", "form_0=1")), Rank::Reader);
}

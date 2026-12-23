use super::*;

fn request(target: &str, cookie: &str) -> Request {
    Request { method: "GET".to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: vec![("Cookie".to_string(), cookie.to_string())] }
}

#[test]
fn a_person_is_known_by_the_cookie_of_the_sign_in_alone() {
    let of = |cookie: &str| person(&request("/", cookie));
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
    assert_ne!(of("/wp-admin/edit.php?post_type=page").0, of("/wp-admin/edit.php").0);
    assert_eq!(of("/wp-admin/post.php?post=1&action=edit").1, of("/wp-admin/post.php?post=2&action=edit").1);
    assert_eq!(of("/?rest_route=/wp/v2/posts/6").1, of("/?rest_route=/wp/v2/posts/17").1);
    assert_ne!(of("/?rest_route=/wp/v2/posts/6").1, of("/?rest_route=/wp/v2/users/6").1);
}

#[test]
fn a_visitor_with_a_cart_is_nobody_and_one_who_may_be_signed_in_is_not() {
    let is = |target: &str, cookie: &str| is_of_a_visitor(&request(target, cookie));
    assert!(is("/", "") && is("/?p=6", "sbjs_session=pgs%3D2") && is("/cart/", "woocommerce_cart_hash=1; wp_woocommerce_session_0a=t_1; cookie_notice_accepted=true"));
    for cookie in ["wordpress_logged_in_1=ann", "PHPSESSID=1", "session=1", "azp-fresh=1", "woocommerce_cart_hash=1; member=7", "wp-postpass_1=x"] {
        assert!(!is("/", cookie), "{cookie}");
    }
    for target in ["/wp-admin/admin-ajax.php?action=x", "/wp-admin", "/wp-cron.php?doing_wp_cron", "/wp-json/wp/v2/posts", "/?rest_route=/wp/v2/posts", "/blog/wp-json/wp/v2/posts", "/index.php/wp-json/", "/blog/wp%2Dcron.php", "/?p=1&rest%5Froute=/wp", "/?rest.route=/wp", "/%zz"] {
        assert!(!is(target, ""), "{target}");
    }
    assert!(is("/wp-administration/", ""), "a page of the site");
    let mut post = request("/", "");
    post.method = "POST".to_string();
    assert!(!is_of_a_visitor(&post));
    let mut signed = request("/", "");
    signed.headers.push(("Authorization".to_string(), "Basic x".to_string()));
    assert!(!is_of_a_visitor(&signed));
}

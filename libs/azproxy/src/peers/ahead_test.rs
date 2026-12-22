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

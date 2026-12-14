use super::*;
use serde_json::json;

fn request(id_head: &str, name: &str) -> Value {
    json!({"id": format!("{id_head}{}", "0".repeat(64 - id_head.len())), "name": name, "code": "123 456", "fp": "3f9a-0c11-77de-a402-9b5e"})
}

#[test]
fn the_notification_says_who_wants_to_join_with_both_numbers_and_no_button() {
    let n = notice(&request("a1b2c3d4e5f6", "mac")).unwrap();
    assert_eq!(n.id, "azci-join-a1b2c3d4e5f6");
    assert_eq!(n.title, "mac runner wants to join the mesh");
    assert_eq!(n.body, "Code 123 456, fingerprint 3f9a-0c11-77de-a402-9b5e. Open AzCI to compare both screens.");
}

#[test]
fn a_name_is_cleaned_and_cut() {
    assert_eq!(clean("pc\u{7}\n1"), "pc1");
    assert_eq!(clean(&"x".repeat(100)).len(), MAX_NAME);
    assert_eq!(clean(" \u{1b}[31m "), "[31m", "control characters go, the rest stays");
    assert_eq!(clean(""), "machine");
    assert_eq!(clean("\u{0}\u{1}"), "machine");
    assert_eq!(clean("l\u{e4}ptop").chars().count(), 6, "characters, not bytes");
}

#[test]
fn a_request_without_an_id_that_is_hex_is_not_told() {
    assert_eq!(notice(&json!({"name": "mac"})), None);
    assert_eq!(notice(&json!({"id": "not hex at all", "name": "mac"})), None);
    assert_eq!(notice(&json!({"id": "abc", "name": "mac"})), None);
}

#[test]
fn each_request_is_told_once_and_withdrawn_when_it_is_gone() {
    let mut told = HashSet::new();
    let (a, b) = (request("a1b2c3d4e5f6", "mac"), request("0123456789ab", "pc"));
    let (post, withdraw) = plan(&[a.clone()], &mut told);
    assert_eq!(post.len(), 1);
    assert!(withdraw.is_empty());
    // a tick later: nothing new
    let (post, withdraw) = plan(&[a.clone()], &mut told);
    assert!(post.is_empty() && withdraw.is_empty());
    // a second machine asks
    let (post, withdraw) = plan(&[a.clone(), b.clone()], &mut told);
    assert_eq!(post.len(), 1);
    assert_eq!(post[0].id, "azci-join-0123456789ab");
    assert!(withdraw.is_empty());
    // the first was answered or expired
    let (post, withdraw) = plan(&[b.clone()], &mut told);
    assert!(post.is_empty());
    assert_eq!(withdraw, vec!["azci-join-a1b2c3d4e5f6".to_string()]);
    // none are open
    let (post, withdraw) = plan(&[], &mut told);
    assert!(post.is_empty());
    assert_eq!(withdraw, vec!["azci-join-0123456789ab".to_string()]);
    assert!(told.is_empty());
    // the same machine asks again later: told again
    let (post, _) = plan(&[a], &mut told);
    assert_eq!(post.len(), 1);
}

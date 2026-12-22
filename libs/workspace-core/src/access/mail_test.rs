use super::*;

#[test]
fn a_request_with_a_line_break_or_the_end_mark_cannot_leave_the_script() {
    let body = json!({"x": "a\nAZBODY\necho out"});
    let script = jmap_script(&[body], "").unwrap();
    assert_eq!(script.lines().filter(|l| *l == "AZBODY").count(), 1, "only the end mark of the script itself");
    assert!(!script.lines().any(|l| l.starts_with("echo out")));
}

#[test]
fn a_new_password_is_made_on_the_server_and_never_printed() {
    let script = jmap_script(&[json!({"secret": PASSWORD})], "").unwrap();
    assert!(script.contains("/dev/urandom"));
    assert!(!script.contains("AZ-SECRET"));
    assert!(!jmap_script(&[json!({})], "").unwrap().contains("PASSWORD=$("), "a look makes none");
}

fn answers(value: Value) -> Answers {
    Answers { calls: calls_of(&json!({"methodResponses": value})), push: None, said: Secret::new("") }
}

#[test]
fn a_refusal_is_never_read_as_an_empty_list() {
    let refused = answers(json!([["error", {"type": "forbidden"}, "g"]]));
    let off = refused.list("g", "x:OAuthGrant/get").unwrap_err();
    assert_eq!(off.why.get("detail"), Some("x:OAuthGrant/get: forbidden"));
    assert!(answers(json!([])).list("g", "x:OAuthGrant/get").is_err(), "no answer at all");
    assert!(answers(json!([["x:OAuthGrant/get", {"accountId": "a"}, "g"]])).list("g", "x:OAuthGrant/get").is_err(), "an answer without a list");
}

#[test]
fn the_push_subscriptions_are_deleted_as_the_account_itself() {
    let lines = push_snippet("anna@one.example");
    assert!(lines.contains("'anna@one.example' \"$PASSWORD\"") && lines.contains("PushSubscription/set"));
    assert!(!lines.contains("cli.env"), "an administrator is shown an empty list");
}

#[test]
fn gone_already_is_fine_and_every_other_refusal_is_not() {
    let gone = answers(json!([["x:ApiKey/set", {"notDestroyed": {"c": {"type": "notFound"}}}, "k0"]]));
    assert!(gone.all_set("k0", "x:ApiKey/set").is_ok());
    let kept = answers(json!([["x:ApiKey/set", {"notDestroyed": {"c": {"type": "forbidden"}}}, "k0"]]));
    assert!(kept.all_set("k0", "x:ApiKey/set").is_err());
    let not = answers(json!([["x:Account/set", {"notUpdated": {"c": {"type": "notFound"}}}, "s"]]));
    assert!(not.all_set("s", "x:Account/set").is_err());
}

#[test]
fn the_same_name_at_two_domains_is_two_people() {
    let account = |id: &str, address: &str| Account { id: id.into(), address: address.into(), description: String::new(), credentials: serde_json::from_value(json!({"0": {"@type": "Password", "credentialId": id}, "1": {"@type": "AppPassword", "credentialId": "z", "description": "phone"}})).unwrap() };
    let seen = seen_of(&[account("a", "anna@one.example"), account("b", "anna@two.example")], &[], &[], false);
    let of = |address: &str| seen.entries.iter().filter(|e| e.person.as_deref() == Some(address)).map(|e| e.item.id.as_str()).collect::<Vec<_>>();
    assert_eq!(of("anna@one.example"), ["anna@one.example", "a/z"]);
    assert_eq!(of("anna@two.example"), ["anna@two.example", "b/z"]);
}

#[test]
fn the_mark_is_its_own_word_and_another_one_each_time() {
    let account = |description: &str| Account { id: "a".into(), address: "a@b.example".into(), description: description.into(), credentials: Map::new() };
    let (one, two) = (new_mark().unwrap(), new_mark().unwrap());
    assert_ne!(one, two);
    assert_eq!(mark_of(&account(&format!("{one} Reception"))), one);
    assert_eq!(mark_of(&account("Reception azlin-locked-1")), "", "only at the start");
    assert_eq!(mark_of(&account("")), "");
}

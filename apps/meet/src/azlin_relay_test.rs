use super::*;

#[test]
fn it_is_asked_once_each_time_the_settings_open() {
    let mut looked = Looked::default();
    let asked: Vec<bool> = [false, true, true, false, true].map(|open| looked.opened(open)).to_vec();
    assert_eq!(asked, [false, true, false, false, true]);
}

#[test]
fn only_a_relay_that_says_it_is_well_counts() {
    let answer = |status: u16, body: &str| Ok((status, Json::parse(AzString::from(body)).into_result().ok()));
    assert_eq!(found(&answer(200, r#"{"status":"ok","version":"1.6.0"}"#)), AzlinRelay::Reachable);
    for (status, body) in [(200, "<html>Sign in</html>"), (200, "{}"), (200, r#"{"status":"error"}"#), (503, r#"{"status":"ok"}"#)] {
        assert_eq!(found(&answer(status, body)), AzlinRelay::NotReachable, "{status} {body}");
    }
    assert_eq!(found(&Err(String::from("no such host"))), AzlinRelay::NotReachable);
}

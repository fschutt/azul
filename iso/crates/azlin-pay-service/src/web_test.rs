use super::*;

/// The address of a request names the order of somebody.
#[test]
fn a_log_line_has_the_host_and_not_the_order() {
    for (url, shown) in [
        (
            "https://api.example/v1/orders/cs_1?a=b",
            "https://api.example",
        ),
        ("https://api.example:8443/", "https://api.example:8443"),
        ("https://api.example?order=cs_1", "https://api.example"),
        ("https://api.example", "https://api.example"),
        ("cs_1/x", "cs_1"),
    ] {
        assert_eq!(origin(url), shown);
    }
}

#[test]
fn a_future_that_waits_fails_the_call() {
    assert!(matches!(at_once(async { 7 }), Ok(7)));
    assert!(at_once(std::future::pending::<()>()).is_err());
}

#[test]
fn a_host_without_a_reason_is_not_taken() {
    let host = "db.example".to_string();
    assert!(Web::new([(&host, &String::new())]).is_err());
    assert!(Web::new([(&host, &"it has none yet".to_string())]).is_ok());
}

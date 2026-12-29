use super::*;

/// The app and the program can be of different ages, so what goes between them is written down here once.
#[test]
fn an_order_has_this_form_on_the_way() {
    let port = Port { protocol: Protocol::Tcp, number: 443 };
    for (order, json) in [
        (Order::LookAround, r#""look-around""#),
        (Order::LockDown { open: BTreeSet::from([port]) }, r#"{"lock-down":{"open":[{"protocol":"tcp","number":443}]}}"#),
        (Order::ClosePort { port }, r#"{"close-port":{"port":{"protocol":"tcp","number":443}}}"#),
        (
            Order::Mail(mail::Order::AddMailbox { address: "anna@example.org".to_string().try_into().unwrap(), password: mail::NewPassword::FromServer }),
            r#"{"mail":{"add-mailbox":{"address":"anna@example.org","password":"from-server"}}}"#,
        ),
        (
            Order::Mail(mail::Order::NewPassword { address: "anna@example.org".to_string().try_into().unwrap(), others: mail::Others::End }),
            r#"{"mail":{"new-password":{"address":"anna@example.org","others":"end"}}}"#,
        ),
        (Order::Mail(mail::Order::NewAdministrator), r#"{"mail":"new-administrator"}"#),
    ] {
        assert_eq!(serde_json::to_string(&order).unwrap(), json);
        assert_eq!(serde_json::from_str::<Order>(json).unwrap(), order);
    }
}

#[test]
fn a_port_that_is_none_is_no_order() {
    for port in [
        r#"{"protocol":"tcp","number":65536}"#,
        r#"{"protocol":"tcp","number":-1}"#,
        r#"{"protocol":"tcp","number":"22; drop"}"#,
        r#"{"protocol":"tcp } accept","number":22}"#,
        r#"{"protocol":"tcp","number":22,"from":"0.0.0.0/0"}"#,
    ] {
        assert!(serde_json::from_str::<Order>(&format!(r#"{{"open-port":{{"port":{port}}}}}"#)).is_err(), "{port}");
    }
}

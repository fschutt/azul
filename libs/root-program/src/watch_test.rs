use azlin_orders::testing::HOSTILE;

use super::*;
use crate::Order as RootOrder;

/// The app and the program can be of different ages, so what goes between them is written down here once.
#[test]
fn an_order_for_the_graphs_has_this_form_on_the_way() {
    let host = DnsName::try_from("mail.example.org".to_string()).unwrap();
    for (order, json) in [
        (Order::Look { server: Server::Mail }, r#"{"watch":{"look":{"server":"mail"}}}"#),
        (Order::LookMail { host: host.clone() }, r#"{"watch":{"look-mail":{"host":"mail.example.org"}}}"#),
        (Order::LookReputation { names: vec![host.clone()], domain: host.clone() }, r#"{"watch":{"look-reputation":{"names":["mail.example.org"],"domain":"mail.example.org"}}}"#),
        (Order::Knock { hosts: vec![host] }, r#"{"watch":{"knock":{"hosts":["mail.example.org"]}}}"#),
        (Order::History { since: 7 }, r#"{"watch":{"history":{"since":7}}}"#),
        (Order::Timer, r#"{"watch":"timer"}"#),
        (Order::SetTimer, r#"{"watch":"set-timer"}"#),
    ] {
        let order = RootOrder::Watch(order);
        assert_eq!(serde_json::to_string(&order).unwrap(), json);
        assert_eq!(serde_json::from_str::<RootOrder>(json).unwrap(), order);
    }
}

#[test]
fn a_name_that_is_none_and_a_time_that_is_none_are_no_order() {
    for text in HOSTILE {
        let json = serde_json::json!({ "watch": { "look-mail": { "host": text } } }).to_string();
        assert!(serde_json::from_str::<RootOrder>(&json).is_err(), "{json}");
        let json = serde_json::json!({ "watch": { "knock": { "hosts": [text] } } }).to_string();
        assert!(serde_json::from_str::<RootOrder>(&json).is_err(), "{json}");
        let json = serde_json::json!({ "watch": { "look-reputation": { "names": [text], "domain": "example.org" } } }).to_string();
        assert!(serde_json::from_str::<RootOrder>(&json).is_err(), "{json}");
        let json = serde_json::json!({ "watch": { "history": { "since": text } } }).to_string();
        assert!(serde_json::from_str::<RootOrder>(&json).is_err(), "{json}");
    }
}

#[test]
fn only_the_order_that_sets_the_timer_counts_as_a_change() {
    let host = DnsName::try_from("mail.example.org".to_string()).unwrap();
    for order in [Order::Look { server: Server::Other }, Order::LookMail { host: host.clone() }, Order::LookReputation { names: Vec::new(), domain: host.clone() }, Order::Knock { hosts: vec![host] }, Order::History { since: 0 }, Order::Timer] {
        assert_eq!(order.does(), Does::Looks, "{order:?}");
    }
    assert_eq!(Order::SetTimer.does(), Does::Changes);
}

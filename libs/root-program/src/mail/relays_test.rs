use azlin_orders::testing::HOSTILE;

use super::*;
use crate::mail::Order;

fn relay(domain: &str, user: &str, password: &str) -> Relay {
    Relay {
        domain: DnsName::try_from(domain.to_string()).unwrap(),
        host: Host::try_from("smtp.example.net").unwrap(),
        port: NonZeroU16::new(587).unwrap(),
        tls: Tls::StartTls,
        user: user.to_string(),
        password: SecretText::new(password.to_string()),
    }
}

#[test]
fn an_order_has_each_domain_once_and_a_sign_in_for_each_relay() {
    let good = Relays::try_from(vec![relay("a.example", "anna", "pa ss'\"$(id)"), relay("b.example", "anna", "x")]).unwrap();
    let order = Order::SetRelays { relays: good };
    assert_eq!(serde_json::from_slice::<Order>(&serde_json::to_vec(&order).unwrap()).unwrap(), order);
    assert!(!format!("{order:?}").contains("pa ss"));

    let many: Vec<Relay> = (0..=RELAYS_MOST).map(|number| relay(&format!("d{number}.example"), "anna", "x")).collect();
    assert_eq!(Relays::try_from(many), Err(NoRelays::TooMany));
    // the same domain, written in two ways
    let twice = vec![relay("a.example", "anna", "x"), relay("A.Example", "bert", "y")];
    assert_eq!(Relays::try_from(twice.clone()), Err(NoRelays::Twice));
    assert!(serde_json::from_value::<Relays>(serde_json::to_value(vec![relay("a.example", "anna", "x"); 2]).unwrap()).is_err());
    let long = "x".repeat(SECRET_MOST + 1);
    for (user, password) in [("", "x"), ("anna", ""), ("anna\n", "x"), ("anna", "x\r\nQUIT"), ("anna", "\0"), ("anna", long.as_str()), (long.as_str(), "x")] {
        assert_eq!(Relays::try_from(vec![relay("a.example", user, password)]), Err(NoRelays::SignIn), "{user:?} {password:?}");
    }
}

#[test]
fn a_domain_or_a_host_that_is_none_does_not_read() {
    let order = serde_json::to_value(Relays::try_from(vec![relay("a.example", "anna", "x")]).unwrap()).unwrap();
    assert!(serde_json::from_value::<Relays>(order.clone()).is_ok());
    for hostile in HOSTILE.iter().chain(&["a.example' || true || sender_domain == 'b.example"]) {
        for (field, value) in [("domain", serde_json::json!(hostile)), ("host", serde_json::json!({ "name": hostile })), ("host", serde_json::json!({ "address": hostile }))] {
            let mut order = order.clone();
            order[0][field] = value;
            assert!(serde_json::from_value::<Relays>(order).is_err(), "{field}: {hostile:?}");
        }
    }
    for (field, value) in [("port", serde_json::json!(0)), ("port", serde_json::json!(70000)), ("tls", serde_json::json!("none")), ("more", serde_json::json!(1))] {
        let mut order = order.clone();
        order[0][field] = value;
        assert!(serde_json::from_value::<Relays>(order).is_err(), "{field}");
    }
}

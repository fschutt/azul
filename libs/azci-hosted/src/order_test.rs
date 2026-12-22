use super::*;

fn order() -> Order {
    Order {
        account: "net".into(),
        project: "azul".into(),
        job: "j1".into(),
        class: "linux-x86-64".into(),
        spec: format!("sha384:{}", "0".repeat(96)),
        cpu_s: 0,
        known: false,
        lease_s: 600,
    }
}

#[test]
fn an_order_nobody_could_take_is_not_sent() {
    let (body, asked) = order().request().unwrap();
    assert_eq!(body, asked.hold);
    let hold: HoldRequest = serde_json::from_str(&body).unwrap();
    assert_eq!((hold.cpu_s, hold.known), (1, false), "an estimate of nothing is one second");
    for bad in [Order { spec: "x".into(), ..order() }, Order { lease_s: 0, ..order() }, Order { lease_s: MAX_LEASE_S + 1, ..order() }] {
        assert!(bad.request().is_err());
    }
}

#[test]
fn a_refusal_for_money_ends_with_nine_and_every_other_with_two() {
    let list = NodeList {
        serial: 1,
        issued_at: 0,
        expires_at: 1,
        entry: crate::keys::Public { suite: 3, keys: String::new() },
        ticket: crate::keys::Public { suite: 3, keys: String::new() },
        nodes: Vec::new(),
    };
    let said = |status, body: &str| order().placed(&list, "me", status, body.as_bytes(), 0).unwrap_err();
    let money = said(402, r#"{"code": "spend_limit", "message": "Spend limit reached: 4.96 of 5.00 USD used."}"#);
    assert_eq!((money.exit, money.later), (9, false));
    assert!(money.line.starts_with("Spend limit reached"));
    let full = said(503, r#"{"code": "no_free_server", "message": "No server is free right now. Nothing was charged."}"#);
    assert_eq!((full.exit, full.later), (2, true));
    assert_eq!(said(502, "<html>").line, "ci.azlin.io answered 502.");
    assert!(said(200, "{}").line.contains("not believed"));
}

#[test]
fn both_names_of_the_hosted_network_are_known() {
    assert!(crate::is_hosted_network("azlin") && crate::is_hosted_network("ci.azlin.io") && crate::is_hosted_network(" CI.Azlin.io "));
    assert!(!crate::is_hosted_network("home") && !crate::is_hosted_network("azlin.io"));
}

use azlin_orders::testing::HOSTILE;

use super::*;

#[test]
fn an_order_with_a_hostile_name_does_not_read() {
    let name = |text: &str| DnsName::try_from(text.to_string()).unwrap();
    let order = Order::SetUp { version: Version { major: 1, minor: 4, patch: 0 }, domain: name("example.org"), host: name("mail.example.org") };
    let text = serde_json::to_string(&order).unwrap();
    assert_eq!(serde_json::from_str::<Order>(&text).unwrap(), order);
    for hostile in HOSTILE {
        for good in ["1.4.0", "example.org", "mail.example.org"] {
            let text = text.replace(&serde_json::to_string(good).unwrap(), &serde_json::to_string(hostile).unwrap());
            assert!(serde_json::from_str::<Order>(&text).is_err(), "{hostile:?} for {good}");
        }
    }
}

/// An admin cannot put a program on the server, and cannot see the password that opens everything in the mail server.
#[test]
fn an_admin_brings_no_program() {
    let bring = Order::Bring { version: Version { major: 1, minor: 4, patch: 0 }, sha384: Digest::of(b"archive"), bytes: 7 };
    assert_eq!((bring.least(), Order::ShowAdministrator.least(), Order::Restart.least()), (Role::Owner, Role::Owner, Role::Admin));
    assert_eq!((Order::DeleteOldData.least(), Order::DeleteOldData.does()), (Role::Owner, Does::Changes));
}

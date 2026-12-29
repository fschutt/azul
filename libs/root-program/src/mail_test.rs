use azlin_orders::testing::HOSTILE;

use super::*;

fn address(text: &str) -> Result<Address, NoAddress> {
    Address::try_from(text.to_string())
}

#[test]
fn an_address_is_two_plain_names() {
    let anna = address("Anna.Berg+news@Mail.Example.org").unwrap();
    assert_eq!((anna.local(), anna.domain(), anna.to_string().as_str()), ("anna.berg+news", "mail.example.org", "anna.berg+news@mail.example.org"));
    let long = format!("{}@example.org", "a".repeat(65));
    for bad in ["", "@", "anna", "anna@", "@example.org", "a@b@c", "a b@example.org", "../x@example.org", "a..b@example.org", "a/b@example.org", ".a@example.org", "-a@example.org", "a@-b", "a@b.", "ä@example.org", "a@example.org\n", "a\0@b", &long] {
        assert_eq!(address(bad), Err(NoAddress), "{bad:?}");
    }
    for hostile in HOSTILE {
        assert_eq!(address(&format!("{hostile}@example.org")), Err(NoAddress), "{hostile:?}");
        assert_eq!(address(&format!("anna@{hostile}")), Err(NoAddress), "{hostile:?}");
    }
}

#[test]
fn an_order_with_a_bad_address_does_not_read() {
    let order = Order::AddMailbox { address: address("anna@example.org").unwrap(), password: NewPassword::FromServer };
    let text = serde_json::to_string(&order).unwrap();
    assert_eq!(text, r#"{"add-mailbox":{"address":"anna@example.org","password":"from-server"}}"#);
    assert_eq!(serde_json::from_str::<Order>(&text).unwrap(), order);
    assert!(serde_json::from_str::<Order>(&text.replace("anna@", "../anna@")).is_err());
    assert!(!format!("{:?}", NewPassword::Is { password: SecretText::new("hunter2".into()) }).contains("hunter2"));
}

#[test]
fn a_mark_has_one_form() {
    let mark = Mark::made(&[0, 1, 2, 3, 4, 5, 6, 255]);
    assert_eq!(mark.as_str(), "azlin-locked-00010203040506ff");
    assert_eq!(serde_json::from_str::<Mark>(&serde_json::to_string(&mark).unwrap()).unwrap(), mark);
    assert_eq!(Mark::of("azlin-locked-00010203040506ff Anna Berg"), Some(mark));
    for bad in ["", " ", "Anna azlin-locked-00010203040506ff", "azlin-locked-", "azlin-locked-00010203040506FF", "azlin-locked-00010203040506ff0", "azlin-locked-$(reboot)"] {
        assert_eq!(Mark::of(bad), None, "{bad:?}");
    }
}

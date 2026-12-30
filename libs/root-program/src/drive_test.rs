use azlin_orders::testing::HOSTILE;

use super::*;

fn text<T: TryFrom<String>>(text: &str) -> Result<T, T::Error> {
    T::try_from(text.to_string())
}

#[test]
fn a_value_that_could_be_something_else_is_no_value() {
    // a name is only ever a text in a JSON file, so one that begins like an option is no danger
    for hostile in HOSTILE.iter().filter(|hostile| **hostile != "-rf") {
        assert!(text::<Name>(hostile).is_err(), "{hostile:?}");
    }
    for hostile in HOSTILE {
        assert!(text::<Endpoint>(hostile).is_err() && text::<Endpoint>(&format!("https://{hostile}")).is_err(), "{hostile:?}");
        assert!(text::<KeyId>(hostile).is_err(), "{hostile:?}");
        assert!(text::<Base64>(hostile).is_err(), "{hostile:?}");
    }
    // a signed request never goes without TLS
    assert!(text::<Endpoint>("http://storage.example.org").is_err());
    assert!(text::<Endpoint>("https://anna:secret@storage.example.org").is_err());
    for fine in ["https://storage.example.org", "https://storage.example.org:8443", "https://[2001:db8::1]:9000", "https://example.org/s3"] {
        assert!(text::<Endpoint>(fine).is_ok(), "{fine}");
    }
    assert!(Seconds::try_from(Seconds::MOST).is_ok() && Seconds::try_from(Seconds::MOST + 1).is_err());
}

#[test]
fn a_key_has_no_space_and_no_line_break() {
    let key = |id: &str, secret: &str| Key { id: SecretText::new(id.to_string()), secret: SecretText::new(secret.to_string()) };
    // every sign of a keyboard can be in one, also the quotes
    assert_eq!(key("AKIAEXAMPLE", "a'b\"c$(d)`e`+/=").check(), Ok(()));
    for unfit in ["", " a", "a\nb", "ä", "\u{0}"] {
        assert_eq!(key(unfit, "secret").check(), Err(KeyPart::Id), "{unfit:?}");
        assert_eq!(key("AKIAEXAMPLE", unfit).check(), Err(KeyPart::Secret), "{unfit:?}");
    }
    assert_eq!(key("AKIAEXAMPLE", &"s".repeat(Key::MOST + 1)).check(), Err(KeyPart::Secret));
}

#[test]
fn rules_travel_by_mailbox_and_there_are_not_too_many() {
    let address = |local: &str| text::<Address>(&format!("{local}@example.org")).unwrap();
    let day = Seconds::try_from(86_400).unwrap();
    let rules = Rules::try_from(BTreeMap::from([(address("anna"), Then::Stays), (address("bob"), Then::Goes { after: day, old: OldMail::Stays })])).unwrap();
    let json = serde_json::to_string(&rules).unwrap();
    assert_eq!(json, r#"{"anna@example.org":"stays","bob@example.org":{"goes":{"after":86400,"old":"stays"}}}"#);
    assert_eq!(serde_json::from_str::<Rules>(&json).unwrap(), rules);
    assert!(serde_json::from_str::<Rules>(r#"{"anna@example.org/../x":"stays"}"#).is_err());
    assert!(serde_json::from_str::<Rules>(r#"{"anna@example.org":{"goes":{"after":99999999,"old":"stays"}}}"#).is_err());
    let many = (0..=Rules::MOST).map(|number| (address(&format!("p{number}")), Then::Stays)).collect::<BTreeMap<_, _>>();
    assert!(Rules::try_from(many).is_err());
}

#[test]
fn a_program_comes_from_an_owner_and_with_its_file() {
    let version = text::<Version>("0.5.0").unwrap();
    let order = Order::Bring { version, sha384: Digest::of(b"program"), bytes: 7 };
    assert_eq!((order.attached(), order.least(), order.does()), (Attached::File { sha384: Digest::of(b"program"), bytes: 7 }, Role::Owner, Does::Changes));
    let text = serde_json::to_string(&order).unwrap();
    assert_eq!(serde_json::from_str::<Order>(&text).unwrap(), order);
    for hostile in HOSTILE {
        let hostile = serde_json::to_string(hostile).unwrap();
        assert!(serde_json::from_str::<Order>(&text.replace("\"0.5.0\"", &hostile)).is_err(), "{hostile}");
    }
}

#[test]
fn only_the_orders_that_bring_mail_or_a_program_have_a_file() {
    let address = text::<Address>("anna@example.org").unwrap();
    let order = Order::BringBack { address: address.clone(), sha384: Digest::of(b"copies"), bytes: 5 };
    assert_eq!(order.attached(), Attached::File { sha384: Digest::of(b"copies"), bytes: 5 });
    assert_eq!(Order::StopDeleting { address }.attached(), Attached::Nothing);
}

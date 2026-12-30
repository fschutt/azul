use azlin_orders::testing::HOSTILE;

use super::*;

fn text<T: TryFrom<String>>(text: &str) -> Result<T, T::Error> {
    T::try_from(text.to_string())
}

#[test]
fn a_value_that_could_be_something_else_is_no_value() {
    for hostile in HOSTILE {
        assert!(text::<StorageText>(hostile).is_err() && text::<StorageText>(&format!("azlin://{hostile}")).is_err(), "{hostile:?}");
        assert!(text::<Number>(hostile).is_err() && text::<Root>(hostile).is_err(), "{hostile:?}");
        assert!(text::<Base64>(hostile).is_err(), "{hostile:?}");
    }
    // a name is only ever a text in a JSON file, so one that begins like an option is no danger
    for hostile in HOSTILE.iter().filter(|hostile| **hostile != "-rf") {
        assert!(text::<Cluster>(hostile).is_err(), "{hostile:?}");
    }
    assert!(text::<StorageText>("https://storage.example.org").is_err(), "a storage of before");
    for fine in ["azlin://203.0.113.7:12611/ab?map=cd", "azlin://[2001:db8::1]:12611/ab?map=cd"] {
        assert!(text::<StorageText>(fine).is_ok(), "{fine}");
    }
    assert!(text::<Cluster>("eu-1").is_ok() && text::<Cluster>("EU1").is_err() && text::<Cluster>(&"e".repeat(33)).is_err());
    let number = |len: usize| "0a".repeat(len / 2);
    assert!(text::<Number>(&number(32)).is_ok() && text::<Number>(&number(34)).is_err() && text::<Number>(&number(32).to_uppercase()).is_err());
    assert!(text::<Root>(&number(96)).is_ok() && text::<Root>(&number(32)).is_err());
    assert!(Seconds::try_from(Seconds::MOST).is_ok() && Seconds::try_from(Seconds::MOST + 1).is_err());
}

#[test]
fn a_key_is_whole_bytes_in_digits_and_is_never_shown() {
    let number = || text::<Number>(&"0a".repeat(16)).unwrap();
    let key = |digits: &str| Key { account: number(), member: number(), key: SecretText::new(digits.to_string()) };
    assert_eq!(key(&"5c".repeat(66)).check(), Ok(()));
    for unfit in ["", "5", "5C", "5c ", "\n5", "0x5c", "ää"] {
        assert_eq!(key(unfit).check(), Err(Unfit), "{unfit:?}");
    }
    assert_eq!(key(&"5".repeat(Key::MOST + 2)).check(), Err(Unfit));
    assert!(!format!("{:?}", key("5c5c5c")).contains("5c5c5c"));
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

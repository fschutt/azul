use std::net::Ipv6Addr;

use super::*;

const KEY: [u8; 48] = [0xa1; 48];
const ROOT: [u8; 48] = [0x5c; 48];

fn key() -> String {
    "a1".repeat(48)
}

fn root() -> String {
    "5c".repeat(48)
}

fn why(text: &str) -> NotRead {
    AzlinText::read(text).expect_err(text)
}

#[test]
fn the_text_of_a_storage_reads_as_it_was_written() {
    for place in ["203.0.113.7:12611", "[2001:db8::7]:443", "127.0.0.1:9"] {
        let text = format!("azlin://{place}/{}?map={}", key(), root());
        let AzlinText::Storage(storage) = AzlinText::read(&text).expect("a storage") else {
            panic!("{text}");
        };
        assert_eq!(storage.server(), place.parse().expect("an address"));
        assert_eq!(storage.key(), LinkId::from_bytes(KEY));
        assert_eq!(storage.root(), RootId::from_bytes(ROOT));
        assert_eq!(storage.to_string(), text);
    }
}

/// The square that a phone shows to a new laptop says in which account the laptop asks to be let in.
#[test]
fn a_text_with_an_account_is_not_taken_for_one_without() {
    let without = format!("azlin://203.0.113.7:12611/{}?map={}", key(), root());
    let number = "00112233445566778899aabbccddeeff";
    let text = format!("{without}&account={number}");
    let AzlinText::Account(read) = AzlinText::read(&text).expect("an account") else {
        panic!("{text}");
    };
    assert_eq!(
        AzlinText::read(&without),
        Ok(AzlinText::Storage(read.storage))
    );
    let bytes = [
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ];
    assert_eq!(read.account, AccountNumber::from_bytes(bytes));
    assert_eq!(read.to_string(), text);

    for odd in [
        format!("{without}&account="),
        format!("{without}&account={}", &number[1..]),
        format!("{without}&account={number}0"),
        format!("{without}&account={}", number.to_uppercase()),
        format!("{without}&account=+{}", &number[1..]),
        format!("{text}&account={number}"),
        format!("{text}&new=1"),
        format!("{text}&"),
        format!("{text}#x"),
    ] {
        assert_eq!(why(&odd), NotRead::OddField, "{odd}");
    }
}

/// Somebody whom the operator has invited opens the link, and her app has the storage, the secret and the kind of the account from it.
#[test]
fn an_invitation_names_the_storage_and_has_the_whole_secret() {
    let without = format!("azlin://203.0.113.7:12611/{}?map={}", key(), root());
    let secret = "0f".repeat(32);
    let text = format!("{without}&invite={secret}&kind=team");
    let AzlinText::Invited(read) = AzlinText::read(&text).expect("an invitation") else {
        panic!("{text}");
    };
    assert_eq!(
        AzlinText::read(&without),
        Ok(AzlinText::Storage(read.storage))
    );
    assert_eq!(read.secret, InvitationSecret::from_bytes([0x0f; 32]));
    assert_eq!(read.kind, AccountKind::Team);
    assert_eq!(read.to_string(), text);
    // whoever reads a log could open the account before her
    assert!(!format!("{read:?}").contains("0f0f"));

    let number = "00112233445566778899aabbccddeeff";
    for odd in [
        format!("{without}&invite=&kind=team"),
        format!("{without}&invite={}&kind=team", &secret[2..]),
        format!("{without}&invite={secret}00&kind=team"),
        format!("{without}&invite={}&kind=team", secret.to_uppercase()),
        format!("{text}&invite={secret}"),
        format!("{text}&account={number}"),
        format!("{without}&account={number}&invite={secret}"),
    ] {
        assert_eq!(why(&odd), NotRead::OddField, "{odd}");
    }
}

/// The operator has invited a company. An app that took the line without this word would open the account with the rules of a private person: one
/// admin is enough, files may leave the company, and nobody is told.
#[test]
fn a_line_without_a_kind_is_refused() {
    let without = format!(
        "azlin://203.0.113.7:12611/{}?map={}&invite={}",
        key(),
        root(),
        "0f".repeat(32)
    );
    for kind in ["personal", "family", "team", "business"] {
        let text = format!("{without}&kind={kind}");
        let AzlinText::Invited(read) = AzlinText::read(&text).expect("an invitation") else {
            panic!("{text}");
        };
        assert_eq!(read.kind.as_str(), kind);
        assert_eq!(read.to_string(), text);
    }
    for odd in [
        without.clone(),
        format!("{without}&"),
        format!("{without}&kind="),
        format!("{without}&kind=Team"),
        format!("{without}&kind=company"),
        format!("{without}&kind=team&kind=team"),
        format!("{without}&kind=team&new=1"),
        without.replace("&invite=", "&kind=team&invite="),
    ] {
        assert_eq!(why(&odd), NotRead::OddField, "{odd}");
    }
}

/// The list is closed: these six words, and each hands its rest to its app untouched.
/// Bob gets an invitation into Anna's account. It must not read as an invitation to open an account of his own.
#[test]
fn an_invitation_of_a_person_names_the_account_that_is_there() {
    let without = format!("azlin://203.0.113.7:12611/{}?map={}", key(), root());
    let account = format!("{without}&account=00112233445566778899aabbccddeeff");
    // The bytes 0x00, 0x1f, 0xa9 and so on, written by hand.
    let invitation = "001fa9".repeat(17);
    let text = format!("{account}&person={invitation}");
    let AzlinText::Person(read) = AzlinText::read(&text).expect("an invitation") else {
        panic!("{text}");
    };
    assert_eq!(
        AzlinText::read(&account),
        Ok(AzlinText::Account(read.account))
    );
    assert_eq!(read.invitation.bytes(), [0x00, 0x1f, 0xa9].repeat(17));
    assert_eq!(read.to_string(), text);
    // It opens the account of somebody else, so no line of a log has it.
    let shown = format!("{read:?}");
    assert!(!shown.contains("1fa9"), "{shown}");

    for digits in [100, 164, 196] {
        let text = format!("{account}&person={}", "7".repeat(digits));
        assert!(
            matches!(AzlinText::read(&text), Ok(AzlinText::Person(_))),
            "{digits}"
        );
    }
    for digits in [0, 2, 98, 99, 101, 195, 197, 198, 2000] {
        let text = format!("{account}&person={}", "7".repeat(digits));
        assert_eq!(why(&text), NotRead::OddField, "{digits}");
    }
    let secret = "0f".repeat(32);
    for odd in [
        format!("{account}&person={}", invitation.to_uppercase()),
        format!("{account}&person=+{}", &invitation[1..]),
        format!("{account}&person=g{}", &invitation[1..]),
        format!("{account}&person=ä{}", &invitation[2..]),
        format!("{account}&{invitation}"),
        format!("{account}&person={invitation}&person={invitation}"),
        format!("{account}&person={invitation}&new=1"),
        format!("{account}&invite={secret}"),
        format!("{without}&person={invitation}"),
        format!("{without}&person={invitation}&account=00112233445566778899aabbccddeeff"),
        format!("{without}&invite={secret}&person={invitation}"),
    ] {
        assert_eq!(why(&odd), NotRead::OddField, "{odd}");
    }
}

#[test]
fn an_invitation_of_a_person_has_as_many_bytes_as_one_can_have() {
    for (bytes, fits) in [(0, false), (49, false), (50, true), (98, true), (99, false)] {
        let new = PersonInvitation::new(vec![7; bytes]);
        assert_eq!(new.is_some(), fits, "{bytes}");
    }
}

#[test]
fn each_word_leads_to_its_app_and_no_other_word_does() {
    for (app, rest) in [
        (App::Meet, "abc-def-ghj?mic=off#secret"),
        (App::Chat, "00000000000000000000000001#key"),
        (App::Drive, "grant/abc"),
        (App::Join, "eyJ2IjoxfQ~"),
        (App::Tasks, "0000000000000abc/WEB-5?t=1"),
        (App::Voucher, "K7QF-93MZ"),
    ] {
        let text = format!("azlin://{}/{rest}", app.word());
        let Ok(AzlinText::App(read)) = AzlinText::read(&text) else {
            panic!("{text}");
        };
        assert_eq!((read.app(), read.rest()), (app, rest));
        assert_eq!(read.to_string(), text);
        assert_eq!(why(&format!("azlin://{}/", app.word())), NotRead::Empty);
        assert_eq!(why(&format!("azlin://{}", app.word())), NotRead::Empty);
    }
    for text in [
        "azlin://room/abc",
        "azlin://meeting/abc",
        "azlin:///abc",
        "azlin://",
        "azlin://pay/abc",
        "azlin://meet@203.0.113.7:12611/abc",
        "azlin://meet:12611/abc",
        "azlin://meet?x=1",
    ] {
        assert_eq!(why(text), NotRead::Unknown, "{text}");
    }
}

/// The secret of a meeting stands in its text. A log that prints the value with `{:?}` does not have it.
#[test]
fn a_log_line_does_not_have_the_secret_of_a_link() {
    let read = AzlinText::read("azlin://meet/abc#topsecret").expect("a meeting");
    assert!(!format!("{read:?}").contains("topsecret"));
}

/// A name is no address. Whoever answers for it in the DNS would choose where the app goes.
#[test]
fn a_storage_is_named_by_numbers_and_never_by_a_host_name() {
    let behind = format!("{}?map={}", key(), root());
    for place in [
        "storage.example.org:12611",
        "localhost:12611",
        "203.0.113.7",
        "2001:db8::7:12611",
        "203.0.113.7:99999",
        "203.0.113:12611",
    ] {
        let text = format!("azlin://{place}/{behind}");
        assert_eq!(why(&text), NotRead::Unknown, "{text}");
    }
}

#[test]
fn an_address_where_nobody_is_gets_refused() {
    let behind = format!("{}?map={}", key(), root());
    for place in [
        "203.0.113.7:0",
        "0.0.0.0:12611",
        "255.255.255.255:12611",
        "224.0.0.1:12611",
        "[::]:12611",
        "[ff02::1]:12611",
        "[fe80::1%3]:12611",
    ] {
        let text = format!("azlin://{place}/{behind}");
        assert_eq!(why(&text), NotRead::BadAddress, "{text}");
    }
}

/// A text that lost a sign on the way, has the key in the form of an older plan, or says more than this program knows.
#[test]
fn a_storage_without_its_whole_names_is_refused() {
    let at = "azlin://203.0.113.7:12611";
    let (key, root) = (key(), root());
    for (text, wanted) in [
        (at.to_string(), NotRead::NoKey),
        (format!("{at}/?map={root}"), NotRead::NoKey),
        (format!("{at}/{}?map={root}", &key[1..]), NotRead::NoKey),
        (
            format!("{at}/{}?map={root}", key.to_uppercase()),
            NotRead::NoKey,
        ),
        (format!("{at}/pk-5xq7k?map={root}"), NotRead::NoKey),
        (format!("{at}/{key}/?map={root}"), NotRead::NoKey),
        (format!("{at}/{key}"), NotRead::NoRoot),
        (format!("{at}/{key}?"), NotRead::NoRoot),
        (format!("{at}/{key}?root={root}"), NotRead::NoRoot),
        (format!("{at}/{key}?map={}", &root[1..]), NotRead::NoRoot),
        (format!("{at}/{key}?new=1&map={root}"), NotRead::NoRoot),
        (format!("{at}/{key}?map={root}&new=1"), NotRead::OddField),
        (format!("{at}/{key}?map={root}&"), NotRead::OddField),
        (
            format!("{at}/{key}?map={root}&map={root}"),
            NotRead::OddField,
        ),
        (format!("{at}/{key}?map={root}#x"), NotRead::NoRoot),
    ] {
        assert_eq!(why(&text), wanted, "{text}");
    }
}

#[test]
fn a_text_is_read_as_people_and_programs_hand_it_over() {
    let text = format!("azlin://203.0.113.7:12611/{}?map={}", key(), root());
    let read = AzlinText::read(&text);
    assert!(read.is_ok());
    assert_eq!(AzlinText::read(&format!("  {text}\r\n")), read);
    assert_eq!(AzlinText::read(&text.replacen("azlin", "AZLIN", 1)), read);
    assert!(AzlinText::read("AZLIN://JOIN/eyJ2~").is_ok());

    let (first, second) = text.split_at(60);
    assert_eq!(why(&format!("{first}\n{second}")), NotRead::Broken);
    assert_eq!(why("azlin://meet/a\u{202f}b"), NotRead::Broken);
    for other in [
        "",
        "azlin",
        "azlin:/",
        "https://meet/abc",
        "äzlin://meet/abc",
        "azliń://meet/abc",
    ] {
        assert_eq!(why(other), NotRead::OtherText, "{other}");
    }
    let long = format!("azlin://meet/{}", "a".repeat(MOST));
    assert_eq!(why(&long), NotRead::TooLong);
}

#[test]
fn the_records_of_a_name_give_the_servers_that_they_name() {
    let record = format!("azlin1 s=203.0.113.7:12611 k={}", key());
    let read = SeedRecord::read(&record).expect("a server");
    assert_eq!(
        read.server(),
        "203.0.113.7:12611".parse().expect("an address")
    );
    assert_eq!(read.key(), LinkId::from_bytes(KEY));
    assert_eq!(read.to_string(), record);

    let sixth = SeedRecord::new((Ipv6Addr::LOCALHOST, PORT).into(), LinkId::from_bytes(KEY));
    let sixth = sixth.expect("a server").to_string();
    assert!(
        sixth.len() < 255,
        "one string of a TXT record has 255 bytes"
    );
    let others = [
        "v=spf1 -all".to_string(),
        "azlin2 s=203.0.113.7:12611".to_string(),
        format!("azlin1 s=storage.example.org:12611 k={}", key()),
        format!("azlin1 s=0.0.0.0:12611 k={}", key()),
        format!("{record} x=1"),
        record.clone(),
        sixth,
        record,
    ];
    let found = SeedRecord::read_all(&others);
    let at: Vec<String> = found.iter().map(|one| one.server().to_string()).collect();
    assert_eq!(at, ["203.0.113.7:12611", "[::1]:12611"]);
}

/// Whoever answers for the name could send a thousand addresses, and the app would knock at each.
#[test]
fn a_name_with_a_thousand_records_gives_only_a_few_servers() {
    let many: Vec<String> = (1..=1000)
        .map(|port| format!("azlin1 s=203.0.113.7:{port} k={}", key()))
        .collect();
    assert_eq!(SeedRecord::read_all(&many).len(), MOST_RECORDS);
}

#[test]
fn a_person_compares_the_first_digits_of_the_root_key() {
    let mut bytes = ROOT;
    bytes[..10].copy_from_slice(&[0x3f, 0x7a, 0x91, 0xc2, 0x0b, 0x5d, 0x77, 0xe0, 0xa4, 0x1c]);
    let short = fingerprint(&RootId::from_bytes(bytes));
    assert_eq!(short, "3F7A-91C2-0B5D-77E0-A41C");
}

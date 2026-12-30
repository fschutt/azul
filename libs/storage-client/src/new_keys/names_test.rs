//! The names in the team log: what is sealed, what a server sees, and who reads them.

use azlin_regbase::Written;

use super::names::{BadName, EntryNames, Name, NAME_MOST};

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

#[test]
fn a_name_is_one_line_that_can_be_shown() {
    assert_eq!(name("  Anna Müller ").as_str(), "Anna Müller");
    // A Persian name with U+200C, and a picture that is written with U+200D.
    for text in ["می\u{200c}نا", "👩\u{200d}💻", "O'Neill", "Dr. Ä"] {
        assert_eq!(name(text).as_str(), text);
    }
    assert_eq!(Name::new(" \n "), Err(BadName::Empty));
    let longest = "a".repeat(NAME_MOST);
    assert_eq!(name(&longest).as_str(), longest);
    assert_eq!(Name::new(&format!("{longest}a")), Err(BadName::TooLong));
    for text in [
        "Anna\nMüller",
        "Anna\u{0}",
        "\u{202e}annA",
        "An\u{200b}na",
        "Anna\u{feff}!",
    ] {
        assert_eq!(Name::new(text), Err(BadName::Hidden), "{text:?}");
    }
}

#[test]
fn a_name_does_not_get_into_a_log_file() {
    let names = EntryNames::Device {
        name: name("Annas Laptop"),
    };
    assert_eq!(format!("{names:?}"), "Device { name: Name(***) }");
}

#[test]
fn each_kind_of_names_is_read_as_it_was_written() {
    let person = |mail: Option<Name>, device: Option<Name>| EntryNames::Person {
        name: name("Anna"),
        mail,
        device,
    };
    let all = [
        person(None, None),
        person(Some(name("anna@example.org")), None),
        person(Some(name("anna@example.org")), Some(name("Laptop"))),
        EntryNames::Device {
            name: name("Laptop"),
        },
        EntryNames::Group {
            name: name("Vertrieb"),
        },
    ];
    for names in all {
        let read = EntryNames::from_value(&names.to_value());
        assert_eq!(read.unwrap(), names);
        let text = names.text().unwrap();
        assert_eq!(text.len(), 128, "a server sees no length of a name");
        assert_eq!(EntryNames::read(&text).unwrap(), names);
    }
}

#[test]
fn what_is_no_names_is_left_out() {
    let text = EntryNames::Group {
        name: name("Vertrieb"),
    }
    .text()
    .unwrap();
    let without_end: Vec<u8> = text
        .iter()
        .map(|b| if *b == 0x80 { 0 } else { *b })
        .collect();
    let bad: [&[u8]; 4] = [&[], &[0; 128], &[0x80], &without_end];
    for bad in bad {
        assert!(EntryNames::read(bad).is_err());
    }
    // Another program wrote a name with a new line in it.
    let odd = azlin_cbor::Value::Array(vec![
        azlin_cbor::Value::Uint(3),
        azlin_cbor::Value::Text("Vertrieb\nBerlin".into()),
    ]);
    assert!(EntryNames::from_value(&odd).is_err());
}

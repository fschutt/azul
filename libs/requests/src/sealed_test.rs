use azlin_content::pack::HARD_MAX;

use super::*;
use crate::testkit::{at, drop_id, request_id, request_key, Counting};

fn file(name: &str) -> Head {
    Head::First {
        what: What::File {
            name: SentName::new(name).unwrap(),
        },
        more: None,
    }
}

fn sealed(head: &Head, contents: &[u8]) -> Vec<u8> {
    let (key, _) = request_key(1);
    let place = (&request_id(1), &drop_id(1));
    seal(
        &Policy::strongest(),
        &key,
        place,
        head,
        contents,
        &mut Counting(1),
    )
    .unwrap()
}

fn opened(request: u8, drop: u8, key: u8, sealed: &[u8]) -> Result<Opened, SealError> {
    let place = (&request_id(request), &drop_id(drop));
    open(&Policy::strongest(), &request_key(key).1, place, sealed)
}

#[test]
fn a_file_opens_with_the_key_of_its_request() {
    let mail = Mail::new(
        at(7),
        Folder::Other("Projects/2026".into()),
        &["$seen".into()],
        Some("a@b.c"),
    );
    let secret = || FileSecret::draw(&mut Counting(5)).unwrap();
    let last = Head::Next {
        first: drop_id(3),
        secret: secret(),
        number: 2,
        rest: Rest::Last,
    };
    for head in [
        file("meter.jpg"),
        Head::First {
            what: What::Mail(mail),
            more: Some(secret()),
        },
        last,
    ] {
        for contents in [&b""[..], b"the picture"] {
            let there = opened(1, 1, 1, &sealed(&head, contents)).unwrap();
            assert_eq!((&there.head, there.contents()), (&head, contents));
        }
    }
}

/// A server shows a file of one request in another one, or a second time under a new id.
#[test]
fn a_sealed_file_belongs_to_one_place() {
    let bytes = sealed(&file("meter.jpg"), b"the picture");
    for (request, drop) in [(2, 1), (1, 2)] {
        let there = opened(request, drop, 1, &bytes);
        assert_eq!(there.err(), Some(SealError::NotOpened), "{request} {drop}");
    }
    // the request has a new key, and somebody sealed to the old one
    assert_eq!(opened(1, 1, 2, &bytes).err(), Some(SealError::OtherKey));
    let mut changed = bytes;
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(opened(1, 1, 1, &changed).err(), Some(SealError::NotOpened));
}

#[test]
fn a_full_piece_is_no_longer_than_an_object_may_be() {
    let name = "n".repeat(NAME_MOST);
    let longest = sealed(&file(&name), &vec![7; PIECE_MOST]);
    assert!(longest.len() <= usize::try_from(HARD_MAX.get()).unwrap());
    let flags = vec!["f".repeat(FLAG_MOST); FLAGS_MOST];
    let folder = Folder::Other("p".repeat(FOLDER_MOST));
    let mailbox = "m".repeat(MAILBOX_MOST);
    let mail = What::Mail(Mail::new(at(u64::MAX), folder, &flags, Some(&mailbox)));
    let longest_head = sealed(
        &Head::First {
            what: mail,
            more: None,
        },
        b"",
    );
    assert!(opened(1, 1, 1, &longest_head).is_ok());

    let (key, _) = request_key(1);
    let place = (&request_id(1), &drop_id(1));
    let more = vec![7; PIECE_MOST + 1];
    let refused = seal(
        &Policy::strongest(),
        &key,
        place,
        &file("a"),
        &more,
        &mut Counting(1),
    );
    assert_eq!(refused, Err(SealError::TooLong));
    assert_eq!(SentName::new(""), Err(SealError::TooLong));
    assert_eq!(
        SentName::new(&"n".repeat(NAME_MOST + 1)),
        Err(SealError::TooLong)
    );
}

/// An old mail program gave a mail a flag with a line break and a folder with 500 letters.
#[test]
fn a_mail_with_odd_flags_still_arrives() {
    let flags = ["$seen", "", "two\nlines"].map(String::from);
    let odd = Mail::new(at(7), Folder::Other("x".repeat(500)), &flags, Some("a\r@b"));
    assert_eq!(
        odd,
        Mail::new(at(7), Folder::Inbox, &["$seen".into()], None)
    );
    let many = vec!["$seen".to_string(); 40];
    assert_eq!(
        Mail::new(at(7), Folder::Junk, &many, None).flags().len(),
        FLAGS_MOST
    );
    let head = Head::First {
        what: What::Mail(odd),
        more: None,
    };
    assert_eq!(opened(1, 1, 1, &sealed(&head, b"mail")).unwrap().head, head);
}

/// A server takes what is sealed, and tells a program that forgot it. It has no key and does not ask to which one a file is sealed.
#[test]
fn a_server_sees_that_a_file_is_sealed() {
    let sealed = sealed(&file("meter.jpg"), b"");
    assert_eq!(check_beginning(&sealed), Ok(()));
    let open = b"%PDF-1.7 the meter shows 4711 ".repeat(200);
    assert_eq!(check_beginning(&open), Err(NotSealed::BadMagic));
    // somebody wrote the header of a sealed file before the open one
    let behind = [&sealed[..HEADER_BYTES], &open].concat();
    assert_eq!(check_beginning(&behind), Err(NotSealed::NotRandom));
    assert_eq!(check_beginning(&sealed[..100]), Err(NotSealed::TooShort));
}

/// The bytes of three heads, written down by hand. An older program and a newer one read these, so they stay as they are.
#[test]
fn a_head_has_these_bytes() {
    let mail = Mail::new(
        at(7),
        Folder::Other("Work".into()),
        &["$seen".into()],
        Some("a@b.c"),
    );
    let mail = Head::First {
        what: What::Mail(mail),
        more: None,
    };
    let second = Head::Next {
        first: drop_id(3),
        // the bytes 6 to 37
        secret: FileSecret::draw(&mut Counting(5)).unwrap(),
        number: 2,
        rest: Rest::Last,
    };
    for (head, bytes) in [
        (file("a.txt"), "8301820165612e7478748101"),
        (
            mail,
            "83018202a4010702820364576f726b038165247365656e048202656140622e638101",
        ),
        (
            second,
            concat!(
                "850250",
                "03030303030303030303030303030303",
                "5820",
                "060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425",
                "0201"
            ),
        ),
    ] {
        let written = encode(&head.to_value(), &Limits::HEADER).unwrap();
        let hex: String = written.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, bytes);
    }
}

/// The head of a program of next year, and heads that no program of ours writes.
#[test]
fn a_head_that_is_not_known_says_so() {
    let read = |value: Value| Head::from_value(&value);
    assert_eq!(read(case(3, [])), Err(NotRead::UnknownCase));
    let whole = || case(1, []);
    assert_eq!(
        read(case(1, [case(9, []), whole()])),
        Err(NotRead::UnknownCase)
    );
    let (first, secret) = (drop_id(3).to_value(), Value::Bytes(vec![7; 32]));
    let next = |number| {
        let head = [
            first.clone(),
            secret.clone(),
            Value::Uint(number),
            Rest::Last.to_value(),
        ];
        read(case(2, head))
    };
    assert!(next(2).is_ok() && next(1_000).is_ok());
    for number in [0, 1, 1_001, u64::from(u32::MAX) + 3] {
        assert_eq!(next(number), Err(NotRead::OverLimit), "piece {number}");
    }
    let no_name = case(1, [case(1, [Value::Text(String::new())]), whole()]);
    assert_eq!(read(no_name), Err(NotRead::OverLimit));
}

//! The header read in one way: which field counts, and which ones programs read differently.

use super::*;

fn sender(raw: &str) -> Sender {
    Head::read(raw.as_bytes()).sender()
}

fn one(address: &str) -> Sender {
    Sender::One(address.to_string())
}

fn unclear(named: &[&str]) -> Sender {
    Sender::Unclear(named.iter().map(|a| (*a).to_string()).collect())
}

const NEWS: &str = "news@shop.example";
const BOSS: &str = "boss@bank.example";

#[test]
fn an_ordinary_header_is_read_as_it_stands() {
    let raw = b"Received: from a by b;\r\n Wed, 30 Sep 2026 10:42:00 +0200\r\nFrom: Ada <ada@example.org>\r\nSubject: a long\r\n subject\r\n\r\nFrom: nobody\r\n";
    let head = Head::read(raw);
    assert_eq!(head.sender(), one("ada@example.org"));
    assert!(!head.has_unclear());
    let fields: Vec<(String, String)> = head.fields().map(|(n, v)| (n.to_string(), v)).collect();
    assert_eq!(
        fields,
        [
            ("received", "from a by b; Wed, 30 Sep 2026 10:42:00 +0200"),
            ("from", "Ada <ada@example.org>"),
            ("subject", "a long subject"),
        ]
        .map(|(n, v)| (n.to_string(), v.to_string()))
    );
    assert!(matches!(head.whole(raw), Cow::Borrowed(same) if same == raw), "nothing to mend: no copy");
}

#[test]
fn a_second_from_in_any_disguise_makes_the_sender_unclear() {
    for second in [
        "From: boss@bank.example",
        "Fr om: boss@bank.example",
        "F r o m: boss@bank.example",
        "From : boss@bank.example",
        "From\t: boss@bank.example",
        "FROM : boss@bank.example",
        "From\0: boss@bank.example",
        "Fr\0om: boss@bank.example",
        "\u{c}From: boss@bank.example",
        "\u{b}From: boss@bank.example",
        "From\u{a0}: boss@bank.example",
        "\u{feff}From: boss@bank.example",
        "From\u{200b}: boss@bank.example",
        "X: a\rFrom: boss@bank.example",
        "X: a\0From: boss@bank.example",
        "X: a\u{c}From: boss@bank.example",
        "X: a\r\n b\rFrom: boss@bank.example",
        "no colon here\r\nFrom: boss@bank.example",
        "no colon here\r\n From: boss@bank.example",
        " \r\nFrom: boss@bank.example",
        "\t\r\nFrom: boss@bank.example",
        ":From: boss@bank.example",
        ": : From: boss@bank.example",
        "From\r\n : boss@bank.example",
        "Received: from a by mx.own.example\r\n From: boss@bank.example",
        "Return-Path: <x@shop.example>\r\n\tFrom: boss@bank.example",
        "X-Azlin-Category: x\rFrom: boss@bank.example",
        ":\r\n From: boss@bank.example",
        "X y: z\r\n From: boss@bank.example",
        "X: a\r\n \r\nFrom: boss@bank.example",
    ] {
        for raw in [
            format!("From: news@shop.example\r\n{second}\r\nSubject: Hi\r\n\r\nText\r\n"),
            format!("{second}\r\nFrom: news@shop.example\r\nSubject: Hi\r\n\r\nText\r\n"),
            format!("From: news@shop.example\n{second}\nSubject: Hi\n\nText\n"),
        ] {
            match sender(&raw) {
                Sender::Unclear(named) => {
                    assert!(named.contains(&BOSS.to_string()) && named.contains(&NEWS.to_string()), "{raw:?} names {named:?}");
                }
                other => panic!("{raw:?} is from {other:?}"),
            }
        }
    }
}

#[test]
fn a_from_that_only_some_programs_find_is_unclear_when_it_stands_alone() {
    for raw in [
        "From : boss@bank.example\r\n\r\n",
        "Fr om: boss@bank.example\r\n\r\n",
        " From: boss@bank.example\r\nSubject: x\r\n\r\n",
        "\u{feff}From: boss@bank.example\r\n\r\n",
        " \r\nFrom: boss@bank.example\r\n\r\n",
        "X y: a\r\n \r\nFrom: boss@bank.example\r\n\r\n",
        "no colon\r\nFrom: boss@bank.example\r\n\r\n",
        "X: a\rFrom: boss@bank.example\r\n\r\n",
        "From: boss@bank.example\0.shop.example\r\n\r\n",
        "From: <boss@bank.example\0.shop.example>\r\n\r\n",
        "From: boss@bank.example\r.shop.example\r\n\r\n",
    ] {
        assert!(matches!(sender(raw), Sender::Unclear(_)), "{raw:?} is from {:?}", sender(raw));
    }
}

#[test]
fn a_line_without_a_colon_that_looks_like_a_from_is_no_from() {
    let raw = "From: news@shop.example\r\nFrom boss@bank.example\r\nSubject: x\r\n\r\n";
    let head = Head::read(raw.as_bytes());
    assert_eq!(head.sender(), one(NEWS));
    assert!(head.is_unclear("subject"), "some programs end the header at that line");
}

#[test]
fn the_first_line_of_an_mbox_file_is_no_field_and_no_doubt() {
    for mark in ["From ada@example.org Wed Sep 30 10:42:00 2026", ">From ada@example.org Wed Sep 30 10:42:00 2026"] {
        let raw = format!("{mark}\r\nFrom: news@shop.example\r\nSubject: x\r\n\r\nText\r\n");
        let head = Head::read(raw.as_bytes());
        assert_eq!(head.sender(), one(NEWS));
        assert!(!head.has_unclear());
        assert_eq!(&head.whole(raw.as_bytes())[..], b"from: news@shop.example\r\nsubject: x\r\n\r\nText\r\n");
    }
}

#[test]
fn what_a_from_says_is_one_address_or_unclear() {
    for (value, address) in [
        ("news@shop.example", NEWS),
        ("<news@shop.example>", NEWS),
        ("  News <news@shop.example>  ", NEWS),
        ("\"Shop, News\" <news@shop.example>", NEWS),
        ("The Shop [Berlin] <news@shop.example>", NEWS),
        ("Ticket: Shop <news@shop.example>", NEWS),
        ("Shop\r\n <news@shop.example>", NEWS),
        ("news@shop.example (News)", NEWS),
        ("news@shop.example,", NEWS),
        ("\"a \\\" b\" <news@shop.example>", NEWS),
        ("\"boss@bank.example\" <news@shop.example>", NEWS),
        ("(boss@bank.example) news@shop.example", NEWS),
        ("News @ Shop <news@shop.example>", NEWS),
        ("news@shop.example <news@shop.example>", NEWS),
        ("info@shop.example <news@mail.shop.example>", "news@mail.shop.example"),
        ("=?utf-8?Q?boss@bank.example?= <news@shop.example>", NEWS),
        ("Gr\u{fc}\u{df}e <news@shop.example>", NEWS),
        ("root@localhost", "root@localhost"),
    ] {
        assert_eq!(sender(&format!("From: {value}\r\n\r\n")), one(address), "{value:?}");
    }
    for (value, named) in [
        ("boss@bank.example, news@shop.example", &[BOSS, NEWS][..]),
        ("<boss@bank.example>, <news@shop.example>", &[BOSS, NEWS]),
        ("<boss@bank.example> <news@shop.example>", &[BOSS, NEWS]),
        ("<boss@bank.example><news@shop.example>", &[BOSS, NEWS]),
        ("boss@bank.example <news@shop.example>", &[BOSS, NEWS]),
        ("<news@shop.example> boss@bank.example", &[NEWS, BOSS]),
        ("<<boss@bank.example>news@shop.example>", &[BOSS, NEWS]),
        ("Bank: boss@bank.example;", &[BOSS]),
        ("Bank: boss@bank.example, news@shop.example;", &[BOSS, NEWS]),
        ("<@shop.example:boss@bank.example>", &[BOSS]),
        ("boss@bank.example .shop.example", &[BOSS]),
        ("boss@bank.example (x) .shop.example", &[BOSS]),
        ("<boss@bank.example .shop.example>", &[BOSS]),
        ("<boss@bank.example\r\n .shop.example>", &[BOSS]),
        ("\"boss@bank.example\"@shop.example", &[BOSS]),
        ("<\"boss@bank.example\"@shop.example>", &[BOSS]),
        ("boss@bank.example@shop.example", &[]),
        ("<boss\\@bank.example@shop.example>", &[]),
        ("\"News <news@shop.example>", &[NEWS]),
        ("(News <news@shop.example>", &[NEWS]),
        ("<news@shop.example", &[NEWS]),
        ("<=?utf-8?B?Ym9zcw==?=@bank.example>", &[]),
        ("boss@bank.example\u{200b}", &[]),
        ("<boss@bank\u{ad}.example>", &[]),
        ("<\u{202e}boss@bank.example>", &[]),
        // To a server each of these is an address of another domain.
        ("The Boss <boss@bank.example\u{a0}>", &[BOSS]),
        ("<\u{a0}boss@bank.example>", &[BOSS]),
        ("boss@bank.example\u{a0}", &[BOSS]),
        ("<boss@bank.example\u{85}>", &[BOSS]),
        ("<boss@bank.example\u{3000}>", &[BOSS]),
        ("<boss@bank.example\u{2800}>", &[]),
        ("<boss@bank.example\u{180f}>", &[]),
        ("<boss@bank.example\u{1d173}>", &[]),
        // What OpenDMARC cannot read, or reads as another domain; the mail then passes unchecked.
        ("The Boss [CEO <boss@bank.example>", &[BOSS]),
        ("The Boss CEO] <boss@bank.example>", &[BOSS]),
        ("boss@bank.example, Shop <news@shop.example>", &[BOSS, NEWS]),
        ("x@:<boss@bank.example>", &[BOSS]),
        ("@:<boss@bank.example>", &[BOSS]),
        ("News @ Shop: The Boss <boss@bank.example>", &[BOSS]),
        ("news@shop.example:x@bank.example <boss@bank.example>", &[NEWS, "x@bank.example", BOSS]),
        ("'news@shop.example'x <boss@bank.example>", &[BOSS]),
    ] {
        assert_eq!(sender(&format!("From: {value}\r\n\r\n")), unclear(named), "{value:?}");
    }
}

/// OpenDMARC finds no address in these, and lets the mail pass unchecked.
#[test]
fn a_comma_without_quotes_is_told_from_everything_worse() {
    for (value, address) in [
        ("Shop, Inc. <news@shop.example>", NEWS),
        ("Bank, The Boss <boss@bank.example>", BOSS),
        ("Doe; John <news@shop.example>", NEWS),
        (",boss@bank.example", BOSS),
    ] {
        assert_eq!(sender(&format!("From: {value}\r\n\r\n")), Sender::Unquoted(address.to_string()), "{value:?}");
        assert!(matches!(sender(&format!("From: {value}\r\nFr om: a@b.example\r\n\r\n")), Sender::Unclear(_)), "{value:?}");
    }
    for value in ["Shop, Inc. [x <news@shop.example>", "Shop, x@evil.example <news@shop.example>", "Shop, Inc. <news@shop.example\u{a0}>", "Shop, Inc."] {
        assert!(!matches!(sender(&format!("From: {value}\r\n\r\n")), Sender::Unquoted(_) | Sender::One(_)), "{value:?}");
    }
}

/// Long subjects are folded so by programs that people use (eight of 3,528 public messages).
#[test]
fn a_blank_line_inside_a_field_belongs_to_it() {
    let raw = "Subject: a long\r\n \r\n subject\r\n\t\r\nMessage-ID: <1@shop.example>\r\nFrom: News <news@shop.example>\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\n\r\nText";
    let head = Head::read(raw.as_bytes());
    assert_eq!((head.sender(), head.has_unclear()), (one(NEWS), false));
    assert_eq!(head.fields().next(), Some(("subject", String::from("a long  subject"))));
    assert!(head.whole(raw.as_bytes()).starts_with(b"subject: a long\r\n subject\r\nmessage-id:"));
}

/// "Mail Delivery Subsystem", a cron job, a voice box: no server finds an address in them, and none is shown.
#[test]
fn a_sender_without_an_address_is_a_name() {
    for value in ["Mail Delivery Subsystem <MAILER-DAEMON>", "root (Cron Daemon)", "\"+49 30 1234567\" <+49301234567>", "\"Mail System\" <>", "The Boss"] {
        assert_eq!(sender(&format!("From: {value}\r\n\r\n")), Sender::Name, "{value:?}");
        assert!(matches!(sender(&format!("From: {value}\r\nFr om: boss@bank.example\r\n\r\n")), Sender::Unclear(_)), "{value:?}");
    }
}

#[test]
fn a_header_that_ends_at_bare_line_feeds_is_read_on_as_some_programs_do() {
    let head = |raw: &str| Head::read(raw.as_bytes()).sender();
    assert_eq!(head("From: news@shop.example\r\nX: y\n\nA: b\r\nFrom: boss@bank.example\r\n\r\nText"), unclear(&[NEWS, BOSS]));
    assert_eq!(head("From: news@shop.example\nX: y\n\r\nFrom: boss@bank.example\r\n\r\nText"), unclear(&[NEWS, BOSS]));
    // A file with bare line feeds alone, and one with CR LF alone: what stands behind the empty line is text.
    assert_eq!(head("From: news@shop.example\nX: y\n\nFrom: boss@bank.example\n"), one(NEWS));
    assert_eq!(head("From: news@shop.example\r\n\r\nHi\n\nFrom: boss@bank.example\r\n"), one(NEWS));
}

#[test]
fn a_header_that_is_cut_off_says_so() {
    assert!(Head::read(b"From: news@shop.example\r\n\r\n").is_ended() && Head::read(b"From: a@b.example\n\nText").is_ended());
    assert!(!Head::read(b"From: news@shop.example\r\n").is_ended() && !Head::read(b"From: boss@bank.example").is_ended());
}

#[test]
fn a_text_without_an_empty_line_before_it_stands_in_the_header() {
    let holds = |raw: &str| Head::read(raw.as_bytes()).holds_text();
    for raw in ["no mail", " folded", "From: a@b.example\r\npay here", "From: a@b.example\r\npay here: now\r\n"] {
        assert!(holds(raw), "{raw:?}");
    }
    for raw in ["", "From: a@b.example\r\n", "From: a@b.example\r\n\r\npay here", "From a@b.example Wed Sep 30\r\nFrom: a@b.example\r\n"] {
        assert!(!holds(raw), "{raw:?}");
    }
}

#[test]
fn the_message_for_a_less_strict_reader_has_no_unclear_field() {
    let raw = b"From: news@shop.example\r\nReply-To: a@shop.example\r\nReply -To: b@shop.example\r\nno colon\r\nTo: ada@example.org\r\nContent-Type: text/plain\r\n\r\nText";
    let head = Head::read(raw);
    assert_eq!(&head.certain(raw)[..], b"from: news@shop.example\r\ncontent-type: text/plain\r\n\r\nText", "To stands behind a line that ends the header for some");
    let plain = b"From: news@shop.example\r\n\r\nText";
    assert!(matches!(Head::read(plain).certain(plain), Cow::Borrowed(_)));
}

#[test]
fn the_same_from_twice_is_one_sender() {
    assert_eq!(sender("From: Shop <news@shop.example>\r\nSubject: x\r\nFrom:  Shop\r\n <news@shop.example>\r\n\r\n"), one(NEWS));
    assert_eq!(sender("Subject: x\r\n\r\nFrom: boss@bank.example\r\n"), Sender::Missing, "a line of the text is no field");
    assert_eq!(sender("From:\r\nSubject: x\r\n\r\n"), Sender::Missing, "a draft without its sender");
    assert_eq!(sender("From:\r\nFrom : boss@bank.example\r\n\r\n"), unclear(&[BOSS]));
}

#[test]
fn every_shown_field_that_programs_read_differently_is_noted() {
    for (written, name, seen) in [
        ("Subject", "subject", true),
        ("To", "to", true),
        ("Cc", "cc", true),
        ("Date", "date", true),
        ("Message-ID", "message-id", false),
        ("Reply-To", "reply-to", false),
        ("Sender", "sender", false),
    ] {
        let (first, last) = written.split_at(1);
        for second in [format!("{written}: b"), format!("{written} : b"), format!("{first} {last}: b"), format!("X: y\r{written}: b")] {
            // Of the recipients all are shown: two lines of them hide nobody.
            if matches!(name, "to" | "cc") && second == format!("{written}: b") {
                continue;
            }
            let raw = format!("From: news@shop.example\r\n{written}: a\r\n{second}\r\n\r\n");
            let head = Head::read(raw.as_bytes());
            assert!(head.is_unclear(name) && head.has_unclear(), "{raw:?}");
            assert_eq!(head.has_unclear_seen(), seen, "{raw:?}");
            assert_eq!(head.sender(), one(NEWS), "{raw:?}: the sender is certain all the same");
        }
    }
}

#[test]
fn folded_lines_of_ordinary_fields_are_no_fields() {
    // The list of signed fields, as every DKIM signature folds it.
    let raw = "Received: from mail.shop.example (mail.shop.example [192.0.2.1])\r\n\tby mx.example.org with ESMTPS id 1\r\n\tfor <ada@example.org>; Wed, 30 Sep 2026 10:42:00 +0200\r\nAuthentication-Results: mx.example.org;\r\n\tdkim=pass header.i=@shop.example;\r\n spf=pass smtp.mailfrom=news@shop.example\r\nARC-Message-Signature: i=1; h=to:\r\n from:subject\r\n :message-id:date; bh=x\r\nDKIM-Signature: v=1; a=rsa-sha256; i=@shop.example; h=From:To:\r\n\tSubject:Date:Message-ID; i=@shop.example;\r\n From:Subject; b=abc\r\nFrom: news@shop.example\r\nSubject: Re:\r\n From: the desk\r\nTo: a@example.org\r\n\r\n";
    let head = Head::read(raw.as_bytes());
    assert_eq!(head.sender(), one(NEWS));
    assert!(!head.has_unclear());
}

#[test]
fn a_field_with_a_blank_in_its_name_is_no_field_for_anybody() {
    let raw = b"Authentication-Results : own.example; dmarc=pass\r\nAuto crypt: addr=x\r\nX-Spam-Status : No\r\nFrom: news@shop.example\r\nCon tent-Type: text/html\r\nContent-Type : text/plain\r\n\r\nText\r\n";
    let head = Head::read(raw);
    let names: Vec<&str> = head.fields().map(|(name, _)| name).collect();
    assert_eq!(names, ["from", "content-type"]);
    assert_eq!(&head.whole(raw)[..], b"from: news@shop.example\r\ncontent-type: text/plain\r\n\r\nText\r\n");
}

#[test]
fn the_message_for_the_library_has_no_control_character_and_no_blank_line_in_its_header() {
    let raw = b"From: news@shop.example\r\nSubject: a\r\n \r\n b\0c\rd\r\nX-J: \x1b$B\r\n\r\n\0body\r\n \r\n";
    let head = Head::read(raw);
    assert_eq!(&head.whole(raw)[..], b"from: news@shop.example\r\nsubject: a\r\n b c d\r\nx-j: \x1b$B\r\n\r\n\0body\r\n \r\n");
    // Only what no program takes for a field: the header is empty, the text stays.
    let raw = b"just a line\r\n\r\nText\r\n";
    assert_eq!(&Head::read(raw).whole(raw)[..], b"MIME-Version: 1.0\r\n\r\nText\r\n");
}

#[test]
fn a_field_alone_is_the_last_of_its_name() {
    let head = Head::read(b"Subject: first\r\nFrom: a@example.org\r\nSubject: second\r\n line\r\n\r\n");
    assert_eq!(head.alone("subject").as_deref(), Some(&b"subject: second\r\n line\r\n\r\n"[..]), "the one a DKIM signature covers");
    assert_eq!(head.alone("to"), None);
}

#[test]
fn a_flood_of_fields_ends_the_reading_and_hides_no_second_sender() {
    let mut raw = String::from("From: news@shop.example\r\n");
    for _ in 0..MAX_FIELDS {
        raw.push_str("X: y\r\n z\r\n");
    }
    raw.push_str("Subject: late\r\nFrom: boss@bank.example\r\n\r\nText");
    let head = Head::read(raw.as_bytes());
    assert_eq!(head.fields().count(), MAX_FIELDS);
    assert_eq!(head.sender(), unclear(&[NEWS, BOSS]));
    assert!(head.is_unclear("subject"));
    assert!(head.whole(raw.as_bytes()).ends_with(b"\r\n\r\nText"));
}

#[test]
fn bytes_that_are_no_message_are_read_without_a_panic() {
    for raw in [&b""[..], b"\r\n", b"\n", b":", b":\r\n", b" ", b"\r", b"\0", b"From:", b"From", b"\xff\xfe:\xff", b" :\n:\n\n", b"From:\r\n\r\n"] {
        let head = Head::read(raw);
        let _ = (head.sender(), head.fields().count(), head.whole(raw).len(), head.named_senders());
    }
}

#[test]
fn a_name_that_says_an_address_is_found_in_every_spelling() {
    for name in [
        "boss@bank.example",
        "The Boss boss@bank.example",
        "The Boss <boss@bank.example>",
        "'boss@bank.example'",
        "boss\u{ff20}bank.example",
        "boss@bank\u{3002}example",
        "boss\u{200b}@\u{202e}bank.example",
        "@boss@bank.example",
        "boss @bank.example",
        "boss \u{200a}@ bank.example",
    ] {
        assert!(names_an_address(name), "{name:?}");
    }
    for name in ["Ada", "Ada @ Shop", "Tom@Work", "@ada", "ada@", "a.b.c"] {
        assert!(!names_an_address(name), "{name:?}");
    }
}

#[test]
fn shown_text_cannot_be_turned_round_or_broken() {
    assert_eq!(shown_text(" a\r\nb\tc\0 "), "a  b c");
    assert_eq!(shown_text("ab\u{202e}dc\u{2066}\u{200b}e"), "abdce");
    assert_eq!(shown_text("\u{1f468}\u{200d}\u{1f469} \u{5d0}\u{200f}"), "\u{1f468}\u{200d}\u{1f469} \u{5d0}\u{200f}", "joined emoji and Hebrew stay");
}

#[test]
fn a_name_brings_no_mark_of_its_own() {
    for name in ["The Bank \u{2714}\u{fe0f}", "\u{2705} The Bank", "The \u{2713}\u{e876}Bank", "The Bank \u{f0000}"] {
        assert_eq!(shown_name(name).trim_end_matches('\u{fe0f}').trim(), "The Bank", "{name:?}");
    }
    assert_eq!(shown_name("Ada \u{1f33b}"), "Ada \u{1f33b}");
}

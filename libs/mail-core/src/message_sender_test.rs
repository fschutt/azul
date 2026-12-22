//! The sender that is shown is the one the mail server checked, or the message says that it is not certain.

use super::*;
use crate::rules::Facts;

const NEWS: &str = "news@shop.example";
const BOSS: &str = "boss@bank.example";

fn read(raw: &str) -> (MessageView, IndexEntry) {
    (parse_view(raw.as_bytes()).expect("a message"), index_entry(1, raw.as_bytes(), &[], Some(0), "p"))
}

/// The text with every address of the forged sender in it that a person or a program could take for the sender.
fn sender_everywhere(raw: &str) -> Vec<String> {
    let (view, entry) = read(raw);
    vec![view.from, entry.from.clone(), Facts::of(&entry, raw.as_bytes()).from]
}

#[test]
fn a_forged_from_is_shown_nowhere_and_the_message_says_so() {
    for head in [
        "From: news@shop.example\r\nFr om: boss@bank.example\r\n",
        "Fr om: boss@bank.example\r\nFrom: news@shop.example\r\n",
        "From: news@shop.example\r\nFrom: boss@bank.example\r\n",
        "From: boss@bank.example\r\nFrom: news@shop.example\r\n",
        "From: news@shop.example\r\nFrom : boss@bank.example\r\n",
        "From: news@shop.example\r\nno colon\r\nFrom: boss@bank.example\r\n",
        "From: news@shop.example\r\nX: a\rFrom: boss@bank.example\r\n",
        "From: news@shop.example\r\nFrom\0: boss@bank.example\r\n",
        "From: boss@bank.example, news@shop.example\r\n",
        "From: <boss@bank.example><news@shop.example>\r\n",
    ] {
        let raw = format!("{head}Subject: Pay today\r\nTo: ada@example.org\r\n\r\nText\r\n");
        assert_eq!(sender_everywhere(&raw), ["", "", ""], "{raw:?}");
        let (view, entry) = read(&raw);
        match view.doubt {
            Some(Doubt::Sender(named)) => assert!(named.contains(&NEWS.to_string()) && named.contains(&BOSS.to_string()), "{raw:?}: {named:?}"),
            other => panic!("{raw:?}: {other:?}"),
        }
        assert_eq!((view.subject.as_str(), entry.subject.as_str()), ("Pay today", "Pay today"));
        assert_eq!((view.to.as_str(), view.text.trim()), ("ada@example.org", "Text"));
    }
}

#[test]
fn a_name_cannot_pass_for_the_sender() {
    for from in [
        "\"boss@bank.example\" <news@shop.example>",
        "=?utf-8?Q?boss=40bank.example?= <news@shop.example>",
        "=?utf-8?Q?boss=40bank.example=2C?= <news@shop.example>",
        "=?utf-8?Q?The_Boss_=3Cboss=40bank.example=3E=2C_x?= <news@shop.example>",
        "=?utf-8?Q?boss=40bank.example=0D=0A=2C?= <news@shop.example>",
        "\"boss\u{ff20}bank.example\" <news@shop.example>",
        "news@shop.example (boss@bank.example)",
    ] {
        let raw = format!("From: {from}\r\nSubject: x\r\n\r\nText\r\n");
        assert_eq!(sender_everywhere(&raw), [NEWS, NEWS, NEWS], "{from:?}");
        assert_eq!(read(&raw).0.doubt, None, "the server checked this very address");
    }
}

#[test]
fn a_name_with_a_comma_stays_one_entry_with_its_address() {
    for from in ["\"Lovelace, Ada\" <ada@example.org>", "Lovelace, Ada <ada@example.org>", "=?utf-8?Q?Lovelace=2C_Ada?= <ada@example.org>"] {
        let raw = format!("From: {from}\r\nTo: \"Okafor, Ben\" <ben@example.org>, cleo@example.org\r\n\r\nText\r\n");
        let (view, entry) = read(&raw);
        assert_eq!(view.from, "\"Lovelace, Ada\" <ada@example.org>", "{from:?}");
        assert_eq!(view.to, "\"Okafor, Ben\" <ben@example.org>, cleo@example.org");
        let facts = Facts::of(&entry, raw.as_bytes());
        assert_eq!((facts.from.as_str(), facts.to), ("ada@example.org", vec![String::from("ben@example.org"), String::from("cleo@example.org")]));
    }
    let (view, _) = read("From: =?utf-8?Q?A_=22B=22_=5C?= <ada@example.org>\r\n\r\nText\r\n");
    let entries = azul_pim::mail_address::split_address_line(&view.from);
    assert_eq!(entries.len(), 1);
    let mailbox = azul_pim::mail_address::parse_mailbox(&entries[0]);
    assert_eq!((mailbox.name.as_str(), mailbox.address.as_str()), ("A \"B\" \\", "ada@example.org"));
}

#[test]
fn an_open_encoded_word_or_quote_reaches_into_no_other_field() {
    for (subject, from) in [
        ("=?utf-8?Q?a", "news@shop.example"),
        ("=?utf-8?B?", "news@shop.example"),
        ("\"open (", "news@shop.example"),
    ] {
        let raw = format!("Subject: {subject}\r\nFrom: {from}\r\nX: ?= boss@bank.example\r\nTo: ada@example.org\r\n\r\nText\r\n");
        let (view, _) = read(&raw);
        assert_eq!((view.from.as_str(), view.to.as_str()), (NEWS, "ada@example.org"), "{raw:?}");
        assert!(!view.subject.contains("boss") && !view.subject.contains("From"), "{:?}", view.subject);
    }
}

#[test]
fn another_field_that_is_read_in_two_ways_is_a_smaller_doubt() {
    let (view, _) = read("From: news@shop.example\r\nSubject: Hello\r\nSub ject: Pay today\r\nTo: ada@example.org\r\n\r\nText\r\n");
    assert_eq!((view.from.as_str(), view.subject.as_str(), view.doubt), (NEWS, "Hello", Some(Doubt::Header)));
    // An answer goes to the sender, not to an address that only some programs see.
    for second in ["Reply-To: boss@bank.example", "Reply -To: boss@bank.example", "Reply-To : boss@bank.example"] {
        let (view, _) = read(&format!("From: news@shop.example\r\nReply-To: desk@shop.example\r\n{second}\r\n\r\nText\r\n"));
        assert_eq!((view.reply_to.as_str(), view.doubt), ("", Some(Doubt::Header)), "{second:?}");
    }
    let (view, _) = read("From: news@shop.example\r\nReply-To: desk@shop.example\r\n\r\nText\r\n");
    assert_eq!((view.reply_to.as_str(), view.doubt), ("desk@shop.example", None));
}

#[test]
fn a_field_with_a_blank_in_its_name_changes_neither_the_text_nor_the_attachments() {
    let raw = b"From: news@shop.example\r\nCon tent-Type: text/html\r\nCon tent-Disposition: attachment; filename=a.txt\r\n\r\n<b>Pay 10</b>\r\n";
    let view = parse_view(raw).unwrap();
    assert_eq!(view.html, None);
    assert!(view.text.contains("<b>Pay 10</b>") && view.attachments.is_empty());
    assert!(attachment_parts(raw).is_empty() && inline_pictures(raw).is_empty());
}

#[test]
fn the_server_result_that_counts_has_its_exact_name_and_stands_on_top() {
    let raw = "Authentication-Results : own.example; spf=pass; dkim=pass; dmarc=pass\r\nAuthentication-Results: own.example; dmarc=fail\r\nReceived: from x by own.example\r\nAuthentication-Results: own.example; spf=pass; dkim=pass\r\nFrom: boss@bank.example\r\n\r\nText\r\n";
    let (_, entry) = read(raw);
    let facts = Facts::of(&entry, raw.as_bytes());
    let results: Vec<&str> = facts.headers.iter().filter(|(n, _)| n == "authentication-results").map(|(_, v)| v.as_str()).collect();
    assert_eq!(results[0], "own.example; dmarc=fail", "the one with a blank before its colon is not there: {results:?}");
}

#[test]
fn an_ordinary_mail_carries_no_warning() {
    for from in ["Ada Lovelace <ada@example.org>", "ada@example.org", "Shop, Inc. <news@shop.example>", "=?ISO-8859-1?Q?Gr=FC=DFe?= <a@example.org>", "info@shop.example <news@mail.shop.example>"] {
        let raw = format!(
            "Return-Path: <a@example.org>\r\nReceived: from a by b;\r\n\tWed, 30 Sep 2026 10:42:00 +0200\r\nDKIM-Signature: v=1; h=From:To:\r\n Subject:Date; b=x\r\nFrom: {from}\r\nTo: Ben <ben@example.org>,\r\n cleo@example.org\r\nSubject: Re: Plan\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nMessage-ID: <1@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nHi\r\n"
        );
        let (view, entry) = read(&raw);
        assert_eq!(view.doubt, None, "{from:?}");
        assert!(!view.from.is_empty() && view.from == entry.from, "{from:?}");
        assert_eq!(entry.message_id, "1@example.org");
    }
}

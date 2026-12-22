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
        "From: news@shop.example\r\n:From: boss@bank.example\r\n",
        "Received: from a by b\r\n From: news@shop.example\r\nFrom: boss@bank.example\r\n",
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
    for from in ["\"Lovelace, Ada\" <ada@example.org>", "=?utf-8?Q?Lovelace=2C_Ada?= <ada@example.org>"] {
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
        assert_eq!((view.reply_to.as_str(), view.doubt), ("", None), "{second:?}: nobody is shown wrongly, so nothing is said");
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
    for from in ["Ada Lovelace <ada@example.org>", "ada@example.org", "\"Shop, Inc.\" <news@shop.example>", "=?ISO-8859-1?Q?Gr=FC=DFe?= <a@example.org>", "info@shop.example <news@mail.shop.example>"] {
        let raw = format!(
            "Return-Path: <a@example.org>\r\nReceived: from a by b;\r\n\tWed, 30 Sep 2026 10:42:00 +0200\r\nDKIM-Signature: v=1; h=From:To:\r\n Subject:Date; b=x\r\nFrom: {from}\r\nTo: Ben <ben@example.org>,\r\n cleo@example.org\r\nSubject: Re: Plan\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nMessage-ID: <1@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nHi\r\n"
        );
        let (view, entry) = read(&raw);
        assert_eq!(view.doubt, None, "{from:?}");
        assert!(!view.from.is_empty() && view.from == entry.from, "{from:?}");
        assert_eq!(entry.message_id, "1@example.org");
    }
}

#[test]
fn a_sender_without_an_address_is_shown_as_the_name_it_is() {
    for (from, name) in [
        ("Mail Delivery Subsystem <MAILER-DAEMON>", "Mail Delivery Subsystem"),
        ("root (Cron Daemon)", "Cron Daemon"),
        ("\"+49 30 1234567\" <+49301234567>", "+49 30 1234567"),
        ("MAILER-DAEMON", "MAILER-DAEMON"),
    ] {
        let raw = format!("From: {from}\r\nSubject: x\r\n\r\nText\r\n");
        let (view, entry) = read(&raw);
        assert_eq!((view.from.as_str(), entry.from.as_str(), view.doubt), (name, name, None), "{from:?}");
        assert_eq!(Facts::of(&entry, raw.as_bytes()).from, "", "{from:?}: no address for the rules");
    }
    // The name is written so that it says an address.
    for from in ["=?utf-8?B?Ym9zc0BiYW5rLmV4YW1wbGU=?=", "=?utf-8?Q?boss=40bank.example?=", "boss\u{ff20}bank.example"] {
        let (view, entry) = read(&format!("From: {from}\r\n\r\nText\r\n"));
        assert_eq!((view.from.as_str(), entry.from.as_str(), view.doubt), ("", "", Some(Doubt::Sender(Vec::new()))), "{from:?}");
    }
}

#[test]
fn every_recipient_is_shown_when_there_are_two_lines_of_them() {
    let (view, entry) = read("To: ada@example.org\r\nFrom: news@shop.example\r\nTo: Ben <ben@example.org>, ada@example.org\r\nCc: cy@example.com\r\n\r\nText\r\n");
    assert_eq!((view.to.as_str(), view.cc.as_str(), view.doubt), ("ada@example.org, Ben <ben@example.org>", "cy@example.com", None));
    assert_eq!(entry.to, view.to);
}

#[test]
fn an_address_typed_by_half_keeps_its_name() {
    let (view, _) = read("From: ada@example.org\r\nTo: Ben Okafor <ben>, Cy <cy@>, dan\r\n\r\nText\r\n");
    assert_eq!(view.to, "Ben Okafor <ben>, Cy <cy@>, dan");
}

/// Only the first part of a big mail is there: what is behind the cut is not known.
#[test]
fn a_header_that_is_cut_off_names_no_sender() {
    let line = |raw: &str| index_entry_of_start(1, raw.as_bytes(), &[], Some(0), "p");
    for raw in ["Subject: x\r\nFrom: boss@bank.example", "From: boss@bank.example\r\nSubject: x\r\n"] {
        assert_eq!((line(raw).from.as_str(), line(raw).subject.as_str()), ("", "x"), "{raw:?}");
    }
    assert_eq!(line("From: news@shop.example\r\nSubject: x\r\n\r\nThe beg").from, NEWS);
}

/// AzMail writes a category and tags into the file: it must not change who the mail is from.
#[test]
fn a_line_of_our_own_takes_no_warning_away_and_no_sender() {
    use crate::categories::{category_in, tags_in, with_category, with_tags, without_category, Category};
    let tags = [String::from("Travel")];
    for head in [
        "From: boss@bank.example\r\nX-Azlin-Category: x\rFrom: news@shop.example\r\n",
        "From: boss@bank.example\r\nX-Azlin-Tags: x\0From: news@shop.example\r\n",
        "X-Azlin-Category: x\r\n \r\nFrom: boss@bank.example\r\n",
        "X-Azlin-Category: x\r\n From: news@shop.example\r\nFrom: boss@bank.example\r\n",
        " From: news@shop.example\r\nFrom: boss@bank.example\r\n",
        "From ada@example.org\r\nFrom: ada@example.org\r\n",
    ] {
        let raw = format!("{head}Subject: Pay\r\n\r\nText\r\n");
        let before = parse_view(raw.as_bytes()).unwrap();
        for (what, bytes) in [
            ("category", with_category(raw.as_bytes(), Category::Primary)),
            ("tags", with_tags(raw.as_bytes(), &tags)),
            ("no tags", with_tags(raw.as_bytes(), &[])),
            ("no category", without_category(raw.as_bytes())),
        ] {
            let after = parse_view(&bytes).unwrap();
            assert_eq!((&after.from, &after.doubt), (&before.from, &before.doubt), "{what}: {raw:?}");
        }
    }
    // An ordinary mail gets both.
    let raw = b"Received: from a by b;\r\n x\r\nFrom: news@shop.example\r\nSubject: x\r\n\r\nText\r\n";
    let both = with_tags(&with_category(raw, Category::Updates), &tags);
    assert_eq!((category_in(&both), tags_in(&both)), (Some(Category::Updates), tags.to_vec()));
    assert_eq!(without_category(&with_category(raw, Category::Updates)), raw);
}

#[test]
fn missing_quotes_are_no_doubt_once_the_domain_is_proved() {
    let raw = "From: Shop, Inc. <news@shop.example>\r\nSubject: x\r\n\r\nText\r\n";
    let (view, entry) = read(raw);
    let line = "\"Shop, Inc.\" <news@shop.example>";
    assert_eq!((view.from.as_str(), entry.from.as_str(), view.doubt.clone()), ("", "", Some(Doubt::Unquoted(line.to_string()))));
    let settled = |vouch: Option<Vouch>| view.clone().settled(vouch.as_ref());
    let proved = settled(Some(Vouch::Sent(String::from("shop.example"))));
    assert_eq!((proved.from.as_str(), proved.doubt), (line, None));
    for vouch in [None, Some(Vouch::Nothing), Some(Vouch::Denied(String::from("shop.example"))), Some(Vouch::Sent(String::from("bank.example")))] {
        assert_eq!(settled(vouch), view);
    }
    // No other doubt goes by it.
    let (forged, _) = read("From: news@shop.example\r\nFr om: boss@bank.example\r\n\r\nText\r\n");
    assert_eq!(forged.clone().settled(Some(&Vouch::Sent(String::from("shop.example")))), forged);
}

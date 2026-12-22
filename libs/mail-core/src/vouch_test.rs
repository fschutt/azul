//! A mark for the domain that sent the mail, and for no other: real signatures, a stand-in for DNS, and every way round
//! them that is known.

use std::{collections::BTreeMap, sync::OnceLock};

use azul_crypto::compat::{ed25519_from_seed, Ed25519Pair};
use base64::engine::general_purpose::STANDARD;

use super::*;

/// 2026-09-30T08:42:00Z
const NOW: i64 = 1_790_757_720;
const DAY: i64 = 24 * 60 * 60;

/// DNS for a test: what it holds, whether it answers, and what it was asked.
#[derive(Default)]
struct Zone {
    records: BTreeMap<String, Vec<String>>,
    silent: bool,
    asked: Vec<String>,
}

impl Txt for Zone {
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer> {
        self.asked.push(name.to_string());
        if self.silent {
            return Err(NoAnswer);
        }
        Ok(self.records.get(name).cloned().unwrap_or_default())
    }
}

fn zone(records: &[(&str, &str)]) -> Zone {
    let mut out = Zone::default();
    for (name, record) in records {
        out.records.entry((*name).to_string()).or_default().push((*record).to_string());
    }
    out
}

fn shop_key() -> Ed25519Pair {
    ed25519_from_seed(&[7; 32])
}

fn record_of(key: &Ed25519Pair) -> String {
    format!("v=DKIM1; k=ed25519; p={}", STANDARD.encode(key.public()))
}

/// The key of shop.example under the selector `k`.
fn shop_zone() -> Zone {
    zone(&[("k._domainkey.shop.example", &record_of(&shop_key()))])
}

const MAIL: &str = "From: News <news@shop.example>\r\nTo: ada@example.org\r\nSubject: Offers\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nMessage-ID: <1@shop.example>\r\n\r\nHello Ada,\r\n\r\nthree plants for two.\r\n";
const TAGS: &str = "c=relaxed/relaxed; d=shop.example; s=k; h=from:to:subject:date:reply-to";

/// `mail` with a signature in front of it. The field is signed as `write` leaves it, so that only a rule of the checker
/// can refuse it, not a signature that is wrong anyway.
fn signed_with(mail: &str, tags: &str, write: impl Fn(String) -> String, key: &Ed25519Pair) -> String {
    let head = Head::read(mail.as_bytes());
    let fields: Vec<(&str, &[u8])> = head.raw_fields().collect();
    let field = |hash: &str| format!("DKIM-Signature: v=1; a=ed25519-sha256; {tags}; bh={hash}; b=AA==\r\n");
    let draft = field("AA==");
    let reading = Signature::read(draft.as_bytes()).expect("tags to sign with").text;
    let hash = STANDARD.encode(sha256(&reading.body(&mail.as_bytes()[head.body_at()..])));
    let plain = field(&hash);
    let whole = write(plain.clone());
    let mut signature = Signature::read(plain.as_bytes()).expect("tags to sign with");
    signature.raw = whole.as_bytes();
    let value = STANDARD.encode(key.sign(&sha256(&signature.signed_text(&fields))));
    format!("{}{mail}", whole.replace(" b=AA==", &format!(" b={value}")))
}

fn signed(mail: &str, tags: &str) -> String {
    signed_with(mail, tags, |field| field, &shop_key())
}

/// The host the account fetches from.
const SERVER: &str = "imap.example.org";

fn look(mail: &str, dns: &mut Zone) -> Vouch {
    check(mail.as_bytes(), true, SERVER, NOW, dns)
}

fn sent(domain: &str) -> Vouch {
    Vouch::Sent(domain.to_string())
}

// ==== against others ====

/// RFC 8463, appendix A: made by somebody else. Its RSA signature has a key of 1024 bits, which is too weak here.
const PUBLISHED: &str = "DKIM-Signature: v=1; a=ed25519-sha256; c=relaxed/relaxed;\r\n d=football.example.com; i=@football.example.com;\r\n q=dns/txt; s=brisbane; t=1528637909; h=from : to :\r\n subject : date : message-id : from : subject : date;\r\n bh=2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=;\r\n b=/gCrinpcQOoIfuHNQIbq4pgh9kyIK3AQUdt9OdqQehSwhEIug4D11Bus\r\n Fa3bT3FY5OsU7ZbnKELq+eXdp1Q1Dw==\r\nDKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed;\r\n d=football.example.com; i=@football.example.com;\r\n q=dns/txt; s=test; t=1528637909; h=from : to : subject :\r\n date : message-id : from : subject : date;\r\n bh=2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=;\r\n b=F45dVWDfMbQDGHJFlXUNB2HKfbCeLRyhDXgFpEL8GwpsRe0IeIixNTe3\r\n DhCVlUrSjV4BwcVcOF6+FF3Zo9Rpo1tFOeS9mPYQTnGdaSGsgeefOsk2Jz\r\n dA+L10TeYt9BgDfQNZtKdN1WO//KgIqXP7OdEFE4LjFYNcUxZQ4FADY+8=\r\nFrom: Joe SixPack <joe@football.example.com>\r\nTo: Suzie Q <suzie@shopping.example.net>\r\nSubject: Is dinner ready?\r\nDate: Fri, 11 Jul 2003 21:00:37 -0700 (PDT)\r\nMessage-ID: <20030712040037.46341.5F8J@football.example.com>\r\n\r\nHi.\r\n\r\nWe lost the game.  Are you hungry yet?\r\n\r\nJoe.\r\n";
const PUBLISHED_KEY: (&str, &str) =
    ("brisbane._domainkey.football.example.com", "v=DKIM1; k=ed25519; p=11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=");

#[test]
fn the_published_example_is_right_and_every_changed_line_of_it_is_not() {
    assert_eq!(look(PUBLISHED, &mut zone(&[PUBLISHED_KEY])), sent("football.example.com"));
    for (old, new) in [
        ("We lost", "We won"),
        ("Is dinner ready?", "Send money"),
        ("Joe SixPack <joe@", "The Boss <joe@"),
        ("2003 21:00:37", "2026 21:00:37"),
        ("t=1528637909", "t=1528637910"),
        ("Joe.\r\n", "Joe.\r\nPS: send money\r\n"),
    ] {
        let changed = PUBLISHED.replacen(old, new, 1);
        assert_ne!(changed, PUBLISHED);
        assert_eq!(look(&changed, &mut zone(&[PUBLISHED_KEY])), Vouch::Nothing, "{old} -> {new}");
    }
    let mut none = zone(&[]);
    assert_eq!(look(PUBLISHED, &mut none), Vouch::Nothing, "a key that is gone says nothing");
}

/// An RSA key as AzMail makes them for sending, and its DNS record.
fn rsa() -> &'static crate::dkim::KeyPair {
    static KEY: OnceLock<crate::dkim::KeyPair> = OnceLock::new();
    KEY.get_or_init(|| crate::dkim::generate_key().expect("a key"))
}

#[test]
fn a_mail_signed_by_the_library_that_sends_ours_is_right() {
    let config = micromail::DkimConfig::from_pem(rsa().private_pem.expose(), "azmail202609", "shop.example").expect("a key");
    // Folded, doubled blanks, a tab, blank lines at the end: what the relaxed form has to even out.
    let mail = "From:  News\r\n <news@shop.example>\r\nTo: ada@example.org\r\nSubject: Offers \t of  the week\r\nDate: Wed, 30 Sep 2026 10:42:00 +0200\r\nMessage-ID: <1@shop.example>\r\n\r\nHello  Ada, \t \r\n\r\n x\r\n\r\n\r\n";
    let bytes = micromail::sign_message(mail.as_bytes(), &config).expect("signed");
    let raw = String::from_utf8(bytes).expect("text");
    let record = crate::dkim::record_value(&rsa().public_key);
    let mut dns = zone(&[("azmail202609._domainkey.shop.example", &record)]);
    // The library writes the time of this computer into the signature.
    let now = i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap();
    let look = |raw: &str, dns: &mut Zone| check(raw.as_bytes(), true, SERVER, now, dns);
    assert_eq!(look(&raw, &mut dns), sent("shop.example"), "{raw}");
    assert_eq!(dns.asked, ["azmail202609._domainkey.shop.example"]);
    assert_eq!(look(&raw.replacen("Hello  Ada", "Hello  Eve", 1), &mut zone(&[("azmail202609._domainkey.shop.example", &record)])), Vouch::Nothing);
}

#[test]
fn both_forms_read_a_mail_as_the_standard_shows_it() {
    // RFC 6376, section 3.4.5.
    let mut out = Vec::new();
    Reading::Relaxed.field(b"A: X\r\n", &mut out);
    Reading::Relaxed.field(b"B : Y\t\r\n\tZ  \r\n", &mut out);
    assert_eq!(out, b"a:X\r\nb:Y Z\r\n");
    let mut out = Vec::new();
    Reading::Simple.field(b"A: X\r\n", &mut out);
    Reading::Simple.field(b"B : Y\t\r\n\tZ  \r\n", &mut out);
    assert_eq!(out, b"A: X\r\nB : Y\t\r\n\tZ  \r\n");
    let body = b" C \r\nD \t E\r\n\r\n\r\n";
    assert_eq!(Reading::Relaxed.body(body), b" C\r\nD E\r\n");
    assert_eq!(Reading::Simple.body(body), b" C \r\nD \t E\r\n");
    // RFC 6376, sections 3.4.3 and 3.4.4: the hashes of a mail without a text.
    let hash = |reading: Reading, body: &[u8]| STANDARD.encode(sha256(&reading.body(body)));
    for empty in [&b""[..], b"\r\n", b"\r\n\r\n", b"\n"] {
        assert_eq!(hash(Reading::Simple, empty), "frcCV1k9oG9oKj3dpUqdJg1PxRT2RSN/XKdLCPjaYaY=");
        assert_eq!(hash(Reading::Relaxed, empty), "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
    }
    assert_eq!(Reading::Simple.body(b"a"), b"a\r\n");
    assert_eq!(Reading::Relaxed.body(b" \t\r\n"), b"");
    assert_eq!(Reading::Relaxed.body(b"a\r\n \r\nb"), b"a\r\n\r\nb\r\n");
}

// ==== a mark that is earned ====

#[test]
fn a_mail_signed_by_its_own_domain_or_the_one_above_gets_the_mark() {
    for form in ["relaxed/relaxed", "relaxed/simple", "simple/relaxed", "simple/simple", "relaxed", "simple"] {
        let mail = signed(MAIL, &TAGS.replace("relaxed/relaxed", form));
        assert_eq!(look(&mail, &mut shop_zone()), sent("shop.example"), "{form}");
    }
    let below = MAIL.replace("news@shop.example", "news@mail.shop.example");
    assert_eq!(look(&signed(&below, TAGS), &mut shop_zone()), sent("mail.shop.example"), "the domain that is shown is named");
    let capitals = MAIL.replace("news@shop.example", "News@SHOP.example");
    assert_eq!(look(&signed(&capitals, TAGS), &mut shop_zone()), sent("shop.example"));
    // What servers put on top on the way, and AzMail itself (the category), changes nothing.
    let travelled = format!("X-Azlin-Category: updates\r\nReceived: from a by b;\r\n Wed, 30 Sep 2026 10:42:00 +0200\r\n{}", signed(MAIL, TAGS));
    assert_eq!(look(&travelled, &mut shop_zone()), sent("shop.example"));
}

#[test]
fn a_wrong_signature_in_front_does_not_hide_the_right_one() {
    let good = signed(MAIL, TAGS);
    let wrong = signed_with(MAIL, TAGS, |field| field, &ed25519_from_seed(&[9; 32]));
    let field = &wrong[..wrong.len() - MAIL.len()];
    assert_eq!(look(&format!("{field}{good}"), &mut shop_zone()), sent("shop.example"));
}

// ==== a mark that is not ====

#[test]
fn a_changed_mail_gets_no_mark() {
    let mail = signed(MAIL, TAGS);
    for (old, new) in [
        ("three plants", "send money"),
        ("Subject: Offers", "Subject: Pay today"),
        ("From: News", "From: The Boss"),
        ("+0200", "+0300"),
        ("two.\r\n", "two.\r\nAnd more.\r\n"),
        ("To: ada@", "To: eve@"),
        // Named in `h=` but not there when it was signed: it must not be there now.
        ("Subject: Offers", "Reply-To: eve@evil.example\r\nSubject: Offers"),
    ] {
        let changed = mail.replacen(old, new, 1);
        assert_ne!(changed, mail);
        assert_eq!(look(&changed, &mut shop_zone()), Vouch::Nothing, "{old} -> {new}");
    }
}

#[test]
fn a_signature_of_another_domain_vouches_for_nobody() {
    let evil = ed25519_from_seed(&[9; 32]);
    for (domain, sender) in [
        ("evil.example", "boss@bank.example"),
        // Below: anybody can have a name under a domain that gives names away.
        ("evil.bank.example", "boss@bank.example"),
        ("evilbank.example", "boss@bank.example"),
        ("bank.example.evil.example", "boss@bank.example"),
    ] {
        let mail = MAIL.replace("news@shop.example", sender);
        let mail = signed_with(&mail, &TAGS.replace("d=shop.example", &format!("d={domain}")), |field| field, &evil);
        let mut dns = zone(&[(&format!("k._domainkey.{domain}"), &record_of(&evil))]);
        assert_eq!(look(&mail, &mut dns), Vouch::Nothing, "{domain} for {sender}");
        assert_eq!(dns.asked, Vec::<String>::new(), "and nobody is asked for its key");
    }
    // A domain is no whole top-level name.
    let mail = signed_with(MAIL, &TAGS.replace("d=shop.example", "d=evil.example"), |field| field.replace("d=evil.example", "d=example"), &evil);
    assert_eq!(look(&mail, &mut zone(&[("k._domainkey.example", &record_of(&evil))])), Vouch::Nothing);
}

#[test]
fn a_mark_never_stands_beside_a_sender_that_is_not_certain() {
    let mail = signed(MAIL, TAGS);
    for more in [
        "From: boss@bank.example\r\n",
        "Fr om: boss@bank.example\r\n",
        "From : boss@bank.example\r\n",
        "Subject: Pay today\r\n",
        "Sub ject: Pay today\r\n",
        "Date: Thu, 1 Oct 2026 10:42:00 +0200\r\n",
        "no colon\r\n",
    ] {
        for raw in [format!("{more}{mail}"), mail.replacen("To: ada", &format!("{more}To: ada"), 1)] {
            let mut dns = shop_zone();
            assert_eq!(look(&raw, &mut dns), Vouch::Nothing, "{raw}");
            assert!(dns.asked.is_empty());
        }
    }
    // The address is in the name, the sender is another: the mark is the sender's.
    let named = MAIL.replace("News <news@shop.example>", "\"boss@bank.example\" <news@shop.example>");
    assert_eq!(look(&signed(&named, TAGS), &mut shop_zone()), sent("shop.example"));
}

#[test]
fn what_is_not_signed_gets_no_mark() {
    for tags in [
        "c=relaxed/relaxed; d=shop.example; s=k; h=to:subject:date",
        "c=relaxed/relaxed; d=shop.example; s=k; h=from:to:date",
        "c=relaxed/relaxed; d=shop.example; s=k; h=from:to:subject",
        "c=relaxed/relaxed; d=shop.example; s=k; h=",
    ] {
        assert_eq!(look(&signed(MAIL, tags), &mut shop_zone()), Vouch::Nothing, "{tags}");
    }
    // An address to answer to that was not signed: put in by somebody on the way.
    let without = signed(MAIL, "c=relaxed/relaxed; d=shop.example; s=k; h=from:to:subject:date");
    assert_eq!(look(&without, &mut shop_zone()), sent("shop.example"));
    let added = without.replacen("Subject:", "Reply-To: eve@evil.example\r\nSubject:", 1);
    assert_eq!(look(&added, &mut shop_zone()), Vouch::Nothing);
}

#[test]
fn a_signature_that_covers_part_of_the_text_does_not_count() {
    for length in [0, 10, 5000] {
        let mail = signed_with(MAIL, TAGS, |field| field.replace("; b=AA==", &format!("; l={length}; b=AA==")), &shop_key());
        assert!(mail.contains(&format!(" l={length};")));
        assert_eq!(look(&mail, &mut shop_zone()), Vouch::Nothing);
    }
}

#[test]
fn a_signature_counts_only_in_its_time() {
    let look = |times: &str| look(&signed(MAIL, &format!("{TAGS}; {times}")), &mut shop_zone());
    assert_eq!(look(&format!("t={}; x={}", NOW - DAY, NOW + DAY)), sent("shop.example"));
    assert_eq!(look(&format!("t={}", NOW + 60)), sent("shop.example"), "a clock that is a little off");
    assert_eq!(look(&format!("t={}; x={}", NOW - 2 * DAY, NOW - DAY)), Vouch::Nothing, "over");
    assert_eq!(look(&format!("x={NOW}")), Vouch::Nothing, "over now");
    assert_eq!(look(&format!("t={}", NOW + 2 * DAY)), Vouch::Nothing, "from the future");
    assert_eq!(look(&format!("t={}; x={}", NOW + 60, NOW + 30)), Vouch::Nothing, "it ends before it begins");
}

#[test]
fn the_key_must_be_there_once_and_allowed_for_this() {
    let mail = signed(MAIL, TAGS);
    let p = STANDARD.encode(shop_key().public());
    let look_with = |records: &[&str]| {
        let mut dns = Zone::default();
        dns.records.insert(String::from("k._domainkey.shop.example"), records.iter().map(|r| (*r).to_string()).collect());
        look(&mail, &mut dns)
    };
    for record in [
        format!("k=ed25519; p={p}"),
        format!("v=DKIM1;k=ed25519;h=sha1:sha256;s=email;t=s;p={p};"),
        format!("v=DKIM1; k=ed25519; s=*; n=a note; p={} {}", &p[..10], &p[10..]),
    ] {
        assert_eq!(look_with(&[&record]), sent("shop.example"), "{record}");
    }
    for record in [
        String::from("v=DKIM1; k=ed25519; p="),
        String::from("v=DKIM1; k=ed25519"),
        format!("v=DKIM2; k=ed25519; p={p}"),
        format!("v=DKIM1; p={p}"),
        format!("v=DKIM1; k=rsa; p={p}"),
        format!("v=DKIM1; k=ed25519; t=y; p={p}"),
        format!("v=DKIM1; k=ed25519; h=sha1; p={p}"),
        format!("v=DKIM1; k=ed25519; s=web; p={p}"),
        format!("v=DKIM1; k=ed25519; p={p}; p={p}"),
        record_of(&ed25519_from_seed(&[9; 32])),
        String::from("v=spf1 -all"),
        String::new(),
    ] {
        assert_eq!(look_with(&[&record]), Vouch::Nothing, "{record}");
    }
    let good = record_of(&shop_key());
    assert_eq!(look_with(&[&good, "v=spf1 -all"]), sent("shop.example"), "a record that is no key does not count");
    assert_eq!(look_with(&[&good, &record_of(&ed25519_from_seed(&[9; 32]))]), Vouch::Nothing, "two keys: which one?");
    // `t=s`: only for the domain itself.
    let below = signed(MAIL, &format!("{TAGS}; i=news@mail.shop.example"));
    assert_eq!(look(&below, &mut shop_zone()), sent("shop.example"));
    let strict = format!("v=DKIM1; k=ed25519; t=s; p={p}");
    assert_eq!(look(&below, &mut zone(&[("k._domainkey.shop.example", &strict)])), Vouch::Nothing);
}

#[test]
fn a_signature_field_that_is_not_whole_is_none() {
    let write = |old: &str, new: &str| signed_with(MAIL, TAGS, |field| field.replacen(old, new, 1), &shop_key());
    // Written otherwise, but whole.
    for (old, new) in [("s=k;", "s=k; q=dns/txt;"), ("s=k;", "\r\n\ts = k ;"), ("s=k;", "s=k; z=a note;"), (" b=AA==\r\n", " b=AA==;\r\n")] {
        assert_eq!(look(&write(old, new), &mut shop_zone()), sent("shop.example"), "{old} -> {new}");
    }
    for (old, new) in [
        ("v=1;", "v=2;"),
        ("v=1; ", ""),
        ("a=ed25519-sha256", "a=ed25519-sha1"),
        ("c=relaxed/relaxed", "c=nofws/relaxed"),
        ("d=shop.example", "d=shop.example; d=shop.example"),
        ("s=k;", "s=k; q=web;"),
        ("s=k;", "s=;"),
        ("s=k;", "s=k k;"),
        ("s=k;", "s=k; i=news@evil.example;"),
        ("s=k;", "s=k; x=never;"),
        ("s=k;", "s=k; what;"),
    ] {
        let changed = write(old, new);
        assert_ne!(changed, signed(MAIL, TAGS));
        let mut dns = shop_zone();
        assert_eq!(look(&changed, &mut dns), Vouch::Nothing, "{old} -> {new}");
        assert!(dns.asked.is_empty(), "{old} -> {new}");
    }
}

#[test]
fn a_flood_of_signatures_asks_dns_a_few_times_at_most() {
    let good = signed(MAIL, TAGS);
    let field = &good[..good.len() - MAIL.len()];
    let mut flood = String::new();
    for n in 0..100 {
        flood.push_str(&field.replace("s=k;", &format!("s=k{n};")));
    }
    let mut dns = shop_zone();
    assert_eq!(look(&format!("{flood}{good}"), &mut dns), Vouch::Nothing);
    assert_eq!(dns.asked.len(), MAX_CHECKED);
    // A signature over another text asks nobody at all.
    let mut dns = shop_zone();
    assert_eq!(look(&good.replacen("plants", "stones", 1), &mut dns), Vouch::Nothing);
    assert!(dns.asked.is_empty());
}

#[test]
fn no_answer_and_a_mail_without_its_text_say_nothing() {
    let mail = signed(MAIL, TAGS);
    let mut dns = Zone { silent: true, ..shop_zone() };
    assert_eq!(look(&mail, &mut dns), Vouch::Nothing);
    let mut dns = shop_zone();
    assert_eq!(check(mail.as_bytes(), false, SERVER, NOW, &mut dns), Vouch::Nothing);
    assert!(dns.asked.is_empty());
    for raw in ["", "\r\n", "From: news@shop.example\r\n\r\n", "DKIM-Signature:\r\nFrom: news@shop.example\r\n\r\n", "From: x@localhost\r\n\r\n"] {
        assert_eq!(look(raw, &mut shop_zone()), Vouch::Nothing, "{raw:?}");
    }
}

// ==== what the server says ====

const FAILED: &str = "Authentication-Results: mx.example.org; spf=fail smtp.mailfrom=shop.example; dmarc=fail (p=REJECT sp=REJECT dis=NONE) header.from=shop.example\r\n";

#[test]
fn a_pass_in_the_header_is_never_a_mark() {
    for writer in ["mx.example.org", "imap.example.org", "example.org", "mx.google.com"] {
        let mail = format!("Authentication-Results: {writer}; spf=pass; dkim=pass header.i=@shop.example; dmarc=pass (p=REJECT) header.from=shop.example\r\n{MAIL}");
        let mut dns = shop_zone();
        assert_eq!(look(&mail, &mut dns), Vouch::Nothing, "{writer}");
        assert!(dns.asked.is_empty());
    }
}

#[test]
fn the_domain_denies_a_mail_only_through_the_accounts_own_server() {
    let denied = Vouch::Denied(String::from("shop.example"));
    assert_eq!(look(&format!("{FAILED}{MAIL}"), &mut zone(&[])), denied);
    let google = FAILED.replace("mx.example.org", "mx.google.com");
    assert_eq!(look(&format!("{google}{MAIL}"), &mut zone(&[])), Vouch::Nothing, "another server than the account's");
    assert_eq!(check(format!("{google}{MAIL}").as_bytes(), true, "imap.gmail.com", NOW, &mut zone(&[])), denied);
    let on_top = "Authentication-Results: mx.example.org; dmarc=pass header.from=shop.example\r\n";
    assert_eq!(look(&format!("{on_top}{FAILED}{MAIL}"), &mut zone(&[])), Vouch::Nothing, "the server's own line stands on top");
    let list = MAIL.replacen("To:", "List-Id: <plants.example.net>\r\nTo:", 1);
    assert_eq!(look(&format!("{FAILED}{list}"), &mut zone(&[])), Vouch::Nothing, "a list changes what it passes on");
    let other = FAILED.replace("header.from=shop.example", "header.from=other.example");
    assert_eq!(look(&format!("{other}{MAIL}"), &mut zone(&[])), Vouch::Nothing, "about another domain");
    // What our own check finds right is right.
    let good = signed(MAIL, TAGS);
    assert_eq!(look(&format!("{FAILED}{good}"), &mut shop_zone()), sent("shop.example"));
}

#[test]
fn a_failure_is_a_warning_only_when_the_domain_wants_it_refused() {
    let bare = FAILED.replace(" (p=REJECT sp=REJECT dis=NONE)", "");
    let look_with = |mail: &str, records: &[(&str, &str)]| look(&format!("{}{mail}", bare.replace("header.from=shop.example", "")), &mut zone(records));
    let denied = Vouch::Denied(String::from("shop.example"));
    assert_eq!(look_with(MAIL, &[("_dmarc.shop.example", "v=DMARC1; p=reject")]), denied);
    assert_eq!(look_with(MAIL, &[("_dmarc.shop.example", "v=DMARC1; p=Quarantine; pct=10")]), denied);
    assert_eq!(look_with(MAIL, &[("_dmarc.shop.example", "v=DMARC1; p=none")]), Vouch::Nothing);
    assert_eq!(look_with(MAIL, &[]), Vouch::Nothing);
    assert_eq!(look_with(MAIL, &[("_dmarc.shop.example", "v=DMARC1; p=reject"), ("_dmarc.shop.example", "v=DMARC1; p=none")]), Vouch::Nothing);
    let below = MAIL.replace("news@shop.example", "news@mail.shop.example");
    let denied = Vouch::Denied(String::from("mail.shop.example"));
    assert_eq!(look_with(&below, &[("_dmarc.shop.example", "v=DMARC1; p=reject")]), denied);
    assert_eq!(look_with(&below, &[("_dmarc.shop.example", "v=DMARC1; p=reject; sp=none")]), Vouch::Nothing);
    assert_eq!(look_with(&below, &[("_dmarc.shop.example", "v=DMARC1; p=none; sp=reject")]), denied);
}

#[test]
fn what_is_kept_with_the_mail_reads_back() {
    for (vouch, text) in [(sent("shop.example"), r#"{"sent":"shop.example"}"#), (Vouch::Denied(String::from("a.example")), r#"{"denied":"a.example"}"#), (Vouch::Nothing, r#""nothing""#)] {
        assert_eq!(serde_json::to_string(&vouch).unwrap(), text);
        assert_eq!(serde_json::from_str::<Vouch>(text).unwrap(), vouch);
    }
}

#[test]
fn a_name_that_only_lacks_its_quotes_gets_the_mark_when_its_domain_is_proved() {
    let unquoted = MAIL.replace("News <news@shop.example>", "Shop, Inc. <news@shop.example>");
    assert_eq!(look(&unquoted, &mut shop_zone()), Vouch::Nothing);
    assert_eq!(look(&signed(&unquoted, TAGS), &mut shop_zone()), sent("shop.example"));
    let two = MAIL.replace("News <news@shop.example>", "boss@bank.example, News <news@shop.example>");
    assert_eq!(look(&signed(&two, TAGS), &mut shop_zone()), Vouch::Nothing, "two addresses are more than missing quotes");
}

/// Whatever is shown or read by must be under the signature, each field as often as it stands there.
#[test]
fn a_field_that_was_put_in_or_is_not_signed_takes_the_mark() {
    let tags = |h: &str| format!("c=relaxed/relaxed; d=shop.example; s=k; h={h}");
    let all = "from:to:cc:subject:date:reply-to:content-type:content-transfer-encoding:content-disposition";
    let full = MAIL.replace("Subject: Offers", "Cc: ben@example.org\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: 7bit\r\nSubject: Offers");
    assert_eq!(look(&signed(&full, &tags(all)), &mut shop_zone()), sent("shop.example"));
    for name in ["to", "cc", "subject", "date", "content-type", "content-transfer-encoding"] {
        let less: Vec<&str> = all.split(':').filter(|n| *n != name).collect();
        assert_eq!(look(&signed(&full, &tags(&less.join(":"))), &mut shop_zone()), Vouch::Nothing, "{name} is not signed");
    }
    let mail = signed(MAIL, &tags("from:to:subject:date"));
    assert_eq!(look(&mail, &mut shop_zone()), sent("shop.example"));
    for more in ["Content-Type: text/html\r\n", "Content-Disposition: attachment; filename=a.pdf\r\n", "Cc: eve@evil.example\r\n", "To: eve@evil.example\r\n"] {
        for raw in [format!("{more}{mail}"), mail.replacen("Subject:", &format!("{more}Subject:"), 1)] {
            assert_eq!(look(&raw, &mut shop_zone()), Vouch::Nothing, "{more} put in");
        }
    }
}

#[test]
fn a_remark_and_a_quoted_word_end_where_they_end() {
    assert_eq!(outside_comments(r#"mx; spf=pass (a \) ; dmarc=fail) x; y="a \" ; z""#), ["mx", " spf=pass  x", " y=a  ; z"]);
}

/// A domain whose servers are silent, or a mail that names many of them, takes the answers for the others from nobody.
#[test]
fn a_silent_domain_does_not_silence_the_others() {
    let mut dns = Dns::new(None);
    dns.silent.insert(String::from("evil.example"), MAX_SILENT);
    dns.known.insert(String::from("k._domainkey.shop.example"), Ok(vec![String::from("v=DKIM1")]));
    assert_eq!(dns.txt("a._domainkey.evil.example"), Err(NoAnswer));
    assert!(!dns.known.contains_key("a._domainkey.evil.example"), "nobody was asked");
    assert_eq!(dns.txt("k._domainkey.shop.example"), Ok(vec![String::from("v=DKIM1")]));
    dns.until = Instant::now();
    assert_eq!(dns.txt("k._domainkey.other.example"), Err(NoAnswer), "the time for all of them is over");
    assert!(!dns.known.contains_key("k._domainkey.other.example"));
}

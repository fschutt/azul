use serde_json::json;

use super::*;
use crate::{edge::Rate, visitor::letter::write};

fn rules() -> Mail {
    Mail { to: vec![MailTo::Visitor, MailTo::Address("office@blog.example".into())], per_visitor: Rate::new(3, 3_600), per_site: Rate::new(200, 86_400) }
}

fn visitor(email: Option<&str>, signed_in: bool) -> VisitorClaims {
    let mut visitor = VisitorClaims { signed_in, ..VisitorClaims::default() };
    if let Some(email) = email {
        visitor.claims.insert("user.email".into(), Claim::Bytes(email.as_bytes().to_vec()));
    }
    visitor
}

fn ann() -> VisitorClaims {
    visitor(Some("Ann@Mail.example"), true)
}

fn ask(value: Value) -> Result<Letter, Refusal> {
    read(value.to_string().as_bytes(), &rules(), &ann())
}

#[test]
fn a_receiver_is_one_of_the_file_or_the_visitor() {
    assert_eq!(ask(json!({"to": "self", "text": "a"})).unwrap().to, ["ann@mail.example"]);
    assert_eq!(ask(json!({"to": ["OFFICE@blog.example", "ann@mail.example", "self"], "text": "a"})).unwrap().to, ["office@blog.example", "ann@mail.example"]);
    let hostile = [
        "victim@example.com", "office@blog.example,victim@example.com", "office@blog.example\r\nBcc: victim@example.com", "office@blog.example>\r\nRCPT TO:<victim@example.com", "<victim@example.com>", "\"office@blog.example\" <victim@example.com>",
        "office@blog.example victim@example.com", "victim%example.com@blog.example", "office@blog.example@example.com", "office+x@blog.example", "office@sub.blog.example", "office@blog.example.", "", "root", "self@example.com", "self,victim@example.com",
    ];
    for to in hostile {
        assert_eq!(ask(json!({"to": to, "text": "a"})).unwrap_err().code, "AZ_DENIED", "{to:?}");
        assert_eq!(ask(json!({"to": ["self", to], "text": "a"})).unwrap_err().code, "AZ_DENIED", "one bad receiver refuses the mail: {to:?}");
    }
}

#[test]
fn self_is_the_address_of_the_token_and_of_nothing_else() {
    let mail = json!({"to": "self", "text": "a", "reply_to": "victim@example.com"}).to_string();
    for who in [visitor(None, true), visitor(Some("ann@mail.example"), false), visitor(Some("a@b\r\nBcc: x@y.example"), true), visitor(Some(""), true), VisitorClaims::anonymous()] {
        assert_eq!(read(mail.as_bytes(), &rules(), &who).unwrap_err().code, "AZ_DENIED");
    }
    let office_only = Mail { to: vec![MailTo::Address("office@blog.example".into())], ..rules() };
    assert_eq!(read(mail.as_bytes(), &office_only, &ann()).unwrap_err().code, "AZ_DENIED");
    let nobody = Mail { to: vec![], ..rules() };
    assert!(read(mail.as_bytes(), &nobody, &ann()).is_err());
}

#[test]
fn what_is_no_mail_is_refused() {
    let bad = [
        json!([]), json!({}), json!({"to": "self"}), json!({"to": [], "text": "a"}), json!({"to": 5, "text": "a"}), json!({"to": [5], "text": "a"}), json!({"to": "self", "text": 5}), json!({"to": "self", "text": "a", "headers": "X: y"}), json!({"to": "self", "text": "a", "cc": "x@y.example"}),
        json!({"to": "self", "text": "a", "attachments": []}), json!({"to": "self", "text": "a", "from": "boss@blog.example"}), json!({"to": "self", "text": "a", "subject": "a".repeat(501)}), json!({"to": vec!["self"; 6], "text": "a"}), json!({"to": "self", "text": "a", "reply_to": "a@b.example\r\nBcc: x@y.example"}),
    ];
    for value in bad {
        assert_eq!(ask(value.clone()).unwrap_err().code, "AZ_BAD_REQUEST", "{value}");
    }
    assert!(read(b"\xff", &rules(), &ann()).is_err());
}

/// The headers of a mail, unfolded.
fn headers(mail: &str) -> Vec<(String, String)> {
    mail.split("\r\n\r\n").next().unwrap().replace("\r\n ", " ").split("\r\n").map(|line| line.split_once(": ").map(|(name, value)| (name.to_string(), value.to_string())).unwrap_or_else(|| panic!("{line:?}"))).collect()
}

#[test]
fn nothing_that_a_visitor_writes_becomes_a_header_or_an_end() {
    let evil = "hi\r\nBcc: victim@example.com\r\n\r\n.\r\nMAIL FROM:<x@y.example>\r\n--=-0123\r\n\u{0}\u{202e}";
    for letter in [json!({"to": "self", "subject": evil, "text": evil}), json!({"to": "self", "subject": evil, "html": evil}), json!({"to": "self", "subject": evil, "text": evil, "html": evil}), json!({"to": "self", "subject": "ä€😀".repeat(40), "text": ".\r\n.\r\n"})] {
        let mail = write(&ask(letter).unwrap(), "ann@mail.example", "blog@blog.example", "blog.example", "0123", 1_800_000_000);
        assert!(mail.is_ascii() && mail.ends_with("\r\n"));
        for line in mail.split("\r\n") {
            assert!(line.len() <= 200 && !line.starts_with('.') && !line.contains(['\r', '\n', '\0']), "{line:?}");
        }
        let names: Vec<String> = headers(&mail).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names[..8], ["Date", "From", "To", "Reply-To", "Subject", "Message-ID", "Auto-Submitted", "MIME-Version"]);
        assert!(names[8..].iter().all(|name| name.starts_with("Content-")) && !mail.contains("Bcc") && !mail.contains("MAIL FROM"));
    }
}

#[test]
fn a_mail_says_what_the_visitor_wrote() {
    let letter = ask(json!({"to": "office@blog.example", "subject": "Grüße aus Köln und noch viel mehr als in ein codiertes Wort passt, bis zum Ende", "text": "eins\nzwei", "html": "<b>eins</b>"})).unwrap();
    assert_eq!(letter.reply_to.as_deref(), Some("ann@mail.example"), "the office answers the visitor");
    let mail = write(&letter, "office@blog.example", "blog@blog.example", "blog.example", "0123", 1_800_000_000);
    let head = headers(&mail);
    let value = |name: &str| head.iter().find(|(have, _)| have == name).unwrap().1.clone();
    assert_eq!((value("From"), value("To"), value("Message-ID")), ("<blog@blog.example>".into(), "<office@blog.example>".into(), "<0123@blog.example>".into()));
    let decode = |text: &str| crate::relay::backend::base64_decode(text).unwrap();
    let subject: Vec<u8> = value("Subject").split(' ').flat_map(|word| decode(word.strip_prefix("=?utf-8?B?").unwrap().strip_suffix("?=").unwrap())).collect();
    assert_eq!(String::from_utf8(subject).unwrap(), letter.subject);
    assert!(value("Subject").split(' ').all(|word| word.len() <= 75));
    let parts: Vec<&str> = mail.split("--=-0123").collect();
    assert_eq!((parts.len(), parts[3]), (4, "--\r\n"));
    let body = |part: &str| String::from_utf8(decode(&part.split("\r\n\r\n").nth(1).unwrap().replace("\r\n", ""))).unwrap();
    assert_eq!((body(parts[1]), body(parts[2])), ("eins\r\nzwei".into(), "<b>eins</b>".into()));
}

#[test]
fn plain_addresses_only() {
    for good in ["a@b.example", "ann.lee+x@mail.example.co", "o'neil@b.example", "a@1.2.de"] {
        assert!(is_address(good), "{good}");
    }
    for bad in ["", "a", "@b.example", "a@", "a@b", "a@b..example", "a@-b.example", ".a@b.example", "a..b@b.example", "a b@b.example", "\"a\"@b.example", "a@[127.0.0.1]", "a@127.0.0.1", "a@b.example>", "a@b.example\n", "ä@b.example", "a@b@c.example", "a,b@c.example", "a:b@c.example", "a%b@c.example", &format!("{}@b.example", "a".repeat(65))] {
        assert!(!is_address(bad), "{bad:?}");
    }
}

use std::sync::{Arc, Mutex};

use super::{colour_of, crlf, Client, DavError, Fetched, Kind, Login, When};
use crate::{
    http::{retry_after, Http, NetError, Request, Response},
    url::Url,
};

/// Answers from a list, and the requests that came.
struct Script {
    answers: Mutex<Vec<Response>>,
    asked: Mutex<Vec<Request>>,
}

impl Http for Script {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        self.asked.lock().unwrap().push(request.clone());
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() {
            return Err(NetError::Timeout);
        }
        Ok(answers.remove(0))
    }
}

fn answer(status: u16, headers: &[(&str, &str)], body: &str) -> Response {
    let headers = headers.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect();
    Response { status, headers, body: body.as_bytes().to_vec() }
}

fn client(answers: Vec<Response>) -> (Arc<Script>, Client) {
    let script = Arc::new(Script { answers: Mutex::new(answers), asked: Mutex::default() });
    let login = Login { user: "ann".into(), password: "s3cret".into() };
    (script.clone(), Client::new(script, Some(login), vec!["Dav.example.org".into()]))
}

fn book() -> Url {
    Url::parse("https://dav.example.org/dav/ann/book/").unwrap()
}

fn multi(inner: &str) -> Response {
    answer(207, &[], &format!("<d:multistatus xmlns:d=\"DAV:\" xmlns:b=\"urn:ietf:params:xml:ns:carddav\">{inner}</d:multistatus>"))
}

#[test]
fn the_password_goes_to_no_other_host() {
    let to_evil = answer(301, &[("Location", "https://evil.example/dav/")], "");
    let (script, c) = client(vec![to_evil]);
    assert_eq!(c.listing(&book()), Err(DavError::OtherHost("evil.example".into())));
    assert_eq!(script.asked.lock().unwrap().len(), 1, "nothing was sent there");
    let (_, c) = client(vec![answer(302, &[("Location", "http://dav.example.org/")], "")]);
    assert!(matches!(c.listing(&book()), Err(DavError::Strange(_))), "not over an open line");
    let around = || answer(301, &[("Location", "/dav/ann/book/")], "");
    let (_, c) = client((0..20).map(|_| around()).collect());
    assert!(matches!(c.listing(&book()), Err(DavError::Strange(_))));
}

#[test]
fn a_password_is_in_no_debug_text() {
    let (script, c) = client(vec![multi("")]);
    c.listing(&book()).unwrap();
    let said = format!("{c:?} {:?}", script.asked.lock().unwrap());
    assert!(!said.contains("s3cret") && !said.contains("YW5uOnMzY3JldA=="), "{said}");
    let sent = script.asked.lock().unwrap()[0].headers.iter().any(|(n, v)| *n == "Authorization" && v == "Basic YW5uOnMzY3JldA==");
    assert!(sent);
}

#[test]
fn an_answer_that_names_other_places_is_not_followed_there() {
    let one = |href: &str| format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
    let all: String = ["/dav/ann/book/", "/dav/ann/book/a.vcf", "/dav/ben/book/b.vcf", "https://evil.example/dav/ann/book/c.vcf", "/dav/ann/book/sub/d.vcf", "../../../../etc/passwd"].iter().map(|h| one(h)).collect();
    let (_, c) = client(vec![multi(&all)]);
    let names: Vec<String> = c.listing(&book()).unwrap().changed.into_iter().map(|(u, _)| u.to_string()).collect();
    assert_eq!(names, vec!["https://dav.example.org/dav/ann/book/a.vcf"]);
}

#[test]
fn what_an_error_says() {
    let url = book().entry("a.vcf");
    let put = |r: Response| client(vec![r]).1.put(&url, Kind::Contacts, "x", &When::New).unwrap_err();
    assert_eq!(put(answer(401, &[("WWW-Authenticate", "Basic realm=x")], "")), DavError::Login);
    assert_eq!(put(answer(401, &[("WWW-Authenticate", "Digest realm=x")], "")), DavError::LoginKind("Digest".into()));
    assert_eq!(put(answer(412, &[], "")), DavError::Changed);
    assert_eq!(put(answer(403, &[], "")), DavError::Refused(403));
    assert_eq!(put(answer(507, &[], "")), DavError::Full);
    assert_eq!(put(answer(503, &[("Retry-After", "120")], "")), DavError::Busy(Some(std::time::Duration::from_secs(120))));
    let taken = "<d:error xmlns:d=\"DAV:\" xmlns:b=\"urn:ietf:params:xml:ns:carddav\"><b:no-uid-conflict><d:href>/x.vcf</d:href></b:no-uid-conflict></d:error>";
    assert_eq!(put(answer(409, &[], taken)), DavError::UidTaken(Some("/x.vcf".into())));
    // an old token is said in many ways; without a token the same answers are what they are
    for status in [400, 403, 409, 410, 412] {
        let (_, c) = client(vec![answer(status, &[], "")]);
        assert_eq!(c.changes(&book(), Some("old")), Err(DavError::TokenGone), "{status}");
    }
    let (_, c) = client(vec![answer(403, &[], "")]);
    assert_eq!(c.changes(&book(), None), Err(DavError::Refused(403)));
}

#[test]
fn conditions_go_with_every_write() {
    let url = book().entry("a.vcf");
    let (script, c) = client(vec![answer(201, &[("ETag", "\"7\"")], ""), answer(204, &[("ETag", "W/\"8\"")], ""), answer(404, &[], "")]);
    assert_eq!(c.put(&url, Kind::Contacts, "a\nb\r\n", &When::New), Ok(Some("\"7\"".into())));
    assert_eq!(c.put(&url, Kind::Contacts, "a", &When::Still("\"7\"")), Ok(None), "a weak tag is none to go on from");
    assert_eq!(c.delete(&url, "\"8\""), Ok(()), "gone already is deleted");
    let asked = script.asked.lock().unwrap();
    let has = |i: usize, name: &str, value: &str| asked[i].headers.iter().any(|(n, v)| *n == name && v == value);
    assert!(has(0, "If-None-Match", "*") && has(1, "If-Match", "\"7\"") && has(2, "If-Match", "\"8\"") && has(2, "Schedule-Reply", "F"));
    assert_eq!(asked[0].body, b"a\r\nb\r\n");
}

#[test]
fn entries_without_their_text_are_asked_for_alone() {
    let a = book().entry("a.vcf");
    let half = multi("<d:response><d:href>/dav/ann/book/a.vcf</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
    let (_, c) = client(vec![half, answer(200, &[("ETag", "\"1\"")], "BEGIN:VCARD\nEND:VCARD\n")]);
    let got = c.fetch(&book(), Kind::Contacts, std::slice::from_ref(&a)).unwrap();
    assert_eq!(got, vec![Fetched::Entry { url: a, etag: "\"1\"".into(), text: "BEGIN:VCARD\r\nEND:VCARD\r\n".into() }]);
}

#[test]
fn small_things() {
    assert_eq!(crlf("a\nb\r\nc\n\n"), "a\r\nb\r\nc\r\n\r\n");
    assert_eq!(colour_of("#FF8800FF").as_deref(), Some("#ff8800"));
    assert_eq!(colour_of(" #f80 ").as_deref(), Some("#ff8800"));
    assert_eq!(colour_of("red"), None);
    assert_eq!(colour_of("#ggg"), None);
    assert_eq!(retry_after("99999999", 0).unwrap().as_secs(), 86_400);
    assert_eq!(retry_after("Mon, 21 Dec 2026 22:01:00 GMT", 1_797_890_400).map(|d| d.as_secs()), Some(60));
    assert_eq!(retry_after("soon", 0), None);
}

#[test]
fn a_star_allows_the_names_below_a_domain_and_no_other() {
    let allowed = |a: &str, h: &str| super::is_host_allowed(a, h);
    assert!(allowed("*.icloud.com", "p42-caldav.icloud.com") && allowed("dav.example.org", "dav.example.org"));
    assert!(!allowed("*.icloud.com", "icloud.com") && !allowed("*.icloud.com", "evilicloud.com"));
    assert!(!allowed("*.icloud.com", "icloud.com.evil.example") && !allowed("example.org", "dav.example.org"));
}

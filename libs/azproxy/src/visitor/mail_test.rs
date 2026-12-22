use std::net::TcpListener;

use super::*;
use crate::visitor::words::LANGUAGES;

fn server(answers: &'static [&'static str]) -> (u16, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut heard = String::new();
        for answer in answers {
            let _ = stream.write_all(answer.as_bytes());
            let mut text = answer.starts_with("354");
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return heard;
                }
                heard.push_str(&line);
                if !text || line == ".\r\n" {
                    text = false;
                    break;
                }
            }
        }
        heard
    });
    (port, thread)
}

fn mail(port: u16) -> Mail {
    Mail { host: "127.0.0.1".to_string(), port, implicit_tls: false, user: Some("shop".to_string()), password: Some(zeroize::Zeroizing::new("pw".to_string())), from: "shop@example.org".to_string() }
}

fn no_tls() -> Result<Arc<ClientConfig>, String> {
    Err("no TLS in this test".to_string())
}

#[test]
fn a_mail_is_handed_over_line_by_line() {
    let (port, thread) = server(&["220 hi\r\n", "250-hi\r\n250 AUTH LOGIN PLAIN\r\n", "235 ok\r\n", "250 ok\r\n", "250 ok\r\n", "354 go\r\n", "250 queued\r\n"]);
    let mail = mail(port);
    let text = message(&mail, "anna@example.org", "shop.example.org", "https://shop.example.org/_azl/auth/mail?t=AAA", &LANGUAGES[1], "id1", 1_800_000_000);
    send(&mail, "anna@example.org", &text, &no_tls).unwrap();
    let heard = thread.join().unwrap();
    assert!(heard.starts_with("EHLO example.org\r\nAUTH PLAIN AHNob3AAcHc=\r\nMAIL FROM:<shop@example.org>\r\nRCPT TO:<anna@example.org>\r\nDATA\r\n"), "{heard}");
    assert!(heard.ends_with("\r\n.\r\nQUIT\r\n"), "{heard}");
    let coded: String = heard.split_once("\r\n\r\n").unwrap().1.split("\r\n.\r\n").next().unwrap().split_whitespace().collect();
    let body = String::from_utf8(crate::acme::unbase64(&coded, false).unwrap()).unwrap();
    assert!(body.contains("anzumelden") && body.contains("\r\nhttps://shop.example.org/_azl/auth/mail?t=AAA\r\n"), "{body}");
    assert!(heard.lines().all(|line| line.len() <= 998 && line.is_ascii()));
}

#[test]
fn a_refusal_names_the_step_and_never_the_login() {
    let (port, thread) = server(&["220 hi\r\n", "250 AUTH PLAIN\r\n", "535 5.7.8 no\r\n"]);
    let why = probe(&mail(port), &no_tls).unwrap_err();
    assert_eq!(why, "the login: the mail server answered 535 5.7.8 no");
    drop(thread);
}

#[test]
fn a_server_that_offers_starttls_gets_no_login_before_it() {
    let (port, thread) = server(&["220 hi\r\n", "250-STARTTLS\r\n250 AUTH PLAIN\r\n", "220 go\r\n"]);
    assert_eq!(probe(&mail(port), &no_tls).unwrap_err(), "no TLS in this test");
    assert!(!thread.join().unwrap().contains("AUTH"));
}

#[test]
fn text_that_is_no_smtp_is_an_error() {
    for answers in [&["HTTP/1.1 400 Bad Request\r\n"] as &'static [&'static str], &["\r\n"], &["554 go away\r\n"]] {
        let (port, _thread) = server(answers);
        assert!(probe(&mail(port), &no_tls).is_err());
    }
}

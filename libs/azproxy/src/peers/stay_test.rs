use super::*;

fn through(server: Option<&str>, pieces: &[&str]) -> String {
    let mut out = Vec::new();
    let mut writer = Marked::new(&mut out, server, true);
    for piece in pieces {
        writer.write_all(piece.as_bytes()).unwrap();
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn an_answer_with_a_cookie_of_the_app_brings_the_mark_of_its_server_and_no_other_does() {
    let mark = format!("Set-Cookie: azp-at={}; Max-Age=2592000; Path=/; HttpOnly; SameSite=Lax; Secure\r\n", mark_of("one"));
    let signed_in = ["HTTP/1.1 100 Continue\r\n\r\n", "HTTP/1.1 302 Found\r\nset-cookie: PHPSESSID=5\r\nLocation: /\r\n\r\n", "HTTP/1.1 is a text\r\nSet-Cookie: x=1\r\n\r\n"];
    assert_eq!(through(Some("one"), &signed_in), signed_in.concat().replacen("302 Found\r\n", &format!("302 Found\r\n{mark}"), 1));
    assert_eq!(through(None, &signed_in), signed_in.concat(), "an app with one server");
    let page = ["HTTP/1.1 200 OK\r\nSet-Cookie: azp-bucket=5\r\nSet-Cookie: __Host-azl-s=1\r\n\r\nSet-Cookie: a=1"];
    assert_eq!(through(Some("one"), &page), page.concat(), "cookies of the proxy, and a text that names one");
}

#[test]
fn a_mark_is_read_from_the_cookies_and_says_no_name() {
    let request = |cookie: &str| azrun::http::read_request(&mut std::io::Cursor::new(format!("GET / HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\n\r\n")), 4096).unwrap();
    assert_eq!(mark_in(&request("a=1; azp-at=0a1b; b=2")), Some("0a1b"));
    assert_eq!((mark_in(&request("xazp-at=1; azp-at2=1")), mark_in(&request("azp-at"))), (None, None));
    assert!(mark_of("one") != mark_of("two") && mark_of("one").len() == 12);
}

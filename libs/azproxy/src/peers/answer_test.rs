use super::*;
use crate::peers::pass::question;

#[test]
fn what_one_server_asks_is_what_the_other_reads_and_a_visitor_cannot_forge_it() {
    let head = "POST /save?a=1 HTTP/1.1\r\nHost: blog.example\r\nCookie: a=b\r\nX-Azproxy-Trust: yes\r\nX-Forwarded-For: 6.6.6.6\r\nX-Azrun-Site: other\r\nExpect: 100-continue\r\noffer: 1\r\nContent-Length: 3\r\n\r\n";
    let request = raw::read_request(&mut Cursor::new(head), 65536).unwrap();
    let add = [("Set-Cookie".to_string(), "azp-bucket=1".to_string()), ("Bad".to_string(), "x\r\nInjected: 1".to_string())];
    let visit = Visit { site: "blog.example", version: None, peer: "203.0.113.9".parse().unwrap(), https: true, body_cap: 77, wait: Duration::from_secs(9), pause: Duration::from_secs(60), add_headers: &add, error_page: None, ahead: None, patient: false };
    let text = question("blog.example", Which::OnSite(4), &request, true, &visit, true);
    let (first, rest) = text.split_once('\n').unwrap();
    assert_eq!(first, "pass blog.example");
    let passed = read_pass(rest).unwrap();
    assert!(passed.signed_in && !read_pass(&rest.replace("signed-in\n", "")).unwrap().signed_in);
    assert_eq!((passed.asked, passed.address, passed.https, passed.body_cap, passed.wait, is_offer(rest)), (Which::OnSite(4), visit.peer, true, 77, visit.wait, true));
    // A server that does not say from where the visitor comes does not make him one of this computer.
    let silent = read_pass(&rest.replace("address 203.0.113.9\n", "")).unwrap().address;
    assert_eq!(silent.to_string(), "0.0.0.0");
    // The time of the server that the visitor is connected to. One of an earlier version does not say it, and then the own time counts.
    assert_eq!((passed.pause, read_pass(&rest.replace("pause 60\n", "")).unwrap().pause), (Some(visit.pause), None));
    // For whom the version is asked goes along.
    for which in [Which::Live, Which::OnSite(4), Which::Preview(4)] {
        let text = question("blog.example", which, &request, true, &visit, true);
        assert_eq!(read_pass(text.split_once('\n').unwrap().1).unwrap().asked, which);
    }
    assert_eq!(passed.add, add[..1]);
    assert_eq!((passed.request.method.as_str(), passed.request.target.as_str()), ("POST", "/save?a=1"));
    assert!(!is_offer(&question("blog.example", Which::Live, &request, false, &visit, false)), "a header of the visitor is no word of a server");
    let names: Vec<&str> = passed.request.headers.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Host", "Cookie", "offer", "Content-Length"]);
}

#[test]
fn a_text_that_is_no_passed_request_is_none() {
    for text in ["", "version 1", "version x\n\nGET / HTTP/1.1\r\n\r\n", "address nowhere\n\nGET / HTTP/1.1\r\n\r\n", "https 1\n\nhello", "add nothing\n\nGET / HTTP/1.1\r\n\r\n"] {
        assert!(read_pass(text).is_none(), "{text:?}");
    }
}

#[test]
fn a_connection_that_starts_with_tls_is_a_link_and_nothing_is_taken_from_it() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    for (first, link) in [(&b"\x16\x03\x01"[..], true), (b"GET / HTTP/1.1\r\n", false), (b"", false)] {
        let mut from = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        from.write_all(first).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        assert_eq!(is_link(&stream, Duration::from_millis(500)), link, "{first:?}");
        drop(from);
        let mut there = Vec::new();
        stream.read_to_end(&mut there).unwrap();
        assert_eq!(there, first);
    }
}

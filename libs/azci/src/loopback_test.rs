use super::*;

#[test]
fn this_machine_is_found_by_its_host_with_or_without_a_port() {
    for good in [
        "http://127.0.0.1:8080",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1",
        "http://127.0.0.1/v2/pipeline",
        "http://localhost:1",
        "http://localhost:65535/a?b=c",
        "http://localhost",
        "http://[::1]:9000/x",
        "http://[::1]",
    ] {
        assert!(this_machine(good), "{good}");
    }
}

#[test]
fn another_host_that_starts_like_this_machine_is_refused() {
    for bad in [
        // a user part in front of another host
        "http://127.0.0.1:80@evil.example/",
        "http://127.0.0.1@evil.example",
        "http://localhost:80@evil.example/path",
        "http://user:pass@127.0.0.1:80/",
        "http://127.0.0.1:80%40evil.example/",
        "http://127.0.0.1:80\\@evil.example/",
        // a longer host name
        "http://localhost.evil.example",
        "http://localhost.evil.example:80/",
        "http://127.0.0.1.evil.example:80",
        "http://127.0.0.10:80",
        "http://127.0.0.2:80",
        "http://localhost.:80",
        "http://xlocalhost:80",
        "http://[::1].evil.example/",
        "http://[::2]:80",
        // a port of another shape
        "http://127.0.0.1:80a",
        "http://127.0.0.1:",
        "http://127.0.0.1:65536",
        "http://127.0.0.1:123456",
        "http://127.0.0.1:-1",
        "http://127.0.0.1::80",
        "http://localhost:80:90",
        // the host in the path, the query or the fragment
        "http://evil.example/127.0.0.1:80",
        "http://evil.example/?h=localhost:80",
        "http://evil.example#127.0.0.1:80",
        "http://evil.example",
        // another scheme
        "https://127.0.0.1:80",
        "ftp://127.0.0.1:80",
        "HTTP://127.0.0.1:80",
        "127.0.0.1:80",
        "http:/127.0.0.1:80",
        "http:///127.0.0.1:80",
        "",
        // a space, a control character or a backslash anywhere
        "http://127.0.0.1:80/a b",
        "http://127.0.0.1:80/\n",
        "http://127.0.0.1:80\t@evil.example",
        "http://127.0.0.1:80/a\\b",
    ] {
        assert!(!this_machine(bad), "{bad}");
    }
}

#[test]
fn a_request_goes_to_https_anywhere_and_to_http_only_on_this_machine() {
    assert!(reachable("https://x.turso.io"));
    assert!(reachable("https://store.example.test:8443/v1"));
    assert!(reachable("http://127.0.0.1:8080/v2/pipeline"));
    assert!(!reachable("http://example.com"));
    assert!(!reachable("http://127.0.0.1:80@evil.example/"));
    assert!(!reachable("http://localhost.evil.example"));
    assert!(!reachable("httpx://localhost:80"));
}

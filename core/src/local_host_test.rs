use super::{host_of, names_this_computer};

#[test]
fn a_name_of_the_internet_is_not_this_computer() {
    for host in [
        "localhost",
        "LOCALHOST:80",
        "localhost.:8080",
        "app.localhost:1",
        "127.0.0.1",
        "127.0.0.1:8080",
        "[::1]:8080",
        "[::1]",
        "0.0.0.0:1",
    ] {
        assert!(names_this_computer(host), "{host}");
    }
    for host in [
        "",
        "evil.example",
        "evil.example:8080",
        "localhost.evil.example",
        "127.0.0.1.evil.example",
        "notlocalhost",
        "[evil.example]:80",
        "localhost:x",
    ] {
        assert!(!names_this_computer(host), "{host}");
    }
}

#[test]
fn the_host_of_an_authority_is_what_stands_before_its_port() {
    assert_eq!(host_of("127.0.0.1:8765"), "127.0.0.1");
    assert_eq!(host_of("localhost"), "localhost");
    assert_eq!(host_of("[::1]:8765"), "::1");
}

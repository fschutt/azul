use super::*;

#[test]
fn an_address_of_a_home_an_office_or_this_machine_is_not_public() {
    for no in [
        "127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.127.0.1", "0.0.0.0", "0.1.2.3", "224.0.0.1", "255.255.255.255", "240.0.0.1", "198.18.0.1", "192.0.0.1",
        "192.0.2.1", "203.0.113.5", "::1", "::", "fe80::1", "fc00::1", "fd12::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:192.168.0.1", "::127.0.0.1", "64:ff9b::a00:1", "2002:7f00:1::", "2002:c0a8:101::1", "2001::1", "2001:db8::1", "100::1", "5f00::1",
    ] {
        assert!(!is_public(no.parse().unwrap()), "{no}");
    }
    for yes in ["1.1.1.1", "140.82.121.6", "100.128.0.1", "172.32.0.1", "2606:4700::1111", "2001:4860:4860::8888", "::ffff:1.1.1.1", "64:ff9b::101:101"] {
        assert!(is_public(yes.parse().unwrap()), "{yes}");
    }
}

#[test]
fn a_name_that_leads_into_this_machine_leads_nowhere() {
    let web = Web::new(&["old.example".to_string()]).unwrap();
    let why = web.send(Sending { host: "localhost", port: 443, method: "GET", target: "/secret-path", headers: &[], body: None }).err().unwrap();
    assert!(why.contains("not found") && !why.contains("secret-path"), "{why}");
    let why = web.send(Sending { host: "localhost", port: 443, method: "GET", target: "/a b", headers: &[], body: None }).err().unwrap();
    assert!(why.contains("cannot be sent") && !why.contains("a b"), "{why}");
}

#[test]
fn it_follows_what_the_person_has_blocked() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || Web::new(&[]).is_ok_and(|web| web.0.unreadable().is_none()));
}

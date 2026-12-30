use super::*;

#[test]
fn an_address_of_a_home_an_office_or_this_machine_is_not_public() {
    for no in [
        "127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.127.0.1", "0.0.0.0", "0.1.2.3", "224.0.0.1", "255.255.255.255", "240.0.0.1", "198.18.0.1", "192.0.0.1",
        "192.0.2.1", "203.0.113.5",
        // the platforms of the clouds: Azure, IBM, Alibaba, Tencent, AWS for containers, Scaleway, and by IPv6 AWS, Google, Oracle, Scaleway, Akamai
        "168.63.129.16", "161.26.0.10", "166.8.0.1", "166.11.255.255", "100.100.100.200", "169.254.0.23", "169.254.170.2", "169.254.42.42", "fd00:ec2::254", "fd20:ce::254", "fd00:c1::a9fe:a9fe", "fd00:42::42", "fd00:a9fe:a9fe::1", "::ffff:168.63.129.16", "64:ff9b::a83f:8110",
        "::1", "::", "fe80::1", "fc00::1", "fd12::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:192.168.0.1", "::127.0.0.1", "64:ff9b::a00:1", "2002:7f00:1::", "2002:c0a8:101::1", "2001::1", "2001:db8::1", "100::1", "5f00::1",
    ] {
        assert!(!is_public(no.parse().unwrap()), "{no}");
    }
    for yes in ["1.1.1.1", "140.82.121.6", "100.128.0.1", "172.32.0.1", "168.63.129.15", "168.63.129.17", "161.25.255.255", "161.27.0.1", "166.7.255.255", "166.12.0.1", "2606:4700::1111", "2001:4860:4860::8888", "::ffff:1.1.1.1", "64:ff9b::101:101"] {
        assert!(is_public(yes.parse().unwrap()), "{yes}");
    }
}

/// A rented server has a public address, and what listens there for the machine itself does not expect a job.
#[test]
fn a_public_address_of_this_machine_or_its_network_is_not_outside() {
    let at = |text: &str| text.parse::<IpAddr>().unwrap();
    let ours = |address: IpAddr| address == at("140.82.121.6");
    assert_eq!(["140.82.121.6", "140.82.121.7", "10.0.0.1"].map(|text| outside(at(text), ours)), [false, true, false]);
    // the kernel gives a port on an address of its own only
    assert!(is_of_this_network(at("127.0.0.1")) && is_of_this_network(at("::ffff:127.0.0.1")));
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

#[test]
fn an_address_of_the_own_network_is_known_by_the_tables_of_the_kernel() {
    let six = "20010db8000100020000000000000005 02 40 00 00 eth0\nfe800000000000000000000000000005 02 40 20 80 eth0\n00000000000000000000000000000001 01 80 10 80 lo\n";
    let in_six = |text: &str| in_a_prefix(text.parse().unwrap(), six);
    assert!(in_six("2001:db8:1:2::5") && in_six("2001:db8:1:2:ffff::9") && !in_six("2001:db8:1:3::5") && !in_six("2606:4700::1"));
    // 203.0.113.0/24 on the wire, the rest behind 203.0.113.1
    let four = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\neth0\t00000000\t017100CB\t0003\t0\t0\t100\t00000000\t0\neth0\t007100CB\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\n";
    let in_four = |text: &str| in_a_route(text.parse().unwrap(), four);
    assert!(in_four("203.0.113.77") && !in_four("203.0.114.1") && !in_four("1.1.1.1"));
    assert!(!in_a_prefix("::2".parse().unwrap(), "") && !in_a_route("1.1.1.1".parse().unwrap(), "x"));
}

use super::*;

const ID: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn hosts(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

fn operator(server: &str, names: &[&str]) -> Result<OperatorTrust, String> {
    OperatorTrust::new(ID, "Nordlicht", server, &hosts(names), false, Vec::new())
}

fn test_cluster(server: &str) -> Result<OperatorTrust, String> {
    OperatorTrust::new(ID, "Test cluster", server, &[], true, Vec::new())
}

#[test]
fn a_request_goes_to_the_hosts_of_the_card_and_to_no_other() {
    let nord = operator(
        "https://token.nordlicht.example",
        &[".s3.nordlicht.example", "files.nordlicht.example"],
    )
    .unwrap();
    for url in [
        "https://token.nordlicht.example/v1/drives",
        "https://b1.s3.nordlicht.example/d-1/key",
        "https://a.b.s3.nordlicht.example:8443/d-1/key",
        "HTTPS://FILES.nordlicht.example/x",
    ] {
        assert_eq!(nord.admits(url), Ok(()), "{url}");
    }
    for url in [
        "https://s3.nordlicht.example/x", // the rule names what is below it
        "https://evils3.nordlicht.example/x", // no label border
        "https://token.nordlicht.example.evil.example/",
        "https://nordlicht.example/",
        "https://token.azlin.io/",
        "http://token.nordlicht.example/v1/drives", // in the clear
        "https://127.0.0.1/",
        "http://127.0.0.1:8081/",
        "https://evil.example\\@token.nordlicht.example/",
        "token.nordlicht.example",
        "",
    ] {
        assert!(nord.admits(url).is_err(), "{url:?}");
    }
}

#[test]
fn a_card_of_an_operator_names_neither_this_computer_nor_azlin_nor_an_address() {
    for server in [
        "http://token.nordlicht.example",
        "https://127.0.0.1:8081",
        "https://localhost",
        "https://a.localhost",
        "https://192.0.2.7",
        "https://[2001:db8::1]",
        "https://token.azlin.io",
        "https://azlin.io",
        "https://x.y.azlin.io",
        "https://token.nordlicht.example/path",
        "https://token.nordlicht.example?x",
        "https://ann@token.nordlicht.example",
        "https://token.nordlicht.example\\@evil.example",
        "https://intranet",
        "ftp://token.nordlicht.example",
        "token.nordlicht.example",
        "https://",
        "",
    ] {
        assert!(operator(server, &[]).is_err(), "{server:?}");
    }
    for rule in [
        "com",
        ".com",
        "*.example.com",
        ".azlin.io",
        "s3.azlin.io",
        "10.0.0.1",
        "Upper.example.com",
        "a..b.example",
        "-a.example.com",
        "x.local",
        "",
        ".",
        "a b.example.com",
    ] {
        assert!(
            operator("https://token.nordlicht.example", &[rule]).is_err(),
            "{rule:?}"
        );
    }
    let many: Vec<String> = (0..=MAX_OPERATOR_HOSTS)
        .map(|n| format!("n{n}.example.com"))
        .collect();
    assert!(OperatorTrust::new(
        ID,
        "N",
        "https://token.nordlicht.example",
        &many,
        false,
        Vec::new()
    )
    .is_err());
}

#[test]
fn a_test_cluster_is_this_computer_and_nothing_else() {
    let test = test_cluster("http://127.0.0.1:8081").unwrap();
    assert!(test.is_test());
    for url in [
        "http://127.0.0.1:9001/d-1/key",
        "http://localhost:9002/",
        "http://[::1]:9003/",
    ] {
        assert_eq!(test.admits(url), Ok(()), "{url}");
    }
    for url in [
        "https://storage.example.com/",
        "https://token.azlin.io/",
        "http://192.168.0.4:9001/",
        "http://127.0.0.2/",
        "http://localhost.evil.example/",
    ] {
        assert!(test.admits(url).is_err(), "{url}");
    }
    assert!(test_cluster("http://192.168.0.4:8081").is_err());
    assert!(test_cluster("https://token.example.com").is_err());
    assert!(OperatorTrust::new(
        ID,
        "T",
        "http://127.0.0.1:8081",
        &hosts(&["a.example.com"]),
        true,
        Vec::new()
    )
    .is_err());
}

#[test]
fn an_id_is_64_lower_case_hex_digits() {
    for id in [
        "",
        "00",
        &ID.to_uppercase(),
        &format!("{ID}0"),
        &ID.replace('0', "g"),
    ] {
        assert!(
            OperatorTrust::new(
                id,
                "N",
                "https://token.nordlicht.example",
                &[],
                false,
                Vec::new()
            )
            .is_err(),
            "{id:?}"
        );
    }
}

#[test]
fn an_address_of_a_node_list_stands_in_for_a_host_of_the_card_and_never_for_this_computer() {
    let id = "a".repeat(64);
    let hosts = [String::from(".s3.nord.example")];
    let nord = OperatorTrust::new(&id, "Nord", "https://token.nord.example", &hosts, false, Vec::new()).unwrap();
    assert!(nord.takes_addresses_for("b1.s3.nord.example") && nord.takes_addresses_for("token.nord.example"));
    for host in ["localhost", "127.0.0.1", "evil.example", "token.azlin.io", "", "token.nord.example/x@evil.example"] {
        assert!(!nord.takes_addresses_for(host), "{host}");
    }
    let test = OperatorTrust::new(&id, "Test", "http://localhost:8081", &[], true, Vec::new()).unwrap();
    assert!(!test.takes_addresses_for("localhost") && !test.takes_addresses_for("127.0.0.1"));
}

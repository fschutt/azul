use super::*;

#[test]
fn the_defaults_round_trip() {
    let config = Config::default();
    assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    assert_eq!(config.to_text(), "azproxy-config 1\nroot /var/lib/azproxy\nbind 127.0.0.1\nport 8080\npoll 60\n");
}

#[test]
fn a_changed_config_round_trips() {
    let config = Config { root: PathBuf::from("/srv/proxy"), bind: "::1".to_string(), port: 9000, poll_seconds: 600, proxy_from: Trusted::default(), https: None, network_pages: NetworkPages::Shared, runtime: None };
    assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
}

#[test]
fn a_bad_value_is_refused_with_the_name_of_the_line() {
    let good = Config::default().to_text();
    for (from, to, word) in [
        ("root /var/lib/azproxy", "root var/lib", "root"),
        ("root /var/lib/azproxy", "root /var/../etc", "root"),
        ("bind 127.0.0.1", "bind example.org", "bind"),
        ("bind 127.0.0.1", "bind -oProxyCommand=x", "bind"),
        ("port 8080", "port 0", "port"),
        ("port 8080", "port 70000", "port"),
        ("poll 60", "poll 4", "poll"),
        ("poll 60", "poll 100000", "poll"),
    ] {
        let error = Config::parse(&good.replace(from, to)).unwrap_err();
        assert_eq!(error.code, "config-bad", "{to}");
        assert!(error.message.contains(word), "{}", error.message);
    }
}

#[test]
fn the_pages_of_a_network_are_own_until_the_file_says_shared() {
    let usual = Config::default();
    assert_eq!(usual.network_pages, NetworkPages::Own);
    let shared = Config { network_pages: NetworkPages::Shared, ..Config::default() };
    assert_eq!(shared.to_text(), format!("{}network-pages shared\n", usual.to_text()));
    assert_eq!(Config::parse(&shared.to_text()).unwrap(), shared);
    assert_eq!(Config::parse(&format!("{}network-pages own\n", usual.to_text())).unwrap(), usual);
    let error = Config::parse(&format!("{}network-pages on\n", usual.to_text())).unwrap_err();
    assert!(error.message.contains("own or shared"), "{}", error.message);
}

#[test]
fn an_unknown_line_or_a_missing_line_is_refused() {
    let good = Config::default().to_text();
    assert!(Config::parse(&format!("{good}tls yes\n")).is_err());
    assert!(Config::parse(&good.replace("poll 60\n", "")).is_err());
    assert!(Config::parse("azproxy-config 2\n").is_err());
}

#[test]
fn only_an_address_is_a_bind() {
    assert!(valid_bind("127.0.0.1") && valid_bind("0.0.0.0") && valid_bind("::") && valid_bind("2001:db8::1"));
    assert!(!valid_bind("") && !valid_bind("localhost") && !valid_bind("1.2.3") && !valid_bind("1.2.3.4:80"));
}

#[test]
fn plain_http_is_for_this_computer_only() {
    assert_eq!(DEFAULT_BIND, "127.0.0.1");
    assert!(is_loopback("127.0.0.1") && is_loopback("127.1.2.3") && is_loopback("::1"));
    assert!(!is_loopback("0.0.0.0") && !is_loopback("::") && !is_loopback("192.168.1.5") && !is_loopback("2001:db8::1") && !is_loopback("localhost") && !is_loopback(""));
    assert!(check_bind("127.0.0.1", false).is_ok() && check_bind("::1", false).is_ok());
    for public in ["0.0.0.0", "::", "203.0.113.7"] {
        let error = check_bind(public, false).unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (2, "plain-http-public"));
        assert!(error.message.contains(public) && error.message.contains("TLS front") && error.message.contains("--https-bind"), "{}", error.message);
        assert!(check_bind(public, true).is_ok(), "with HTTPS set up the address is the owner's choice");
    }
}

#[test]
fn the_https_lines_round_trip() {
    let config = Config { https: Some(Https { bind: "0.0.0.0".to_string(), port: 443, redirect_port: Some(80), policy: Policy::Hybrid }), ..Config::default() };
    assert!(config.to_text().ends_with("poll 60\nhttps-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\n"), "{}", config.to_text());
    assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    let strict = Config { https: Some(Https { bind: "::".to_string(), port: 8443, redirect_port: None, policy: Policy::PostQuantumOnly }), ..Config::default() };
    assert!(strict.to_text().ends_with("https-port 8443\ngroups post-quantum-only\n"), "{}", strict.to_text());
    assert_eq!(Config::parse(&strict.to_text()).unwrap(), strict);
}

#[test]
fn a_config_without_https_lines_is_the_old_one() {
    let text = "azproxy-config 1\nroot /var/lib/azproxy\nbind 127.0.0.1\nport 8080\npoll 60\n";
    assert_eq!(Config::parse(text).unwrap().https, None);
}

#[test]
fn a_bad_https_line_is_refused() {
    let good = format!("{}https-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\ngroups hybrid\n", Config::default().to_text());
    Config::parse(&good).unwrap();
    for (from, to, word) in [("https-bind 0.0.0.0", "https-bind example.org", "https-bind"), ("https-port 443", "https-port 0", "https-port"), ("redirect-port 80", "redirect-port 70000", "redirect-port"), ("groups hybrid", "groups classical", "groups")] {
        let error = Config::parse(&good.replace(from, to)).unwrap_err();
        assert_eq!(error.code, "config-bad", "{to}");
        assert!(error.message.contains(word), "{}", error.message);
    }
    let only_port = format!("{}https-port 443\n", Config::default().to_text());
    assert!(Config::parse(&only_port).is_err(), "https-port without https-bind");
    let only_redirect = format!("{}redirect-port 80\n", Config::default().to_text());
    assert!(Config::parse(&only_redirect).is_err(), "redirect-port without https-bind");
}

#[test]
fn a_plain_listener_takes_only_the_addresses_of_its_exposure() {
    assert!(check_exposed_bind("127.0.0.1", Exposure::ThisComputer).is_ok());
    assert_eq!(check_exposed_bind("192.168.1.20", Exposure::ThisComputer).unwrap_err().code, "plain-http-public");
    assert!(check_exposed_bind("192.168.1.20", Exposure::LocalNetwork).is_ok() && check_exposed_bind("::1", Exposure::LocalNetwork).is_ok());
    assert_eq!(check_exposed_bind("203.0.113.5", Exposure::LocalNetwork).unwrap_err().code, "plain-http-public");
}

use super::*;

#[test]
fn the_defaults_round_trip() {
    let config = Config::default();
    assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    assert_eq!(config.to_text(), "azproxy-config 1\nroot /var/lib/azproxy\nbind 127.0.0.1\nport 8080\npoll 30\n");
}

#[test]
fn a_changed_config_round_trips() {
    let config = Config { root: PathBuf::from("/srv/proxy"), bind: "::1".to_string(), port: 9000, poll_seconds: 600 };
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
        ("poll 30", "poll 4", "poll"),
        ("poll 30", "poll 100000", "poll"),
    ] {
        let error = Config::parse(&good.replace(from, to)).unwrap_err();
        assert_eq!(error.code, "config-bad", "{to}");
        assert!(error.message.contains(word), "{}", error.message);
    }
}

#[test]
fn an_unknown_line_or_a_missing_line_is_refused() {
    let good = Config::default().to_text();
    assert!(Config::parse(&format!("{good}tls yes\n")).is_err());
    assert!(Config::parse(&good.replace("poll 30\n", "")).is_err());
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
        assert!(error.message.contains(public) && error.message.contains("TLS front"), "{}", error.message);
        assert!(check_bind(public, true).is_ok(), "with HTTPS set up the address is the owner's choice");
    }
}

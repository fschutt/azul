use super::*;

#[test]
fn the_defaults_round_trip() {
    let config = Config::default();
    assert_eq!(Config::parse(&config.to_text()).unwrap(), config);
    assert_eq!(config.to_text(), "azproxy-config 1\nroot /var/lib/azproxy\nbind 0.0.0.0\nport 8080\npoll 30\n");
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
        ("bind 0.0.0.0", "bind example.org", "bind"),
        ("bind 0.0.0.0", "bind -oProxyCommand=x", "bind"),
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

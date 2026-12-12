use super::*;

#[test]
fn a_setting_is_set_inside_its_range_and_refused_outside_it() {
    let mut limits = Limits::default();
    limits.set("connections", "200").unwrap();
    limits.set("poll-seconds", "60").unwrap();
    limits.set("versions-kept", "5").unwrap();
    assert_eq!((limits.connections, limits.poll_seconds, limits.versions_kept), (200, 60, 5));
    for (name, value) in [("connections", "0"), ("connections", "5000"), ("poll-seconds", "4"), ("header-bytes", "10"), ("versions-kept", "101"), ("read-seconds", "x"), ("read-seconds", "-1")] {
        let error = limits.set(name, value).unwrap_err();
        assert_eq!(error.exit, 64, "{name}={value}");
        assert!(error.message.contains(name), "{}", error.message);
    }
}

#[test]
fn the_names_of_the_container_are_set_through_the_container() {
    let mut limits = Limits::default();
    limits.set("container-bytes", "1g").unwrap();
    limits.set("entries", "500").unwrap();
    assert_eq!(limits.sdt.container_bytes, 1 << 30);
    assert_eq!(limits.sdt.entries, 500);
    assert_eq!(limits.set("entries", "99999999999").unwrap_err().exit, 64);
    assert_eq!(limits.set("nonsense", "1").unwrap_err().exit, 64);
}

#[test]
fn limit_words_need_a_name_and_a_value() {
    let mut limits = Limits::default();
    limits.set_all(&["connections=10", "entries=7"]).unwrap();
    assert_eq!((limits.connections, limits.sdt.entries), (10, 7));
    assert_eq!(limits.set_all(&["connections"]).unwrap_err().exit, 64);
}

#[test]
fn the_help_text_names_every_setting_once_with_its_range() {
    let text = Limits::default().describe();
    for setting in &SETTINGS {
        assert_eq!(text.matches(setting.name).count(), 1, "{}", setting.name);
    }
    for name in ["container-bytes", "entries", "path-bytes", "entry-bytes", "manifest-bytes"] {
        assert!(text.contains(name), "{name}");
    }
    assert!(text.contains("8192") && text.contains("536870912"), "{text}");
}

#[test]
fn the_defaults_are_inside_their_ranges() {
    let limits = Limits::default();
    let now = [limits.header_bytes as u64, limits.connections as u64, limits.read_seconds, limits.write_seconds, limits.poll_seconds, limits.versions_kept as u64];
    for (setting, now) in SETTINGS.iter().zip(now) {
        assert!(now >= setting.least && now <= setting.most, "{}", setting.name);
    }
}

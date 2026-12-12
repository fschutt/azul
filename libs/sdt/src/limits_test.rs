use super::*;

#[test]
fn the_defaults_are_inside_the_hard_limits() {
    let now = Limits::default();
    let hard = Limits::hard();
    assert!(now.container_bytes <= hard.container_bytes);
    assert!(now.entries <= hard.entries);
    assert!(now.path_bytes <= hard.path_bytes);
    assert!(now.entry_bytes <= hard.entry_bytes);
    assert!(now.manifest_bytes <= hard.manifest_bytes);
}

#[test]
fn a_setting_raises_a_cap_with_a_suffix() {
    let mut limits = Limits::default();
    limits.set("container-bytes", "2g").unwrap();
    assert_eq!(limits.container_bytes, 2 * 1024 * MIB);
    limits.set("entries", "250000").unwrap();
    assert_eq!(limits.entries, 250_000);
    limits.set("entry-bytes", "64m").unwrap();
    assert_eq!(limits.entry_bytes, 64 * MIB);
}

#[test]
fn a_setting_over_the_hard_limit_is_refused_with_the_number() {
    let mut limits = Limits::default();
    let e = limits.set("entries", "2000000").unwrap_err();
    assert_eq!(e.code, "sdt-setting-hard");
    assert!(e.detail.contains("1048576"));
    assert_eq!(limits.entries, 100_000, "a refused setting changes nothing");
    assert_eq!(limits.set("path-bytes", "4096").unwrap_err().code, "sdt-setting-hard");
}

#[test]
fn an_unknown_name_and_a_bad_value_are_refused() {
    let mut limits = Limits::default();
    assert_eq!(limits.set("speed", "3").unwrap_err().code, "sdt-setting-unknown");
    assert_eq!(limits.set("entries", "many").unwrap_err().code, "sdt-setting-value");
    assert_eq!(limits.set("entries", "").unwrap_err().code, "sdt-setting-value");
    assert_eq!(limits.set("entries", "0").unwrap_err().code, "sdt-setting-hard");
    assert_eq!(limits.set("entries", "99999999999999999999").unwrap_err().code, "sdt-setting-value");
}

#[test]
fn the_help_lines_name_every_setting_once() {
    let text = Limits::default().describe();
    for setting in &SETTINGS {
        assert_eq!(text.matches(setting.name).count(), 1, "{}", setting.name);
    }
    assert!(text.contains("512") || text.contains("536870912"));
}

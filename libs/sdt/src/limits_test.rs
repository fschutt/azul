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
    assert!(now.unpacked_bytes <= hard.unpacked_bytes);
    assert!(now.ratio <= hard.ratio);
    assert!(now.meta_bytes <= hard.meta_bytes);
}

#[test]
fn the_caps_of_the_zip_form_have_their_numbers_and_their_settings() {
    let mut limits = Limits::default();
    assert_eq!((limits.unpacked_bytes, limits.ratio, limits.meta_bytes), (2 * 1024 * MIB, 100, 16 * 1024 * 1024));
    limits.set("unpacked-bytes", "4g").unwrap();
    limits.set("ratio", "400").unwrap();
    limits.set("meta-bytes", "32m").unwrap();
    assert_eq!((limits.unpacked_bytes, limits.ratio, limits.meta_bytes), (4 * 1024 * MIB, 400, 32 * 1024 * 1024));
    assert_eq!(limits.set("ratio", "10001").unwrap_err().code, "sdt-setting-hard");
    assert_eq!(limits.set("meta-bytes", "65m").unwrap_err().code, "sdt-setting-hard");
    assert_eq!(limits.set("unpacked-bytes", "2t").unwrap_err().code, "sdt-setting-value");
}

#[test]
fn the_manifest_of_the_old_container_is_no_setting() {
    let mut limits = Limits::default();
    let e = limits.set("manifest-bytes", "64k").unwrap_err();
    assert_eq!(e.code, "sdt-setting-unknown");
    assert!(e.detail.contains("meta-bytes"), "{e}");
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

#[test]
fn a_size_is_written_in_the_unit_a_person_reads() {
    assert_eq!(bytes_text(128 * MIB), "128 MiB");
    assert_eq!(bytes_text(2 * 1024 * MIB), "2 GiB");
    assert_eq!(bytes_text(MIB + MIB / 2), "1.5 MiB");
    assert_eq!(bytes_text(700), "700 bytes");
    assert_eq!(bytes_text(2048), "2 KiB");
}

#[test]
fn the_value_to_raise_a_cap_to_holds_the_need_and_stays_under_the_hard_limit() {
    let hard = Limits::hard();
    assert_eq!(raise_text(100_000, 100_001, hard.entries as u64, false).as_deref(), Some("150000"));
    assert_eq!(raise_text(128 * MIB, 128 * MIB + 1, hard.entry_bytes, true).as_deref(), Some("200m"));
    assert_eq!(raise_text(128 * MIB, 3 * 1024 * MIB, hard.entry_bytes, true).as_deref(), Some("3100m"));
    assert_eq!(raise_text(100, 340, hard.ratio, false).as_deref(), Some("340"));
    assert_eq!(raise_text(1_000_000, 5_000_000, hard.entries as u64, false).as_deref(), Some("1048576"));
    assert_eq!(raise_text(hard.entries as u64, 2_000_000, hard.entries as u64, false), None);
}

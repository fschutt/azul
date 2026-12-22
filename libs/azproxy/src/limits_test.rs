use super::*;

#[test]
fn a_setting_is_set_inside_its_range_and_refused_outside_it() {
    let mut limits = Limits::default();
    limits.set("connections", "200").unwrap();
    limits.set("poll-seconds", "60").unwrap();
    limits.set("versions-kept", "5").unwrap();
    assert_eq!((limits.connections, limits.poll_seconds, limits.versions_kept), (200, 60, 5));
    for (name, value) in [("connections", "0"), ("connections", "50001"), ("poll-seconds", "4"), ("header-bytes", "10"), ("versions-kept", "101"), ("read-seconds", "x"), ("read-seconds", "-1")] {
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
    for name in ["container-bytes", "entries", "path-bytes", "entry-bytes", "unpacked-bytes", "ratio", "meta-bytes"] {
        assert!(text.contains(name), "{name}");
    }
    assert!(text.contains("8192") && text.contains("536870912"), "{text}");
}

#[test]
fn the_defaults_are_inside_their_ranges() {
    let limits = Limits::default();
    let now = limits.values();
    assert_eq!(now.len(), SETTINGS.len(), "a setting has no value in this list");
    for (setting, now) in SETTINGS.iter().zip(now) {
        assert!(now >= setting.least && now <= setting.most, "{}", setting.name);
    }
}

#[test]
fn the_certificate_settings_are_set_and_checked() {
    let mut limits = Limits::default();
    limits.set_all(&["chain-bytes=2048", "chain-certs=3", "key-bytes=512", "renew-days=10"]).unwrap();
    assert_eq!((limits.chain_bytes, limits.chain_certs, limits.key_bytes, limits.renew_days), (2048, 3, 512, 10));
    for (name, value) in [("chain-bytes", "10"), ("chain-certs", "0"), ("chain-certs", "33"), ("key-bytes", "255"), ("renew-days", "91")] {
        assert_eq!(limits.set(name, value).unwrap_err().exit, 64, "{name}={value}");
    }
}

#[test]
fn the_polling_and_version_settings_are_set_and_checked() {
    let mut limits = Limits::default();
    assert_eq!((limits.poll_seconds, limits.backoff_seconds, limits.refuse_older), (60, 900, true));
    limits.set_all(&["poll-seconds=10", "backoff-seconds=120", "refuse-older=0"]).unwrap();
    assert_eq!((limits.poll_seconds, limits.backoff_seconds, limits.refuse_older), (10, 120, false));
    limits.set("refuse-older", "1").unwrap();
    assert!(limits.refuse_older);
    for (name, value) in [("backoff-seconds", "4"), ("backoff-seconds", "86401"), ("refuse-older", "2"), ("refuse-older", "yes")] {
        assert_eq!(limits.set(name, value).unwrap_err().exit, 64, "{name}={value}");
    }
}

#[test]
fn the_site_and_memory_settings_are_set_and_the_shares_never_pass_the_total() {
    let mut limits = Limits::default();
    assert_eq!((limits.sites, limits.memory_mb), (16, 2048));
    limits.set_all(&["sites=4", "memory-mb=64"]).unwrap();
    assert_eq!((limits.sites, limits.memory_mb, limits.site_memory_bytes()), (4, 64, 16 * 1024 * 1024));
    for (name, value) in [("sites", "0"), ("sites", "257"), ("memory-mb", "15"), ("memory-mb", "65537"), ("sites", "many")] {
        assert_eq!(limits.set(name, value).unwrap_err().exit, 64, "{name}={value}");
    }
    // The shares of every possible number of sites add up to at most the total.
    for sites in [1usize, 2, 3, 7, 16, 100, 256] {
        for memory_mb in [16u64, 17, 100, 256, 1000, 65_536] {
            let limits = Limits { sites, memory_mb, ..Limits::default() };
            assert!(limits.site_memory_bytes() * sites as u64 <= memory_mb * 1024 * 1024, "{sites} sites, {memory_mb} MiB");
        }
    }
}

#[test]
fn settings_that_leave_a_site_less_than_its_least_are_refused_with_both_names() {
    let mut limits = Limits::default();
    let error = limits.set_all(&["sites=256", "memory-mb=100"]).unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("sites=256") && error.message.contains("memory-mb=100") && error.message.contains("raise memory-mb"), "{}", error.message);
    limits.set_all(&["sites=256", "memory-mb=256"]).unwrap();
    assert_eq!(limits.site_memory_bytes(), MIN_SITE_MEMORY_BYTES);
}

#[test]
fn the_value_of_every_setting_and_cap_is_found_by_its_name_and_a_name_that_is_none_has_none() {
    let mut limits = Limits::default();
    for (setting, now) in SETTINGS.iter().zip(limits.values()) {
        assert_eq!(limits.value_of(setting.name), Some(now), "{}", setting.name);
    }
    limits.set_all(&["poll-seconds=30", "container-bytes=8m", "entries=77", "path-bytes=300", "entry-bytes=2k", "unpacked-bytes=4g", "ratio=200", "meta-bytes=64k", "refuse-older=0"]).unwrap();
    assert_eq!(
        ["poll-seconds", "container-bytes", "entries", "path-bytes", "entry-bytes", "unpacked-bytes", "ratio", "meta-bytes", "refuse-older"].map(|name| limits.value_of(name)),
        [Some(30), Some(8 * 1024 * 1024), Some(77), Some(300), Some(2048), Some(4 * 1024 * 1024 * 1024), Some(200), Some(64 * 1024), Some(0)]
    );
    assert_eq!(limits.value_of("manifest-bytes"), None, "the manifest of the old container is no setting of the zip form");
    assert_eq!(limits.value_of("nonsense"), None);
}

#[test]
fn the_cap_of_the_old_manifest_is_no_setting_any_more() {
    let mut limits = Limits::default();
    let error = limits.set("manifest-bytes", "64k").unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("--limit manifest-bytes=64k"), "{}", error.message);
}

#[test]
fn the_requests_for_one_address_are_set_inside_their_range() {
    let mut limits = Limits::default();
    assert!(limits.per_address_is_off());
    limits.set("per-address", "3").unwrap();
    assert!(!limits.per_address_is_off());
    assert_eq!((limits.per_address, limits.value_of("per-address")), (3, Some(3)));
    for value in ["0", "50001", "x"] {
        assert_eq!(limits.set("per-address", value).unwrap_err().exit, 64, "{value}");
    }
}

#[test]
fn a_version_keeps_bodies_ready_in_half_of_what_its_site_has_left_after_the_table() {
    let limits = Limits { sites: 2, memory_mb: 64, ..Limits::default() };
    let share = 32 * 1024 * 1024;
    assert_eq!(limits.site_memory_bytes(), share);
    assert_eq!(limits.pin_bytes(0), share / 2);
    assert_eq!(limits.pin_bytes(1024 * 1024), (share - 2 * 1024 * 1024) / 2);
    assert_eq!(limits.pin_bytes(share), 0, "a table as large as the share leaves no room for bodies");
    assert_eq!(limits.pin_bytes(u64::MAX), 0);
}

#[test]
fn a_link_on_a_private_network_is_followed_only_when_the_setting_says_so() {
    let mut limits = Limits::default();
    assert!(!limits.link_private);
    assert_eq!(limits.value_of("link-private"), Some(0));
    limits.set("link-private", "1").unwrap();
    assert!(limits.link_private);
    assert_eq!(limits.value_of("link-private"), Some(1));
    limits.set("link-private", "0").unwrap();
    assert!(!limits.link_private);
    for value in ["2", "yes", "-1", ""] {
        let error = limits.set("link-private", value).unwrap_err();
        assert_eq!(error.exit, 64, "{value:?}");
        assert!(error.message.contains("link-private"), "{}", error.message);
    }
}

#[test]
fn a_record_is_valid_for_thirty_days_unless_the_setting_says_otherwise() {
    let mut limits = Limits::default();
    assert_eq!(limits.record_days, 30);
    assert_eq!(limits.value_of("record-days"), Some(30));
    limits.set("record-days", "366").unwrap();
    assert_eq!(limits.record_days, 366);
    limits.set("record-days", "1").unwrap();
    assert_eq!(limits.record_days, 1);
    for value in ["0", "367", "30d", "-1", ""] {
        let error = limits.set("record-days", value).unwrap_err();
        assert_eq!(error.exit, 64, "{value:?}");
        assert!(error.message.contains("record-days"), "{}", error.message);
    }
    assert_eq!(limits.record_days, 1, "a refused value changes nothing");
}

#[test]
fn the_defaults_hold_ten_thousand_connections_and_set_no_cap_for_one_address() {
    let limits = Limits::default();
    assert_eq!((limits.connections, limits.requests, limits.per_address), (10_000, 1024, MOST_CONNECTIONS));
    assert!(limits.per_address_is_off(), "an office or a mobile carrier shares one address");
    let most_connections = SETTINGS.iter().find(|setting| setting.name == "connections").unwrap().most;
    let most_per_address = SETTINGS.iter().find(|setting| setting.name == "per-address").unwrap().most;
    assert_eq!(most_per_address, most_connections, "the default of per-address is its most, which no count of requests passes");
    assert!(limits.connections as u64 + FILE_HEADROOM <= UNIT_OPEN_FILES, "the unit lets the proxy open the files of the default");
    assert_eq!(limits.clone().cap_by_open_files(UNIT_OPEN_FILES), None, "the unit's limit does not lower the default");
    let mut capped = Limits::default();
    capped.set("per-address", "8").unwrap();
    assert!(!capped.per_address_is_off());
    let mut few = Limits::default();
    few.set("connections", "5").unwrap();
    assert!(few.per_address_is_off(), "the default of per-address is above any cap of all connections");
}

#[test]
fn a_503_names_the_setting_and_the_number_that_was_passed() {
    let mut limits = Limits::default();
    limits.set("connections", "300").unwrap();
    limits.set("per-address", "7").unwrap();
    let all = limits.connections_sentence();
    assert!(all.starts_with("too many connections") && all.contains("at most 300") && all.contains("setting connections"), "{all}");
    let one = limits.per_address_sentence();
    assert!(one.starts_with("too many connections from your address") && one.contains("at most 7") && one.contains("setting per-address"), "{one}");
}

#[test]
fn a_wait_is_spread_over_80_to_120_percent_and_is_never_less_than_a_second() {
    for seconds in [1u64, 5, 60, 900, 86_400] {
        let all: Vec<u64> = (0..500).map(|seed| spread(seconds, seed)).collect();
        let (low, high) = ((seconds * 80 / 100).max(1), seconds * 120 / 100);
        assert!(all.iter().all(|wait| (low..=high.max(1)).contains(wait)), "{seconds}: {:?}", (all.iter().min(), all.iter().max()));
        assert!(all.iter().all(|wait| *wait >= 1));
    }
    let sixty: std::collections::HashSet<u64> = (0..500).map(|seed| spread(60, seed)).collect();
    assert!(sixty.len() >= 20, "the 41 steps of a percent make about 25 different waits of 60 s: {}", sixty.len());
    assert_eq!(spread(60, 7), spread(60, 7), "one seed, one wait");
    assert_eq!(spread(0, 3), 1);
    let mean = (0..2000u64).map(|seed| spread(1000, seed)).sum::<u64>() / 2000;
    assert!((960..=1040).contains(&mean), "the spread does not move the middle: {mean}");
}

#[test]
fn the_seed_of_a_look_differs_by_folder_and_by_the_count_of_looks() {
    use std::path::Path;
    let (a, b) = (Path::new("/var/lib/azproxy"), Path::new("/var/lib/azproxy-two"));
    assert_ne!(seed_of(a, 0), seed_of(b, 0));
    assert_ne!(seed_of(a, 0), seed_of(a, 1));
    assert_eq!(seed_of(a, 5), seed_of(a, 5));
}

#[test]
fn the_open_file_limit_is_read_from_the_text_of_the_system() {
    let text = "Limit                     Soft Limit           Hard Limit           Units     \nMax cpu time              unlimited            unlimited            seconds   \nMax open files            4096                 524288               files     \nMax locked memory         8388608              8388608              bytes     \n";
    assert_eq!(open_files_in(text), Some(4096));
    assert_eq!(open_files_in("Max open files            unlimited            unlimited            files\n"), None);
    assert_eq!(open_files_in(""), None);
    assert_eq!(open_files_in("Max open files\n"), None);
}

#[test]
fn connections_are_lowered_to_what_the_open_files_carry_and_the_sentence_names_the_unit() {
    let mut limits = Limits::default();
    limits.set("connections", "4096").unwrap();
    let said = limits.cap_by_open_files(1024).unwrap();
    assert_eq!(limits.connections, 1024 - FILE_HEADROOM as usize);
    assert!(said.contains("connections=4096") && said.contains("1024") && said.contains("768") && said.contains("LimitNOFILE"), "{said}");
    assert_eq!(limits.cap_by_open_files(1024), None, "the cap is as low as the room allows");
    let mut roomy = Limits::default();
    roomy.set("connections", "4096").unwrap();
    assert_eq!(roomy.cap_by_open_files(UNIT_OPEN_FILES), None);
    assert_eq!(roomy.connections, 4096);
    let mut tiny = Limits::default();
    assert!(tiny.cap_by_open_files(10).is_some());
    assert_eq!(tiny.connections, 1, "at least one request is answered");
}

#[test]
fn surge_headroom_applies_by_default_from_512_mib_and_never_takes_all_memory() {
    let defaults = Limits::default();
    assert_eq!(defaults.surge_headroom_mb, DEFAULT_SURGE_HEADROOM_MB);
    assert_eq!(defaults.effective_headroom_bytes(), DEFAULT_SURGE_HEADROOM_MB * 1024 * 1024);
    assert_eq!(defaults.pin_budget_bytes(), (defaults.memory_mb - DEFAULT_SURGE_HEADROOM_MB) * 1024 * 1024);
    // Below 512 MiB, the default headroom yields 0 so small proxies remain valid.
    let mut small = Limits::default();
    small.set_all(&["memory-mb=64", "sites=4"]).unwrap();
    assert_eq!(small.effective_headroom_bytes(), 0);
    assert_eq!(small.pin_budget_bytes(), 64 * 1024 * 1024);
    // Explicit headroom must be strictly less than memory-mb.
    let mut bad = Limits::default();
    let error = bad.set_all(&["memory-mb=512", "surge-headroom-mb=512"]).unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("surge-headroom-mb") && error.message.contains("memory-mb"), "{}", error.message);
    let mut explicit_small = Limits::default();
    let error = explicit_small.set_all(&["memory-mb=64", "surge-headroom-mb=64"]).unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("surge-headroom-mb"), "{}", error.message);
    // Explicit smaller headroom works below 512 MiB.
    let mut ok_small = Limits::default();
    ok_small.set_all(&["memory-mb=64", "surge-headroom-mb=16"]).unwrap();
    assert_eq!(ok_small.effective_headroom_bytes(), 16 * 1024 * 1024);
    assert_eq!(ok_small.pin_budget_bytes(), 48 * 1024 * 1024);
}

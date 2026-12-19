use super::*;

#[test]
fn the_file_is_read_with_its_ranges() {
    let text = "[lan]\nx = 1\n[disk]\nmax_mb = 2048\n[mesh]\nrelay = \"https://relay.example\"\nrequest_minutes = 90\n";
    let settings = parse(text, "ci.toml");
    assert_eq!(settings.disk_max_mb, Some(2048));
    assert_eq!(settings.relay.as_deref(), Some("https://relay.example"));
    assert_eq!(settings.request_minutes, Some(90));
    assert_eq!(settings.request_minutes(), REQUEST_MAX_MINUTES, "a request does not stay open longer than the cap");
    assert_eq!(Settings::default().request_minutes(), REQUEST_MINUTES);
}

#[test]
fn values_out_of_range_are_ignored_not_fatal() {
    let settings = parse("[disk]\nmax_mb = -5\n[mesh]\nrelay = \"http://not-https\"\nrequest_minutes = 0\nport = 80\n", "ci.toml");
    assert_eq!(settings, Settings::default());
    assert_eq!(parse("[mesh]\nport = 70000\n", "ci.toml").port, None);
    assert_eq!(parse("[mesh]\nport = \"x\"\n", "ci.toml").port, None);
    assert_eq!(parse("this is [not toml", "ci.toml"), Settings::default());
    assert_eq!(parse("[mesh]\nrelay = \"\"\n", "ci.toml").relay, None, "an empty relay is how `set relay off` says no relay");
}

#[test]
fn sizes_are_whole_numbers_with_a_unit() {
    assert_eq!(parse_size_mb("20480").unwrap(), 20480);
    assert_eq!(parse_size_mb("512M").unwrap(), 512);
    assert_eq!(parse_size_mb("20G").unwrap(), 20 * 1024);
    assert_eq!(parse_size_mb(" 1T ").unwrap(), 1024 * 1024);
    assert_eq!(parse_size_mb("512MiB").unwrap(), 512);
    assert_eq!(parse_size_mb("2GiB").unwrap(), 2048);
    assert_eq!(parse_size_mb("1TiB").unwrap(), 1024 * 1024);
    assert_eq!(parse_size_mb("512MB").unwrap(), 512);
    for bad in ["", "abc", "1.5G", "20X", "-1", "99999999999999999999"] {
        assert!(parse_size_mb(bad).is_err(), "{bad:?}");
    }
    assert!(parse_size_mb(&format!("{}T", u64::MAX / 2)).is_err(), "overflow is an error");
}

#[test]
fn a_value_below_the_floor_or_over_the_disk_is_brought_in_and_said() {
    let (mb, note) = clamp_disk_mb(10, Path::new("."));
    assert_eq!(mb, MIN_DISK_MB);
    assert!(note.unwrap().contains("floor"));
    let (mb, note) = clamp_disk_mb(2048, Path::new("."));
    if disk_total_kb(Path::new(".")).is_some_and(|kb| kb / 1024 / 100 * MAX_DISK_PERCENT >= 2048) {
        assert_eq!((mb, note), (2048, None));
    }
    let (mb, note) = clamp_disk_mb(u64::MAX / 4, Path::new("."));
    if let Some(total) = disk_total_kb(Path::new(".")) {
        if total / 1024 / 100 * MAX_DISK_PERCENT >= MIN_DISK_MB {
            assert!(mb <= total / 1024, "never more than the disk");
            assert!(note.unwrap().contains("percent of this disk"));
        }
    }
}

#[test]
fn a_setting_is_written_into_its_table_and_nothing_else_changes() {
    let before = "# my file\n[lan]\nx = 1\n";
    let after = with_value(before, "disk", "max_mb", "2048");
    assert_eq!(after, "# my file\n[lan]\nx = 1\n\n[disk]\nmax_mb = 2048\n");
    let again = with_value(&after, "disk", "max_mb", "4096");
    assert_eq!(again, "# my file\n[lan]\nx = 1\n\n[disk]\nmax_mb = 4096\n");
    let inside = with_value("[disk]\nother = 1\n\n[lan]\nx = 1\n", "disk", "max_mb", "512");
    assert_eq!(inside, "[disk]\nother = 1\nmax_mb = 512\n\n[lan]\nx = 1\n");
    assert_eq!(parse(&inside, "t").disk_max_mb, Some(512));
    assert!(with_value("", "mesh", "relay", "\"\"").parse::<toml::Table>().is_ok());
}

#[test]
fn the_notification_is_on_unless_the_file_says_no() {
    assert!(Settings::default().notifications_on());
    assert!(parse("[mesh]\nnotify = true\n", "ci.toml").notifications_on());
    assert!(!parse("[mesh]\nnotify = false\n", "ci.toml").notifications_on());
    assert!(parse("[mesh]\nnotify = \"no\"\n", "ci.toml").notifications_on(), "a value that is no boolean is ignored");
}

#[test]
fn the_listener_port_is_the_setting_or_the_fixed_default() {
    assert_eq!(Settings::default().listener_port(), LISTENER_PORT);
    assert_eq!(parse("[mesh]\nport = 4000\n", "ci.toml").listener_port(), 4000);
    assert_eq!(parse("[mesh]\nport = 1024\n", "ci.toml").port, Some(LEAST_PORT));
    assert_eq!(parse("[mesh]\nport = 65535\n", "ci.toml").port, Some(65535));
    assert_eq!(parse("[mesh]\nport = 1023\n", "ci.toml").port, None, "a port of the system is not taken");
    let written = with_value("[mesh]\nrelay = \"\"\n", "mesh", "port", "4000");
    assert_eq!(parse(&written, "ci.toml").port, Some(4000));
}

#[test]
fn the_jobs_table_names_how_many_failed_jobs_keep_their_folder_and_the_size_of_all() {
    let settings = parse("[jobs]\nkeep_failed = 5\nmax_mb = 2048\n", "ci.toml");
    assert_eq!((settings.jobs_keep_failed, settings.jobs_max_mb), (Some(5), Some(2048)));
    let zero = parse("[jobs]\nkeep_failed = 0\n", "ci.toml");
    assert_eq!(zero.jobs_keep_failed, Some(0), "0 is a value: zero failed jobs keep a folder");
    let bad = parse("[jobs]\nkeep_failed = -1\nmax_mb = 0\n", "ci.toml");
    assert_eq!((bad.jobs_keep_failed, bad.jobs_max_mb), (None, None));
    assert_eq!(parse("[jobs]\nmax_mb = \"big\"\n", "ci.toml").jobs_max_mb, None);
}

#[test]
fn the_tools_table_names_where_the_modules_come_from_and_how_long_a_list_serves() {
    let settings = parse("[tools]\ncompiled_modules = \"local\"\nlist_days = 7\n", "ci.toml");
    assert_eq!((settings.tools_modules, settings.tools_list_days), (Some(ModuleSource::Local), Some(7)));
    assert_eq!(parse("[tools]\ncompiled_modules = \"signed\"\n", "ci.toml").tools_modules, Some(ModuleSource::Signed));
    let odd = parse("[tools]\ncompiled_modules = \"remote\"\nlist_days = 0\n", "ci.toml");
    assert_eq!((odd.tools_modules, odd.tools_list_days), (None, None));
    assert_eq!(parse("[tools]\nlist_days = 366\n", "ci.toml").tools_list_days, None);
    assert_eq!(parse("[tools]\nlist_days = 365\n", "ci.toml").tools_list_days, Some(365));
    assert_eq!(parse("[tools]\ncompiled_modules = 3\n", "ci.toml").tools_modules, None);
    assert_eq!(Settings::default().tools_modules, None);
}

#[test]
fn the_tools_table_can_require_a_list_and_name_the_days_of_its_tool_lines() {
    let settings = parse("[tools]\nrequire_list = true\ntool_days = 14\n", "ci.toml");
    assert_eq!((settings.tools_require_list, settings.tools_tool_days), (Some(true), Some(14)));
    assert_eq!(parse("[tools]\nrequire_list = false\n", "ci.toml").tools_require_list, Some(false));
    let odd = parse("[tools]\nrequire_list = \"yes\"\ntool_days = 0\n", "ci.toml");
    assert_eq!((odd.tools_require_list, odd.tools_tool_days), (None, None));
    assert_eq!(parse("[tools]\ntool_days = 366\n", "ci.toml").tools_tool_days, None);
    assert_eq!(parse("[tools]\ntool_days = 365\n", "ci.toml").tools_tool_days, Some(365));
    assert_eq!((Settings::default().tools_require_list, Settings::default().tools_tool_days), (None, None));
    // the rules of a node: the modules keep their 30 days, a list is optional by default
    assert_eq!(crate::tools_list::Rules::of(&Settings::default()), crate::tools_list::Rules::with_days(30));
    let rules = crate::tools_list::Rules::of(&settings);
    assert_eq!((rules.list_days, rules.tool_days, rules.require), (30, Some(14), true));
}

#[test]
fn a_node_takes_third_party_jobs_only_when_its_file_says_so() {
    assert_eq!(parse("", "ci.toml").jobs_third_party, None);
    assert_eq!(parse("[jobs]\nthird_party = true\n", "ci.toml").jobs_third_party, Some(true));
    assert_eq!(parse("[jobs]\nthird_party = false\n", "ci.toml").jobs_third_party, Some(false));
    assert_eq!(parse("[jobs]\nthird_party = \"yes\"\n", "ci.toml").jobs_third_party, None);
}

#[test]
fn the_lane_of_a_node_is_wasm_or_native_and_nothing_else() {
    assert_eq!(parse("[cache]\nlane = \"wasm\"\n", "ci.toml").cache_lane.as_deref(), Some("wasm"));
    assert_eq!(parse("[cache]\nlane = \"native\"\n", "ci.toml").cache_lane.as_deref(), Some("native"));
    assert_eq!(parse("[cache]\nlane = \"docker\"\n", "ci.toml").cache_lane, None);
    assert_eq!(parse("[cache]\nlane = \"pin\"\n", "ci.toml").cache_lane, None);
    assert_eq!(parse("", "ci.toml").cache_lane, None);
}

#[test]
fn a_node_believes_its_peers_as_they_are_only_when_its_file_says_owner() {
    assert_eq!(parse("", "ci.toml").cache_peer_trust, None);
    assert_eq!(parse("[cache]\npeer_trust = \"owner\"\n", "ci.toml").cache_peer_trust.as_deref(), Some("owner"));
    assert_eq!(parse("[cache]\npeer_trust = \"all\"\n", "ci.toml").cache_peer_trust, None);
}

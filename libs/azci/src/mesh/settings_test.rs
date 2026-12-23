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

/// A store of a test, with the bytes of its `ci.toml`.
fn store_with(name: &str, bytes: &[u8]) -> (crate::scratch::Scratch, Store) {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-settings-{name}-{}", std::process::id())));
    fs::create_dir_all(&*folder).unwrap();
    let store = Store { root: folder.to_path_buf() };
    fs::write(file(&store), bytes).unwrap();
    (folder, store)
}

#[test]
fn a_file_that_cannot_be_read_is_never_replaced_by_the_one_new_setting() {
    // an umlaut that an old editor saved in one byte; a file that is no TOML
    for (name, bytes) in [("latin", &b"# f\xfcr den Mac\n[disk]\nmax_mb = 2048\n"[..]), ("broken", &b"[disk\nmax_mb = 2048\n"[..])] {
        let (_held, store) = store_with(name, bytes);
        let why = set(&store, "mesh", "port", "4100").unwrap_err();
        assert!(why.contains("ci.toml") && why.contains("nothing was written"), "{why}");
        assert_eq!(fs::read(file(&store)).unwrap(), bytes);
    }
    let (_held, store) = store_with("good", b"[disk]\nmax_mb = 2048\n");
    set(&store, "mesh", "port", "4100").unwrap();
    assert_eq!((load(&store).disk_max_mb, load(&store).port), (Some(2048), Some(4100)));
    fs::remove_file(file(&store)).unwrap();
    set(&store, "mesh", "port", "4200").unwrap();
    assert_eq!(load(&store).port, Some(4200));
}

#[test]
fn settings_that_are_written_at_the_same_time_are_all_there_afterwards() {
    let (_held, store) = store_with("many", b"");
    std::thread::scope(|scope| {
        for at in 0..8 {
            let store = &store;
            scope.spawn(move || set(store, "test", &format!("key{at}"), "1").unwrap());
        }
    });
    let table: toml::Table = fs::read_to_string(file(&store)).unwrap().parse().unwrap();
    assert_eq!(table["test"].as_table().unwrap().len(), 8, "{table}");
}

#[test]
fn nothing_is_cleaned_up_while_the_file_of_the_settings_cannot_be_read() {
    let (_held, store) = store_with("closed", b"[storage]\nwhen_full = \"fail\" # \xfc\n");
    let settings = load(&store);
    assert_eq!((settings.storage_when_full, settings.storage_keep_days, settings.keys), (Some(WhenFull::Fail), None, Some(KeysIn::File)));
    assert_eq!((settings.jobs_runs_days, settings.logs_failed_days), (Some(3650), Some(crate::log_keep::MOST_FAILED_DAYS)));
    // no file at all: the defaults
    fs::remove_file(file(&store)).unwrap();
    assert_eq!(load(&store), Settings::default());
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
fn the_option_for_jobs_of_a_third_party_is_read_as_the_file_says_it() {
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

#[test]
fn the_tables_of_the_storage_and_of_the_logs_are_read() {
    let text = "[storage]\nlocation = \"drive:ci-logs\"\nwhen_full = \"fail\"\n[logs]\npassed_minutes = 30\nfailed_days = 14\nstream = \"failed\"\nstream_kinds = [\"runner\", \"publisher\"]\nimportant = [\"warning\", \"deprecated\"]\nshorten = 500\n";
    let settings = parse(text, "ci.toml");
    assert_eq!(settings.storage_location.as_deref(), Some("drive:ci-logs"));
    assert_eq!(settings.storage_when_full, Some(WhenFull::Fail));
    assert_eq!((settings.logs_passed_minutes, settings.logs_failed_days, settings.logs_shorten), (Some(30), Some(14), Some(500)));
    assert_eq!(settings.logs_stream, Some(Stream::Failed));
    assert_eq!(settings.logs_stream_kinds, Some(vec!["runner".to_string(), "publisher".to_string()]));
    assert_eq!(settings.logs_important, vec!["warning", "deprecated"]);
    // a file that names neither table keeps every default
    let plain = parse("[jobs]\nkeep_failed = 1\n", "ci.toml");
    assert_eq!((plain.storage_location, plain.storage_when_full, plain.logs_stream, plain.logs_stream_kinds), (None, None, None, None));
    assert!(plain.logs_important.is_empty());
    assert_eq!((WhenFull::default(), Stream::default()), (WhenFull::Evict, Stream::All));
    assert_eq!(parse("[logs]\nshorten = 0\n", "ci.toml").logs_shorten, Some(0), "0 keeps the whole log");
}

#[test]
fn values_of_the_storage_and_of_the_logs_out_of_range_are_ignored() {
    let text = "[storage]\nlocation = \"ci-logs\"\nwhen_full = \"drop\"\n[logs]\npassed_minutes = 0\nfailed_days = -1\nstream = \"some\"\nstream_kinds = [\"runner\", \"tester\"]\nimportant = [\"fine\", 3]\nshorten = -5\n";
    assert_eq!(parse(text, "ci.toml"), Settings::default());
    assert_eq!(parse("[logs]\nstream_kinds = []\n", "ci.toml").logs_stream_kinds, None, "a list of zero classes is ignored");
    assert_eq!(parse("[storage]\nlocation = \"\"\n", "ci.toml").storage_location, None, "an empty location is how `set storage-location off` says none");
    assert_eq!(parse("[storage]\nlocation = \"https://example.test/logs\"\n", "ci.toml").storage_location, None);
    // more words than the most: the first ones are used
    let many: Vec<String> = (0..MOST_IMPORTANT_WORDS + 5).map(|n| format!("\"word{n}\"")).collect();
    let settings = parse(&format!("[logs]\nimportant = [{}]\n", many.join(", ")), "ci.toml");
    assert_eq!(settings.logs_important.len(), MOST_IMPORTANT_WORDS);
    assert_eq!(settings.logs_important[0], "word0");
}

#[test]
fn a_location_is_a_folder_of_the_drive_or_a_whole_path() {
    assert!(is_location("drive:ci-logs") && is_location("drive:team/ci/logs"));
    #[cfg(unix)]
    assert!(is_location("/var/ci-logs"));
    for bad in ["", "ci-logs", "./ci-logs", "drive:", "drive:/", "https://example.test/x", "/var/ci\"logs", "/var/ci\\logs", "/var/ci\nlogs"] {
        assert!(!is_location(bad), "{bad:?}");
    }
    assert!(!is_location(&format!("/{}", "x".repeat(LONGEST_LOCATION))));
    assert!(is_important_word("warning") && is_important_word("two words") && is_important_word("E0308"));
    for bad in ["", "a\"b", "a\\b", "tab\there"] {
        assert!(!is_important_word(bad), "{bad:?}");
    }
    assert!(!is_important_word(&"x".repeat(LONGEST_IMPORTANT_WORD + 1)));
}

#[test]
fn the_place_of_the_keys_is_keyring_or_file() {
    assert_eq!(parse("[mesh]\nkeys = \"keyring\"\n", "ci.toml").keys, Some(KeysIn::Keyring));
    assert_eq!(parse("[mesh]\nkeys = \"file\"\n", "ci.toml").keys, Some(KeysIn::File));
    for bad in ["[mesh]\nkeys = \"cloud\"\n", "[mesh]\nkeys = 1\n", ""] {
        assert_eq!(parse(bad, "ci.toml").keys, None, "{bad:?}");
    }
}

/// A `ci.toml` that cannot be read may say that the keys stay in files: nothing moves then.
#[test]
fn a_file_of_settings_that_cannot_be_read_keeps_the_keys_in_files() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-keys-choice-{}", std::process::id())));
    fs::create_dir_all(&*folder).unwrap();
    let store = Store { root: folder.to_path_buf() };
    assert_eq!(keys_choice(&store), None, "no file, no word");
    fs::write(file(&store), "[mesh]\nport = 7480\n").unwrap();
    assert_eq!(keys_choice(&store), None);
    fs::write(file(&store), "[mesh]\nkeys = \"keyring\"\n").unwrap();
    assert_eq!(keys_choice(&store), Some(KeysIn::Keyring));
    for broken in ["[mesh\nkeys = \"keyring\"\n".as_bytes(), &[0xFF, 0xFE, 0x00]] {
        fs::write(file(&store), broken).unwrap();
        assert_eq!(keys_choice(&store), Some(KeysIn::File));
    }
}

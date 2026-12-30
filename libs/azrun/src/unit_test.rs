use super::*;

#[test]
fn the_default_names_are_the_plain_ones_and_an_instance_has_names_of_its_own() {
    let default = Names::new(None).unwrap();
    assert_eq!((default.service().as_str(), default.user().as_str(), default.home().as_str(), default.socket().as_str(), default.proxy_root().as_str()), ("azrun.service", "azrun", "/var/lib/azrun", "/run/azrun/azrun.sock", "/var/lib/azproxy"));
    let named = Names::new(Some("shop")).unwrap();
    assert_eq!((named.service().as_str(), named.user().as_str(), named.home().as_str(), named.socket().as_str(), named.proxy_root().as_str()), ("azrun-shop.service", "azrun-shop", "/var/lib/azrun-shop", "/run/azrun-shop/azrun.sock", "/var/lib/azproxy-shop"));
}

#[test]
fn a_name_that_could_change_a_path_is_refused_with_the_rule() {
    for bad in ["", "Shop", "a b", "../x", "a--b", "-a", "a-", "x/y", &"a".repeat(25)] {
        let error = Names::new(Some(bad)).unwrap_err();
        assert!(error.contains("an instance name is from 1 to 24"), "{bad}: {error}");
    }
}

#[test]
fn the_unit_gives_the_runner_the_loopback_network_the_jit_and_the_folders_it_needs() {
    let text = unit_text(&Names::new(None).unwrap(), Users::Each, BINARY_PATH, "/var/lib/azrun/engine/wasmer", 60, Some(16_000)).unwrap();
    for line in [
        "User=azrun",
        "ExecStart=!/usr/local/bin/azrun as-service azrun serve --home /var/lib/azrun --engine /var/lib/azrun/engine/wasmer --socket /run/azrun/azrun.sock",
        "RuntimeDirectory=azrun",
        "PrivateNetwork=yes",
        "CapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_SETPCAP CAP_SYS_ADMIN",
        "AmbientCapabilities=",
        "ProtectKernelTunables=yes",
        "ProtectKernelModules=yes",
        "ProtectKernelLogs=yes",
        "SystemCallErrorNumber=ENOSYS",
        "MemoryDenyWriteExecute=no",
        "NoNewPrivileges=yes",
        "ProtectSystem=strict",
        "ReadOnlyPaths=/var/lib/azproxy",
        "ReadWritePaths=/var/lib/azrun",
        "UMask=0027",
        "LimitNOFILE=65536",
        "LimitCORE=0",
        "KillMode=control-group",
        "OOMPolicy=continue",
        "OOMScoreAdjust=200",
        "MemoryHigh=54%",
        "MemoryMax=60%",
        "Delegate=memory pids",
        "DelegateSubgroup=runner",
        "Restart=on-failure",
        "RestartSec=1",
        "RestartMaxDelaySec=10",
        "StartLimitIntervalSec=0",
        "WatchdogSec=90",
        "NotifyAccess=main",
    ] {
        assert!(text.lines().any(|have| have == line), "{line}: {text}");
    }
    assert!(text.is_ascii() && !text.contains('\t'));
}

#[test]
fn the_unit_of_an_instance_has_its_own_user_runtime_folder_and_proxy_state() {
    let text = unit_text(&Names::new(Some("shop")).unwrap(), Users::Each, BINARY_PATH, "/var/lib/azrun-shop/engine/wasmer", 40, None).unwrap();
    for line in ["User=azrun-shop", "Group=azrun-shop", "RuntimeDirectory=azrun-shop", "ReadOnlyPaths=/var/lib/azproxy-shop", "ReadWritePaths=/var/lib/azrun-shop", "MemoryHigh=36%", "MemoryMax=40%"] {
        assert!(text.lines().any(|have| have == line), "{line}: {text}");
    }
    assert!(text.contains("(instance shop)"));
}

/// Where the system does not let the program make the range, nothing of it starts as root.
#[test]
fn a_server_without_a_range_gets_a_service_without_any_right_of_root() {
    let text = unit_text(&Names::new(None).unwrap(), Users::One, BINARY_PATH, "/e", 60, None).unwrap();
    for line in ["User=azrun", "ExecStart=/usr/local/bin/azrun serve --home /var/lib/azrun --engine /e --socket /run/azrun/azrun.sock", "CapabilityBoundingSet=", "AmbientCapabilities="] {
        assert_eq!(text.lines().filter(|have| *have == line).count(), 1, "{line}: {text}");
    }
    assert!(!text.contains("CAP_") && !text.contains("as-service"));
    let each = unit_text(&Names::new(None).unwrap(), Users::Each, BINARY_PATH, "/e", 60, None).unwrap();
    assert!(each.contains(&format!("=!{BINARY_PATH} as-service azrun serve ")));
    assert_eq!([&text, &each].map(|text| users_of(text)), [Users::One, Users::Each]);
}

#[test]
fn a_path_with_a_space_or_a_percent_is_refused_before_it_reaches_a_line_of_the_unit() {
    let names = Names::new(None).unwrap();
    for bad in ["relative/azrun", "/opt/my azrun", "/opt/%h/azrun", "/opt/../azrun", "/opt/a;b"] {
        assert!(unit_text(&names, Users::Each, bad, "/e", 60, None).unwrap_err().contains("must be an absolute path"), "{bad}");
        assert!(unit_text(&names, Users::Each, BINARY_PATH, bad, 60, None).unwrap_err().contains("must be an absolute path"), "{bad}");
    }
}

#[test]
fn the_apps_get_their_share_of_the_memory_and_never_less_than_one_app_needs() {
    assert_eq!(memory_lines(60, Some(16_000)), "MemoryHigh=54%\nMemoryMax=60%");
    assert_eq!(memory_lines(60, Some(1_700)), "MemoryHigh=921M\nMemoryMax=1024M", "60 percent would be under a gigabyte");
    assert_eq!(memory_lines(60, Some(1_707)), "MemoryHigh=54%\nMemoryMax=60%");
    assert_eq!((percent("40\n"), percent(" 90 ")), (Ok(40), Ok(90)));
    for bad in ["", "9", "91", "40%", "-1", "4e1", "40; rm"] {
        assert!(percent(bad).unwrap_err().contains("from 10 to 90"), "{bad}");
    }
    assert_eq!((Names::default().share_file().as_str(), Names::new(Some("shop")).unwrap().share_file().as_str()), ("/usr/local/lib/azrun/memory-percent", "/usr/local/lib/azrun/memory-percent-shop"));
}

use super::*;

#[test]
fn the_unit_runs_the_program_as_its_own_user_with_the_least_power() {
    let text = unit_text("/var/lib/azproxy", &Instance::default()).unwrap();
    for line in ["User=azproxy", "Group=azproxy", "ExecStart=/usr/local/bin/azproxy serve --config /etc/azproxy/azproxy.conf --root /var/lib/azproxy", "NoNewPrivileges=true", "ProtectSystem=strict", "ReadWritePaths=/var/lib/azproxy", "CapabilityBoundingSet=CAP_NET_BIND_SERVICE", "AmbientCapabilities=CAP_NET_BIND_SERVICE", "WantedBy=multi-user.target"] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    assert!(text.starts_with("[Unit]\n") && text.ends_with("\n"));
}

#[test]
fn the_unit_limits_the_system_calls_and_hides_what_the_program_has_no_use_for() {
    let text = unit_text("/var/lib/azproxy", &Instance::default()).unwrap();
    for line in [
        "SystemCallFilter=@system-service",
        "ProtectKernelLogs=true",
        "ProtectClock=true",
        "ProtectHostname=true",
        "ProtectProc=invisible",
        "ProcSubset=pid",
        "RestrictSUIDSGID=true",
        "MemoryDenyWriteExecute=true",
        "RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX",
    ] {
        assert_eq!(text.lines().filter(|l| *l == line).count(), 1, "{line}\n{text}");
    }
}

#[test]
fn a_root_that_could_change_a_line_of_the_unit_is_refused() {
    for bad in ["", "var/lib/azproxy", "/var/lib/my proxy", "/var/../etc", "/var/lib/%h", "/a\nExecStart=/bin/sh", "/x;y"] {
        assert_eq!(unit_text(bad, &Instance::default()).unwrap_err().exit, 64, "{bad:?}");
    }
    assert!(unit_text("/srv/pages_1.x-y", &Instance::default()).is_ok());
}

#[test]
fn the_default_instance_has_the_names_azproxy_always_had_and_the_unit_text_is_the_old_one() {
    let default = Instance::default();
    assert_eq!((default.service().as_str(), default.user().as_str(), default.root().as_str(), default.config_path().as_str()), ("azproxy.service", "azproxy", "/var/lib/azproxy", "/etc/azproxy/azproxy.conf"));
    assert_eq!((default.config_flag().as_str(), default.instance_flag().as_str()), ("", ""));
    assert_eq!(Instance::new(None).unwrap(), default);
    let text = unit_text("/var/lib/azproxy", &default).unwrap();
    assert!(text.contains("Description=azproxy: serves the newest verified .sdt file of a drive as static pages\nDocumentation="), "{text}");
    assert!(!text.contains("instance"), "{text}");
}

#[test]
fn an_instance_has_names_of_its_own_made_from_its_name() {
    let two = Instance::new(Some("two")).unwrap();
    assert_eq!(two.name(), Some("two"));
    assert_eq!((two.service().as_str(), two.user().as_str(), two.root().as_str(), two.config_path().as_str()), ("azproxy-two.service", "azproxy-two", "/var/lib/azproxy-two", "/etc/azproxy/azproxy-two.conf"));
    assert_eq!(two.config_flag(), " --config /etc/azproxy/azproxy-two.conf");
    assert_eq!(two.instance_flag(), " --instance two");
    let text = unit_text("/var/lib/azproxy-two", &two).unwrap();
    for line in ["Description=azproxy: serves the newest verified .sdt file of a drive as static pages (instance two)", "User=azproxy-two", "Group=azproxy-two", "ExecStart=/usr/local/bin/azproxy serve --config /etc/azproxy/azproxy-two.conf --root /var/lib/azproxy-two", "ReadWritePaths=/var/lib/azproxy-two"] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    // The longest name still makes a user that useradd takes (32 characters).
    let longest = Instance::new(Some("abcdefghijklmnopqrstuvwx")).unwrap();
    assert_eq!(longest.user().len(), "azproxy-".len() + 24);
    assert!(longest.user().len() <= 32);
}

#[test]
fn a_name_that_is_no_instance_is_refused_before_any_name_is_made_from_it() {
    for bad in ["", "Two", "2nd", "-a", "a-", "a--b", "a b", "a/b", "a_b", "a.b", "../etc", "a;b", "a\nb", "abcdefghijklmnopqrstuvwxy", "ä", "a$(id)", "a`id`", "default "] {
        let error = Instance::new(Some(bad)).unwrap_err();
        assert_eq!(error.exit, 64, "{bad:?}");
        assert!(error.message.contains("lower case letters, digits and dashes"), "{bad:?}: {}", error.message);
    }
    for good in ["a", "two", "site-b", "a1", "abcdefghijklmnopqrstuvwx", "x-1-y"] {
        assert!(Instance::new(Some(good)).is_ok(), "{good:?}");
    }
}

#[test]
fn the_unit_lets_the_service_open_enough_files_for_the_connections_the_settings_allow() {
    let text = unit_text("/var/lib/azproxy", &Instance::default()).unwrap();
    assert_eq!(text.lines().filter(|line| *line == "LimitNOFILE=65536").count(), 1, "{text}");
    let most = crate::limits::SETTINGS.iter().find(|setting| setting.name == "connections").unwrap().most;
    assert!(most + crate::limits::FILE_HEADROOM <= crate::limits::UNIT_OPEN_FILES, "the most that connections can be fits the files of the unit");
    let service = text.find("[Service]").unwrap();
    assert!(text.find("LimitNOFILE").unwrap() > service, "the line is in the section of the service");
}

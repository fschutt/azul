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
fn both_units_take_out_the_calls_where_the_holes_were_and_have_limits() {
    for mode in [Mode::System, Mode::User] {
        let text = unit_text("/var/lib/azproxy", &Instance::default().in_mode(mode)).unwrap();
        for line in ["SystemCallArchitectures=native", "SystemCallErrorNumber=ENOSYS", "RestrictNamespaces=true", "RestrictRealtime=true", "TasksMax=8192", "MemoryMax=80%"] {
            assert_eq!(text.lines().filter(|l| *l == line).count(), 1, "{line}\n{text}");
        }
        // The list that is open comes first: systemd takes the kind of the first line for the whole.
        let (open, taken) = (text.find("SystemCallFilter=@system-service").unwrap(), text.find("SystemCallFilter=~").unwrap());
        assert!(open < taken, "{text}");
        let taken = text[taken..].lines().next().unwrap();
        for call in ["@aio", "@keyring", " splice", " vmsplice", " userfaultfd", " process_vm_readv"] {
            assert!(taken.contains(call), "{call}: {taken}");
        }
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
fn an_instance_is_known_by_its_state_folder() {
    let home = Path::new("/home/ada");
    for name in [None, Some("shop"), Some("a-b")] {
        for mode in [Mode::System, Mode::User] {
            let instance = Instance::new(name).unwrap().in_mode(mode);
            let root = in_home(&instance.root(), Some(home)).unwrap();
            assert_eq!(Instance::of_root(&root, Some(home)), Some(instance), "{}", root.display());
        }
    }
    for other in ["/", "/srv/azproxy", "/var/lib/azproxy-", "/var/lib/azproxy-Shop", "/var/lib/azrun", "/home/eve/.local/share/azproxy"] {
        assert_eq!(Instance::of_root(Path::new(other), Some(home)), None, "{other}");
    }
    assert_eq!(Instance::of_root(Path::new("/home/ada/.local/share/azproxy"), None), None);
}

/// The proxies of a server are found by the names of their services, so the watch of one is never taken for another proxy.
#[test]
fn no_proxy_has_the_service_name_of_a_watch() {
    let all: Vec<Instance> = [None, Some("shop"), Some("alert"), Some("alert-shop")].into_iter().map(|name| Instance::new(name).unwrap()).collect();
    let watches: Vec<String> = all.iter().map(Instance::watch_service).collect();
    assert_eq!(watches, ["alert-azproxy.service", "alert-azproxy-shop.service", "alert-azproxy-alert.service", "alert-azproxy-alert-shop.service"]);
    assert!(all.iter().all(|proxy| !watches.contains(&proxy.service())), "{watches:?}");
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
    assert_eq!(text.lines().filter(|line| ["WatchdogSec=90", "NotifyAccess=main"].contains(line)).count(), 2, "{text}");
    let most = crate::limits::SETTINGS.iter().find(|setting| setting.name == "connections").unwrap().most;
    assert!(most + crate::limits::FILE_HEADROOM <= crate::limits::UNIT_OPEN_FILES, "the most that connections can be fits the files of the unit");
    let service = text.find("[Service]").unwrap();
    assert!(text.find("LimitNOFILE").unwrap() > service, "the line is in the section of the service");
    for mode in [Mode::System, Mode::User] {
        let text = unit_text("/var/lib/azproxy", &Instance::default().in_mode(mode)).unwrap();
        // systemd reads the limit in the first section only, and without it a proxy that ends five times in ten seconds stays down.
        let limit = text.find("\nStartLimitIntervalSec=0\n").unwrap();
        assert!(limit < text.find("[Service]").unwrap(), "{text}");
        assert!(text.contains(&format!("\nRestart=on-failure\n{}", azrun::unit::RESTART_LINES)), "{text}");
    }
}

#[test]
fn a_service_of_the_user_has_every_path_in_the_home_and_a_unit_of_the_user() {
    let user = Instance::default().in_mode(Mode::User);
    assert_eq!(
        (user.binary().as_str(), user.root().as_str(), user.config_path().as_str(), user.unit_path().as_str()),
        ("$HOME/.local/bin/azproxy", "$HOME/.local/share/azproxy", "$HOME/.config/azproxy/azproxy.conf", "$HOME/.config/systemd/user/azproxy.service")
    );
    assert_eq!((user.config_flag().as_str(), user.instance_flag().as_str()), (" --config $HOME/.config/azproxy/azproxy.conf", " --mode user"));
    assert_eq!((user.systemctl(), user.root_word().as_str(), user.as_line().as_str()), ("systemctl --user", "\"$HOME/.local/share/azproxy\"", "AS=''\n"));
    assert!(user.privilege().starts_with("SUDO=''; AS=''\n") && user.privilege().contains("XDG_RUNTIME_DIR"));
    let two = Instance::new(Some("two")).unwrap().in_mode(Mode::User);
    assert_eq!((two.root().as_str(), two.config_path().as_str(), two.instance_flag().as_str()), ("$HOME/.local/share/azproxy-two", "$HOME/.config/azproxy/azproxy-two.conf", " --instance two --mode user"));
    let text = unit_text("/home/me/.local/share/azproxy-two", &two).unwrap();
    for line in ["ExecStart=%h/.local/bin/azproxy serve --config %h/.config/azproxy/azproxy-two.conf --root /home/me/.local/share/azproxy-two", "NoNewPrivileges=true", "SystemCallFilter=@system-service", "WantedBy=default.target"] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    for absent in ["User=", "CAP_NET_BIND_SERVICE", "ProtectSystem", "multi-user.target"] {
        assert!(!text.contains(absent), "{absent}\n{text}");
    }
}

#[test]
fn the_paths_of_a_service_of_the_system_are_the_ones_azproxy_always_had() {
    let system = Instance::default();
    assert_eq!(system.mode(), Mode::System);
    assert_eq!((system.binary().as_str(), system.unit_path().as_str(), system.config_dir().as_str(), system.systemctl()), (BINARY_PATH, "/etc/systemd/system/azproxy.service", "/etc/azproxy", "$SUDO systemctl"));
    assert_eq!(system.privilege(), system_privilege("azproxy"));
    assert_eq!(system.root_word(), "'/var/lib/azproxy'");
    assert_eq!(system.as_line(), "if [ \"$(id -u)\" = 0 ]; then AS='runuser -u azproxy --'; else AS='sudo -n -u azproxy'; fi\n");
    assert_eq!(system.journal(), "$SUDO journalctl -u azproxy.service");
    for word in ["system", "user"] {
        assert_eq!(Mode::parse(word).unwrap().word(), word);
    }
    assert_eq!(Mode::parse("root"), None);
}

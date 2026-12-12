use super::*;

#[test]
fn the_unit_runs_the_program_as_its_own_user_with_the_least_power() {
    let text = unit_text("/var/lib/azproxy").unwrap();
    for line in ["User=azproxy", "Group=azproxy", "ExecStart=/usr/local/bin/azproxy serve --config /etc/azproxy/azproxy.conf --root /var/lib/azproxy", "NoNewPrivileges=true", "ProtectSystem=strict", "ReadWritePaths=/var/lib/azproxy", "CapabilityBoundingSet=CAP_NET_BIND_SERVICE", "AmbientCapabilities=CAP_NET_BIND_SERVICE", "WantedBy=multi-user.target"] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    assert!(text.starts_with("[Unit]\n") && text.ends_with("\n"));
}

#[test]
fn a_root_that_could_change_a_line_of_the_unit_is_refused() {
    for bad in ["", "var/lib/azproxy", "/var/lib/my proxy", "/var/../etc", "/var/lib/%h", "/a\nExecStart=/bin/sh", "/x;y"] {
        assert_eq!(unit_text(bad).unwrap_err().exit, 64, "{bad:?}");
    }
    assert!(unit_text("/srv/pages_1.x-y").is_ok());
}

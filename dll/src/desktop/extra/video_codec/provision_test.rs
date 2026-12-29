use super::*;

#[test]
fn a_program_is_found_in_a_directory_of_path_and_nowhere_else() {
    let tag = std::process::id();
    let dir = std::env::temp_dir().join(format!("azul-which-{tag}"));
    let other = std::env::temp_dir().join(format!("azul-which-other-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("azul-tool"), b"").unwrap();

    let path = std::env::join_paths([other.as_path(), dir.as_path()]).unwrap();
    assert!(which_in(Some(&path), "azul-tool"), "the second directory has it");
    assert!(!which_in(Some(&path), "azul-missing"));
    assert!(!which_in(None, "azul-tool"), "no PATH at all");
    assert!(
        !which_in(Some(std::ffi::OsStr::new("")), "azul-tool"),
        "an empty PATH holds nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[cfg(target_os = "linux")]
#[test]
fn the_session_of_the_current_desktop_wins() {
    let sessions = names(&["xfce", "plasmax11", "gnome-xorg"]);
    assert_eq!(
        pick_x11_session(sessions.clone(), Some("XFCE")),
        Some("xfce".to_string())
    );
    assert_eq!(
        pick_x11_session(sessions, Some("gnome-xorg:GNOME")),
        Some("gnome-xorg".to_string()),
        "the session name inside the desktop list"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn without_a_match_the_known_desktops_come_first_then_the_alphabet() {
    let sessions = names(&["xfce", "plasmax11", "gnome-xorg"]);
    assert_eq!(
        pick_x11_session(sessions.clone(), Some("KDE")),
        Some("plasmax11".to_string()),
        "no session is named like the desktop: the preferred list decides"
    );
    assert_eq!(
        pick_x11_session(sessions, None),
        Some("plasmax11".to_string())
    );
    assert_eq!(
        pick_x11_session(names(&["zeta", "alpha"]), None),
        Some("alpha".to_string()),
        "unknown sessions only: the first by name"
    );
    assert_eq!(pick_x11_session(Vec::new(), Some("KDE")), None);
}

/// Verifies that a codec the OS provides but the build cannot open is reported unavailable.
#[test]
fn a_codec_the_build_cannot_create_is_not_available_whatever_the_os_ships() {
    let none = probe_of_engine(
        "MediaCodec",
        Err(String::from("the MediaCodec backend is not implemented yet")),
    );
    assert!(!none.available);
    assert_eq!(none.backend, "MediaCodec");
    assert!(none.detail.contains("not implemented"), "{}", none.detail);
    assert!(!none.can_remediate, "no driver install adds a system codec");

    let some = probe_of_engine(
        "MediaCodec",
        Ok(String::from("MediaCodec (c2.android.avc.decoder, software)")),
    );
    assert!(some.available);
    assert!(some.detail.contains("c2.android.avc.decoder"), "{}", some.detail);
}

/// Verifies at the source level that Android hardware probes delegate to `decode_engine_proven()`
/// and `encode_engine_proven()` rather than hardcoding `available: true`.
#[test]
fn the_android_arms_of_the_hardware_probes_ask_the_build_s_engine() {
    let source = include_str!("provision.rs");
    for (probe, engine) in [
        ("pub fn probe_hw_decode()", "super::decode_engine_proven()"),
        ("fn probe_hw_encode()", "super::encode_engine_proven()"),
    ] {
        let from = source.find(probe).unwrap_or_else(|| panic!("{probe} moved"));
        let body = &source[from..];
        let arm_start = body
            .find("#[cfg(target_os = \"android\")]")
            .unwrap_or_else(|| panic!("{probe} has no android arm"));
        let arm = &body[arm_start..];
        let arm_end = arm
            .find("#[cfg(any(target_os = \"linux\"")
            .unwrap_or_else(|| panic!("{probe}: the arm after android moved"));
        let arm = &arm[..arm_end];
        assert!(
            arm.contains(engine) && arm.contains("probe_of_engine"),
            "the android arm of {probe} must answer from {engine}:\n{arm}"
        );
        assert!(
            !arm.contains("available: true") && !arm.contains("            true,"),
            "the android arm of {probe} says yes without asking the engine:\n{arm}"
        );
    }
}

/// The names of the files in /usr/share/xsessions went into the text of a shell that root ran, between single quotes.
#[test]
fn the_name_of_a_session_file_is_only_a_name() {
    for hostile in ["x'; echo HOSTILE; '", "x$(echo HOSTILE)", "x\n[Seat:*]\ngreeter-setup-script=/tmp/x", "", "-x", ".x", "a/b", "a b"] {
        assert!(!is_a_session_name(hostile), "{hostile:?}");
        for dm in ["lightdm", "sddm"] {
            assert_eq!(x11_fallback_file(dm, Some(hostile), ""), None, "{dm} {hostile:?}");
        }
    }
    for name in ["plasmax11", "gnome-xorg", "ubuntu-xorg", "i3", "LXQt"] {
        assert!(is_a_session_name(name), "{name}");
    }
}

#[test]
fn root_writes_the_file_of_the_display_manager_without_a_shell() {
    let (path, text) = x11_fallback_file("lightdm", Some("xfce"), "").unwrap();
    assert!(text.ends_with("\n[Seat:*]\nuser-session=xfce\nautologin-session=xfce\n"), "{text}");
    let write = ProvisionCommand::writes(path, text.clone());
    assert_eq!((write.program.as_str(), write.elevated, write.input), ("install", true, text));
    assert_eq!(write.args, ["-D", "-m", "0644", "/dev/stdin", "/etc/lightdm/lightdm.conf.d/99-azul-x11-fallback.conf"]);
    let (path, text) = x11_fallback_file("sddm", Some("plasmax11"), "").unwrap();
    assert_eq!(path, "/etc/sddm.conf.d/99-azul-x11-fallback.conf");
    assert!(text.ends_with("\n[Autologin]\nSession=plasmax11.desktop\n"), "{text}");
    assert_eq!(x11_fallback_file("lightdm", None, ""), None, "no X11 session is installed");
}

#[test]
fn what_stands_in_the_settings_of_gdm_stays() {
    let switch = "[daemon]\nWaylandEnable=false\n";
    let text = |settings: &str| x11_fallback_file("gdm", None, settings).map(|(_, text)| text);
    assert_eq!(text(""), Some(switch.to_string()));
    assert_eq!(text("[security]\nDisallowTCP=true"), Some(format!("[security]\nDisallowTCP=true\n{switch}")));
    assert_eq!(text("[daemon]\n#WaylandEnable=false\n"), Some(format!("[daemon]\n#WaylandEnable=false\n{switch}")));
    assert_eq!(text(switch), None, "the switch is there already");
}

#[test]
fn the_newest_kernel_is_the_one_with_the_highest_numbers() {
    let mut kernels = ["6.8.0-9-generic", "6.10.2-1-generic", "6.8.0-45-generic", "5.15.0-130-generic", "6.8.0-45"];
    kernels.sort_by_key(|name| version_order(name));
    assert_eq!(kernels, ["5.15.0-130-generic", "6.8.0-9-generic", "6.8.0-45", "6.8.0-45-generic", "6.10.2-1-generic"]);
}

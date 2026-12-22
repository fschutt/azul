use super::*;

#[test]
fn a_label_of_github_names_the_release() {
    assert_eq!(release_of("ubuntu-22.04").codename, "jammy");
    for label in ["ubuntu-24.04", "ubuntu-latest", "self-hosted"] {
        assert_eq!(release_of(label).codename, "noble", "{label}");
    }
    assert!(RELEASES.iter().all(|release| release.sha256.len() == 64 && release.file.contains(release.folder)));
}

#[test]
fn the_packages_of_the_steps_are_read_with_and_without_sudo() {
    let scripts = ["sudo apt-get update -qq || true && sudo apt-get install -y libv4l-dev fonts-dejavu-core", "command -v x || { apt-get install -y -q \"libxml2-utils\" $MORE; }", "echo apt-get install nothing", "cargo test"];
    assert_eq!(packages_in(scripts.into_iter()), ["fonts-dejavu-core", "libv4l-dev", "libxml2-utils"]);
}

#[test]
fn a_step_gets_the_names_of_the_box_and_nothing_of_the_machine() {
    let names = [("/home/me/places/build".to_string(), "/home/runner/work/shop/shop".to_string()), ("/home/me/jobs/x/seen".to_string(), SEEN.to_string())];
    let given = [
        ("GITHUB_WORKSPACE", "/home/me/places/build"),
        ("HOME", "/home/me"),
        ("PATH", "/home/me/bin:/usr/bin"),
        ("XDG_RUNTIME_DIR", "/run/user/1"),
        ("SSL_CERT_FILE", "/home/me/jobs/x/seen/trusted.pem"),
        ("SSL_CERT_DIR", "/etc/ssl/certs"),
        ("RUSTC_WRAPPER", "/home/me/bin/azci"),
        ("AZCI_CACHE_LOG", "/home/me/jobs/x/seen/rustc-cache.log"),
        ("AZCI_RUSTC_THROUGH", "/home/me/bin/gate"),
        ("CARGO_BUILD_JOBS", "4"),
    ];
    let given: Vec<(String, String)> = given.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect();
    let out = translated(&given, &names, true);
    let value = |name: &str| out.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str());
    assert_eq!(value("GITHUB_WORKSPACE"), Some("/home/runner/work/shop/shop"));
    assert_eq!((value("HOME"), value("CARGO_BUILD_JOBS")), (Some("/root"), Some("4")));
    assert_eq!((value("SSL_CERT_FILE"), value("AZCI_CACHE_LOG")), (Some("/var/lib/azci/trusted.pem"), Some("/var/lib/azci/rustc-cache.log")));
    assert_eq!(value("RUSTC_WRAPPER"), Some("/usr/local/lib/azci/rustc"));
    assert_eq!((value("XDG_RUNTIME_DIR"), value("SSL_CERT_DIR"), value("AZCI_RUSTC_THROUGH")), (None, None, None));
    assert!(value("PATH").unwrap().starts_with("/opt/azci-node/bin:/usr/local/lib/azci/rust:/root/.local/bin:/root/.cargo/bin:/usr/local/sbin"));
    assert!(out.iter().all(|(_, value)| !value.contains("/home/me")), "{out:?}");
}

#[test]
fn the_checkout_has_one_path_for_every_job_of_a_repository() {
    assert_eq!(checkout_of("alice/shop"), "/home/runner/work/shop/shop");
}

#[test]
fn the_libraries_of_this_program_go_with_it() {
    let maps = "7f0 r-xp 0 08:01 1 /usr/lib/x86_64-linux-gnu/libc.so.6\n7f1 r--p 0 08:01 1 /usr/lib/x86_64-linux-gnu/libc.so.6\n7f2 r-xp 0 08:01 2 /usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2\n55 r-xp 0 08:01 3 /home/me/azci\n7ff rw-p 0 00:00 0 [stack]\n";
    let found: Vec<String> = libraries_in(maps).iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(found, ["ld-linux-x86-64.so.2", "libc.so.6"]);
}

#[test]
fn an_error_says_its_last_lines() {
    assert_eq!(last_lines("a\nb\n\nc\nd\n"), "b / c / d");
    assert_eq!(last_lines("\n"), "it ended without a word");
}

#[test]
fn the_filter_closes_what_docker_closes() {
    let text = r#"{"defaultAction": "SCMP_ACT_ERRNO", "archMap": [{"architecture": "SCMP_ARCH_X86_64", "subArchitectures": ["SCMP_ARCH_X86", "SCMP_ARCH_X32"]}], "syscalls": [
        {"names": ["read", "unshare", "clone", "clone3", "mount", "keyctl", "io_uring_setup", "syslog"], "action": "SCMP_ACT_ALLOW", "includes": {}, "excludes": {}},
        {"names": ["setns"], "action": "SCMP_ACT_ALLOW", "includes": {}},
        {"names": ["socket"], "action": "SCMP_ACT_ALLOW", "args": [{"index": 0, "value": 38, "op": "SCMP_CMP_NE"}]},
        {"names": ["bpf", "setns"], "action": "SCMP_ACT_ALLOW", "includes": {"caps": ["CAP_SYS_ADMIN"]}}]}"#;
    let filter: serde_json::Value = serde_json::from_str(&filter_of(text).unwrap()).unwrap();
    let rules = filter["syscalls"].as_array().unwrap();
    assert_eq!(rules.len(), 7, "{filter}");
    assert_eq!(filter["archMap"][0]["subArchitectures"], serde_json::json!([]));
    let sockets: Vec<Vec<u64>> = rules[3..].iter().map(|rule| rule["args"].as_array().unwrap().iter().map(|one| one["value"].as_u64().unwrap()).collect()).collect();
    assert_eq!((sockets, rules[6]["args"][1]["index"].as_u64()), (vec![vec![1], vec![2], vec![10], vec![16, 0]], Some(2)));
    assert!(rules[3..].iter().all(|rule| rule["names"] == serde_json::json!(["socket"]) && rule["args"].as_array().unwrap().iter().all(|one| one["op"] == "SCMP_CMP_EQ")));
    assert_eq!(rules[0]["names"], serde_json::json!(["read"]));
    assert_eq!(rules[1]["includes"]["caps"][0], "CAP_SYS_ADMIN");
    assert_eq!((&rules[2]["names"][0], &rules[2]["args"][0]["value"]), (&serde_json::json!("clone"), &serde_json::json!(2_114_060_288u64)));
    assert!(filter_of(r#"{"defaultAction": "SCMP_ACT_ALLOW", "syscalls": [{}]}"#).is_err() && filter_of("{}").is_err() && filter_of("x").is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn sudo_of_a_box_runs_what_it_is_asked_and_never_nothing() {
    let base = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-box-sudo-{}", std::process::id())));
    fs::create_dir_all(&*base).unwrap();
    let file = base.join("sudo.sh");
    fs::write(&file, SUDO).unwrap();
    let run = |words: &[&str], input: &str| {
        let mut child = Command::new("bash").arg(&file).args(words).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap(), String::from_utf8(out.stdout).unwrap())
    };
    assert_eq!(run(&["-E", "A=5", "bash", "-c", "echo $A; exit 3"], ""), (3, "5\n".to_string()));
    assert_eq!(run(&["-n", "-u", "root", "--", "echo", "x"], ""), (0, "x\n".to_string()));
    for shell in ["-s", "-i", "--shell", "--login"] {
        assert_eq!(run(&[shell], "echo ran; exit 7\n"), (7, "ran\n".to_string()), "{shell}");
    }
    assert_eq!(run(&["-s", "echo", "two", "words"], ""), (0, "two words\n".to_string()));
    assert_eq!((run(&[], "").0, run(&["-E"], "").0, run(&["-v"], "").0), (1, 1, 0));
}

#[test]
fn the_versions_of_podman_and_crun_are_compared_as_numbers() {
    assert_eq!(version_in("podman version 4.9.3\n"), Some([4, 9, 3]));
    assert_eq!(version_in("crun version 1.14.1\ncommit: de537a\n"), Some([1, 14, 1]));
    assert_eq!((version_in("crun version 1.32"), version_in("podman version 5.10.0-rc1"), version_in("nothing")), (Some([1, 32, 0]), Some([5, 10, 0]), None));
    assert!([1, 32, 0] > [1, 14, 1] && [5, 10, 0] > [5, 9, 9]);
}

#[test]
fn the_crun_of_azci_waits_for_its_day_and_is_then_the_one_that_makes_the_box() {
    let base = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-box-crun-{}", std::process::id())));
    fs::create_dir_all(&*base).unwrap();
    // nothing is fetched before the day: this test has no network
    bring_crun(&base, CRUN_FROM_S - 1).unwrap();
    assert_eq!(runtime(&base), PathBuf::from("crun"));
    fs::write(base.join("crun-1.32"), "x").unwrap();
    bring_crun(&base, CRUN_FROM_S).unwrap();
    assert_eq!(runtime(&base), base.join("crun-1.32"));
    assert_eq!((CRUN.1.len(), CRUN_FROM_S % 86_400), (64, 0));
}

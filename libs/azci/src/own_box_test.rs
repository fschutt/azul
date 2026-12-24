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
fn only_a_folder_of_objects_is_read_beside_the_checkout() {
    let base = std::env::temp_dir().join(format!("azci-objects-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("clone/.git/objects/pack")).unwrap();
    fs::write(base.join("clone/.git/HEAD"), "ref: refs/heads/master\n").unwrap();
    fs::create_dir_all(base.join("keys/objects")).unwrap();
    fs::create_dir_all(base.join("place/.git/objects/info")).unwrap();
    fs::create_dir_all(base.join("place/.git/refs")).unwrap();
    fs::write(base.join("place/.git/HEAD"), "ref: refs/heads/master\n").unwrap();
    let list = [base.join("clone/.git/objects"), base.join("keys"), base.join("keys/objects"), base.join("clone/.git")].map(|path| path.display().to_string()).join("\n");
    fs::write(base.join("place/.git/objects/info/alternates"), list + "\n../relative/objects\n").unwrap();
    assert_eq!(repository_of(&base.join("place"), &base.join("place/.git")), [base.join("clone/.git/objects")]);
    fs::remove_dir_all(&base).unwrap();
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

#[cfg(unix)]
#[test]
fn a_rustup_in_the_checkout_is_found_by_every_name_and_no_link_leads_out_of_it() {
    use std::os::unix::fs::symlink;
    let base = crate::scratch::Scratch::new(std::env::temp_dir().join(format!("azci-box-rustup-{}", std::process::id())));
    fs::create_dir_all(&*base).unwrap();
    let base = canonical(&base).unwrap();
    let files = base.join("home/p");
    for folder in ["home/p/.git", "home/p/tools/cargo/bin", "home/p/tools/rustup", "home/.rustup", "home/.cargo/bin", "home/secret"] {
        fs::create_dir_all(base.join(folder)).unwrap();
    }
    for file in ["home/p/.git/config", "home/p/tools/cargo/bin/rustup", "home/.cargo/bin/real"] {
        fs::write(base.join(file), "x").unwrap();
    }
    symlink("home", base.join("other")).unwrap();
    symlink("home/p/tools", base.join("tools")).unwrap();
    symlink("real", base.join("home/.cargo/bin/rustup")).unwrap();
    symlink("../secret", files.join("planted")).unwrap();
    symlink("../.git/config", files.join("tools/program")).unwrap();
    for (path, below) in [("home/p/tools/rustup", Some("tools/rustup")), ("other/p/tools/rustup", Some("tools/rustup")), ("tools/rustup", Some("tools/rustup")), ("other/p/planted", Some("planted")), ("other/p", Some("")), ("home/.rustup", None), ("home", None), ("home/secret", None)] {
        assert_eq!(below_checkout(&base.join(path), &files), below.map(PathBuf::from), "{path}");
    }
    let of = |folder: &str, program: &str| rustup_of(base.join(folder), &base.join(program), &files);
    assert_eq!(of("home/.rustup", "home/.cargo/bin/rustup").unwrap(), (base.join("home/.rustup"), base.join("home/.cargo/bin/real")));
    assert_eq!(of("other/p/tools/rustup", "other/p/tools/cargo/bin/rustup").unwrap().1, files.join("tools/cargo/bin/rustup"));
    for (folder, program, says) in [
        ("other/p/planted", "home/.cargo/bin/rustup", "in the checkout none is followed"),
        ("home/.rustup", "other/p/tools/program", "in the checkout none is followed"),
        ("other/p", "home/.cargo/bin/rustup", "the checkout lies in RUSTUP_HOME"),
        ("other", "home/.cargo/bin/rustup", "the checkout lies in RUSTUP_HOME"),
    ] {
        let why = of(folder, program).unwrap_err();
        assert!(why.contains(says), "{folder} {program}: {why}");
    }
}

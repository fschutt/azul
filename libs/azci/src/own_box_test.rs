use super::*;

#[cfg(unix)]
#[test]
fn the_wrapper_of_rustc_takes_the_loader_when_there_is_one() {
    let bed = crate::scratch::Scratch::for_test("wrapper");
    assert!(RUSTC.contains(&format!("$own = '{PROGRAMS}';")));
    let say = "#!/bin/sh\nprintf '%s' \"${0##*/}\"\nprintf '<%s>' \"$@\"\n";
    let wrapper = bed.join("rustc");
    crate::scratch::write_exe(&wrapper, &RUSTC.replace(PROGRAMS, bed.to_str().unwrap())).unwrap();
    crate::scratch::write_exe(&bed.join("azci"), say).unwrap();
    let run = || String::from_utf8(std::process::Command::new(&wrapper).args(["a b", "$(x)"]).output().unwrap().stdout).unwrap();
    assert_eq!(run(), "azci<a b><$(x)>");
    crate::scratch::write_exe(&bed.join("ld-linux-x86-64.so.2"), say).unwrap();
    std::os::unix::fs::symlink("ld-linux-x86-64.so.2", bed.join("loader")).unwrap();
    let own = bed.display();
    assert_eq!(run(), format!("loader<--library-path><{own}><{own}/azci><a b><$(x)>"));
}

#[test]
fn a_label_of_github_names_the_release_and_the_machine_the_processor() {
    for (machine, word) in [("x86_64", "amd64"), ("aarch64", "arm64")] {
        for (label, codename) in [("ubuntu-22.04", "jammy"), ("ubuntu-22.04-arm", "jammy"), ("ubuntu-24.04-arm", "noble"), ("ubuntu-latest", "noble"), ("self-hosted", "noble")] {
            let release = release_of(label, machine).unwrap();
            assert_eq!(release.codename, codename, "{label}");
            assert!(release.file.ends_with(&format!("-{word}.tar.gz")), "{label} on {machine}: {}", release.file);
        }
    }
    let why = release_of("ubuntu-latest", "riscv64").err().unwrap();
    assert_eq!(why, "azci has no base system of Ubuntu noble for riscv64");
    assert!(RELEASES.iter().all(|release| release.sha256.len() == 64 && release.file.contains(release.folder)));
}

#[test]
fn the_packages_of_the_steps_are_read_with_and_without_sudo() {
    let scripts = ["sudo apt-get update -qq || true && sudo apt-get install -y libv4l-dev fonts-dejavu-core", "command -v x || { apt-get install -y -q \"libxml2-utils\" $MORE; }", "echo apt-get install nothing", "cargo test"];
    assert_eq!(packages_in(scripts.into_iter()), ["fonts-dejavu-core", "libv4l-dev", "libxml2-utils"]);
}

/// Only looks at what the box is told to mount: native-box-smoke.sh has the same with a real job of a side branch.
#[test]
fn a_job_of_another_branch_writes_into_no_folder_that_the_next_job_has() {
    let of_main = shared_folders(Leaves::ForTheNext);
    let of_others = shared_folders(Leaves::Nothing);
    assert_eq!(of_main.len(), of_others.len());
    assert!(of_main.iter().all(|(_, _, how)| matches!(how, How::Write)));
    assert!(of_others.iter().all(|(_, _, how)| matches!(how, How::Over)));
    assert!(matches!(shared_with_the_next(Leaves::Nothing), How::Over), "the toolchains of a machine without Rust");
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
    let base = crate::scratch::Scratch::for_test("objects");
    fs::create_dir_all(base.join("clone/.git/objects/pack")).unwrap();
    fs::write(base.join("clone/.git/HEAD"), "ref: refs/heads/master\n").unwrap();
    fs::create_dir_all(base.join("keys/objects")).unwrap();
    fs::create_dir_all(base.join("place/.git/objects/info")).unwrap();
    fs::create_dir_all(base.join("place/.git/refs")).unwrap();
    fs::write(base.join("place/.git/HEAD"), "ref: refs/heads/master\n").unwrap();
    let list = [base.join("clone/.git/objects"), base.join("keys"), base.join("keys/objects"), base.join("clone/.git")].map(|path| path.display().to_string()).join("\n");
    fs::write(base.join("place/.git/objects/info/alternates"), list + "\n../relative/objects\n").unwrap();
    // a clone that takes its objects from another one: a checkout has the clone itself in its box
    assert_eq!(objects_of(&base.join("place/.git"), Whose::Persons), [base.join("clone/.git/objects")]);
    fs::create_dir_all(base.join("place/.git/objects/pack")).unwrap();
    // a place gets the objects of its own commit, and none of a clone that something names there
    assert_eq!(objects_of(&base.join("place/.git"), Whose::Azci), [base.join("place/.git/objects")]);
}

#[test]
fn a_job_of_a_member_has_only_programs_of_this_machine() {
    for (toolchains, more) in [(Some(Path::new("/home/me/.rustup/toolchains")), vec!["/root/.rustup", "/root/.rustup/toolchains"]), (None, vec![])] {
        let folders = folders_for_member("/home/runner/work/shop/shop", toolchains);
        let of_machine: Vec<&str> = folders.iter().filter(|(folder, _)| !matches!(folder, ForMember::Own(_))).map(|(_, to)| to.as_str()).collect();
        let wanted: Vec<&str> = ["/usr/bin/sudo", "/usr/local/bin/sudo"].into_iter().chain(more).collect();
        assert_eq!(of_machine, wanted);
        let all: BTreeSet<&str> = folders.iter().map(|(_, to)| to.as_str()).collect();
        assert!(all.len() == folders.len() && all.contains(CACHE) && all.contains("/root/.cargo/registry"), "{all:?}");
    }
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

/// The path of a socket has at most 107 bytes for the kernel. A box whose folder lies deeper gets its door too.
#[cfg(target_os = "linux")]
#[test]
fn the_door_stands_below_a_folder_of_any_length() {
    use std::os::fd::AsRawFd;
    let base = crate::scratch::Scratch::for_test("long");
    let seen = base.join("a-folder-with-a-long-name-".repeat(4)).join("azci-image-0123456789abcdef/seen");
    fs::create_dir_all(&seen).unwrap();
    assert!(seen.join(SOCKET).as_os_str().len() > 107);
    let door = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = door.local_addr().unwrap().to_string();
    // a socket that an ended azci left there makes way
    fs::write(seen.join(SOCKET), "").unwrap();
    pass_on(&seen.join(SOCKET), &address).unwrap();
    let answer = std::thread::spawn(move || {
        let (mut asked, _) = door.accept().unwrap();
        let mut word = [0; 4];
        asked.read_exact(&mut word).unwrap();
        asked.write_all(b"yes").unwrap();
        word
    });
    let folder = fs::File::open(&seen).unwrap();
    let mut inside = std::os::unix::net::UnixStream::connect(format!("/proc/self/fd/{}/{SOCKET}", folder.as_raw_fd())).unwrap();
    inside.write_all(b"door").unwrap();
    let mut said = String::new();
    inside.read_to_string(&mut said).unwrap();
    assert_eq!((said.as_str(), &answer.join().unwrap()), ("yes", b"door"));
    // a link in the place of the folder is not followed
    std::os::unix::fs::symlink(&seen, base.join("link")).unwrap();
    assert!(pass_on(&base.join("link").join(SOCKET), &address).is_err());
}

/// The check of the box is red when one try got out, when the script stopped on its way, and when tries are missing.
#[test]
fn the_check_of_the_box_is_red_when_a_try_gets_out() {
    let base = crate::scratch::Scratch::for_test("box-check");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native-box-check.sh");
    let red = |name: &str, text: &str, code: &str| {
        let file = base.join(name);
        fs::write(&file, text).unwrap();
        let out = std::process::Command::new("bash").arg(&script).args(["--read"]).arg(&file).arg(code).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert_eq!(out.status.success(), said.starts_with("GREEN: "), "{said}");
        (!out.status.success()).then_some(said)
    };
    let tries = "ok     a try                      refused\n".repeat(100);
    let good = format!("{tries}VERDICT ok\n");
    assert_eq!(red("good", &good, "0"), None);
    // a try that got out is red whatever the script made of it
    let out = red("out", &format!("WRONG  a file of the user         works: x\n{good}"), "0").unwrap();
    assert!(out.contains("1 tries went the wrong way") && out.contains("a file of the user"), "{out}");
    assert!(red("ended", &good, "1").unwrap().contains("exit 1"));
    assert!(red("stopped", &tries, "0").unwrap().contains("did not come to its end"));
    assert!(red("few", "ok     a try\nVERDICT ok\n", "0").unwrap().contains("1 tries ended as they have to"));
}

#[test]
fn the_layers_of_packages_that_nobody_took_for_the_longest_time_go_first() {
    let at = |seconds: u64| std::time::UNIX_EPOCH + Duration::from_secs(seconds);
    let layers = || vec![(at(3), PathBuf::from("new"), 40), (at(1), PathBuf::from("old"), 30), (at(2), PathBuf::from("middle"), 50)];
    assert!(over_share(layers(), 120).is_empty());
    assert_eq!(over_share(layers(), 119), [PathBuf::from("old")]);
    assert_eq!(over_share(layers(), 60), ["old", "middle"].map(PathBuf::from));
    assert_eq!(over_share(layers(), 0).len(), 3);
}

/// Another job can take the layer while the sweep looks at it.
#[test]
fn a_layer_is_dropped_under_its_lock_and_only_when_no_job_took_it_lately() {
    let folder = azul_testroom::Room::new("azci-drop-layer");
    let layer = folder.path().join("0a1b");
    let dropped = |free: Duration| {
        let mut held = None;
        drop_free_layer(&layer, free, |layer| held = Some(fsio::lock_file(&layer.with_extension("lock")).unwrap().is_none()));
        held
    };
    assert_eq!(dropped(Duration::from_secs(3_600)), Some(true), "nobody took it, and its lock is held while it goes");
    fs::write(layer.with_extension("used"), "").unwrap();
    assert_eq!(dropped(Duration::from_secs(3_600)), None, "a job took it a moment ago");
    fs::remove_file(layer.with_extension("used")).unwrap();
    let held = fsio::lock_file(&layer.with_extension("lock")).unwrap();
    assert_eq!((held.is_some(), dropped(Duration::from_secs(3_600))), (true, None));
}

#[test]
fn a_step_runs_in_the_zone_of_every_guest_and_not_in_that_of_this_machine() {
    let of = |all: &[(&str, &str)]| -> Vec<(String, String)> { all.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect() };
    assert_eq!(in_guest_zone(of(&[("TZ", "Europe/Berlin"), ("LANG", "C")])), of(&[("LANG", "C"), ("TZ", "UTC")]));
    assert_eq!(in_guest_zone(Vec::new()), of(&[("TZ", "UTC")]));
}

/// Other programs in the place of azci: `ls` finds no file with this name and says so, `yes` never ends.
#[cfg(unix)]
#[test]
fn a_trial_of_a_box_that_hangs_is_ended_and_one_that_fails_is_heard() {
    let refused = tried_by(Path::new("/bin/ls"), TRY_WAIT).unwrap();
    assert!(!refused.went_well() && why_not(&refused).contains(TRY), "{refused:?}");
    let hangs = tried_by(Path::new("/usr/bin/yes"), Duration::from_millis(200)).unwrap();
    assert_eq!(why_not(&hangs), "the trial of a box did not end within 200ms and was stopped");
    assert!(tried_by(Path::new("/no/such/azci"), TRY_WAIT).unwrap_err().contains("/no/such/azci"));
}

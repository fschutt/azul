use azlin_sdt::network::Network;
use azul_storage::testing::TempDir;

use super::*;

fn record(name: &str, login: &str, instance: Option<&str>) -> ProxyRecord {
    ProxyRecord {
        name: name.to_string(),
        login: login.to_string(),
        ssh_port: 22,
        key: "/k".into(),
        bind: "127.0.0.1".to_string(),
        port: if instance.is_some() { 8081 } else { 8080 },
        bridge_public: vec![4; 32], link: Some(crate::fixtures::link(4)),
        version: "azproxy_0.1.0".to_string(),
        object: None,
        drive: None,
        publisher: None,
        instance: instance.map(str::to_string),
        peer_port: None, mode: crate::unit::Mode::System,
    }
}

fn home_with(names: &[(&str, &str)]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-machines");
    let home = Home::new(dir.path().join("home"));
    for (name, login) in names {
        home.save_record(&record(name, login, None)).unwrap();
    }
    (dir, home)
}

#[test]
fn the_list_has_one_row_for_each_record_with_its_networks_and_a_row_for_a_record_that_is_damaged() {
    let (_dir, home) = home_with(&[("one", "u@one.example.org"), ("two", "u@two.example.org")]);
    assert_eq!(list_text(&list(&home)), "one              u@one.example.org:22  http://one.example.org:8080/  not connected\ntwo              u@two.example.org:22  http://two.example.org:8080/  not connected\nNext: azproxy status\n");
    let mut network = Network::new("main").unwrap();
    network.add("two").unwrap();
    home.save_network(&network).unwrap();
    let machines = list(&home);
    assert_eq!((machines[0].networks.clone(), machines[1].networks.clone()), (Vec::<String>::new(), vec!["main".to_string()]));
    assert!(list_text(&machines).ends_with("not connected  in main\nNext: azproxy status\n"), "{}", list_text(&machines));
    assert_eq!(machines[1].version, "azproxy 0.1.0");
    std::fs::write(home.proxies_dir().join("broken"), "not a record").unwrap();
    let with_broken = list(&home);
    assert_eq!(with_broken.len(), 3);
    assert!(with_broken[0].problem.is_some() && with_broken[0].name == "broken", "{with_broken:?}");
    assert!(list_text(&with_broken).starts_with("broken           unreadable: "), "{}", list_text(&with_broken));
}

#[test]
fn an_empty_list_says_how_to_make_the_first_one_and_the_json_has_the_same_rows() {
    let (_dir, home) = home_with(&[]);
    assert_eq!(list_text(&list(&home)), "no proxies yet\nNext: azproxy install --ssh USER@HOST --name web1\n");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&list_json(&[])).unwrap(), serde_json::json!({ "machines": [] }));
    let (_dir, home) = home_with(&[("one", "u@one.example.org")]);
    let json: serde_json::Value = serde_json::from_str(&list_json(&list(&home))).unwrap();
    let row = &json["machines"][0];
    assert_eq!((row["name"].as_str(), row["login"].as_str(), row["ssh_port"].as_u64(), row["address"].as_str()), (Some("one"), Some("u@one.example.org"), Some(22), Some("one.example.org:8080")));
    assert!(row["follows"].is_null() && row["problem"].is_null() && row["networks"].as_array().is_some_and(Vec::is_empty), "{row}");
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::OsRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn pinned(home: &Home, ssh: &Scripted) {
        pin(&home.known_hosts(), &ssh.key).unwrap();
    }

    /// `sh -n`: the shell reads the script and says whether it parses, and runs none of it.
    fn parses(script: &str) {
        use std::{
            io::Write as _,
            process::{Command, Stdio},
        };
        let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn the_remove_script_stops_and_disables_the_service_and_deletes_nothing() {
        for instance in [Instance::default(), Instance::new(Some("two")).unwrap()] {
            let script = remove_script(&instance, false);
            parses(&script);
            assert!(script.contains(&format!("systemctl disable --now {}", instance.service())), "{script}");
            assert!(!script.contains("rm ") && !script.contains("userdel") && !script.contains("rm -"), "{script}");
            assert!(script.contains("AZ-ERROR=no-sudo") && script.contains("AZ-ERROR=stop"), "{script}");
        }
    }

    #[test]
    fn the_uninstall_script_deletes_only_what_is_of_the_instance_and_the_program_only_when_none_is_left() {
        for instance in [Instance::default(), Instance::new(Some("two")).unwrap()] {
            let script = remove_script(&instance, true);
            parses(&script);
            assert!(script.contains(&format!("systemctl disable --now {}", instance.service())), "{script}");
            for line in [format!("rm -f /etc/systemd/system/{}", instance.service()), format!("rm -f {}", instance.config_path()), format!("userdel {}", instance.user()), format!("rm -rf -- {}", instance.root())] {
                assert!(script.contains(&line), "{line}: {script}");
            }
            assert!(script.contains("case ") && script.contains("/var/lib/azproxy|/var/lib/azproxy-[a-z]*)"), "the folder is deleted only when it is one of azproxy's: {script}");
            assert!(script.contains("ls /etc/systemd/system/azproxy*.service") && script.contains("PROGRAM=kept") && script.contains("PROGRAM=removed"), "{script}");
            assert!(script.find("PROGRAM=kept").unwrap() < script.find("rm -f /usr/local/bin/azproxy").unwrap(), "{script}");
        }
    }

    #[test]
    fn the_scripts_of_a_service_of_the_user_stop_and_delete_in_the_home_and_need_no_sudo() {
        for instance in [Instance::default().in_mode(crate::unit::Mode::User), Instance::new(Some("two")).unwrap().in_mode(crate::unit::Mode::User)] {
            let stop = remove_script(&instance, false);
            parses(&stop);
            assert!(stop.contains(&format!("systemctl --user disable --now {}", instance.service())) && !stop.contains("rm ") && !stop.contains("sudo"), "{stop}");
            let gone = remove_script(&instance, true);
            parses(&gone);
            for line in [format!("rm -f \"{}\"", instance.unit_path()), format!("rm -f \"{}\"", instance.config_path()), format!("rm -rf -- \"{}\"", instance.root())] {
                assert!(gone.contains(&line), "{line}: {gone}");
            }
            assert!(gone.contains("\"$HOME\"/.local/share/azproxy|\"$HOME\"/.local/share/azproxy-[a-z]*)") && !gone.contains("userdel") && !gone.contains("/etc/"), "{gone}");
            assert!(gone.find("PROGRAM=kept").unwrap() < gone.find("rm -f \"$HOME/.local/bin/azproxy\"").unwrap(), "{gone}");
        }
    }

    #[test]
    fn an_uninstalled_proxy_says_what_was_deleted_and_what_stays_because_another_proxy_uses_it() {
        let (_dir, home) = home_with(&[("one", "u@example.org"), ("two", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, "SERVICE=stopped\nPROGRAM=removed\n", ""), output(0, "SERVICE=stopped\nPROGRAM=kept\n", "")]);
        pinned(&home, &ssh);
        let gone = remove(&ssh, &home, "one", How::Uninstall, 7).unwrap();
        assert!(gone.uninstalled && gone.left_on_server.is_empty(), "{gone:?}");
        let text = gone.to_text();
        assert!(text.starts_with("azproxy.service on u@example.org is stopped and deleted: its unit, its settings, its folder with the keys and the pages, its user, and the program /usr/local/bin/azproxy\n") && !text.contains("left on the server") && text.ends_with("Next: azproxy list\n"), "{text}");
        assert_eq!(gone.to_json()["uninstalled"], true);
        assert!(ssh.scripts()[0].contains("userdel azproxy"), "{}", ssh.scripts()[0]);
        let shared = remove(&ssh, &home, "two", How::Uninstall, 8).unwrap();
        assert_eq!(shared.left_on_server.len(), 1);
        assert!(shared.left_on_server[0].contains("another proxy of this server uses it") && shared.to_text().contains("left on the server: the program "), "{shared:?}");
        assert!(home.names().is_empty(), "both records were moved");
        assert!(shared.to_text().contains("deleted: its unit, its settings, its folder with the keys and the pages, and its user\n"), "{}", shared.to_text());
    }

    /// The folder with the keys could not be deleted. The command does not say that it is gone, and it can be said again.
    #[test]
    fn a_part_that_is_still_there_after_the_uninstall_is_named_and_the_proxy_stays_in_the_list() {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, "SERVICE=stopped\nPROGRAM=removed\nSTAYS=folder\nSTAYS=user\n", ""), output(0, "SERVICE=none\nPROGRAM=removed\n", "")]);
        pinned(&home, &ssh);
        let left = remove(&ssh, &home, "one", How::Uninstall, 7).unwrap_err();
        assert_eq!((left.exit, left.code.as_str()), (1, "uninstall-left"));
        assert!(left.message.contains("the folder /var/lib/azproxy with its keys and pages, and the user azproxy"), "{}", left.message);
        assert_eq!(home.names(), ["one"]);
        remove(&ssh, &home, "one", How::Uninstall, 8).unwrap();
        assert!(home.names().is_empty());
    }

    /// The script itself, in a home of its own, with a `systemctl` that says yes and an `rm` that leaves folders alone.
    #[test]
    fn the_script_looks_at_what_is_left_and_does_not_believe_its_own_rm() {
        use std::{fs, os::unix::fs::PermissionsExt as _, process::Command};
        let instance = Instance::default().in_mode(crate::unit::Mode::User);
        for (rm, left) in [("#!/bin/sh\ncase \"$1\" in -rf) exit 1;; esac\nexec /bin/rm \"$@\"\n", vec!["the folder ~/.local/share/azproxy with its keys and pages".to_string()]), ("#!/bin/sh\nexec /bin/rm \"$@\"\n", Vec::new())] {
            let dir = azul_storage::testing::TempDir::new("uninstall");
            let (home, tools) = (dir.path().join("home"), dir.path().join("tools"));
            for folder in [".local/share/azproxy/keys", ".local/bin", ".config/azproxy", ".config/systemd/user"] {
                fs::create_dir_all(home.join(folder)).unwrap();
            }
            fs::write(home.join(".local/share/azproxy/keys/proxy.key"), "x").unwrap();
            fs::write(home.join(".local/bin/azproxy"), "x").unwrap();
            fs::create_dir_all(&tools).unwrap();
            for (name, text) in [("systemctl", "#!/bin/sh\nexit 0\n"), ("rm", rm)] {
                fs::write(tools.join(name), text).unwrap();
                fs::set_permissions(tools.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
            let path = format!("{}:{}", tools.display(), std::env::var("PATH").unwrap());
            let ran = Command::new("sh").arg("-c").arg(remove_script(&instance, true)).env("HOME", &home).env("PATH", path).output().unwrap();
            let said = String::from_utf8(ran.stdout).unwrap();
            assert!(ran.status.success() && said.contains("PROGRAM=removed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
            assert_eq!((crate::machines::remote_part::stays(&said, &instance), home.join(".local/share/azproxy").exists()), (left.clone(), !left.is_empty()), "{said}");
        }
    }

    #[test]
    fn an_uninstalled_service_of_the_user_names_what_went_and_no_user() {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let mut record = home.record("one").unwrap();
        record.mode = crate::unit::Mode::User;
        home.save_record(&record).unwrap();
        let ssh = Scripted::new(1).answering(vec![output(0, "SERVICE=stopped\nPROGRAM=removed\n", "")]);
        pinned(&home, &ssh);
        let gone = remove(&ssh, &home, "one", How::Uninstall, 7).unwrap();
        let text = gone.to_text();
        assert!(text.starts_with("azproxy.service on u@example.org is stopped and deleted: its unit, its settings, its folder with the keys and the pages, and the program ~/.local/bin/azproxy\n"), "{text}");
        assert!(!text.contains("its user") && gone.to_json()["deleted"].as_array().unwrap().len() == 4, "{text}");
        assert!(ssh.scripts()[0].contains("systemctl --user disable --now azproxy.service") && !ssh.scripts()[0].contains("userdel"), "{}", ssh.scripts()[0]);
        let kept = remove(&ssh, &home, "one", How::Stop, 8);
        assert!(kept.is_err(), "the record was moved by the uninstall");
    }

    #[test]
    fn a_removed_proxy_is_stopped_and_its_record_is_moved_not_deleted() {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, "SERVICE=stopped\n", "")]);
        pinned(&home, &ssh);
        let removed = remove(&ssh, &home, "one", How::Stop, 1_800_000_000).unwrap();
        assert_eq!((removed.stopped, removed.service.as_str(), removed.login.as_str()), (Stopped::Stopped, "azproxy.service", "u@example.org"));
        assert!(home.names().is_empty() && removed.record.is_file(), "{removed:?}");
        assert!(removed.record.ends_with("removed-proxies/one-1800000000"), "{:?}", removed.record);
        assert!(removed.left_on_server.iter().any(|line| line.contains("/var/lib/azproxy") && line.contains("keys")), "{removed:?}");
        let text = removed.to_text();
        assert!(text.starts_with("azproxy.service on u@example.org is stopped and will not start again\n") && text.contains("left on the server: ") && text.ends_with("Next: azproxy list\n"), "{text}");
        assert_eq!(removed.to_json()["stopped"], "stopped");
        assert_eq!(ssh.scripts().len(), 1);
        // The record is still readable where it was moved to.
        let kept = std::fs::read_to_string(&removed.record).unwrap();
        assert!(kept.contains("login u@example.org"), "{kept}");
        assert_eq!(remove(&ssh, &home, "one", How::Stop, 1).unwrap_err().code, "unknown-proxy");
    }

    #[test]
    fn a_proxy_that_is_in_a_network_is_not_removed_and_the_sentence_names_the_command() {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let mut network = Network::new("main").unwrap();
        network.add("one").unwrap();
        home.save_network(&network).unwrap();
        let ssh = Scripted::new(1);
        pinned(&home, &ssh);
        let refused = remove(&ssh, &home, "one", How::Stop, 1).unwrap_err();
        assert_eq!((refused.exit, refused.code.as_str()), (2, "in-network"));
        assert!(refused.message.contains("azproxy network remove main one"), "{}", refused.message);
        assert!(ssh.scripts().is_empty() && home.names() == ["one"], "nothing was asked and nothing was moved");
    }

    #[test]
    fn forget_asks_no_server_and_a_service_that_is_not_there_is_said() {
        let (_dir, home) = home_with(&[("gone", "u@example.org"), ("bare", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, "SERVICE=none\n", "")]);
        let forgotten = remove(&ssh, &home, "gone", How::Forget, 5).unwrap();
        assert_eq!(forgotten.stopped, Stopped::NotAsked);
        assert!(ssh.scripts().is_empty(), "the server is not asked");
        assert!(forgotten.to_text().contains("was not asked"), "{}", forgotten.to_text());
        assert!(!forgotten.to_text().contains("left on the server"), "nothing is said about a machine that was not asked");
        pinned(&home, &ssh);
        let bare = remove(&ssh, &home, "bare", How::Stop, 6).unwrap();
        assert_eq!(bare.stopped, Stopped::NotThere);
        assert!(bare.to_text().contains("there was nothing to stop"), "{}", bare.to_text());
    }

    #[test]
    fn a_service_that_cannot_be_stopped_keeps_the_record_in_the_list() {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(42, "", "AZ-ERROR=stop\n")]);
        pinned(&home, &ssh);
        let failed = remove(&ssh, &home, "one", How::Stop, 1).unwrap_err();
        assert_eq!(failed.code, "stop-failed");
        assert_eq!(home.names(), ["one"]);
        let ssh = Scripted::new(1).answering(vec![output(41, "", "AZ-ERROR=no-sudo\n")]);
        assert_eq!(remove(&ssh, &home, "one", How::Stop, 1).unwrap_err().code, "no-sudo");
    }

    fn answers(changed: &str) -> Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>> {
        vec![
            output(0, "KERNEL=Linux\nARCH=x86_64\nPRIVILEGE=sudo\nSYSTEMD=1\nINSTALLED=\nSTAGE=ok\n", ""),
            output(0, &format!("BRIDGE_PUBLIC={}\nLINK_ID={}\nVERSION=azproxy 0.2.0\nAZ-STATE={changed}\n", "ab".repeat(32), "ab".repeat(48)), ""),
            output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\n", ""),
        ]
    }

    fn elf() -> Vec<u8> {
        let mut bytes = vec![0u8; 64];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 1;
        bytes[6] = 1;
        bytes[16] = 2;
        bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
        bytes
    }

    #[test]
    fn update_runs_install_again_from_the_record_for_one_proxy_or_for_all_and_one_failure_stops_no_other() {
        let (dir, home) = home_with(&[("one", "u@example.org"), ("two", "u@example.org")]);
        let binary = dir.path().join("azproxy");
        std::fs::write(&binary, elf()).unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "k").unwrap();
        for name in ["one", "two"] {
            let mut known = home.record(name).unwrap();
            known.key = key.clone();
            home.save_record(&known).unwrap();
        }
        let ssh = Scripted::new(1);
        pinned(&home, &ssh);
        // `one` is brought to the new program; the answers of `two` are missing, so it fails.
        *ssh.answers.lock().unwrap() = answers("changed");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let done = update(&ssh, &home, &[], Some(&binary), None, None, &mut |_, _| false, &mut OsRng, &mut out, &mut err).unwrap();
        assert_eq!(done.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        let first = done[0].result.as_ref().unwrap();
        assert_eq!((first.name.as_str(), first.version.as_str(), first.changed), ("one", "azproxy 0.2.0", true));
        assert!(done[1].result.is_err());
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("azproxy: two: "), "{err}");
        assert!(String::from_utf8(out).unwrap().contains("azproxy 0.2.0 is installed on u@example.org as \"one\" (changed)"));
        assert_eq!(home.record("one").unwrap().version, "azproxy_0.2.0");
        // The settings are not rewritten for the first proxy of a server: no port and no bind are given.
        assert!(ssh.scripts()[1].contains("FORCE=0"), "{}", ssh.scripts()[1]);
    }

    #[test]
    fn update_of_an_instance_gives_its_own_port_and_names_and_an_unknown_name_is_a_failure_of_that_one() {
        let dir = TempDir::new("azproxy-machines");
        let home = Home::new(dir.path().join("home"));
        let key = dir.path().join("key");
        std::fs::write(&key, "k").unwrap();
        let binary = dir.path().join("azproxy");
        std::fs::write(&binary, elf()).unwrap();
        let mut second = record("second", "u@example.org", Some("two"));
        second.key = key;
        home.save_record(&second).unwrap();
        let ssh = Scripted::new(1).answering(answers("unchanged"));
        pinned(&home, &ssh);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let names = ["second".to_string(), "nope".to_string()];
        let done = update(&ssh, &home, &names, Some(&binary), None, None, &mut |_, _| false, &mut OsRng, &mut out, &mut err).unwrap();
        assert_eq!(done[0].result.as_ref().unwrap().instance.as_deref(), Some("two"));
        assert_eq!(done[1].result.as_ref().unwrap_err().code, "unknown-proxy");
        let install = &ssh.scripts()[1];
        assert!(install.contains("PORT=8081") && install.contains("azproxy-two"), "{install}");
        let none = Home::new(dir.path().join("empty"));
        assert_eq!(update(&ssh, &none, &[], None, None, None, &mut |_, _| false, &mut OsRng, &mut out, &mut err).unwrap_err().code, "no-proxies");
    }
}

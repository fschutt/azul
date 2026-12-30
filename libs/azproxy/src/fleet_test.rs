use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{keep_list, signed_list},
    scripted::{output, Scripted},
    server_program::parse_release,
};

const NOW: u64 = 1_800_000_000;

fn release(proxy: &str) -> Release {
    parse_release(
        &format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.0\nserial 7\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux azproxy-server-x86_64-linux {proxy} 9\nfile runner-x86_64-linux azproxy-runner-x86_64-linux {} 9\n", "b".repeat(64)),
        NOW,
    )
    .unwrap()
}

fn said(text: &str) -> Seen {
    parse_look(&Output { stdout: text.to_string(), ..Output::default() })
}

#[test]
fn a_program_is_known_by_what_runs_and_not_by_its_version() {
    let text = |sha: &str| format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={sha}\nAZPROXY_VERSION=azproxy 0.3.0\n");
    let new = release(&"a".repeat(64));
    let same = said(&text(&"a".repeat(64)));
    assert_eq!((same.standing(Part::Proxy, &new), same.standing(Part::Runner, &new), same.outdated(&new)), (Standing::Current, Standing::Absent, false));
    let other = said(&text(&"c".repeat(64)));
    assert_eq!((other.standing(Part::Proxy, &new), other.outdated(&new)), (Standing::Outdated, true));
    assert_eq!(said(&text("nonsense")).standing(Part::Proxy, &new), Standing::Unknown);
}

/// The runner is as old as its oldest part: the window offered no update for a server whose engine alone was an old one.
#[test]
fn the_app_runner_stands_with_its_engine_and_its_php() {
    let (a, b, c, d, old) = ("a".repeat(64), "b".repeat(64), "c".repeat(64), "d".repeat(64), "e".repeat(64));
    let text = format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.0\nserial 7\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux p {a} 9\nfile runner-x86_64-linux r {b} 9\nfile runner-aarch64-linux r2 {b} 9\nfile engine-x86_64-linux e {c} 9\nfile package-php h {d} 9\n");
    let new = parse_release(&text, NOW).unwrap();
    let server = |arch: &str, engine: &str, tool: &str| said(&format!("ARCH={arch}\nAZPROXY_SHA={a}\nAZPROXY_VERSION=azproxy 0.3.0\nAZRUN_SHA={b}\nAZRUN_VERSION=azrun 0.3.0\nENGINE_SHA={engine}\nTOOL={tool}\nTOOL=../x\n"));
    for (engine, tool, expected) in [(&c, &d, (Standing::Current, Standing::Current, false)), (&old, &d, (Standing::Outdated, Standing::Current, true)), (&c, &old, (Standing::Current, Standing::Outdated, true))] {
        let seen = server("x86_64", engine, tool);
        assert_eq!((seen.standing(Part::Engine, &new), seen.standing(Part::Php, &new), seen.outdated(&new)), expected);
        assert_eq!(seen.runner_standing(&new) == Standing::Outdated, expected.2);
    }
    // the release has no engine for this processor: the one of the server stays
    let arm = server("aarch64", &old, &d);
    assert_eq!((arm.standing(Part::Engine, &new), arm.runner_standing(&new)), (Standing::Unknown, Standing::Current));
    let without = said(&format!("ARCH=x86_64\nAZPROXY_SHA={a}\nAZPROXY_VERSION=azproxy 0.3.0\n"));
    assert_eq!((without.standing(Part::Engine, &new), without.standing(Part::Php, &new), without.outdated(&new)), (Standing::Absent, Standing::Absent, false));
}

#[test]
fn the_answer_of_a_server_is_read_with_its_lists_sites_and_kept_program() {
    let seen = said("ARCH=aarch64\nAZPROXY_ACTIVE=failed\nAZPROXY_SHA=x\nAZPROXY_VERSION=azproxy 0.2.0\nAZPROXY_KEPT=azproxy 0.1.0\nAZCI_VERSION=0.1.0+gabc\nSITE=wp.example.org\nSITE=../etc\nLIST=mesh 4\nLIST=bad/name 9\nLIST=wp x\n");
    assert_eq!(seen.triple, "aarch64-unknown-linux-musl");
    assert!(!seen.azproxy.as_ref().unwrap().active && seen.can_roll_back());
    assert_eq!(seen.azci.unwrap().version, "0.1.0+gabc");
    assert_eq!((seen.lists, seen.sites), (vec![("mesh".to_string(), 4)], vec!["wp.example.org".to_string()]));
}

#[test]
fn a_look_changes_nothing_on_the_server() {
    for instance in [Instance::default(), Instance::new(Some("shop")).unwrap().in_mode(Mode::User)] {
        let text = look_script(&instance).unwrap() + &find_script() + &adopt_script(&instance) + &list_script(&instance);
        for word in [" rm ", "mv ", "install -", "restart", "chown", "tee ", "useradd"] {
            assert!(!text.contains(word), "{word}: {text}");
        }
    }
    // files in the folder of the proxy are opened as its user; root only checks whether they exist
    let text = look_script(&Instance::default()).unwrap() + &adopt_script(&Instance::default()) + &list_script(&Instance::default());
    for step in text.split("$SUDO ").skip(1).map(|step| step.lines().next().unwrap_or_default()) {
        assert!(step.starts_with("test ") || !step.split('|').next().unwrap_or_default().contains("$ROOT"), "{step}");
    }
    assert!(!look_script(&Instance::default().in_mode(Mode::User)).unwrap().contains("AZRUN"), "a service of the user has no runner");
}

/// Runs the script with a folder of the test as the home folder. `ls` is a stand-in that can fail as it does for a folder without the right to read.
#[test]
#[cfg(unix)]
fn a_folder_of_websites_that_cannot_be_read_is_not_a_server_without_websites() {
    let dir = TempDir::new("azproxy-fleet-sites");
    let ls = dir.path().join("bin/ls");
    std::fs::create_dir_all(dir.path().join("bin")).unwrap();
    std::fs::write(&ls, "#!/bin/sh\nif [ -e \"$HOME/closed\" ]; then exit 2; fi\nexec /bin/ls \"$@\"\n").unwrap();
    std::fs::set_permissions(&ls, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let instance = Instance::default().in_mode(Mode::User);
    let look = || {
        let path = format!("{}:/usr/bin:/bin", dir.path().join("bin").display());
        let out = std::process::Command::new("sh").arg("-c").arg(look_script(&instance).unwrap()).env("HOME", dir.path()).env("PATH", path).output().unwrap();
        Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() }
    };
    assert_eq!((look().code, parse_look(&look()).sites), (0, Vec::new()), "no folder yet");
    let room = room_in(&PathBuf::from(instance.root().replace("$HOME", &dir.path().display().to_string())));
    std::fs::create_dir_all(room.join("sites/wp.example.org")).unwrap();
    assert_eq!((look().code, parse_look(&look()).sites), (0, vec!["wp.example.org".to_string()]));
    std::fs::write(dir.path().join("closed"), "").unwrap();
    assert_eq!(crate::remote::script_failure(&look(), "looking").code, "sites-unread");
}

/// The folder of a server's network below `root`, and the link `now` to it.
#[cfg(unix)]
fn room_in(root: &Path) -> PathBuf {
    let name = format!("networks/{}.1", "5a".repeat(16));
    std::fs::create_dir_all(root.join(&name)).unwrap();
    std::os::unix::fs::symlink(&name, root.join("now")).unwrap();
    root.join(name)
}

/// A server that has a folder of azproxy, and a `now` that is missing or names something else: nobody can say which websites and which list are its own. RED when
/// that looks like a server without websites, or when a script goes where the link says.
#[test]
#[cfg(unix)]
fn a_server_that_does_not_say_which_network_it_is_in_is_not_an_empty_one() {
    let dir = TempDir::new("azproxy-fleet-now");
    let instance = Instance::default().in_mode(Mode::User);
    let root = PathBuf::from(instance.root().replace("$HOME", &dir.path().display().to_string()));
    let elsewhere = dir.path().join("elsewhere/sites/other.test");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(root.join("networks")).unwrap();
    let code = |script: String| {
        let out = std::process::Command::new("sh").arg("-c").arg(script).env("HOME", dir.path()).output().unwrap();
        let output = Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() };
        assert!(parse_look(&output).sites.is_empty());
        (output.code, crate::remote::script_failure(&output, "looking").code)
    };
    let odd = [String::new(), dir.path().join("elsewhere").display().to_string(), "networks/../../elsewhere".to_string(), format!("networks/{}", "5a".repeat(16)), format!("networks/{}.0", "5a".repeat(16)), format!("networks/{}.1\nx", "5a".repeat(16))];
    for name in odd {
        if !name.is_empty() {
            std::os::unix::fs::symlink(&name, root.join("now")).unwrap();
        }
        for script in [look_script(&instance).unwrap(), list_script(&instance)] {
            assert_eq!(code(script), (51, "now-unread".to_string()), "{name:?}");
        }
        let _ = std::fs::remove_file(root.join("now"));
    }
}

/// The folder with the server list, or the list in it, is closed to the user of the proxy. RED when that looks like a server without a network: a command would then
/// put it into a second one. `ls`, `head` and `sed` are stand-ins that fail as they do without the right to read.
#[test]
#[cfg(unix)]
fn a_server_list_that_cannot_be_read_is_not_a_server_without_a_network() {
    let dir = TempDir::new("azproxy-fleet-lists");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (tool, real) in [("ls", "/bin/ls"), ("head", "/usr/bin/head"), ("sed", "$REAL_SED")] {
        let text = format!("#!/bin/sh\nfor WORD in \"$@\"; do case \"$WORD\" in */network|*/network/*) if [ -e \"$HOME/closed-{tool}\" ]; then exit 2; fi;; esac; done\nexec {real} \"$@\"\n");
        std::fs::write(bin.join(tool), text).unwrap();
        std::fs::set_permissions(bin.join(tool), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let sed = ["/usr/bin/sed", "/bin/sed"].into_iter().find(|path| Path::new(path).exists()).unwrap();
    let instance = Instance::default().in_mode(Mode::User);
    let run = |script: String| {
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let out = std::process::Command::new("sh").arg("-c").arg(script).env("HOME", dir.path()).env("REAL_SED", sed).env("PATH", path).output().unwrap();
        Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() }
    };
    let (look, list) = (|| run(look_script(&instance).unwrap()), || run(list_script(&instance)));
    let folder = room_in(&PathBuf::from(instance.root().replace("$HOME", &dir.path().display().to_string()))).join("network");
    assert_eq!((look().code, parse_look(&look()).lists, list().code, texts_in(&list())), (0, Vec::new(), 0, Vec::new()), "no folder yet");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("main.txt"), "issued 7\nend\n").unwrap();
    assert_eq!((parse_look(&look()).lists, texts_in(&list())), (vec![("main".to_string(), 7)], vec![("main".to_string(), "issued 7\nend\n".to_string())]));
    let closed = |tool: &str, is_closed: bool| {
        let mark = dir.path().join(format!("closed-{tool}"));
        if is_closed { std::fs::write(mark, "").unwrap() } else { std::fs::remove_file(mark).unwrap() }
    };
    let code = |output: &Output| crate::remote::script_failure(output, "looking").code;
    closed("ls", true);
    assert_eq!((look().code, code(&look()), list().code, code(&list())), (50, "lists-unread".to_string(), 50, "lists-unread".to_string()), "the folder");
    closed("ls", false);
    closed("head", true);
    assert_eq!((list().code, code(&list())), (50, "lists-unread".to_string()), "the file");
    closed("head", false);
    closed("sed", true);
    assert_eq!((look().code, code(&look())), (50, "lists-unread".to_string()), "the file");
}

#[test]
#[cfg(unix)]
fn the_search_finds_the_proxies_and_not_their_watches() {
    let dir = TempDir::new("azproxy-fleet-units");
    let units = dir.path().join(".config/systemd/user");
    std::fs::create_dir_all(&units).unwrap();
    for instance in [Instance::default(), Instance::new(Some("shop")).unwrap()] {
        for unit in [instance.service(), instance.watch_service()] {
            std::fs::write(units.join(unit), "").unwrap();
        }
    }
    let out = std::process::Command::new("sh").arg("-c").arg(find_script()).env("HOME", dir.path()).output().unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    // the computer of the test may have services of the system
    let mut found: Vec<&str> = said.lines().filter(|line| line.starts_with("PROXY=user ")).collect();
    found.sort_unstable();
    assert_eq!(found, ["PROXY=user -", "PROXY=user shop"]);
}

#[test]
fn the_proxies_of_a_server_are_found_with_their_instance_and_mode() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let ssh = Scripted::new(7).answering(vec![output(0, "PROXY=system -\nPROXY=user shop\nPROXY=user BAD NAME\nAZCI=0.1.0+gabc\n", "")]);
    let address = Address { login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), host_key: ssh.key.fingerprint.clone() };
    let found = find(&ssh, &home, &address).unwrap();
    assert_eq!(found.proxies, [Instance::default(), Instance::new(Some("shop")).unwrap().in_mode(Mode::User)]);
    assert_eq!(found.azci.as_deref(), Some("0.1.0+gabc"));
}

fn public() -> Vec<u8> {
    azlin_sdt::keys::BridgeKey::generate(azlin_sdt::Suite::DEFAULT, &mut OsRng).unwrap().slot_public()
}

/// What a server says of itself: its key, whom it takes orders from, and its files with a server list, each with its name.
fn answer(bridge: &[u8], owner: &str, files: &[(&str, &str)]) -> String {
    let listed: String = files.iter().flat_map(|(name, text)| [format!("{LIST_MARK}{name}")].into_iter().chain(text.lines().map(str::to_string))).map(|line| format!("LISTED={line}\n")).collect();
    format!("VERSION=azproxy 0.2.0\nbind=127.0.0.1\nport=8080\nhttps-bind=0.0.0.0\nredirect-port=80\nBRIDGE_PUBLIC={}\nLINK_ID={}\nOWNER={owner}\n\n{listed}", azlin_sdt::text::hex(bridge), link(bridge))
}

/// The id of the server with this key on the links between servers.
fn link(bridge: &[u8]) -> azlin_mesh::Id {
    crate::fixtures::link_beside(&crate::records::fingerprint(bridge))
}

/// The list of the network `mesh` with these servers, by name: the name, the key and the address of each.
fn list_of(members: &[(&str, &[u8], &str)]) -> ServerList {
    let members = members.iter().map(|(name, bridge, address)| serverlist::Member { name: (*name).to_string(), id: crate::records::fingerprint(bridge), link: link(bridge), addresses: vec![address.parse().unwrap()], place: None, port: None }).collect();
    ServerList { network: "mesh".to_string(), origin: crate::fixtures::ORIGIN, serial: 4, issued: NOW, members }
}

fn address(ssh: &Scripted) -> Address {
    Address { login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), host_key: ssh.key.fingerprint.clone() }
}

#[test]
fn a_proxy_that_is_there_gets_its_name_and_networks_from_the_list_this_computer_signed() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let keys = home.control_keys(true).unwrap().keys;
    let (public, other) = (public(), public());
    let text = signed_list(&list_of(&[("vps1", &public, "203.0.113.10"), ("vps2", &other, "203.0.113.11")]), &keys);
    let mine = crate::records::public_text(&keys.verify_keys()).split_whitespace().collect::<Vec<_>>().join(" ");
    // The server has a damaged list beside it, before and after: the good one is read all the same.
    let ssh = Scripted::new(7).answering(vec![output(0, &answer(&public, &mine, &[("blog.txt", "torn\n"), ("mesh.txt", &text), ("shop.txt", "serial 9\n")]), "")]);
    let adopted = adopt(&ssh, &home, &address(&ssh), &Instance::default(), Some("web")).unwrap();
    assert_eq!((adopted.record.name.as_str(), adopted.record.port, adopted.owner), ("vps1", 8080, Owner::Mine));
    assert_eq!(home.record("vps1").unwrap().bridge_public, public);
    assert_eq!(adopted.networks.len(), 1);
    assert_eq!(adopted.networks[0].members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["vps1", "vps2"]);
    // another host key is refused before anything is read
    let wrong = Address { host_key: "SHA256:other".to_string(), login: "root@example.com".to_string(), ..address(&ssh) };
    assert_eq!(adopt(&Scripted::on("example.com", 22, 9), &home, &wrong, &Instance::default(), None).unwrap_err().code, "host-key-mismatch");
}

/// Finding 1 of the review of 22 December: a server put itself into a network of this computer with a list that nobody signed, or that
/// somebody else signed; from then on it got the pages, the records in DNS and the token of that network.
#[test]
fn a_server_joins_no_network_by_its_own_word() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let (real, evil) = (public(), public());
    let list = list_of(&[("evil", &evil, "198.51.100.66"), ("vps1", &real, "203.0.113.10")]);
    let theirs = Home::new(dir.path().join("other")).control_keys(true).unwrap().keys;
    let signed_by_them = signed_list(&list, &theirs);
    let adopted = |text: &str, file: &str| {
        let ssh = Scripted::new(7).answering(vec![output(0, &answer(&evil, "somebody else", &[(file, text)]), "")]);
        let adopted = adopt(&ssh, &home, &address(&ssh), &Instance::default(), Some("web")).unwrap();
        assert_eq!((adopted.record.name.as_str(), adopted.owner), ("web", Owner::Other));
        adopted.networks.len()
    };
    assert_eq!(adopted(&signed_by_them, "mesh.txt"), 0, "without a key here every signature is a stranger's");
    let mine = signed_list(&list, &home.control_keys(true).unwrap().keys);
    let elsewhere = mine.replace("198.51.100.66", "198.51.100.67");
    let without_signature = &mine[..mine.find("\nsig ").unwrap() + 1];
    assert_ne!(elsewhere, mine);
    for text in [signed_by_them.as_str(), &elsewhere, without_signature] {
        assert_eq!(adopted(text, "mesh.txt"), 0, "{text}");
    }
    assert_eq!(adopted(&mine, "blog.txt"), 0, "the list of one network is none of another");
}

/// Finding 1, second half: a server that says the public key of another proxy took its record over.
#[test]
fn the_word_of_a_server_moves_no_record() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let real = public();
    let first = Scripted::on("203.0.113.10", 22, 7).answering(vec![output(0, &answer(&real, "", &[]), "")]);
    let there = Address { login: "root@203.0.113.10".to_string(), ..address(&first) };
    adopt(&first, &home, &there, &Instance::default(), Some("vps1")).unwrap();
    for name in ["vps1", "web"] {
        let ssh = Scripted::new(7).answering(vec![output(0, &answer(&real, "", &[]), "")]);
        assert_eq!(adopt(&ssh, &home, &address(&ssh), &Instance::default(), Some(name)).unwrap_err().code, "other-address");
    }
    assert_eq!((home.record("vps1").unwrap().login.as_str(), home.names()), ("root@203.0.113.10", vec!["vps1".to_string()]));
    // the same server at the same address again is no other one
    let again = Scripted::on("203.0.113.10", 22, 7).answering(vec![output(0, &answer(&real, "", &[]), "")]);
    adopt(&again, &home, &there, &Instance::default(), Some("web")).unwrap();
}

/// Finding 7: "another hash" was "out of date", so an old release on a second computer put old programs on every server.
#[test]
fn a_server_that_is_ahead_of_the_release_is_not_out_of_date() {
    let new = release(&"a".repeat(64));
    let text = |version: &str, serial: &str| format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={}\nAZPROXY_VERSION=azproxy {version}\nSERIAL={serial}\n", "c".repeat(64));
    for (version, serial, expected) in [("0.2.0", "", Standing::Outdated), ("0.3.0", "", Standing::Outdated), ("0.3.0", "6", Standing::Outdated), ("0.3.0", "7", Standing::Outdated), ("0.3.0", "8", Standing::Newer), ("0.4.0", "", Standing::Newer), ("0.10.0", "x", Standing::Newer)] {
        let seen = said(&text(version, serial));
        assert_eq!((seen.standing(Part::Proxy, &new), seen.outdated(&new)), (expected, expected == Standing::Outdated), "{version} {serial}");
    }
}

/// Finding 7 of the review of 22 December: a member that joined was put at the end of the list, and a list that is out of order is one
/// that nothing reads: the network was gone for every command.
#[test]
fn servers_join_a_network_in_any_order_and_the_network_can_be_read() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let (one, two) = (public(), public());
    let list = list_of(&[("vps1", &one, "203.0.113.10"), ("vps2", &two, "203.0.113.11")]);
    let record = |name: &str, key: &[u8], host: &str| {
        let ssh = Scripted::on(host, 22, 7).answering(vec![output(0, &answer(key, "", &[]), "")]);
        adopt(&ssh, &home, &Address { login: format!("root@{host}"), ..address(&ssh) }, &Instance::default(), Some(name)).unwrap();
    };
    record("vps2", &two, "203.0.113.11");
    assert_eq!(join(&home, &list).unwrap().members, ["vps2"]);
    record("vps1", &one, "203.0.113.10");
    assert_eq!(join(&home, &list).unwrap().members, ["vps1", "vps2"]);
    assert_eq!(home.network("mesh").unwrap().members, ["vps1", "vps2"]);
    // a list out of order is not written, and a network that cannot be read is not taken for one that is not there
    let wrong = Network { name: "mesh".to_string(), epoch: 0, members: vec!["vps2".to_string(), "vps1".to_string()] };
    assert!(home.save_network(&wrong).is_err());
    std::fs::write(home.dir().join("networks/mesh"), wrong.to_text()).unwrap();
    assert!(join(&home, &list).is_err());
    assert_eq!(std::fs::read_to_string(home.dir().join("networks/mesh")).unwrap(), wrong.to_text(), "it is left for a person to look at");
}

/// A server that was away holds an old list. It brings back nobody whom this computer has taken out since.
#[test]
fn an_old_list_brings_back_no_member_that_was_taken_out() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    let keys = home.control_keys(true).unwrap().keys;
    let (one, two) = (public(), public());
    for (name, key, host) in [("vps1", &one, "203.0.113.10"), ("vps2", &two, "203.0.113.11")] {
        let ssh = Scripted::on(host, 22, 7).answering(vec![output(0, &answer(key, "", &[]), "")]);
        adopt(&ssh, &home, &Address { login: format!("root@{host}"), ..address(&ssh) }, &Instance::default(), Some(name)).unwrap();
    }
    let mut newer = list_of(&[("vps1", &one, "203.0.113.10")]);
    newer.serial = 5;
    keep_list(&home, &newer, &keys);
    let old = list_of(&[("vps1", &one, "203.0.113.10"), ("vps2", &two, "203.0.113.11")]);
    assert_eq!(join(&home, &old).unwrap().members, ["vps1"]);
}

/// Finding 4 of the second review: a server that was removed stayed in azproxy's network, got the next page with a key slot of its own,
/// and one that was set up again was refused for ever.
#[test]
fn a_server_that_leaves_is_in_no_network_and_may_come_back_with_a_new_key() {
    let dir = TempDir::new("azproxy-fleet");
    let home = Home::new(dir.path().join("home"));
    for (name, host, seed) in [("vps1", "203.0.113.10", 7), ("vps2", "203.0.113.11", 8)] {
        let ssh = Scripted::on(host, 22, seed).answering(vec![output(0, &answer(&public(), "", &[]), "")]);
        adopt(&ssh, &home, &Address { login: format!("root@{host}"), ..address(&ssh) }, &Instance::default(), Some(name)).unwrap();
    }
    home.save_network(&Network { name: "mesh".to_string(), epoch: 3, members: vec!["vps1".to_string(), "vps2".to_string()] }).unwrap();
    let nobody = Scripted::new(1);
    assert_eq!(leave(&nobody, &home, "vps2", NOW).unwrap(), Vec::<String>::new());
    let mesh = home.network("mesh").unwrap();
    assert_eq!((mesh.members, mesh.epoch, home.names()), (vec!["vps1".to_string()], 4, vec!["vps1".to_string()]), "the next page is sealed under a new key");
    assert!(nobody.scripts().is_empty(), "the server is not asked, and no list was ever signed here");
    // the servers answer again after the removal, and no other command names the one that is gone
    let (servers, owner) = crate::scripted::Servers::new(&["one", "three", "two"]);
    let renew = |server: &str| serverlist::renew(&servers, &owner, "main", server, |_: &str| Vec::new(), NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new());
    owner.save_network(&Network { name: "main".to_string(), epoch: 1, members: vec!["one".to_string(), "three".to_string(), "two".to_string()] }).unwrap();
    assert!(matches!(renew("one"), serverlist::Renewed::Signed(_)));
    for name in ["one", "three", "two"] {
        servers.silence(name, true);
    }
    assert_eq!(leave(&servers, &owner, "three", NOW).unwrap(), ["one", "two"], "nobody was told, and it can be let go of all the same");
    assert_eq!((owner.names(), owner.network("main").unwrap().members), (vec!["one".to_string(), "two".to_string()], vec!["one".to_string(), "two".to_string()]));
    for name in ["one", "three", "two"] {
        servers.silence(name, false);
    }
    assert!(matches!(renew("two"), serverlist::Renewed::Signed(done) if done.failed.is_empty() && done.list.members.len() == 2));
    assert_eq!(servers.held("one").unwrap(), (2, vec!["one".to_string(), "two".to_string()]));
    // the list of this computer is gone as well: nobody was told all the same
    servers.silence("one", true);
    std::fs::remove_file(owner.dir().join("lists/main.txt")).unwrap();
    assert_eq!(leave(&servers, &owner, "two", NOW).unwrap(), ["one"]);
    assert_eq!(serverlist::last_change(&owner, "main").unwrap(), serverlist::Change::HereOnly);
    servers.silence("one", false);
    assert!(matches!(renew("one"), serverlist::Renewed::Signed(done) if done.failed.is_empty()));
    assert_eq!((serverlist::last_change(&owner, "main").unwrap(), servers.held("one").unwrap().1), (serverlist::Change::OnServers, vec!["one".to_string()]));
    // the same address with another host key: it is confirmed like any new server, and vps1 keeps its key
    let again = Scripted::on("203.0.113.11", 22, 9).answering(vec![output(0, &answer(&public(), "", &[]), "")]);
    adopt(&again, &home, &Address { login: "root@203.0.113.11".to_string(), ..address(&again) }, &Instance::default(), Some("vps2")).unwrap();
    assert_eq!(azworkspace_core::ssh::pinned_fingerprints(&home.known_hosts(), "203.0.113.10", 22).unwrap().len(), 1);
    assert_eq!(leave(&nobody, &home, "nobody", NOW).unwrap_err().code, "unknown-proxy");
    // a host that another proxy of this computer uses keeps its key
    forget_host(&home, "203.0.113.10", 22).unwrap();
    assert_eq!(azworkspace_core::ssh::pinned_fingerprints(&home.known_hosts(), "203.0.113.10", 22).unwrap().len(), 1);
}

/// Reader's point 3 of 23 December: the sentence told the person to type the same command again, which would have asked nobody.
#[test]
fn servers_that_this_computer_has_no_login_for_are_named_with_what_to_do() {
    let (servers, first) = crate::scripted::Servers::new(&["one", "two"]);
    servers.found(&first, "main", &["one", "two"]);
    let second = servers.computer("second", &first, &["one"]);
    second.save_network(&Network { name: "main".to_string(), epoch: 1, members: vec!["one".to_string()] }).unwrap();
    assert_eq!(serverlist::publish_now(&servers, &second, "main").unwrap().others, ["two"]);
    assert_eq!(leave(&servers, &second, "one", NOW).unwrap(), ["two"], "two has no login here, so it was not told");
    let failure = serverlist::publish_now(&servers, &second, "main").unwrap_err();
    assert_eq!((failure.code.as_str(), serverlist::last_change(&second, "main").unwrap()), ("nobody-says", serverlist::Change::HereOnly));
    assert!(failure.message.contains("has no login for the servers") && failure.message.ends_with("Next: azproxy install USER@SERVER --name two --network main"), "{}", failure.message);
}

/// The last server of a network was taken out while it did not answer. Later it is told, and does not go on as a network of its own.
#[test]
fn a_removal_that_nobody_had_is_sent_again_to_the_server_that_left_too() {
    let (servers, home) = crate::scripted::Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    assert_eq!(serverlist::last_change(&home, "main").unwrap(), serverlist::Change::OnServers);
    serverlist::will_leave(&servers, &home, "main", &["one"]).unwrap();
    home.save_network(&Network { name: "main".to_string(), epoch: 1, members: Vec::new() }).unwrap();
    servers.silence("one", true);
    assert_eq!(serverlist::publish_now(&servers, &home, "main").unwrap_err().code, "nobody-says");
    assert_eq!((serverlist::last_change(&home, "main").unwrap(), serverlist::is_leaving(&home, "main", "one")), (serverlist::Change::HereOnly, true));
    servers.silence("one", false);
    assert!(serverlist::publish_now(&servers, &home, "main").unwrap().list.members.is_empty());
    assert_eq!((servers.held("one"), servers.joined("one")), (None, serverlist::Joined::NoNetwork));
    assert_eq!(serverlist::last_change(&home, "main").unwrap(), serverlist::Change::OnServers);
    // It is taken out while it is silent, and nobody else is there. Once this computer has no login for it, nobody is left to hear of it.
    for undelivered in ["", "one\n"] {
        serverlist::will_leave(&servers, &home, "main", &["one"]).unwrap();
        std::fs::write(home.dir().join("lists/main.undelivered"), undelivered).unwrap();
        assert_eq!(serverlist::last_change(&home, "main").unwrap(), serverlist::Change::HereOnly, "{undelivered:?}");
        let login = home.dir().join("proxies/one");
        std::fs::rename(&login, home.dir().join("one")).unwrap();
        assert_eq!(serverlist::last_change(&home, "main").unwrap(), serverlist::Change::OnServers, "{undelivered:?}");
        std::fs::rename(home.dir().join("one"), &login).unwrap();
    }
}

/// RED when a server that is in another network looks like one without a network: a command would then put it into a second one.
#[test]
fn a_server_says_which_network_it_is_in() {
    let (servers, home) = crate::scripted::Servers::new(&["one", "two"]);
    let owner = home.control_keys(false).unwrap().keys.verify_keys();
    let holds = |network: &str| read_list(&servers, &home, "one", network, &owner).unwrap();
    assert_eq!((network_on(&servers, &home, "one").unwrap(), holds("main")), (Named::NoNetwork, Holding::NoList));
    servers.found(&home, "main", &["one"]);
    assert_eq!(network_on(&servers, &home, "one").unwrap(), Named::In("main".to_string()));
    match holds("main") {
        Holding::List(known) => assert_eq!((known.list().serial, known.list().servers.len()), (1, 1)),
        other => panic!("{other:?}"),
    }
    assert_eq!(holds("blog"), Holding::Elsewhere("main".to_string()));
    assert_eq!(network_on(&servers, &home, "two").unwrap(), Named::NoNetwork);
    // A list that nobody can read is no server without a network.
    servers.loses_its_list("one");
    assert_eq!((network_on(&servers, &home, "one").unwrap(), holds("main")), (Named::NotReadable, Holding::Damaged));
    // One that was cut off in its last line, the signature, was not signed by another key.
    servers.found(&home, "shop", &["two"]);
    let file = serverlist::file(&servers.store("two"), "shop");
    let text = std::fs::read_to_string(&file).unwrap();
    let two_holds = |owner: &VerifyKeys| read_list(&servers, &home, "two", "shop", owner).unwrap();
    let other = crate::records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap().1.verify_keys();
    assert_eq!(two_holds(&other), Holding::OfAnotherKey);
    std::fs::write(&file, &text[..text.len() - 9]).unwrap();
    assert_eq!((two_holds(&owner), two_holds(&other)), (Holding::Damaged, Holding::Damaged));
    // A computer that has no key of the owner has signed no list.
    let guest = Home::new(home.dir().join("guest"));
    std::fs::create_dir_all(guest.dir()).unwrap();
    servers.tell(&guest, &["one"]);
    assert_eq!(network_on(&servers, &guest, "one").unwrap(), Named::NoNetwork);
    servers.silence("one", true);
    assert!(network_on(&servers, &home, "one").is_err(), "a server that does not answer is no answer");
}

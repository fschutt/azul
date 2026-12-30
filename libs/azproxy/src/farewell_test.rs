use std::{fs, os::unix::fs::PermissionsExt as _, process::Command};

use azul_storage::testing::TempDir;
use azworkspace_core::ssh::pin;

use azlin_sdt::network::Network;

use super::*;
use crate::{
    scripted::{output, Scripted},
};

fn record(name: &str, login: &str) -> ProxyRecord {
    ProxyRecord {
        name: name.to_string(),
        login: login.to_string(),
        ssh_port: 22,
        key: "/k".into(),
        bind: "127.0.0.1".to_string(),
        port: 8080,
        bridge_public: vec![4; 32], link: crate::fixtures::link(4),
        version: "azproxy_0.1.0".to_string(),
        object: None,
        drive: None,
        publisher: None,
        instance: None,
        peer_port: None, mode: crate::unit::Mode::System,
    }
}

fn home_with(names: &[(&str, &str)]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-farewell");
    let home = Home::new(dir.path().join("home"));
    for (name, login) in names {
        home.save_record(&record(name, login)).unwrap();
    }
    (dir, home)
}

fn pinned(home: &Home, ssh: &Scripted) {
    pin(&home.known_hosts(), &ssh.key).unwrap();
}

static HAS: &str = "HAS=unit\nHAS=runner-unit\nHAS=folder\nHAS=program\n";
static SITE: &str = r#"{"sites":[{"host":"shop.example.org","standing":"here","version":{"number":7,"bytes":2048,"files":1},"data":[{"name":"uploads","files":3,"bytes":4096,"others":1}],"replaced":{"files":0,"bytes":0,"others":0},"keys":["APP_KEY"],"passwords":["DB_PASSWORD"],"certificate":true,"visitors":false,"access":true,"earlier":[]}]}"#;

fn has() -> String {
    format!("{HAS}KEEP={SITE}\nLOOKED=yes\n")
}

/// The list of [`has`], as a person saw it.
fn agreed() -> Found {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let ssh = Scripted::new(1).answering(vec![output(0, &has(), "")]);
    pinned(&home, &ssh);
    look(&ssh, &home, "one").unwrap()
}

/// The scripts on a machine of their own: the paths of the system lie in a folder, and the programs that need root say what they were asked.
struct Machine {
    dir: TempDir,
}

static KEEPER: &str = r#"#!/bin/sh
[ "$1" = version ] && exit 0
[ "$1" = alert ] && { echo "azproxy $*" >> "@/asked"; exit 0; }
[ -e "@/fails" ] && { echo "azproxy: the disk is full" >&2; exit 74; }
TO=''; while [ $# -gt 0 ]; do if [ "$1" = --to ]; then TO="$2"; fi; shift; done
if [ -z "$TO" ]; then echo 'KEEP={"sites":[]}'; exit 0; fi
[ -e "@/fails-to-save" ] && { echo "azproxy: the disk is full" >&2; exit 74; }
mkdir -p "$TO/one"; cp "@/var/lib/azrun/mounts/shop.example.org/uploads/a.jpg" "$TO/one/"; echo "KEPT=$TO/one"
"#;

impl Machine {
    fn new() -> Machine {
        let machine = Machine { dir: TempDir::new("azproxy-machine") };
        for (path, text) in [
            ("var/lib/azproxy/keys/proxy.key", "k"), ("var/lib/azrun/mounts/shop.example.org/uploads/a.jpg", "picture"),
            ("etc/systemd/system/azproxy.service", "u"), ("etc/systemd/system/azproxy.service.prev", "u"), ("etc/systemd/system/azrun.service", "u"), ("etc/systemd/system/azproxy.service.d/azrun.conf", "d"),
            ("etc/azproxy/azproxy.conf", "c"), ("usr/local/bin/azproxy.prev", "p"), ("usr/local/bin/azproxy.serial", "1"), ("usr/local/bin/azrun", "p"), ("usr/local/lib/azrun/wasmer", "e"),
        ] {
            machine.write(path, text);
        }
        machine.write("etc/systemd/system/alert-azproxy.service.prev", "u");
        machine.write("etc/systemd/system/alert-azproxy.service", &crate::alert::unit_text("/var/lib/azproxy", &Instance::default()));
        let at = machine.root();
        machine.program("usr/local/bin/azproxy", &KEEPER.replace('@', &at));
        machine.program("tools/sudo", "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
        machine.program("tools/systemctl", &format!("#!/bin/sh\necho \"systemctl $*\" >> '{at}/asked'\ncase \"$1\" in is-active) echo active;; esac\n[ \"$1\" = disable ] && [ -e '{at}/no-stop' ] && exit 1\nexit 0\n"));
        machine.program("tools/runuser", "#!/bin/sh\nshift 3\nexec \"$@\"\n");
        for name in ["userdel", "groupdel", "chown"] {
            machine.program(&format!("tools/{name}"), &format!("#!/bin/sh\necho \"{name} $*\" >> '{at}/asked'\n[ {name} = userdel ] && rm -f '{at}/users/'\"$1\"\nexit 0\n"));
        }
        machine.program("tools/id", &format!("#!/bin/sh\ncase \"$1\" in -u) echo 0;; -un) echo nobody-here;; *) [ -e '{at}/users/'\"$1\" ];; esac\n"));
        machine.program("tools/getent", "#!/bin/sh\nexit 1\n");
        machine.write("users/azproxy", "");
        machine.write("users/azrun", "");
        machine
    }

    fn root(&self) -> String {
        self.dir.path().display().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn program(&self, path: &str, text: &str) {
        self.write(path, text);
        fs::set_permissions(self.dir.path().join(path), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn there(&self, path: &str) -> bool {
        self.dir.path().join(path).symlink_metadata().is_ok()
    }

    fn run(&self, script: &str) -> (i32, String, String) {
        let mut script = script.to_string();
        for top in ["/var/", "/etc/", "/usr/local/"] {
            script = script.replace(top, &format!("{}{top}", self.root()));
        }
        script = script.replace("find /tmp ", &format!("find {} ", self.root()));
        let path = format!("{}/tools:{}", self.root(), std::env::var("PATH").unwrap());
        let ran = Command::new("sh").arg("-c").arg(script).env("PATH", path).env("HOME", self.dir.path().join("home")).output().unwrap();
        (ran.status.code().unwrap_or(-1), String::from_utf8(ran.stdout).unwrap(), String::from_utf8(ran.stderr).unwrap())
    }

    fn asked(&self) -> String {
        fs::read_to_string(self.dir.path().join("asked")).unwrap_or_default()
    }
}

#[test]
fn a_look_names_every_part_and_changes_nothing() {
    let machine = Machine::new();
    let (code, said, err) = machine.run(&look_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    for part in Part::ALL {
        assert!(said.lines().any(|line| line == format!("HAS={}", part.word())), "{}: {said}", part.word());
    }
    assert!(said.contains("KEEP={\"sites\":[]}\n") && said.ends_with("LOOKED=yes\n"), "{said}");
    assert!(machine.asked().is_empty(), "{}", machine.asked());
}

#[test]
fn a_removal_leaves_the_kept_folder_and_nothing_else() {
    let machine = Machine::new();
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    assert!(said.contains(&format!("KEPT={}/var/backups/azproxy/one\n", machine.root())) && said.ends_with("GONE=yes\n") && !said.contains("STAYS="), "{said}{err}");
    assert_eq!(fs::read_to_string(machine.dir.path().join("var/backups/azproxy/one/a.jpg")).unwrap(), "picture");
    for path in ["var/lib/azproxy", "var/lib/azproxy.going", "var/lib/azrun", "var/lib/azrun.going", "etc/azproxy", "usr/local/lib/azrun"] {
        assert!(!machine.there(path), "{path}");
    }
    for folder in ["etc/systemd/system", "usr/local/bin"] {
        assert_eq!(fs::read_dir(machine.dir.path().join(folder)).unwrap().count(), 0, "{folder}");
    }
    let asked = machine.asked();
    assert!(asked.contains("userdel azproxy\n") && asked.contains("userdel azrun\n") && !asked.contains("start"), "{asked}");
    // A second one finds an empty server and is no error.
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!((code, said.as_str()), (0, "KEPT=\nGONE=yes\n"), "{err}");
}

#[test]
fn data_that_cannot_be_saved_and_a_service_that_does_not_stop_delete_nothing_and_start_the_services_again() {
    for (mark, code) in [("fails-to-save", 43), ("no-stop", 42), ("fails", 43)] {
        let machine = Machine::new();
        machine.write(mark, "");
        let (status, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
        assert_eq!(status, code, "{mark}: {said}{err}");
        for path in ["var/lib/azproxy/keys/proxy.key", "var/lib/azrun/mounts/shop.example.org/uploads/a.jpg", "etc/systemd/system/azproxy.service", "etc/systemd/system/azrun.service", "usr/local/bin/azproxy", "usr/local/lib/azrun/wasmer", "users/azproxy"] {
            assert!(machine.there(path), "{mark}: {path}");
        }
        let asked = machine.asked();
        let started = asked.contains("systemctl start azproxy.service") && asked.contains("systemctl start azrun.service") && asked.contains("systemctl enable azproxy.service");
        // With `fails` the services were still running.
        assert_eq!(started, mark != "fails", "{mark}: {asked}");
        assert!(!asked.contains("userdel"), "{asked}");
    }
}

#[test]
fn a_removal_that_was_cut_off_goes_on() {
    let machine = Machine::new();
    let from = machine.dir.path().join("var/lib/azproxy");
    fs::rename(&from, machine.dir.path().join("var/lib/azproxy.going")).unwrap();
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    assert!(!machine.there("var/lib/azproxy.going") && said.contains("/one\n"), "{said}");
}

#[test]
fn data_without_a_program_that_can_save_it_is_not_touched() {
    let machine = Machine::new();
    fs::remove_file(machine.dir.path().join("usr/local/bin/azproxy")).unwrap();
    for script in [look_script(&Instance::default()).unwrap(), remove_script(&Instance::default()).unwrap()] {
        let (code, _, err) = machine.run(&script);
        assert_eq!((code, err.contains("AZ-ERROR=no-program")), (44, true), "{err}");
    }
    assert!(machine.there("var/lib/azproxy/keys/proxy.key") && machine.asked().is_empty());
}

#[test]
fn a_folder_that_is_a_link_is_refused_and_what_it_leads_to_stays() {
    let machine = Machine::new();
    let (from, to) = (machine.dir.path().join("var/lib/azproxy"), machine.dir.path().join("elsewhere"));
    fs::rename(&from, &to).unwrap();
    std::os::unix::fs::symlink(&to, &from).unwrap();
    let (code, said, _) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert!(code != 0, "{said}");
    assert!(to.join("keys/proxy.key").is_file() && machine.asked().is_empty());
}

#[test]
fn the_programs_and_their_folder_stay_for_another_instance() {
    let machine = Machine::new();
    machine.write("etc/systemd/system/azproxy-two.service", "u");
    machine.write("etc/systemd/system/azrun-two.service", "u");
    machine.write("var/lib/azproxy-two/keys/proxy.key", "k");
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    assert!(said.contains("SHARED=program\nSHARED=runner-program\n") && !said.contains("STAYS="), "{said}");
    for path in ["usr/local/bin/azproxy", "usr/local/bin/azrun", "usr/local/lib/azrun/wasmer", "var/lib/azproxy-two/keys/proxy.key", "etc/systemd/system/azproxy-two.service"] {
        assert!(machine.there(path), "{path}");
    }
    assert!(!machine.there("var/lib/azproxy"));
}

#[test]
fn a_service_of_the_user_is_removed_in_his_home_without_root() {
    let instance = Instance::default().in_mode(Mode::User);
    for script in [look_script(&instance).unwrap(), remove_script(&instance).unwrap()] {
        assert!(!script.contains("/etc/") && !script.contains("sudo -n true"), "{script}");
    }
    let machine = Machine::new();
    machine.write("home/.local/share/azproxy/keys/proxy.key", "k");
    machine.write("home/.config/systemd/user/azproxy.service", "u");
    machine.write("home/.local/share/other/file", "mine");
    machine.program("home/.local/bin/azproxy", &KEEPER.replace('@', &machine.root()));
    let (code, said, err) = machine.run(&remove_script(&instance).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    assert!(said.contains("/home/azproxy-kept/one\n") && !said.contains("STAYS="), "{said}");
    assert!(!machine.there("home/.local/share/azproxy") && !machine.there("home/.local/bin/azproxy") && machine.there("home/.local/share/other/file"));
    assert!(machine.there("var/lib/azproxy/keys/proxy.key"), "the one of the system is another one");
}

#[test]
fn the_list_says_what_goes_and_what_is_kept() {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let ssh = Scripted::new(1).answering(vec![output(0, &has(), "")]);
    pinned(&home, &ssh);
    let found = look(&ssh, &home, "one").unwrap();
    let text = found.to_text();
    for part in ["no longer answered by u@example.org: shop.example.org", "the service azproxy.service", "the folder /var/lib/azproxy with the keys", "the certificate with its private key", "the passwords DB_PASSWORD", "Kept there in /var/backups/azproxy, for root alone", "uploads: ", "APP_KEY"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(home.names() == ["one"] && !found.is_empty());
}

#[test]
fn an_answer_with_a_gap_is_no_list() {
    for said in ["HAS=folder\n".to_string(), format!("{HAS}KEEP={{\"sites\":[{{\"host\":\"a\"}}]}}\nLOOKED=yes\n"), format!("{HAS}KEEP=\nLOOKED=yes\n"), format!("{HAS}DATA=yes\nLOOKED=yes\n")] {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, &said, "")]);
        pinned(&home, &ssh);
        assert_eq!(look(&ssh, &home, "one").unwrap_err().code, "list-damaged", "{said}");
    }
}

#[test]
fn a_proxy_that_is_gone_says_where_its_data_is_and_can_be_removed_again() {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let ssh = Scripted::new(1).answering(vec![output(0, &has(), ""), output(0, "KEPT=/var/backups/azproxy/x\nGONE=yes\n", ""), output(0, "LOOKED=yes\n", "")]);
    pinned(&home, &ssh);
    let gone = remove(&ssh, &home, "one", How::TakeAway, Some(&agreed()), 7).unwrap();
    assert_eq!((gone.kept.as_deref(), gone.gone.len()), (Some("/var/backups/azproxy/x"), 4));
    assert!(gone.to_text().contains("kept there: /var/backups/azproxy/x") && gone.record.as_ref().is_some_and(|path| path.is_file()), "{gone:?}");
    assert!(home.names().is_empty());
    // The record is out of the list, and the name still leads to the server.
    let again = remove(&ssh, &home, "one", How::TakeAway, Some(&agreed()), 8).unwrap();
    assert!(again.gone.is_empty() && again.record.is_none() && again.to_text().starts_with("u@example.org has nothing of azproxy\n"), "{again:?}");
    assert_eq!(ssh.scripts().len(), 3, "an empty server is only looked at");
    assert_eq!(remove(&ssh, &home, "nobody", How::TakeAway, Some(&agreed()), 8).unwrap_err().code, "unknown-proxy");
}

#[test]
fn a_part_that_stays_and_a_failure_keep_the_proxy_in_the_list() {
    let answers = [
        (output(0, "KEPT=/k/x\nSTAYS=folder\nGONE=yes\n", ""), "uninstall-left"),
        (output(0, "KEPT=/k/x\n", ""), "uninstall-left"),
        (output(43, "", "azproxy: the disk is full\nAZ-ERROR=keep\n"), "not-kept"),
        (output(44, "", "AZ-ERROR=no-program\n"), "no-program"),
        (output(41, "", "AZ-ERROR=no-sudo\n"), "no-sudo"),
        (output(42, "", "AZ-ERROR=stop\n"), "stop-failed"),
    ];
    for (answer, code) in answers {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, &has(), ""), answer]);
        pinned(&home, &ssh);
        let failure = remove(&ssh, &home, "one", How::TakeAway, Some(&agreed()), 7).unwrap_err();
        assert_eq!(failure.code, code, "{}", failure.message);
        assert!(code != "uninstall-left" || failure.message.contains("/k/x"), "{}", failure.message);
        assert_eq!(home.names(), ["one"]);
    }
}

#[test]
fn a_server_that_is_in_the_list_under_another_name_is_removed_by_that_name() {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    home.retire_record("one", 5).unwrap();
    home.save_record(&record("two", "root@example.org")).unwrap();
    let ssh = Scripted::new(1);
    let refused = look(&ssh, &home, "one").unwrap_err();
    assert_eq!(refused.code, "other-name");
    assert!(refused.message.contains("azproxy remove two") && ssh.scripts().is_empty(), "{}", refused.message);
}

#[test]
fn a_member_of_a_network_is_not_removed_and_forget_asks_no_server() {
    let (_dir, home) = home_with(&[("one", "u@example.org"), ("two", "u@two.example.org"), ("three", "u@three.example.org")]);
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    network.add("three").unwrap();
    home.save_network(&network).unwrap();
    let ssh = Scripted::new(1);
    pinned(&home, &ssh);
    assert_eq!(remove(&ssh, &home, "one", How::TakeAway, Some(&agreed()), 1).unwrap_err().code, "in-network");
    let forgotten = remove(&ssh, &home, "two", How::Forget, None, 1).unwrap();
    assert!(forgotten.to_text().contains("was not asked") && ssh.scripts().is_empty() && home.names() == ["one", "three"], "{forgotten:?}");
}

#[test]
fn a_server_that_is_alone_in_its_network_goes_in_one_step_and_the_next_one_joins_the_network_that_is_left() {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let mut network = Network::new("default").unwrap();
    network.add("one").unwrap();
    home.save_network(&network).unwrap();
    let _removed = remove(&Scripted::new(1), &home, "one", How::Forget, None, 1).unwrap();
    assert!(home.names().is_empty() && home.network("default").unwrap().members.is_empty());
    let install = crate::args::parse(crate::help::find("install").unwrap(), &["root@example.org".to_string()]).unwrap();
    assert_eq!(crate::mesh::Request::read(&install, &home).unwrap().or_default(&home, "two").unwrap().network.as_deref(), Some("default"));
}

#[test]
fn a_server_that_has_more_than_was_agreed_to_is_left_as_it_is() {
    for (now, may) in [(has().replace("4096", "9999"), true), (has().replace("APP_KEY", "OTHER"), false), (has().replace("shop.", "new."), false), (has().replace("HAS=unit\n", "HAS=unit\nHAS=user\n"), false)] {
        let (_dir, home) = home_with(&[("one", "u@example.org")]);
        let ssh = Scripted::new(1).answering(vec![output(0, &now, ""), output(0, "KEPT=/k/x\nGONE=yes\n", "")]);
        pinned(&home, &ssh);
        match remove(&ssh, &home, "one", How::TakeAway, Some(&agreed()), 7) {
            Ok(_) => assert!(may, "{now}"),
            Err(failure) => assert!(!may && failure.code == "changed-meanwhile" && ssh.scripts().len() == 1 && home.names() == ["one"], "{now}: {}", failure.message),
        }
    }
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let ssh = Scripted::new(1).answering(vec![output(0, &has(), "")]);
    pinned(&home, &ssh);
    assert_eq!(remove(&ssh, &home, "one", How::TakeAway, None, 7).unwrap_err().code, "changed-meanwhile", "nobody agreed to anything");
}

#[test]
fn what_an_earlier_removal_kept_is_named() {
    let (_dir, home) = home_with(&[("one", "u@example.org")]);
    let ssh = Scripted::new(1).answering(vec![output(0, "KEPT_BEFORE=/var/backups/azproxy\nLOOKED=yes\n", "")]);
    pinned(&home, &ssh);
    let found = look(&ssh, &home, "one").unwrap();
    assert!(found.is_empty() && found.to_text().contains("is still in /var/backups/azproxy"), "{}", found.to_text());
}

/// The watch runs as the user of the proxy and with its program: it ends first, or both would stay on the server.
#[test]
fn the_watch_says_goodbye_and_stops_before_the_proxy_does() {
    let machine = Machine::new();
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    let asked = machine.asked();
    let at = |line: &str| asked.lines().position(|asked| asked == line).unwrap_or_else(|| panic!("{line}: {asked}"));
    let goodbye = at(&format!("azproxy alert stop --root {}/var/lib/azproxy", machine.root()));
    // nothing that may take a second stands between the goodbye and the stop: systemd starts the watch again after that time
    assert_eq!((at("systemctl disable alert-azproxy.service"), at("systemctl stop alert-azproxy.service")), (goodbye - 1, goodbye + 1), "{asked}");
    let (watch, proxy) = (at("systemctl disable --now alert-azproxy.service"), at("systemctl disable --now azproxy.service"));
    assert!(goodbye < watch && watch < proxy && proxy < at("userdel azproxy"), "{asked}");
    assert!(!machine.there("etc/systemd/system/alert-azproxy.service") && !said.contains("SHARED="), "{said}");

    // a service that does not stop: the watch runs again as well
    let machine = Machine::new();
    machine.write("no-stop", "");
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 42, "{said}{err}");
    assert!(machine.there("etc/systemd/system/alert-azproxy.service") && machine.asked().contains("systemctl start alert-azproxy.service\n"), "{}", machine.asked());
}

/// An azproxy may be named "alert". Its service has another name than the watch of the default one, and stays.
#[test]
fn another_azproxy_that_is_named_alert_is_not_touched() {
    let machine = Machine::new();
    let other = Instance::new(Some("alert")).unwrap();
    machine.write("etc/systemd/system/azproxy-alert.service", &crate::unit::unit_text("/var/lib/azproxy-alert", &other).unwrap());
    let (code, said, err) = machine.run(&look_script(&Instance::default()).unwrap());
    assert!(code == 0 && said.contains("HAS=watch-unit\n") && said.contains("SHARED=program\n"), "{said}{err}");
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert!(code == 0 && said.contains("SHARED=program\n") && !said.contains("STAYS="), "{said}{err}");
    assert!(machine.there("etc/systemd/system/azproxy-alert.service") && machine.there("usr/local/bin/azproxy"), "{said}");
    assert!(!machine.there("etc/systemd/system/alert-azproxy.service") && !machine.asked().contains("azproxy-alert"), "{}", machine.asked());
}

/// A disk that is mounted at the folder of the apps cannot be renamed: it is emptied, and only then the programs and the users go.
#[test]
fn a_folder_that_is_a_disk_is_emptied_and_one_that_stays_keeps_the_programs() {
    let machine = Machine::new();
    machine.program("tools/mountpoint", "#!/bin/sh\ncase \"$2\" in */var/lib/azrun) exit 0;; esac\nexit 1\n");
    let (code, said, err) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert_eq!(code, 0, "{said}{err}");
    assert!(machine.there("var/lib/azrun") && !machine.there("var/lib/azrun/mounts") && !said.contains("STAYS=") && !machine.there("usr/local/bin/azproxy"), "{said}");
    let machine = Machine::new();
    machine.program("tools/mv", "#!/bin/sh\nexit 1\n");
    let (code, said, _) = machine.run(&remove_script(&Instance::default()).unwrap());
    assert!(code == 0 && said.contains("STAYS=folder") && said.contains("GONE=yes"), "{said}");
    assert!(machine.there("usr/local/bin/azproxy") && !machine.asked().contains("userdel"), "the next run needs both");
}

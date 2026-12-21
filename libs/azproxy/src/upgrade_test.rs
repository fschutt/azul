use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use azul_storage::testing::TempDir;

use super::*;

// ---- the order of a rollout ----

/// Servers in memory: what each answers to an update, a second look and the way back.
#[derive(Default)]
struct Memory {
    upgrades: BTreeMap<String, Outcome>,
    watched: BTreeMap<String, Why>,
    lost: Vec<String>,
    asked: Vec<String>,
}

impl Hands for Memory {
    fn upgrade(&mut self, name: &str) -> Result<Outcome, Failure> {
        self.asked.push(format!("upgrade {name}"));
        if self.lost.contains(&name.to_string()) {
            return Err(Failure::new(exit::TRY_LATER, "ssh-unreachable", "it did not answer"));
        }
        Ok(self.upgrades.get(name).cloned().unwrap_or(Outcome::Done(Vec::new())))
    }

    fn back(&mut self, name: &str) -> Result<Outcome, Failure> {
        self.asked.push(format!("back {name}"));
        Ok(Outcome::Done(Vec::new()))
    }

    fn watch(&mut self, name: &str) -> Result<Option<Why>, Failure> {
        self.asked.push(format!("watch {name}"));
        Ok(self.watched.get(name).cloned())
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

fn steps(done: &Rollout) -> Vec<(&str, &Step)> {
    done.servers.iter().map(|(name, step)| (name.as_str(), step)).collect()
}

#[test]
fn the_first_server_is_watched_before_the_others_follow() {
    let mut hands = Memory::default();
    let mut heard = Vec::new();
    let done = rollout(&mut hands, &names(&["a", "b", "c"]), &mut |name, step| heard.push(format!("{name} {step:?}")));
    assert!(done.complete());
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "upgrade c"]);
    assert_eq!(heard, ["a Updating", "a Watching", "a Updated", "b Updating", "b Updated", "c Updating", "c Updated"]);
}

#[test]
fn a_server_that_has_the_release_is_no_canary() {
    let mut hands = Memory { upgrades: [("a".to_string(), Outcome::Unchanged)].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b", "c"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "upgrade b", "watch b", "upgrade c"]);
    assert_eq!(steps(&done), [("a", &Step::Current), ("b", &Step::Updated), ("c", &Step::Updated)]);
}

#[test]
fn a_failure_ends_the_run_and_takes_every_changed_server_back() {
    let why = Why::Site("pages.test".to_string());
    let mut hands = Memory { upgrades: [("c".to_string(), Outcome::RolledBack { why: why.clone(), sites: Vec::new() })].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b", "c", "d"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "upgrade c", "back b", "back a"]);
    assert_eq!(steps(&done), [("a", &Step::TakenBack), ("b", &Step::TakenBack), ("c", &Step::RolledBack(why)), ("d", &Step::Skipped)]);
    assert!(!done.complete());
}

#[test]
fn a_canary_that_fails_its_second_look_goes_back_and_the_others_are_not_touched() {
    let why = Why::Service("azproxy.service".to_string());
    let mut hands = Memory { watched: [("a".to_string(), why.clone())].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "watch a", "back a"]);
    assert_eq!(steps(&done), [("a", &Step::RolledBack(why)), ("b", &Step::Skipped)]);
}

#[test]
fn a_server_that_cannot_be_reached_is_left_as_it_was() {
    let mut hands = Memory { lost: names(&["b"]), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "back a"]);
    assert_eq!(steps(&done), [("a", &Step::TakenBack), ("b", &Step::Failed("it did not answer".to_string()))]);
}

// ---- the script, run by a real shell on a tree of the test ----

/// A server in a folder: the programs are shell scripts, `systemctl` and `sleep` are stand-ins found first on the path.
struct Server {
    dir: TempDir,
    _socket: std::os::unix::net::UnixListener,
}

fn write(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A program that says `version`, prints the unit of its version, and answers a probe with the code that the file
/// `codes/<program that is installed>` holds.
fn fake(dir: &Path, name: &str, version: &str) -> String {
    format!(
        "#!/bin/sh\ncase \"$1\" in\n  version) echo '{name} {version}' ;;\n  print-unit) echo 'unit of {version}' ;;\n  probe) V=$(\"{bin}\" version); cat \"{dir}/codes/$V\" 2>/dev/null ;;\nesac\n",
        bin = dir.join("bin/azproxy").display(),
        dir = dir.display()
    )
}

impl Server {
    fn new() -> Server {
        let dir = TempDir::new("azproxy-upgrade");
        let at = dir.path();
        write(&at.join("bin/azproxy"), &fake(at, "azproxy", "0.2.0"));
        write(&at.join("bin/azrun"), &fake(at, "azrun", "0.1.0"));
        fs::write(at.join("unit"), "unit of 0.2.0\n").unwrap();
        fs::write(at.join("runit"), "unit of 0.1.0\n").unwrap();
        fs::write(at.join("conf"), "azproxy-config 1\nbind 127.0.0.1\nport 8080\n").unwrap();
        fs::create_dir_all(at.join("root/sites/pages.test")).unwrap();
        fs::create_dir_all(at.join("codes")).unwrap();
        // a service whose program says DOWN in its version is not active
        write(
            &at.join("path/systemctl"),
            &format!("#!/bin/sh\necho \"$*\" >> {d}/systemctl.log\ncase \"$1\" in\n  is-active) case \"$({d}/bin/azproxy version)$({d}/bin/azrun version)\" in *DOWN*) echo failed ;; *) echo active ;; esac ;;\n  show) echo 0 ;;\nesac\n", d = at.display()),
        );
        write(&at.join("path/sleep"), "#!/bin/sh\nexit 0\n");
        let socket = std::os::unix::net::UnixListener::bind(at.join("azrun.sock")).unwrap();
        let server = Server { _socket: socket, dir };
        server.answers("azproxy 0.2.0", "200");
        server
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// The code every site answers while azproxy is `program`.
    fn answers(&self, program: &str, code: &str) {
        fs::write(self.at("codes").join(program), format!("AZ-HTTP={code}\n")).unwrap();
    }

    fn send(&self, part: Part, version: &str) -> Sent {
        let text = fake(self.dir.path(), part.bin(), version);
        write(&self.at("stage").join(part.bin()), &text);
        Sent { part, sha256: hex(&Suite::V1.digest(&[text.as_bytes()])) }
    }

    fn run(&self, task: Task, sent: &[Sent]) -> Result<Outcome, Failure> {
        let text = script(task, &self.at("stage").display().to_string(), sent, &Instance::default()).unwrap();
        let line = crate::remote::privilege_line("azproxy");
        assert!(text.contains(&line));
        let mut text = text.replacen(&line, &format!("SUDO=''\nAS=''\nPATH={}:$PATH\n", self.at("path").display()), 1);
        for (name, file) in [("BIN", "bin/azproxy"), ("RBIN", "bin/azrun"), ("UNIT", "unit"), ("RUNIT", "runit"), ("CONF", "conf"), ("ROOT", "root"), ("SOCKET", "azrun.sock")] {
            let lines: Vec<String> = text.lines().map(|line| if line.starts_with(&format!("{name}=")) { format!("{name}={}", self.at(file).display()) } else { line.to_string() }).collect();
            text = lines.join("\n") + "\n";
        }
        let ran = crate::shells::run(&text);
        assert!(!self.at("stage").exists(), "the stage folder is gone: {}", ran.stderr);
        outcome_of(&Output { code: ran.status, stdout: ran.stdout, stderr: ran.stderr, ..Output::default() })
    }

    fn version(&self, name: &str) -> String {
        let said = std::process::Command::new(self.at(name)).arg("version").output().unwrap();
        String::from_utf8(said.stdout).unwrap().trim().to_string()
    }

    fn unit(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap().trim().to_string()
    }
}

fn site(before: u16, after: u16) -> Vec<SiteCheck> {
    vec![SiteCheck { site: "pages.test".to_string(), before, after }]
}

#[test]
fn both_programs_and_their_units_are_replaced_and_kept() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")];
    assert_eq!(server.run(Task::Upgrade, &sent).unwrap(), Outcome::Done(site(200, 200)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.3.0", "azrun 0.3.0"));
    assert_eq!((server.version("bin/azproxy.prev").as_str(), server.version("bin/azrun.prev").as_str()), ("azproxy 0.2.0", "azrun 0.1.0"));
    assert_eq!((server.unit("unit").as_str(), server.unit("unit.prev").as_str()), ("unit of 0.3.0", "unit of 0.2.0"));
    let log = fs::read_to_string(server.at("systemctl.log")).unwrap();
    assert!(log.contains("restart azrun.service") && log.contains("restart azproxy.service"), "{log}");
}

#[test]
fn a_rollback_starts_the_kept_programs_and_a_second_one_has_nothing_to_start() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    assert_eq!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(site(200, 200)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.unit("unit").as_str()), ("azproxy 0.2.0", "unit of 0.2.0"));
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "nothing-kept");
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
    assert!(!server.at("unit.prev").exists());
}

#[test]
fn a_service_that_does_not_come_up_brings_the_old_program_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0-DOWN", "200");
    let done = server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0-DOWN")]).unwrap();
    assert!(matches!(&done, Outcome::RolledBack { why: Why::Service(name), .. } if name == "azrun.service" || name == "azproxy.service"), "{done:?}");
    assert_eq!((server.version("bin/azproxy").as_str(), server.unit("unit").as_str()), ("azproxy 0.2.0", "unit of 0.2.0"));
    assert!(!server.at("bin/azproxy.prev").exists(), "a program that failed is not kept");
}

#[test]
fn a_site_that_stops_answering_brings_the_old_programs_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "502");
    let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")];
    assert_eq!(server.run(Task::Upgrade, &sent).unwrap(), Outcome::RolledBack { why: Why::Site("pages.test".to_string()), sites: site(200, 502) });
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.2.0", "azrun 0.1.0"));
}

#[test]
fn a_site_that_the_new_program_does_not_know_counts_as_gone() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "421");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::RolledBack { why: Why::Site(_), .. }));
    // a site that asks for a password goes on asking
    let server = Server::new();
    server.answers("azproxy 0.2.0", "401");
    server.answers("azproxy 0.3.0", "403");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(_)));
}

#[test]
fn a_program_that_cannot_ask_the_running_proxy_changes_nothing() {
    let server = Server::new();
    fs::remove_file(server.at("codes/azproxy 0.2.0")).unwrap();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap_err().code, "probe");
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
}

#[test]
fn a_site_that_was_down_before_does_not_stop_an_update() {
    let server = Server::new();
    server.answers("azproxy 0.2.0", "503");
    server.answers("azproxy 0.3.0", "503");
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(site(503, 503)));
}

#[test]
fn a_program_that_arrived_damaged_changes_nothing() {
    let server = Server::new();
    let mut sent = server.send(Part::Proxy, "0.3.0");
    sent.sha256 = "0".repeat(64);
    assert_eq!(server.run(Task::Upgrade, &[sent]).unwrap_err().code, "checksum");
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
    assert!(!server.at("systemctl.log").exists() || !fs::read_to_string(server.at("systemctl.log")).unwrap().contains("restart"));
}

#[test]
fn the_same_program_again_changes_nothing_and_nothing_kept_is_said() {
    let server = Server::new();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.2.0")]).unwrap(), Outcome::Unchanged);
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "nothing-kept");
}

#[test]
fn the_folder_of_the_proxy_never_changes_its_owner() {
    // the runner reads the versions through its group: a chown of the folder takes the sites of the kind wasix down
    for task in [Task::Upgrade, Task::Back] {
        assert!(!script(task, "/tmp/x", &[], &Instance::default()).unwrap().contains("chown"));
    }
}

#[test]
fn the_second_look_names_the_site_that_is_silent() {
    let instance = Instance::new(Some("shop")).unwrap().in_mode(Mode::User);
    let text = watch_script(&instance);
    assert!(text.contains("systemctl --user is-active azproxy-shop.service") && text.contains("--site \"$S\""), "{text}");
}

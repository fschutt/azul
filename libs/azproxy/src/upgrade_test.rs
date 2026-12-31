use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{sig_keygen, sign},
    Policy,
};
use azul_storage::testing::TempDir;
use azworkspace_core::words::Words;

use super::*;
use crate::{
    home::ProxyRecord,
    scripted::{output, Scripted},
    server_program::DOMAIN,
};

// ---- the order of a rollout ----

/// Servers in memory: what each answers to an update, a second look and the way back.
#[derive(Default)]
struct Memory {
    upgrades: BTreeMap<String, Outcome>,
    watched: BTreeMap<String, Why>,
    backs: BTreeMap<String, Result<Outcome, Failure>>,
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
        self.backs.remove(name).unwrap_or(Ok(Outcome::Done(Vec::new())))
    }

    fn watch(&mut self, name: &str, _sites: &[SiteCheck]) -> Result<Option<Why>, Failure> {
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
fn every_server_is_watched_before_the_next_one_follows() {
    let mut hands = Memory::default();
    let mut heard = Vec::new();
    let done = rollout(&mut hands, &names(&["a", "b", "c"]), &mut |name, step| heard.push(format!("{name} {step:?}")));
    assert!(done.complete());
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "watch b", "upgrade c", "watch c"]);
    assert_eq!(heard, ["a Updating", "a Watching", "a Updated", "b Updating", "b Watching", "b Updated", "c Updating", "c Watching", "c Updated"]);
}

#[test]
fn a_server_that_has_the_release_is_no_canary() {
    let mut hands = Memory { upgrades: [("a".to_string(), Outcome::Unchanged)].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b", "c"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "upgrade b", "watch b", "upgrade c", "watch c"]);
    assert_eq!(steps(&done), [("a", &Step::Current), ("b", &Step::Updated), ("c", &Step::Updated)]);
}

#[test]
fn a_failure_ends_the_run_and_takes_every_changed_server_back() {
    let why = Why::Site("pages.test".to_string());
    let mut hands = Memory { upgrades: [("c".to_string(), Outcome::RolledBack { why: why.clone(), sites: Vec::new() })].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b", "c", "d"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "watch b", "upgrade c", "back b", "back a"]);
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

/// Finding 4 of the review of 22 December: a server whose end is not known was called "not changed" and kept the new programs while
/// the others were taken back.
#[test]
fn a_server_whose_end_is_not_known_counts_as_changed_and_is_taken_back() {
    let unknown = || Outcome::Unknown { why: "the connection was lost".to_string() };
    let mut hands = Memory { upgrades: [("b".to_string(), unknown())].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b", "c"]), &mut |_, _| {});
    assert_eq!(hands.asked, ["upgrade a", "watch a", "upgrade b", "back b", "back a"]);
    assert_eq!(steps(&done), [("a", &Step::TakenBack), ("b", &Step::RolledBack(Why::Other("the connection was lost".to_string()))), ("c", &Step::Skipped)]);
    // and when it cannot be taken back either, nobody says that it runs anything
    let gone = Failure::new(exit::TRY_LATER, "ssh-unreachable", "it does not answer");
    let mut hands = Memory { upgrades: [("a".to_string(), unknown())].into(), backs: [("a".to_string(), Err(gone))].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b"]), &mut |_, _| {});
    assert_eq!(steps(&done), [("a", &Step::Unknown("the connection was lost; it does not answer".to_string())), ("b", &Step::Skipped)]);
    assert!(!done.complete());
}

/// A way back that did not work is never called one.
#[test]
fn a_server_that_keeps_nothing_or_starts_nothing_is_not_taken_back() {
    let why = Why::Service("azproxy.service".to_string());
    for (back, expected) in [
        (Err(Failure::new(exit::REFUSED, "nothing-kept", "it keeps nothing")), Step::Unknown("the new programs still run: it keeps nothing".to_string())),
        (Ok(Outcome::Broken { why: why.clone() }), Step::Broken(why.clone())),
        (Ok(Outcome::Unchanged), Step::Unknown("the way back changed nothing".to_string())),
    ] {
        let mut hands = Memory { upgrades: [("b".to_string(), Outcome::RolledBack { why: why.clone(), sites: Vec::new() })].into(), backs: [("a".to_string(), back)].into(), ..Memory::default() };
        let done = rollout(&mut hands, &names(&["a", "b"]), &mut |_, _| {});
        assert_eq!(steps(&done), [("a", &expected), ("b", &Step::RolledBack(why.clone()))]);
    }
}

/// Finding 10: a server the release has nothing for is not "up to date", and it does not hold up the others.
#[test]
fn a_server_without_a_program_in_the_release_is_no_success_and_stops_nobody() {
    let mut hands = Memory { upgrades: [("a".to_string(), Outcome::NoProgram)].into(), ..Memory::default() };
    let done = rollout(&mut hands, &names(&["a", "b"]), &mut |_, _| {});
    assert_eq!(steps(&done), [("a", &Step::NoProgram), ("b", &Step::Updated)]);
    assert!(!done.complete());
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

/// A program that says `version`, prints the unit of its version, and answers a probe with what the file `codes/<program that is
/// installed>` holds, over HTTPS with `tls/<program that is installed>`. A version with a word in capitals is a program with a fault:
/// `NOUNIT` prints no unit, `MUTE` cannot ask.
fn fake(dir: &Path, name: &str, version: &str) -> String {
    format!(
        "#!/bin/sh\ncase \"$1\" in\n  version | --version) echo '{name} {version}' ;;\n  print-unit) case '{version}' in *NOUNIT*) exit 1 ;; esac; echo 'unit of {version}' ;;\n  alert) [ \"$2 $3\" = 'unit --root' ] || exit 64; case '{version}' in *NOWATCH*) exit 64 ;; esac; echo 'watch of {version}' ;;\n  probe) case '{version}' in *MUTE*) exit 75 ;; esac; V=$(\"{bin}\" version); D=$(cat \"{dir}/deaf/$V\" 2>/dev/null || echo 0); if [ \"$D\" -gt 0 ]; then echo $((D - 1)) > \"{dir}/deaf/$V\"; exit 1; fi; case \" $* \" in *' --tls '*) cat \"{dir}/tls/$V\" 2>/dev/null ;; *) N=$(cat \"{dir}/starts/$V\" 2>/dev/null || echo 0); if [ \"$N\" -gt 0 ]; then case \" $* \" in *' --site '*) echo $((N - 1)) > \"{dir}/starts/$V\" ;; esac; echo AZ-HTTP=503; else cat \"{dir}/codes/$V\" 2>/dev/null; fi ;; esac ;;\nesac\n",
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
        write(&at.join("bin/wasmer"), &fake(at, "wasmer", "7.0.0"));
        fs::create_dir_all(at.join("tools")).unwrap();
        fs::write(at.join("unit"), "unit of 0.2.0\n").unwrap();
        fs::write(at.join("runit"), "unit of 0.1.0\n").unwrap();
        fs::write(at.join("conf"), "azproxy-config 1\nbind 127.0.0.1\nport 8080\n").unwrap();
        fs::create_dir_all(at.join(format!("root/networks/{}.1/sites/pages.test", "5a".repeat(16)))).unwrap();
        fs::create_dir_all(at.join("codes")).unwrap();
        fs::create_dir_all(at.join("tls")).unwrap();
        fs::create_dir_all(at.join("starts")).unwrap();
        fs::create_dir_all(at.join("deaf")).unwrap();
        // a service whose program (of the runner: or its engine) says DOWN in its version is not active; the file `stopped` is a service that somebody stopped
        write(
            &at.join("path/systemctl"),
            &format!("#!/bin/sh\necho \"$*\" >> {d}/systemctl.log\ncase \"$1\" in\n  is-active) if [ -e {d}/stopped ] || [ -e \"{d}/stopped-$2\" ]; then echo inactive; exit 3; fi; case \"$({d}/bin/azproxy version)$({d}/bin/azrun version)$({d}/bin/wasmer version)\" in *DOWN*) echo failed ;; *) echo active ;; esac ;;\n  show) echo 0 ;;\nesac\n", d = at.display()),
        );
        write(&at.join("path/sleep"), "#!/bin/sh\nexit 0\n");
        // the clock goes ten seconds on with every look, because `sleep` takes no time
        write(&at.join("path/date"), &format!("#!/bin/sh\nN=$(($(cat {d}/clock 2>/dev/null || echo 0) + 10)); echo $N > {d}/clock; echo $N\n", d = at.display()));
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

    /// The app of the site answers 503 to this many requests while azproxy is `program`: it starts.
    fn starts_for(&self, program: &str, requests: u32) {
        fs::write(self.at("starts").join(program), requests.to_string()).unwrap();
    }

    /// While azproxy is `program` nobody listens yet when it is asked so many times.
    fn listens_after(&self, program: &str, questions: u32) {
        fs::write(self.at("deaf").join(program), questions.to_string()).unwrap();
    }

    /// While azproxy is `program` it takes connections and answers none.
    fn hangs(&self, program: &str) {
        fs::remove_file(self.at("codes").join(program)).unwrap();
    }

    /// The proxy has an HTTPS listener, and shows this kind of certificate while azproxy is `program`.
    fn shows(&self, program: &str, kind: &str) {
        fs::write(self.at("conf"), "azproxy-config 1\nbind 127.0.0.1\nport 8080\nhttps-bind 0.0.0.0\nhttps-port 443\n").unwrap();
        fs::write(self.at("tls").join(program), format!("AZ-TLS={kind}\n")).unwrap();
    }

    /// Every file of the programs with its text, to see that nothing changed and nothing was left behind.
    fn files(&self) -> BTreeMap<String, String> {
        let mut all = BTreeMap::new();
        for dir in [self.dir.path().to_path_buf(), self.at("bin")] {
            for entry in fs::read_dir(&dir).unwrap().flatten().filter(|entry| entry.path().is_file()) {
                all.insert(entry.file_name().into_string().unwrap(), fs::read_to_string(entry.path()).unwrap());
            }
        }
        for of_the_test in ["systemctl.log", "clock"] {
            all.remove(of_the_test);
        }
        all
    }

    fn send(&self, part: Part, version: &str) -> Sent {
        let text = fake(self.dir.path(), part.bin(), version);
        write(&self.at("stage").join(part.bin()), &text);
        Sent { part, sha256: hex(&Suite::V1.digest(&[text.as_bytes()])) }
    }

    fn run(&self, task: Task, sent: &[Sent]) -> Result<Outcome, Failure> {
        self.run_release(task, sent, 7)
    }

    /// The same, for a release of this serial.
    fn run_release(&self, task: Task, sent: &[Sent], serial: u128) -> Result<Outcome, Failure> {
        self.run_only(task, sent, serial, &[])
    }

    /// The same, for a way back that is only for these programs.
    fn run_only(&self, task: Task, sent: &[Sent], serial: u128, only: &[String]) -> Result<Outcome, Failure> {
        fs::create_dir_all(self.at("stage")).unwrap();
        let ran = self.shell(task, sent, serial, only);
        // the answer waits for a client whose connection was lost, and nothing else is left in the folder
        let mut left: Vec<String> = fs::read_dir(self.at("stage")).unwrap().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["began", "ended"], "{}", ran.stderr);
        assert_eq!(fs::read_to_string(self.at("stage/ended")).unwrap(), format!("{}AZ-EXIT={}\n", ran.stdout, ran.status));
        fs::remove_dir_all(self.at("stage")).unwrap();
        outcome_of(&Output { code: ran.status, stdout: ran.stdout, stderr: ran.stderr, ..Output::default() })
    }

    /// What a shell makes of the script.
    fn shell(&self, task: Task, sent: &[Sent], serial: u128, only: &[String]) -> crate::shells::Ran {
        let text = script(task, &self.at("stage").display().to_string(), sent, serial, only, &Instance::default()).unwrap();
        let line = crate::remote::privilege_line("azproxy");
        assert!(text.contains(&line));
        let of_the_runner = runner_as("azrun");
        assert!(text.contains(&of_the_runner));
        let mut text = text.replacen(&line, &format!("SUDO=''\nAS=''\nPATH={}:$PATH\n", self.at("path").display()), 1).replacen(&of_the_runner, "RAS=''\n", 1);
        for (name, file) in [("BIN", "bin/azproxy"), ("RBIN", "bin/azrun"), ("UNIT", "unit"), ("WUNIT", "wunit"), ("RUNIT", "runit"), ("CONF", "conf"), ("ROOT", "root"), ("SOCKET", "azrun.sock"), ("ENGINE", "bin/wasmer"), ("TOOLS", "tools")] {
            let lines: Vec<String> = text.lines().map(|line| if line.starts_with(&format!("{name}=")) { format!("{name}={}", self.at(file).display()) } else { line.to_string() }).collect();
            text = lines.join("\n") + "\n";
        }
        crate::shells::run(&text)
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

/// On the test servers of 22 December the new program needed 13 seconds until it listened, because the disk was busy, and was asked once.
#[test]
fn a_program_that_listens_late_is_kept_and_one_that_never_does_is_taken_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.listens_after("azproxy 0.3.0", 6);
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(site(200, 200)));
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.3.0");
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.listens_after("azproxy 0.3.0", 1000);
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::RolledBack { why: Why::Service(name), .. } if name == "azproxy.service"));
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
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
    let before = server.files();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0-MUTE")]).unwrap_err().code, "probe");
    assert_eq!(server.files(), before);
}

// ---- the findings of the review of 22 December (landing/ws-golive-3-49fcfca250-sec.md) ----

/// Finding 2: the way back refused to run in the very case it is made for.
#[test]
fn a_new_program_that_hangs_is_taken_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    server.hangs("azproxy 0.3.0");
    assert_eq!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(site(0, 200)));
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
}

/// Finding 2, the other half: a proxy that hangs is a reason to update it.
#[test]
fn an_update_repairs_a_proxy_that_hangs() {
    let server = Server::new();
    server.hangs("azproxy 0.2.0");
    server.answers("azproxy 0.3.0", "200");
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(site(0, 200)));
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.3.0");
}

/// Finding 3: a rollback started an azrun that was two releases old.
#[test]
fn a_rollback_starts_the_pair_that_ran_before_the_last_update() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.answers("azproxy 0.4.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")]).unwrap();
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.4.0")]).unwrap();
    assert!(!server.at("bin/azrun.prev").exists() && !server.at("runit.prev").exists(), "what the last update left alone keeps nothing");
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.3.0", "azrun 0.3.0"));
    // the same after an update that failed: nothing of an earlier release is offered
    server.answers("azproxy 0.5.0", "502");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.5.0")]).unwrap(), Outcome::RolledBack { .. }));
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "nothing-kept");
}

/// A script that arrives after its client gave up finds no folder. It did nothing, as the client said: also a rollback, which needs no
/// program and would find all it needs.
#[test]
fn a_script_that_comes_too_late_does_nothing() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    let before = server.files();
    let ran = server.shell(Task::Back, &[], 7, &[]);
    assert_eq!((ran.status, ran.stderr.as_str()), (52, "AZ-ERROR=late\n"));
    assert_eq!(server.files(), before);
    assert!(!server.at("stage").exists());
}

/// Finding 6: the program belongs to all the proxies of a server, its kept file to none of them.
#[test]
fn a_program_that_two_proxies_share_is_not_changed() {
    let server = Server::new();
    for unit in ["azproxy.service", "azproxy-shop.service"] {
        fs::write(server.at(unit), "").unwrap();
    }
    let before = server.files();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap_err().code, "shared-program");
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "shared-program");
    assert_eq!(server.files(), before);
}

/// The unit of the watch lies beside the one of the proxy. It is no second proxy that shares the program.
#[test]
fn a_server_with_the_watch_on_is_updated_and_goes_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    for unit in [Instance::default().service(), Instance::default().watch_service()] {
        fs::write(server.at(&unit), "").unwrap();
    }
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(site(200, 200)));
    assert_eq!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(site(200, 200)));
}

#[test]
fn the_unit_of_the_watch_comes_with_the_program_and_goes_back_with_it() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.answers("azproxy 0.4.0-NOWATCH", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    assert!(!server.at("wunit").exists(), "the watch is off");
    server.run(Task::Back, &[]).unwrap();
    fs::write(server.at("wunit"), "watch of 0.2.0\n").unwrap();
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    assert_eq!(server.unit("wunit"), "watch of 0.3.0");
    server.run(Task::Back, &[]).unwrap();
    assert_eq!(server.unit("wunit"), "watch of 0.2.0");
    // a release whose program does not print it
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.4.0-NOWATCH")]).unwrap();
    assert_eq!((server.version("bin/azproxy").as_str(), server.unit("wunit").as_str()), ("azproxy 0.4.0-NOWATCH", "watch of 0.2.0"));
}

/// The update brought a new unit of the watch, and then somebody switched the watch off. Its unit stays away, and all the others go back: the runner and its
/// engine come behind it in the list.
#[test]
fn a_way_back_with_the_watch_off_brings_every_other_program_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    fs::write(server.at("wunit"), "watch of 0.2.0\n").unwrap();
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0"), server.send(Part::Engine, "7.6.0")]).unwrap();
    // `alert off` of an azproxy that left the kept unit there
    fs::remove_file(server.at("wunit")).unwrap();
    assert_eq!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(site(200, 200)));
    let programs = ["bin/azproxy", "bin/azrun", "bin/wasmer"].map(|name| server.version(name));
    assert_eq!(programs, ["azproxy 0.2.0", "azrun 0.1.0", "wasmer 7.0.0"]);
    assert_eq!((server.unit("unit").as_str(), server.unit("runit").as_str()), ("unit of 0.2.0", "unit of 0.1.0"));
    assert!(!server.at("wunit").exists() && !server.at("wunit.prev").exists());
}

/// Nobody says that a server went back when one file of it did not: the kept ones are still there for the next try.
#[test]
fn a_way_back_that_cannot_keep_what_runs_changes_nothing() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")]).unwrap();
    let before = server.files();
    // neither a second name nor a copy of the runner can be made
    for tool in ["ln", "cp"] {
        write(&server.at("path").join(tool), &format!("#!/bin/sh\ncase \"$*\" in *azrun.other) exit 1 ;; esac\nexec /bin/{tool} \"$@\"\n"));
    }
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "disk");
    assert_eq!(server.files(), before);
    for tool in ["ln", "cp"] {
        fs::remove_file(server.at("path").join(tool)).unwrap();
    }
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.2.0", "azrun 0.1.0"));
}

/// The programs change places one after the other. When one of them cannot, the ones before it go back, and only then it is said that nothing was changed.
#[test]
fn an_update_that_cannot_put_one_program_in_place_changes_nothing() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    let before = server.files();
    write(&server.at("path/mv"), "#!/bin/sh\ncase \"$*\" in *azrun.new*) exit 1 ;; esac\nexec /bin/mv \"$@\"\n");
    let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")];
    assert_eq!(server.run(Task::Upgrade, &sent).unwrap_err().code, "disk");
    assert_eq!(server.files(), before);
}

/// The programs go back one after the other. When one of them cannot, the ones before it take their newer place again at once: the server is of one release, the
/// kept programs are the older ones as before, and the next try brings all of them back.
#[test]
fn a_way_back_that_stops_in_the_middle_changes_nothing_and_the_next_one_is_whole() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    fs::write(server.at("wunit"), "watch of 0.2.0\n").unwrap();
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")]).unwrap();
    let before = server.files();
    write(&server.at("path/mv"), "#!/bin/sh\ncase \"$*\" in *azrun.prev*) exit 1 ;; esac\nexec /bin/mv \"$@\"\n");
    assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "disk");
    assert_eq!(server.files(), before);
    fs::remove_file(server.at("path/mv")).unwrap();
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.2.0", "azrun 0.1.0"));
    assert_eq!((server.unit("unit").as_str(), server.unit("wunit").as_str(), server.unit("runit").as_str()), ("unit of 0.2.0", "watch of 0.2.0", "unit of 0.1.0"));
}

/// A file that can go neither way leaves two releases on the server. That is said, no program is thrown away, and the next try ends it.
#[test]
fn a_way_back_that_stops_halfway_through_a_file_is_not_called_done() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")]).unwrap();
    write(&server.at("path/mv"), "#!/bin/sh\ncase \"$*\" in *azproxy.other*) exit 1 ;; esac\nexec /bin/mv \"$@\"\n");
    let Outcome::Broken { why } = server.run(Task::Back, &[]).unwrap() else { panic!("two releases are on the server") };
    assert_eq!(Step::Broken(why).text(), "LOOK AT IT, its programs may be of two releases: some files could not be put in their places");
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azproxy.other").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.2.0", "azproxy 0.3.0", "azrun 0.3.0"));
    fs::remove_file(server.at("path/mv")).unwrap();
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str(), server.unit("unit").as_str()), ("azproxy 0.2.0", "azrun 0.1.0", "unit of 0.2.0"));
    assert!(!server.at("bin/azproxy.other").exists());
}

/// The new programs fail, and one of the old ones cannot take its place again. Fails when the server is left with programs of two releases.
#[test]
fn an_update_that_fails_and_cannot_go_back_is_of_one_release() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "502");
    write(&server.at("path/mv"), "#!/bin/sh\ncase \"$*\" in *azrun.prev*azrun) exit 1 ;; esac\nexec /bin/mv \"$@\"\n");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")]).unwrap(), Outcome::Broken { why: Why::Site(_) }));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str()), ("azproxy 0.3.0", "azrun 0.3.0"));
    assert_eq!((server.version("bin/azproxy.prev").as_str(), server.version("bin/azrun.prev").as_str()), ("azproxy 0.2.0", "azrun 0.1.0"));
}

/// Finding 7: the server knows the serial it was updated to, whatever computer offers the older one.
#[test]
fn a_server_refuses_a_release_that_is_older_than_the_one_it_had() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run_release(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")], 10).unwrap();
    assert_eq!(fs::read_to_string(server.at("bin/azproxy.serial")).unwrap(), "10\n");
    // 9 is lower than 10 as a number, and higher as a text
    assert_eq!(server.run_release(Task::Upgrade, &[server.send(Part::Proxy, "0.1.0")], 9).unwrap_err().code, "release-older");
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.3.0");
    // a rollback is no older release, and the same release may come again after it
    server.run(Task::Back, &[]).unwrap();
    assert!(matches!(server.run_release(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")], 10).unwrap(), Outcome::Done(_)));
    let long = u128::from(u64::MAX) * 100;
    server.answers("azproxy 0.4.0", "200");
    server.run_release(Task::Upgrade, &[server.send(Part::Proxy, "0.4.0")], long + 1).unwrap();
    assert_eq!(server.run_release(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")], long).unwrap_err().code, "release-older");
}

/// Finding 9: a site that asked for a password and is unknown now passed, and nobody looked at HTTPS.
#[test]
fn a_site_that_is_gone_or_has_lost_its_certificate_brings_the_old_program_back() {
    let server = Server::new();
    server.answers("azproxy 0.2.0", "401");
    server.answers("azproxy 0.3.0", "421");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::RolledBack { why: Why::Site(_), .. }));
    for (before, after, stays) in [("trusted", "trusted", true), ("trusted", "shown", false), ("trusted", "none", false), ("shown", "trusted", true), ("shown", "shown", true), ("shown", "none", false), ("none", "none", true)] {
        let server = Server::new();
        server.answers("azproxy 0.3.0", "200");
        server.shows("azproxy 0.2.0", before);
        server.shows("azproxy 0.3.0", after);
        let done = server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
        assert_eq!(matches!(done, Outcome::Done(_)), stays, "{before} -> {after}: {done:?}");
    }
}

/// Finding 9: an update started a proxy that its owner had stopped.
#[test]
fn a_proxy_that_somebody_stopped_stays_stopped() {
    let server = Server::new();
    fs::write(server.at("stopped"), "").unwrap();
    let before = server.files();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap_err().code, "stopped");
    assert_eq!(server.files(), before);
}

/// Finding 11: a full disk left half of a program behind, and a rollback that started a pair that never ran.
#[test]
fn a_full_disk_changes_nothing_and_leaves_nothing_behind() {
    for full in ["azproxy.new", "azrun.new", "unit.new", "runit.new", "wasmer.new"] {
        let server = Server::new();
        server.answers("azproxy 0.3.0", "200");
        // the disk is full at this file: what is written of it is cut off
        write(&server.at("path/install"), &format!("#!/bin/sh\nfor A in \"$@\"; do LAST=$A; done\ncase \"$LAST\" in */{full}) echo cut > \"$LAST\"; exit 1 ;; esac\nexec /usr/bin/install \"$@\"\n"));
        let before = server.files();
        let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0"), server.send(Part::Engine, "7.6.0")];
        assert_eq!(server.run(Task::Upgrade, &sent).unwrap_err().code, "disk", "{full}");
        assert_eq!(server.files(), before, "{full}");
        assert_eq!(server.run(Task::Back, &[]).unwrap_err().code, "nothing-kept", "{full}");
    }
}

/// Finding 11: a unit that was cut off, or that the new program did not print, was put in place.
#[test]
fn a_program_that_prints_no_unit_changes_nothing() {
    let server = Server::new();
    let before = server.files();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0-NOUNIT")]).unwrap_err().code, "unit");
    assert_eq!(server.files(), before);
    let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0-NOUNIT")];
    assert_eq!(server.run(Task::Upgrade, &sent).unwrap_err().code, "unit");
    assert_eq!(server.files(), before);
}

/// Finding 15: between two renames there was no program under the name. Every rename of the way back leaves one there.
#[test]
fn the_way_back_leaves_a_program_under_the_name_at_every_moment() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    let bin = server.at("bin/azproxy");
    write(&server.at("path/mv"), &format!("#!/bin/sh\n/bin/mv \"$@\"; R=$?\n[ -x {} ] || echo gone >> {}\nexit $R\n", bin.display(), server.at("gone").display()));
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert!(!server.at("gone").exists());
}

#[test]
fn an_update_that_has_no_room_on_the_server_is_refused_before_the_copy() {
    let free = |text: &str| Output { stdout: text.to_string(), ..Output::default() };
    let refused = room(&free("FREE=90000000\nFREE=230000\n"), 12 * 1024 * 1024).unwrap_err();
    assert_eq!((refused.code.as_str(), refused.message.as_str()), ("disk", "the server has 224 MB free and the update needs 236 MB: nothing was changed"));
    room(&free("FREE=90000000\nFREE=242000\n"), 12 * 1024 * 1024).unwrap();
    room(&free("FREE=?\n"), 12 * 1024 * 1024).unwrap();
    let folder = format!("/tmp/azlin-stage.room-{}", std::process::id());
    let ran = crate::shells::run(&format!("{}rmdir {folder}\n", stage_script(&folder, &Instance::default())));
    assert_eq!((ran.status, values(&ran.stdout, "FREE", 30).iter().filter(|text| text.parse::<u64>().is_ok()).count()), (0, 2), "{} {}", ran.stdout, ran.stderr);
}

// ---- the client: what is said when the connection is lost ----

const NOW: u64 = 1_800_000_000;

fn elf() -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    (bytes[4], bytes[5], bytes[18]) = (2, 1, 0x3e);
    bytes
}

/// A signed source with one program, its release, and a home with the proxies `a` and `b`.
struct World {
    dir: TempDir,
    source: ServerSource,
    release: Release,
    home: Home,
    new: String,
}

impl World {
    fn new(ssh: &Scripted) -> World {
        let dir = TempDir::new("azproxy-upgrade-world");
        let keys = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1;
        let folder = dir.path().join("source/azproxy");
        fs::create_dir_all(&folder).unwrap();
        let new = hex(&Suite::V1.digest(&[&elf()]));
        let text = format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.0\nserial 9\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux azproxy-server-x86_64-linux {new} 64\n");
        fs::write(folder.join("manifest"), &text).unwrap();
        fs::write(folder.join("manifest.sig"), sign(&Policy::strongest(), &keys, DOMAIN, text.as_bytes(), &mut OsRng).unwrap().to_bytes()).unwrap();
        fs::write(folder.join("azproxy-server-x86_64-linux"), elf()).unwrap();
        let source = ServerSource { base: format!("file://{}", dir.path().join("source").display()), cache: dir.path().join("programs"), release: Some(hex(&keys.verify_keys().to_bytes())), now: NOW };
        let home = Home::new(dir.path().join("home"));
        for (name, seed) in [("a", 4), ("b", 5)] {
            home.save_record(&ProxyRecord { name: name.to_string(), login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![seed; 32], link: crate::fixtures::link(seed), version: "azproxy 0.2.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System }).unwrap();
        }
        azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
        let release = newest(&source).unwrap();
        World { dir, source, release, home, new }
    }

    fn upgrade(&self, ssh: &Scripted) -> Result<Outcome, Failure> {
        upgrade_with(ssh, &self.home, &self.source, &self.release, "a", &mut OsRng, &mut || {})
    }
}

static OLD_SHA: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn look_of(sha: &str) -> azworkspace_core::words::Outcome<Output> {
    output(0, &format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={sha}\nAZPROXY_VERSION=azproxy 0.2.0\n"), "")
}

/// The answer of a server that runs no watch, before an update is announced to it.
fn no_watch() -> azworkspace_core::words::Outcome<Output> {
    output(0, "", "")
}

fn lost() -> azworkspace_core::words::Outcome<Output> {
    Err(Words::new("azworkspace-ssh-timeout").arg("host", "a"))
}

/// Finding 4: the end of a script whose connection was lost is read from the folder it left, word for word.
#[test]
fn a_lost_connection_reads_the_answer_that_the_script_left() {
    let ended = |text: &str| output(0, text, "");
    for (answer, expected) in [
        ("AZ-RESULT=done\nAZ-SITE=x 200 200\nAZ-EXIT=0\n", Outcome::Done(vec![SiteCheck { site: "x".to_string(), before: 200, after: 200 }])),
        ("AZ-WHY=service azproxy.service\nAZ-RESULT=broken\nAZ-EXIT=0\n", Outcome::Broken { why: Why::Service("azproxy.service".to_string()) }),
        ("\nAZ-EXIT=137\n", Outcome::Unknown { why: "the server did not say how it ended".to_string() }),
    ] {
        let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), no_watch(), lost(), output(0, "RUNS=1\n", ""), lost(), ended(answer), output(0, "", ""), look_of(OLD_SHA)]);
        let world = World::new(&ssh);
        assert_eq!(world.upgrade(&ssh).unwrap(), expected, "{answer}");
    }
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), no_watch(), lost(), ended("AZ-ERROR=disk\nAZ-EXIT=49\n"), output(0, "", "")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap_err().code, "disk");
}

#[test]
fn a_machine_that_started_again_in_the_middle_is_not_known_and_a_script_that_never_began_changed_nothing() {
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), no_watch(), lost(), output(0, "RUNS=gone\n", ""), look_of(OLD_SHA)]);
    assert!(matches!(World::new(&ssh).upgrade(&ssh).unwrap(), Outcome::Unknown { .. }));
    let waits = || output(0, "RUNS=0\n", "");
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), no_watch(), lost(), waits(), waits(), waits(), output(0, "", "")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap_err().code, "ssh-unreachable");
    assert!(ssh.scripts().last().unwrap().starts_with("rm -rf -- '/tmp/azlin-stage.upgrade-"), "the folder is gone before anybody says that nothing was changed");
}

/// Finding 4: a look that failed AFTER the update turned a server that was changed into one that was not.
#[test]
fn a_look_that_fails_after_the_update_does_not_change_its_outcome() {
    let done = || output(0, "AZ-RESULT=done\nAZ-SITE=x 200 200\n", "");
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), no_watch(), done(), output(0, "", ""), output(0, "", ""), lost()]);
    let world = World::new(&ssh);
    assert!(matches!(world.upgrade(&ssh).unwrap(), Outcome::Done(_)));
    // a program that is too old to name its watch can have one, and that one would go on with it
    assert!(ssh.scripts().iter().any(|text| text.contains("try-restart alert-azproxy.service")));
    assert_eq!(ssh.copies().len(), 1);
    let sent = ssh.scripts().into_iter().find(|text| text.contains("TASK=upgrade")).unwrap();
    assert!(sent.contains(&format!("WANT_PROXY='{}'", world.new)) && sent.contains("SERIAL=9\n"));
}

#[test]
fn a_way_back_asks_for_the_watch_first_and_starts_it_again_at_the_end() {
    let done = || output(0, "AZ-RESULT=done\nAZ-SITE=x 200 200\n", "");
    let ssh = Scripted::new(7).answering(vec![output(0, "", ""), no_watch(), done(), output(0, "", ""), output(0, "", ""), look_of(OLD_SHA)]);
    let world = World::new(&ssh);
    assert!(matches!(roll_back(&ssh, &world.home, "a", &mut OsRng).unwrap(), Outcome::Done(_)));
    let scripts = ssh.scripts();
    let at = |word: &str| scripts.iter().position(|text| text.contains(word)).unwrap_or_else(|| panic!("{word}: {scripts:?}"));
    assert!(at("alert") < at("TASK=back") && at("TASK=back") < at("try-restart alert-azproxy"), "{scripts:?}");
}

/// Finding 8: the hash that the server checks is the one of the signed release, not the one of a file on this disk.
#[test]
fn a_kept_program_that_was_exchanged_is_fetched_again_and_never_sent() {
    let ssh = Scripted::new(7);
    let world = World::new(&ssh);
    let (file, listed) = checked_program(&world.source, &world.release, Part::Proxy, "x86_64-unknown-linux-musl").unwrap();
    assert_eq!(listed.sha256, world.new);
    fs::write(&file, b"\x7fELF of somebody else").unwrap();
    let (file, listed) = checked_program(&world.source, &world.release, Part::Proxy, "x86_64-unknown-linux-musl").unwrap();
    assert_eq!((fs::read(file).unwrap(), listed.sha256), (elf(), world.new.clone()));
    assert!(world.dir.path().exists());
}

#[test]
fn a_server_that_does_not_say_what_it_runs_is_not_called_up_to_date() {
    let ssh = Scripted::new(7).answering(vec![look_of("nonsense")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap(), Outcome::NoProgram);
    let ssh = Scripted::new(7).answering(vec![output(0, "ARCH=riscv64\nAZPROXY_ACTIVE=active\nAZPROXY_VERSION=azproxy 0.2.0\n", "")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap(), Outcome::NoProgram);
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
        assert!(!script(task, "/tmp/x", &[], 7, &[], &Instance::default()).unwrap().contains("chown"));
    }
}

#[test]
fn the_second_look_names_the_site_that_is_silent() {
    let instance = Instance::new(Some("shop")).unwrap().in_mode(Mode::User);
    let text = watch_script(&instance);
    assert!(text.contains("systemctl --user is-active azproxy-shop.service") && text.contains("--site \"$S\""), "{text}");
}

/// Finding 9: a service that falls over with the first visitors was "active" at the moment of the look. And a site that said nothing
/// before the update is no reason to take it back.
#[test]
fn the_second_look_sees_a_service_that_started_again_and_knows_what_a_site_answered() {
    let instance = Instance::default();
    let said = |text: &str| Output { stdout: text.to_string(), ..Output::default() };
    let sites = [SiteCheck { site: "a.test".to_string(), before: 200, after: 200 }, SiteCheck { site: "b.test".to_string(), before: 0, after: 0 }];
    let good = "SITE=a.test 200\nSITE=b.test 0\nRESTARTS=0\nSERVICE=active\n";
    assert_eq!(wrong_in(&said(good), &instance, &sites), None);
    let service = Some(Why::Service("azproxy.service".to_string()));
    assert_eq!(wrong_in(&said(&good.replace("RESTARTS=0", "RESTARTS=2")), &instance, &sites), service);
    assert_eq!(wrong_in(&said(&good.replace("SERVICE=active", "SERVICE=failed")), &instance, &sites), service);
    for gone in ["0", "421"] {
        assert_eq!(wrong_in(&said(&good.replace("a.test 200", &format!("a.test {gone}"))), &instance, &sites), Some(Why::Site("a.test".to_string())));
    }
    // an error where there was a page is no page: the look is made again, and a site that shows only errors takes the server back
    assert_eq!(wrong_in(&said(&good.replace("a.test 200", "a.test 503")), &instance, &sites), Some(Why::Site("a.test".to_string())));
    for (after, now) in [(503, "500"), (421, "503"), (200, "404"), (0, "502")] {
        let was = [SiteCheck { site: "a.test".to_string(), before: 200, after }];
        assert_eq!(wrong_in(&said(&good.replace("a.test 200", &format!("a.test {now}"))), &instance, &was), None, "{after} {now}");
    }
}

/// Finding 3 of the second review: an app that was only starting made a good update "fail" after twelve seconds.
#[test]
fn an_app_that_starts_has_its_time_and_one_that_never_does_goes_back() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.starts_for("azproxy 0.3.0", 12);
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(site(200, 200)));
    // and on the way back the old app starts as well
    server.starts_for("azproxy 0.2.0", 12);
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.starts_for("azproxy 0.3.0", 10_000);
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::RolledBack { why: Why::Site(_), .. }));
    let seconds: u64 = fs::read_to_string(server.at("clock")).unwrap().trim().parse().unwrap();
    assert!((START_SECONDS..START_SECONDS + 60).contains(&seconds), "it waited {seconds} seconds by its clock");
}

/// The runner starts again only when it changed: with it every app of the server starts again.
#[test]
fn an_update_of_the_proxy_alone_leaves_the_apps_running() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    let restarts = || fs::read_to_string(server.at("systemctl.log")).unwrap_or_default().matches("restart azrun.service").count();
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    server.run(Task::Back, &[]).unwrap();
    assert_eq!(restarts(), 0);
    server.run(Task::Upgrade, &[server.send(Part::Runner, "0.3.0")]).unwrap();
    server.run(Task::Back, &[]).unwrap();
    assert_eq!((restarts(), server.version("bin/azrun").as_str()), (2, "azrun 0.1.0"));
}

/// Second review: a server that an update never reached keeps the programs of the update BEFORE. The way back of a rollout is for the
/// programs of this update only.
#[test]
fn a_rollout_takes_back_only_its_own_programs() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap();
    let sha = |name: &str| hex(&Suite::V1.digest(&[&fs::read(server.at(name)).unwrap()]));
    let before = server.files();
    assert_eq!(server.run_only(Task::Back, &[], 7, &["a".repeat(64), "b".repeat(64)]).unwrap_err().code, "not-this");
    assert_eq!(server.files(), before);
    assert!(matches!(server.run_only(Task::Back, &[], 7, &["a".repeat(64), sha("bin/azproxy")]).unwrap(), Outcome::Done(_)));
    assert_eq!(server.version("bin/azproxy"), "azproxy 0.2.0");
}

/// Second look of the review: azrun was stopped before. An update of azproxy alone then ended with "azrun did not stay up", and the way
/// back with "broken". A runner that somebody stopped is not asked for, and not started either when it changed.
#[test]
fn a_runner_that_somebody_stopped_stays_stopped_and_stops_no_update() {
    let server = Server::new();
    fs::write(server.at("stopped-azrun.service"), "").unwrap();
    server.answers("azproxy 0.3.0", "200");
    server.answers("azproxy 0.4.0", "200");
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0")]).unwrap(), Outcome::Done(_)));
    assert!(matches!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.4.0"), server.send(Part::Runner, "0.4.0")]).unwrap(), Outcome::Done(_)));
    assert_eq!(server.version("bin/azrun"), "azrun 0.4.0");
    assert!(!fs::read_to_string(server.at("systemctl.log")).unwrap().contains("restart azrun.service"));
}

/// On the servers of 23 December the update brought a new azrun and left the engine of 17 December under it: what the release promised of its
/// engine was not true there, and no button could bring it.
#[test]
fn the_app_runner_comes_with_its_engine_and_its_php_and_goes_back_with_its_engine() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0"), server.send(Part::Engine, "7.6.0"), server.send(Part::Php, "8.4")];
    let php = server.at("tools").join(&sent[3].sha256);
    assert_eq!(server.run(Task::Upgrade, &sent).unwrap(), Outcome::Done(site(200, 200)));
    assert_eq!((server.version("bin/wasmer").as_str(), server.version("bin/wasmer.prev").as_str()), ("wasmer 7.6.0", "wasmer 7.0.0"));
    assert_eq!(hex(&Suite::V1.digest(&[&fs::read(&php).unwrap()])), sent[3].sha256);
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Engine, "7.6.0"), server.send(Part::Php, "8.4")]).unwrap(), Outcome::Unchanged);
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/azproxy").as_str(), server.version("bin/azrun").as_str(), server.version("bin/wasmer").as_str()), ("azproxy 0.2.0", "azrun 0.1.0", "wasmer 7.0.0"));
    assert!(php.exists() && !server.at("bin/wasmer.prev").exists(), "a package stays, and what was taken back is not kept");
}

/// The engine alone is a change of the runner: it starts again, and an engine that does not hold brings the old one back.
#[test]
fn a_new_engine_alone_starts_the_runner_again_and_a_bad_one_goes_back() {
    let restarts = |server: &Server| fs::read_to_string(server.at("systemctl.log")).unwrap_or_default().matches("restart azrun.service").count();
    let server = Server::new();
    server.run(Task::Upgrade, &[server.send(Part::Engine, "7.6.0")]).unwrap();
    assert_eq!((server.version("bin/wasmer").as_str(), restarts(&server)), ("wasmer 7.6.0", 1));
    assert!(matches!(server.run(Task::Back, &[]).unwrap(), Outcome::Done(_)));
    assert_eq!((server.version("bin/wasmer").as_str(), restarts(&server)), ("wasmer 7.0.0", 2));
    let done = server.run(Task::Upgrade, &[server.send(Part::Engine, "7.6.0-DOWN")]).unwrap();
    assert!(matches!(&done, Outcome::RolledBack { why: Why::Service(name), .. } if name == "azrun.service"), "{done:?}");
    assert_eq!(server.version("bin/wasmer"), "wasmer 7.0.0");
}

/// The engine needs the C library of the system: one that this server cannot start is found before anything is replaced. So is a package that
/// arrived damaged.
#[test]
fn an_engine_that_does_not_start_there_and_a_damaged_package_change_nothing() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    let before = server.files();
    let broken = "#!/no/such/loader\n";
    write(&server.at("stage/wasmer"), broken);
    let engine = Sent { part: Part::Engine, sha256: hex(&Suite::V1.digest(&[broken.as_bytes()])) };
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), engine]).unwrap_err().code, "binary-does-not-run");
    assert_eq!(server.files(), before);
    let mut php = server.send(Part::Php, "8.4");
    php.sha256 = "0".repeat(64);
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), php]).unwrap_err().code, "checksum");
    assert_eq!((server.files(), fs::read_dir(server.at("tools")).unwrap().count()), (before, 0));
}

/// A folder of the packages that cannot be written: nothing was replaced, and no half of a package lies there.
#[test]
fn a_package_that_cannot_be_written_changes_nothing() {
    let server = Server::new();
    server.answers("azproxy 0.3.0", "200");
    fs::remove_dir_all(server.at("tools")).unwrap();
    let before = server.files();
    assert_eq!(server.run(Task::Upgrade, &[server.send(Part::Proxy, "0.3.0"), server.send(Part::Php, "8.4")]).unwrap_err().code, "disk");
    assert_eq!(server.files(), before);
}

// ---- the command ----

/// Runs `azproxy update` for the servers and gives the status, the output and the lines beside it.
fn told(world: &World, ssh: &Scripted, servers: &[&str], wish: Wish, json: bool) -> (Result<i32, Failure>, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = command(ssh, &world.home, &world.source, &names(servers), wish, json, &mut out, &mut err);
    (status, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn an_update_says_from_which_version_to_which_and_a_check_changes_nothing() {
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), lost()]);
    let world = World::new(&ssh);
    let (status, out, err) = told(&world, &ssh, &["a", "b"], Wish::Check, false);
    assert!(out.starts_with("a  azproxy 0.2.0 -> 0.3.0\nb  no answer: ") && out.ends_with("\nNext: azproxy update\n"), "{out}");
    assert_eq!((status.unwrap(), err.as_str()), (exit::TRY_LATER, ""), "one of the servers was not asked");
    assert_eq!((ssh.scripts().len(), ssh.copies().len()), (2, 0), "each server was looked at once, and nothing was sent");
}

#[test]
fn an_update_of_servers_that_have_the_release_sends_nothing() {
    let ssh = Scripted::new(7);
    let world = World::new(&ssh);
    let ssh = ssh.answering(vec![look_of(&world.new), look_of(&world.new)]);
    let (status, out, _) = told(&world, &ssh, &["a", "b"], Wish::Update, false);
    assert_eq!((status.unwrap(), out.as_str()), (exit::OK, "a  up to date (0.3.0)\nb  up to date (0.3.0)\n"));
    assert_eq!((ssh.scripts().len(), ssh.copies().len()), (2, 0));
}

#[test]
fn an_update_with_json_is_one_object_with_a_row_for_each_server() {
    let ssh = Scripted::new(7);
    let world = World::new(&ssh);
    let ssh = ssh.answering(vec![look_of(&world.new), look_of(OLD_SHA)]);
    let (status, out, err) = told(&world, &ssh, &["a", "b"], Wish::Check, true);
    let value: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((status.unwrap(), &value["release"], &value["servers"][0]["state"], &value["servers"][1]["state"]), (exit::OK, &"0.3.0".into(), &"current".into(), &"outdated".into()));
    assert_eq!(value["servers"][1]["message"], "azproxy 0.2.0 -> 0.3.0");
    assert!(out.starts_with("{\n  \"") && out.ends_with("\n}\n") && err.starts_with("a  up to date"), "{out}{err}");
}

#[test]
fn a_rollback_of_a_server_that_keeps_nothing_says_so_and_ends_with_its_status() {
    let ssh = Scripted::new(7).answering(vec![output(0, "", ""), no_watch(), output(48, "", "AZ-ERROR=nothing-kept\n"), output(0, "", "")]);
    let world = World::new(&ssh);
    let (status, out, _) = told(&world, &ssh, &["a"], Wish::Back, false);
    assert_eq!(status.unwrap(), exit::REFUSED);
    assert_eq!(out, "a  not changed: the server keeps no older program to go back to\nNext: azproxy status\n");
}

#[test]
fn a_computer_without_servers_is_told_how_to_add_one() {
    let ssh = Scripted::new(7);
    let failure = told(&World::new(&ssh), &ssh, &[], Wish::Update, false).0.unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("no-proxies", exit::REFUSED));
    assert!(failure.message.contains("azproxy install USER@HOST"), "{}", failure.message);
}

/// A network of two processors, and a release with an app runner for ARM and no engine (0.3.2 was one): the update names the file, and the server that
/// could be updated is left alone too.
#[test]
fn a_file_that_the_release_lacks_for_one_processor_is_named_before_any_server_changes() {
    let ssh = Scripted::new(7).answering(Vec::new());
    let mut world = World::new(&ssh);
    let text = format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.2\nserial 9\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux a {0} 64\nfile runner-x86_64-linux b {0} 64\nfile engine-x86_64-linux c {0} 64\nfile server-aarch64-linux d {0} 64\nfile runner-aarch64-linux e {0} 64\nfile package-php f {0} 64\n", world.new);
    let release = crate::server_program::parse_release(&text, NOW).unwrap();
    let arm = "aarch64-unknown-linux-musl";
    assert_eq!(release.lacks(&[Part::Proxy, Part::Runner, Part::Engine, Part::Php], arm), ["engine-aarch64-linux"]);
    release.has_all(&[Part::Proxy, Part::Runner, Part::Engine, Part::Php], "x86_64-unknown-linux-musl").unwrap();
    let on_arm = |apps: bool| output(0, &format!("ARCH=aarch64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={OLD_SHA}\nAZPROXY_VERSION=azproxy 0.3.1\n{}", if apps { format!("AZRUN_ACTIVE=active\nAZRUN_SHA={OLD_SHA}\nAZRUN_VERSION=azrun 0.3.1\n") } else { String::new() }), "");
    let way = |apps: bool| Way::of(Ok(crate::fleet::parse_look(&on_arm(apps).unwrap())), &release);
    let Way::Lacks(words) = way(true) else { panic!("{:?}", way(true)) };
    assert!(words.contains("engine-aarch64-linux") && words.contains("aarch64)") && words.contains("Nothing was changed"), "{words}");
    assert!(matches!(way(false), Way::Forward(_)), "a server without apps needs no engine");
    // One server alone.
    world.release = release;
    let one = Scripted::new(7).answering(vec![on_arm(true)]);
    let refused = world.upgrade(&one).unwrap_err();
    assert_eq!((refused.code.as_str(), one.scripts().len(), one.copies().len()), ("no-server-build", 1, 0));
    // The whole command, with a release that has no programs for ARM.
    let both = Scripted::new(7).answering(vec![look_of(OLD_SHA), on_arm(false)]);
    let (status, out, _) = told(&world, &both, &["a", "b"], Wish::Update, false);
    assert_eq!(status.unwrap(), exit::REFUSED, "{out}");
    assert!(out.contains("server-aarch64-linux") && out.contains("No server was changed, because b would stay behind"), "{out}");
    assert_eq!((both.scripts().len(), both.copies().len()), (2, 0));
}

/// The runner is one step with its engine and its PHP; a server without it has only azproxy to bring forward.
#[test]
fn every_way_a_server_can_stand_has_its_word() {
    let ssh = Scripted::new(7);
    let world = World::new(&ssh);
    let seen = |text: &str| crate::fleet::parse_look(&Output { stdout: text.to_string(), ..Output::default() });
    let of = |text: &str| Way::of(Ok(seen(text)), &world.release);
    let new = &world.new;
    assert_eq!(of(&format!("ARCH=x86_64\nAZPROXY_SHA={new}\nAZPROXY_VERSION=azproxy 0.3.0\n")), Way::Newest);
    assert_eq!(of(&format!("ARCH=x86_64\nAZPROXY_SHA={OLD_SHA}\nAZPROXY_VERSION=azproxy 0.3.0\n")), Way::Forward("azproxy 0.3.0 -> another build of 0.3.0".to_string()));
    assert_eq!(of("ARCH=x86_64\n"), Way::NoProgram, "azproxy is not there");
    assert_eq!(of("ARCH=riscv64\nAZPROXY_VERSION=azproxy 0.2.0\n"), Way::NoProgram);
    let words: Vec<&str> = [Way::Newest, Way::Forward(String::new()), Way::NoProgram, Way::Lacks(String::new()), Way::Silent(Failure::new(exit::TRY_LATER, "ssh", "off"))].iter().map(Way::word).collect();
    assert_eq!(words, ["current", "outdated", "no-program", "file-missing", "no-answer"]);
}

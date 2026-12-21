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
        "#!/bin/sh\ncase \"$1\" in\n  version) echo '{name} {version}' ;;\n  print-unit) case '{version}' in *NOUNIT*) exit 1 ;; esac; echo 'unit of {version}' ;;\n  probe) case '{version}' in *MUTE*) exit 75 ;; esac; V=$(\"{bin}\" version); case \" $* \" in *' --tls '*) cat \"{dir}/tls/$V\" 2>/dev/null ;; *) cat \"{dir}/codes/$V\" 2>/dev/null ;; esac ;;\nesac\n",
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
        fs::create_dir_all(at.join("tls")).unwrap();
        // a service whose program says DOWN in its version is not active; the file `stopped` is a service that somebody stopped
        write(
            &at.join("path/systemctl"),
            &format!("#!/bin/sh\necho \"$*\" >> {d}/systemctl.log\ncase \"$1\" in\n  is-active) if [ -e {d}/stopped ]; then echo inactive; exit 3; fi; case \"$({d}/bin/azproxy version)$({d}/bin/azrun version)\" in *DOWN*) echo failed ;; *) echo active ;; esac ;;\n  show) echo 0 ;;\nesac\n", d = at.display()),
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
        all.remove("systemctl.log");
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
        fs::create_dir_all(self.at("stage")).unwrap();
        let ran = self.shell(task, sent, serial);
        // the answer waits for a client whose connection was lost, and nothing else is left in the folder
        let mut left: Vec<String> = fs::read_dir(self.at("stage")).unwrap().flatten().map(|entry| entry.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["began", "ended"], "{}", ran.stderr);
        assert_eq!(fs::read_to_string(self.at("stage/ended")).unwrap(), format!("{}AZ-EXIT={}\n", ran.stdout, ran.status));
        fs::remove_dir_all(self.at("stage")).unwrap();
        outcome_of(&Output { code: ran.status, stdout: ran.stdout, stderr: ran.stderr, ..Output::default() })
    }

    /// What a shell makes of the script.
    fn shell(&self, task: Task, sent: &[Sent], serial: u128) -> crate::shells::Ran {
        let text = script(task, &self.at("stage").display().to_string(), sent, serial, &Instance::default()).unwrap();
        let line = crate::remote::privilege_line("azproxy");
        assert!(text.contains(&line));
        let mut text = text.replacen(&line, &format!("SUDO=''\nAS=''\nPATH={}:$PATH\n", self.at("path").display()), 1);
        for (name, file) in [("BIN", "bin/azproxy"), ("RBIN", "bin/azrun"), ("UNIT", "unit"), ("RUNIT", "runit"), ("CONF", "conf"), ("ROOT", "root"), ("SOCKET", "azrun.sock")] {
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
    let ran = server.shell(Task::Back, &[], 7);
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
    for full in ["azproxy.new", "azrun.new", "unit.new", "runit.new"] {
        let server = Server::new();
        server.answers("azproxy 0.3.0", "200");
        // the disk is full at this file: what is written of it is cut off
        write(&server.at("path/install"), &format!("#!/bin/sh\nfor A in \"$@\"; do LAST=$A; done\ncase \"$LAST\" in */{full}) echo cut > \"$LAST\"; exit 1 ;; esac\nexec /usr/bin/install \"$@\"\n"));
        let before = server.files();
        let sent = [server.send(Part::Proxy, "0.3.0"), server.send(Part::Runner, "0.3.0")];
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
            home.save_record(&ProxyRecord { name: name.to_string(), login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![seed; 32], version: "azproxy 0.2.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System }).unwrap();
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
        let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), lost(), output(0, "RUNS=1\n", ""), lost(), ended(answer), output(0, "", ""), look_of(OLD_SHA)]);
        let world = World::new(&ssh);
        assert_eq!(world.upgrade(&ssh).unwrap(), expected, "{answer}");
    }
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), lost(), ended("AZ-ERROR=disk\nAZ-EXIT=49\n"), output(0, "", "")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap_err().code, "disk");
}

#[test]
fn a_machine_that_started_again_in_the_middle_is_not_known_and_a_script_that_never_began_changed_nothing() {
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), lost(), output(0, "RUNS=gone\n", ""), look_of(OLD_SHA)]);
    assert!(matches!(World::new(&ssh).upgrade(&ssh).unwrap(), Outcome::Unknown { .. }));
    let waits = || output(0, "RUNS=0\n", "");
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), lost(), waits(), waits(), waits(), output(0, "", "")]);
    assert_eq!(World::new(&ssh).upgrade(&ssh).unwrap_err().code, "ssh-unreachable");
    assert!(ssh.scripts().last().unwrap().starts_with("rm -rf -- '/tmp/azlin-stage.upgrade-"), "the folder is gone before anybody says that nothing was changed");
}

/// Finding 4: a look that failed AFTER the update turned a server that was changed into one that was not.
#[test]
fn a_look_that_fails_after_the_update_does_not_change_its_outcome() {
    let done = || output(0, "AZ-RESULT=done\nAZ-SITE=x 200 200\n", "");
    let ssh = Scripted::new(7).answering(vec![look_of(OLD_SHA), output(0, "", ""), done(), output(0, "", ""), lost()]);
    let world = World::new(&ssh);
    assert!(matches!(world.upgrade(&ssh).unwrap(), Outcome::Done(_)));
    assert_eq!(ssh.copies().len(), 1);
    let sent = ssh.scripts().into_iter().find(|text| text.contains("TASK=upgrade")).unwrap();
    assert!(sent.contains(&format!("WANT_PROXY='{}'", world.new)) && sent.contains("SERIAL=9\n"));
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
        assert!(!script(task, "/tmp/x", &[], 7, &Instance::default()).unwrap().contains("chown"));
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
    assert_eq!(wrong_in(&said(&good.replace("a.test 200", "a.test 503")), &instance, &sites), None, "an error is an answer");
}

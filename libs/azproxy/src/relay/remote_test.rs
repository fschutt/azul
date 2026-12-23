use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    ssh::{pin, Output},
    words::Outcome,
};

use super::*;
use crate::{home::ProxyRecord, scripted::Scripted, unit::Mode};

const SITE: &str = "wp.example.org";

/// A server that is this computer: a script runs in `sh` with the home folder of a "server", where a program named azproxy writes down
/// how it was called.
pub(crate) struct LocalServer {
    pub(crate) keys: Scripted,
    pub(crate) homes: Vec<(String, std::path::PathBuf)>,
    pub(crate) scripts: Mutex<Vec<String>>,
}

impl SshTransport for LocalServer {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.keys.key.clone())
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        let Some((_, home)) = self.homes.iter().find(|(user, _)| *user == target.user) else {
            return Err(azworkspace_core::words::Words::new("azworkspace-ssh-unreachable").arg("host", &target.host).arg("user", &target.user));
        };
        let mut child = Command::new("sh").arg("-s").env_clear().env("PATH", "/usr/bin:/bin").env("HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let done = child.wait_with_output().unwrap();
        Ok(Output { code: done.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&done.stdout).to_string(), stderr: String::from_utf8_lossy(&done.stderr).to_string(), ..Output::default() })
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        panic!("nothing is copied")
    }
}

/// A server whose azproxy prints `answer`, ends with `code`, and keeps its arguments and its standard input.
pub(crate) fn server(dir: &TempDir, name: &str, answer: &str, code: i32) -> (String, std::path::PathBuf) {
    let home = dir.path().join(name);
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(home.join(".local/share/azproxy")).unwrap();
    fs::write(bin.join("azproxy"), format!("#!/bin/sh\nfor word in \"$@\"; do echo \"$word\" >> \"$HOME/args\"; done\ncat > \"$HOME/stdin\"\nenv > \"$HOME/env\"\ncat <<'END'\n{answer}\nEND\n[ {code} = 0 ] || echo 'why it failed' >&2\nexit {code}\n")).unwrap();
    fs::set_permissions(bin.join("azproxy"), fs::Permissions::from_mode(0o755)).unwrap();
    (name.to_string(), home)
}

pub(crate) fn home_with(dir: &TempDir, names: &[&str], keys: &Scripted) -> Home {
    let home = Home::new(dir.path().join("owner"));
    fs::create_dir_all(home.dir()).unwrap();
    for name in names {
        let record = ProxyRecord { name: (*name).to_string(), login: format!("{name}@example.org"), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![4; 32], version: "azproxy 0.2.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::User };
        home.save_record(&record).unwrap();
    }
    fs::create_dir_all(home.networks_dir()).unwrap();
    let mut network = azlin_sdt::network::Network::new("main").unwrap();
    network.members = names.iter().map(|name| (*name).to_string()).collect();
    network.members.sort();
    home.save_network(&network).unwrap();
    pin(&home.known_hosts(), &keys.key).unwrap();
    home
}

fn of<'a>(done: &'a Answers<Value>, name: &str) -> &'a Answer<Value> {
    &done.rows().iter().find(|(server, _)| server == name).unwrap().1
}

fn states(done: &Answers<Value>) -> Vec<(&str, &str)> {
    done.rows().iter().map(|(server, answer)| (server.as_str(), answer.word())).collect()
}

fn value(text: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(text.as_bytes().to_vec())
}

#[test]
fn a_secret_goes_to_every_server_on_the_standard_input_and_stays_nowhere_else() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one", "two"], &keys);
    // What the old program left on this computer.
    let old = home.dir().join("secrets").join(SITE);
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("DB_PASSWORD"), "old secret").unwrap();
    fs::create_dir_all(home.dir().join("sites").join(SITE).join("relay")).unwrap();
    assert_eq!(local_leftovers(&home), vec![(SITE.to_string(), "DB_PASSWORD".to_string())]);

    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0), server(&dir, "two", r#"{"ok":true}"#, 0)], scripts: Mutex::default() };
    let secret = "pa'ss \"$HOME\" `id` \\ AZ_";
    let done = set_secret(&ssh, &home, &Servers::Network("main".to_string()), SITE, "DB_PASSWORD", &value(secret)).unwrap();
    assert_eq!(states(&done), [("one", "done"), ("two", "done")]);
    for (_, server) in &ssh.homes {
        assert_eq!(fs::read_to_string(server.join("stdin")).unwrap(), format!("{secret}\n"), "the value arrives as it is");
        let args = fs::read_to_string(server.join("args")).unwrap();
        assert!(args.starts_with("set\n--site\nwp.example.org\n--secret\nDB_PASSWORD\n--json\n--root\n"), "{args}");
        assert!(!args.contains("pa'ss") && !fs::read_to_string(server.join("env")).unwrap().contains("pa'ss"));
    }
    assert!(local_leftovers(&home).is_empty() && !home.dir().join("secrets").exists(), "nothing of it stays on this computer");
    // Another file may be the only copy there is: it stays, and is named.
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("OTHER"), "x").unwrap();
    let key = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
    assert!(set_secret(&ssh, &home, &Servers::Proxy("one".to_string()), SITE, "DB_PASSWORD", &value(key)).unwrap().all_done().is_some());
    assert_eq!(fs::read_to_string(ssh.homes[0].1.join("stdin")).unwrap(), format!("{key}\n"), "a value of several lines");
    assert_eq!(local_leftovers(&home), vec![(SITE.to_string(), "OTHER".to_string())]);
    assert_eq!(forget_local(&home, SITE).unwrap(), 1);
    assert!(!home.dir().join("sites").join(SITE).join("relay").exists() && !home.dir().join("secrets").exists());
}

#[test]
fn a_server_that_misses_a_call_is_named_and_the_others_take_it() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one", "two", "gone"], &keys);
    fs::create_dir_all(home.dir().join("secrets").join(SITE)).unwrap();
    fs::write(home.dir().join("secrets").join(SITE).join("X"), "kept").unwrap();
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0), server(&dir, "two", "", 2)], scripts: Mutex::default() };
    let done = set_secret(&ssh, &home, &Servers::Network("main".to_string()), SITE, "DB_PASSWORD", &value("x")).unwrap();
    assert_eq!(states(&done), [("gone", "not-reached"), ("one", "done"), ("two", "refused")]);
    assert!(of(&done, "two").trouble().unwrap().contains("why it failed"));
    assert_eq!(done.end().code(), 75, "one did not answer");
    assert_eq!(local_leftovers(&home).len(), 1, "the old secret stays until every server has the new one");
    assert!(set_secret(&ssh, &home, &Servers::Proxy("nobody".to_string()), SITE, "DB_PASSWORD", &value("x")).is_err(), "an unknown server is an error before anything is sent");
    assert!(set_secret(&ssh, &home, &Servers::Proxy("one".to_string()), SITE, "AZL_DB_PASSWORD", &value("x")).is_err());
}

#[test]
fn a_bind_says_everything_but_the_password_and_the_authority_goes_on_the_standard_input() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["one"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true,"message":"done"}"#, 0)], scripts: Mutex::default() };
    let pem = dir.path().join("ca.pem");
    fs::write(&pem, "PEM TEXT").unwrap();
    let line = format!("bind --site wp.example.org --network main --engine mysql --url mysql://wp@db.example.org/blog --secret DB_PASSWORD --access rw --browser read --tls ca --ca {}", pem.display());
    assert_eq!(relay(&ssh, &dir, &line).0.unwrap(), exit::OK);
    let args = fs::read_to_string(ssh.homes[0].1.join("args")).unwrap().replace('\n', " ");
    assert!(args.starts_with("relay bind --site wp.example.org --engine mysql --url mysql://wp@db.example.org:3306/blog --access rw --browser read --secret DB_PASSWORD --tls ca --ca - --json --root "), "{args}");
    assert_eq!(fs::read_to_string(ssh.homes[0].1.join("stdin")).unwrap(), "PEM TEXT\n");
}

#[test]
fn a_check_that_failed_on_the_server_keeps_its_numbers_and_an_old_server_says_what_to_do() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["one", "old"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"host":"wp.example.org","ok":false,"state":"partly","code":"database-check","engine":"mysql","latency_ms":12,"message":"the database refuses the user or the password (MySQL error 1045)"}"#, 2), server(&dir, "old", "", 64)], scripts: Mutex::default() };
    fs::write(ssh.homes[1].1.join(".local/bin/azproxy"), "#!/bin/sh\necho 'azproxy: there is no command \"relay\". Run: azproxy help' >&2\nexit 64\n").unwrap();
    let (code, out, rows) = relay_heard(&ssh, &dir, "check --site wp.example.org --network main --json");
    assert_eq!(code.unwrap(), 1);
    let said: Value = serde_json::from_str(&out).unwrap();
    let (old, one) = (&said["servers"][0], &said["servers"][1]);
    assert_eq!((one["state"].as_str(), one["did"]["latency_ms"].as_u64(), one["left"][0]["why"].as_str()), (Some("partly"), Some(12), Some("database-check")), "{out}");
    assert!(one["left"][0]["text"].as_str().unwrap().contains("1045"));
    assert_eq!((old["state"].as_str(), old["why"].as_str()), (Some("refused"), Some("server-too-old")), "{out}");
    assert!(old["text"].as_str().unwrap().contains("azproxy update old"));
    assert!(matches!(&rows[0].1, Answer::Refused(reason) if reason.why == Cause::TooOld));
}

/// Statements that do not run on the database of one server are said on every way out, and the command is not done.
#[test]
fn what_a_server_left_undone_reaches_the_status_the_text_and_the_program_that_asked() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["one", "two"], &keys);
    let left = r#"{"ok":true,"message":"wp.example.org has 3 approved statements","left":[{"state":"undone","why":"statements-fail","text":"1 of the approved statements do not run on the database: list (az_1): no such table"}]}"#;
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true,"message":"wp.example.org has 3 approved statements"}"#, 0), server(&dir, "two", left, 1)], scripts: Mutex::default() };
    let (code, out, rows) = relay_heard(&ssh, &dir, "enable --id x --site wp.example.org --network main");
    assert_eq!(code.unwrap(), 1);
    let two = out.lines().find(|line| line.starts_with("two: ")).unwrap();
    assert!(two.contains("not done") && two.contains("no such table") && !out.lines().next().unwrap().contains("not done"), "{out}");
    assert!(matches!(&rows[1].1, Answer::Partly { left, .. } if left[0].reason().why == Cause::StatementsFail), "{rows:?}");
    assert_eq!(rows[0].1, Answer::Done(()));
}

/// A program that ended badly and prints that all is well, one that prints nothing, and one that does not say how it ended.
#[test]
fn an_answer_that_does_not_hold_together_is_never_done() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["a", "b", "c", "d"], &keys);
    let homes = vec![server(&dir, "a", r#"{"ok":true,"message":"done"}"#, 1), server(&dir, "b", "", 0), server(&dir, "c", r#"{"message":"done"}"#, 0), server(&dir, "d", r#"{"ok":false,"state":"of-tomorrow","message":"x"}"#, 1)];
    let ssh = LocalServer { keys, homes, scripts: Mutex::default() };
    let (code, _, rows) = relay_heard(&ssh, &dir, "disable --id x --site wp.example.org --network main");
    assert_eq!(rows.iter().map(|(server, answer)| (server.as_str(), answer.word())).collect::<Vec<_>>(), [("a", "failed"), ("b", "not-known"), ("c", "not-known"), ("d", "not-known")]);
    assert_eq!(code.unwrap(), 75);
}

#[test]
fn an_export_is_put_together_from_its_parts() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", "", 0)], scripts: Mutex::default() };
    // The first call asks for the newest entry, then come the parts.
    fs::write(ssh.homes[0].1.join(".local/bin/azproxy"), "#!/bin/sh\ncase \"$*\" in\n*'--limit 1 '*) echo '{\"entries\":[{\"seq\":9}]}' ;;\n*'--until 9 --part 0 '*) echo '{\"bytes\":6,\"data\":\"YWJj\"}' ;;\n*'--until 9 --part 1 '*) echo '{\"bytes\":6,\"data\":\"ZGVm\"}' ;;\n*) exit 9 ;;\nesac\n").unwrap();
    assert_eq!(audit_export(&ssh, &home, "one", SITE, ExportFormat::Csv).unwrap(), b"abcdef");
    // The log made room between two parts.
    let path = ssh.homes[0].1.join(".local/bin/azproxy");
    let text = fs::read_to_string(&path).unwrap().replace("{\"bytes\":6,\"data\":\"ZGVm\"}", "{\"bytes\":5,\"data\":\"ZGVm\"}");
    fs::write(&path, text).unwrap();
    assert_eq!(audit_export(&ssh, &home, "one", SITE, ExportFormat::Csv).unwrap_err().exit, exit::TRY_LATER);
}

#[test]
fn the_folder_of_a_proxy_is_no_leftover() {
    let dir = TempDir::new("relay-remote");
    let home = Home::new(dir.path());
    fs::create_dir_all(dir.path().join("secrets").join(SITE)).unwrap();
    fs::write(dir.path().join("secrets").join(SITE).join("WP_SECRET"), "x").unwrap();
    fs::write(dir.path().join("bridge.key"), "key").unwrap();
    assert!(local_leftovers(&home).is_empty());
    assert_eq!(forget_local(&home, SITE).unwrap(), 0);
    assert!(dir.path().join("secrets").join(SITE).join("WP_SECRET").exists());
    assert!(forget_local(&home, "../x").is_err());
}

/// Runs `azproxy relay LINE` of the owner's computer against `ssh`.
fn relay(ssh: &LocalServer, dir: &TempDir, line: &str) -> (Result<i32, Failure>, String) {
    let (code, out, _) = relay_heard(ssh, dir, line);
    (code, out)
}

/// The same with the rows that a program gets which runs the command in its own process.
fn relay_heard(ssh: &LocalServer, dir: &TempDir, line: &str) -> (Result<i32, Failure>, String, Vec<(String, Answer<()>)>) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let parsed = crate::args::parse(crate::help::find("relay").unwrap(), &words).unwrap();
    let env = Env { home: Some(dir.path().join("owner")), keychain: crate::keychain::Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: crate::cli::Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None };
    let home = Home::new(dir.path().join("owner"));
    let mut out = Vec::new();
    let code = command_over(&parsed, &env, (ssh, &home, &Servers::Network("main".to_string())), &words[0], SITE, &mut out);
    (code, String::from_utf8(out).unwrap(), env.heard.rows())
}

/// On a server the address is a word of a command line, which its users and the log of sudo can read.
#[test]
fn an_address_with_a_password_in_it_is_refused_before_anything_is_sent() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["one"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true,"message":"done"}"#, 0)], scripts: Mutex::default() };
    for line in ["bind --site wp.example.org --network main --engine mysql --url mysql://wp:geheim@db.example.org/blog --access rw", "bind --site wp.example.org --network main --url mysql://wp:geheim@db.example.org/blog", "bind --site wp.example.org --network main --url db.example.org"] {
        let (done, _) = relay(&ssh, &dir, line);
        let failure = done.unwrap_err();
        assert!(failure.exit == exit::USAGE && !failure.message.contains("geheim"), "{}", failure.message);
    }
    assert!(ssh.scripts.lock().unwrap().is_empty());
    assert_eq!(relay(&ssh, &dir, "bind --site wp.example.org --network main --url mysql://wp@db.example.org/blog --access rw").0.unwrap(), exit::OK);
    assert!(fs::read_to_string(ssh.homes[0].1.join("args")).unwrap().contains("mysql://wp@db.example.org:3306/blog"));
}

#[test]
fn an_answer_that_says_no_is_a_failure_in_every_form() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let _ = home_with(&dir, &["one"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"host":"wp.example.org","ok":false,"state":"partly","code":"database-check","engine":"mysql","latency_ms":12,"message":"wrong password"}"#, 2)], scripts: Mutex::default() };
    for form in ["", " --json"] {
        let (done, out) = relay(&ssh, &dir, &format!("check --site wp.example.org --network main{form}"));
        assert_eq!(done.unwrap(), 1, "{form}");
        assert!(out.contains("wrong password"), "{out}");
    }
}

/// A server that shows another key than the one that was pinned gets no script and no secret.
#[test]
fn a_server_with_another_key_is_sent_nothing() {
    let dir = TempDir::new("relay-remote");
    let home = home_with(&dir, &["one"], &Scripted::new(1));
    let ssh = LocalServer { keys: Scripted::new(9), homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0)], scripts: Mutex::default() };
    let done = set_secret(&ssh, &home, &Servers::Proxy("one".to_string()), SITE, "DB_PASSWORD", &value("x")).unwrap();
    assert!(done.all_done().is_none());
    assert!(ssh.scripts.lock().unwrap().is_empty());
}

/// The app is not given to a server that has nothing to run, and a server without the site is no failure of a right command.
#[test]
fn the_server_that_is_to_run_an_app_is_asked_first_and_the_others_only_when_it_took_it() {
    let none = r#"{"ok":false,"state":"refused","code":"no-site","message":"this server has no site wp.example.org"}"#;
    let to = Servers::Network("main".to_string());
    let asked = |dir: &TempDir, name: &str| fs::read_to_string(dir.path().join(name).join("args")).is_ok();
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one", "two", "gone"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0), server(&dir, "two", none, 2)], scripts: Mutex::default() };
    for (server, end) in [("two", 1), ("gone", 75)] {
        let done = set_seat(&ssh, &home, &to, SITE, server).unwrap();
        assert!(done.end().code() == end && !asked(&dir, "one"), "{server}: {done:?}");
        assert!(matches!(of(&done, "one"), Answer::NotAsked(reason) if reason.why == Cause::NotForIt));
    }
    assert!(set_seat(&ssh, &home, &to, SITE, "nobody").unwrap_err().message.contains("is no server of this network"));
    let done = set_seat(&ssh, &home, &to, SITE, "one").unwrap();
    assert_eq!(states(&done), [("gone", "not-reached"), ("one", "done"), ("two", "done")], "two has nothing to run");
    assert!(matches!(of(&set_seat(&ssh, &home, &Servers::Proxy("two".to_string()), SITE, "here").unwrap(), "two"), Answer::Refused(reason) if reason.why == Cause::NoSite));
}

/// The first server may have taken it: nobody says that nothing was changed, and the others wait.
#[test]
fn a_first_server_that_does_not_say_how_it_ended_keeps_the_others_as_they_are() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one", "two"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", "", 75), server(&dir, "two", r#"{"ok":true}"#, 0)], scripts: Mutex::default() };
    let done = set_seat(&ssh, &home, &Servers::Network("main".to_string()), SITE, "one").unwrap();
    assert_eq!((states(&done), done.end().code()), (vec![("one", "not-known"), ("two", "left-out")], 75));
    assert!(!dir.path().join("two/args").exists());
}
    let done = set_seat(&ssh, &home, &to, SITE, "one").unwrap();
    assert!(of(&done, "one").is_ok() && !done.iter().any(|one| one.proxy == "two"), "two has nothing to run");
    assert_eq!(of(&done, "gone").as_ref().unwrap_err().exit, exit::TRY_LATER);
    assert_eq!(set_seat(&ssh, &home, &Servers::Proxy("two".to_string()), SITE, "here").unwrap()[0].result.as_ref().unwrap_err().code, crate::peers::seat::NO_SITE);
}

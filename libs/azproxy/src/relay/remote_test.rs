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
pub(in crate::relay) struct LocalServer {
    pub(in crate::relay) keys: Scripted,
    pub(in crate::relay) homes: Vec<(String, std::path::PathBuf)>,
    pub(in crate::relay) scripts: Mutex<Vec<String>>,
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
pub(in crate::relay) fn server(dir: &TempDir, name: &str, answer: &str, code: i32) -> (String, std::path::PathBuf) {
    let home = dir.path().join(name);
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(home.join(".local/share/azproxy")).unwrap();
    fs::write(bin.join("azproxy"), format!("#!/bin/sh\nfor word in \"$@\"; do echo \"$word\" >> \"$HOME/args\"; done\ncat > \"$HOME/stdin\"\nenv > \"$HOME/env\"\ncat <<'END'\n{answer}\nEND\n[ {code} = 0 ] || echo 'why it failed' >&2\nexit {code}\n")).unwrap();
    fs::set_permissions(bin.join("azproxy"), fs::Permissions::from_mode(0o755)).unwrap();
    (name.to_string(), home)
}

pub(in crate::relay) fn home_with(dir: &TempDir, names: &[&str], keys: &Scripted) -> Home {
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

fn of<'a, T>(done: &'a [OnServer<T>], name: &str) -> &'a Result<T, Failure> {
    &done.iter().find(|one| one.proxy == name).unwrap().result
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
    fs::write(old.join("WP_DB_PASS"), "old secret").unwrap();
    fs::create_dir_all(home.dir().join("sites").join(SITE).join("relay")).unwrap();
    assert_eq!(local_leftovers(&home), vec![(SITE.to_string(), "WP_DB_PASS".to_string())]);

    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0), server(&dir, "two", r#"{"ok":true}"#, 0)], scripts: Mutex::default() };
    let secret = "pa'ss \"$HOME\" `id` \\ AZ_";
    let done = set_secret(&ssh, &home, &Servers::Network("main".to_string()), SITE, "DB_PASSWORD", &value(secret)).unwrap();
    assert_eq!(done.iter().map(|one| (one.proxy.as_str(), one.result.is_ok())).collect::<Vec<_>>(), [("one", true), ("two", true)]);
    for (_, server) in &ssh.homes {
        assert_eq!(fs::read_to_string(server.join("stdin")).unwrap(), format!("{secret}\n"), "the value arrives as it is");
        let args = fs::read_to_string(server.join("args")).unwrap();
        assert!(args.starts_with("set\n--site\nwp.example.org\n--secret\nDB_PASSWORD\n--json\n--root\n"), "{args}");
        assert!(!args.contains("pa'ss") && !fs::read_to_string(server.join("env")).unwrap().contains("pa'ss"));
    }
    assert!(local_leftovers(&home).is_empty() && !home.dir().join("secrets").exists() && !home.dir().join("sites").join(SITE).join("relay").exists(), "nothing of it stays on this computer");
    assert!(set_secret(&ssh, &home, &Servers::Network("main".to_string()), SITE, "DB_PASSWORD", &value("a\nb")).is_err());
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
    assert!(of(&done, "one").is_ok());
    assert!(of(&done, "two").as_ref().unwrap_err().message.contains("why it failed"));
    assert_eq!(of(&done, "gone").as_ref().unwrap_err().exit, exit::TRY_LATER);
    assert_eq!(local_leftovers(&home).len(), 1, "the old secret stays until every server has the new one");
    assert!(set_secret(&ssh, &home, &Servers::Proxy("nobody".to_string()), SITE, "DB_PASSWORD", &value("x")).is_err(), "an unknown server is an error before anything is sent");
}

#[test]
fn a_bind_says_everything_but_the_password_and_the_authority_goes_on_the_standard_input() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"ok":true}"#, 0)], scripts: Mutex::default() };
    let spec = BindSpec {
        site: SITE.to_string(),
        alias: "main".to_string(),
        engine: BackendKind::MySql,
        address: DbAddress::parse(BackendKind::MySql, "wp@db.example.org/blog").unwrap(),
        tls: BindTls::CaPem("PEM TEXT".to_string()),
        access: WritePolicy::Claim,
        browser: BrowserAccess::Read,
        secret_name: "DB_PASSWORD".to_string(),
    };
    let done = bind(&ssh, &home, &Servers::Proxy("one".to_string()), &spec).unwrap();
    assert!(done[0].result.is_ok(), "{done:?}");
    let args = fs::read_to_string(ssh.homes[0].1.join("args")).unwrap().replace('\n', " ");
    assert!(args.starts_with("relay bind --site wp.example.org --alias main --engine mysql --url mysql://wp@db.example.org:3306/blog --secret DB_PASSWORD --access rw --browser read --tls ca --ca - --json --root "), "{args}");
    assert_eq!(fs::read_to_string(ssh.homes[0].1.join("stdin")).unwrap(), "PEM TEXT\n");
}

#[test]
fn a_check_that_failed_on_the_server_is_an_answer_and_an_old_server_says_what_to_do() {
    let dir = TempDir::new("relay-remote");
    let keys = Scripted::new(1);
    let home = home_with(&dir, &["one", "old"], &keys);
    let ssh = LocalServer { keys, homes: vec![server(&dir, "one", r#"{"host":"wp.example.org","ok":false,"engine":"mysql","latency_ms":12,"message":"the database refuses the user or the password (MySQL error 1045)"}"#, 2), server(&dir, "old", "", 64)], scripts: Mutex::default() };
    fs::write(ssh.homes[1].1.join(".local/bin/azproxy"), "#!/bin/sh\necho 'azproxy: there is no command \"relay\". Run: azproxy help' >&2\nexit 64\n").unwrap();
    let done = check(&ssh, &home, &Servers::Network("main".to_string()), SITE).unwrap();
    let health = of(&done, "one").as_ref().unwrap();
    assert!(!health.ok && health.latency_ms == 12 && health.message.as_deref().unwrap().contains("1045"));
    let old = of(&done, "old").as_ref().unwrap_err();
    assert_eq!(old.code, "server-too-old", "{old:?}");
    assert!(old.message.contains("azproxy update old"), "{}", old.message);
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

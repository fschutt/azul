//! The flows of the owner's computer against two pretended servers that keep what they are told. What the scripts do on a real system is
//! tried in a container (`scripts/database_bed.sh`).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Mutex,
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;
use azworkspace_core::words::{Outcome, Words};
use serde_json::{json, Value};

use super::{super::look::tests::NEW, *};
use crate::{home::ProxyRecord, scripted::Scripted};

const SITE: &str = "wp.example.org";
const PACKAGE: &str = "mariadb-server 1:10.11.14";

#[derive(Default)]
struct State {
    /// The set-up of the database server is there.
    installed: bool,
    /// Database and, from before a restore, the other one.
    database: Option<(String, Option<String>)>,
    hash: String,
    /// What each server has for the site: the words of its last bind, and its password.
    bound: BTreeMap<String, BTreeMap<String, String>>,
    secrets: BTreeMap<(String, String), String>,
    /// The servers whose copies of the backups were deleted.
    forgot: BTreeSet<String>,
    /// Servers that do not answer, and calls of root that fail with these words.
    away: BTreeSet<String>,
    broken: BTreeMap<&'static str, &'static str>,
    /// Every call in its order.
    calls: Vec<String>,
}

struct Fake {
    keys: Scripted,
    state: Mutex<State>,
}

/// The value of a line `NAME='VALUE'`.
fn assigned(script: &str, name: &str) -> String {
    script.lines().find_map(|line| line.strip_prefix(&format!("{name}="))).map(|value| value.trim_matches('\'').to_string()).unwrap_or_default()
}

impl Fake {
    fn answer(&self, server: &str, script: &str) -> Output {
        let mut state = self.state.lock().unwrap();
        let good = |text: String| Output { stdout: text, ..Output::default() };
        if let Some(calls) = script.strip_suffix("\nAZ_STEPS\n").and_then(|script| script.split_once(STEPS)).map(|(_, calls)| calls) {
            let word = calls.lines().last().unwrap_or("").split(' ').next().unwrap_or("").trim_matches('"').to_string();
            state.calls.push(format!("{server} root {}", calls.replace('\n', "; ")));
            if let Some(why) = state.broken.get(word.as_str()) {
                return Output { code: 60, stderr: format!("AZ-NOTE=a reason\nAZ-ERROR={why}\n"), ..Output::default() };
            }
            return match word.as_str() {
                "look" => {
                    let mut text = NEW.to_string();
                    if state.installed {
                        text = text.replace("HAVE=", &format!("HAVE={PACKAGE}")).replace("OURS=0", "OURS=1").replace("LISTENS=0", "LISTENS=1");
                    }
                    if let Some((now, before)) = &state.database {
                        text.push_str(&format!("SITE={SITE} {now} 10 3 {} ok=1 at=1 bytes=5 tables=3 tested=1 why= \nBACKUP={SITE} 2026-12-20T023000Z.sql.gz 10 {}\n", before.as_deref().unwrap_or("-"), "ab".repeat(32)));
                    }
                    good(text)
                }
                "packages" => {
                    state.installed = true;
                    good(format!("VERSION={PACKAGE}\n"))
                }
                "database" => {
                    let before = Some(assigned(script, "BEFORE_DB")).filter(|name| !name.is_empty());
                    state.database = Some((assigned(script, "DB"), before));
                    state.hash = assigned(script, "HASH");
                    good(String::new())
                }
                "$LIB/backup" => good("AZ-BACKUP=2026-12-22T023000Z.sql.gz\n".to_string()),
                "record" | "if" => {
                    state.database = Some((assigned(script, "DB"), Some(assigned(script, "BEFORE_DB"))));
                    good(String::new())
                }
                "restore" => good("TABLES=3\n".to_string()),
                "remove" => {
                    state.database = None;
                    state.installed = false;
                    good(format!("KEPT={BASE}/backups/{SITE}\nSERVER=removed\n"))
                }
                "timer" | "remove_backups" => good(String::new()),
                other => panic!("no such step: {other}"),
            };
        }
        // A command of azproxy on the server.
        let line = script.lines().find(|line| line.starts_with("OUT=")).unwrap();
        let words: Vec<String> = line.split_once("\"$BIN\" ").unwrap().1.split(" --root ").next().unwrap().split(' ').map(|word| word.trim_matches('\'').to_string()).collect();
        state.calls.push(format!("{server} {}", words.join(" ")));
        let flags: BTreeMap<String, String> = words.windows(2).filter(|pair| pair[0].starts_with("--")).map(|pair| (pair[0].clone(), pair[1].clone())).collect();
        let said = |value: Value| good(format!("AZ-RC=0\nAZ-JSON={value}\nAZ-ERR=\n"));
        match (words[0].as_str(), words[1].as_str()) {
            ("database", "here") => {
                let bound = state.bound.get(server).map(|bind| {
                    let tls = if bind["--tls"] == "loopback" { "disabled" } else { bind["--tls"].as_str() };
                    json!({ "address": bind["--url"], "tls": tls, "lend": bind.get("--lend").is_some_and(|word| word == "on"), "alias": bind["--alias"], "secret": bind["--secret"], "browser": "read" })
                });
                said(json!({ "site": true, "bound": bound, "damaged": false, "copies": [{ "name": "2026-12-19T023000Z.sql.gz", "bytes": 9 }] }))
            }
            ("database", "forget") => {
                state.forgot.insert(server.to_string());
                said(json!({ "ok": true, "gone": true }))
            }
            ("set", _) => {
                let value = script.split("<<'AZ_").nth(1).unwrap().lines().nth(1).unwrap().to_string();
                state.secrets.insert((server.to_string(), flags["--secret"].clone()), value);
                said(json!({ "ok": true }))
            }
            ("relay", "bind") => {
                state.bound.insert(server.to_string(), flags);
                said(json!({ "ok": true }))
            }
            ("relay", "unbind") => {
                if let Some(bind) = state.bound.remove(server) {
                    state.secrets.remove(&(server.to_string(), bind["--secret"].clone()));
                }
                said(json!({ "ok": true }))
            }
            ("relay", "check") => {
                // The password of the server is the one whose hash the database has, and its site is on the database that is there.
                let right = state.bound.get(server).and_then(|bind| state.secrets.get(&(server.to_string(), bind["--secret"].clone()))).is_some_and(|secret| hash_of(secret) == state.hash);
                let there = state.bound.get(server).is_some_and(|bind| state.database.as_ref().is_some_and(|(now, before)| [Some(now), before.as_ref()].into_iter().flatten().any(|name| bind["--url"].ends_with(&format!("/{name}")))));
                said(json!({ "ok": right && there, "engine": "mysql", "latency_ms": 1, "message": (!(right && there)).then_some("access denied") }))
            }
            _ => panic!("{words:?}"),
        }
    }
}

impl SshTransport for Fake {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.keys.key.clone())
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        if self.state.lock().unwrap().away.contains(&target.user) {
            return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host).arg("user", &target.user));
        }
        Ok(self.answer(&target.user, script))
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        panic!("nothing is copied")
    }
}

struct Bed {
    _dir: TempDir,
    home: Home,
    fake: Fake,
}

impl Bed {
    /// The servers `one` and `two` of the network `main`, both services of the system.
    fn new() -> Bed {
        let dir = TempDir::new("db-owner");
        let keys = Scripted::new(1);
        let home = crate::relay::remote::tests::home_with(&dir, &["one", "two"], &keys);
        for name in ["one", "two"] {
            let record = ProxyRecord { mode: Mode::System, ..home.record(name).unwrap() };
            home.save_record(&record).unwrap();
        }
        Bed { _dir: dir, home, fake: Fake { keys, state: Mutex::default() } }
    }

    fn owner(&self) -> Owner<'_> {
        Owner { ssh: &self.fake, home: &self.home }
    }

    fn set_up(&self) -> Result<Done, Failure> {
        self.owner().set_up(&both(), &mut SeqRng::new(&[7; 64]), &mut |_| {})
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.fake.state.lock().unwrap()
    }

    /// The password of the database here, as `server` has it.
    fn password(&self, server: &str) -> Option<String> {
        self.state().secrets.get(&(server.to_string(), SECRET.to_string())).cloned()
    }
}

fn both() -> Ask {
    Ask { site: SITE.to_string(), server: "one".to_string(), network: Some("main".to_string()) }
}

#[test]
fn the_names_of_two_sites_never_meet() {
    let (a, b) = (names_of("a-b.example.org"), names_of("a.b.example.org"));
    assert_ne!(a, b);
    assert!(a.database.starts_with("s_a_b_example_org_"));
    let long = names_of(&format!("{}.example.org", "x".repeat(63)));
    assert!(long.database.len() <= 52 && next_name(&long.database, &long.database, None).len() <= 64);
    assert_eq!(next_name("s_x", "s_x", None), "s_x_r2");
    assert_eq!(next_name("s_x", "s_x", Some("s_x_r2")), "s_x_r3", "after a way back the other one stays as well");
    assert_eq!(next_name("s_x", "s_x_r9", Some("s_x_r8")), "s_x_r10");
}

/// The known answer of `SELECT PASSWORD('password')`.
#[test]
fn the_database_gets_the_hash_that_it_makes_itself() {
    assert_eq!(hash_of("password"), "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19");
}

#[test]
fn a_plan_names_everything_and_changes_nothing() {
    let bed = Bed::new();
    let plan = bed.owner().plan(&both()).unwrap();
    assert_eq!((plan.servers.as_slice(), plan.blocked.as_deref()), (["one".to_string(), "two".to_string()].as_slice(), None));
    let has = |kind: Kind, server: &str, part: &str| plan.items.iter().any(|item| item.kind == kind && item.server == server && item.name.contains(part));
    assert!(has(Kind::Package, "one", "mariadb-server") && has(Kind::File, "one", "90-azproxy.cnf") && has(Kind::Service, "one", "mariadb") && has(Kind::Timer, "one", "backup"));
    assert!(has(Kind::Database, "one", "s_wp_example_org_") && has(Kind::User, "one", "s_wp_example_org_") && has(Kind::Site, "one", SITE) && has(Kind::Site, "two", SITE) && has(Kind::Secret, "two", SECRET));
    assert!(!plan.items.iter().any(|item| item.server == "two" && matches!(item.kind, Kind::Package | Kind::File | Kind::Service)), "the other server gets no database");
    assert_eq!(plan.notes, [Note::Empty], "what the site has now stays behind");
    let calls = bed.state().calls.clone();
    assert!(calls.iter().all(|call| call.ends_with("root look") || call.contains("database here")), "{calls:?}");
}

#[test]
fn a_site_gets_its_database_on_every_server_with_one_password_that_nobody_sees() {
    let bed = Bed::new();
    let mut steps = Vec::new();
    let done = bed.owner().set_up(&both(), &mut SeqRng::new(&[7; 64]), &mut |step| steps.push(step.word)).unwrap();
    assert_eq!((done.servers.len(), done.missed.len(), done.backup.as_deref()), (2, 0, Some("2026-12-22T023000Z.sql.gz")));
    assert_eq!(steps, ["look", "packages", "database", "connect", "backup", "check"]);
    let password = bed.password("one").unwrap();
    assert_eq!(bed.password("two").as_ref(), Some(&password));
    let state = bed.state();
    assert!(password.len() == 48 && state.hash == hash_of(&password));
    assert!(state.calls.iter().all(|call| !call.contains(&password)), "the password is in no command line");
    let name = names_of(SITE).database;
    let (one, two) = (&state.bound["one"], &state.bound["two"]);
    assert_eq!((one["--tls"].as_str(), one["--lend"].as_str(), two["--tls"].as_str(), two.get("--lend")), ("loopback", "on", "link:one", None));
    assert_eq!(one["--url"], format!("mysql://{name}@127.0.0.1:3306/{name}"));
    assert_eq!(one["--url"], two["--url"]);
    // The packages come before anything of the site is touched, the backup after all of it.
    let at = |part: &str| state.calls.iter().position(|call| call.contains(part)).unwrap();
    assert!(at("root packages") < at("set --site") && at("set --site") < at("root database") && at("root database") < at("relay bind") && at("relay bind") < at("root timer"));
}

#[test]
fn a_second_run_changes_no_password_and_brings_a_server_in_that_was_away() {
    let bed = Bed::new();
    bed.state().away.insert("two".to_string());
    let done = bed.set_up().unwrap();
    assert_eq!((done.servers.as_slice(), done.missed[0].0.as_str()), (["one".to_string()].as_slice(), "two"));
    bed.state().away.clear();
    let first = bed.password("one");
    let done = bed.owner().set_up(&both(), &mut SeqRng::new(&[9; 64]), &mut |_| {}).unwrap();
    assert_eq!((done.servers.len(), done.missed.len()), (2, 0));
    let second = bed.password("one");
    assert!(second != first && bed.password("two") == second, "two never had the first one");
    bed.state().calls.clear();
    let done = bed.owner().set_up(&both(), &mut SeqRng::new(&[11; 64]), &mut |_| {}).unwrap();
    assert_eq!(done.servers.len(), 2);
    assert_eq!(bed.password("one"), second);
    assert!(bed.state().calls.iter().all(|call| !call.contains("bind") && !call.contains("set --site")), "{:?}", bed.state().calls);
}

#[test]
fn a_server_with_a_database_of_somebody_else_is_left_alone() {
    let bed = Bed::new();
    bed.state().broken.insert("packages", "not-ours");
    let failure = bed.set_up().unwrap_err();
    assert_eq!(failure.code, "database-not-ours");
    assert!(failure.message.starts_with("one: ") && failure.message.contains("left alone") && failure.message.contains("a reason"), "{}", failure.message);
    let state = bed.state();
    assert!(state.bound.is_empty() && state.secrets.is_empty());
}

#[test]
fn a_restore_moves_the_site_to_a_new_database_and_the_way_back_is_the_one_before() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    let name = names_of(SITE).database;
    let mut steps = Vec::new();
    let done = bed.owner().restore(&both(), "2026-12-20T023000Z.sql.gz", false, &mut |step| steps.push(step.word)).unwrap();
    assert_eq!((done.servers.len(), done.missed.len(), steps.as_slice()), (2, 0, ["backup", "load", "connect", "check"].as_slice()));
    assert_eq!(bed.state().database, Some((format!("{name}_r2"), Some(name.clone()))));
    assert!(bed.state().bound.values().all(|bind| bind["--url"].ends_with(&format!("/{name}_r2"))));
    // What was there was saved before the backup was loaded.
    let calls = bed.state().calls.clone();
    let at = |part: &str| calls.iter().rposition(|call| call.contains(part)).unwrap();
    assert!(at("/backup\" --no-test") < at("root restore"), "{calls:?}");
    let back = bed.owner().go_back(&both(), &mut |_| {}).unwrap();
    assert_eq!((back.servers.len(), bed.state().database.clone()), (2, Some((name.clone(), Some(format!("{name}_r2"))))));
    assert!(bed.owner().restore(&both(), "../../etc/passwd", false, &mut |_| {}).is_err());
}

#[test]
fn a_restore_that_fails_leaves_the_site_where_it_is() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    let now = |bed: &Bed| {
        let state = bed.state();
        (state.bound.clone(), state.database.clone())
    };
    let before = now(&bed);
    for word in ["$LIB/backup", "restore"] {
        bed.state().broken = BTreeMap::from([(word, if word == "restore" { "restore" } else { "backup" })]);
        assert!(bed.owner().restore(&both(), "2026-12-20T023000Z.sql.gz", false, &mut |_| {}).is_err());
        assert_eq!(now(&bed), before);
    }
}

#[test]
fn a_removal_makes_a_last_backup_and_touches_no_site_that_has_moved_on() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    // The site of the second server is on another database by now.
    bed.state().bound.get_mut("two").unwrap().insert("--url".to_string(), "mysql://u@db.example.org:3306/blog".to_string());
    let done = bed.owner().remove(&both(), false, &mut |_| {}).unwrap();
    assert_eq!((done.backup.is_some(), done.kept.as_deref(), done.server_gone), (true, Some("/var/lib/azproxy-database/backups/wp.example.org"), true));
    let state = bed.state();
    assert!(!state.bound.contains_key("one") && state.bound.contains_key("two"));
    let at = |part: &str| state.calls.iter().rposition(|call| call.contains(part)).unwrap();
    assert!(at("/backup\"") < at("one relay unbind") && at("one relay unbind") < at("root remove"));
    drop(state);
    assert_eq!(bed.owner().remove(&both(), false, &mut |_| {}).unwrap_err().code, "database-none");
}

/// Server `one` was lost and is back: the site is on a database of `two` by now, which has the same name. The old one goes alone.
#[test]
fn a_removal_of_the_old_database_leaves_the_site_on_the_new_one_of_the_same_name() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    for (server, way) in [("one", "link:two"), ("two", "loopback")] {
        bed.state().bound.get_mut(server).unwrap().insert("--tls".to_string(), way.to_string());
    }
    let before = bed.state().bound.clone();
    bed.owner().remove(&both(), false, &mut |_| {}).unwrap();
    assert_eq!(bed.state().bound, before);
}

#[test]
fn without_a_last_backup_nothing_is_removed() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    bed.state().broken.insert("$LIB/backup", "backup");
    assert!(bed.owner().remove(&both(), false, &mut |_| {}).is_err());
    assert_eq!(bed.state().bound.len(), 2);
    assert!(bed.state().database.is_some());
}

#[test]
fn a_service_of_a_user_and_a_server_of_another_network_are_refused_before_anything_is_sent() {
    let bed = Bed::new();
    let record = ProxyRecord { mode: Mode::User, ..bed.home.record("one").unwrap() };
    bed.home.save_record(&record).unwrap();
    assert_eq!(bed.set_up().unwrap_err().code, "database-user-mode");
    assert!(bed.owner().plan(&Ask { network: Some("other".to_string()), ..both() }).is_err());
    assert!(bed.owner().plan(&Ask { site: "../x".to_string(), ..both() }).is_err());
    assert!(bed.state().calls.is_empty());
}

/// The site has a database at a provider, whose password goes by the name everybody uses. Whatever breaks off, it is as before.
#[test]
fn a_set_up_that_breaks_off_leaves_the_database_of_before_and_its_password() {
    let elsewhere = BTreeMap::from([("--url", "mysql://u@db.example.net:4000/blog"), ("--tls", "system"), ("--alias", "main"), ("--secret", "DB_PASSWORD")].map(|(name, value)| (name.to_string(), value.to_string())));
    for broken in ["packages", "database"] {
        let bed = Bed::new();
        for server in ["one", "two"] {
            bed.state().bound.insert(server.to_string(), elsewhere.clone());
            bed.state().secrets.insert((server.to_string(), "DB_PASSWORD".to_string()), "of the provider".to_string());
        }
        // The copy of the owner, in the folder of an earlier version, is the only one in the world.
        let own = bed.home.dir().join("secrets").join(SITE).join("DB_PASSWORD");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "of the provider").unwrap();
        bed.state().broken.insert(broken, "sql");
        assert!(bed.set_up().is_err());
        for server in ["one", "two"] {
            assert_eq!(bed.state().bound[server], elsewhere, "{broken}");
            assert_eq!(bed.state().secrets[&(server.to_string(), "DB_PASSWORD".to_string())], "of the provider", "{broken}");
        }
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "of the provider", "{broken}");
        // And when it goes through, the old password stays for the way back.
        bed.state().broken.clear();
        assert_eq!(bed.set_up().unwrap().servers.len(), 2);
        assert_eq!(bed.state().secrets[&("one".to_string(), "DB_PASSWORD".to_string())], "of the provider");
    }
}

#[test]
fn a_new_password_that_did_not_reach_the_database_is_said() {
    let bed = Bed::new();
    bed.state().away.insert("two".to_string());
    bed.set_up().unwrap();
    bed.state().away.clear();
    bed.state().broken.insert("database", "sql");
    let failure = bed.set_up().unwrap_err();
    assert!(failure.message.contains("run it again"), "{}", failure.message);
}

#[test]
fn the_copies_on_the_other_servers_go_only_when_the_backups_are_to_go() {
    for all in [false, true] {
        let bed = Bed::new();
        bed.set_up().unwrap();
        bed.owner().remove(&both(), all, &mut |_| {}).unwrap();
        assert_eq!(bed.state().forgot.len(), if all { 2 } else { 0 });
    }
}

/// The site of `one` has moved to a database on `two`: `one` holds copies of that one's backups by now, and `two` the old copies of `one`.
#[test]
fn the_copies_of_another_database_stay_when_the_backups_of_the_old_one_go() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    for (server, way) in [("one", "link:two"), ("two", "loopback")] {
        bed.state().bound.get_mut(server).unwrap().insert("--tls".to_string(), way.to_string());
    }
    let done = bed.owner().remove(&both(), true, &mut |_| {}).unwrap();
    assert!(done.missed.is_empty());
    assert_eq!(bed.state().forgot, BTreeSet::from(["two".to_string()]));
}

#[test]
fn a_server_that_was_off_loses_its_copies_at_the_next_call() {
    let bed = Bed::new();
    bed.set_up().unwrap();
    bed.state().away.insert("two".to_string());
    let done = bed.owner().remove(&both(), true, &mut |_| {}).unwrap();
    assert_eq!((done.missed.len(), done.missed[0].0.as_str()), (1, "two"));
    bed.state().away.clear();
    assert!(bed.state().database.is_none());
    let done = bed.owner().remove(&both(), true, &mut |_| {}).unwrap();
    assert!(done.missed.is_empty() && bed.state().forgot.contains("two"));
    assert_eq!(bed.owner().remove(&both(), false, &mut |_| {}).unwrap_err().code, "database-none");
}

/// The functions of `steps.sh` about data that lies there, run by a real shell on folders of the test. `PACKAGE` stands for what is installed.
#[cfg(target_os = "linux")]
#[test]
fn data_is_taken_only_when_azproxy_made_it_and_nobody_worked_on_it_since() {
    let dir = TempDir::new("db-data");
    let (base, data) = (dir.path().join("base"), dir.path().join("mysql"));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let steps = STEPS.replace("/var/lib/azproxy-database", &base.display().to_string()).replace("DATA=/var/lib/mysql", &format!("DATA={}", data.display()));
    let ask = |package: &str, calls: &str| {
        let ran = crate::shells::run(&format!("{steps}\nhave() {{ printf '%s' '{package}'; }}\n{calls}\nif left_data; then echo foreign; else echo free; fi\n"));
        assert_eq!(ran.status, 0, "{}", ran.stderr);
        ran.stdout.trim().to_string()
    };
    assert_eq!(ask("", ""), "free", "an empty folder");
    std::fs::create_dir(data.join("lost+found")).unwrap();
    assert_eq!(ask("", ""), "free");
    std::fs::write(data.join("ibdata1"), "rows of somebody").unwrap();
    assert_eq!(ask("", ""), "foreign");
    assert_eq!(ask("mariadb-server 1:10.11", ""), "free", "a package that is there is another question");
    // azproxy's own server was removed.
    std::fs::write(base.join("made"), "packages").unwrap();
    assert_eq!(ask("", "leave"), "free");
    assert!(!base.join("made").exists());
    // Somebody ran a server of his own on it afterwards, and removed it.
    std::fs::write(data.join("ibdata1"), "more rows of somebody else").unwrap();
    assert_eq!(ask("", ""), "foreign");
    // An install that failed leaves no word that a server which comes later is azproxy's; one that is there keeps it.
    std::fs::write(base.join("made"), "packages").unwrap();
    assert_eq!(ask("mariadb-server 1:10.11", "undone"), "free");
    assert!(base.join("made").exists());
    assert_eq!(ask("", "undone"), "free");
    assert!(!base.join("made").exists());
}

/// apt takes no package away to make room, and nobody's data is started on.
#[test]
fn the_packages_are_installed_without_taking_anything_away() {
    let installs: Vec<&str> = STEPS.lines().filter(|line| line.contains("quiet apt-get") && line.contains(" install ")).collect();
    assert_eq!(installs.len(), 2, "one for the set-up, one for the update");
    assert!(installs.iter().all(|line| line.contains("--no-remove")), "{installs:?}");
    let at = |part: &str| STEPS.find(part).unwrap();
    assert!(at("if left_data; then fail data-left") < at("install mariadb-server"));
}

/// The words of the scripts each have a sentence: a person never reads the word alone.
#[test]
fn every_error_of_the_scripts_has_a_sentence() {
    for text in [STEPS, NIGHTLY] {
        let words = text.split("fail ").skip(1).chain(text.split("note ").skip(1)).chain(text.split("AZ-ERROR=").skip(1)).filter_map(|rest| rest.split(|letter: char| !letter.is_ascii_lowercase() && letter != '-').next()).filter(|word| !word.is_empty());
        for word in words.filter(|word| !["reason"].contains(word)) {
            assert!(sentence(word).is_some(), "{word}");
        }
    }
}

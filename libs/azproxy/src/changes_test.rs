use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    cli::{run as cli, Input, Vars},
    commands,
    control,
    keychain::Keychain,
};

const NOW: u64 = 1_800_000_000;
const SITE: &str = "wp.example.org";
const PASSWORD: &str = "hunter2-of-the-database";

struct Bench {
    dir: TempDir,
    store: Store,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-changes");
    let store = Store::new(dir.path().join("r"));
    commands::keygen(store.root(), commands::Keys::Missing, &mut Vec::new()).unwrap();
    store.ensure_site(SITE).unwrap();
    Bench { dir, store }
}

impl Bench {
    fn go(&self, stdin: &'static str, line: &str) -> (i32, String, String) {
        let vars = Vars::new(vec![("USER".to_string(), "root".to_string()), ("SUDO_USER".to_string(), "ada".to_string())]);
        let env = Env { home: Some(self.dir.path().join("home")), keychain: Keychain::files(), exe_dir: None, #[cfg(feature = "install")] ssh: None, ssh_dir: None, host_name: None, vars, resolve: None, now: NOW, stdin: Some(Input::new(move |cap| Ok(stdin.as_bytes()[..stdin.len().min(cap)].to_vec()))), allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, colour: false };
        let words: Vec<String> = line.split_whitespace().map(|word| word.replace("ROOT", &self.store.root().display().to_string())).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = cli(&words, &env, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    fn log(&self) -> Log {
        read(self.store.root(), None, MOST).unwrap()
    }
}

fn row(entry: &Entry) -> (&str, &str, &str, &str) {
    (entry.what.as_str(), entry.site.as_str(), entry.name.as_str(), entry.who.as_str())
}

#[test]
fn a_command_on_the_server_is_noted_with_the_login_and_a_secret_by_its_name_only() {
    let bench = bench();
    assert_eq!(bench.go("", "changes --root ROOT"), (0, "no change is written down yet\n".to_string(), String::new()));
    for (stdin, line) in [
        (PASSWORD, "set --site wp.example.org --secret DB_PASSWORD --root ROOT"),
        ("", "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@db.example.org/blog --access ro --secret DB_PASSWORD"),
        ("", "relay statements --site wp.example.org --root ROOT"),
        ("", "relay settings --site wp.example.org --root ROOT"),
        ("", "relay unbind --site wp.example.org --root ROOT"),
    ] {
        let (code, _, err) = bench.go(stdin, line);
        assert_eq!(code, 0, "{line}: {err}");
    }
    let log = bench.log();
    assert_eq!(log.broken, None);
    // The newest first; a command that only reads is not in it.
    assert_eq!(log.entries.iter().map(row).collect::<Vec<_>>(), [
        ("no-database", SITE, "", "login ada"),
        ("database", SITE, "main", "login ada"),
        ("secret", SITE, "DB_PASSWORD", "login ada"),
    ]);
    // A command that is refused changes nothing.
    assert_ne!(bench.go("", "relay enable --site wp.example.org --root ROOT --id nobody").0, 0);
    assert_eq!(bench.log(), log);
    for entry in std::fs::read_dir(bench.store.root().join("control")).unwrap().flatten() {
        let text = std::fs::read(entry.path()).unwrap();
        assert!(!String::from_utf8_lossy(&text).contains(PASSWORD), "{}", entry.path().display());
    }
}

#[test]
fn a_signed_record_is_noted_with_the_key_that_signed_it() {
    let bench = bench();
    let (public, secret) = records::generate_control_key(&mut OsRng).unwrap();
    let file = bench.dir.path().join("owner.pub");
    std::fs::write(&file, records::public_text(&public)).unwrap();
    assert_eq!(bench.go("", &format!("trust {} --root ROOT", file.display())).0, 0);
    assert_eq!(bench.go("", &format!("trust {} --root ROOT", file.display())).0, 0, "the same key again changes nothing");
    let proxy = records::fingerprint(&bench.store.bridge_public().unwrap());
    let signed = |seq: u64, body: Body| records::sign(&secret, &Record { proxy: proxy.clone(), seq, issued: NOW, until: None, body }, NOW, &mut OsRng).unwrap();
    let host = SITE.to_string();
    let bundle = records::bundle_text(&[
        signed(1, Body::Proxy { limits: vec![("memory-mb".to_string(), 256)] }),
        signed(1, Body::Page { host: host.clone(), state: PageState::Staged }),
        signed(1, Body::Rollout { host: host.clone(), new: [7; 32], old: Some([8; 32]), percent: 25 }),
        signed(1, Body::Approval { host: host.clone(), build: Some(records::ApprovedBuild { publisher: [9; 32], root: [7; 32], later: true }) }),
        signed(2, Body::Page { host: host.clone(), state: PageState::Removed }),
        // Played again: refused, and not in the log.
        signed(2, Body::Page { host, state: PageState::Removed }),
    ]);
    let report = control::apply(&bench.store, &bundle, NOW).unwrap();
    assert_eq!((report.applied, report.refused), (5, 1), "{:?}", report.lines);
    let log = bench.log();
    let who = owner(&public);
    assert!(who.starts_with("control key ") && who.len() == 12 + KEY_DIGITS, "{who}");
    assert_eq!(log.entries.iter().map(row).collect::<Vec<_>>(), [
        ("removed", SITE, "", who.as_str()),
        ("approval", SITE, "070707070707", who.as_str()),
        ("share", SITE, "070707070707", who.as_str()),
        ("mode", SITE, "staged", who.as_str()),
        ("settings", "", "", who.as_str()),
        ("owner-key", "", who.as_str(), "login ada"),
    ]);
    assert!(log.entries[2].more.starts_with("25 %; signed ") && log.entries[4].more.starts_with("memory-mb=256; signed "), "{log:?}");
}

#[test]
fn a_line_that_was_changed_or_taken_out_is_said() {
    let bench = bench();
    for number in 1..=3u64 {
        note(bench.store.root(), NOW + number, &Change { who: "login ada", what: what::SECRET, site: SITE, name: &format!("S{number}"), more: "" }).unwrap();
    }
    let file = file_of(bench.store.root());
    let whole = std::fs::read_to_string(&file).unwrap();
    assert_eq!(bench.go("", "changes --root ROOT").0, 0);
    for bad in [whole.replace("login ada", "login eve"), whole.lines().filter(|line| !line.contains("S2")).map(|line| format!("{line}\n")).collect(), whole.lines().take(2).map(|line| format!("{line}\n")).collect::<String>()] {
        std::fs::write(&file, bad).unwrap();
        assert!(bench.log().broken.is_some());
        let (code, out, _) = bench.go("", "changes --root ROOT");
        assert_eq!(code, exit::REFUSED);
        assert!(out.contains("the log was changed"), "{out}");
    }
    // The last state is one whose end was cut off. The next change makes the chain whole again and says so, for every site.
    note(bench.store.root(), NOW + 9, &Change { who: "login ada", what: what::SECRET, site: "other.example.org", name: "S9", more: "" }).unwrap();
    let log = read(bench.store.root(), Some(SITE), MOST).unwrap();
    assert_eq!(log.entries.iter().map(|entry| (entry.what.as_str(), entry.more.as_str())).next(), Some(("audit", "AZ_AUDIT_CUT")), "{log:?}");
}

/// A folder that cannot be written costs the line and not the change, and nothing ends by it.
#[test]
fn a_line_that_cannot_be_written_is_an_error_and_no_end() {
    let bench = bench();
    let folder = bench.store.root().join("control");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, "a file where the folder should be").unwrap();
    let change = Change { who: "azproxy", what: what::VERSION, site: SITE, name: "7", more: "" };
    assert!(note(bench.store.root(), NOW, &change).is_err());
    note_or_say(bench.store.root(), NOW, &change);
    assert_eq!(bench.go(PASSWORD, "set --site wp.example.org --secret DB_PASSWORD --root ROOT").0, 0);
}

/// The service, a push and a command write at the same time.
#[test]
fn many_programs_write_one_chain() {
    let bench = bench();
    std::thread::scope(|scope| {
        for thread in 0..4u64 {
            let root = bench.store.root();
            scope.spawn(move || {
                for number in 0..10u64 {
                    note(root, NOW + number, &Change { who: "azproxy", what: what::VERSION, site: SITE, name: &format!("{thread}-{number}"), more: "" }).unwrap();
                }
            });
        }
    });
    let log = bench.log();
    assert_eq!((log.entries.len(), log.broken), (40, None));
    assert_eq!(read(bench.store.root(), Some("other.example.org"), 10).unwrap().entries, []);
    assert_eq!(read(bench.store.root(), Some(SITE), 3).unwrap().entries.iter().map(|entry| entry.seq).collect::<Vec<_>>(), [40, 39, 38]);
}

#[test]
fn the_logs_of_two_servers_are_one_list_and_a_file() {
    let entry = |seq: u64, at: u64, name: &str| Entry { seq, at, who: "login ada".to_string(), what: "secret".to_string(), site: SITE.to_string(), name: name.to_string(), more: String::new(), hash: "ab".to_string() };
    let logs = [
        Log { server: "web1".to_string(), broken: None, entries: vec![entry(2, NOW + 9, "=B"), entry(1, NOW, "A")] },
        Log { server: "web2".to_string(), broken: Some("line 3".to_string()), entries: vec![entry(7, NOW + 5, "C")] },
    ];
    assert_eq!(joined(&logs).iter().map(|(server, entry)| (*server, entry.name.as_str())).collect::<Vec<_>>(), [("web1", "=B"), ("web2", "C"), ("web1", "A")]);
    let text = csv(&logs);
    assert_eq!(text.lines().nth(1), Some("2027-01-15T08:00:09Z,web1,wp.example.org,secret,\"'=B\",login ada,,2,ab"));
    let said = table(&logs, &["web3: not reached, nothing was sent: it is off".to_string()]);
    assert!(said.contains("web2: the log was changed by somebody else: line 3\nweb3: not reached, nothing was sent: it is off\n"), "{said}");
    for log in &logs {
        assert_eq!(Log::of_json(&log.to_json()).as_ref(), Some(log));
    }
    assert_eq!(Log::of_json(&json!({ "format": 2 })), None);
    assert_eq!(Log::of_json(&json!({ "format": 1, "server": "", "entries": [[1, 2]] })), None);
    // A long log fits into an answer: the newest changes stay.
    let long = Log { entries: (0..5_000).rev().map(|seq| Entry { more: "x".repeat(250), ..entry(seq, NOW, "S") }).collect(), ..Log::default() };
    let text = json_of(&long);
    assert!(text.len() <= MOST_JSON);
    let back = Log::of_json(&serde_json::from_str(&text).unwrap()).unwrap();
    assert!(back.entries.len() >= 1_000 && back.entries[0].seq == 4_999);
}

#[cfg(all(feature = "install", unix))]
#[test]
fn a_network_is_asked_server_by_server() {
    use crate::{
        relay::remote::{tests::{home_with, server, LocalServer}, Servers},
        scripted::Scripted,
    };
    let dir = TempDir::new("azproxy-changes-net");
    let keys = Scripted::new(1);
    let of = |number: u64| json_of(&Log { entries: vec![Entry { seq: number, at: NOW + number, what: "secret".to_string(), ..Entry::default() }], ..Log::default() });
    let homes = vec![server(&dir, "web1", &of(1), 0), server(&dir, "web2", &of(2), 0)];
    let home = home_with(&dir, &["web1", "web2", "web3"], &keys);
    let ssh = LocalServer { keys, homes, scripts: std::sync::Mutex::default() };
    let answers = fetch(&ssh, &home, &Servers::Network("main".to_string()), Some(SITE), 50).unwrap();
    let logs: Vec<Log> = answers.split().done.into_iter().map(|(_, log)| log.clone()).collect();
    assert_eq!(joined(&logs).iter().map(|(server, entry)| (*server, entry.seq)).collect::<Vec<_>>(), [("web2", 2), ("web1", 1)]);
    assert_eq!((answers.split().others, answers.end().code()), (vec!["web3"], 75));
    let asked = std::fs::read_to_string(dir.path().join("web1/args")).unwrap();
    assert!(asked.starts_with("changes\n--limit\n50\n--json\n--site\nwp.example.org\n--root\n"), "{asked}");
}

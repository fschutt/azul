use std::{
    net::TcpListener,
    os::unix::{fs::PermissionsExt, net::UnixStream},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::relay::store::{approve_statement, disable_statement, save_config, BrowserAccess};

const HOST: &str = "wp.example.org";

struct Rig {
    dir: TempDir,
    store: Store,
    shared: Shared,
    service: Service,
    said: Vec<String>,
}

fn rig() -> Rig {
    let dir = TempDir::new("service");
    let store = Store::new(dir.path().join("r")).ensure_site(HOST).unwrap();
    Rig { dir, store, shared: Shared::new(None), service: Service::default(), said: Vec::new() }
}

impl Rig {
    fn look(&mut self) {
        let said = &mut self.said;
        self.service.look(&self.store, &self.shared, None, 1_000, &mut |line| said.push(line.to_string()));
    }

    fn secret(&self, name: &str, value: &str) {
        write_secret(self.store.proxy_root(), HOST, name, value.as_bytes()).unwrap();
    }

    fn bind(&self, port: u16) {
        let cfg = RelayConfig { site: HOST.to_string(), engine: BackendKind::MySql, mode: RelayMode::Text, address: Some(format!("mysql://u@127.0.0.1:{port}/wp")), secret_name: "DB_PASSWORD".to_string(), tls: crate::relay::backend::TlsMode::Disabled, browser: BrowserAccess::Read, ..RelayConfig::default() };
        save_config(&self.store.relay_dir(), &cfg).unwrap();
    }

    fn front_target_is_shut(&self) -> bool {
        self.service.front.as_ref().unwrap().target().is_err()
    }

    fn state(&self) -> ServiceState {
        ServiceState::load(&self.store.relay_state_file()).unwrap()
    }

    fn until(&mut self, what: &str, check: impl Fn(&ServiceState) -> bool) -> ServiceState {
        for _ in 0..300 {
            self.look();
            let state = self.state();
            if check(&state) {
                return state;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("not within six seconds: {what}: {:?}", self.state());
    }
}

fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Review row 16, and the life of a relay: the door is there before an app needs it, whatever the state of the database.
#[test]
fn the_relay_follows_its_files_and_the_door_is_open_before_the_database_answers() {
    let mut rig = rig();
    rig.look();
    assert!(rig.shared.relay().is_none() && !rig.store.relay_state_file().exists() && rig.said.is_empty(), "a site without a database has no relay");

    let port = closed_port();
    rig.bind(port);
    rig.look();
    let relay = rig.shared.relay().unwrap();
    let link = relay.app().unwrap().clone();
    assert!(relay.visitors().is_none() && UnixStream::connect(&link.socket).is_ok(), "no secret yet, and the door is open");
    assert!(rig.state().note.contains("the secret DB_PASSWORD of wp.example.org is not set"), "{:?}", rig.state());
    assert_eq!((link.user.as_str(), link.database.as_str(), link.password.len()), ("azl", "wp", 64));
    assert!(link.socket.as_os_str().len() <= 107 || rig.dir.path().as_os_str().len() > 60);

    rig.secret("DB_PASSWORD", "pw");
    let state = rig.until("the refused connection is said", |state| state.note.contains("nothing listens"));
    assert_eq!(state.word, Word::Failed);
    assert!(rig.shared.relay().unwrap().visitors().is_some());
    assert_eq!(rig.shared.relay().unwrap().app().unwrap().id(), link.id(), "the app keeps its way: only the password of the database changed");

    // Another database is another way: the app has to start again.
    let text = std::fs::read_to_string(rig.store.relay_dir().join("config.toml")).unwrap();
    std::fs::write(rig.store.relay_dir().join("config.toml"), text.replace("/wp\"", "/other\"")).unwrap();
    rig.look();
    assert_ne!(rig.shared.relay().unwrap().app().unwrap().id(), link.id());

    // A new start of the proxy: the same password for the app that runs still.
    rig.service = Service::default();
    rig.shared.set_relay(None);
    rig.look();
    assert_eq!(rig.shared.relay().unwrap().app().unwrap().password, link.password);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&rig.store.proxy_root().join("secrets").join(HOST).join(APP_SECRET)), 0o600);

    // The socket was taken away: the next look opens the door again.
    std::fs::remove_file(&link.socket).unwrap();
    rig.look();
    assert!(UnixStream::connect(&link.socket).is_ok());

    std::fs::remove_file(rig.store.relay_dir().join("config.toml")).unwrap();
    rig.look();
    assert!(rig.shared.relay().is_none() && !link.socket.exists() && !rig.store.relay_state_file().exists());
}

/// Review row 15: the emergency stop of the owner reaches a relay that runs, and a list that cannot be read stops it.
#[test]
fn a_statement_that_is_disabled_is_refused_at_the_next_look() {
    let mut rig = rig();
    rig.bind(closed_port());
    rig.secret("DB_PASSWORD", "pw");
    let entry = approve_statement(&rig.store.relay_dir(), "SELECT id FROM t WHERE a = ?", "one", "main", BackendKind::MySql, &[3; 32]).unwrap();
    rig.look();
    let ask = |rig: &Rig| {
        let relay = rig.shared.relay().unwrap();
        let answer = relay.visitors().unwrap().handle_http(format!("{{\"handle\":\"{}\",\"args\":[1]}}", entry.handle).as_bytes(), &crate::relay::VisitorClaims::anonymous());
        String::from_utf8(answer.body).unwrap()
    };
    assert!(ask(&rig).contains("AZ_BACKEND_IO"), "it runs, and the database is away: {}", ask(&rig));
    disable_statement(&rig.store.relay_dir(), &entry.id).unwrap();
    rig.look();
    assert!(ask(&rig).contains("AZ_DENIED_DISABLED"), "{}", ask(&rig));
    std::fs::write(rig.store.relay_dir().join("disabled.txt"), [0xFF, 0xFE]).unwrap();
    rig.look();
    assert!(ask(&rig).contains("AZ_DENIED_HANDLE"), "nothing runs for a visitor while the list of refusals is not known: {}", ask(&rig));
    assert!(rig.state().word == Word::Failed && rig.state().note.contains("disabled.txt"), "{:?}", rig.state());
    assert!(rig.shared.relay().unwrap().app().is_some(), "the app of the site keeps its database");
    // An audit log that cannot be opened is the same: nothing runs that nobody can note, and the app goes on.
    std::fs::write(rig.store.relay_dir().join("disabled.txt"), "").unwrap();
    // The thread of the relay before may still write the file, so there is a folder in its place.
    let anchor = rig.store.relay_dir().join("audit.jsonl.anchor");
    while !anchor.is_dir() {
        let _ = std::fs::remove_file(&anchor);
        let _ = std::fs::create_dir(&anchor);
    }
    rig.service = Service::default();
    rig.shared.set_relay(None);
    rig.look();
    assert!(ask(&rig).contains("AZ_DENIED_BROWSER"), "{}", ask(&rig));
    assert!(rig.state().note.contains("audit log") && rig.shared.relay().unwrap().app().is_some(), "{:?}", rig.state());
    // It is tried again by itself.
    std::fs::remove_dir(&anchor).unwrap();
    rig.until("the log is open", |state| !state.note.contains("audit log"));
    assert!(ask(&rig).contains("AZ_BACKEND_IO"), "{}", ask(&rig));
}

#[test]
fn a_configuration_that_cannot_be_used_is_named_and_closes_the_visitors_way() {
    let mut rig = rig();
    rig.bind(closed_port());
    rig.secret("DB_PASSWORD", "pw");
    rig.look();
    let path = rig.store.relay_dir().join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    for (from, to, why) in [("engine = \"mysql\"", "engine = \"nothing\"", "engine"), ("127.0.0.1", "db.example.org", "plaintext"), ("mysql://u@", "mysql://", "user is missing")] {
        std::fs::write(&path, text.replace(from, to)).unwrap();
        rig.look();
        assert!(rig.shared.relay().unwrap().visitors().is_none(), "{to}");
        assert!(rig.state().word == Word::Failed && rig.state().note.contains(why), "{to}: {:?}", rig.state());
    }
    std::fs::write(&path, &text).unwrap();
    rig.look();
    assert!(rig.shared.relay().unwrap().visitors().is_some());
}

fn way(rig: &Rig) -> AppWay {
    rig.shared.relay().unwrap().way().clone()
}

fn id(rig: &Rig) -> Option<String> {
    rig.shared.relay().unwrap().app().map(RelayLink::id)
}

/// Lifecycle review of f1aafbdd26, row 1: a door that does not open was read as "the app does not use this database", and a WordPress that
/// ran on MySQL was started on its file of SQLite.
#[test]
fn an_app_whose_door_does_not_open_waits_and_the_door_is_tried_again() {
    type Step = fn(&Rig);
    let password = |rig: &Rig| rig.store.proxy_root().join("secrets").join(HOST).join(APP_SECRET);
    let faults: [(&str, Step, Step); 2] = [
        ("the password can be read by others", |rig| {
            write_secret(rig.store.proxy_root(), HOST, APP_SECRET, "p".repeat(64).as_bytes()).unwrap();
            std::fs::set_permissions(rig.store.proxy_root().join("secrets").join(HOST).join(APP_SECRET), std::fs::Permissions::from_mode(0o644)).unwrap();
        }, |rig| std::fs::set_permissions(rig.store.proxy_root().join("secrets").join(HOST).join(APP_SECRET), std::fs::Permissions::from_mode(0o600)).unwrap()),
        ("the folder of the sockets is a file", |rig| std::fs::write(rig.store.proxy_root().join("relay"), "x").unwrap(), |rig| std::fs::remove_file(rig.store.proxy_root().join("relay")).unwrap()),
    ];
    for (what, break_it, repair) in faults {
        let mut rig = rig();
        rig.bind(closed_port());
        rig.secret("DB_PASSWORD", "pw");
        break_it(&rig);
        for _ in 0..3 {
            rig.look();
            assert!(matches!(way(&rig), AppWay::Shut(_)) && rig.state().word == Word::Failed, "{what}: {:?}", way(&rig));
        }
        repair(&rig);
        rig.until(what, |_| true);
        for _ in 0..300 {
            if id(&rig).is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
            rig.look();
        }
        assert!(matches!(way(&rig), AppWay::Door(_)), "{what}: {:?}", rig.state());
        // The door is open: what happens to the file of the password later changes nothing for the app that knows it.
        let before = id(&rig);
        std::fs::set_permissions(password(&rig), std::fs::Permissions::from_mode(0o644)).unwrap();
        approve_statement(&rig.store.relay_dir(), "SELECT id FROM t WHERE a = ?", "one", "main", BackendKind::MySql, &[3; 32]).unwrap();
        rig.look();
        assert_eq!(id(&rig), before, "{what}: {:?}", rig.state());
    }
}

/// Another program on the socket: the door is not open, and nobody takes the socket away from it.
#[test]
fn a_socket_in_use_shuts_the_door_until_it_is_free() {
    let mut rig = rig();
    rig.bind(closed_port());
    rig.secret("DB_PASSWORD", "pw");
    let socket = rig.store.relay_socket(HOST);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let other = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    rig.look();
    assert!(matches!(way(&rig), AppWay::Shut(why) if why.contains("in use")), "{:?}", way(&rig));
    drop(other);
    for _ in 0..300 {
        if id(&rig).is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
        rig.look();
    }
    panic!("{:?}", rig.state());
}

/// Lifecycle review of f1aafbdd26, rows 1 (second part), 2 and 3: a fault of the configuration, or one that concerns visitors only, leaves
/// the app alone.
#[test]
fn an_app_that_runs_keeps_its_database_whatever_happens_to_the_configuration() {
    let mut rig = rig();
    rig.bind(closed_port());
    rig.secret("DB_PASSWORD", "pw");
    rig.look();
    let before = id(&rig);
    assert!(before.is_some());
    let path = rig.store.relay_dir().join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("browser = \"read\"", "browser = \"reads\"")).unwrap();
    rig.look();
    let relay = rig.shared.relay().unwrap();
    assert_eq!((id(&rig), relay.visitors().is_none()), (before.clone(), true), "an unknown word closes the way of the visitors and not the one of the app");
    assert!(rig.state().word == Word::Failed && rig.state().note.contains("goes on with the database it has"), "{:?}", rig.state());
    std::fs::write(&path, &text).unwrap();
    rig.look();
    assert_eq!((id(&rig), rig.shared.relay().unwrap().visitors().is_some()), (before.clone(), true));

    // An empty file (put back on a full disk) and one that lost a line are damaged, and no word for "the app does not use it".
    let without = |key: &str| text.lines().filter(|line| !line.starts_with(key)).map(|line| format!("{line}\n")).collect::<String>();
    for damaged in [String::new(), without("engine"), without("mode"), without("secret_name")] {
        std::fs::write(&path, &damaged).unwrap();
        rig.look();
        assert_eq!(id(&rig), before, "{damaged}");
        assert_eq!(rig.state().word, Word::Failed, "{damaged}");
        let named = crate::relay::store::secrets_named(&rig.store.relay_dir());
        assert!(named.unsure || named.names == ["DB_PASSWORD"], "the password is known or nothing is handed out: {damaged} {named:?}");
    }
    std::fs::write(&path, &text).unwrap();
    rig.look();
    assert!(id(&rig) == before && rig.shared.relay().unwrap().visitors().is_some());

    // A folder that cannot be entered does not say that the site has no database.
    std::fs::set_permissions(rig.store.relay_dir(), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::metadata(&path).is_err() {
        rig.look();
        assert_eq!(id(&rig), before);
        assert!(!rig.said.iter().any(|line| line.contains("no database any more")), "{:?}", rig.said);
    }
    std::fs::set_permissions(rig.store.relay_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    rig.look();
    assert_eq!(id(&rig), before);
    // Nothing made yet, and nothing to read: the app waits.
    std::fs::write(&path, "engine = \"what\"\n").unwrap();
    rig.service = Service::default();
    rig.shared.set_relay(None);
    rig.look();
    assert!(matches!(way(&rig), AppWay::Shut(_)));

    // A database for the visitors alone, without its secret.
    let cfg = RelayConfig { site: HOST.to_string(), engine: BackendKind::LibSql, mode: RelayMode::Handles, address: Some("libsql://db.example.org:443".to_string()), secret_name: "NOT_SET".to_string(), ..RelayConfig::default() };
    save_config(&rig.store.relay_dir(), &cfg).unwrap();
    rig.look();
    assert!(matches!(way(&rig), AppWay::Apart), "{:?}", way(&rig));
}

/// Lifecycle review of f1aafbdd26, row 5: the relay before wrote its last entry behind the back of the next one.
#[test]
fn unbind_and_bind_leave_one_chain_in_the_audit_log() {
    let mut rig = rig();
    let path = rig.store.relay_dir().join("audit.jsonl");
    let mut held = Vec::new();
    for _ in 0..3 {
        rig.bind(closed_port());
        rig.secret("DB_PASSWORD", "pw");
        rig.look();
        let relay = Arc::clone(rig.shared.relay().unwrap().visitors().unwrap());
        let _ = relay.handle_http(b"{\"handle\":\"nothing\"}", &crate::relay::VisitorClaims::anonymous());
        std::fs::remove_file(rig.store.relay_dir().join("config.toml")).unwrap();
        rig.look();
        // A request that was on its way holds the old relay a little longer.
        held.push(relay);
    }
    rig.bind(closed_port());
    rig.look();
    let relay = Arc::clone(rig.shared.relay().unwrap().visitors().unwrap());
    let _ = relay.handle_http(b"{\"handle\":\"nothing\"}", &crate::relay::VisitorClaims::anonymous());
    relay.flush_audit();
    drop(held);
    relay.flush_audit();
    let report = crate::relay::audit::verify_all(&path).unwrap_or_else(|tamper| panic!("{tamper:?}"));
    assert!(report.entries >= 4, "{report:?}");
}

/// Lifecycle review of f1aafbdd26, rows 10 and 16: one line for one thing.
#[test]
fn the_log_says_when_the_relay_is_ready_and_a_full_disk_once() {
    let mut rig = rig();
    rig.bind(closed_port());
    rig.secret("DB_PASSWORD", "pw");
    rig.look();
    rig.until("the refused connection", |state| state.note.contains("nothing listens"));
    std::fs::set_permissions(rig.store.relay_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let before = rig.said.len();
    let relay = Arc::clone(rig.shared.relay().unwrap().visitors().unwrap());
    for _ in 0..5 {
        let _ = relay.handle_http(b"{\"handle\":\"nothing\"}", &crate::relay::VisitorClaims::anonymous());
        relay.flush_audit();
        rig.look();
    }
    std::fs::set_permissions(rig.store.relay_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let lines: Vec<&String> = rig.said[before..].iter().filter(|line| line.contains("audit log")).collect();
    assert_eq!(lines.len(), 1, "{:?}", rig.said);
    let service = Service { about: "mysql x".to_string(), ..Service::default() };
    let (starting, key) = service.state(&rig.shared, 1);
    assert!(starting.word == Word::Starting || starting.word == Word::Failed);
    assert!(key.contains(starting.word.text()) || key.contains("audit"), "the state is part of what is news: {key}");
}

/// A site with several servers: everything goes to the primary, a promotion is followed, and a topology that cannot be used never falls back
/// to the one address of the configuration.
#[test]
fn a_site_with_a_topology_uses_the_primary_and_follows_it() {
    use crate::relay::topology::config::{Kind, Node, Role, Topology};
    let mut rig = rig();
    let (one, two) = (closed_port(), closed_port());
    rig.bind(one);
    rig.secret("DB_PASSWORD", "pw");
    rig.secret("DB_TWO", "pw");
    let node = |name: &str, port: u16, secret: &str, role: Role| Node { role, tls: crate::relay::backend::TlsMode::Disabled, ..Node::new(name, &format!("mysql://u@127.0.0.1:{port}/wp"), secret) };
    let roles = |a: Role, b: Role| vec![node("a", one, "DB_PASSWORD", a), node("b", two, "DB_TWO", b)];
    let first = Topology { kind: Kind::Replicas, nodes: roles(Role::Replica, Role::Primary), ..Topology::default() };
    first.save(&rig.store.relay_dir()).unwrap();
    rig.until("the primary of the topology, not the address of the configuration", |state| state.note.contains(&format!("127.0.0.1:{two}")));
    let link = id(&rig);
    assert!(link.is_some());
    Topology { epoch: first.epoch + 1, nodes: roles(Role::Primary, Role::Replica), ..first.clone() }.save(&rig.store.relay_dir()).unwrap();
    rig.until("the new primary", |state| state.note.contains(&format!("127.0.0.1:{one}")));
    assert_eq!(id(&rig), link, "the app keeps its way");
    assert!(crate::relay::store::secrets_named(&rig.store.relay_dir()).names.contains(&"DB_TWO".to_string()), "no app is given the password of a server");
    // Shards: the app goes to their router, and visitors to nobody, because the shard of a visitor is not checked yet.
    let shard = |name: &str, port: u16| Node { shard: name.to_string(), ..node(name, port, "DB_PASSWORD", Role::Primary) };
    let sharded = Topology { kind: Kind::Sharded, epoch: first.epoch + 2, nodes: vec![shard("s1", one), shard("s2", two), node("router", closed_port(), "DB_PASSWORD", Role::Router)], shard_claim: Some("tenant".to_string()), shard_map: crate::relay::topology::config::even_map(&["s1".to_string(), "s2".to_string()]), ..Topology::default() };
    std::fs::remove_file(rig.store.relay_dir().join("topology.toml")).unwrap();
    sharded.save(&rig.store.relay_dir()).unwrap();
    rig.until("no visitor", |state| state.note.contains("sharded"));
    assert_eq!(rig.shared.relay().unwrap().visitors().unwrap().config().browser, BrowserAccess::Off);
    assert_eq!(id(&rig), link);
    std::fs::write(rig.store.relay_dir().join("topology.toml"), "kind = \"what\"\n").unwrap();
    rig.look();
    assert!(rig.shared.relay().unwrap().visitors().is_none() && id(&rig) == link, "{:?}", rig.state());
    assert!(rig.shared.relay().unwrap().app().is_some() && rig.front_target_is_shut());
}

#[test]
fn the_pause_between_two_tries_grows_to_half_a_minute() {
    assert_eq!([0, 1, 2, 3, 4, 5, u32::MAX].map(|tries| pause(tries).as_secs()), [2, 4, 8, 16, 30, 30, 30]);
    let mut service = Service::default();
    service.later();
    let first = service.retry;
    service.later();
    assert_eq!((service.retry, service.tries), (first, 1), "one try is planned once, whatever went wrong in it");
}

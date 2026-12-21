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
    assert!(rig.shared.relay().unwrap().visitors().is_none(), "nobody asks a relay whose list of refusals is not known");
    assert!(rig.state().note.contains("disabled.txt"), "{:?}", rig.state());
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

//! The adapters against programs that answer from memory: what a site, the runners and the drives say
//! before and after, also when one of the servers is off.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Method};
use azworkspace_core::{
    admin_model::{sample, Lock, TakesOrders, Who},
    key_store::MemoryKeyStore,
    limits::Limits,
    mesh::{Found, JoinRequest, Machines, Removed},
    mesh_fake::FakeMesh,
    runner_rules::{Rules, RunnerList},
    server_orders::{Number, ServerId},
    ssh_keys::generate_in_store,
};
use serde_json::json;
use azworkspace_core::secret_stores::Zeroizing;

use super::*;
use crate::{
    ws::{Services, Ws},
    ws_orders::Heard,
};

/// An azproxy with one site on two servers of a network of three. Its answers have the form of
/// `azproxy access show` (`visitor/command.rs`).
struct Proxy {
    settings: Mutex<Value>,
    /// The serial each server has. `None`: it is off.
    serials: Mutex<Vec<(&'static str, Option<u64>)>>,
    known: bool,
    /// What a server holds under its number, when it is not what the others hold.
    digest: Mutex<BTreeMap<&'static str, &'static str>>,
}

impl Proxy {
    fn team(people: &[&str]) -> Arc<Proxy> {
        let team: Vec<Value> = people.iter().map(|p| json!({"id": p, "name": p, "email": p, "groups": []})).collect();
        Arc::new(Proxy { settings: Mutex::new(json!({"mode": "team", "session_hours": 168, "team": team})), serials: Mutex::new(vec![("web1", Some(1)), ("web2", Some(1))]), known: true, digest: Mutex::default() })
    }

    fn team_now(&self) -> Vec<String> {
        self.settings.lock().unwrap()["team"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect()
    }
}

impl Azproxy for Proxy {
    fn run(&self, args: &[String], stdin: Option<&Secret>) -> Result<Ran, Words> {
        let ran = |status, out: String, why: &str| Ok(Ran { status, rows: Vec::new(), out: Zeroizing::new(out.into_bytes()), why: why.to_string(), notes: Vec::new() });
        if !self.known {
            return ran(64, String::new(), "azproxy: there is no command \"access\". Run: azproxy help");
        }
        let mut serials = self.serials.lock().unwrap();
        let newest = serials.iter().filter_map(|(_, s)| *s).max().unwrap_or(0);
        if args[1] == "set" {
            let value: Value = serde_json::from_str(stdin.unwrap().expose()).unwrap();
            if value["team"].as_array().is_some_and(Vec::is_empty) {
                return ran(1, String::new(), "the mode team needs at least one person (team)");
            }
            *self.settings.lock().unwrap() = value;
            serials.iter_mut().for_each(|(_, s)| *s = s.map(|_| newest + 1));
            self.digest.lock().unwrap().clear();
            let answers = azproxy::outcome::Answers::ask(&serials.iter().map(|(n, _)| *n).collect::<Vec<_>>(), |name| match serials.iter().find(|(n, _)| *n == name) {
                Some((_, Some(_))) => azproxy::outcome::Answer::Done(()),
                Some((_, None)) | None => azproxy::outcome::Answer::NoAnswer { sent: azproxy::outcome::Sent::No, reason: azproxy::outcome::Reason::new(azproxy::outcome::Cause::Net(azproxy::outcome::Net::Unreachable), "off") },
            });
            return Ok(Ran { status: answers.end().code(), rows: answers.rows().to_vec(), out: Zeroizing::new(Vec::new()), why: String::new(), notes: Vec::new() });
        }
        let mut servers: Vec<Value> = serials.iter().map(|(n, s)| s.map_or_else(|| json!({"proxy": n, "error": "off"}), |s| json!({"proxy": n, "serial": s, "digest": self.digest.lock().unwrap().get(n).copied().unwrap_or("same")}))).collect();
        servers.push(json!({"proxy": "cache", "site": false}));
        ran(if serials.iter().any(|(_, s)| s.is_none()) { 75 } else { 0 }, json!({"serial": newest, "settings": *self.settings.lock().unwrap(), "servers": servers}).to_string(), "")
    }
}

fn systems(azproxy: Arc<Proxy>) -> RealSystems {
    RealSystems {
        servers: BTreeMap::new(),
        door: RealDoor { keyring: Arc::new(azul_storage::keyring::MemoryKeyring::new()), home: None },
        mesh: Arc::new(FakeMesh::sample(0)),
        pages: Arc::new(azworkspace_core::pages_backend_fake::FakePages::new(0)),
        azproxy,
        drives: Drives { keyring: Arc::new(azul_storage::keyring::MemoryKeyring::new()), http: Services::sample().http, list: Vec::new() },
        page_networks: Vec::new(),
        dir: PathBuf::from("/azworkspace-test-nothing-is-written-here"),
        keys: crate::ws_access_keys::KeyWorld {
            site: Arc::new(crate::ws_site_backend::SampleSite::new(0, false)),
            stores: Arc::new(azworkspace_core::secret_stores_fake::FakeStores::sample()),
            accounts: BTreeMap::new(),
            stored: Vec::new(),
            needed: Vec::new(),
            by: String::new(),
        },
    }
}

/// A token server that checks its tokens: who is out gets 401 for everything.
struct Tokens {
    /// Member and token.
    members: Mutex<Vec<(&'static str, &'static str)>>,
    on: Mutex<bool>,
    /// The server does not take this one out.
    stays: &'static str,
}

impl Transport for Tokens {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        if !*self.on.lock().unwrap() {
            return Err("connection refused".into());
        }
        let token = call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim_start_matches("Bearer ").to_string()).unwrap_or_default();
        let reply = |status: u16, body: Value| Ok(HttpReply { status, headers: vec![("content-type".into(), "application/json".into())], body: body.to_string().into_bytes() });
        let mut members = self.members.lock().unwrap();
        let Some((you, _)) = members.iter().find(|(_, t)| *t == token).copied() else { return reply(401, json!({"error": "unknown_token"})) };
        if call.method == Method::Delete {
            let gone = call.url.rsplit('/').next().unwrap_or("").to_string();
            if gone == self.stays {
                return reply(500, json!({"error": "try_later"}));
            }
            members.retain(|(m, _)| *m != gone);
            return reply(200, json!({}));
        }
        let list: Vec<Value> = members.iter().map(|(m, _)| json!({"member": m})).collect();
        reply(200, json!({"tier": "100GB", "members": list, "you": you}))
    }

    fn trust_class(&self) -> azul_storage::trust::TrustClass {
        azul_storage::trust::TrustClass::Azlin
    }
}

const DRIVE: &str = "d1test";

/// The systems of the computer whose token of the drive is `token`.
fn with_drive(tokens: &Arc<Tokens>, token: &str) -> RealSystems {
    let keyring = Arc::new(azul_storage::keyring::MemoryKeyring::new());
    let session = json!({"drive_id": DRIVE, "drive_token": token, "access_key_id": "key", "secret_access_key": "secret"}).to_string();
    SharedKeyring::new(keyring.clone(), KeyringNamespace::azlin_shared()).set(&azul_storage::config::keyring_key(DRIVE), &session).unwrap();
    RealSystems { drives: Drives { keyring, http: tokens.clone(), list: vec![(DRIVE.into(), "https://token.azlin.io".into())] }, ..systems(Proxy::team(&[])) }
}

#[test]
fn a_device_leaves_the_drive_and_its_token_is_refused_from_then_on() {
    let tokens = Arc::new(Tokens { members: Mutex::new(vec![("m_admin", "admin-token"), ("m_ben", "ben-token"), ("m_clara", "clara-token")]), on: Mutex::new(true), stays: "" });
    let place = Place::Drive { id: DRIVE.into() };
    let (admin, ben, clara) = (with_drive(&tokens, "admin-token"), with_drive(&tokens, "ben-token"), with_drive(&tokens, "clara-token"));
    let seen: Vec<String> = admin.look(&place).unwrap().entries.iter().map(|e| e.item.id.clone()).collect();
    assert_eq!(seen, ["m_ben", "m_clara"], "without this computer");
    let out = Take { place: place.clone(), person: who("ben@a.example"), items: vec![Ref::new(RefKind::DriveMember, "m_ben", "")], whole: true };
    assert!(ben.look(&place).is_ok());
    // off, then on again: the step comes back
    *tokens.on.lock().unwrap() = false;
    assert!(admin.take(&out).unwrap_err().again);
    *tokens.on.lock().unwrap() = true;
    let taken = admin.take(&out).unwrap();
    assert_eq!((taken.gone.len(), taken.left.len()), (1, 0));
    assert!(ben.look(&place).is_err(), "Ben's own computer, with its old token");
    assert!(clara.look(&place).is_ok(), "Clara works on");
    assert_eq!(admin.take(&out).unwrap().gone.len(), 1, "twice is the same as once");
}

/// This computer and a device that the server keeps for now stay with the reason, and the third one goes.
#[test]
fn a_device_that_stays_in_the_drive_does_not_keep_the_next_one() {
    let members = vec![("m_admin", "admin-token"), ("m_ben", "ben-token"), ("m_clara", "clara-token")];
    let tokens = Arc::new(Tokens { members: Mutex::new(members), on: Mutex::new(true), stays: "m_ben" });
    let items: Vec<Ref> = ["m_admin", "m_ben", "m_clara"].iter().map(|id| Ref::new(RefKind::DriveMember, *id, "")).collect();
    let out = Take { place: Place::Drive { id: DRIVE.into() }, person: who("ben@a.example"), items: items.clone(), whole: true };
    let taken = with_drive(&tokens, "admin-token").take(&out).unwrap();
    assert_eq!((&taken.gone[..], taken.left.len(), taken.stuck.len()), (&items[2..], 0, 2), "{taken:?}");
    assert_eq!((&taken.stuck[0].items[..], taken.stuck[0].off.why.key.as_str()), (&items[..1], "azworkspace-access-drive-own"));
    assert_eq!(taken.stuck[1].items[..], items[1..2]);
    assert!(with_drive(&tokens, "clara-token").look(&out.place).is_err(), "Clara's token opens nothing");
}

fn site() -> Place {
    Place::Site { host: "a.example".into(), network: "main".into() }
}

/// Somebody whom the systems know by their mail address.
fn who(address: &str) -> Who {
    Who { id: "person-9".to_string(), address: Some(address.to_string()) }
}

fn take(person: &str) -> Take {
    Take { place: site(), person: who(person), items: Vec::new(), whole: true }
}

#[test]
fn a_member_leaves_the_team_and_the_others_stay() {
    let proxy = Proxy::team(&["anna@a.example", "ben@a.example"]);
    let real = systems(proxy.clone());
    assert_eq!(real.look(&site()).unwrap().entries.len(), 2);
    let taken = real.take(&take("Ben@a.example")).unwrap();
    assert_eq!((taken.gone.len(), taken.left.len(), taken.missed.len()), (1, 0, 0));
    assert_eq!(proxy.team_now(), ["anna@a.example"]);
}

#[test]
fn a_server_that_was_off_is_named_and_gets_the_list_at_the_next_try() {
    let proxy = Proxy::team(&["anna@a.example", "ben@a.example"]);
    proxy.serials.lock().unwrap()[1].1 = None;
    let real = systems(proxy.clone());
    assert_eq!(real.take(&take("ben@a.example")).unwrap().missed, ["web2"]);
    // it comes back with the old list
    proxy.serials.lock().unwrap()[1].1 = Some(1);
    let again = real.take(&take("ben@a.example")).unwrap();
    assert!(again.missed.is_empty(), "{again:?}");
    assert!(proxy.serials.lock().unwrap().iter().all(|(_, s)| *s == Some(3)));
}

#[test]
fn two_servers_with_the_same_number_and_other_settings_get_the_list_again() {
    let proxy = Proxy::team(&["anna@a.example"]);
    proxy.digest.lock().unwrap().insert("web2", "with Ben in it");
    let taken = systems(proxy.clone()).take(&take("ben@a.example")).unwrap();
    assert!(taken.missed.is_empty(), "{taken:?}");
    assert!(proxy.digest.lock().unwrap().is_empty() && proxy.serials.lock().unwrap().iter().all(|(_, s)| *s == Some(2)));
}

#[test]
fn nobody_answering_is_not_an_empty_site() {
    let proxy = Proxy::team(&["ben@a.example"]);
    proxy.serials.lock().unwrap().iter_mut().for_each(|s| s.1 = None);
    let off = systems(proxy).look(&site()).unwrap_err();
    assert!(off.again && off.why.get("names") == Some("web1, web2"));
}

#[test]
fn the_last_one_of_a_team_stays_open_with_the_reason() {
    let off = systems(Proxy::team(&["ben@a.example"])).take(&take("ben@a.example")).unwrap_err();
    assert!(!off.again && off.why.get("detail").is_some_and(|d| d.contains("at least one person")));
}

#[test]
fn an_azproxy_without_sign_in_lets_nobody_in_by_name() {
    let proxy = Arc::new(Proxy { known: false, ..Arc::try_unwrap(Proxy::team(&[])).ok().unwrap() });
    let real = systems(proxy);
    assert_eq!(real.look(&site()).unwrap(), Seen::default());
    assert!(real.take(&take("ben@a.example")).unwrap().left.is_empty());
}

#[test]
fn a_sign_in_is_made_shorter_and_never_longer() {
    let proxy = Proxy::team(&["anna@a.example"]);
    let real = systems(proxy.clone());
    assert!(real.limit_hours(&site(), 4).unwrap().is_empty());
    assert_eq!(real.look(&site()).unwrap().hours, Some(4));
    real.limit_hours(&site(), 12).unwrap();
    assert_eq!(real.look(&site()).unwrap().hours, Some(4));
}

#[test]
fn a_company_login_is_said_to_be_outside_the_list() {
    let proxy = Proxy::team(&[]);
    proxy.settings.lock().unwrap()["mode"] = json!("idp");
    let seen = systems(proxy).look(&site()).unwrap();
    assert_eq!((seen.open_mode.as_deref(), seen.entries.len()), (Some("idp"), 0));
}

#[test]
fn a_machine_leaves_the_runners_and_a_silent_one_keeps_the_step_open() {
    let real = systems(Proxy::team(&[]));
    let seen = real.look(&Place::Mesh).unwrap();
    let silent: Vec<String> = real.mesh.machines().unwrap().list.iter().filter(|m| m.kind == MachineKind::Member && matches!(m.state, MachineState::Silent(_))).map(|m| m.name.clone()).collect();
    let item = seen.entries.iter().find(|e| !silent.contains(&e.item.id)).unwrap().item.clone();
    let taken = real.take(&Take { place: Place::Mesh, person: who("x"), items: vec![item.clone()], whole: true }).unwrap();
    assert_eq!((taken.gone, taken.missed), (vec![item], silent));
}

/// Runners that do a part of what they are asked.
struct Partly {
    mesh: FakeMesh,
    /// The list says that machines are missing.
    missing: Option<Words>,
    /// This one is not taken out.
    stays: &'static str,
}

impl MeshBackend for Partly {
    fn is_sample(&self) -> bool {
        true
    }
    fn machines(&self) -> Result<Machines, MeshError> {
        Ok(Machines { missing: self.missing.clone(), ..self.mesh.machines()? })
    }
    fn requests(&self, now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        self.mesh.requests(now)
    }
    fn accept(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.mesh.accept(id, code)
    }
    fn refuse(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.mesh.refuse(id, code)
    }
    fn ask(&self, id: &str, code: &str) -> Result<(), MeshError> {
        self.mesh.ask(id, code)
    }
    fn discover(&self, wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        self.mesh.discover(wait_seconds)
    }
    fn update(&self, name: &str, host_key: Option<&str>) -> Result<(), MeshError> {
        self.mesh.update(name, host_key)
    }
    fn remove(&self, name: &str, kind: MachineKind) -> Result<Removed, MeshError> {
        if name == self.stays {
            return Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-founder").arg("name", name)));
        }
        self.mesh.remove(name, kind)
    }
    fn rules(&self) -> Result<Option<RunnerList>, MeshError> {
        self.mesh.rules()
    }
    fn save_rules(&self, id: &str, was: &Rules, rules: &Rules) -> Result<RunnerList, MeshError> {
        self.mesh.save_rules(id, was, rules)
    }
    fn set_agent(&self, id: &str, on: bool) -> Result<RunnerList, MeshError> {
        self.mesh.set_agent(id, on)
    }
}

#[test]
fn a_list_with_machines_missing_proves_nothing_about_them() {
    let runners = Partly { mesh: FakeMesh::sample(0), missing: Some(Words::new("azworkspace-mesh-unreachable")), stays: "" };
    let real = RealSystems { mesh: Arc::new(runners), ..systems(Proxy::team(&[])) };
    assert!(real.look(&Place::Mesh).unwrap().cut);
    let item = Ref::new(RefKind::Machine, "in-the-other-list", "");
    let taken = real.take(&Take { place: Place::Mesh, person: who("x"), items: vec![item], whole: true }).unwrap();
    assert_eq!(taken.open.map(|w| w.key), Some("azworkspace-mesh-unreachable".to_string()), "the step stays open with the reason");
}

/// The machine that keeps the list is never taken out. The person's other machine goes all the same.
#[test]
fn a_machine_that_stays_does_not_keep_the_next_one() {
    let runners = Partly { mesh: FakeMesh::sample(0), missing: None, stays: "studio-mac" };
    let real = RealSystems { mesh: Arc::new(runners), ..systems(Proxy::team(&[])) };
    let items: Vec<Ref> = ["studio-mac", "box1"].iter().map(|name| Ref::new(RefKind::Machine, *name, "")).collect();
    let taken = real.take(&Take { place: Place::Mesh, person: who("x"), items: items.clone(), whole: true }).unwrap();
    assert_eq!((&taken.gone[..], taken.left.len()), (&items[1..], 0), "{taken:?}");
    assert_eq!((&taken.stuck[0].items[..], taken.stuck[0].off.why.key.as_str()), (&items[..1], "azworkspace-mesh-remove-founder"));
}

#[test]
fn a_server_and_a_drive_that_are_not_known_say_so() {
    let real = systems(Proxy::team(&[]));
    assert_eq!(real.look(&Place::Shell { server: "gone".into() }).unwrap_err().why.key, "azworkspace-access-server-unknown");
    assert_eq!(real.look(&Place::Drive { id: "gone".into() }).unwrap_err().why.key, "azworkspace-access-drive-unknown");
}

/// The step stays open, and nothing else goes there in place of the order.
#[test]
fn a_server_gets_orders_only_when_it_takes_them_and_this_computer_has_the_key() {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample(), Limits::default(), Services::sample(), None);
    ws.workspace.servers[0].key = Some(generate_in_store(&MemoryKeyStore::new(), "k").unwrap());
    let id = ws.workspace.servers[0].id.clone();
    let known = Known { server: ServerId([5; 32]), last: Number::new(7), changed: Number::NONE };
    for (orders, why) in [(TakesOrders::NotYet, "azworkspace-orders-not-yet"), (TakesOrders::Yes { known, lock: Lock::Open, opens: azworkspace_core::admin_model::KeyOpens::Shell }, "azworkspace-orders-no-key")] {
        ws.workspace.servers[0].orders = orders;
        let heard = Arc::new(Heard::default());
        let reach = Reach { server: Served::new(&ws, &id, &heard).unwrap(), keep: String::new() };
        let real = RealSystems { servers: BTreeMap::from([(id.clone(), reach)]), ..systems(Proxy::team(&[])) };
        for place in [Place::Mail { server: id.clone() }, Place::Shell { server: id.clone() }] {
            let off = real.look(&place).unwrap_err();
            assert_eq!((off.why.key.as_str(), off.again), (why, true));
        }
        for place in [Place::Mail { server: id.clone() }, Place::MailAdmin { server: id.clone() }, Place::Shell { server: id.clone() }] {
            let off = real.take(&Take { place, person: who("ben@a.example"), items: Vec::new(), whole: true }).unwrap_err();
            assert_eq!((off.why.key.as_str(), off.again), (why, true));
        }
        assert!(heard.take().is_empty(), "the servers gave no answer that the window has to keep");
    }
}

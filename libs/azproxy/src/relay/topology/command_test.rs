use azul_storage::testing::TempDir;

use super::*;
use crate::cli::{run as program, Input, Vars};

const HOST: &str = "shop.example.org";
const NOW: u64 = 1_800_000_000;

fn env(stdin: Option<&str>) -> Env {
    let text = stdin.map(|text| text.as_bytes().to_vec());
    Env { home: None, keychain: crate::keychain::Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: NOW, stdin: text.map(|text| Input::new(move |cap| Ok(text.iter().copied().take(cap).collect()))), allow_classical_kex: false, cloudflare_api: None }
}

fn call(root: &Path, words: &[&str], stdin: Option<&str>) -> (i32, String, String) {
    let mut line: Vec<String> = std::iter::once("relay").chain(words.iter().copied()).map(str::to_string).collect();
    line.extend(["--site".to_string(), HOST.to_string(), "--root".to_string(), root.display().to_string()]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = program(&line, &env(stdin), &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

const PAIR: &str = "kind = \"replicas\"\nepoch = 2\n\n[[node]]\nname = \"db1\"\nrole = \"primary\"\naddress = \"mysql://shop@127.0.0.1:1/shop\"\nsecret_name = \"DB_PASSWORD\"\ntls = \"disabled\"\n\n[[node]]\nname = \"db2\"\nrole = \"replica\"\naddress = \"mysql://shop@127.0.0.1:2/shop\"\nsecret_name = \"DB_PASSWORD\"\ntls = \"disabled\"\n";

#[test]
fn a_topology_is_set_shown_and_taken_away() {
    let dir = TempDir::new("azproxy-topology-command");
    let root = dir.path();
    crate::store::Store::new(root).ensure_site(HOST).unwrap();
    assert_eq!(call(root, &["topology"], None).1, format!("{HOST} has one database\n"));
    let (code, _, said) = call(root, &["topology", "set"], Some(PAIR));
    assert!(code == exit::REFUSED && said.contains("DB_PASSWORD") && said.contains("not on this proxy yet"), "{code} {said}");
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    assert_eq!(call(root, &["topology", "set"], Some(PAIR)).0, 0);
    let (code, shown, _) = call(root, &["topology", "--json"], None);
    let shown: Json = serde_json::from_str(&shown).unwrap();
    assert_eq!((code, shown["epoch"].as_u64(), shown["nodes"][1]["role"].as_str()), (0, Some(2), Some("replica")));
    assert!(!shown.to_string().contains("geheim"));
    let changed = PAIR.replace("epoch = 2", "epoch = 2\nmax_lag_s = 9");
    assert!(call(root, &["topology", "set"], Some(&changed)).2.contains("epoch 2 already"));
    assert_eq!(call(root, &["topology", "remove"], None).0, 0);
    let shown: Json = serde_json::from_str(&call(root, &["topology", "--json"], None).1).unwrap();
    assert_eq!((shown["kind"].as_str(), shown["epoch"].as_u64(), shown["nodes"].as_array().unwrap().len(), shown["nodes"][0]["name"].as_str()), (Some("single"), Some(3), 1, Some("db1")));
}

#[test]
fn servers_that_are_down_are_shown_as_down_and_nothing_is_promoted() {
    let dir = TempDir::new("azproxy-topology-down");
    let root = dir.path();
    crate::store::Store::new(root).ensure_site(HOST).unwrap();
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    call(root, &["topology", "set"], Some(PAIR));
    let (code, shown, _) = call(root, &["nodes", "--json"], None);
    let shown: Json = serde_json::from_str(&shown).unwrap();
    assert_eq!((code, shown["nodes"][0]["up"].as_bool(), shown["nodes"][0]["fault"].as_str()), (0, Some(false), Some("AZ_BACKEND_IO")));
    let (code, _, said) = call(root, &["promote", "db2", "--lost"], None);
    assert!(code == exit::REFUSED && said.contains("db2 does not answer"), "{said}");
    assert_eq!(call(root, &["promote"], None).0, exit::USAGE);
}

#[test]
fn the_app_of_a_site_is_on_the_primary_and_needs_a_router_for_shards() {
    let dir = TempDir::new("azproxy-topology-app");
    let (relay, secrets) = (dir.path().join("relay"), dir.path().join("secrets"));
    let wait = Duration::from_secs(1);
    assert!(super::super::app_database(&relay, &secrets, HOST, wait).unwrap().is_none());
    store::secret_write(&secrets, HOST, "DB_PASSWORD", b"geheim").unwrap();
    Topology::parse(PAIR).unwrap().save(&relay).unwrap();
    let config = super::super::app_database(&relay, &secrets, HOST, wait).unwrap().unwrap();
    assert!(format!("{config:?}").contains("port: 1,"), "{config:?}");
    let shards = PAIR.replace("replicas", "sharded").replace("epoch = 2", "epoch = 3\nshard_claim = \"t\"").replace("\"primary\"", "\"primary\"\nshard = \"a\"").replace("\"replica\"", "\"replica\"\nshard = \"a\"") + "\n[[shard_map]]\nshard = \"a\"\nfrom = 0\nto = 1023\n";
    Topology::parse(&shards).unwrap().save(&relay).unwrap();
    assert!(super::super::app_database(&relay, &secrets, HOST, wait).unwrap_err().to_string().contains("router"));
}

#[test]
fn a_topology_that_leaves_rows_behind_is_refused() {
    let dir = TempDir::new("azproxy-topology-moved");
    let root = dir.path();
    let site = crate::store::Store::new(root).ensure_site(HOST).unwrap();
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    let config = store::RelayConfig { engine: crate::relay::backend::BackendKind::MySql, address: Some("mysql://shop@127.0.0.1:1/shop".to_string()), ..Default::default() };
    store::save_config(&site.relay_dir(), &config).unwrap();
    let other = PAIR.replace("127.0.0.1:1/", "127.0.0.1:9/");
    assert!(call(root, &["topology", "set"], Some(&other)).2.contains("--moved"), "the site has its rows on another server");
    let file = site.relay_dir().join("config.toml");
    let good = std::fs::read(&file).unwrap();
    std::fs::write(&file, "engine = 3").unwrap();
    assert!(call(root, &["topology", "set"], Some(&other)).2.contains("nobody can say"), "a damaged configuration is no permission");
    std::fs::write(&file, good).unwrap();
    assert_eq!(call(root, &["topology", "set"], Some(PAIR)).0, 0);
    let swapped = PAIR.replace("epoch = 2", "epoch = 3").replace("\"primary\"", "\"x\"").replace("\"replica\"", "\"primary\"").replace("\"x\"", "\"replica\"");
    assert!(call(root, &["topology", "set"], Some(&swapped)).2.contains("relay promote"));
    assert_eq!(call(root, &["topology", "set", "--moved"], Some(&swapped)).0, 0);
}

#[test]
fn a_topology_that_the_proxy_could_not_open_is_not_written() {
    let dir = TempDir::new("azproxy-topology-open");
    let root = dir.path();
    crate::store::Store::new(root).ensure_site(HOST).unwrap();
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    let no_ca = PAIR.replace("\"disabled\"", "\"verify-ca:ca.pem\"");
    assert_eq!(call(root, &["topology", "set"], Some(&no_ca)).0, exit::REFUSED);
    let far = PAIR.replace("127.0.0.1:2", "db2.example.net:3306");
    assert!(call(root, &["topology", "set"], Some(&far)).2.contains("without TLS"));
    assert!(call(root, &["topology"], None).1.contains("one database"));
}

#[test]
fn unbind_takes_the_topology_and_the_passwords_of_its_servers_away() {
    let dir = TempDir::new("azproxy-topology-unbind");
    let root = dir.path();
    let site = crate::store::Store::new(root).ensure_site(HOST).unwrap();
    for name in ["DB_PASSWORD", "DB_TWO", "OTHER"] {
        store::secret_write(&root.join("secrets"), HOST, name, b"geheim").unwrap();
    }
    let config = store::RelayConfig { engine: crate::relay::backend::BackendKind::MySql, address: Some("mysql://shop@127.0.0.1:1/shop".to_string()), secret_name: "DB_PASSWORD".to_string(), ..Default::default() };
    store::save_config(&site.relay_dir(), &config).unwrap();
    let two = PAIR.replacen("127.0.0.1:2/shop\"\nsecret_name = \"DB_PASSWORD\"", "127.0.0.1:2/shop\"\nsecret_name = \"DB_TWO\"", 1);
    assert_eq!(call(root, &["topology", "set"], Some(&two)).0, 0);
    assert_eq!(call(root, &["unbind"], None).0, 0);
    assert!(!site.relay_dir().join(FILE).exists());
    let left = |name: &str| root.join("secrets").join(HOST).join(name).exists();
    assert_eq!((left("DB_PASSWORD"), left("DB_TWO"), left("OTHER")), (false, false, true));
}

#[test]
fn a_new_address_reaches_a_site_that_has_a_topology() {
    let dir = TempDir::new("azproxy-topology-bind");
    let root = dir.path();
    crate::store::Store::new(root).ensure_site(HOST).unwrap();
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    let bind = |address: &str| call(root, &["bind", "--engine", "mysql", "--access", "rw", "--secret", "DB_PASSWORD", "--url", address], None);
    assert_eq!(bind("mysql://shop@127.0.0.1:1/shop").0, 0);
    assert_eq!(call(root, &["topology", "set"], Some(&PAIR.replace("\"disabled\"", "\"verify-system\""))).0, 0);
    let (code, _, said) = bind("mysql://shop@127.0.0.1:7/shop");
    assert!(code == exit::REFUSED && said.contains("several database servers"), "{said}");
    assert_eq!(call(root, &["topology", "remove"], None).0, 0);
    assert_eq!(bind("mysql://shop@127.0.0.1:7/shop").0, 0);
    let shown: Json = serde_json::from_str(&call(root, &["topology", "--json"], None).1).unwrap();
    assert_eq!((shown["epoch"].as_u64(), shown["nodes"][0]["address"].as_str()), (Some(4), Some("mysql://shop@127.0.0.1:7/shop")));
}

#[test]
fn a_change_of_something_else_does_not_bring_the_old_primary_back() {
    let dir = TempDir::new("azproxy-topology-sync");
    let root = dir.path();
    let site = crate::store::Store::new(root).ensure_site(HOST).unwrap();
    store::secret_write(&root.join("secrets"), HOST, "DB_PASSWORD", b"geheim").unwrap();
    let secure = PAIR.replace("\"disabled\"", "\"verify-system\"");
    assert_eq!(call(root, &["bind", "--engine", "mysql", "--access", "rw", "--secret", "DB_PASSWORD", "--url", "mysql://shop@127.0.0.1:1/shop"], None).0, 0);
    assert_eq!(call(root, &["topology", "set"], Some(&secure)).0, 0);
    // What a switch writes: db2 is the primary now.
    let mut switched = Topology::load(&site.relay_dir()).unwrap().unwrap();
    (switched.nodes[0].role, switched.nodes[1].role, switched.epoch) = (Role::Replica, Role::Primary, 3);
    assert_eq!(save(root, &site.relay_dir(), &switched), Ok(None));
    assert_eq!(call(root, &["bind", "--browser", "off"], None).0, 0, "with several servers too");
    assert_eq!(call(root, &["topology", "remove"], None).0, 0);
    assert_eq!(call(root, &["bind", "--browser", "read"], None).0, 0);
    let shown: Json = serde_json::from_str(&call(root, &["topology", "--json"], None).1).unwrap();
    assert_eq!(shown["nodes"][0]["address"].as_str(), Some("mysql://shop@127.0.0.1:2/shop"));
    assert_eq!(store::load_config(&site.relay_dir()).unwrap().address.as_deref(), Some("mysql://shop@127.0.0.1:2/shop"));
}

#[test]
fn an_administrator_has_a_name_and_a_wire_that_nobody_reads() {
    let dir = TempDir::new("azproxy-topology-admin");
    let node = |tls: TlsMode| Node { tls, ..Node::new("db1", "mysql://shop@127.0.0.1:1/shop", "DB") };
    let ask = |user: &str, tls: TlsMode| super::super::admin_connector(dir.path(), user, Zeroizing::new("geheim".to_string()))(&node(tls), super::super::router::Use::Switch).err();
    assert!(ask("root", TlsMode::Plaintext).unwrap().to_string().contains("without TLS"));
    for name in ["", "root\0", &"r".repeat(129)] {
        assert!(ask(name, TlsMode::VerifySystem).is_some());
    }
    assert!(ask("root", TlsMode::Disabled).is_none(), "this computer");
}

/// The other servers of the network are told only when the first one answers: what goes wrong after the topology must not stop that.
#[test]
fn a_topology_that_is_written_counts_when_the_configuration_beside_it_is_damaged() {
    let dir = TempDir::new("azproxy-topology-half");
    let root = dir.path();
    let relay = crate::store::Store::new(root).ensure_site(HOST).unwrap().relay_dir();
    let topology = Topology::parse(PAIR).unwrap();
    std::fs::create_dir_all(&relay).unwrap();
    std::fs::write(relay.join("config.toml"), "not a configuration").unwrap();
    assert!(save(root, &relay, &topology).unwrap().unwrap().contains("does not name the primary"));
    assert_eq!(Topology::load(&relay).unwrap(), Some(topology.clone()));
    assert!(save_whole(root, &relay, &topology).unwrap_err().message.contains("the topology is written"));
}

#[test]
fn a_replica_that_takes_writes_is_found() {
    use super::super::fake::{followers, still};
    use std::sync::atomic::Ordering::SeqCst;
    let (servers, topology) = followers(3);
    let look = || {
        let router = still(&servers, &topology);
        router.look_at_all();
        open_replicas(&router.report(NOW))
    };
    assert!(look().is_empty(), "the primary is no replica");
    servers[2].read_only.store(false, SeqCst);
    assert_eq!(look(), ["db3"]);
    servers[2].down.store(true, SeqCst);
    assert!(look().is_empty(), "nobody knows, and a server that is down must not stop a change");
}

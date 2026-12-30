use std::{
    net::{SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    certs,
    cli::Vars,
    clock::Clock,
    config::{Config, Https},
    keychain::Keychain,
    limits::Limits,
    pki,
    sitelist,
    tls::Policy,
};

const NOW: u64 = 1_800_000_000;
static SHOP: &str = "shop.test";
static BLOG: &str = "blog.test";

fn go(line: &str) -> (Result<i32, i32>, String) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: NOW, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, #[cfg(feature = "install")] ssh: None, colour: false };
    let mut out = Vec::new();
    let done = crate::args::parse(crate::help::find("http2").unwrap(), &words).and_then(|parsed| run(&parsed, &env, &mut out));
    (done.map_err(|failure| failure.exit), String::from_utf8(out).unwrap())
}

/// What a browser that can both is offered in the handshake for `host`.
fn offered(addr: SocketAddr, made: &pki::Pki, host: &str) -> String {
    let mut config = (*pki::client_config(made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])).clone();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let mut conn = rustls::ClientConnection::new(Arc::new(config), host.to_string().try_into().unwrap()).unwrap();
    let mut sock = TcpStream::connect(addr).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut sock).unwrap();
    }
    String::from_utf8(conn.alpn_protocol().expect("the server chose one").to_vec()).unwrap()
}

/// Only the threads that hold the connections speak HTTP/2, and they are there on Linux.
static BOTH: &str = if cfg!(target_os = "linux") { "h2" } else { "http/1.1" };

#[test]
fn off_for_a_site_or_for_the_server_holds_for_the_next_connection_and_status_says_it() {
    let dir = TempDir::new("azproxy-http2");
    let server = Store::new(&dir.path().join("state"));
    let made = pki::make(&[SHOP, BLOG], pki::LONG, 1);
    for host in [SHOP, BLOG] {
        certs::import(&server.ensure_site(host).unwrap(), &certs::join_bundle(&made.chain_pem, &made.key_pem), &Limits::default(), Policy::Hybrid, NOW).unwrap();
    }
    let root = server.root().display().to_string();
    let config = Config { bind: "127.0.0.1".to_string(), port: 0, https: Some(Https { bind: "127.0.0.1".to_string(), port: 0, redirect_port: Some(0), policy: Policy::Hybrid }), ..Config::default() };
    let clock: Clock = Arc::new(|| NOW);
    let mut started = crate::serve::start(&crate::store::rooms::NetworkRoom::of_test(&server), &config, &Limits::default(), &clock, &mut |_| {}).unwrap();
    let https = started.https_addr.unwrap();
    let mut both = |why: &str, shop: &str, blog: &str| {
        let _ = started.fleet.scan(&mut |_| {});
        assert_eq!((offered(https, &made, SHOP).as_str(), offered(https, &made, BLOG).as_str()), (shop, blog), "{why}");
    };
    let shown = |host: &str| {
        let listing = sitelist::list_root(&server, NOW, Some(host)).unwrap();
        let json = listing.to_json()["proxies"][0]["sites"][0]["http2"].as_str().unwrap().to_string();
        let mut long = Vec::new();
        crate::commands::status(&server, &config, &Limits::default(), NOW, Some(host), &mut long).unwrap();
        (json, listing.status_text(None, "").contains("(HTTP/2 off)"), String::from_utf8(long).unwrap().lines().find(|line| line.starts_with("http/2")).unwrap().to_string())
    };
    both("nobody said anything", BOTH, BOTH);
    assert_eq!(shown(SHOP), ("on".into(), false, "http/2        on".into()));
    assert_eq!(go(&format!("status --root {root}")), (Ok(0), "HTTP/2 is on\n".into()));

    assert_eq!(go(&format!("off {SHOP} --root {root}")), (Ok(0), "HTTP/2 is off for shop.test\n".into()));
    both("off for one site", "http/1.1", BOTH);
    assert_eq!(shown(SHOP), ("off".into(), true, "http/2        off for this site (azproxy http2 on shop.test turns it on)".into()));
    assert_eq!(shown(BLOG).0, "on");
    assert_eq!(go(&format!("status --root {root}")).1, "HTTP/2 is on, and off for shop.test\n");

    assert_eq!(go(&format!("off --root {root}")), (Ok(0), "HTTP/2 is off for every site of the server\n".into()));
    both("off for the server", "http/1.1", "http/1.1");
    assert_eq!(shown(BLOG), ("off-server".into(), true, "http/2        off for every site of this server (azproxy http2 on turns it on)".into()));
    assert_eq!(go(&format!("on {SHOP} --root {root}")).1, "HTTP/2 is off for shop.test, as for every site of the server\n");
    both("the server comes first", "http/1.1", "http/1.1");

    let (code, text) = go(&format!("on --root {root} --json"));
    let said: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!((code, said["on"].as_bool(), said["message"].as_str()), (Ok(0), Some(true), Some("HTTP/2 is on")));
    both("on again", BOTH, BOTH);
    let written = std::fs::read_to_string(server.root().join("control").join(changes::FILE)).unwrap();
    assert_eq!(written.matches("http2").count(), 4, "each change is one line of the log: {written}");
    started.stop();
}

#[test]
fn a_call_that_is_none_changes_nothing() {
    let dir = TempDir::new("azproxy-http2");
    let server = Store::new(&dir.path().join("state"));
    let site = server.ensure_site(SHOP).unwrap();
    let root = server.root().display();
    for line in [format!("--root {root}"), format!("stop --root {root}"), "off".into(), format!("off ../x --root {root}"), format!("{SHOP} off --root {root}")] {
        assert_eq!(go(&line).0, Err(64), "{line}");
    }
    assert_eq!(go(&format!("off other.test --root {root}")).0, Err(2), "a site that is not there");
    assert_eq!(said(&site), Said::On);
}

#[test]
fn a_folder_nobody_can_look_into_leaves_the_switch_as_it_was() {
    let dir = TempDir::new("azproxy-http2");
    let server = Store::new(&dir.path().join("state"));
    let site = server.ensure_site(SHOP).unwrap();
    let (switch, gone) = (Switch::default(), Store::new(&dir.path().join("state").join("bridge.key")));
    std::fs::write(gone.root(), "a file is no folder").unwrap();
    std::fs::write(file(site.root()), "").unwrap();
    switch.look(server.root(), [(SHOP, &site)].into_iter());
    assert!(!switch.is_on(Some(SHOP)) && switch.is_on(Some(BLOG)) && switch.is_on(None));
    switch.look(gone.root(), [(SHOP, &gone)].into_iter());
    assert!(!switch.is_on(Some(SHOP)) && switch.is_on(Some(BLOG)), "still off, and nothing else went off");
    switch.look(server.root(), std::iter::empty());
    assert!(switch.is_on(Some(SHOP)), "a site that is gone leaves nothing behind");
}

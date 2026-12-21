//! The real seam over a scripted server. What the relay on the server does with each call is tested in azproxy (`relay/remote_test.rs`).

use std::{path::Path, sync::Mutex, time::Duration};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    databases::{read_form, DbTyped, PASSWORD_SECRET},
    ssh::{HostKey, Output, Target},
    words::Outcome,
};

use super::*;

const HOST: &str = "wp.example.org";

/// A server that answers every script with the same JSON and keeps the scripts.
struct OneAnswer {
    key: HostKey,
    json: String,
    code: i32,
    scripts: Mutex<Vec<String>>,
}

impl SshTransport for OneAnswer {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.key.clone())
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        Ok(Output { stdout: format!("AZ-RC={}\nAZ-JSON={}\nAZ-ERR=no such statement\n", self.code, self.json), ..Output::default() })
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        panic!("nothing is copied")
    }
}

/// A home with the server `vps1` in the network `mesh`, and the server.
fn bench(name: &str, json: &str, code: i32) -> (TempDir, Arc<OneAnswer>, AzproxyDatabases) {
    let dir = TempDir::new(name);
    let line = "203.0.113.7 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH".to_string();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join("proxies")).unwrap();
    std::fs::create_dir_all(home.join("networks")).unwrap();
    std::fs::write(home.join("proxies/vps1"), format!("azproxy-record 1\nlogin root@203.0.113.7\nssh-port 22\nkey /k\nbind 127.0.0.1\nport 8080\nbridge-public {}\nversion azproxy_0.3.0\n", "04".repeat(32))).unwrap();
    std::fs::write(home.join("networks/mesh"), "azproxy-network 1\nepoch 0\nmember vps1\n").unwrap();
    std::fs::write(home.join("known_hosts"), format!("{line}\n")).unwrap();
    let fingerprint = azworkspace_core::ssh_keys::fingerprint_of_line(&line).unwrap();
    let ssh = Arc::new(OneAnswer { key: HostKey { line, algorithm: "ssh-ed25519".to_string(), fingerprint }, json: json.to_string(), code, scripts: Mutex::default() });
    let databases = AzproxyDatabases::at(home, ssh.clone());
    (dir, ssh, databases)
}

fn site(to: Serve) -> SiteOn {
    SiteOn { host: HOST.to_string(), to: vec![to] }
}

fn mesh() -> SiteOn {
    site(Serve::Network("mesh".to_string()))
}

#[test]
fn the_password_goes_to_the_server_and_nothing_of_it_stays_on_this_computer() {
    let (dir, ssh, databases) = bench("workspace-databases-secret", "{\"ok\":true}", 0);
    let done = databases.set_secret(&mesh(), PASSWORD_SECRET, &Secret::new("p4ss-word")).unwrap();
    assert_eq!(done, [("vps1".to_string(), Ok(()))]);
    let scripts = ssh.scripts.lock().unwrap();
    assert_eq!(scripts.len(), 1);
    // on the standard input of the program, behind the line with its arguments
    let call = scripts[0].lines().find(|line| line.contains("--secret")).unwrap();
    assert!(call.contains(PASSWORD_SECRET) && !call.contains("p4ss-word") && scripts[0].contains("p4ss-word"));
    assert!(!dir.path().join("home/secrets").exists() && !dir.path().join("home/sites").exists());
}

#[test]
fn every_address_that_the_form_reads_is_one_that_the_relay_takes() {
    let forms = [
        DbTyped { engine: Engine::MySql, address: "db.example.net", database: "blog", user: "blog" },
        DbTyped { engine: Engine::MySql, address: "db.example.net:3307", database: "my blog", user: "a@b" },
        DbTyped { engine: Engine::MySql, address: "[2001:db8::1]:3306", database: "blog", user: "blog" },
        DbTyped { engine: Engine::MySql, address: "mysql://admin:p%40ss@db.example.net:13306/defaultdb?ssl-mode=REQUIRED", database: "", user: "" },
        DbTyped { engine: Engine::LibSql, address: "shop-example.turso.io", database: "", user: "" },
        DbTyped { engine: Engine::MySql, address: "libsql://shop-example.turso.io?authToken=abc", database: "", user: "" },
    ];
    for form in forms {
        let read = read_form(&form, 512).unwrap();
        let address = DbAddress::parse(kind_of(read.engine).unwrap(), &read.address).unwrap_or_else(|error| panic!("{form:?}: {error}"));
        assert_eq!(DbAddress::parse(kind_of(read.engine).unwrap(), &address.to_text()).unwrap(), address);
    }
}

#[test]
fn a_bind_sends_the_address_the_way_of_its_certificate_and_no_password() {
    let (_dir, ssh, databases) = bench("workspace-databases-bind", "{\"ok\":true}", 0);
    let pem = "-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----";
    let plan = |tls: DbTls| BindPlan { site: mesh(), engine: Engine::MySql, address: "mysql://wp@db.example.net:3306/wp".to_string(), tls, access: DbAccess::ReadWrite, secret_name: PASSWORD_SECRET.to_string() };
    for (tls, sign) in [(DbTls::System, "'system'"), (DbTls::Ca(pem.to_string()), "'ca'"), (DbTls::Plain, "'plaintext'")] {
        assert_eq!(databases.bind(&plan(tls)).unwrap(), [("vps1".to_string(), Ok(()))]);
        let script = ssh.scripts.lock().unwrap().pop().unwrap();
        assert!(script.contains("mysql://wp@db.example.net:3306/wp") && script.contains("'rw'") && script.contains(sign), "{script}");
        assert_eq!(script.contains(pem), sign == "'ca'");
    }
    let leaky = BindPlan { address: "mysql://wp:hunter2@db.example.net/wp".to_string(), ..plan(DbTls::System) };
    assert_eq!(databases.bind(&leaky), Err(DatabasesError::Refused(Words::new("azworkspace-databases-address-secret"))));
    assert!(ssh.scripts.lock().unwrap().is_empty());
}

#[test]
fn what_a_server_says_is_shown_and_an_unknown_network_is_a_row_with_its_name() {
    let (_dir, _, databases) = bench("workspace-databases-says", "", 2);
    let done = databases.set_statement(&mesh(), "stmt-1", false).unwrap();
    assert_eq!(done, [("vps1".to_string(), Err(DatabasesError::Failed("no such statement".to_string())))]);
    let done = databases.check(&site(Serve::Network("other".to_string()))).unwrap();
    assert!(done.len() == 1 && done[0].0 == "other" && done[0].1.is_err(), "{done:?}");
}

#[test]
fn a_check_the_statements_and_the_log_are_read_as_the_relay_prints_them() {
    let (_dir, _, databases) = bench("workspace-databases-check", r#"{"ok":true,"engine":"mysql","latency_ms":9,"message":null}"#, 0);
    assert_eq!(databases.check(&mesh()).unwrap(), [("vps1".to_string(), Ok(DbHealth { ok: true, latency_ms: Some(9), message: None }))]);
    let (_dir, _, databases) = bench("workspace-databases-denied", r#"{"ok":false,"engine":"mysql","latency_ms":3,"message":"MySQL error 1045: Access denied"}"#, 2);
    assert_eq!(databases.check(&mesh()).unwrap(), [("vps1".to_string(), Ok(DbHealth { ok: false, latency_ms: None, message: Some("MySQL error 1045: Access denied".to_string()) }))]);
    let (_dir, _, databases) = bench("workspace-databases-rows", r#"{"statements":[{"id":"s1","handle":"h1","name":"","kind":"select","state":"approved"},{"id":"s2","handle":"h2","name":"Add","kind":"insert","state":"disabled"}]}"#, 0);
    let rows = databases.statements(&mesh()).unwrap().remove(0).1.unwrap();
    assert_eq!(rows.iter().map(|row| (row.name.as_str(), row.state)).collect::<Vec<_>>(), [("h1", StatementState::Approved), ("Add", StatementState::Disabled)]);
    let (_dir, _, databases) = bench("workspace-databases-log", r#"{"chain_intact_up_to":3,"broken_at":null,"entries":[{"seq":3,"at":100,"action":"select","alias":"main","statement_id":"s1","actor":"relay","outcome":"ok","reason":"","rows":2,"prev_hash":"aa","hash":"bb"}]}"#, 0);
    let summary = databases.audit_read(&mesh(), 50).unwrap().remove(0).1.unwrap();
    assert_eq!((summary.chain_intact_up_to, summary.entries.len()), (Some(3), 1));
    let (_dir, _, databases) = bench("workspace-databases-broken", r#"{"ok":false,"chain_intact_up_to":2,"broken_at":3,"checked":3}"#, 2);
    assert!(databases.audit_verify(&mesh()).unwrap()[0].1.as_ref().is_ok_and(|verify| !verify.ok && verify.broken_at == Some(3)));
}

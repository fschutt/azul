//! A scripted SSH transport for the tests of `install` and `connect`: it shows a fixed host key, answers
//! each script from a list in order, and records what it was asked and what it was sent.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use azul_crypto::sig::VerifyKeys;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

use crate::{
    home::{Home, ProxyRecord},
    server_program::ServerSource,
    serverlist::{self, Joined, ServerList, LIST_START},
    store::Store,
};

/// A transport that answers from a list and records what was asked.
pub struct Scripted {
    pub key: HostKey,
    pub scripts: Mutex<Vec<String>>,
    pub copies: Mutex<Vec<(String, String)>>,
    pub answers: Mutex<Vec<Outcome<Output>>>,
    /// The text of the server list `main` that the server says it holds whenever it is asked, besides the answers in turn.
    pub list: Mutex<Option<String>>,
    /// The ACME accounts with their thumbprints that it says it has then.
    pub accounts: Mutex<Vec<(String, String)>>,
}

/// Standard base64 with padding, as `known_hosts` writes a key.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for (at, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if at <= chunk.len() {
                out.push(char::from(TABLE[((word >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The line `known_hosts` holds for an Ed25519 key made of `seed` bytes.
pub fn ed25519_line(host: &str, port: u16, seed: u8) -> String {
    let mut blob = vec![0, 0, 0, 11];
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&[0, 0, 0, 32]);
    blob.extend_from_slice(&[seed; 32]);
    let name = azworkspace_core::ssh::known_host_name(host, port);
    format!("{name} ssh-ed25519 {}", base64(&blob))
}

impl Scripted {
    /// A server `host:port` whose host key is made of `seed`.
    pub fn on(host: &str, port: u16, seed: u8) -> Scripted {
        let line = ed25519_line(host, port, seed);
        let fingerprint = azworkspace_core::ssh_keys::fingerprint_of_line(&line).unwrap();
        Scripted { key: HostKey { line, algorithm: "ssh-ed25519".to_string(), fingerprint }, scripts: Mutex::new(Vec::new()), copies: Mutex::new(Vec::new()), answers: Mutex::new(Vec::new()), list: Mutex::new(None), accounts: Mutex::new(Vec::new()) }
    }

    pub fn new(seed: u8) -> Scripted {
        Scripted::on("example.org", 22, seed)
    }
}

impl SshTransport for Scripted {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.key.clone())
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        if let Some(list) = self.list.lock().unwrap().as_ref().filter(|_| script.contains("LIST_READ=yes")) {
            let lines: String = list.lines().map(|line| format!("LISTED={line}\n")).collect();
            return output(0, &format!("\nLISTED={}main.txt\n{lines}\nLIST_READ=yes\n", crate::fleet::LIST_MARK), "");
        }
        if self.list.lock().unwrap().is_some() && script.contains("AZ-JSON=") && script.contains("accounts") {
            let accounts: Vec<_> = self.accounts.lock().unwrap().iter().map(|(name, thumbprint)| serde_json::json!({ "name": name, "thumbprint": thumbprint })).collect();
            return output(0, &format!("AZ-RC=0\nAZ-JSON={}\nAZ-ERR=\n", serde_json::json!({ "ok": true, "accounts": accounts })), "");
        }
        self.scripts.lock().unwrap().push(script.to_string());
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() {
            return Err(Words::new("azworkspace-ssh-failed").arg("host", "x").arg("user", "u"));
        }
        answers.remove(0)
    }

    fn copy_file(&self, _target: &Target, local: &Path, remote: &str, _timeout: Duration) -> Outcome<()> {
        self.copies.lock().unwrap().push((local.display().to_string(), remote.to_string()));
        Ok(())
    }
}

pub fn output(code: i32, stdout: &str, stderr: &str) -> Outcome<Output> {
    Ok(Output { code, stdout: stdout.to_string(), stderr: stderr.to_string(), ..Output::default() })
}

/// A source in the folder `source` of `dir`: the manifest `text`, signed by a new release key, and the `files` that it names.
pub fn signed_source(dir: &TempDir, text: &str, files: &[(&str, &[u8])], now: u64) -> ServerSource {
    let keys = azul_crypto::sig::sig_keygen(azul_crypto::registry::SUITE_STRONG_1024, &mut azul_crypto::rng::OsRng).unwrap().1;
    let signature = azul_crypto::sig::sign(&azul_crypto::Policy::strongest(), &keys, crate::server_program::DOMAIN, text.as_bytes(), &mut azul_crypto::rng::OsRng).unwrap().to_bytes();
    let folder = dir.path().join("source/azproxy");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, bytes) in files.iter().chain(&[("manifest", text.as_bytes()), ("manifest.sig", signature.as_slice())]) {
        std::fs::write(folder.join(name), bytes).unwrap();
    }
    ServerSource { base: format!("file://{}", dir.path().join("source").display()), cache: dir.path().join("programs"), release: Some(azlin_sdt::text::hex(&keys.verify_keys().to_bytes())), now }
}

impl Scripted {
    /// The answers, in the order the scripts will be run.
    pub fn answering(self, answers: Vec<Outcome<Output>>) -> Scripted {
        *self.answers.lock().unwrap() = answers;
        self
    }

    pub fn scripts(&self) -> Vec<String> {
        self.scripts.lock().unwrap().clone()
    }

    pub fn copies(&self) -> Vec<(String, String)> {
        self.copies.lock().unwrap().clone()
    }
}

/// The servers of a network, for the tests of the owner's side of the list: each has the store of a real one, and takes a list and says which one it holds by
/// the rules of a server.
pub struct Servers {
    dir: TempDir,
    all: Vec<Running>,
    /// The names of the servers that were given a list, in order.
    given: Mutex<Vec<String>>,
}

struct Running {
    name: String,
    host: Mutex<String>,
    /// The last number of its first address, which makes its host key too.
    last: u8,
    store: Store,
    is_silent: AtomicBool,
}

impl Running {
    /// Its host key, at the address where it is now.
    fn host_key(&self) -> HostKey {
        Scripted::on(&self.host.lock().unwrap(), 22, self.last).key
    }

    /// Every file with a list, as `fleet::list_script` prints it: a line with the name, then each line of the file behind the same word.
    fn lists(&self) -> String {
        let mut files: Vec<PathBuf> = std::fs::read_dir(serverlist::dir(&self.store)).into_iter().flatten().map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|end| end == "txt")).collect();
        files.sort();
        let mut said = String::new();
        for file in files {
            said.push_str(&format!("\nLISTED={}{}\n", crate::fleet::LIST_MARK, file.file_name().unwrap().to_str().unwrap()));
            for line in std::fs::read_to_string(&file).unwrap().lines() {
                said.push_str(&format!("LISTED={line}\n"));
            }
        }
        said
    }
}

impl Servers {
    /// Servers with these names at 192.0.2.10 and the addresses after it, and a computer of the owner, `owner`, that knows them all and whose key they trust.
    pub fn new(names: &[&str]) -> (Servers, Home) {
        let mut servers = Servers { dir: TempDir::new("azproxy-servers"), all: Vec::new(), given: Mutex::new(Vec::new()) };
        let home = Home::new(servers.dir.path().join("owner/home"));
        let owner = home.control_keys(true).unwrap().keys.verify_keys();
        for (at, name) in (0u8..).zip(names) {
            servers.begins(name, 10 + at, &owner);
        }
        servers.tell(&home, names);
        (servers, home)
    }

    fn begins(&mut self, name: &str, last: u8, owner: &VerifyKeys) {
        let host = format!("192.0.2.{last}");
        let store = Store::new(self.dir.path().join(name));
        crate::commands::make_keys(&store, crate::commands::Keys::Missing, &mut Vec::new()).unwrap();
        assert_eq!(crate::control::trust(&store, &crate::records::public_text(owner), false).unwrap(), crate::control::Trusted::Set);
        self.all.push(Running { name: name.to_string(), host: Mutex::new(host), last, store, is_silent: AtomicBool::new(false) });
    }

    /// Puts the servers `names` into `network` on the computer `home`, which signs its first list, and gives it to all of them.
    pub fn found(&self, home: &Home, network: &str, names: &[&str]) {
        let members = names.iter().map(ToString::to_string).collect();
        home.save_network(&azlin_sdt::network::Network { name: network.to_string(), epoch: 0, members }).unwrap();
        let numbers = |_: &str| -> Vec<std::net::IpAddr> { panic!("the logins name addresses") };
        match serverlist::renew(self, home, network, names[0], numbers, 1_800_000_000, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()) {
            serverlist::Renewed::Signed(done) if done.failed.is_empty() && done.list.serial == 1 => {}
            done => panic!("{network} is not founded: {done:?}"),
        }
        self.given();
    }

    /// Another computer of the owner: it has the key of the first one and knows the servers `names`, and no network yet.
    pub fn computer(&self, called: &str, first: &Home, names: &[&str]) -> Home {
        let home = Home::new(self.dir.path().join(called).join("home"));
        std::fs::create_dir_all(home.dir()).unwrap();
        std::fs::copy(first.control_key_file(), home.control_key_file()).unwrap();
        self.tell(&home, names);
        home
    }

    /// Gives a computer the logins of the servers `names`.
    pub fn tell(&self, home: &Home, names: &[&str]) {
        for name in names {
            let server = self.server(name);
            home.save_record(&self.record(name)).unwrap();
            azworkspace_core::ssh::pin(&home.known_hosts(), &server.host_key()).unwrap();
        }
    }

    /// `name` answers at `host` from now on, and nobody answers where it was. `home` has its new address.
    pub fn moves(&self, name: &str, host: &str, home: &Home) {
        let server = self.server(name);
        *server.host.lock().unwrap() = host.to_string();
        azworkspace_core::ssh::pin(&home.known_hosts(), &server.host_key()).unwrap();
        home.save_record(&self.record(name)).unwrap();
    }

    /// `name` takes the lists that `home` signs from now on, and no others.
    pub fn trusts(&self, name: &str, home: &Home) {
        let owner = home.control_keys(false).unwrap().keys.verify_keys();
        assert_eq!(crate::control::trust(&self.server(name).store, &crate::records::public_text(&owner), true).unwrap(), crate::control::Trusted::Replaced);
    }

    /// The disk of `name` has another text where the list of the network `main` was.
    pub fn loses_its_list(&self, name: &str) {
        std::fs::write(serverlist::dir(&self.server(name).store).join("main.txt"), "torn").unwrap();
    }

    /// What a computer notes about the server `name`.
    pub fn record(&self, name: &str) -> ProxyRecord {
        let server = self.server(name);
        ProxyRecord { name: name.to_string(), login: format!("deploy@{}", server.host.lock().unwrap()), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 443, bridge_public: server.store.bridge_public().unwrap(), link: crate::fixtures::link_of(&server.store), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    fn server(&self, name: &str) -> &Running {
        self.all.iter().find(|server| server.name == name).unwrap()
    }

    /// From now on `name` does not answer (`true`), or answers again.
    pub fn silence(&self, name: &str, is_silent: bool) {
        self.server(name).is_silent.store(is_silent, Ordering::SeqCst);
    }

    /// The serial and the names of the list of the network `main` that `name` holds.
    pub fn held(&self, name: &str) -> Option<(u64, Vec<String>)> {
        serverlist::held(&self.server(name).store, "main").unwrap().map(|list| said(&list))
    }

    /// The network that `name` is in, by its own files.
    pub fn joined(&self, name: &str) -> Joined {
        serverlist::joined(&self.server(name).store).unwrap()
    }

    /// The state folder of `name`.
    pub fn store(&self, name: &str) -> &Store {
        &self.server(name).store
    }

    /// The servers that were given a list since the last question.
    pub fn given(&self) -> Vec<String> {
        std::mem::take(&mut *self.given.lock().unwrap())
    }

    fn at(&self, host: &str) -> Outcome<&Running> {
        self.all.iter().find(|server| *server.host.lock().unwrap() == host && !server.is_silent.load(Ordering::SeqCst)).ok_or_else(|| Words::new("azworkspace-ssh-failed").arg("host", host).arg("user", "deploy"))
    }
}

/// The serial of a list and the names in it.
pub fn said(list: &ServerList) -> (u64, Vec<String>) {
    (list.serial, list.members.iter().map(|member| member.name.clone()).collect())
}

/// What the program on a server does for `acme take-account ACCOUNT` and `acme accounts`.
fn accounts_answer(store: &crate::store::Store, script: &str) -> serde_json::Value {
    let Some((_, rest)) = script.split_once("take-account") else {
        return crate::cli::account::accounts_of(store).unwrap();
    };
    let name: String = rest.trim_start_matches(|char: char| !char.is_ascii_alphanumeric()).chars().take_while(|char| char.is_ascii_alphanumeric() || matches!(char, '-' | '_' | '.')).collect();
    let end = "-----END PRIVATE KEY-----\n";
    let key = &script[script.find("-----BEGIN").unwrap()..script.find(end).unwrap() + end.len()];
    let had = crate::acme_site::change_account(store, &crate::acme::AccountName::parse(&name).unwrap(), key).unwrap();
    serde_json::json!({ "ok": true, "had": had.word() })
}

impl SshTransport for Servers {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        self.at(host).map(Running::host_key)
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let server = self.at(&target.host)?;
        if let Some((_, rest)) = script.split_once(LIST_START) {
            self.given.lock().unwrap().push(server.name.clone());
            let (rest, _) = rest.split_once("AZPROXY_END_").unwrap();
            return match serverlist::accept(&server.store, &format!("{LIST_START}{rest}")) {
                Ok(taken) => output(0, &format!("AZ-RC=0\nAZ-LINE={}\nAZ-STATE=changed\n", taken.line()), ""),
                Err(failure) => output(0, &format!("AZ-RC=2\nAZ-LINE=refused: {} ({})\nAZ-STATE=changed\n", failure.message, failure.code), ""),
            };
        }
        if script.contains("--new-link-key") {
            let mut said = Vec::new();
            crate::commands::make_keys(&server.store, crate::commands::Keys::NewLink, &mut said).unwrap();
            return output(0, &String::from_utf8(said).unwrap(), "");
        }
        if script.contains("LIST_READ=yes") {
            return output(0, &format!("{}\nLIST_READ=yes\n", server.lists()), "");
        }
        if script.contains("take-account") || script.contains("accounts") {
            let said = accounts_answer(&server.store, script);
            return output(0, &format!("AZ-RC=0\nAZ-JSON={said}\nAZ-ERR=\n"), "");
        }
        if script.contains("AZ-JSON=") {
            let said = crate::sitelist::list_root(&server.store, 1_800_000_000, None).unwrap().to_json();
            return output(0, &format!("AZ-RC=0\nAZ-JSON={said}\nAZ-ERR=\n"), "");
        }
        if script.contains("echo 'LOOKED=yes'") {
            let kept = crate::takeaway::look(&server.store, None, None).unwrap().to_json();
            return output(0, &format!("HAS=unit\nDATA=yes\nKEEP={kept}\nLOOKED=yes\n"), "");
        }
        assert!(script.contains("sites-unread"), "a list is asked for or given, a key is made, or the sites are looked at: {script}");
        let sites: String = server.store.site_names().iter().map(|site| format!("SITE={site}\n")).collect();
        output(0, &format!("ARCH=x86_64\n{sites}"), "")
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        panic!("a list is given in a script")
    }
}

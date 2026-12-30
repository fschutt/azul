//! `azworkspace-mailcopy`: the copy of the mail, from the upload key to a mailbox that comes back.
//!
//! ```text
//! azworkspace-mailcopy --azdrive FILE --program FILE [--domain example.org] [--work DIR]
//! ```
//!
//! It runs as root ON the computer it changes, which must be one of its own (a container with systemd) where a
//! real Stalwart runs as the app installs it (`/opt/stalwart/bin`, `/etc/stalwart/cli.env`, JMAP on
//! `127.0.0.1:8080`) with the domain made. `--program` is `azlin-root` for this computer. It gets the orders of
//! the app, and the folder `--work` is their owner. There is no SSH: `sh` starts what the app starts on a server.
//!
//! The order takes only a storage with `https`, and the stand-in on this computer (`drive_store_sim`) has none.
//! So this program writes its address into the files after the order. The rules get shorter waits in the same way.
//!
//! Every line is `PASS` or `FAIL` with what was looked at. The exit code is 1 when one failed.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azdrive_cli::transport::UreqTransport;
use azlin_deliver::jmap::{HttpConnect, Jmap, JmapConnect, NewEmail, When};
use azlin_orders::OsRng;
use azlin_root::server::drive::{DRIVE as DRIVE_FILE, KEY, KEY_LINES, OPEN_KEY, RULES, SEAL_TO};
use azlin_run_program::{End, Env, Input, Program, Run, Time, Zeroizing, NETWORK, SYSTEM};
use azmail_core::{mail_drive, mail_restore};
use azul_storage::{
    crypto::{device, hybrid_drop, keys::RecoveryKdf},
    keyring::{KeyringError, KeyringStore},
    meta::RestoreSource,
    sigv4::sha256_hex,
    Credentials, Drive, S3Config, S3Drive,
};
use azworkspace_core::{
    limits::Limits,
    server_files::{DropKey, ServerBinary, DELIVER_USER, SYNC_USER},
    server_orders::{
        drive::{self, Back, Batch, Copies, GoOn, OldMail, Progress, Seconds, Then},
        mail::{Got, Made},
        Known, OwnedServer,
    },
    ssh::{Command, HostKey, Output, Reached, SshTransport, Target},
    stalwart_ssh::apply_deliver,
    words::{Outcome, Words},
};
use azworkspace_testbeds::{
    drive_store_sim::{Allow, DriveStore, Rights},
    owner::Owner,
};

const STORE: &str = "https://storage.example.org";
const DRIVE: &str = "d_bed";
const BUCKET: &str = "d-bed";
const JMAP: &str = "http://127.0.0.1:8080";
const DROP: &str = ".azlin/drop/";

/// This computer as the server of the app: the script goes to the standard input of `sh -s`.
struct Here;

/// Runs `sh` with these words. `None`: it was not started.
fn shell(words: &[&str], input: Zeroizing<Vec<u8>>, timeout: Duration) -> Option<azlin_run_program::Ran> {
    Run::new(Program::on_path("sh"), words.iter().copied(), Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(timeout)).input(Input::Bytes(input)).run().ok()
}

impl SshTransport for Here {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        let ran = shell(&["-s"], Zeroizing::new(script.as_bytes().to_vec()), timeout).ok_or_else(|| Words::new("azworkspace-ssh-unreachable"))?;
        let code = match ran.end {
            End::Code(code) => code,
            _ => -1,
        };
        Ok(Output { code, stdout: ran.out.text().into_owned(), stderr: ran.err.text().into_owned(), ..Output::default() })
    }

    fn start(&self, _target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        let unreachable = || Words::new("azworkspace-ssh-unreachable");
        match shell(&["-c", &command.text()], input, timeout) {
            Some(ran) => match (ran.end, ran.out.whole()) {
                (End::Code(code), Ok(printed)) => Reached::Ran { code, printed: printed.to_vec() },
                (_, _) => Reached::Broke(unreachable()),
            },
            None => Reached::NotStarted(unreachable()),
        }
    }

    fn copy_file(&self, _target: &Target, local: &Path, remote: &str, _timeout: Duration) -> Outcome<()> {
        fs::copy(local, remote).map(|_| ()).map_err(|_| Words::new("azworkspace-ssh-copy-unsupported"))
    }
}

/// One message as it is compared: when, where, which flags, which bytes.
type Seen = (u64, String, Vec<String>, String);

struct Bed {
    here: Here,
    owner: Owner,
    /// Where the stand-in of the storage listens.
    endpoint: String,
    target: Target,
    limits: Limits,
    store: DriveStore,
    failed: u32,
    passwords: BTreeMap<String, String>,
}

impl Bed {
    fn check(&mut self, what: &str, fine: bool) {
        println!("{} {what}", if fine { "PASS" } else { "FAIL" });
        self.failed += u32::from(!fine);
    }

    /// Waits until `fine` says yes, at most `seconds`.
    fn wait(&mut self, what: &str, seconds: u64, fine: &mut dyn FnMut(&Bed) -> bool) {
        let begin = Instant::now();
        let mut done = fine(self);
        while !done && begin.elapsed() < Duration::from_secs(seconds) {
            thread::sleep(Duration::from_secs(1));
            done = fine(self);
        }
        self.check(&format!("{what} ({} s)", begin.elapsed().as_secs()), done);
    }

    fn sh(&self, script: &str) -> String {
        self.here.run(&self.target, script, Duration::from_secs(300)).map(|o| o.stdout).unwrap_or_default()
    }

    /// Gives orders as the app does.
    fn order<T>(&self, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> Outcome<T>) -> Outcome<T> {
        self.owner.give(&self.here, &self.target, |server, known| Ok(orders(server, known))).unwrap_or_else(|why| Err(Words::new("azworkspace-orders-no-answer").arg("why", why)))
    }

    /// The order takes only an address with TLS.
    fn set_drive(&self, drive: &drive::Drive) -> Outcome<()> {
        self.order(|server, known| server.set_drive(known, drive, &mut OsRng))?;
        for file in [DRIVE_FILE, SEAL_TO] {
            let text = fs::read_to_string(file).expect("the file of the order");
            assert!(text.contains(STORE), "{file}");
            fs::write(file, text.replace(STORE, &self.endpoint)).expect("the same file");
        }
        Ok(())
    }

    /// The usual waits are too long for a trial, and a container has little space.
    fn set_rules(&self, addresses: &[&str], then: Then) -> Outcome<()> {
        let rules = drive::rules(addresses.iter().map(|address| (*address, then)))?;
        self.order(|server, known| server.set_rules(known, &rules, &mut OsRng))?;
        let mut file: serde_json::Value = serde_json::from_slice(&fs::read(RULES).expect("the rules")).expect("JSON");
        file["poll_seconds"] = 5.into();
        file["min_free_bytes"] = (1024 * 1024).into();
        fs::write(RULES, file.to_string()).expect("the same file");
        self.sh("systemctl try-restart azlin-deliver.service\n");
        Ok(())
    }

    fn login(&self, address: &str) -> Box<dyn Jmap> {
        HttpConnect.connect(JMAP, address, &self.passwords[address]).unwrap_or_else(|e| panic!("{address}: {e:?}"))
    }

    /// Makes the mailbox as the app does: the server makes the password and keeps it for the copy program.
    fn make_mailbox(&mut self, address: &str) {
        match self.order(|server, known| server.make_mailbox(known, address, &mut OsRng)) {
            Ok(Got::Mailbox(Made::ByTheServer(password))) => {
                self.passwords.insert(address.to_string(), password.expose().to_string());
            }
            Ok(_) => panic!("{address} was there already"),
            Err(words) => panic!("no mailbox {address}: {words}"),
        }
    }

    fn delete_mailbox(&self, address: &str) {
        let local = address.split('@').next().unwrap_or_default();
        let id = self.account_id(local);
        assert!(!id.is_empty(), "an account to delete");
        self.sh(&format!("set -e\n. /etc/stalwart/cli.env\nexport STALWART_URL STALWART_USER STALWART_PASSWORD\n/opt/stalwart/bin/stalwart-cli --no-color delete Account --ids {id} </dev/null\n"));
    }

    fn account_id(&self, local: &str) -> String {
        let out = self.sh("set -e\n. /etc/stalwart/cli.env\nexport STALWART_URL STALWART_USER STALWART_PASSWORD\n/opt/stalwart/bin/stalwart-cli --no-color query Account --json --fields name </dev/null\n");
        out.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v["name"] == local || v["name"].as_str().is_some_and(|n| n.split('@').next() == Some(local)))
            .and_then(|v| v["id"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// Everything in the mailbox but the drafts and the trash.
    fn snapshot(&self, address: &str) -> Vec<Seen> {
        let mut jmap = self.login(address);
        let folders = jmap.folders().expect("the folders");
        let mut out = Vec::new();
        let ids: Vec<String> = folders.ids().cloned().collect();
        for folder in ids {
            let mut at = 0;
            loop {
                let page = jmap.query(&folder, When::default(), at, 500).expect("a listing").ids;
                for chunk in page.chunks(50) {
                    for info in jmap.get(chunk).expect("the messages") {
                        let bytes = jmap.download(&info.blob_id, 64 * 1024 * 1024).expect("the bytes");
                        let place = if folders.inbox.as_ref() == Some(&folder) { "Inbox" } else if folders.junk.as_ref() == Some(&folder) { "Spam" } else { folders.place_of(&info.mailbox_ids).unwrap_or("?") };
                        let mut flags: Vec<String> = info.keywords.iter().map(|k| k.to_ascii_lowercase()).filter(|k| ["$seen", "$flagged", "$answered"].contains(&k.as_str())).collect();
                        flags.sort();
                        out.push((info.received_at, place.to_string(), flags, sha256_hex(&bytes)));
                    }
                }
                if page.len() < 500 {
                    break;
                }
                at += page.len();
            }
        }
        out.sort();
        out
    }

    fn put(&self, address: &str, place: &str, received: u64, flags: &[&str], bytes: &[u8]) {
        let mut jmap = self.login(address);
        let folder = jmap.folder_for(place).unwrap_or_else(|e| panic!("{place}: {e:?}"));
        let keywords: Vec<String> = flags.iter().map(|f| (*f).to_string()).collect();
        jmap.import(&NewEmail { bytes, folder: &folder, received_at: received, keywords: &keywords }).unwrap_or_else(|e| panic!("import: {e:?}"));
    }

    /// A person moves the message with this hash into a folder.
    fn file(&self, address: &str, hash: &str, place: &str) {
        let mut jmap = self.login(address);
        let folder = jmap.folder_for(place).unwrap_or_else(|e| panic!("{place}: {e:?}"));
        let inbox = jmap.folders().expect("the folders").inbox.expect("an Inbox");
        let ids = jmap.query(&inbox, When::default(), 0, 50).expect("a listing").ids;
        for info in jmap.get(&ids).expect("the messages") {
            if sha256_hex(&jmap.download(&info.blob_id, 1024 * 1024).unwrap_or_default()) == hash {
                let body = serde_json::json!({ "using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"], "methodCalls": [["Email/set", { "accountId": jmap.account(), "update": { info.id.clone(): { "mailboxIds": { folder.clone(): true } } } }, "c"]] });
                fs::write("/run/mct-move.json", body.to_string()).expect("a file");
                fs::write("/run/mct-move.netrc", format!("machine 127.0.0.1 login {address} password {}\n", self.passwords[address])).expect("a file");
                let said = self.sh("curl -s --netrc-file /run/mct-move.netrc -H 'Content-Type: application/json' -d @/run/mct-move.json http://127.0.0.1:8080/jmap/\nrm -f /run/mct-move.netrc /run/mct-move.json\n");
                assert!(said.contains("\"updated\""), "{said}");
                return;
            }
        }
        panic!("no such message");
    }

    fn unit(&self, name: &str) -> String {
        self.sh(&format!("systemctl is-active {name}.service || true\n")).trim().to_string()
    }

    fn key(&self, id: &str, secret: &str) -> Outcome<()> {
        let key = drive::key(id, secret)?;
        self.order(|server, known| server.give_key(known, &key, &mut OsRng))
    }

    fn step<T>(&mut self, what: &str, result: Outcome<T>) {
        let fine = result.is_ok();
        if let Err(words) = &result {
            println!("     {words:?}");
        }
        self.check(what, fine);
    }

    fn deliver_state(&self) -> serde_json::Value {
        serde_json::from_str(&self.sh(&format!("runuser -u {DELIVER_USER} -- /usr/local/bin/azdrive deliver status --json\n"))).unwrap_or_default()
    }
}

/// The keyring of the device: in memory, gone with the program.
#[derive(Default)]
struct Ring(Mutex<BTreeMap<String, String>>);

impl KeyringStore for Ring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_string(), secret.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(key);
        Ok(())
    }
}

/// A device of the drive: the drive's key in a keyring of its own, and the whole bucket.
struct Device {
    bucket: Arc<S3Drive>,
    keyring: Arc<Ring>,
}

impl Device {
    fn new(endpoint: &str) -> (Device, DropKey) {
        let config = S3Config { endpoint: endpoint.to_string(), region: "auto".to_string(), bucket: BUCKET.to_string(), path_style: true };
        let bucket = Arc::new(S3Drive::new(config, Credentials::new("OWNER", "owner-secret"), Box::new(UreqTransport::new())).expect("the bucket"));
        let keyring = Arc::new(Ring::default());
        let cheap = RecoveryKdf::with_cost(64, 1, 1).expect("a test's cost");
        device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), DRIVE, cheap).expect("an encrypted drive");
        let key = device::load_drive_key(keyring.as_ref(), DRIVE).expect("the keyring").expect("the drive's key");
        let permit = device::drop_key_permit(bucket.as_ref(), keyring.as_ref(), DRIVE, &key).expect("the permit");
        let record = hybrid_drop::enable(&permit, bucket.as_ref(), &key, DRIVE).expect("the drop key");
        (Device { bucket, keyring }, DropKey { suite: record.suite, key_id: record.key_id, public: record.public })
    }

    /// Files what waits and gives the open drive.
    fn open(&self) -> (Arc<dyn Drive>, u64) {
        let bucket: Arc<dyn Drive> = self.bucket.clone();
        let drive = mail_drive::wrap_auto(bucket, DRIVE, self.keyring.clone(), RestoreSource::none("a bed has no token server"));
        let filed = mail_drive::receive_drops_into(&drive, self.keyring.as_ref()).expect("the drops are filed");
        assert!(filed.waiting.is_none(), "{filed:?}");
        (drive, filed.delivered)
    }
}

struct FromDrive {
    drive: Arc<dyn Drive>,
    total: u64,
    left: VecDeque<mail_restore::Kept>,
}

impl Copies for FromDrive {
    fn total(&self) -> u64 {
        self.total
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        let batch = mail_restore::next_batch(self.drive.as_ref(), &mut self.left, 1024 * 1024).map_err(|_| Words::new("azworkspace-back-storage"))?;
        Ok(batch.map(|b| Batch { frames: b.bytes, messages: b.messages }))
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn message(subject: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("From: ben@example.net\r\nTo: anna@example.org\r\nSubject: {subject}\r\nMessage-ID: <{subject}@example.net>\r\n\r\n").into_bytes();
    out.extend_from_slice(body);
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|at| args.get(at + 1)).cloned();
    let (Some(program), Some(root_program)) = (value("--azdrive").map(PathBuf::from), value("--program").map(PathBuf::from)) else {
        eprintln!("usage: azworkspace-mailcopy --azdrive FILE --program FILE [--domain example.org] [--work DIR]");
        return ExitCode::from(64);
    };
    let owner = Owner::of(&PathBuf::from(value("--work").unwrap_or_else(|| "azworkspace-mailcopy-work".to_string())), &root_program).expect("the owner");
    let domain = value("--domain").unwrap_or_else(|| "example.org".to_string());
    let (anna, ben) = (format!("anna@{domain}"), format!("ben@{domain}"));

    let store = DriveStore::new(BUCKET);
    let (endpoint, _) = store.serve("127.0.0.1:9100").expect("the port of the storage");
    store.add_key("OWNER", "owner-secret", Rights::Full);
    store.add_key("AZKWIDE", "wide-secret-0001", Rights::Full);
    // what a person gets wrong by hand: one right too many, each in its own key
    let copies = || Allow { prefix: DROP.to_string(), write: true, ..Allow::default() };
    let sloppy = [
        ("AZKSEES", vec![copies(), Allow { read: true, ..Allow::default() }]),
        ("AZKWRITES", vec![Allow { write: true, ..Allow::default() }]),
        ("AZKDELETES", vec![Allow { delete: true, ..copies() }]),
        ("AZKLISTS", vec![copies(), Allow { prefix: "mail/".to_string(), list: true, ..Allow::default() }]),
    ];
    for (id, rights) in &sloppy {
        store.add_key(id, "sloppy-secret-0001", Rights::Mix(rights.clone()));
    }
    store.add_key("AZKONE", "one-secret-0001", Rights::Add(DROP.to_string()));
    store.add_key("AZKTWO", "two-secret-0001", Rights::Add(DROP.to_string()));
    store.add_key("AZKTHREE", "three-secret-0001", Rights::Mix(vec![copies()]));
    let (device, drop_key) = Device::new(&endpoint);
    let target = Target { host: "127.0.0.1".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/none"), known_hosts: PathBuf::from("/none") };
    let mut bed = Bed { here: Here, owner, endpoint, target, limits: Limits::default(), store, failed: 0, passwords: BTreeMap::new() };

    // ---- the four steps, without a key ----
    let bytes = fs::read(&program).expect("the program");
    let triple = "x86_64-unknown-linux-musl";
    let list = [ServerBinary { name: "azdrive".to_string(), version: "0.5.0".to_string(), target: triple.to_string(), url: String::new(), sha256: sha256_hex(&bytes), size: bytes.len() as u64, local_path: Some(program.to_string_lossy().into_owned()) }];
    let result = apply_deliver(&bed.here, &bed.target, &list, triple, Path::new("/"), &bed.limits);
    bed.step("the program, the users and the units are installed", result);
    bed.make_mailbox(&anna);
    bed.make_mailbox(&ben);

    // the mail that is there before the copy begins
    let old = now() - 400 * 86_400;
    let mut big: Vec<u8> = (0..3_000_000u32).map(|i| b'a' + (i % 23) as u8).collect();
    for at in (0..big.len()).step_by(77) {
        big[at] = b'\n';
    }
    for n in 0..60u64 {
        bed.put(&anna, "Inbox", old + n * 1000, if n % 3 == 0 { &["$seen"] } else { &[] }, &message(&format!("old-{n}"), format!("text {n}\r\n").as_bytes()));
    }
    bed.put(&anna, "Inbox", old + 5, &["$seen", "$flagged", "$answered"], &message("umlaut", "Grüße, 8 bit \u{2713}\r\n".as_bytes()));
    bed.put(&anna, "Inbox", old + 6, &[], &message("big", &big));
    bed.put(&anna, "Spam", old + 7, &[], &message("spam", b"win\r\n"));
    bed.put(&anna, "Sent", old + 8, &["$seen"], &message("sent", b"mine\r\n"));
    bed.put(&anna, "Kunden/2026", old + 9, &[], &message("filed", b"a folder in a folder\r\n"));
    bed.put(&anna, "Kunden/a%2Fb", old + 10, &[], &message("slash", b"a folder with a slash in its name\r\n"));
    bed.put(&ben, "Inbox", old + 11, &[], &message("of-ben", b"not anna's\r\n"));
    let before = bed.snapshot(&anna);
    bed.check(&format!("{} old messages of anna in {} folders", before.len(), before.iter().map(|m| &m.1).collect::<std::collections::BTreeSet<_>>().len()), before.len() == 66);

    let result = drive::drive(DRIVE, STORE, "auto", BUCKET, &drop_key).and_then(|drive| bed.set_drive(&drive));
    bed.step("the server knows where the drive is", result);
    let both = [anna.as_str(), ben.as_str()];
    let result = bed.set_rules(&both, Then::Stays);
    bed.step("the server has the rules", result);
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("without a key nothing runs: {state:?}"), state.0 != "active" && state.1 != "active");

    // ---- the key ----
    let refused = bed.key("AZKONE", "wrong-secret").err().map(|w| w.key);
    bed.check(&format!("a wrong key is refused: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-denied"));
    let refused = bed.key("AZKWIDE", "wide-secret-0001").err().map(|w| w.key);
    bed.check(&format!("a key for the whole drive is refused: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-wide"));
    for (id, _) in &sloppy {
        let refused = bed.key(id, "sloppy-secret-0001").err().map(|w| w.key);
        bed.check(&format!("{id}, one right too many: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-wide"));
    }
    bed.check("none of them is on the server", !Path::new(KEY).exists() && !Path::new(KEY_LINES).exists() && !Path::new(OPEN_KEY).exists());
    let result = bed.key("AZKONE", "one-secret-0001");
    bed.check(&format!("a key that only adds is taken: {result:?}"), result.is_ok());
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("both units run: {state:?}"), state == ("active".to_string(), "active".to_string()));
    // the pattern does not match itself, or the look would find its own arguments
    let found = bed.sh("grep -rl '[o]ne-secret-0001' /etc /var /tmp /home 2>/dev/null; journalctl --no-pager 2>/dev/null | grep -c '[o]ne-secret-0001'; for p in /proc/[0-9]*; do tr '\\0' ' ' < $p/cmdline 2>/dev/null; tr '\\0' ' ' < $p/environ 2>/dev/null; done | grep -c '[o]ne-secret-0001'; stat -c '%a %U' /etc/azlin/drive.credentials.json\n");
    bed.check(&format!("the key is in no file, log, argument or environment: {:?}", found.lines().collect::<Vec<_>>()), found.lines().collect::<Vec<_>>() == ["0", "0", "600 root"]);
    let read_as = |user: &str| format!("runuser -u {user} -- cat {OPEN_KEY} 2>/dev/null | grep -c AZKONE\n");
    let (own, other) = (bed.sh(&read_as(SYNC_USER)), bed.sh(&read_as(DELIVER_USER)));
    bed.check("only the user of the sync side reads the opened key", own.trim() == "1" && other.trim() == "0");

    // ---- old mail and new mail ----
    let copied = |bed: &Bed| bed.store.names(DROP).len();
    bed.wait("the old mail of both mailboxes is in the storage", 240, &mut |bed| copied(bed) == 67);
    bed.put(&anna, "Inbox", now(), &[], &message("new-1", b"arrived later\r\n"));
    bed.wait("new mail is copied", 60, &mut |bed| copied(bed) == 68);
    bed.wait("the copy program says so", 60, &mut |bed| {
        let state = bed.deliver_state();
        let boxes = state["mailboxes"].as_array().cloned().unwrap_or_default();
        boxes.iter().map(|m| m["counts"]["kept"].as_u64().unwrap_or(0)).sum::<u64>() == 68 && boxes.iter().all(|m| m["last_verified_at"].as_u64().is_some() && m["counts"]["failed"] == 0)
    });
    let reads = bed.store.log().iter().filter(|l| l.starts_with("AZKONE") && !l.contains(" PUT ") && !l.contains(" POST ") && !l.contains(" DELETE ") && !l.ends_with(" 403")).count();
    bed.check(&format!("the server's key read nothing ({reads} reads answered), no upload is left ({})", bed.store.unfinished()), reads == 0 && bed.store.unfinished() == 0);

    // ---- an outage, a revoked key, a change ----
    bed.store.set_down(true);
    bed.put(&anna, "Inbox", now(), &[], &message("new-2", b"while the storage is away\r\n"));
    thread::sleep(Duration::from_secs(12));
    bed.store.set_down(false);
    bed.wait("mail of an outage follows", 120, &mut |bed| copied(bed) == 69);
    bed.store.revoke_key("AZKONE");
    bed.put(&anna, "Inbox", now(), &[], &message("new-3", b"after the key ended\r\n"));
    thread::sleep(Duration::from_secs(25));
    let said = bed.sh(&format!("runuser -u {SYNC_USER} -- /usr/local/bin/azdrive sync status --json\n"));
    bed.check("a key that ended at the storage is named, and the mail waits", said.contains("storage-denied") && copied(&bed) == 69);
    let refused = bed.key("AZKWIDE", "wide-secret-0001").err().map(|w| w.key);
    bed.check(&format!("a change to a wide key is refused: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-wide"));
    let still = bed.sh(&read_as(SYNC_USER));
    bed.check("the key before is back", still.trim() == "1");
    let result = bed.key("AZKTWO", "two-secret-0001");
    bed.check(&format!("the new key is taken: {result:?}"), result.is_ok());
    bed.wait("and what waited is copied", 120, &mut |bed| copied(bed) == 70);

    // ---- what goes wrong while a key is changed ----
    let loaded = |bed: &Bed| bed.sh(&format!("cat {OPEN_KEY}\n"));
    let since = |bed: &Bed| bed.sh("systemctl show --property=ActiveEnterTimestampMonotonic azlin-sync.service azlin-deliver.service\n");
    let give = |bed: &Bed, id: &str, secret: &str| bed.key(id, secret).map_err(|w| w.key);
    let running = since(&bed);
    bed.store.set_other_etags(true);
    let refused = give(&bed, "AZKTHREE", "three-secret-0001");
    bed.store.set_other_etags(false);
    bed.check(&format!("a storage that proves nothing is named: {refused:?}"), refused == Err("azworkspace-sync-code-unproven".to_string()));
    bed.check("a refused key does not even stop the copy", since(&bed) == running && loaded(&bed).contains("AZKTWO"));
    // the program that carries out the order is killed while the key is tried; this machine is the bed's own
    bed.store.set_slow(Duration::from_millis(700));
    let ended = thread::scope(|scope| {
        let run = scope.spawn(|| give(&bed, "AZKWIDE", "wide-secret-0001"));
        thread::sleep(Duration::from_secs(2));
        bed.sh("for p in /proc/[0-9]*; do if [ \"$(cat $p/comm 2>/dev/null)\" = azlin-root ]; then kill -9 ${p#/proc/}; fi; done\n");
        run.join().expect("the thread")
    });
    bed.store.set_slow(Duration::ZERO);
    bed.sh("systemctl restart azlin-sync.service\nsleep 2\n");
    bed.check(&format!("a run that is killed ({ended:?}) leaves the key in use, also after a restart"), ended.is_err() && loaded(&bed).contains("AZKTWO"));
    // two orders at once: a connection that broke while its order goes on, and a second press
    bed.store.set_slow(Duration::from_millis(400));
    let (first, second) = thread::scope(|scope| {
        let first = scope.spawn(|| give(&bed, "AZKWIDE", "wide-secret-0001"));
        thread::sleep(Duration::from_secs(1));
        let second = scope.spawn(|| {
            for _ in 0..5 {
                match give(&bed, "AZKTHREE", "three-secret-0001") {
                    Err(key) if key == "azworkspace-orders-busy" => {}
                    said => return said,
                }
            }
            Err("the server was busy five times".to_string())
        });
        (first.join().expect("the thread"), second.join().expect("the thread"))
    });
    bed.store.set_slow(Duration::ZERO);
    bed.check(&format!("two runs at once: {first:?}, {second:?}"), first == Err("azworkspace-drive-key-wide".to_string()) && second == Ok(()));
    bed.check("the server has the key the second one named", loaded(&bed).contains("AZKTHREE") && bed.unit("azlin-sync") == "active" && bed.unit("azlin-deliver") == "active");
    let before = bed.snapshot(&anna);
    bed.check(&format!("anna has {} messages, all still on the server", before.len()), before.len() == 69);

    // ---- the mailbox is lost ----
    let (drive, filed) = device.open();
    let counts = mail_restore::mailboxes(drive.as_ref()).expect("the markers");
    bed.check(&format!("a device files the {filed} copies and knows whose they are: {counts:?}"), filed == 70 && counts.get(&anna) == Some(&69) && counts.get(&ben) == Some(&1));
    bed.delete_mailbox(&anna);
    bed.check("the mailbox is deleted", bed.account_id("anna").is_empty() && HttpConnect.connect(JMAP, &anna, &bed.passwords[&anna]).is_err());
    bed.make_mailbox(&anna);
    bed.check("it is made again and empty", bed.snapshot(&anna).is_empty());
    // one message before the copy program looks at the new mailbox (old mail: copied and kept), one after
    let early = message("early", b"arrived before the first look\r\n");
    bed.put(&anna, "Inbox", now(), &[], &early);
    thread::sleep(Duration::from_secs(20));
    let after = message("after", b"arrived in the new mailbox\r\n");
    bed.put(&anna, "Inbox", now(), &[], &after);
    bed.wait("mail of the new mailbox is copied, whatever ids the old one had", 60, &mut |bed| copied(bed) == 2);

    // ---- and comes back ----
    let bring = |bed: &Bed| {
        let messages = mail_restore::list(drive.as_ref(), &anna).expect("the copies");
        let mut copies = FromDrive { drive: drive.clone(), total: messages.len() as u64, left: messages.into() };
        let mut progress = Progress { told: &mut |_, _| GoOn::Yes, wait: &mut thread::sleep };
        bed.order(|server, known| server.bring_back_copies(known, &anna, &mut copies, &mut OsRng, &mut progress))
    };
    let begin = Instant::now();
    let result = bring(&bed);
    bed.check(&format!("the copies go back: {result:?} in {} ms", begin.elapsed().as_millis()), result == Ok(Back { restored: 69, present: 0, failed: 0 }));
    let (hash, early) = (sha256_hex(&after), sha256_hex(&early));
    let restored: Vec<Seen> = bed.snapshot(&anna).into_iter().filter(|m| m.3 != hash && m.3 != early).collect();
    let same = restored == before;
    if !same {
        for m in before.iter().filter(|m| !restored.contains(m)) {
            println!("     lost or changed: {m:?}");
        }
        for m in restored.iter().filter(|m| !before.contains(m)) {
            println!("     not from before: {m:?}");
        }
    }
    bed.check("time, folder, flags and bytes of every message are the ones from before", same);
    let result = bring(&bed);
    bed.check(&format!("a second run doubles nothing: {result:?}"), result == Ok(Back { restored: 0, present: 69, failed: 0 }) && bed.snapshot(&anna).len() == 71);
    bed.check("ben's mail is untouched", bed.snapshot(&ben).len() == 1);
    let state = bed.unit("azlin-deliver");
    bed.check(&format!("the copy program runs again after all the batches: {state}"), state == "active");

    // ---- a message that a person files is not deleted from there ----
    let filed = message("filed-later", b"arrived, then filed\r\n");
    bed.put(&anna, "Inbox", now(), &[], &filed);
    let copies = copied(&bed);
    bed.wait("one more message is copied", 60, &mut |bed| copied(bed) == copies + 1);
    bed.file(&anna, &sha256_hex(&filed), "Kunden/2026");

    // ---- the rule deletes copied mail at once: what came back stays ----
    let result = bed.set_rules(&both, Then::Goes { after: Seconds::try_from(0).expect("at once"), old: OldMail::Stays });
    bed.step("the rule deletes copied mail from now on", result);
    bed.wait("the message that was copied is deleted from the server", 60, &mut |bed| !bed.snapshot(&anna).iter().any(|m| m.3 == hash));
    thread::sleep(Duration::from_secs(20));
    let left: Vec<Seen> = bed.snapshot(&anna);
    let filed = sha256_hex(&filed);
    let kept: Vec<Seen> = left.iter().filter(|m| m.3 != early && m.3 != filed).cloned().collect();
    bed.check("what was brought back is still there and was not copied a second time", kept == before && copied(&bed) == 3);
    bed.check("the message that was filed is still in its folder", left.iter().any(|m| m.3 == filed && m.1 == "Kunden/2026"));
    bed.check("mail from before the first look is kept too", left.len() == before.len() + 2);

    // ---- the key goes ----
    let result = bed.order(|server, known| server.take_key(known, &mut OsRng));
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("the key is taken away: {result:?} {state:?}"), result.is_ok() && state.0 != "active" && state.1 != "active" && !Path::new(KEY).exists() && !Path::new(OPEN_KEY).exists() && !Path::new(KEY_LINES).exists());
    bed.check("the mail stays", bed.snapshot(&anna) == left);

    println!("{}", if bed.failed == 0 { "ALL PASS".to_string() } else { format!("{} FAILED", bed.failed) });
    ExitCode::from(u8::from(bed.failed > 0))
}

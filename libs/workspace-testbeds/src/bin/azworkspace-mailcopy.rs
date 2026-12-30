//! `azworkspace-mailcopy`: the copy of the mail, from the key of the server to a mailbox that comes back.
//!
//! ```text
//! azworkspace-mailcopy --azdrive FILE --program FILE [--domain example.org] [--owner DIR]
//! azworkspace-mailcopy --azdrive FILE --program FILE [--domain example.org] [--owner DIR] --line < mail-copy.txt
//! ```
//!
//! It runs as root ON the computer it changes, which must be one of its own (a container with systemd) where a
//! real Stalwart runs as the app installs it (JMAP on `127.0.0.1:8080`) with the domain made. `--program` is
//! `azlin-root` for this computer. It gets the orders of the app, and the folder `--owner` holds the key that signs
//! them: the same one that set the mail server up. There is no SSH: `sh` starts what the app starts on a server.
//!
//! The first call puts `azdrive` there and prints the command for a computer that is signed in to a space of a
//! storage for trials. The command writes `mail-copy.txt`, and the second call reads it from the standard input. So
//! the key of the server is in no file of this computer but the one that the order writes.
//!
//! What goes back into the lost mailbox is made here, from what was in it before.
//!
//! Every line is `PASS` or `FAIL` with what was looked at. The exit code is 1 when one failed.

use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_deliver::{
    jmap::{HttpConnect, Jmap, JmapConnect, NewEmail, When},
    setup::SetUp,
};
use azlin_orders::{OsRng, SecretText};
use azlin_root::server::drive::{KEY, KEY_LINES, OPEN_KEY, RULES};
use azlin_run_program::{End, Env, Input, Program, Run, Time, Zeroizing, NETWORK, SYSTEM};
use azul_storage::sigv4::sha256_hex;
use azworkspace_core::{
    server_files::DELIVER_USER,
    server_orders::{
        drive::{self, Back, Batch, Copies, GoOn, Key, OldMail, Progress, Seconds, Then},
        mail::{Got, Made},
        program::Version,
        Known, OwnedServer,
    },
    ssh::{Command, HostKey, Output, Reached, SshTransport, Target},
    words::{Outcome, Words},
};
use azworkspace_testbeds::{
    mail_copy_line::orders_of,
    owner::Owner,
    trial::{Login, Trial},
};
use serde_json::json;

const JMAP: &str = "http://127.0.0.1:8080";
/// The account of the program that brings the mail to the storage.
const SYNC_USER: &str = "azlin-sync";
/// The most bytes that go back with one order.
const MOST_BACK: usize = 1024 * 1024;

/// Ends the program that carries out an order.
static KILL: Command = Command::fixed(r#"for p in /proc/[0-9]*; do if [ "$(cat $p/comm 2>/dev/null)" = azlin-root ]; then kill -9 ${p#/proc/}; fi; done"#);

/// Every place below `folder` where the text stands. A file that cannot be read does not count.
fn holds(folder: &Path, text: &[u8], found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => holds(&entry.path(), text, found),
            Ok(kind) if kind.is_file() => {
                if fs::read(entry.path()).is_ok_and(|bytes| bytes.windows(text.len()).any(|part| part == text)) {
                    found.push(entry.path());
                }
            }
            _ => {}
        }
    }
}

/// Where the key is on this computer besides the memory of the program that uses it: a file, the log of the system, the arguments or the environment of
/// a program.
fn traces(key: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for folder in ["/etc", "/var", "/tmp", "/home"] {
        holds(Path::new(folder), key.as_bytes(), &mut found);
    }
    if printed("journalctl", &["--no-pager"]).contains(key) {
        found.push(PathBuf::from("journalctl"));
    }
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        for file in ["cmdline", "environ"] {
            let file = entry.path().join(file);
            if fs::read(&file).is_ok_and(|bytes| bytes.windows(key.len()).any(|part| part == key.as_bytes())) {
                found.push(file);
            }
        }
    }
    found
}

/// The same key with other seeds: nobody has let it in.
fn stranger(key: &Key) -> Key {
    let digits = key.key.expose();
    // the first four are the number of its kind
    let (kind, seeds) = digits.split_at(4);
    let seeds: String = seeds.chars().map(|digit| if digit == '0' { '1' } else { '0' }).collect();
    Key { key: SecretText::new(format!("{kind}{seeds}")), ..key.clone() }
}

/// This computer as the server of the app.
struct Here;

/// What a program of this computer prints.
fn printed(program: &'static str, words: &[&str]) -> String {
    match Run::new(Program::on_path(program), words.iter().copied(), Env::ours(&[SYSTEM]), Time::AtMost(Duration::from_secs(300))).run() {
        Ok(ran) => ran.out.text().into_owned(),
        Err(why) => panic!("{program}: {why}"),
    }
}

impl SshTransport for Here {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> Outcome<Output> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn start(&self, _target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        let unreachable = || Words::new("azworkspace-ssh-unreachable");
        let run = Run::new(Program::on_path("sh"), ["-c", &command.text()], Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(timeout)).input(Input::Bytes(input));
        match run.run() {
            Ok(ran) => match (ran.end, ran.out.whole()) {
                (End::Code(code), Ok(printed)) => Reached::Ran { code, printed: printed.to_vec() },
                (_, _) => Reached::Broke(unreachable()),
            },
            Err(_) => Reached::NotStarted(unreachable()),
        }
    }
}

/// One message as it is compared: when, where, which flags, which bytes.
type Seen = (u64, String, Vec<String>, String);

struct Bed {
    trial: Trial,
    admin: Login,
    failed: u32,
    logins: BTreeMap<String, Login>,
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

    fn order<T>(&self, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> Outcome<T>) -> Outcome<T> {
        self.trial.order(orders)
    }

    /// The usual waits are too long for a trial, and a container has little space.
    fn set_rules(&self, addresses: &[&str], then: Then) -> Outcome<()> {
        let rules = drive::rules(addresses.iter().map(|address| (*address, then)))?;
        self.order(|server, known| server.set_rules(known, &rules, &mut OsRng))?;
        let mut file: serde_json::Value = serde_json::from_slice(&fs::read(RULES).expect("the rules")).expect("JSON");
        file["poll_seconds"] = 5.into();
        file["min_free_bytes"] = (1024 * 1024).into();
        fs::write(RULES, file.to_string()).expect("the same file");
        printed("systemctl", &["try-restart", "azlin-deliver.service"]);
        Ok(())
    }

    fn login(&self, address: &str) -> Box<dyn Jmap> {
        HttpConnect.connect(JMAP, address, self.logins[address].password.expose()).unwrap_or_else(|e| panic!("{address}: {e:?}"))
    }

    /// Makes the mailbox as the app does: the server makes the password and keeps it for the copy program.
    fn make_mailbox(&mut self, address: &str) {
        match self.order(|server, known| server.make_mailbox(known, address, &mut OsRng)) {
            Ok(Got::Mailbox(Made::ByTheServer(password))) => {
                self.logins.insert(address.to_string(), Login { user: address.to_string(), password });
            }
            Ok(_) => panic!("{address} was there already"),
            Err(words) => panic!("no mailbox {address}: {words}"),
        }
    }

    fn delete_mailbox(&self, address: &str) {
        let id = self.account_id(address).expect("an account to delete");
        self.trial.call(&self.admin, "x:Account/set", json!({ "destroy": [id] })).expect("the account goes");
    }

    /// The number of the account of `address`. `None`: the mail server has none.
    fn account_id(&self, address: &str) -> Option<String> {
        let all = json!({ "#ids": { "resultOf": "0", "name": "x:Account/query", "path": "/ids" }, "properties": ["name"] });
        let found = self.trial.calls(&self.admin, &[("x:Account/query", json!({})), ("x:Account/get", all)]).expect("the accounts");
        let local = address.split('@').next();
        let accounts = found[1]["list"].as_array().expect("a list of accounts");
        let one = accounts.iter().find(|one| one["name"].as_str().is_some_and(|name| name.split('@').next() == local))?;
        Some(one["id"].as_str().expect("the number of an account").to_string())
    }

    /// Everything in the mailbox but the drafts and the trash.
    fn snapshot(&self, address: &str) -> Vec<Seen> {
        self.messages(address).into_iter().map(|(seen, _)| seen).collect()
    }

    /// The same with the bytes.
    fn messages(&self, address: &str) -> Vec<(Seen, Vec<u8>)> {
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
                        out.push(((info.received_at, place.to_string(), flags, sha256_hex(&bytes)), bytes));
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
                let update = json!({ "accountId": jmap.account(), "update": { &info.id: { "mailboxIds": { &folder: true } } } });
                self.trial.call(&self.logins[address], "Email/set", update).expect("the message moves");
                return;
            }
        }
        panic!("no such message");
    }

    fn unit(&self, name: &str) -> String {
        printed("systemctl", &["is-active", &format!("{name}.service")]).trim().to_string()
    }

    fn key(&self, key: &Key) -> Outcome<()> {
        self.order(|server, known| server.give_key(known, key, &mut OsRng))
    }

    /// How many mails the storage has, by what `azdrive deliver` has written down. It counts one only when enough servers of the storage have signed.
    fn copied(&self) -> u64 {
        let state = self.deliver_state();
        state["mailboxes"].as_array().into_iter().flatten().map(|one| one["counts"]["kept"].as_u64().unwrap_or(0) + one["counts"]["deleted"].as_u64().unwrap_or(0)).sum()
    }

    fn sync_state(&self) -> String {
        printed("runuser", &["-u", SYNC_USER, "--", "/usr/local/bin/azdrive", "sync", "status", "--json"])
    }

    fn step<T>(&mut self, what: &str, result: Outcome<T>) {
        let fine = result.is_ok();
        if let Err(words) = &result {
            println!("     {words:?}");
        }
        self.check(what, fine);
    }

    fn deliver_state(&self) -> serde_json::Value {
        let said = printed("runuser", &["-u", DELIVER_USER, "--", "/usr/local/bin/azdrive", "deliver", "status", "--json"]);
        serde_json::from_str(&said).unwrap_or_else(|why| json!({ "why": why.to_string() }))
    }
}

/// Messages on their way back into the mailbox, each a line and its bytes as `azdrive` reads them.
struct Lost {
    total: u64,
    left: VecDeque<Vec<u8>>,
}

impl Lost {
    fn of(messages: &[(Seen, Vec<u8>)]) -> Lost {
        let frame = |((received, place, flags, _), bytes): &(Seen, Vec<u8>)| {
            let folder = if place == "Spam" { "Spam" } else { "Inbox" };
            let mut meta = json!({ "v": 1, "received": received, "folder": folder, "keywords": flags });
            if place != folder {
                meta["place"] = place.as_str().into();
            }
            let mut frame = json!({ "len": bytes.len(), "meta": meta }).to_string().into_bytes();
            frame.push(b'\n');
            frame.extend_from_slice(bytes);
            frame
        };
        Lost { total: messages.len() as u64, left: messages.iter().map(frame).collect() }
    }
}

impl Copies for Lost {
    fn total(&self) -> u64 {
        self.total
    }

    fn next_batch(&mut self) -> Outcome<Option<Batch>> {
        let Some(mut frames) = self.left.pop_front() else { return Ok(None) };
        let mut messages = 1;
        while let Some(next) = self.left.pop_front_if(|next| frames.len() + next.len() <= MOST_BACK) {
            frames.extend_from_slice(&next);
            messages += 1;
        }
        Ok(Some(Batch { frames, messages }))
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
        eprintln!("usage: azworkspace-mailcopy --azdrive FILE --program FILE [--domain example.org] [--owner DIR] [--line < mail-copy.txt]");
        return ExitCode::from(64);
    };
    let owner = Owner::of(&PathBuf::from(value("--owner").unwrap_or_else(|| "azworkspace-trial-owner".to_string())), &root_program).expect("the owner");
    let domain = value("--domain").unwrap_or_else(|| "example.org".to_string());
    let (anna, ben) = (format!("anna@{domain}"), format!("ben@{domain}"));

    let target = Target { host: "127.0.0.1".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/none"), known_hosts: PathBuf::from("/none") };
    let trial = Trial { ssh: Box::new(Here), target, owner };
    let admin = trial.administrator().expect("the administrator of the mail server");
    let mut bed = Bed { trial, admin, failed: 0, logins: BTreeMap::new() };

    // ---- the four steps, without a key ----
    let bytes = fs::read(&program).expect("the program");
    let version = Version::try_from(azdrive_cli::app::VERSION.trim_start_matches("azdrive ")).expect("the version of the program");
    let result = bed.order(|server, known| server.bring_drive(known, version, &bytes, &mut OsRng));
    bed.step("the program, the users and the units are installed", result);
    if !args.iter().any(|arg| arg == "--line") {
        let sender = bed.order(|server, known| server.show_sender(known, &mut OsRng)).expect("the key with which the server signs");
        println!("On a computer that is signed in to a space for trials:\n\necho SENDER={} | azdrive cloud mail-server - --out mail-copy.txt\n\nThen run this program again with --line and that file as its input.", sender.as_str());
        return ExitCode::from(u8::from(bed.failed > 0));
    }
    let mut line = Zeroizing::new(String::new());
    std::io::stdin().read_to_string(&mut line).expect("the line");
    let set_up = SetUp::read(&line).unwrap_or_else(|why| panic!("the line sets up no server: {why:?}"));
    let (drive, key) = orders_of(&set_up).expect("a line that an order can carry");
    bed.make_mailbox(&anna);
    bed.make_mailbox(&ben);

    // the mail that is there before the copy begins
    let old = now() - 400 * 86_400;
    let mut big: Vec<u8> = (0..9_000_000u32).map(|i| b'a' + (i % 23) as u8).collect();
    for at in (0..big.len()).step_by(77) {
        big[at] = b'\n';
    }
    for n in 0..60u64 {
        bed.put(&anna, "Inbox", old + n * 1000, if n % 3 == 0 { &["$seen"] } else { &[] }, &message(&format!("old-{n}"), format!("text {n}\r\n").as_bytes()));
    }
    bed.put(&anna, "Inbox", old + 5, &["$seen", "$flagged", "$answered"], &message("umlaut", "Grüße, 8 bit \u{2713}\r\n".as_bytes()));
    // this one goes in several pieces
    bed.put(&anna, "Inbox", old + 6, &[], &message("big", &big));
    bed.put(&anna, "Spam", old + 7, &[], &message("spam", b"win\r\n"));
    bed.put(&anna, "Sent", old + 8, &["$seen"], &message("sent", b"mine\r\n"));
    bed.put(&anna, "Kunden/2026", old + 9, &[], &message("filed", b"a folder in a folder\r\n"));
    bed.put(&anna, "Kunden/a%2Fb", old + 10, &[], &message("slash", b"a folder with a slash in its name\r\n"));
    bed.put(&ben, "Inbox", old + 11, &[], &message("of-ben", b"not anna's\r\n"));
    let before = bed.snapshot(&anna);
    bed.check(&format!("{} old messages of anna in {} folders", before.len(), before.iter().map(|m| &m.1).collect::<std::collections::BTreeSet<_>>().len()), before.len() == 66);

    let result = bed.order(|server, known| server.set_drive(known, &drive, &mut OsRng));
    bed.step("the server knows where the drive is", result);
    let both = [anna.as_str(), ben.as_str()];
    let result = bed.set_rules(&both, Then::Stays);
    bed.step("the server has the rules", result);
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("without a key nothing runs: {state:?}"), state.0 != "active" && state.1 != "active");

    // ---- the key ----
    let refused = bed.key(&stranger(&key)).err().map(|w| w.key);
    bed.check(&format!("a key that nobody let in is refused: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-denied"));
    bed.check("it is not on the server", !Path::new(KEY).exists() && !Path::new(KEY_LINES).exists() && !Path::new(OPEN_KEY).exists());
    let result = bed.key(&key);
    bed.check(&format!("the key of the line is taken: {result:?}"), result.is_ok());
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("both units run: {state:?}"), state == ("active".to_string(), "active".to_string()));
    let found = traces(key.key.expose());
    bed.check(&format!("the key is in no file, log, argument or environment: {found:?}"), found.is_empty());
    let can_read = |user: &str| printed("runuser", &["-u", user, "--", "cat", OPEN_KEY]).contains(key.member.as_str());
    bed.check("only the user of the sync side reads the opened key", can_read(SYNC_USER) && !can_read(DELIVER_USER));

    // ---- old mail and new mail ----
    bed.wait("the old mail of both mailboxes is in the storage", 240, &mut |bed| bed.copied() == 67);
    bed.put(&anna, "Inbox", now(), &[], &message("new-1", b"arrived later\r\n"));
    bed.wait("new mail is copied", 60, &mut |bed| bed.copied() == 68);
    let state = bed.deliver_state();
    let boxes = state["mailboxes"].as_array().cloned().unwrap_or_default();
    bed.check("nothing failed, and the time of the last copy is known", !boxes.is_empty() && boxes.iter().all(|m| m["last_verified_at"].as_u64().is_some() && m["counts"]["failed"] == 0));

    // ---- a change of the key that goes wrong ----
    let since = || printed("systemctl", &["show", "--property=ActiveEnterTimestampMonotonic", "azlin-sync.service", "azlin-deliver.service"]);
    let running = since();
    let refused = bed.key(&stranger(&key)).err().map(|w| w.key);
    bed.check(&format!("another key is refused: {refused:?}"), refused.as_deref() == Some("azworkspace-drive-key-denied"));
    bed.check("it does not even stop the copy, and the key from before is there", since() == running && can_read(SYNC_USER));
    // the program that carries out the order is killed while the key is tried; this machine is the bed's own
    let other = stranger(&key);
    let ended = thread::scope(|scope| {
        let run = scope.spawn(|| bed.key(&other).map_err(|w| w.key));
        thread::sleep(Duration::from_millis(300));
        bed.trial.run(KILL, &[]).expect("the program is killed");
        run.join().expect("the thread")
    });
    printed("systemctl", &["restart", "azlin-sync.service"]);
    bed.put(&anna, "Inbox", now(), &[], &message("new-2", b"after the restart\r\n"));
    bed.check(&format!("the order that was killed did not give the other key: {ended:?}"), ended.is_err());
    bed.wait("the key from before is in use after a restart", 120, &mut |bed| bed.copied() == 69);
    let said = bed.sync_state();
    bed.check("no code is left", !said.contains("storage-denied") && !said.contains("key-"));

    let before = bed.messages(&anna);
    bed.check(&format!("anna has {} messages, all still on the server", before.len()), before.len() == 68);

    // ---- the mailbox is lost ----
    bed.delete_mailbox(&anna);
    bed.check("the mailbox is deleted", bed.account_id(&anna).is_none() && HttpConnect.connect(JMAP, &anna, bed.logins[&anna].password.expose()).is_err());
    bed.make_mailbox(&anna);
    bed.check("it is made again and empty", bed.snapshot(&anna).is_empty());
    // one message before the copy program looks at the new mailbox (old mail: copied and kept), one after
    let copies = bed.copied();
    let early = message("early", b"arrived before the first look\r\n");
    bed.put(&anna, "Inbox", now(), &[], &early);
    thread::sleep(Duration::from_secs(20));
    let after = message("after", b"arrived in the new mailbox\r\n");
    bed.put(&anna, "Inbox", now(), &[], &after);
    bed.wait("mail of the new mailbox is copied, whatever ids the old one had", 60, &mut |bed| bed.copied() == copies + 2);

    // ---- and comes back ----
    let bring = |bed: &Bed| {
        let mut copies = Lost::of(&before);
        let mut progress = Progress { told: &mut |_, _| GoOn::Yes, wait: &mut thread::sleep };
        bed.order(|server, known| server.bring_back_copies(known, &anna, &mut copies, &mut OsRng, &mut progress))
    };
    let begin = Instant::now();
    let result = bring(&bed);
    bed.check(&format!("the copies go back: {result:?} in {} ms", begin.elapsed().as_millis()), result == Ok(Back { restored: 68, present: 0, failed: 0 }));
    let was: Vec<Seen> = before.iter().map(|(seen, _)| seen.clone()).collect();
    let (hash, early) = (sha256_hex(&after), sha256_hex(&early));
    let restored: Vec<Seen> = bed.snapshot(&anna).into_iter().filter(|m| m.3 != hash && m.3 != early).collect();
    let same = restored == was;
    if !same {
        for m in was.iter().filter(|m| !restored.contains(m)) {
            println!("     lost or changed: {m:?}");
        }
        for m in restored.iter().filter(|m| !was.contains(m)) {
            println!("     not from before: {m:?}");
        }
    }
    bed.check("time, folder, flags and bytes of every message are the ones from before", same);
    let result = bring(&bed);
    bed.check(&format!("a second run doubles nothing: {result:?}"), result == Ok(Back { restored: 0, present: 68, failed: 0 }) && bed.snapshot(&anna).len() == 70);
    bed.check("ben's mail is untouched", bed.snapshot(&ben).len() == 1);
    let state = bed.unit("azlin-deliver");
    bed.check(&format!("the copy program runs again after all the batches: {state}"), state == "active");

    // ---- a message that a person files is not deleted from there ----
    let filed = message("filed-later", b"arrived, then filed\r\n");
    let copies = bed.copied();
    bed.put(&anna, "Inbox", now(), &[], &filed);
    bed.wait("one more message is copied", 60, &mut |bed| bed.copied() == copies + 1);
    bed.file(&anna, &sha256_hex(&filed), "Kunden/2026");

    // ---- the rule deletes copied mail at once: what came back stays ----
    let result = bed.set_rules(&both, Then::Goes { after: Seconds::try_from(0).expect("at once"), old: OldMail::Stays });
    bed.step("the rule deletes copied mail from now on", result);
    bed.wait("the message that was copied is deleted from the server", 60, &mut |bed| !bed.snapshot(&anna).iter().any(|m| m.3 == hash));
    thread::sleep(Duration::from_secs(20));
    let left: Vec<Seen> = bed.snapshot(&anna);
    let filed = sha256_hex(&filed);
    let kept: Vec<Seen> = left.iter().filter(|m| m.3 != early && m.3 != filed).cloned().collect();
    bed.check("what was brought back is still there and was not copied a second time", kept == was && bed.copied() == copies + 1);
    bed.check("the message that was filed is still in its folder", left.iter().any(|m| m.3 == filed && m.1 == "Kunden/2026"));
    bed.check("mail from before the first look is kept too", left.len() == was.len() + 2);

    // ---- the key goes ----
    let result = bed.order(|server, known| server.take_key(known, &mut OsRng));
    let state = (bed.unit("azlin-deliver"), bed.unit("azlin-sync"));
    bed.check(&format!("the key is taken away: {result:?} {state:?}"), result.is_ok() && state.0 != "active" && state.1 != "active" && !Path::new(KEY).exists() && !Path::new(OPEN_KEY).exists() && !Path::new(KEY_LINES).exists());
    bed.check("the mail stays", bed.snapshot(&anna) == left);

    println!("{}", if bed.failed == 0 { "ALL PASS".to_string() } else { format!("{} FAILED", bed.failed) });
    ExitCode::from(u8::from(bed.failed > 0))
}

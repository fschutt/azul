//! The orders against a real mail server. Ignored: a person starts one first.
//!
//! ```text
//! python3 scripts/ci/stalwart_setup.py --dir DIR
//! AZ_ACCESS_STALWART=DIR cargo test -p azlin-root --features real-stalwart-tests --lib live_test -- --test-threads 1
//! ```
//!
//! The server runs as the user of the test, so the bed says that the account `stalwart` has the number of that user. Each test makes mailboxes of its
//! own and deletes them. The last one starts the mail server anew, so the tests run one after the other.

use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead as _, BufReader, Write as _},
    net::TcpStream,
    os::unix::{fs::MetadataExt as _, process::CommandExt as _},
    process::{Command, Stdio},
};

use azlin_orders::{server::kernel, Ended};
use azlin_run_program::Input;

use super::*;
use crate::{
    mail::{
        relays::{OldRelays, Relay, Relays, Tls},
        ways::{Kind, Lock, Mailbox, Named, Next, Page, Right, Sends, Way, WholeServer},
        Locked, Others, Renewed, WaysIn,
    },
    names::{DnsName, Host},
    server::{
        bed::Bed,
        system::{text_of, Answered, Said},
    },
    No as RootNo, Order as RootOrder, Seen,
};

const URL: &str = "http://127.0.0.1:8080";
const IMAP: &str = "127.0.0.1:3143";
/// The administrator that the set-up made.
const FIRST: &str = "admin-test-password-0001";
const ENVIRONMENT: &str = "/etc/stalwart/stalwart.env";

/// What a mail server does with a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Door {
    Open,
    Shut,
}

/// The real mail server, started and stopped as systemd does it.
struct Service {
    dir: PathBuf,
    /// Where its environment is.
    place: Place,
}

impl Service {
    fn listens(address: &str) -> Door {
        TcpStream::connect(address).map_or(Door::Shut, |_| Door::Open)
    }

    fn program(&self) -> PathBuf {
        let mut look = vec![self.dir.join("bin")];
        while let Some(at) = look.pop() {
            if at.is_dir() {
                look.extend(fs::read_dir(&at).unwrap().map(|entry| entry.unwrap().path()));
            } else if at.file_name().is_some_and(|name| name == "stalwart") {
                return at;
            }
        }
        panic!("no mail server in {}", self.dir.display())
    }

    fn stop(&self) {
        let number = fs::read_to_string(self.dir.join("stalwart.pid")).unwrap();
        assert!(azul_testroom::signal(number.trim().parse().unwrap(), 15));
        let mut tries = 0;
        while [IMAP, "127.0.0.1:8080"].iter().any(|address| Service::listens(address) == Door::Open) {
            tries += 1;
            assert!(tries < 300, "the mail server did not stop");
            std::thread::sleep(Duration::from_millis(200));
        }
        // it closes its database a moment after its ports
        std::thread::sleep(Duration::from_secs(2));
    }

    fn start(&self) {
        let environment = fs::read_to_string(self.place.at(Path::new(ENVIRONMENT))).unwrap();
        let log = fs::OpenOptions::new().append(true).create(true).open(self.dir.join("stalwart.log")).unwrap();
        let child = Command::new(self.program())
            .arg(format!("--config={}", self.dir.join("config.json").display()))
            .envs(environment.lines().filter_map(|line| line.split_once('=')))
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            // it goes on when the test ends
            .process_group(0)
            .spawn()
            .unwrap();
        fs::write(self.dir.join("stalwart.pid"), child.id().to_string()).unwrap();
    }

    fn restart(&self) {
        self.stop();
        self.start();
    }

    /// Puts a copy of all its data in the place of `to`, while it is stopped.
    fn copy(from: &Path, to: &Path) {
        if to.exists() {
            fs::remove_dir_all(to).unwrap();
        }
        copy_folder(from, to);
    }
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
    for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
        let (kind, to) = (entry.file_type().unwrap(), to.join(entry.file_name()));
        if kind.is_dir() {
            copy_folder(&entry.path(), &to);
        } else {
            assert!(kind.is_file(), "{} is no file", entry.path().display());
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

impl Service {
    fn answer(&self, program: &str, words: &[&str], _input: &str) -> Answered {
        assert_eq!((program, words), ("systemctl", &["restart", "stalwart.service"][..]));
        self.restart();
        Answered::Well(String::new())
    }
}

impl System for Service {
    fn path(&self, _program: &str) -> Read<PathBuf> {
        Read::NotThere
    }

    fn said(&self, program: &str, words: &[&str], input: Input, _time: Duration) -> Said {
        self.answer(program, words, text_of(&input)).into()
    }
}

/// A server with the real mail server on it.
struct Live {
    bed: Bed,
    dir: PathBuf,
}

/// A mailbox that goes with the test.
struct Own<'a> {
    live: &'a Live,
    address: Address,
    id: String,
    password: SecretText,
}

/// Everything that a person can have at a mailbox beside its password.
struct Had {
    app: String,
    key: String,
    phone: Phone,
}

/// A program that signed in without a password.
struct Phone {
    token: String,
    again: String,
    client: String,
}

fn curl(words: &[&str]) -> (u16, Value) {
    let out = Command::new("curl").args(["-s", "--max-time", "20", "-w", "\n%{http_code}"]).args(words).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let (body, code) = text.rsplit_once('\n').unwrap();
    (code.parse().unwrap(), serde_json::from_str(body).unwrap_or(Value::Null))
}

impl Live {
    fn new(name: &str) -> Live {
        let dir = PathBuf::from(std::env::var("AZ_ACCESS_STALWART").expect("AZ_ACCESS_STALWART"));
        let bed = Bed::new(name);
        super::mail_test::with(&bed, Box::new(Real { proc: PathBuf::from("/proc") }));
        let (user, group) = (kernel::user(), fs::metadata(bed.owned.bed.at("/etc")).unwrap().gid());
        bed.owned.bed.put("/etc/passwd", &format!("{MAIL_USER}:x:{user}:{group}::/:/usr/sbin/nologin\n{COPY_USER}:x:{user}:{group}::/:/usr/sbin/nologin\n"));
        bed.owned.bed.put(ADMINISTRATOR, &format!("STALWART_URL={URL}\nSTALWART_USER=admin\nSTALWART_PASSWORD={FIRST}\n"));
        bed.owned.bed.put(ENVIRONMENT, &format!("STALWART_RECOVERY_ADMIN=admin:{FIRST}\nSTALWART_PUBLIC_URL={URL}\n"));
        let live = Live { bed, dir };
        // a run that broke off left another administrator
        if live.basic("admin", FIRST) == Door::Shut {
            live.first_administrator();
        }
        live
    }

    fn service(&self) -> Service {
        Service { dir: self.dir.clone(), place: self.bed.owned.bed.home.place().clone() }
    }

    /// Gives the mail server the administrator of the set-up again.
    fn first_administrator(&self) {
        self.bed.owned.bed.put(ENVIRONMENT, &format!("STALWART_RECOVERY_ADMIN=admin:{FIRST}\nSTALWART_PUBLIC_URL={URL}\n"));
        self.service().restart();
        self.is_up();
    }

    /// Waits until the mail server is up and takes its first administrator.
    fn is_up(&self) {
        for _ in 0..150 {
            if [IMAP, "127.0.0.1:8080"].iter().all(|address| Service::listens(address) == Door::Open) && self.basic("admin", FIRST) == Door::Open {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("the mail server did not start with its first administrator");
    }

    fn door(&self, login: &str) -> Door {
        let body = body(ADMINISTRATION, json!([["Core/echo", {}, "e"]])).unwrap();
        match (Real { proc: PathBuf::from("/proc") }).post(kernel::user(), login, &body) {
            Posted::Answer(_) => Door::Open,
            Posted::No(No::NotLetIn) => Door::Shut,
            other => panic!("{other:?}"),
        }
    }

    fn basic(&self, user: &str, password: &str) -> Door {
        self.door(&basic(user, password))
    }

    /// One call, signed in with this password. The answer has to be one to this call, and no error.
    fn call(&self, user: &str, password: &str, call: &str, what: Value) -> Value {
        let body = body(ADMINISTRATION, json!([[call, what, "c"]])).unwrap();
        let Posted::Answer(answer) = (Real { proc: PathBuf::from("/proc") }).post(kernel::user(), &basic(user, password), &body) else { panic!("no answer to {call}") };
        Answers::read(&answer).and_then(|mut answers| answers.take(call, "c")).unwrap_or_else(|no| panic!("{call}: {no:?}: {}", String::from_utf8_lossy(&answer)))
    }

    fn admin(&self, call: &str, what: Value) -> Value {
        self.call("admin", FIRST, call, what)
    }

    fn own(&self, order: Order) -> Ended<crate::Done, RootNo> {
        self.bed.owned.own(RootOrder::Mail(order))
    }

    fn done(&self, order: Order) -> Done {
        match self.own(order) {
            Ended::Done(crate::Done::Mail(done)) => done,
            other => panic!("{other:?}"),
        }
    }

    fn address(&self, name: &str) -> Address {
        Address::try_from(format!("{name}-{}@example.org", std::process::id())).unwrap()
    }

    fn mailbox(&self, name: &str) -> Own<'_> {
        let address = self.address(name);
        let Done::Added(Password::Made { password }) = self.done(Order::AddMailbox { address: address.clone(), password: NewPassword::FromServer }) else { panic!("no password") };
        self.owned(address, password)
    }

    fn owned(&self, address: Address, password: SecretText) -> Own<'_> {
        let ids = self.admin("x:Account/query", json!({ "filter": { "name": address.local() } }));
        let [id] = &ids["ids"].as_array().unwrap()[..] else { panic!("{ids}") };
        Own { live: self, address, id: id.as_str().unwrap().to_string(), password }
    }

    /// All pages of the list.
    fn listed(&self) -> Vec<Mailbox> {
        let (mut all, mut page) = (Vec::new(), Page::First);
        loop {
            let Done::Mailboxes(found) = self.done(Order::ListMailboxes { page }) else { panic!("no list") };
            all.extend(found.list);
            page = match found.next {
                Next::Behind(last) => Page::Behind(last),
                Next::End => return all,
                Next::Moved => panic!("another test made a mailbox"),
            };
        }
    }

    /// Signs a program in at a mailbox, as a phone does it: the person allows a code that the phone shows.
    fn phone(&self, user: &str, password: &str, client: Option<&str>) -> Phone {
        let json = "Content-Type: application/json";
        let made = json!({
            "client_name": "Phone", "redirect_uris": ["http://127.0.0.1/cb"], "token_endpoint_auth_method": "none", "scope": "urn:ietf:params:oauth:scope:mail offline_access",
            "grant_types": ["authorization_code", "urn:ietf:params:oauth:grant-type:device_code", "refresh_token"],
        });
        let client = client.map_or_else(
            || curl(&["-H", json, "--data-binary", &made.to_string(), &format!("{URL}/auth/register")]).1["client_id"].as_str().unwrap().to_string(),
            str::to_string,
        );
        let who = format!("client_id={client}");
        let (_, device) = curl(&["-d", &who, "--data-urlencode", "scope=openid offline_access", &format!("{URL}/auth/device")]);
        let code = device["device_code"].as_str().unwrap_or_else(|| panic!("no code: {device}"));
        let yes = json!({ "type": "authDevice", "accountName": user, "accountSecret": password, "code": device["user_code"], "consent": true });
        curl(&["-H", json, "--data-binary", &yes.to_string(), &format!("{URL}/api/auth")]);
        let grant = "grant_type=urn:ietf:params:oauth:grant-type:device_code";
        let (code, tokens) = curl(&["-d", grant, "-d", &who, "-d", &format!("device_code={code}"), &format!("{URL}/auth/token")]);
        assert_eq!(code, 200, "{tokens}");
        let phone = Phone { token: tokens["access_token"].as_str().unwrap().into(), again: tokens["refresh_token"].as_str().unwrap_or("").into(), client };
        assert_eq!(self.token(&phone), Door::Open, "the phone is in");
        phone
    }

    fn token(&self, phone: &Phone) -> Door {
        self.door(&format!("Bearer {}", phone.token))
    }

    /// A phone is out when its token is no good and gets it no other one.
    fn is_out(&self, phone: &Phone) {
        assert_eq!(self.token(phone), Door::Shut, "the token");
        let (code, _) = curl(&["-d", "grant_type=refresh_token", "-d", &format!("client_id={}", phone.client), "-d", &format!("refresh_token={}", phone.again), &format!("{URL}/auth/token")]);
        assert!((400..500).contains(&code), "another token: {code}");
    }
}

impl Own<'_> {
    fn name(&self) -> String {
        self.address.to_string()
    }

    fn door(&self, password: &str) -> Door {
        self.live.basic(&self.name(), password)
    }

    /// Gives the mailbox everything that a person can have there: an app password, an API key, a phone, an address that is told about new mail, and a
    /// rule that sends the mail elsewhere.
    fn fill(&self) -> Had {
        let make = |call: &str, what: Value| self.live.call(&self.name(), self.password.expose(), call, what)["created"]["c"].clone();
        let secret = |call: &str, name: &str| make(call, json!({ "accountId": self.id, "create": { "c": { "description": name } } }))["secret"].as_str().unwrap().to_string();
        let (app, key) = (secret("x:AppPassword/set", "laptop"), secret("x:ApiKey/set", "script"));
        let rule = json!({ "name": "away", "isEnabled": true, "position": 0, "conditions": {}, "actions": { "redirect": { "addresses": { "me@elsewhere.example": true } } } });
        assert!(make("x:MailRule/set", json!({ "accountId": self.id, "create": { "c": rule } }))["id"].is_string());
        let told = json!({ "deviceClientId": "phone", "url": "https://push.example.org/x", "types": ["Email"] });
        assert!(make("PushSubscription/set", json!({ "create": { "c": told } }))["id"].is_string());
        let phone = self.live.phone(&self.name(), self.password.expose(), None);
        assert_eq!([self.door(self.password.expose()), self.door(&app), self.live.door(&format!("Bearer {key}"))], [Door::Open; 3]);
        Had { app, key, phone }
    }

    /// How many addresses are told about its new mail.
    fn told(&self, password: &str) -> usize {
        self.live.call(&self.name(), password, "PushSubscription/get", json!({ "ids": null }))["list"].as_array().unwrap().len()
    }

    /// Its entry in the list.
    fn listed(&self) -> Mailbox {
        self.live.listed().into_iter().find(|mailbox| mailbox.address.as_str() == self.name()).expect("it is in the list")
    }

    /// A mail program that stays connected.
    fn connect(&self, password: &str) -> Imap {
        let stream = TcpStream::connect(IMAP).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut imap = Imap(BufReader::new(stream));
        imap.0.read_line(&mut String::new()).unwrap();
        assert_eq!((imap.ask(&format!("LOGIN {} {password}", self.name())), imap.ask("SELECT INBOX")), (Door::Open, Door::Open));
        imap
    }
}

impl Drop for Own<'_> {
    fn drop(&mut self) {
        // a test that failed does not hide behind a second failure
        if !std::thread::panicking() {
            self.live.admin("x:Account/set", json!({ "destroy": [self.id] }));
        }
    }
}

struct Imap(BufReader<TcpStream>);

impl Imap {
    /// Whether the command ends with OK. A connection that was closed says nothing.
    fn ask(&mut self, command: &str) -> Door {
        if self.0.get_mut().write_all(format!("a {command}\r\n").as_bytes()).is_err() {
            return Door::Shut;
        }
        loop {
            let mut line = String::new();
            match self.0.read_line(&mut line) {
                Ok(0) | Err(_) => return Door::Shut,
                Ok(_) if line.starts_with("a OK") => return Door::Open,
                Ok(_) if line.starts_with("a ") => return Door::Shut,
                Ok(_) => {}
            }
        }
    }
}

fn refused(no: No) -> Ended<crate::Done, RootNo> {
    Ended::No(RootNo::Mail(no))
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn a_mailbox_opens_with_exactly_the_password_it_got() {
    let live = Live::new("live-add");
    let own = live.mailbox("new");
    let password = own.password.expose();
    assert_eq!((own.door(password), own.door("another")), (Door::Open, Door::Shut));
    let file = format!("{SECRETS}/{}.secret", own.address);
    assert_eq!(live.bed.owned.bed.text(&file), password);

    // it is there: nothing changes
    let typed = |text: &str| NewPassword::Is { password: SecretText::new(text.to_string()) };
    assert_eq!(live.own(Order::AddMailbox { address: own.address.clone(), password: typed("another-one-42") }), refused(No::AddressTaken));
    assert_eq!((own.door(password), own.door("another-one-42")), (Door::Open, Door::Shut));
    let elsewhere = Address::try_from("anna@third.example".to_string()).unwrap();
    assert_eq!(live.own(Order::AddMailbox { address: elsewhere, password: NewPassword::FromServer }), refused(No::NoDomain));

    // a typed password is this text, also when it looks like a command, like JSON or like the hash of another password
    let hash = format!("{{SHA256}}{}", STANDARD.encode(azul_crypto::compat::sha256(b"hunter2-hunter2")));
    for (at, text) in ["$(reboot) `id` '\"\\", "\"}},\"destroy\":[\"a\"]", "  \u{e4}\u{1f40e} two words  ", "{PLAIN}hunter2-hunter2", &hash, "$6$salt$hunter2-hunter2"].into_iter().enumerate() {
        let address = live.address(&format!("typed{at}"));
        assert_eq!(live.done(Order::AddMailbox { address: address.clone(), password: typed(text) }), Done::Added(Password::AsTyped));
        let own = live.owned(address, SecretText::new(text.to_string()));
        assert_eq!((own.door(text), own.door("hunter2-hunter2")), (Door::Open, Door::Shut), "{text:?}");
    }
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn a_new_password_ends_what_the_old_one_opened() {
    let live = Live::new("live-password");
    let own = live.mailbox("renew");
    let (old, had) = (own.password.expose().to_string(), own.fill());
    let (mut by_password, mut by_app) = (own.connect(&old), own.connect(&had.app));

    let new = |others| match live.done(Order::NewPassword { address: own.address.clone(), others }) {
        Done::Renewed(renewed) => renewed,
        other => panic!("{other:?}"),
    };
    let Renewed { password: first, ways_in, programs, notices, rules, copy } = new(Others::Keep);
    let ways = WaysIn { app_passwords: 0, api_keys: 0, passkeys: 0, kept: 2 };
    assert_eq!((ways_in, programs, notices, rules, copy), (Seen::Known(ways), Seen::Known(1), Seen::Known(1), Seen::Known(1), DriveCopy::Written));
    let key = format!("Bearer {}", had.key);
    assert_eq!([own.door(&old), own.door(first.expose()), own.door(&had.app), live.door(&key)], [Door::Shut, Door::Open, Door::Open, Door::Open]);
    live.is_out(&had.phone);
    assert_eq!(own.told(first.expose()), 0);
    assert_eq!((by_password.ask("NOOP"), by_app.ask("NOOP")), (Door::Shut, Door::Open));

    // and all the others
    let Renewed { password: second, ways_in, programs, notices, rules, copy } = new(Others::End);
    let ways = WaysIn { app_passwords: 1, api_keys: 1, passkeys: 0, kept: 0 };
    assert_eq!((ways_in, programs, notices, rules, copy), (Seen::Known(ways), Seen::Known(0), Seen::Known(0), Seen::Known(1), DriveCopy::Written));
    assert_eq!([own.door(first.expose()), own.door(second.expose()), own.door(&had.app), live.door(&key)], [Door::Shut, Door::Open, Door::Shut, Door::Shut]);
    assert_eq!(by_app.ask("NOOP"), Door::Shut);
    assert_eq!(live.bed.owned.bed.text(&format!("{SECRETS}/{}.secret", own.address)), second.expose());
    assert_eq!(live.own(Order::NewPassword { address: live.address("nobody"), others: Others::End }), refused(No::NoMailbox));
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn a_locked_mailbox_opens_for_nothing_the_person_had() {
    let live = Live::new("live-lock");
    let (own, colleague) = (live.mailbox("leaver"), live.mailbox("colleague"));
    let (old, had) = (own.password.expose().to_string(), own.fill());
    let mut open = own.connect(&old);
    assert_eq!((own.listed().lock, own.listed().sends), (Lock::None, Seen::Known(vec![Sends::Rule { to: vec!["me@elsewhere.example".into()] }])));

    let lock = || match live.done(Order::LockMailbox { address: own.address.clone() }) {
        Done::Locked(locked) => locked,
        other => panic!("{other:?}"),
    };
    let Locked { mark, ways_in, programs, notices, sends, copy } = lock();
    let ways = WaysIn { app_passwords: 1, api_keys: 1, passkeys: 0, kept: 0 };
    assert_eq!((ways_in, programs, notices, sends, copy), (Seen::Known(ways), Seen::Known(1), Seen::Known(1), Seen::Known(1), DriveCopy::Written));
    assert_eq!([own.door(&old), own.door(&had.app), live.door(&format!("Bearer {}", had.key)), open.ask("NOOP")], [Door::Shut; 4]);
    live.is_out(&had.phone);
    assert_eq!(colleague.door(colleague.password.expose()), Door::Open);

    let after = own.listed();
    assert_eq!((after.lock, after.ways, after.sends), (Lock::With(mark.clone()), Seen::Known(Vec::new()), Seen::Known(Vec::new())));
    // the program that copies the mail goes on with a password that no answer has
    let copied = live.bed.owned.bed.text(&format!("{SECRETS}/{}.secret", own.address));
    assert_eq!((own.door(&copied), own.told(&copied)), (Door::Open, 0));

    // a second lock has another mark, and only one
    let again = lock();
    assert_ne!(again.mark, mark);
    assert_eq!((again.ways_in, again.sends), (Seen::Known(WaysIn { app_passwords: 0, api_keys: 0, passkeys: 0, kept: 0 }), Seen::Known(0)));
    let account = live.admin("x:Account/get", json!({ "ids": [own.id], "properties": ["description"] }));
    assert_eq!(account["list"][0]["description"], again.mark.as_str());
}

/// A person who was removed gets everything back when the mail server is put back from a copy of before. The lock is gone from the list then, so the app
/// sees it at its next look, and the same order ends all of it once more.
#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn a_removed_person_who_comes_back_with_an_old_copy_is_seen_and_goes_again() {
    let live = Live::new("live-old-copy");
    let own = live.mailbox("restored");
    let (old, had) = (own.password.expose().to_string(), own.fill());
    let (service, data, copy) = (live.service(), live.dir.join("data"), live.dir.join("data.before"));
    service.stop();
    Service::copy(&data, &copy);
    service.start();
    live.is_up();
    let mut open = own.connect(&old);

    let lock = || match live.done(Order::LockMailbox { address: own.address.clone() }) {
        Done::Locked(locked) => locked.mark,
        other => panic!("{other:?}"),
    };
    let key = format!("Bearer {}", had.key);
    let is_out = |when: &str| {
        assert_eq!([own.door(&old), own.door(&had.app), live.door(&key)], [Door::Shut; 3], "{when}");
        live.is_out(&had.phone);
    };
    let mark = lock();
    assert_eq!(open.ask("NOOP"), Door::Shut, "a connection that was open is closed");
    is_out("after the lock");
    assert_eq!(own.listed().lock, Lock::With(mark.clone()));

    service.stop();
    Service::copy(&copy, &data);
    service.start();
    live.is_up();
    let mut open = own.connect(&old);
    assert_eq!((own.door(&old), own.door(&had.app), own.listed().lock), (Door::Open, Door::Open, Lock::None));

    assert_ne!(lock(), mark);
    assert_eq!(open.ask("NOOP"), Door::Shut);
    is_out("after the old copy");
    fs::remove_dir_all(copy).unwrap();
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn an_account_that_may_do_more_is_named() {
    let live = Live::new("live-rights");
    let own = live.mailbox("rights");
    assert_eq!(own.listed().rights, Seen::Known(BTreeSet::new()));
    let set = |to: serde_json::Value| {
        let mut update = json!({ "update": {} });
        update["update"][own.id.as_str()] = to;
        assert!(live.admin("x:Account/set", update)["updated"].is_object());
    };
    set(json!({ "roles": { "@type": "Admin" } }));
    assert_eq!(own.listed().rights, Seen::Known(BTreeSet::from([Right::Admin])));
    set(json!({ "roles": { "@type": "User" }, "permissions": { "@type": "Merge", "enabledPermissions": { "impersonate": true }, "disabledPermissions": {} } }));
    assert_eq!(own.listed().rights, Seen::Known(BTreeSet::from([Right::Permission("impersonate".into())])));
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn the_lists_name_every_way_in_and_each_one_ends_alone() {
    let live = Live::new("live-ways");
    let (own, colleague) = (live.mailbox("ways"), live.mailbox("other"));
    let (had, other) = (own.fill(), colleague.fill());
    // more mailboxes than the ones of this test: the list has them all, each once
    let listed = live.listed();
    let mut names: Vec<&str> = listed.iter().map(|mailbox| mailbox.address.as_str()).collect();
    names.sort_unstable();
    let all = names.len();
    names.dedup();
    assert!(names.len() == all && (1..=26).all(|number| names.contains(&format!("t{number:02}@example.org").as_str())), "{names:?}");

    let Seen::Known(ways) = own.listed().ways else { panic!("the ways in are not known") };
    let way = |is: fn(&Way) -> bool, name: &str| {
        let found: Vec<_> = ways.iter().filter(|found| is(&found.way)).collect();
        assert!(found.len() == 1 && found[0].name.as_str() == name && matches!(&found[0].made, Seen::Known(day) if day.as_str().starts_with("20")), "{found:?}");
        found[0].way.clone()
    };
    let app = way(|way| matches!(way, Way::AppPassword { .. }), "laptop");
    let key = way(|way| matches!(way, Way::ApiKey { .. }), "script");
    let program = way(|way| matches!(way, Way::Program { .. }), "Phone");
    assert_eq!(ways.len(), 3);

    // the time stands in the list, and one with another time would be another one
    let programs = || match live.done(Order::ListServer) {
        Done::WholeServer(WholeServer { registered: Seen::Known(programs), .. }) => programs,
        other => panic!("{other:?}"),
    };
    let made = |way: &Way| {
        let of_a_mailbox = ways.iter().find(|found| found.way == *way).map(|found| found.made.clone());
        let registered = || programs().into_iter().find(|program| matches!(way, Way::Registered { id } if *id == program.id)).map(|program| program.made);
        of_a_mailbox.or_else(registered).unwrap()
    };
    let end = |ways: &[&Way]| match live.done(Order::EndWays { ways: ways.iter().map(|way| Named { way: (*way).clone(), made: made(way) }).collect() }) {
        Done::EndedWays(ended) => ended.still,
        other => panic!("{other:?}"),
    };
    let bearer = format!("Bearer {}", had.key);
    // the numbers of the others move when one goes. Each order still ends the one that it names
    assert_eq!(end(&[&app]), Seen::Known(BTreeSet::new()));
    assert_eq!([own.door(&had.app), live.door(&bearer), live.token(&had.phone)], [Door::Shut, Door::Open, Door::Open]);
    assert_eq!(end(&[&key]), Seen::Known(BTreeSet::new()));
    assert_eq!([live.door(&bearer), live.token(&had.phone)], [Door::Shut, Door::Open]);
    assert_eq!(end(&[&program, &app]), Seen::Known(BTreeSet::new()));
    live.is_out(&had.phone);
    assert_eq!([own.door(own.password.expose()), colleague.door(&other.app), live.token(&other.phone)], [Door::Open; 3]);

    // a program that somebody registered ends at every mailbox
    let (client, contact) = (format!("backup-{}", std::process::id()), own.name());
    let registered = json!({
        "clientId": client, "description": "Backup", "contacts": { contact.as_str(): true }, "redirectUris": { "http://127.0.0.1/cb": true },
        "grantTypes": { "deviceCode": true, "refreshToken": true, "authorizationCode": true },
    });
    assert!(live.admin("x:OAuthClient/set", json!({ "create": { "c": registered } }))["created"]["c"]["id"].is_string());
    let phones = [&own, &colleague].map(|own| live.phone(&own.name(), own.password.expose(), Some(&client)));
    let Done::WholeServer(whole) = live.done(Order::ListServer) else { panic!("no list") };
    assert!(whole.sends.keys().eq(&Kind::ALL), "{whole:?}");
    assert!(whole.sends.values().all(|sends| matches!(sends, Seen::Known(_))), "{whole:?}");
    let Seen::Known(programs) = whole.registered else { panic!("the programs are not known") };
    let found: Vec<_> = programs.iter().filter(|program| program.name.as_str() == "Backup" && program.contacts.iter().any(|found| found.as_str() == contact)).collect();
    assert_eq!(found.len(), 1);
    assert_eq!(end(&[&Way::Registered { id: found[0].id.clone() }]), Seen::Known(BTreeSet::new()));
    phones.iter().for_each(|phone| live.is_out(phone));
    assert_eq!(live.token(&other.phone), Door::Open);
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn the_mail_server_takes_the_relays_and_gives_the_old_ones_up() {
    let live = Live::new("live-relays");
    let relay = |domain: &str, tls: Tls| Relay {
        domain: DnsName::try_from(domain.to_string()).unwrap(),
        host: Host::try_from("smtp.relay.example").unwrap(),
        port: std::num::NonZeroU16::new(2525).unwrap(),
        tls,
        user: "sender".to_string(),
        password: SecretText::new("$(id) '\"\\ {\"a\":1}".to_string()),
    };
    let set = |relays: Vec<Relay>| assert_eq!(live.done(Order::SetRelays { relays: Relays::try_from(relays).unwrap() }), Done::Relays(OldRelays::Gone));
    let ours = |of: &str| -> Vec<Value> {
        let all = live.admin(&format!("{of}/get"), json!({ "ids": null }));
        all["list"].as_array().unwrap().iter().filter(|one| one["name"].as_str().is_some_and(|name| name.starts_with("relay-"))).cloned().collect()
    };
    let rules = || live.admin("x:MtaOutboundStrategy/get", json!({ "ids": ["singleton"] }))["list"][0].to_string();

    set(vec![relay("example.org", Tls::StartTls), relay("second.example", Tls::FromTheStart)]);
    let (routes, strategies) = (ours("x:MtaRoute"), ours("x:MtaTlsStrategy"));
    assert_eq!((routes.len(), strategies.len()), (2, 2), "{routes:?} {strategies:?}");
    assert!(routes.iter().all(|route| route["host"] == "smtp.relay.example" && route["port"] == 2525 && route["allowInvalidCerts"] == false), "{routes:?}");
    assert_eq!(routes.iter().filter(|route| route["implicitTls"] == true).count(), 1);
    assert!(strategies.iter().any(|strategy| strategy["startTls"] == "require") && strategies.iter().all(|strategy| strategy["allowInvalidCerts"] == false), "{strategies:?}");
    let text = rules();
    assert!(text.contains("sender_domain == 'example.org'") && routes.iter().chain(&strategies).all(|one| text.contains(one["name"].as_str().unwrap())), "{text}");

    set(vec![relay("example.org", Tls::StartTls)]);
    let next = ours("x:MtaRoute");
    assert!(next.len() == 1 && routes.iter().all(|route| route["name"] != next[0]["name"]), "{next:?}");
    set(Vec::new());
    assert_eq!((ours("x:MtaRoute").len(), ours("x:MtaTlsStrategy").len()), (0, 0));
    assert!(!rules().contains("example.org"));
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real mail server: AZ_ACCESS_STALWART")]
fn the_administrator_gets_a_new_password_and_every_token_ends() {
    let live = Live::new("live-administrator");
    let own = live.mailbox("token");
    let (admin, phone) = (live.phone("admin", FIRST, None), live.phone(&own.name(), own.password.expose(), None));
    live.bed.owned.work.borrow_mut().system = Box::new(live.service());

    assert_eq!(live.done(Order::NewAdministrator), Done::NewAdministrator);
    let file = live.bed.owned.bed.text(ADMINISTRATOR);
    let password = file.lines().find_map(|line| line.strip_prefix("STALWART_PASSWORD=")).unwrap();
    assert_ne!(password, FIRST);
    assert!(!live.bed.owned.bed.text(ENVIRONMENT).contains(password), "the mail server has only the hash");
    assert_eq!([live.basic("admin", FIRST), live.basic("admin", password), live.token(&admin), live.token(&phone)], [Door::Shut, Door::Open, Door::Shut, Door::Shut]);
    assert_eq!(own.door(own.password.expose()), Door::Open);
    // the next order has the new password
    assert!(live.listed().iter().any(|mailbox| mailbox.address.as_str() == own.name()));

    live.first_administrator();
    live.bed.owned.bed.put(ADMINISTRATOR, &format!("STALWART_URL={URL}\nSTALWART_USER=admin\nSTALWART_PASSWORD={FIRST}\n"));
}

//! The removed person against real programs: Stalwart and OpenSSH in user space. Ignored: they need
//! the test bed.
//!
//! - `AZ_ACCESS_STALWART=DIR`: the folder `scripts/ci/stalwart_setup.py --version v1.4.0 --dir DIR` made, its
//!   server running (users t01 to t26 at example.org).
//! - `AZ_ACCESS_SSHD=1`: `/usr/sbin/sshd` and `ssh` are there and this user reads the journal.
//!
//! `cargo test -p azlin-workspace-core --lib access::live_test -- --ignored --test-threads 1`

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use azul_storage::testing::TempDir;
use serde_json::{json, Value};

use crate::{
    access::{
        mail::MailAccess,
        model::{Ref, RefKind},
        shell::ShellAccess,
    },
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};

/// Runs a script in a local `sh`, with the paths of a server replaced by those of the bed.
struct Bed {
    swaps: Vec<(String, String)>,
    /// The program that gets the script on its input, with its arguments.
    program: Vec<String>,
}

impl SshTransport for Bed {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let script = self.swaps.iter().fold(script.to_string(), |s, (from, to)| s.replace(from, to));
        let mut child = Command::new(&self.program[0]).args(&self.program[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), truncated: false, ..Output::default() })
    }
}

fn target() -> Target {
    Target { host: "bed".into(), port: 22, user: "u".into(), key_path: PathBuf::new(), known_hosts: PathBuf::new() }
}

// ---- mail ----

const URL: &str = "http://127.0.0.1:8080";
const PASSWORD: &str = "fixture-password";

fn curl(args: &[&str]) -> (u16, Value) {
    let out = Command::new("curl").args(["-s", "--max-time", "20", "-w", "\n%{http_code}"]).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (body, code) = text.rsplit_once('\n').unwrap();
    (code.parse().unwrap(), serde_json::from_str(body).unwrap_or(Value::Null))
}

fn session(user: &str, password: &str) -> u16 {
    curl(&["-u", &format!("{user}:{password}"), &format!("{URL}/jmap/session")]).0
}

fn bearer(token: &str) -> u16 {
    curl(&["-H", &format!("Authorization: Bearer {token}"), &format!("{URL}/jmap/session")]).0
}

fn jmap(user: &str, password: &str, calls: Value) -> Value {
    let body = json!({"using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:sieve", "urn:stalwart:jmap"], "methodCalls": calls}).to_string();
    let (code, value) = curl(&["-u", &format!("{user}:{password}"), "-H", "Content-Type: application/json", "--data-binary", &body, &format!("{URL}/jmap")]);
    assert_eq!(code, 200, "{value}");
    value["methodResponses"].clone()
}

/// A phone that was signed in with the device sign-in: its access and refresh token and its app.
fn device_tokens(user: &str, client: Option<&str>) -> (String, String, String) {
    device_tokens_with(user, PASSWORD, client)
}

fn device_tokens_with(user: &str, password: &str, client: Option<&str>) -> (String, String, String) {
    let grants = json!(["authorization_code", "urn:ietf:params:oauth:grant-type:device_code", "refresh_token"]);
    let made = json!({"client_name": "Phone", "redirect_uris": ["http://127.0.0.1/cb"], "grant_types": grants, "token_endpoint_auth_method": "none", "scope": "urn:ietf:params:oauth:scope:mail offline_access"}).to_string();
    let client = client.map_or_else(|| curl(&["-H", "Content-Type: application/json", "--data-binary", &made, &format!("{URL}/auth/register")]).1["client_id"].as_str().unwrap().to_string(), str::to_string);
    let (_, device) = curl(&["-d", &format!("client_id={client}"), "--data-urlencode", "scope=openid offline_access", &format!("{URL}/auth/device")]);
    let consent = json!({"type": "authDevice", "accountName": user, "accountSecret": password, "code": device["user_code"], "consent": true}).to_string();
    curl(&["-H", "Content-Type: application/json", "--data-binary", &consent, &format!("{URL}/api/auth")]);
    let code = device["device_code"].as_str().unwrap_or_else(|| panic!("no device code: {device}"));
    let (status, tokens) = curl(&["-d", "grant_type=urn:ietf:params:oauth:grant-type:device_code", "-d", &format!("client_id={client}"), "-d", &format!("device_code={code}"), &format!("{URL}/auth/token")]);
    assert_eq!(status, 200, "{tokens}");
    (tokens["access_token"].as_str().unwrap().into(), tokens["refresh_token"].as_str().unwrap_or("").into(), client)
}

fn refresh(client: &str, token: &str) -> u16 {
    curl(&["-d", "grant_type=refresh_token", "-d", &format!("client_id={client}"), "-d", &format!("refresh_token={token}"), &format!("{URL}/auth/token")]).0
}

struct Imap(BufReader<TcpStream>);

impl Imap {
    fn open() -> Imap {
        let stream = TcpStream::connect("127.0.0.1:3143").unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut imap = Imap(BufReader::new(stream));
        imap.line();
        imap
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        let _ = self.0.read_line(&mut line);
        line
    }

    /// Whether a command ends with OK. A closed connection does not.
    fn ok(&mut self, command: &str) -> bool {
        if self.0.get_mut().write_all(format!("a {command}\r\n").as_bytes()).is_err() {
            return false;
        }
        loop {
            let line = self.line();
            if line.is_empty() || line.starts_with("a ") {
                return line.starts_with("a OK");
            }
        }
    }
}

struct Mail {
    dir: PathBuf,
    ssh: Bed,
    target: Target,
    limits: Limits,
}

impl Mail {
    fn new() -> Mail {
        let dir = PathBuf::from(std::env::var("AZ_ACCESS_STALWART").expect("AZ_ACCESS_STALWART"));
        let env = dir.join("cli.env");
        std::fs::write(&env, format!("STALWART_URL={URL}\nSTALWART_USER=admin\nSTALWART_PASSWORD=admin-test-password-0001\n")).unwrap();
        let swaps = vec![("SUDO='sudo -n'".to_string(), "SUDO=env".to_string()), ("id -u stalwart".to_string(), "id -u".to_string()), ("/etc/stalwart/cli.env".to_string(), env.display().to_string())];
        Mail { dir, ssh: Bed { swaps, program: vec!["sh".into(), "-s".into()] }, target: target(), limits: Limits::default() }
    }

    fn access(&self) -> MailAccess<'_> {
        MailAccess { ssh: &self.ssh, target: &self.target, limits: &self.limits }
    }

    fn program(&self) -> PathBuf {
        let mut found = vec![self.dir.join("bin")];
        while let Some(at) = found.pop() {
            if at.is_dir() {
                found.extend(std::fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
            } else if at.file_name().is_some_and(|n| n == "stalwart") {
                return at;
            }
        }
        panic!("no stalwart in {}", self.dir.display())
    }

    fn stop(&self) {
        let pid = std::fs::read_to_string(self.dir.join("stalwart.pid")).unwrap();
        assert!(azul_testroom::signal(pid.trim().parse().unwrap(), 15));
        for _ in 0..100 {
            if TcpStream::connect("127.0.0.1:3143").is_err() && TcpStream::connect("127.0.0.1:8080").is_err() {
                // the database is closed a moment after the ports
                std::thread::sleep(Duration::from_secs(2));
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("the server did not stop");
    }

    fn start(&self) {
        let log = std::fs::OpenOptions::new().append(true).create(true).open(self.dir.join("stalwart.log")).unwrap();
        // a group of its own, so that the server goes on when somebody ends the test with Ctrl+C
        let child = Command::new(self.program())
            .process_group(0)
            .arg(format!("--config={}", self.dir.join("config.json").display()))
            .env("STALWART_RECOVERY_ADMIN", "admin:admin-test-password-0001")
            .env("STALWART_PUBLIC_URL", URL)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        std::fs::write(self.dir.join("stalwart.pid"), child.id().to_string()).unwrap();
        for _ in 0..150 {
            if TcpStream::connect("127.0.0.1:3143").is_ok() && session("admin", "admin-test-password-0001") == 200 {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("the server did not start");
    }
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    std::fs::set_permissions(to, std::fs::metadata(from).unwrap().permissions()).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let (kind, to) = (entry.file_type().unwrap(), to.join(entry.file_name()));
        if kind.is_dir() {
            copy_folder(&entry.path(), &to);
        } else {
            assert!(kind.is_file(), "{} is no file", entry.path().display());
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real Stalwart: AZ_ACCESS_STALWART")]
fn a_locked_mailbox_opens_for_nothing_the_person_had() {
    let mail = Mail::new();
    let (who, other) = ("t18@example.org", "t17@example.org");
    let id = |address: &str| {
        let list = jmap("admin", "admin-test-password-0001", json!([["x:Account/get", {"ids": null, "properties": ["name"]}, "a"]]));
        list[0][1]["list"].as_array().unwrap().iter().find(|a| address.starts_with(&format!("{}@", a["name"].as_str().unwrap()))).unwrap()["id"].as_str().unwrap().to_string()
    };
    let (mine, theirs) = (id(who), id(other));
    // a run that failed may have left them locked
    let fresh = json!({"credentials": {"0": {"@type": "Password", "secret": PASSWORD}}});
    jmap("admin", "admin-test-password-0001", json!([["x:Account/set", {"update": {id("t16@example.org").as_str(): fresh}}, "0"]]));
    jmap("admin", "admin-test-password-0001", json!([["x:Account/set", {"update": {mine.as_str(): fresh, theirs.as_str(): fresh}}, "0"]]));

    // everything the person can have: a password, an open connection, an app password, an API key, a phone,
    // a forwarding rule; and as an admin: a key on somebody else's mailbox and a registered app
    let mut live = Imap::open();
    assert!(live.ok(&format!("LOGIN {who} {PASSWORD}")) && live.ok("SELECT INBOX"));
    let made = jmap(who, PASSWORD, json!([["x:AppPassword/set", {"accountId": mine, "create": {"c": {"description": "laptop"}}}, "0"], ["x:ApiKey/set", {"accountId": mine, "create": {"c": {"description": "script"}}}, "1"]]));
    let app = made[0][1]["created"]["c"]["secret"].as_str().unwrap().to_string();
    let key = made[1][1]["created"]["c"]["secret"].as_str().unwrap().to_string();
    let (token, again, phone) = device_tokens(who, None);
    jmap(who, PASSWORD, json!([["x:MailRule/set", {"accountId": mine, "create": {"r": {"name": "fwd", "isEnabled": true, "position": 0, "conditions": {}, "actions": {"redirect": {"addresses": {"me@elsewhere.example": true}}}}}}, "0"]]));
    let push = |password: &str| jmap(who, password, json!([["PushSubscription/get", {"ids": null}, "0"]]))[0][1]["list"].as_array().unwrap().len();
    jmap(who, PASSWORD, json!([["PushSubscription/set", {"create": {"p": {"deviceClientId": "phone", "url": "https://push.example.org/x", "types": ["Email"]}}}, "0"]]));
    // a run that failed may have left more of them
    assert!(push(PASSWORD) >= 1);
    let foreign = jmap("admin", "admin-test-password-0001", json!([["x:AppPassword/set", {"accountId": theirs, "create": {"c": {"description": "for a colleague"}}}, "0"]]));
    let foreign_secret = foreign[0][1]["created"]["c"]["secret"].as_str().unwrap().to_string();
    let foreign_id = format!("{theirs}/{}", foreign[0][1]["created"]["c"]["id"].as_str().unwrap());
    let client = format!("leaver-{}", std::process::id());
    let app_made = jmap("admin", "admin-test-password-0001", json!([["x:OAuthClient/set", {"create": {"c": {"clientId": client, "description": "Backup", "contacts": {who: true}, "grantTypes": {"deviceCode": true, "refreshToken": true, "authorizationCode": true}, "redirectUris": {"http://127.0.0.1/cb": true}}}}, "0"]]));
    assert!(app_made[0][1]["created"]["c"]["id"].is_string(), "{app_made}");
    let (other_token, other_again, _) = device_tokens(other, Some(&client));
    let mut foreign_live = Imap::open();
    assert!(foreign_live.ok(&format!("LOGIN {other} {foreign_secret}")));
    for (what, code) in [("password", session(who, PASSWORD)), ("app password", session(who, &app)), ("phone", bearer(&token)), ("api key", bearer(&key)), ("app of a colleague", bearer(&other_token))] {
        assert_eq!(code, 200, "{what} works before");
    }

    // the server is copied while the person still has everything
    mail.stop();
    let old = mail.dir.join("data.old");
    if old.exists() {
        std::fs::remove_dir_all(&old).unwrap();
    }
    copy_folder(&mail.dir.join("data"), &old);
    mail.start();
    let mut live = Imap::open();
    assert!(live.ok(&format!("LOGIN {who} {PASSWORD}")) && live.ok("SELECT INBOX"));

    // the look names everything, with whose mailbox it is on
    let seen = mail.access().look().unwrap();
    let has = |kind: RefKind, id: &str| seen.entries.iter().any(|e| e.item.kind == kind && e.item.id == id);
    assert!(has(RefKind::Mailbox, who) && has(RefKind::AppPassword, &foreign_id));
    assert!(seen.outside.iter().any(|o| o.contains(who) && o.contains("me@elsewhere.example")), "the forwarding is named: {:?}", seen.outside);
    let sign_in = seen.entries.iter().find(|e| e.item.kind == RefKind::MailGrant && e.person.as_deref() == Some(other)).expect("the sign-in of the colleague at the app");
    assert!(sign_in.made_at.is_some(), "with its day: {sign_in:?}");
    let registered = seen.entries.iter().find(|e| e.item.kind == RefKind::MailApp && e.person.as_deref() == Some(who)).expect("the app names its contact").item.clone();

    let items = [Ref::new(RefKind::Mailbox, who, ""), Ref::new(RefKind::AppPassword, foreign_id.as_str(), ""), registered];
    let taken = mail.access().take(Some(who), &items, true).unwrap();
    assert!(taken.left.is_empty() && taken.gone.len() == 3, "{taken:?}");
    let refused = |when: &str| {
        for (what, code) in [
            ("password", session(who, PASSWORD)),
            ("app password", session(who, &app)),
            ("api key", bearer(&key)),
            ("phone", bearer(&token)),
            ("phone, refreshed", refresh(&phone, &again)),
            ("key on the colleague", session(other, &foreign_secret)),
            ("app of the colleague", bearer(&other_token)),
            ("app of the colleague, refreshed", refresh(&client, &other_again)),
        ] {
            assert!(code >= 400, "{what} still works {when}: {code}");
        }
        assert!(!Imap::open().ok(&format!("LOGIN {who} {PASSWORD}")) && !Imap::open().ok(&format!("LOGIN {who} {app}")), "IMAP {when}");
    };
    refused("after the lock");
    assert!(!live.ok("NOOP"), "the open connection is closed");
    assert_eq!(session(other, PASSWORD), 200, "the colleague's own password works on");
    let rules = jmap("admin", "admin-test-password-0001", json!([["x:MailRule/get", {"accountId": mine}, "0"]]));
    assert!(rules[0][1]["list"].as_array().unwrap().iter().all(|r| r["isEnabled"] == false) && !rules[0][1]["list"].as_array().unwrap().is_empty(), "kept, and off: {rules}");
    // the push subscription is gone: seen by the account itself, with a password an admin sets now
    jmap("admin", "admin-test-password-0001", json!([["x:Account/set", {"update": {mine.as_str(): {"credentials": {"0": {"@type": "Password", "secret": "for-the-successor-1"}}}}}, "0"]]));
    assert_eq!(push("for-the-successor-1"), 0, "no push after the lock");
    // twice is the same as once
    assert!(mail.access().take(Some(who), &items, true).unwrap().left.is_empty());
    let mark = mail.access().take(Some(who), &items, true).unwrap().marks.into_iter().find(|(a, _)| a == who).unwrap().1;

    // the successor's password does not disturb the mark
    jmap("admin", "admin-test-password-0001", json!([["x:Account/set", {"update": {mine.as_str(): {"credentials": {"0": {"@type": "Password", "secret": "for-the-successor-2"}}}}}, "0"]]));
    assert_eq!(session(who, "for-the-successor-2"), 200);
    let label = |seen: &crate::access::Seen| seen.entries.iter().find(|e| e.item.kind == RefKind::Mailbox && e.item.id == who).unwrap().item.label.clone();
    assert_eq!(label(&mail.access().look().unwrap()), mark);

    // the server comes back from the old copy: the old password works, and the look can tell
    mail.stop();
    std::fs::remove_dir_all(mail.dir.join("data")).unwrap();
    copy_folder(&old, &mail.dir.join("data"));
    mail.start();
    assert_eq!(session(who, PASSWORD), 200, "the old copy lets them in");
    let seen = mail.access().look().unwrap();
    assert_ne!(label(&seen), mark, "the old copy has no mark");
    assert!(seen.entries.iter().any(|e| e.item.id == foreign_id));
    assert!(mail.access().take(Some(who), &items, true).unwrap().left.is_empty());
    refused("after the old copy came back");
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real Stalwart: AZ_ACCESS_STALWART")]
fn a_new_password_ends_what_the_old_one_opened_and_the_app_passwords_when_wanted() {
    let mail = Mail::new();
    let who = "t16@example.org";
    const ADMIN: &str = "admin-test-password-0001";
    let list = jmap("admin", ADMIN, json!([["x:Account/get", {"ids": null, "properties": ["name"]}, "a"]]));
    let id = list[0][1]["list"].as_array().unwrap().iter().find(|a| a["name"] == "t16").unwrap()["id"].as_str().unwrap().to_string();
    // a run that failed may have left another password
    jmap("admin", ADMIN, json!([["x:Account/set", {"update": {id.as_str(): {"credentials": {"0": {"@type": "Password", "secret": PASSWORD}}}}}, "0"]]));

    let made = jmap(who, PASSWORD, json!([["x:AppPassword/set", {"accountId": id, "create": {"c": {"description": "laptop"}}}, "0"], ["x:ApiKey/set", {"accountId": id, "create": {"c": {"description": "script"}}}, "1"]]));
    let app = made[0][1]["created"]["c"]["secret"].as_str().unwrap().to_string();
    let key = made[1][1]["created"]["c"]["secret"].as_str().unwrap().to_string();
    let (token, again, phone) = device_tokens(who, None);
    jmap(who, PASSWORD, json!([["x:MailRule/set", {"accountId": id, "create": {"r": {"name": "fwd", "isEnabled": true, "position": 0, "conditions": {}, "actions": {"redirect": {"addresses": {"me@elsewhere.example": true}}}}}}, "0"]]));
    let push = |password: &str| jmap(who, password, json!([["PushSubscription/get", {"ids": null}, "0"]]))[0][1]["list"].as_array().unwrap().len();
    jmap(who, PASSWORD, json!([["PushSubscription/set", {"create": {"p": {"deviceClientId": "phone", "url": "https://push.example.org/x", "types": ["Email"]}}}, "0"]]));
    assert!(push(PASSWORD) >= 1);
    let open = |password: &str| {
        let mut imap = Imap::open();
        assert!(imap.ok(&format!("LOGIN {who} {password}")) && imap.ok("SELECT INBOX"));
        imap
    };
    let (mut by_password, mut by_app) = (open(PASSWORD), open(&app));

    // the app passwords stay: only the password is another one
    let (first, ended) = mail.access().new_password("T16@example.org", true).unwrap();
    assert!(ended.kept == 2 && ended.app_passwords == 0 && ended.programs >= 1 && ended.notices >= 1 && !ended.unsure, "{ended:?}");
    // the forwarding rule is on, and the admin reads it
    assert_eq!(ended.open.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["azworkspace-password-rules-on"]);
    for (what, code) in [("old password", session(who, PASSWORD)), ("phone", bearer(&token)), ("phone, refreshed", refresh(&phone, &again))] {
        assert!(code >= 400, "{what} still works: {code}");
    }
    assert_eq!((session(who, first.expose()), session(who, &app), bearer(&key)), (200, 200, 200));
    assert_eq!(push(first.expose()), 0);
    assert!(!by_password.ok("NOOP"), "the connection of the old password is closed");
    assert!(by_app.ok("NOOP"), "the one of the app password goes on");

    // all of them
    let (second, ended) = mail.access().new_password(who, false).unwrap();
    assert!(ended.app_passwords == 1 && ended.api_keys == 1 && ended.kept == 0 && !ended.unsure && ended.open.len() == 1, "{ended:?}");
    assert_eq!(session(who, second.expose()), 200);
    for (what, code) in [("first password", session(who, first.expose())), ("app password", session(who, &app)), ("api key", bearer(&key))] {
        assert!(code >= 400, "{what} still works: {code}");
    }
    assert!(!by_app.ok("NOOP"), "the connection of the app password is closed");
    // no lock: the rules of the mailbox stay as they are
    let rules = jmap("admin", ADMIN, json!([["x:MailRule/get", {"accountId": id}, "0"]]));
    assert!(rules[0][1]["list"].as_array().unwrap().iter().any(|r| r["isEnabled"] == true), "{rules}");
    let nobody = mail.access().new_password("nobody@example.org", false).unwrap_err();
    assert_eq!(nobody.why.key, crate::access::mail::GONE);
}

/// The files of `/etc/stalwart` in the bed, and what `systemctl restart` does there. `takes`: the server
/// starts with the password of the file; else it starts with the one of the bed, whatever the file says.
fn admin_bed(mail: &Mail, takes: bool) -> (Bed, PathBuf) {
    let etc = mail.dir.join("etc");
    std::fs::create_dir_all(&etc).unwrap();
    std::fs::write(etc.join("stalwart.env"), format!("STALWART_RECOVERY_ADMIN=admin:admin-test-password-0001\nSTALWART_PUBLIC_URL={URL}\n")).unwrap();
    std::fs::write(etc.join("cli.env"), format!("STALWART_URL={URL}\nSTALWART_USER=admin\nSTALWART_PASSWORD=admin-test-password-0001\n")).unwrap();
    let dir = mail.dir.display();
    let admin = if takes { "$(sed -n 's/^STALWART_RECOVERY_ADMIN=//p' etc/stalwart.env)" } else { "admin:admin-test-password-0001" };
    let restart = format!(
        "set -eu\ncd '{dir}'\nkill \"$(cat stalwart.pid)\"\nwhile curl -s -o /dev/null --max-time 2 {URL}/healthz/live; do sleep 0.2; done\nsleep 2\n\
         STALWART_RECOVERY_ADMIN=\"{admin}\" STALWART_PUBLIC_URL={URL} setsid '{program}' --config='{dir}/config.json' >> stalwart.log 2>&1 < /dev/null &\necho $! > '{dir}/stalwart.pid'\n",
        program = mail.program().display()
    );
    std::fs::write(mail.dir.join("restart.sh"), restart).unwrap();
    let swaps = [("SUDO='sudo -n'", "SUDO=env".to_string()), ("id -u stalwart", "id -u".to_string()), ("systemctl restart stalwart.service", format!("sh {dir}/restart.sh")), ("/etc/stalwart", etc.display().to_string())];
    (Bed { swaps: swaps.map(|(a, b)| (a.to_string(), b)).to_vec(), program: vec!["sh".into(), "-s".into()] }, etc)
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real Stalwart: AZ_ACCESS_STALWART")]
fn the_administrators_password_is_another_one_and_a_server_that_does_not_take_it_keeps_the_old_one() {
    let mail = Mail::new();
    let held = |etc: &Path| std::fs::read_to_string(etc.join("cli.env")).unwrap().lines().find_map(|l| l.strip_prefix("STALWART_PASSWORD=")).unwrap().to_string();
    let (bed, etc) = admin_bed(&mail, true);
    // what an administrator took along: a token of the administration, which no password ends
    let (admin_token, _, _) = device_tokens_with("admin", "admin-test-password-0001", None);
    // a mailbox of its own: the tests before this one gave t16 another password
    let (phone, phone_refresh, phone_app) = device_tokens("t19@example.org", None);
    jmap("admin", "admin-test-password-0001", json!([["x:Account/get", {"ids": null}, "a"]]));
    assert_eq!((bearer(&admin_token), bearer(&phone)), (200, 200));
    let done = crate::access::mail::rotate_admin(&bed, &target(), &mail.limits).unwrap();
    assert_eq!(done.gone.len(), 1);
    let new = held(&etc);
    assert_eq!((session("admin", "admin-test-password-0001"), session("admin", &new)), (401, 200), "whoever saw the old one is out");
    assert_eq!(bearer(&admin_token), 401, "and so is a token of before");
    assert!(bearer(&phone) == 401 && refresh(&phone_app, &phone_refresh) >= 400, "every app signs in again");
    assert_eq!(session("t19@example.org", PASSWORD), 200, "a password works on");
    let (again, _, _) = device_tokens("t19@example.org", None);
    assert_eq!(bearer(&again), 200);

    // back to the password of the bed, then a server that does not take the new one
    let (bed, etc) = admin_bed(&mail, false);
    mail.stop();
    mail.start();
    let refused = crate::access::mail::rotate_admin(&bed, &target(), &mail.limits).unwrap_err();
    assert_eq!((refused.why.key.as_str(), refused.why.get("detail")), ("azworkspace-access-mail-admin", Some("the new password was not taken")));
    assert_eq!(held(&etc), "admin-test-password-0001", "the files are the old ones");
    assert_eq!(session("admin", "admin-test-password-0001"), 200);
}

// ---- ssh ----

struct Sshd {
    dir: TempDir,
    server: Child,
    port: u16,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// A `ps` that lists only what the process `root` started. The account may be shared: the script under
/// test ends sessions it finds in the list, so it must see nobody else's.
fn fenced_ps(folder: &Path, root: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(folder).unwrap();
    let text = format!(
        "#!/bin/sh\ncase \"$1\" in\n-eo) /bin/ps \"$@\" | awk -v root={root} '{{ up[$1] = $2; line[$1] = $0 }} END {{ for (p in up) {{ q = p; n = 0; while (q in up && q != root && n++ < 50) q = up[q]; if (q == root && p != root) print line[p] }} }}' ;;\n*) exec /bin/ps \"$@\" ;;\nesac\n"
    );
    std::fs::write(folder.join("ps"), text).unwrap();
    std::fs::set_permissions(folder.join("ps"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Sshd {
    /// An OpenSSH server of this user on a high port. Its people live in a home of their own: the real
    /// `authorized_keys` of this user is never touched.
    fn start() -> Sshd {
        assert!(std::env::var_os("AZ_ACCESS_SSHD").is_some(), "AZ_ACCESS_SSHD");
        let dir = TempDir::new("access-sshd");
        let at = |name: &str| dir.path().join(name).display().to_string();
        for key in ["host", "keep", "clara", "ben"] {
            assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", key, "-f", &at(key)]).status().unwrap().success());
        }
        std::fs::create_dir_all(dir.path().join("home/.ssh")).unwrap();
        let line = |key: &str| std::fs::read_to_string(dir.path().join(format!("{key}.pub"))).unwrap();
        std::fs::write(dir.path().join("home/.ssh/authorized_keys"), ["keep", "clara", "ben"].map(line).concat()).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {host}\nPidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nLogLevel VERBOSE\nAuthorizedKeysFile {home}/.ssh/authorized_keys\nForceCommand env HOME={home} PATH={bin}:/usr/bin:/bin sh -c \"$SSH_ORIGINAL_COMMAND\"\n",
            host = at("host"),
            home = at("home"),
            bin = at("bin"),
        );
        std::fs::write(dir.path().join("sshd_config"), config).unwrap();
        let server = Command::new("/usr/sbin/sshd").args(["-D", "-f", &at("sshd_config")]).stdin(Stdio::null()).spawn().unwrap();
        fenced_ps(&dir.path().join("bin"), server.id());
        for _ in 0..50 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Sshd { dir, server, port };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("sshd did not start");
    }

    fn ssh(&self, key: &str) -> Vec<String> {
        let at = |name: &str| self.dir.path().join(name).display().to_string();
        let port = self.port.to_string();
        ["ssh", "-F", "none", "-T", "-p", &port, "-i", &at(key), "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", "BatchMode=yes", "-o", "LogLevel=ERROR", "-o", "UserKnownHostsFile=/dev/null", "-o", "StrictHostKeyChecking=no", "127.0.0.1"].map(str::to_string).to_vec()
    }

    fn signs_in(&self, key: &str) -> bool {
        let ssh = self.ssh(key);
        let out = Command::new(&ssh[0]).args(&ssh[1..]).arg("echo in").output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim() == "in"
    }

    /// A session that stays open.
    fn session(&self, key: &str) -> Open {
        let ssh = self.ssh(key);
        let mut child = Command::new(&ssh[0]).args(&ssh[1..]).arg("echo open; sleep 300").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "open");
        Open(child)
    }
}

/// An open session. It ends with the test, also with one that fails.
struct Open(Child);

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn ended(session: &mut Open) -> bool {
    for _ in 0..50 {
        if session.0.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
#[cfg_attr(not(feature = "real-sshd-tests"), ignore = "needs OpenSSH: AZ_ACCESS_SSHD")]
fn a_key_that_was_taken_away_signs_in_nowhere_and_its_open_session_ends() {
    let bed = Sshd::start();
    assert!(bed.signs_in("clara") && bed.signs_in("ben") && bed.signs_in("keep"));
    let (mut clara, mut ben) = (bed.session("clara"), bed.session("ben"));
    let mut program = bed.ssh("keep");
    program.push("sh -s".into());
    let ssh = Bed { swaps: vec![("SUDO='sudo -n'".into(), "SUDO='false'".into())], program };
    let (target, limits) = (target(), Limits::default());
    let keep = std::fs::read_to_string(bed.dir.path().join("keep.pub")).unwrap();
    let access = ShellAccess { ssh: &ssh, target: &target, keep: &keep, limits: &limits };
    let old = std::fs::read(bed.dir.path().join("home/.ssh/authorized_keys")).unwrap();
    // the fence holds: the list has the three sessions of the bed (sshd keeps one or two processes for each) and
    // nobody else's
    let mut list = bed.ssh("keep");
    list.push("ps -eo pid=,ppid=,args= | grep -c '[s]shd: '".into());
    let count = String::from_utf8(Command::new(&list[0]).args(&list[1..]).output().unwrap().stdout).unwrap();
    assert!(matches!(count.trim(), "3" | "6"), "clara, ben and this look: {count}");
    let seen = access.look().unwrap();
    let item = seen.entries.iter().find(|e| e.item.label.contains("clara")).unwrap().item.clone();
    assert_eq!(seen.entries.len(), 2, "without the key of this computer: {seen:?}");

    let taken = access.take(&[item.clone()]).unwrap();
    assert_eq!((taken.gone.len(), taken.left.len()), (1, 0), "{taken:?}");
    assert!(ended(&mut clara), "the open session of the key is ended");
    assert!(!bed.signs_in("clara"));
    assert!(ben.0.try_wait().unwrap().is_none() && bed.signs_in("ben") && bed.signs_in("keep"), "the others work on");

    // the file comes back from a backup
    std::fs::write(bed.dir.path().join("home/.ssh/authorized_keys"), old).unwrap();
    assert!(bed.signs_in("clara"));
    assert!(access.look().unwrap().entries.iter().any(|e| e.item.same(&item)), "a look finds it");
    assert_eq!(access.take(&[item]).unwrap().left.len(), 0);
    assert!(!bed.signs_in("clara"));
}

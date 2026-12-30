//! What the programs that try the app on a real computer have in common: where the computer is, the way in, the orders, and the questions to its mail
//! server.
//!
//! ```text
//! azworkspace-vmtest USER@HOST --accept-host-key ...
//!     Place::flag         the options that all of them know
//!     Place::sign_in      the key of the host is confirmed, and the key of the trial lets it in
//!     Trial::lock_down    the server gets `azlin-root` and takes the orders of the folder `--owner`
//!     Trial::set_up       the mail server, as the app sets it up
//!     Trial::call         a question to the mail server, which `curl` on the server carries to it
//! ```
//!
//! A command for the server is a constant, and what it works on comes on its standard input. So a value cannot become a part of a command.

use std::{collections::BTreeSet, fs, path::PathBuf, process::ExitCode, time::Duration};

use azlin_orders::OsRng;
use azul_storage::transport::Transport;
use azworkspace_core::{
    admin_model::Install,
    limits::Limits,
    mail_setup::{look_at_host, MailOrders, MailServer, SetUp},
    server_orders::{
        mail::{Got, Made},
        program::{self, Order, Version},
        Around, Firewall, Known, Locked, Opened, OwnedServer, Port,
    },
    ssh::{check_host_key, pin, Command, HostTrust, OpenSsh, Reached, SshTransport, Target},
    ssh_agent::AgentSsh,
    ssh_keys::generate_and_store,
    ssh_russh::RusshSsh,
    stalwart_plan::{Release, Secret, Spec, StepId, StepState},
    stalwart_ssh::Event,
    timing::{Pace as _, SystemPace},
    words::Outcome,
};
use serde_json::{json, Value};

use crate::{
    curl,
    owner::Owner,
};

/// The largest answer of a command on the server: the log of the mail server.
const PRINTED_MOST: usize = 64 << 20;
/// How long a command on the server may take.
const TIME: Duration = Duration::from_secs(180);
/// A name that no other DNS server knows, so no mail of a trial goes anywhere.
pub const DOMAIN: &str = "example.test";

static CURL: Command = Command::fixed(r#"curl --disable --silent --show-error --noproxy "*" --max-time 120 --config -"#);
/// Gives the computer an address of its own that is not the loopback (RFC 1918): the rule for the administration lets the loopback in.
pub static OWN_ADDRESS: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO ip address replace 10.99.0.1/32 dev lo && ip address show dev lo"#);
static NOTHING: Command = Command::fixed("echo signed in");

/// Everything that a call to the mail server can be about.
static USING: [&str; 6] = [
    "urn:ietf:params:jmap:core",
    "urn:ietf:params:jmap:mail",
    "urn:ietf:params:jmap:submission",
    "urn:ietf:params:jmap:sieve",
    "urn:ietf:params:jmap:vacationresponse",
    "urn:stalwart:jmap",
];
const MAIL: &str = "urn:ietf:params:jmap:mail";
const SERVER: &str = "http://127.0.0.1:8080";

/// What to do with the key of a host that was not confirmed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewHostKey {
    Ask,
    Take,
}

/// Whether an option was one of those that all programs know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Known,
    Other,
}

/// How the trial signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// `ssh` reads the key from its file.
    KeyFile,
    /// A private `ssh-agent` holds the key, and `ssh` gets no file: as the app connects with a key of its key store.
    KeyInMemory,
    /// The client of the phones, without the program `ssh`.
    Phone,
}

/// Where the computer is, and what the trial is told about it.
#[derive(Clone, Debug)]
pub struct Place {
    /// What the program is called in the names of its files.
    pub name: &'static str,
    pub user: String,
    pub host: String,
    pub port: u16,
    pub work: PathBuf,
    /// The folder with the key that signs the orders. A computer takes the orders of the first one that it met, so all programs share it.
    pub owner: PathBuf,
    /// `azlin-root` for the processor of the computer.
    pub program: PathBuf,
    pub key: Option<PathBuf>,
    pub domain: String,
    pub mailbox: String,
    pub new_host_key: NewHostKey,
}

/// The options of [`Place::flag`], for the help of a program.
pub const OPTIONS: &str = "[--port 22] [--work DIR] [--owner DIR] [--program FILE] [--key FILE]\n    [--domain example.test] [--mailbox NAME] [--accept-host-key]";

impl Place {
    /// `target` is `USER@HOST`. `azlin-root` is expected beside the program that runs.
    ///
    /// # Errors
    ///
    /// `target` is something else.
    pub fn new(target: &str, name: &'static str) -> Result<Place, String> {
        let (user, host) = target.split_once('@').filter(|(user, host)| !user.is_empty() && !host.is_empty()).ok_or_else(|| format!("{target:?} is not USER@HOST"))?;
        let here = std::env::current_exe().map_err(|error| format!("this program does not know where it is: {error}"))?;
        Ok(Place {
            name,
            user: user.to_string(),
            host: host.to_string(),
            port: 22,
            work: PathBuf::from(format!("azworkspace-{name}-work")),
            owner: PathBuf::from("azworkspace-trial-owner"),
            program: here.with_file_name("azlin-root"),
            key: None,
            domain: DOMAIN.to_string(),
            mailbox: "test".to_string(),
            new_host_key: NewHostKey::Ask,
        })
    }

    /// Takes one option in. `value` gives the word behind it.
    ///
    /// # Errors
    ///
    /// The word behind it is missing or cannot be used.
    pub fn flag(&mut self, flag: &str, value: &mut dyn FnMut() -> Result<String, String>) -> Result<Flag, String> {
        match flag {
            "--port" => self.port = value()?.parse().map_err(|_| "--port needs a number".to_string())?,
            "--work" => self.work = PathBuf::from(value()?),
            "--owner" => self.owner = PathBuf::from(value()?),
            "--program" => self.program = PathBuf::from(value()?),
            "--key" => self.key = Some(PathBuf::from(value()?)),
            "--domain" => self.domain = value()?,
            "--mailbox" => self.mailbox = value()?,
            "--accept-host-key" => self.new_host_key = NewHostKey::Take,
            _ => return Ok(Flag::Other),
        }
        Ok(Flag::Known)
    }

    /// Reads all options. `other` gets those that only one program knows, and says whether it does.
    ///
    /// # Errors
    ///
    /// An option that nobody knows, or one without its value.
    pub fn read(args: &[String], name: &'static str, other: &mut dyn FnMut(&mut Place, &str, &mut dyn FnMut() -> Result<String, String>) -> Result<Flag, String>) -> Result<Place, String> {
        let mut words = args.iter();
        let mut place = Place::new(words.next().ok_or("USER@HOST is missing")?, name)?;
        while let Some(flag) = words.next() {
            let mut value = || words.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
            match place.flag(flag, &mut value)? {
                Flag::Known => {}
                Flag::Other => match other(&mut place, flag, &mut value)? {
                    Flag::Known => {}
                    Flag::Other => return Err(format!("unknown option {flag}")),
                },
            }
        }
        Ok(place)
    }

    /// The address of the mailbox of the trial.
    #[must_use]
    pub fn address(&self) -> String {
        format!("{}@{}", self.mailbox, self.domain)
    }

    /// What the app would install for the domain of the trial, in this version (`v1.4.0`), or in its own one.
    ///
    /// # Errors
    ///
    /// The domain or the version is none.
    pub fn spec(&self, version: Option<&str>) -> Result<Spec, String> {
        let release = version.map_or_else(Release::default, |version| Release { stalwart: version.to_string() });
        Spec::new(&self.domain, release, &Limits::default()).map_err(|words| format!("spec: {words}"))
    }

    fn own_key(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.key {
            return Ok(path.clone());
        }
        let made = self.work.join(format!("{}.key", self.name));
        if made.exists() {
            return Ok(made);
        }
        let key = generate_and_store(&self.work, self.name).map_err(|words| format!("key: {words}"))?;
        println!("made a key: {}", key.path);
        Ok(PathBuf::from(key.path))
    }

    /// Confirms the key of the host and signs in.
    ///
    /// # Errors
    ///
    /// The host has another key than before, or one that nobody confirmed; or it does not let the key of the trial in.
    pub fn sign_in(&self, way: Way) -> Result<Trial, String> {
        fs::create_dir_all(&self.work).map_err(|error| format!("cannot make {}: {error}", self.work.display()))?;
        let (key_path, known_hosts) = (self.own_key()?, self.work.join("known_hosts"));
        let limits = Limits { command_output_bytes: PRINTED_MOST, ..Limits::default() };
        let from_file = || fs::read_to_string(&key_path).map(Secret::from_string).map_err(|error| format!("cannot read the key {}: {error}", key_path.display()));
        let now = SystemPace.now().unsigned_abs();
        let ssh: Box<dyn SshTransport> = match way {
            Way::KeyFile => Box::new(OpenSsh { limits, ..OpenSsh::default() }),
            Way::KeyInMemory => {
                let agent = AgentSsh::new(OpenSsh { limits, ..OpenSsh::default() }, None, now, &from_file()?).map_err(|words| format!("key in memory: {words}"))?;
                println!("the key is held by a private ssh-agent; ssh gets no key file");
                Box::new(agent)
            }
            Way::Phone => {
                let mut client = RusshSsh::new(&from_file()?, None, now).map_err(|words| format!("russh: {words}"))?;
                client.limits = limits;
                println!("the client of the phones signs in; it offers {:?}", client.kex.names);
                Box::new(client)
            }
        };
        match check_host_key(&ssh, &known_hosts, &self.host, self.port).map_err(|words| format!("host key: {words}"))? {
            HostTrust::Pinned { fingerprint } => println!("host key {fingerprint} is the pinned one"),
            HostTrust::New(key) => {
                println!("the host shows the key {} ({})", key.fingerprint, key.algorithm);
                match self.new_host_key {
                    NewHostKey::Ask => {
                        return Err("compare this fingerprint with the one the host shows (ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub), then run again with --accept-host-key".to_string());
                    }
                    NewHostKey::Take => pin(&known_hosts, &key).map_err(|words| format!("pin: {words}"))?,
                }
            }
            HostTrust::Changed { pinned, seen } => return Err(format!("the host key changed: pinned {pinned:?}, now {}", seen.fingerprint)),
        }
        let mut public = key_path.clone().into_os_string();
        public.push(".pub");
        let target = Target { host: self.host.clone(), port: self.port, user: self.user.clone(), key_path, known_hosts };
        let trial = Trial { ssh, target, owner: Owner::of(&self.owner, &self.program)? };
        match trial.text(NOTHING, &[]) {
            Ok(_) => Ok(trial),
            Err(why) => Err(format!(
                "cannot sign in as {}@{}: {why}\nput the line of {} into ~/.ssh/authorized_keys of that user on the host, then run again",
                self.user,
                self.host,
                PathBuf::from(public).display()
            )),
        }
    }
}

/// What a command on the server came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    pub printed: Vec<u8>,
}

/// Somebody who signs in at the mail server.
pub struct Login {
    pub user: String,
    pub password: Secret,
}

/// A computer that the trial has a way into.
pub struct Trial {
    pub ssh: Box<dyn SshTransport>,
    pub target: Target,
    pub owner: Owner,
}

impl MailOrders for Trial {
    fn mail(&self, order: Order, file: &[u8]) -> Outcome<program::Done> {
        self.order(|server, known| server.mail_program(known, order, file, &mut OsRng))
    }

    fn around(&self) -> Outcome<Around> {
        self.order(|server, known| server.look_around(known, &mut OsRng))
    }

    fn open(&self, ports: &BTreeSet<Port>) -> Outcome<Opened> {
        self.order(|server, known| Ok(server.open_ports(known, ports, &mut OsRng)))
    }
}

/// What a set-up did at each step.
pub type Steps = Vec<(StepId, StepState)>;

impl Trial {
    /// Gives orders as the app does.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn order<T>(&self, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> Outcome<T>) -> Outcome<T> {
        self.owner.order(&*self.ssh, &self.target, orders)
    }

    /// Runs `command` in the account that signs in, with `input` on its standard input.
    ///
    /// # Errors
    ///
    /// It did not run to its end.
    pub fn run(&self, command: Command, input: &[u8]) -> Result<Ran, String> {
        match self.ssh.start(&self.target, command, curl::kept(input), TIME) {
            Reached::Ran { code, printed } => Ok(Ran { code, printed }),
            Reached::NotStarted(words) | Reached::Broke(words) => Err(words.to_string()),
        }
    }

    /// What `command` prints when it ends well.
    ///
    /// # Errors
    ///
    /// It did not.
    pub fn text(&self, command: Command, input: &[u8]) -> Result<String, String> {
        match self.run(command, input)? {
            Ran { code: 0, printed } => Ok(String::from_utf8_lossy(&printed).into_owned()),
            Ran { code, printed } => Err(format!("ended with the code {code}: {}", String::from_utf8_lossy(&printed).trim())),
        }
    }

    /// Brings `azlin-root` to the server when it is not there, and locks the server down. A server that is locked down keeps its open ports.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn lock_down(&self) -> Result<Locked, String> {
        let open = match self.around().map_err(|words| format!("look around: {words}"))?.firewall {
            Firewall::On { open } | Firewall::Differs { open } => open,
            Firewall::None | Firewall::Off { .. } | Firewall::NotKnown => BTreeSet::new(),
        };
        self.order(|server, known| server.lock_down(known, open, &mut OsRng, &mut std::thread::sleep)).map_err(|words| format!("lock down: {words}"))
    }

    /// Sets the mail server up as the app does, and says what each step did. `label` is printed before them.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn set_up(&self, http: &dyn Transport, spec: &Spec, label: &str) -> Result<(Steps, SetUp), String> {
        println!("--- {label}");
        let host = look_at_host(self).map_err(|words| format!("host check: {words}"))?;
        for check in &host.checks {
            println!("check {} {:?}", check.id, check.level);
        }
        let mut steps = Steps::new();
        let mut on_event = |step: StepId, event: &Event| match event {
            Event::Started => println!("step {} ...", step.name()),
            Event::Done(state) => {
                println!("step {} {state:?}", step.name());
                steps.push((step, *state));
            }
            Event::Failed(words) => println!("step {} FAILED {words}", step.name()),
        };
        let set_up = MailServer { orders: self, http, spec }.set_up(&host, SystemPace.now(), &mut Install::default(), &mut on_event).map_err(|words| format!("install: {words}"))?;
        println!("version {}, {} DKIM keys, left as they are: {:?}", set_up.installed.version, set_up.installed.keys.len(), set_up.drift);
        Ok((steps, set_up))
    }

    /// Gives the program of `version` to the server. Nothing starts it.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn bring(&self, http: &dyn Transport, spec: &Spec, version: Version) -> Result<(), String> {
        MailServer { orders: self, http, spec }.bring(version).map_err(|words| format!("bring {version}: {words}"))
    }

    /// Makes sure that there is a mailbox `address`, and gives a password for it that the server made.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn mailbox(&self, address: &str) -> Result<Login, String> {
        let password = match self.order(|server, known| server.make_mailbox(known, address, &mut OsRng)).map_err(|words| format!("mailbox: {words}"))? {
            Got::Mailbox(Made::ByTheServer(password)) | Got::NewPassword { password, .. } => password,
            Got::Mailbox(Made::AsTyped) => return Err("mailbox: nobody typed a password".to_string()),
        };
        Ok(Login { user: address.to_string(), password })
    }

    /// The administrator of the mail server.
    ///
    /// # Errors
    ///
    /// The words of the app.
    pub fn administrator(&self) -> Result<Login, String> {
        match self.mail(Order::ShowAdministrator, &[]).map_err(|words| format!("administrator: {words}"))? {
            program::Done::Administrator { user, password } => Ok(Login { user, password: Secret::new(password.expose()) }),
            other => Err(format!("administrator: the answer of another order: {other:?}")),
        }
    }

    /// Asks an address with the `curl` of the server.
    ///
    /// # Errors
    ///
    /// Nobody answers there.
    pub fn curl(&self, lines: &[(&str, &str)]) -> Result<(u16, Vec<u8>), String> {
        let printed = match self.run(CURL, &curl::config(lines))? {
            Ran { code: 0, printed } => printed,
            Ran { code, .. } => return Err(format!("curl on the server ended with the code {code}")),
        };
        let (status, body) = curl::split(&printed)?;
        Ok((status, body.to_vec()))
    }

    fn json(&self, login: &Login, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let (url, user) = (format!("{SERVER}{path}"), curl::kept(format!("{}:{}", login.user, login.password.expose()).as_bytes()));
        let user = std::str::from_utf8(&user).map_err(|_| "a password that is no text")?;
        let text = body.map(Value::to_string);
        let mut lines = vec![("url", url.as_str()), ("user", user)];
        if let Some(text) = &text {
            lines.extend([("header", "Content-Type: application/json"), ("data-raw", text.as_str())]);
        }
        match self.curl(&lines)? {
            (200, answer) => serde_json::from_slice(&answer).map_err(|error| format!("{path}: {error}")),
            (status, answer) => Err(format!("{path}: {status} {}", String::from_utf8_lossy(&answer).trim())),
        }
    }

    /// Several calls in one request. The answer has what each of them answered.
    ///
    /// # Errors
    ///
    /// The mail server does not let `login` in, or it answers one of them with an error or with a change that it did not make.
    pub fn calls(&self, login: &Login, calls: &[(&str, Value)]) -> Result<Vec<Value>, String> {
        let numbered: Vec<Value> = calls.iter().enumerate().map(|(at, (method, what))| json!([method, what, at.to_string()])).collect();
        let mut answer = self.json(login, "/jmap/", Some(&json!({ "using": USING, "methodCalls": numbered })))?;
        let Value::Array(answers) = answer["methodResponses"].take() else { return Err(format!("no answers in {answer}")) };
        let mut given = vec![Value::Null; calls.len()];
        for mut answer in answers {
            let at: usize = answer[2].as_str().and_then(|at| at.parse().ok()).filter(|at| *at < calls.len()).ok_or_else(|| format!("an answer to no call: {answer}"))?;
            let (method, said) = (answer[0].take(), answer[1].take());
            let refused = ["notCreated", "notUpdated", "notDestroyed"].iter().any(|not| said[not].as_object().is_some_and(|all| !all.is_empty()));
            if method == "error" || refused {
                return Err(format!("{}: {said}", calls[at].0));
            }
            // a call can be followed by the answer of one that it made by itself
            if method == calls[at].0 {
                given[at] = said;
            }
        }
        match given.iter().position(Value::is_null) {
            Some(at) => Err(format!("{}: no answer", calls[at].0)),
            None => Ok(given),
        }
    }

    /// One call.
    ///
    /// # Errors
    ///
    /// As [`Trial::calls`].
    pub fn call(&self, login: &Login, method: &str, what: Value) -> Result<Value, String> {
        self.calls(login, &[(method, what)])?.pop().ok_or_else(|| format!("{method}: no answer"))
    }

    /// The number of the mail account of `login`.
    ///
    /// # Errors
    ///
    /// The mail server does not let it in.
    pub fn account(&self, login: &Login) -> Result<String, String> {
        let session = self.json(login, "/jmap/session", None)?;
        session["primaryAccounts"][MAIL].as_str().map(str::to_string).ok_or_else(|| format!("no mail account in {session}"))
    }

    /// How many messages are in the mailbox.
    ///
    /// # Errors
    ///
    /// The mail server does not say.
    pub fn count(&self, login: &Login) -> Result<u64, String> {
        let found = self.call(login, "Email/query", json!({ "accountId": self.account(login)?, "calculateTotal": true, "limit": 1 }))?;
        found["total"].as_u64().ok_or_else(|| format!("no number in {found}"))
    }

    /// The number of messages once there are at least `most` of them, or after half a minute. A letter is in the mailbox a moment after it was taken.
    ///
    /// # Errors
    ///
    /// As [`Trial::count`].
    pub fn count_up_to(&self, login: &Login, most: u64) -> Result<u64, String> {
        let mut found = self.count(login)?;
        for _ in 0..15 {
            if found >= most {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
            found = self.count(login)?;
        }
        Ok(found)
    }
}

/// The lines of a trial. One failure fails all of it.
#[derive(Debug, Default)]
pub struct Verdict {
    failed: u32,
}

impl Verdict {
    pub fn say(&mut self, good: bool, text: impl AsRef<str>) {
        println!("{} {}", if good { "PASS" } else { "FAIL" }, text.as_ref());
        self.failed += u32::from(!good);
    }

    /// Something that has to work before the rest makes sense.
    pub fn must<T>(&mut self, what: &str, result: Result<T, String>) -> Option<T> {
        match result {
            Ok(value) => {
                self.say(true, what);
                Some(value)
            }
            Err(why) => {
                self.say(false, format!("{what}: {why}"));
                None
            }
        }
    }

    /// What the server said, as lines under the last check.
    pub fn show(&self, what: &str, text: &str) {
        let text = text.trim();
        println!("  | {what}:");
        for line in text.chars().take(3000).collect::<String>().lines() {
            println!("  |   {line}");
        }
        if text.chars().count() > 3000 {
            println!("  |   ... (cut)");
        }
    }
}

/// The `main` of these programs. The last line of every run says how it ended: a step of the CI reads it, and a log without it is a failure.
#[must_use]
pub fn finish(name: &str, help: &str, run: impl FnOnce(&[String]) -> Result<Verdict, String>) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.first().is_some_and(|arg| ["--help", "-h", "help"].contains(&arg.as_str())) {
        println!("{help}\n    {OPTIONS}");
        return if args.is_empty() { ExitCode::from(2) } else { ExitCode::SUCCESS };
    }
    let (says, code) = match run(&args) {
        Ok(Verdict { failed: 0 }) => ("PASS", ExitCode::SUCCESS),
        Ok(_) => ("FAIL", ExitCode::from(1)),
        Err(why) => {
            eprintln!("azworkspace-{name}: {why}");
            ("ERROR", ExitCode::from(2))
        }
    };
    println!("{}-RESULT {says}", name.to_ascii_uppercase());
    code
}

#[cfg(test)]
#[path = "trial_test.rs"]
mod trial_test;

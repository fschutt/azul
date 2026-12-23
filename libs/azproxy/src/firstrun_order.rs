//! The owner's side of the one-off orders ([`crate::firstrun`]): what `setup.json` and the flags say, where the password comes from, and what
//! the servers say about the order.
//!
//! The password is never an argument: it comes from the standard input or the environment, or this program makes it. One that it made is
//! shown once, on a terminal, or written to a file that only its owner reads: the log of a CI job is no place for it.

use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::sitemeta_run::Setup;
use azrun::setup::Do;
use azul_crypto::Rng;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::{
    args::Parsed,
    cli::{say, Env},
    firstrun::{For, Id, Outcome, Silence, Stage, Why, Wish, MOST_PLAIN},
    service_state::Word,
    sitelist::Listing,
};

/// The secret that every setup knows.
pub static PASSWORD: &str = "password";
/// How the variables of the environment begin that hold a secret of the setup: `AZPROXY_SETUP_PASSWORD`.
static VARIABLE: &str = "AZPROXY_SETUP_";
/// The shortest password that is taken, in characters, and the longest one in bytes.
pub const LEAST_PASSWORD: usize = 12;
pub const MOST_PASSWORD: usize = 200;
/// The length of a password that is made here: about 139 bits.
const MADE: usize = 24;
/// What a made password consists of: nothing that looks like something else.
static LETTERS: &[u8; 55] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ2345678";
/// How long the servers get on top of the time of the step itself: until they have looked, and until the app has started.
const MARGIN_SECONDS: u64 = 120;
/// How long the other servers are waited for when one has failed.
const OTHERS_SECONDS: u64 = 20;

/// A strong password.
///
/// # Errors
///
/// A failure of the random source.
pub fn make_password(rng: &mut dyn Rng) -> Result<Zeroizing<String>, Failure> {
    let mut out = Zeroizing::new(String::with_capacity(MADE));
    let limit = 256 - 256 % LETTERS.len();
    while out.len() < MADE {
        let mut bytes = Zeroizing::new([0u8; 32]);
        rng.fill(&mut *bytes).map_err(|_| Failure::new(exit::FAILED, "entropy", "this computer gives no random numbers"))?;
        for byte in bytes.iter().map(|byte| usize::from(*byte)).filter(|byte| *byte < limit) {
            if out.len() < MADE {
                out.push(char::from(LETTERS[byte % LETTERS.len()]));
            }
        }
    }
    Ok(out)
}

/// A strong password from the random numbers of this computer.
///
/// # Errors
///
/// A failure of the random source.
pub fn new_password() -> Result<Zeroizing<String>, Failure> {
    make_password(&mut azul_crypto::rng::OsRng)
}

/// Whether a password is one that is taken.
///
/// # Errors
///
/// A usage failure (64) that does not hold the password.
pub fn check_password(text: &str) -> Result<(), Failure> {
    if text.chars().count() < LEAST_PASSWORD || text.len() > MOST_PASSWORD || text.chars().any(char::is_control) || text.trim() != text {
        return Err(Failure::usage(format!("the password has from {LEAST_PASSWORD} characters to {MOST_PASSWORD} bytes, and no space at its ends")));
    }
    Ok(())
}

/// An order that is ready to be sealed.
pub struct Prepared {
    pub what: Do,
    pub id: Id,
    pub wish: Wish,
    /// The password that this program made, and the file it goes to; without a file it is shown.
    made: Option<(Zeroizing<String>, Option<PathBuf>)>,
    /// How long the servers have.
    pub seconds: u64,
}

/// What is wrong with a `setup.json`.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadSetup {
    /// It is no JSON, from this line on.
    NoJson { line: usize },
    /// It is JSON, and no list of names.
    NoNames,
    /// The list with this name holds something that is no text, or a text with a comma.
    List(String),
    /// The value with this name is a number, or a list of its own.
    Kind(String),
    /// It holds the password of the admin.
    Password,
    /// It names a place of the database that is not known.
    Database,
    /// The step of the site takes no value with this name; it takes `known`.
    NotTaken { name: String, known: Vec<String> },
}

impl BadSetup {
    /// The sentence for a terminal.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            BadSetup::NoJson { line } => format!("not JSON (line {line})"),
            BadSetup::NoNames => "it is an object of names and texts, such as { \"title\": \"My shop\", \"admin\": \"ada\" }".to_string(),
            BadSetup::List(name) => format!("{name} is a list of texts without a comma"),
            BadSetup::Kind(name) => format!("{name} is a text, a list of texts, true or false"),
            BadSetup::Password => "a password does not belong in this file: give it on the standard input, in AZPROXY_SETUP_PASSWORD, or let --generate-password make it".to_string(),
            BadSetup::Database => "database is \"outside\" (the setup waits for the database that you connect) or \"small\" (the file of the app)".to_string(),
            BadSetup::NotTaken { name, known } => format!("the setup of this site has no {name:?}; it has {}", if known.is_empty() { "none".to_string() } else { known.join(", ") }),
        }
    }
}

/// Whether the setup `step` takes what `text`, a `setup.json`, says. Asked before anything goes to a server.
///
/// # Errors
///
/// What is wrong with it.
pub fn check_values(text: &[u8], step: &Setup) -> Result<(), BadSetup> {
    read_values(text, Some(step)).map(|_| ())
}

/// What `setup.json` says: names and texts, `database` apart. `step` is the step of the site, when it is at hand.
fn read_values(text: &[u8], step: Option<&Setup>) -> Result<(Vec<(String, String)>, bool), BadSetup> {
    let value: Value = serde_json::from_slice(text).map_err(|error| BadSetup::NoJson { line: error.line() })?;
    let map = value.as_object().ok_or(BadSetup::NoNames)?;
    let mut outside = false;
    let mut values = Vec::new();
    for (name, value) in map {
        if name == PASSWORD {
            return Err(BadSetup::Password);
        }
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(on) => if *on { "1" } else { "0" }.to_string(),
            Value::Array(list) => list.iter().map(|one| one.as_str().filter(|one| !one.contains(',')).ok_or_else(|| BadSetup::List(name.clone()))).collect::<Result<Vec<_>, _>>()?.join(","),
            Value::Null | Value::Number(_) | Value::Object(_) => return Err(BadSetup::Kind(name.clone())),
        };
        if name == "database" {
            outside = match text.as_str() {
                "outside" => true,
                "small" => false,
                _ => return Err(BadSetup::Database),
            };
            continue;
        }
        if let Some(step) = step.filter(|step| !step.values.contains(name)) {
            return Err(BadSetup::NotTaken { name: name.clone(), known: step.values.clone() });
        }
        values.push((name.clone(), text));
    }
    Ok((values, outside))
}

/// The flags that belong to an order.
pub static FLAGS: [&str; 3] = ["setup", "generate-password", "password-file"];

/// The secrets `names`, from the flags, the environment and the standard input, in this order.
fn read_secrets(parsed: &Parsed, env: &Env, names: &[String], err: &mut dyn Write) -> Result<(Vec<(String, String)>, Option<(Zeroizing<String>, Option<PathBuf>)>), Failure> {
    let mut secrets = Vec::new();
    let mut missing = Vec::new();
    let mut made = None;
    if parsed.has("password-file") && !parsed.has("generate-password") {
        return Err(Failure::usage("--password-file says where the password of --generate-password goes"));
    }
    for name in names {
        if name == PASSWORD && parsed.has("generate-password") {
            let file = parsed.value("password-file").map(PathBuf::from);
            if file.is_none() && (parsed.has("json") || !std::io::stdout().is_terminal()) {
                return Err(Failure::usage("--generate-password shows the password once on a terminal, without --json: say a file for it with --password-file PATH, or give a password on the standard input"));
            }
            let password = new_password()?;
            secrets.push((name.clone(), password.to_string()));
            made = Some((password, file));
        } else if let Some(value) = env.vars.get(&format!("{VARIABLE}{}", name.to_ascii_uppercase())).filter(|value| !value.is_empty()) {
            secrets.push((name.clone(), value.clone()));
        } else {
            missing.push(name.clone());
        }
    }
    if !missing.is_empty() {
        let input = env.stdin.as_ref().ok_or_else(|| Failure::usage(format!("the setup needs {}: on the standard input, in {VARIABLE}{}, or --generate-password", missing.join(" and "), missing[0].to_ascii_uppercase())))?;
        let _ = writeln!(err, "azproxy: reads {} from the standard input", missing.join(" and "));
        let raw = Zeroizing::new(input.read(MOST_PLAIN).map_err(|error| Failure::io("stdin", &error))?);
        let text = std::str::from_utf8(&raw).map_err(|_| Failure::usage("the standard input is not text"))?;
        if let [one] = missing.as_slice() {
            secrets.push((one.clone(), text.trim_end_matches(['\r', '\n']).to_string()));
        } else {
            let value: Value = serde_json::from_str(text).map_err(|_| Failure::usage(format!("the standard input is a JSON object with {}", missing.join(" and "))))?;
            for name in &missing {
                secrets.push((name.clone(), value.get(name).and_then(Value::as_str).ok_or_else(|| Failure::usage(format!("the standard input has no text {name:?}")))?.to_string()));
            }
        }
    }
    for (name, value) in &secrets {
        if name == PASSWORD {
            check_password(value)?;
        } else if value.is_empty() {
            return Err(Failure::usage(format!("the setup needs a text for {name}")));
        }
    }
    Ok((secrets, made))
}

fn new_id() -> Result<Id, Failure> {
    let mut id = [0u8; 16];
    azul_crypto::rng::OsRng.fill(&mut id).map_err(|_| Failure::new(exit::FAILED, "entropy", "this computer gives no random numbers"))?;
    Ok(id)
}

/// The setup of a site from the file `path`. `step` is the step of the package, when it is at hand.
///
/// # Errors
///
/// A usage failure (64) for a file or a flag that is wrong, an IO failure (74).
pub fn setup(parsed: &Parsed, env: &Env, path: &str, step: Option<&Setup>, err: &mut dyn Write) -> Result<Prepared, Failure> {
    let (values, outside) = read_values(&perm::read_capped(Path::new(path), 64 * 1024)?, step).map_err(|bad| Failure::usage(format!("{path}: {}", bad.sentence())))?;
    let names = step.map_or_else(|| vec![PASSWORD.to_string()], |step| step.secrets.clone());
    let (secrets, made) = read_secrets(parsed, env, &names, err)?;
    Ok(Prepared { what: Do::Setup, id: new_id()?, wish: Wish { outside, values, secrets }, made, seconds: step.map_or(300, |step| step.timeout_seconds) + MARGIN_SECONDS })
}

/// A new password for the admin with the name `admin`.
///
/// # Errors
///
/// A usage failure (64).
pub fn password(parsed: &Parsed, env: &Env, admin: &str, err: &mut dyn Write) -> Result<Prepared, Failure> {
    let (secrets, made) = read_secrets(parsed, env, &[PASSWORD.to_string()], err)?;
    Ok(Prepared { what: Do::Password, id: new_id()?, wish: Wish { outside: false, values: vec![("admin".to_string(), admin.to_string())], secrets }, made, seconds: 300 + MARGIN_SECONDS })
}

impl Prepared {
    /// Keeps a password that was made, before the order goes out: one that is only in the site would be lost.
    ///
    /// # Errors
    ///
    /// An IO failure (74), also for a file that is there.
    pub fn keep(&self) -> Result<(), Failure> {
        match &self.made {
            Some((password, Some(file))) => perm::write_file(file, format!("{}\n", password.as_str()).as_bytes(), 0o600, false),
            _ => Ok(()),
        }
    }

    /// Takes the file with the password away: no server has the order, so it is the password of nothing.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn unkeep(&self) -> Result<(), Failure> {
        match &self.made {
            Some((_, Some(file))) => std::fs::remove_file(file).map_err(|error| Failure::io(&file.display().to_string(), &error)),
            Some((_, None)) | None => Ok(()),
        }
    }

    /// Tells a password that was made here when nobody can say whether a server has the order: the site may get it. One without a file is only
    /// made for a terminal, and is told there.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn tell_unsure(&self, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
        match &self.made {
            Some((_, Some(file))) => say(err, &format!("azproxy: nobody can say whether the site gets the password in {}: it stays there\n", file.display())),
            Some((password, None)) => say(out, &format!("nobody can say whether the site gets this password (shown this once): {}\n", password.as_str())),
            None => Ok(()),
        }
    }

    /// Says how the order went: as a sentence, or as one line of JSON for a program ([`End::to_json`]). A password that this program made is
    /// told only while it can be the one of the site. Returns the exit status.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn report(&self, host: &str, end: &End, as_json: bool, out: &mut dyn Write) -> Result<i32, Failure> {
        if as_json {
            say(out, &format!("{}\n", end.to_json(host, self.what)))?;
        } else {
            say(out, &format!("{host}: {}{}\n", sentence(self.what, end.stage), if end.said.is_empty() { String::new() } else { format!(": {}", end.said) }))?;
        }
        match (&self.made, end.password_holds()) {
            (None, _) => {}
            (Some((password, None)), true) => say(out, &format!("password of the admin (shown this once): {}\n", password.as_str()))?,
            (Some((_, Some(_))), true) if as_json => {}
            (Some((_, Some(file))), true) => say(out, &format!("password of the admin: in {}\n", file.display()))?,
            (Some(_), false) => self.unkeep()?,
        }
        Ok(end.exit())
    }
}

/// How an order stands or ended, by all servers together, and what the step of the site said about it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    pub stage: Stage,
    pub said: String,
}

impl End {
    pub fn new(stage: Stage, said: impl Into<String>) -> End {
        End { stage, said: said.into() }
    }

    /// Whether the password of the order is, or can still become, the one of the admin.
    #[must_use]
    pub fn password_holds(&self) -> bool {
        match self.stage {
            Stage::Done | Stage::Waits(_) | Stage::Runs | Stage::NoAnswer(Silence::MaybeDone) | Stage::NotKnown => true,
            Stage::WasThere | Stage::Refused(_) | Stage::NoAnswer(Silence::NotSent) => false,
        }
    }

    #[must_use]
    pub fn exit(&self) -> i32 {
        match self.stage {
            Stage::Done | Stage::WasThere => exit::OK,
            Stage::Refused(_) => exit::FAILED,
            Stage::Waits(_) | Stage::Runs | Stage::NoAnswer(_) | Stage::NotKnown => exit::TRY_LATER,
        }
    }

    /// The end for a program: `{"site", "do", "setup", "said"}`, with the word of the stage under `setup`.
    #[must_use]
    pub fn to_json(&self, host: &str, what: Do) -> Value {
        serde_json::json!({ "site": host, "do": what.word(), "setup": self.stage.word(), "said": self.said })
    }

    /// Reads the output of a command with `--json`: the end of the order `what` for `host`. `None` when the command said none, since it
    /// failed before the order was given.
    #[must_use]
    pub fn read(text: &str, host: &str, what: Do) -> Option<End> {
        text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find_map(|value| {
            let word = |name: &str| value.get(name).and_then(Value::as_str);
            (word("site") == Some(host) && word("do") == Some(what.word())).then(|| End::new(word("setup").map_or(Stage::NotKnown, Stage::from_word), word("said").unwrap_or_default()))
        })
    }
}

/// What a stage says to the owner.
#[must_use]
pub fn sentence(what: Do, stage: Stage) -> &'static str {
    match (what, stage) {
        (Do::Setup, Stage::Done) => "the site is set up",
        (Do::Password, Stage::Done) => "the admin has a new password",
        (Do::Setup, Stage::WasThere) => "there was a site already, and nothing was changed",
        (Do::Password, Stage::WasThere) => "nothing was changed",
        (Do::Setup, Stage::Runs) => "the setup still runs; the site opens when it is done",
        (Do::Password, Stage::Runs) => "the new password is still being set",
        (Do::Setup, Stage::Waits(For::Order)) => "the site is closed until its setup has run",
        (Do::Password, Stage::Waits(For::Order)) => "nobody ordered a new password",
        (_, Stage::Waits(For::Delivery)) => "the signed records wait until they are carried to the servers",
        (_, Stage::Waits(For::Version)) => "it waits until the version of the site is there",
        (_, Stage::Waits(For::Runner)) => "it waits for the app runner of the server",
        (_, Stage::Waits(For::Database)) => "it waits for the database of the site, for a day at most: azproxy relay bind",
        (_, Stage::Waits(For::Look)) => "it waits: the step of the site cannot say how the site stands",
        (_, Stage::Waits(For::OtherServer)) => "it waits for another server, which is at it",
        (_, Stage::Refused(Why::Step)) => "the setup step of the site refused it",
        (_, Stage::Refused(Why::Foreign)) => "refused: the database holds something that is no finished site, and nothing was changed",
        (_, Stage::Refused(Why::Call)) => "the app runner refused the order",
        (_, Stage::Refused(Why::TooOld)) => "nobody carried the order out within a day, and it is gone",
        (_, Stage::Refused(Why::Seal)) => "the server cannot open the order",
        (_, Stage::Refused(Why::NoStep)) => "refused: the version that is live has no setup step",
        (_, Stage::NoAnswer(Silence::NotSent)) => "no server took the order",
        (_, Stage::NoAnswer(Silence::MaybeDone)) => "nobody can say whether it happened: azproxy site show says how the site stands",
        (_, Stage::NotKnown) => "a server gives an answer that this program does not know: update azproxy on this computer",
    }
}

/// What the servers say about the app of a version that has a setup step and got no order now.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppStand {
    /// It answers: the site is set up.
    Answers,
    /// It waits for its setup.
    Unset,
    /// It is closed, and its database does not say whether it is set up.
    NotSaid,
    /// No server said either in time.
    NotKnown,
}

impl AppStand {
    /// As the stage of an order that nobody gave.
    pub fn stage(self) -> Stage {
        match self {
            AppStand::Answers => Stage::WasThere,
            AppStand::Unset => Stage::Waits(For::Order),
            AppStand::NotSaid => Stage::Waits(For::Look),
            AppStand::NotKnown => Stage::NotKnown,
        }
    }

    #[must_use]
    pub fn exit(self) -> i32 {
        End::new(self.stage(), "").exit()
    }

    /// The sentence for a version that is not open; `None` for one that answers.
    #[must_use]
    pub fn sentence(self, host: &str, version: u64) -> Option<String> {
        let why = match self {
            AppStand::Answers => return None,
            AppStand::Unset => "The site is not set up yet, and nobody reaches it before it is",
            AppStand::NotSaid => "The site is closed, since its database does not say whether it is set up. It opens by itself when the database answers",
            AppStand::NotKnown => "No server says yet whether the app answers or waits for its setup",
        };
        Some(format!("{host}: version {version} is on the servers. {why}\n"))
    }
}

/// How the live app of a site stands on one server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppRow {
    pub version: u64,
    pub word: Word,
    /// How the last order of the site went there.
    pub order: Option<Stage>,
}

/// How long the app of a version with a setup step has until it answers or says that it waits, and how long a setup that runs has.
const STAND_SECONDS: u64 = 150;
const ORDER_SECONDS: u64 = 600;
/// How often the servers are asked.
const ASK_SECONDS: u64 = 2;

/// The pause between two questions; it returns the seconds since the first one.
pub fn pause_from(started: std::time::Instant) -> impl FnMut() -> u64 {
    move || {
        std::thread::sleep(std::time::Duration::from_secs(ASK_SECONDS));
        started.elapsed().as_secs()
    }
}

/// Asks with `ask` until a server says whether the app of `version` answers or waits for its setup. Without a version it is the one that is live,
/// whatever its number is. While an order waits or runs, a closed site is not the end of it. `pause` is [`pause_from`].
pub fn stand(ask: &mut dyn FnMut() -> Vec<AppRow>, version: Option<u64>, pause: &mut dyn FnMut() -> u64) -> AppStand {
    let mut waited = 0;
    loop {
        let rows: Vec<AppRow> = ask().into_iter().filter(|row| version.is_none_or(|version| row.version == version)).collect();
        let is_under_way = rows.iter().any(|row| row.order.is_some_and(|stage| !stage.is_over() && stage != Stage::NotKnown));
        let is = |word: Word| rows.iter().any(|row| row.word == word);
        let is_closed = is(Word::Unset) || is(Word::NotSaid);
        if is(Word::Unset) && !is_under_way {
            return AppStand::Unset;
        }
        if !is_closed && is(Word::Ready) {
            return AppStand::Answers;
        }
        if waited >= if is_under_way { ORDER_SECONDS } else { STAND_SECONDS } {
            return if is(Word::Unset) {
                AppStand::Unset
            } else if is_closed {
                AppStand::NotSaid
            } else {
                AppStand::NotKnown
            };
        }
        waited = pause();
    }
}

/// What the servers of `listing` say about the live app of the site.
#[must_use]
pub fn apps_of(listing: &Listing, host: &str) -> Vec<AppRow> {
    let rows = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().filter(|row| row.host == host);
    rows.filter_map(|row| row.services.app.as_ref().map(|app| AppRow { version: app.version, word: app.word, order: row.services.setup.as_ref().map(|last| last.state) })).collect()
}

/// What the servers of `listing` say about the order `id`; `None` while it goes on. `waited` is how long it is under way, in seconds.
#[must_use]
pub fn end_of(listing: &Listing, host: &str, id: &Id, waited: u64) -> Option<End> {
    let id = azlin_sdt::text::hex(id);
    let rows = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().filter(|row| row.host == host);
    let told: Vec<(Outcome, bool)> = rows.filter_map(|row| row.services.setup.clone().filter(|one| one.id == id).map(|one| (one, row.services.app.as_ref().is_some_and(|app| app.word == Word::Ready)))).collect();
    end_of_told(&told, waited)
}

/// [`end_of`], by what each server says about the order and whether its app answers.
#[must_use]
pub fn end_of_told(told: &[(Outcome, bool)], waited: u64) -> Option<End> {
    let with = |fits: &dyn Fn(Stage) -> bool| told.iter().find(|(one, _)| fits(one.state)).map(|(one, _)| End::new(one.state, one.said.clone()));
    if let Some(done) = with(&|stage| stage == Stage::Done) {
        // The site is there when its app answers, on one of the servers at least.
        return told.iter().any(|(_, is_ready)| *is_ready).then_some(done);
    }
    if with(&|stage| stage == Stage::Runs).is_some() {
        return None;
    }
    // One of the others may still say that it did it. Where one cannot say whether it did, the word of another is not the end of it.
    let over = with(&|stage| matches!(stage, Stage::NoAnswer(_))).or_else(|| with(&|stage| stage == Stage::WasThere)).or_else(|| with(&|stage| matches!(stage, Stage::Refused(_))))?;
    (told.iter().all(|(one, _)| one.state.is_over()) || waited >= OTHERS_SECONDS).then_some(over)
}

/// How an order stands when its time is over: what the server says that is furthest. Servers that say nothing about an order that they took
/// leave it open whether it happened.
pub fn end_in_time(told: &[Outcome]) -> End {
    let rank = |stage: Stage| match stage {
        Stage::Done => 0,
        Stage::Runs => 1,
        Stage::NoAnswer(_) => 2,
        Stage::NotKnown => 3,
        Stage::Waits(_) => 4,
        Stage::WasThere => 5,
        Stage::Refused(_) => 6,
    };
    match told.iter().min_by_key(|one| rank(one.state)) {
        // Set up, and the app of the site has not answered yet.
        Some(one) if one.state == Stage::Done => End::new(Stage::Waits(For::Version), one.said.clone()),
        Some(one) => End::new(one.state, one.said.clone()),
        None => End::new(Stage::NoAnswer(Silence::MaybeDone), ""),
    }
}

/// What the servers of `listing` say about the order `id`.
#[must_use]
pub fn told_of(listing: &Listing, host: &str, id: &Id) -> Vec<Outcome> {
    let id = azlin_sdt::text::hex(id);
    let rows = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().filter(|row| row.host == host);
    rows.filter_map(|row| row.services.setup.clone().filter(|one| one.id == id)).collect()
}

#[cfg(test)]
#[path = "firstrun_order_test.rs"]
mod tests;

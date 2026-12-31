//! The words behind `azci alert` and `azproxy alert`. The program says who it is ([`Program`]) and prints the lines.

use std::{path::Path, sync::Arc};

use azul_crypto::sig::SigningKeys;

use crate::{
    alert::What,
    board::Board,
    cut,
    desk::{Desk, Kept, Question, Reply, State},
    files,
    item::{Item, Items, Kind, Mark},
    machine::{self, Updates},
    now_ms,
    numbers::Order,
    prompt::{plain, prompt},
    signed::{Ask, Baseline, Comes, Expected, Over, Signed, Start, MOST_AHEAD_MS},
};

/// The usages, without the name of the program.
pub static USAGES: [&str; 11] = [
    "alert [--json]",
    "alert show ID",
    "alert prompt ID",
    "alert seen ID",
    "alert seen --all",
    "alert state [--json]",
    "alert check [--json]",
    "alert approve SERVER [--state DIGEST]",
    "alert expect SERVER --program PATH --file FILE [--minutes N]",
    "alert on",
    "alert off",
];

/// How long an update has from the word that it comes until the last program is in its place.
const UPDATE_MS: u64 = 15 * 60_000;

/// Whether the watch of this computer runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
}

/// The program that has the watch.
pub trait Program {
    /// `azci`, `azproxy`.
    fn name(&self) -> &str;

    fn desk(&self) -> &Desk;

    /// The key of the owner, on the computer that has it.
    ///
    /// # Errors
    ///
    /// This computer has no owner key, or the key cannot be opened.
    fn owner(&self) -> Result<Arc<SigningKeys>, String>;

    /// Asks another server of the network.
    ///
    /// # Errors
    ///
    /// Why there is no answer.
    fn ask(&self, server: &str, question: &[u8]) -> Result<Vec<u8>, String>;

    /// Starts the watch and starts it again with the computer, or ends it.
    ///
    /// # Errors
    ///
    /// Why not.
    fn switch(&self, to: Switch) -> Result<Vec<String>, String>;
}

/// Runs `alert WORDS`. The lines to print.
///
/// # Errors
///
/// What is wrong, in one sentence.
pub fn run(program: &dyn Program, words: &[String]) -> Result<Vec<String>, String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let desk = program.desk();
    match words[..] {
        [] | ["list"] => Ok(Board::of(desk, now_ms())?.lines(now_ms())),
        ["--json"] | ["list", "--json"] => Ok(vec![Board::of(desk, now_ms())?.to_json()]),
        ["show", id] => Ok(show(&find(desk, id)?)),
        ["prompt", id] => Ok(vec![prompt(&find(desk, id)?, desk)]),
        ["seen", "--all"] => {
            Ok(vec![match desk.see_all().map_err(|error| error.to_string())? {
                (open, 0) => format!("{open} alerts seen"),
                (open, more) => format!("{open} alerts seen, and {more} more that were only counted"),
            }])
        }
        ["seen", id] => {
            let kept = find(desk, id)?;
            desk.see(&kept).map_err(|error| error.to_string())?;
            Ok(vec![format!("seen: {}", kept.id)])
        }
        ["state"] => {
            let state = own_state(program)?;
            let mut out: Vec<String> = state.items.0.iter().map(|(item, mark)| line_of(" ", item, mark)).collect();
            out.extend(left_out(&state));
            out.push(summary(&state));
            Ok(out)
        }
        ["state", "--json"] => Ok(vec![serde_json::to_string(&own_state(program)?).map_err(|error| error.to_string())?]),
        ["check", ref rest @ ..] if matches!(rest, [] | ["--json"]) => {
            if !cfg!(target_os = "linux") {
                return Err(format!("only a Linux server can be checked: run {} alert check there", program.name()));
            }
            let found = machine::check(Path::new("/"), Path::new("/proc"), Updates::here());
            if rest.is_empty() {
                Ok(found.iter().map(|finding| plain(&finding.line(), 400)).collect())
            } else {
                Ok(vec![serde_json::to_string(&found).map_err(|error| error.to_string())?])
            }
        }
        ["approve", server] => approve(program, server, None),
        ["approve", server, "--state", digest] => approve(program, server, Some(digest)),
        ["expect", server, ref rest @ ..] => expect(program, server, rest),
        ["on"] => program.switch(Switch::On),
        ["off"] => program.switch(Switch::Off),
        _ => Err(USAGES.iter().map(|usage| format!("{} {usage}", program.name())).collect::<Vec<_>>().join("\n")),
    }
}

fn find(desk: &Desk, id: &str) -> Result<Kept, String> {
    desk.alert_named(id).ok_or_else(|| format!("no alert, or more than one, begins with {}", plain(id, 80)))
}

fn own_state(program: &dyn Program) -> Result<State, String> {
    program.desk().state().ok_or_else(|| format!("no watch has run here: {} alert on", program.name()))
}

fn show(kept: &Kept) -> Vec<String> {
    let alert = &kept.alert;
    let mut out = vec![
        format!("{} {}", alert.weight().word(), plain(&alert.what.sentence(), 1_000)),
        format!("alert {}", kept.id),
        format!("server {}", plain(&alert.server, 96)),
        format!("version {}", plain(&alert.version, 80)),
        format!("seen {} ms since 1970, here {} ms later", alert.at_ms, kept.came_ms.saturating_sub(alert.at_ms)),
    ];
    match kept.order {
        Order::InTurn => {}
        Order::Late => out.push("came late: an alert of this server with a higher number was here before".to_string()),
    }
    match &kept.line {
        Some(line) if line.times > 1 => out.push(line.words()),
        None if alert.times > 1 => out.push(format!("{}x", alert.times)),
        Some(_) | None => {}
    }
    let (was, is) = match &alert.what {
        What::Added { is, .. } => (None, Some(is)),
        What::Changed { was, is, .. } => (Some(was), Some(is)),
        What::Removed { was, .. } => (Some(was), None),
        What::Back { .. }
        | What::PortsOfJob { .. }
        | What::Child { .. }
        | What::Refused { .. }
        | What::Hole { .. }
        | What::NotLooked { .. }
        | What::Weak { .. }
        | What::Left { .. }
        | What::LeftNoMore { .. }
        | What::LeftNotRead { .. }
        | What::Touched { .. }
        | What::SignIn { .. }
        | What::SignInNotRead { .. }
        | What::BeganAgain { .. }
        | What::Ends
        | What::NotAll { .. }
        | What::LeftOut { .. }
        | What::Silent { .. }
        | What::HeardAgain { .. }
        | What::HearsNobody { .. }
        | What::OtherBaseline { .. }
        | What::AlertsMissing { .. }
        | What::UnknownStart { .. }
        | What::NotKnown => (None, None),
    };
    out.extend(was.map(|mark| format!("was {}", plain(&mark.line(), 400))));
    out.extend(is.map(|mark| format!("is {}", plain(&mark.line(), 400))));
    out.extend(alert.evidence.iter().map(|line| plain(line, 400)));
    out
}

fn line_of(sign: &str, item: &Item, mark: &Mark) -> String {
    format!("{sign} {:<14} {}  {}", item.kind.word(), plain(&item.name, 300), plain(&mark.line(), 300))
}

/// What is missing in the state, one line each.
fn left_out(state: &State) -> impl Iterator<Item = String> + '_ {
    state.left_out.iter().map(|left| format!("! {}", plain(&left.sentence(), 400)))
}

fn summary(state: &State) -> String {
    format!("{} items, state {}{}", state.items.0.len(), cut(&state.items.digest(), 16), if state.is_whole { "" } else { ", not all folders are looked through yet" })
}

/// The id of the server with this name, or whose id begins so.
fn server_of(desk: &Desk, name: &str) -> Result<String, String> {
    let members = desk.members()?;
    let named: Vec<&String> = members.iter().filter(|(id, held)| held.as_str() == name || (name.len() >= 8 && id.starts_with(name))).map(|(id, _)| id).collect();
    match named[..] {
        [one] => Ok(one.clone()),
        [] => Err(format!("no server of the network is called {}", plain(name, 80))),
        _ => Err(format!("more than one server is called {}: give the beginning of its id", plain(name, 80))),
    }
}

/// Asks a server, or this one.
fn ask(program: &dyn Program, server: &str, question: &Question) -> Result<Reply, String> {
    let desk = program.desk();
    let words = serde_json::to_vec(question).map_err(|error| error.to_string())?;
    let reply = if server == desk.own() { desk.answer_here(&words, now_ms()) } else { program.ask(server, &words)? };
    serde_json::from_slice(&reply).map_err(|error| format!("the answer cannot be read: {error}"))
}

/// Gives a signed text to a server.
fn give(program: &dyn Program, server: &str, question: &Question) -> Result<(), String> {
    match ask(program, server, question)? {
        Reply::Taken => Ok(()),
        Reply::Refused { why } => Err(why.to_string()),
        Reply::State { .. } | Reply::NoWatch | Reply::NotKnown => Err("the server gave another answer: its program is older or newer".to_string()),
    }
}

/// How a server is now. It answers the owner only.
fn state_of(program: &dyn Program, server: &str, keys: &SigningKeys) -> Result<State, String> {
    let question = Ask { server: server.to_string(), network: program.desk().network().to_string(), at_ms: now_ms() };
    let signed = Signed::sign(&question, keys).map_err(|why| why.to_string())?;
    match ask(program, server, &Question::State { signed })? {
        Reply::State { state } => Ok(state),
        Reply::NoWatch => Err("no watch runs there".to_string()),
        Reply::Refused { why } => Err(why.to_string()),
        Reply::Taken | Reply::NotKnown => Err("the server gave another answer: its program is older or newer".to_string()),
    }
}

/// What a server was told of a change that comes.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    /// Its watch looks at none of the things that change.
    Nothing,
    /// It has the announcement.
    Announced(End),
}

/// The question that ends an announcement, for the time when the change is done or does not come. It is signed together with the announcement, so the key of
/// the owner is opened once.
///
/// Example: an install of the app runner ends after 40 seconds. Without this word somebody who kills the watch in the 14 minutes after it would only make
/// a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End(Vec<u8>);

impl End {
    /// The words for [`Program::ask`].
    #[must_use]
    pub fn words(&self) -> &[u8] {
        &self.0
    }
}

/// Tells the server that an update puts these files in the place of the programs with the same names, so that it is no alarm. The server says where
/// its programs are; one that it does not have is left out.
///
/// # Errors
///
/// Why the server refused the announcement. The update can still go on; the watch then reports it as an unexplained change.
pub fn expect_programs(program: &dyn Program, name: &str, files: &[(&str, &Path)]) -> Result<Told, String> {
    let coming = files.iter().map(|(bin, file)| Ok((*bin, Comes::As { digest: program_digest(file)? }))).collect::<Result<Vec<_>, String>>()?;
    announce(program, name, &coming)
}

/// Tells the server that an update is taken back, so that it is no alarm: each of these programs may become the one that its last signed change
/// replaced. The watch there keeps in mind which one that was. One that was switched on after that change does not know it and reports the way back.
///
/// # Errors
///
/// Why the server refused the announcement. The way back can still go on.
pub fn expect_way_back(program: &dyn Program, name: &str, bins: &[&str]) -> Result<Told, String> {
    announce(program, name, &bins.iter().map(|bin| (*bin, Comes::Before)).collect::<Vec<_>>())
}

/// Tells the server what an install makes there, so that it is no alarm. Unlike the programs of [`expect_programs`], these items are not in the list of the
/// server yet, so each one comes with its full name.
///
/// Example: the install of an app runner makes `/usr/local/bin/azrun` and the account `azrun`.
///
/// # Errors
///
/// Why the server refused the announcement. The install can still go on.
pub fn expect_new(program: &dyn Program, name: &str, items: Vec<(Item, Comes)>) -> Result<Told, String> {
    let server = server_of(program.desk(), name)?;
    let keys = program.owner()?;
    give_expected(program, &server, &keys, UPDATE_MS, items, Start::Again)
}

/// Signs what these items of the server become in the next `ahead` milliseconds, and gives it to the server.
fn give_expected(program: &dyn Program, server: &str, keys: &SigningKeys, ahead: u64, items: Vec<(Item, Comes)>, start: Start) -> Result<Told, String> {
    let now = now_ms();
    let expected = Expected { server: server.to_string(), network: program.desk().network().to_string(), number: now, from_ms: now, until_ms: now + ahead, items, start };
    let over = Over { server: expected.server.clone(), network: expected.network.clone(), number: now };
    let end = Question::Over { signed: Signed::sign(&over, keys).map_err(|why| why.to_string())? };
    let end = End(serde_json::to_vec(&end).map_err(|error| error.to_string())?);
    give(program, server, &Question::Expected { signed: Signed::sign(&expected, keys).map_err(|why| why.to_string())? })?;
    Ok(Told::Announced(end))
}

/// Signs what the programs with these names become, wherever the server has them.
fn announce(program: &dyn Program, name: &str, coming: &[(&str, Comes)]) -> Result<Told, String> {
    let server = server_of(program.desk(), name)?;
    let keys = program.owner()?;
    let state = state_of(program, &server, &keys)?;
    let mut items = Vec::new();
    for (bin, comes) in coming {
        let there = state.items.0.keys().filter(|item| item.kind == Kind::Program && Path::new(&item.name).file_name().is_some_and(|name| name == *bin));
        items.extend(there.map(|item| (item.clone(), comes.clone())));
    }
    if items.is_empty() {
        return Ok(Told::Nothing);
    }
    give_expected(program, &server, &keys, UPDATE_MS, items, Start::Again)
}

/// The digest of a program as the watch counts it.
///
/// # Errors
///
/// The file cannot be read.
pub fn program_digest(file: &Path) -> Result<String, String> {
    files::mark_of(file, Kind::Program).and_then(|mark| mark.digest().map(str::to_string)).ok_or_else(|| format!("{} cannot be read", plain(&file.display().to_string(), 300)))
}

/// Shows how the server is now against what was approved. With the digest that was shown, that state is signed: not one that somebody made meanwhile.
fn approve(program: &dyn Program, name: &str, shown: Option<&str>) -> Result<Vec<String>, String> {
    let desk = program.desk();
    let server = server_of(desk, name)?;
    let keys = program.owner()?;
    let state = state_of(program, &server, &keys)?;
    let held = desk.baseline(&server);
    let digest = state.items.digest();
    let Some(shown) = shown else {
        let none = Items::default();
        let before = held.as_ref().map_or(&none, |held| &held.items);
        let mut out = Vec::new();
        for (item, was, is) in state.items.against(before) {
            out.extend(was.map(|mark| line_of("-", item, mark)));
            out.extend(is.map(|mark| line_of("+", item, mark)));
        }
        out.extend(left_out(&state));
        out.push(summary(&state));
        if state.is_whole {
            out.push(format!("to sign it: {} alert approve {} --state {}", program.name(), plain(name, 80), cut(&digest, 16)));
        }
        return Ok(out);
    };
    if shown.len() < 16 || !digest.starts_with(shown) {
        return Err(format!("the server has another state now: {}", cut(&digest, 16)));
    }
    if !state.is_whole {
        return Err("the watch there has not looked through all folders yet".to_string());
    }
    let serial = held.map_or(0, |held| held.serial + 1).max(now_ms() / 1_000);
    let baseline = Baseline { server: server.clone(), network: desk.network().to_string(), serial, at_ms: now_ms(), items: state.items };
    let signed = Signed::sign(&baseline, &keys).map_err(|why| why.to_string())?;
    give(program, &server, &Question::Baseline { signed: signed.clone() })?;
    let mut out = vec![format!("approved: {} with {} items", plain(name, 80), baseline.items.0.len())];
    for (id, other) in desk.members()?.iter().filter(|(id, _)| **id != server) {
        if let Err(why) = give(program, id, &Question::Baseline { signed: signed.clone() }) {
            out.push(format!("{} does not have it: {}", plain(other, 80), plain(&why, 200)));
        }
    }
    Ok(out)
}

fn expect(program: &dyn Program, name: &str, words: &[&str]) -> Result<Vec<String>, String> {
    let (mut path, mut file, mut minutes) = (None, None, 15u64);
    for pair in words.chunks(2) {
        match pair {
            ["--program", value] => path = Some(*value),
            ["--file", value] => file = Some(*value),
            ["--minutes", value] => minutes = value.parse().map_err(|_| "--minutes needs a number".to_string())?,
            _ => return Err(format!("{} {}", program.name(), USAGES[7])),
        }
    }
    let (Some(path), Some(file)) = (path, file) else { return Err(format!("{} {}", program.name(), USAGES[7])) };
    let ahead = minutes.saturating_mul(60_000);
    if ahead == 0 || ahead > MOST_AHEAD_MS {
        return Err("--minutes is 1 to 60".to_string());
    }
    let desk = program.desk();
    let server = server_of(desk, name)?;
    let digest = program_digest(Path::new(file))?;
    let keys = program.owner()?;
    match give_expected(program, &server, &keys, ahead, vec![(Item::new(Kind::Program, path), Comes::As { digest: digest.clone() })], Start::NotAgain)? {
        // the owner copies the file by hand, and nobody says when that is done: this one ends with its time, and explains this one file and no start
        Told::Announced(_) | Told::Nothing => {}
    }
    Ok(vec![format!("{} may become sha384 {} on {} for {minutes} min", plain(path, 300), cut(&digest, 16), plain(name, 80))])
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;

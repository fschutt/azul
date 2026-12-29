//! `azproxy parts`: the words of [`crate::site_parts`] on the command line, and the servers of a site as the update needs them: the commands of this program.

use std::{io::Write, path::PathBuf, time::Duration};

use azdrive_cli::{
    tools::exit::{self, Failure},
    transport::UreqTransport,
};
use azlin_update_flow::{
    flow::{End, Report},
    journal::Stage,
    part::{self, Have, Offer, Part},
};
use azul_storage::{CallLimits, HttpCall, Method, Transport};
use serde_json::json;

use crate::{
    args::Parsed,
    folders::Binding,
    cli::{home_of, say, Env},
    commands, folders,
    site_parts::{self, Choice, Desk, Found, Servers},
    store::valid_site_name,
};

/// How long the link of the preview works, in minutes.
const PREVIEW_MINUTES: &str = "30";
const PAGE_SECONDS: u64 = 60;
const PAGE_MOST: u64 = 16 << 20;

/// The servers of a site, through the commands of this program.
struct Commands<'a> {
    env: &'a Env,
    host: String,
    folder: PathBuf,
    transport: UreqTransport,
    /// Where the pages are asked for, when the name of the site does not lead to its servers yet.
    at: Option<(String, u16)>,
}

impl Commands<'_> {
    /// Runs a command of this program; an error is what it said last.
    fn run(&self, words: &[&str]) -> Result<String, String> {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        let code = crate::cli::run(&words, self.env, &mut out, &mut err);
        let (out, err) = (String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned());
        if code == exit::OK {
            return Ok(out);
        }
        let last = err.lines().chain(out.lines()).rev().find(|line| !line.trim().is_empty()).unwrap_or("it said nothing");
        Err(format!("azproxy {} ended with {code}: {}", words[0], last.trim_start_matches("azproxy: ")))
    }
}

impl Servers for Commands<'_> {
    fn stage(&mut self) -> Result<String, String> {
        self.run(&["deploy", &self.folder.display().to_string(), "--site", &self.host, "--percent", "0"])?;
        let said = self.run(&["preview", "--site", &self.host, "--minutes", PREVIEW_MINUTES])?;
        let token = said.split_whitespace().find_map(|word| word.split_once("?azp-preview=")).map(|(_, token)| token.to_string());
        token.filter(|token| token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).ok_or_else(|| "the preview gave no link".to_string())
    }

    fn live(&mut self) -> Result<(), String> {
        self.run(&["deploy", "--site", &self.host, "--percent", "100"]).map(drop)
    }

    fn back(&mut self) -> Result<(), String> {
        self.run(&["rollback", "--site", &self.host]).map(drop)
    }

    fn page(&mut self, path: &str, preview: Option<&str>) -> Result<(u16, Vec<u8>), String> {
        let cookie = preview.map(|token| format!("azp-preview={token}"));
        if let Some((host, port)) = &self.at {
            return commands::page_at(host, *port, path, &self.host, cookie.as_deref(), PAGE_SECONDS, PAGE_MOST).map_err(|failure| failure.message);
        }
        let headers = cookie.map(|cookie| ("Cookie".to_string(), cookie)).into_iter().collect();
        let call = HttpCall { method: Method::Get, url: format!("https://{}{path}", self.host), headers, body: Vec::new(), content_type: String::new(), limits: CallLimits::object(PAGE_MOST) };
        self.transport.send(&call).map(|reply| (reply.status, reply.body)).map_err(|why| why.to_string())
    }

    fn pause(&mut self) {
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn step_line(stage: Stage) -> &'static str {
    match stage {
        Stage::Known => "asks the pages of now",
        Stage::Closing | Stage::Keeping => "keeps the files of now",
        Stage::PuttingIn => "makes the new version, looks at it in a preview, and puts it on",
        Stage::PutIn | Stage::Opening | Stage::Opened => "asks the pages again",
        Stage::GoingBack => "goes back",
        Stage::OldInPlace => "asks the pages of the old version",
    }
}

/// `2 h ago` for the time of the last update.
fn when(at_ms: u64, now: u64) -> String {
    commands::ago(now, at_ms / 1000)
}

fn end_text(host: &str, report: &Report) -> String {
    let (from, to) = (&report.from, &report.to);
    match &report.end {
        End::Done { tests, .. } => {
            let notes: String = tests.bad_before.iter().map(|name| format!("{name}: did not work before either\n")).chain(tests.not_tested.iter().map(|(name, why)| format!("{name}: not tested, {why}\n"))).collect();
            format!("{host}: {from} -> {to}, {} pages good\n{notes}", tests.good)
        }
        End::StayedOld { why } => format!("{host}: {from} stays: {why}\n"),
        End::WentBack { why, .. } => format!("{host}: {from} runs again. {to} was not good: {why}\n"),
        End::Undecided { why, loses, .. } => format!("{host}: {to} runs and is not good: {why}\nGoing back loses {loses}\nNext: azproxy parts back --site {host}   or: azproxy parts stay --site {host}\n"),
        End::Broken { why, back, copy, to_type, .. } => {
            let files = copy.as_ref().map(|copy| format!("The old files are in {copy}\n")).unwrap_or_default();
            format!("{host}: {to} was not good: {why}\n{from} did not come back: {back}\n{files}Next: {to_type}\n")
        }
    }
}

fn end_json(host: &str, report: &Report) -> serde_json::Value {
    let (tests, why) = match &report.end {
        End::Done { tests, .. } => (Some(tests), None),
        End::WentBack { why, tests } => (Some(tests), Some(why.to_string())),
        End::StayedOld { why } => (None, Some(why.to_string())),
        End::Undecided { why, loses, .. } => (None, Some(format!("{why}. Going back loses {loses}"))),
        End::Broken { why, back, .. } => (None, Some(format!("{why}; {back}"))),
    };
    let took: serde_json::Map<String, serde_json::Value> = report.took.iter().map(|(stage, ms)| (stage.word().to_string(), json!(ms))).collect();
    json!({ "v": 1, "site": host, "end": report.end.word(), "from": report.from, "to": report.to, "why": why, "tests": tests, "took_ms": took })
}

fn line_of(part: &Part) -> String {
    let have = match &part.have {
        Have::Version(version) => version.as_str(),
        Have::NotInstalled => "not installed",
        Have::NotKnown => "version not known",
    };
    let offer = match &part.offer {
        Offer::Newer(newer) => format!("-> {}", newer.version),
        Offer::None => "up to date".to_string(),
        Offer::NotLooked => "not looked".to_string(),
        Offer::NoAnswer(why) => format!("not known whether there is a newer one: {why}"),
        Offer::Elsewhere(who) => format!("{who} updates it"),
    };
    format!("{:<10} {:<32} {have} {offer}\n", part.kind.word(), part.name)
}

/// `HOST:PORT` of `--at`.
fn place_of(text: &str) -> Result<(String, u16), Failure> {
    let usage = || Failure::usage("parts: --at is an address and a port, for example 127.0.0.1:8080");
    let (host, port) = text.rsplit_once(':').ok_or_else(usage)?;
    let port = port.parse().ok().filter(|port| *port != 0).ok_or_else(usage)?;
    Ok((host.trim_start_matches('[').trim_end_matches(']').to_string(), port))
}

fn clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX))
}

/// The parts of a site, as a window shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteParts {
    pub host: String,
    pub parts: Vec<Part>,
    /// An update that is not over: from which version to which.
    pub open: Option<(String, String)>,
}

/// The parts of every site that this computer deployed. A site of which nothing is known is left out.
///
/// # Errors
///
/// The records of the sites cannot be read.
pub fn sites(env: &Env) -> Result<Vec<SiteParts>, Failure> {
    let home = home_of(env)?;
    let transport = UreqTransport::new();
    let of = |binding: Binding| {
        let desk = Desk::new(home.dir(), &binding.host);
        let (_, found) = site_parts::look(&transport, &binding.folder, &binding.host).ok()?;
        let mut parts: Vec<Part> = found.into_iter().map(|one| one.part).collect();
        // the last update is taken back as a whole: its version stands at what the site is made with
        if let (Some(last), Some(first)) = (desk.last(), parts.first_mut()) {
            first.kept = Some(last.from);
        }
        Some(SiteParts { host: binding.host, parts, open: desk.open() })
    };
    Ok(folders::all(&home)?.into_iter().filter_map(of).collect())
}

fn bound(env: &Env, host: &str) -> Result<(Desk, Binding), Failure> {
    let home = home_of(env)?;
    let binding = folders::read(&home, host)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-folder", format!("this computer did not deploy {host}: run it where the folder of the site is")))?;
    Ok((Desk::new(home.dir(), &binding.host), binding))
}

/// Updates the parts of a site with these ids. None when none of them has something newer.
///
/// # Errors
///
/// An update that could not begin: nothing was changed.
pub fn update_site(env: &Env, host: &str, ids: &[String], on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, Failure> {
    let (desk, binding) = bound(env, host)?;
    let transport = UreqTransport::new();
    let (knowledge, found) = site_parts::look(&transport, &binding.folder, &binding.host)?;
    let wanted: Vec<&Found> = found.iter().filter(|one| one.part.newer().is_some() && ids.contains(&one.part.id)).collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let mut servers = Commands { env, host: binding.host.clone(), folder: binding.folder.clone(), transport: UreqTransport::new(), at: None };
    site_parts::update(&transport, &desk, &binding.folder, &binding.host, knowledge, &wanted, &mut servers, &clock, on).map(Some)
}

/// Ends an update of a site that is not over, or takes the last one back. None when there is nothing of the kind.
///
/// # Errors
///
/// Another update runs, or the record cannot be read.
pub fn choose_site(env: &Env, host: &str, choice: Choice, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, Failure> {
    let (desk, binding) = bound(env, host)?;
    let mut servers = Commands { env, host: binding.host.clone(), folder: binding.folder.clone(), transport: UreqTransport::new(), at: None };
    site_parts::choose(choice, &desk, &binding.folder, &binding.host, &mut servers, &clock, on)
}

/// `azproxy parts [list | update | back | stay | go-on] [FOLDER | --site HOST] [--part NAME]... [--at HOST:PORT] [--json]`
///
/// # Errors
///
/// A usage failure (64), a site that is not known here (2), an update that could not begin.
pub fn command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let (what, folder) = match words.as_slice() {
        [] => ("list", None),
        [what @ ("list" | "update" | "back" | "stay" | "go-on")] => (*what, None),
        [what @ ("list" | "update" | "back" | "stay" | "go-on"), folder] => (*what, Some(*folder)),
        _ => return Err(Failure::usage("parts: list, update, back, stay or go-on, and the folder of the site. Try: azproxy help parts")),
    };
    if what != "update" && parsed.has("part") {
        return Err(Failure::usage("parts: --part goes with update"));
    }
    let home = home_of(env)?;
    let (host, folder) = match (parsed.value("site"), folder) {
        (Some(_), Some(_)) => return Err(Failure::usage("parts: give the folder or --site HOST, one of the two")),
        (Some(host), None) if valid_site_name(host) => {
            let binding = folders::read(&home, host)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-folder", format!("this computer did not deploy {host}: run it where the folder of the site is")))?;
            (binding.host, binding.folder)
        }
        (Some(_), None) => return Err(Failure::usage("parts: --site is a host name")),
        (None, folder) => {
            let folder = folders::normal(folder.unwrap_or(".").as_ref());
            let mut bound = folders::of_folder(&home, &folder)?;
            match (bound.pop(), bound.is_empty()) {
                (Some(one), true) => (one.host, one.folder),
                (Some(_), false) => return Err(Failure::usage("parts: this folder is on more than one site: say which with --site HOST")),
                (None, _) => return Err(Failure::new(exit::REFUSED, "not-deployed", format!("{} is no folder that was deployed from this computer: azproxy deploy does that", folder.display()))),
            }
        }
    };
    let desk = Desk::new(home.dir(), &host);
    let transport = UreqTransport::new();
    let mut servers = Commands { env, host: host.clone(), folder: folder.clone(), transport: UreqTransport::new(), at: parsed.value("at").map(place_of).transpose()? };
    let json_out = parsed.has("json");
    let mut on = |stage: Stage| {
        let _ = writeln!(err, "azproxy: {}", step_line(stage)); // drop: a terminal that went away ends no update
    };
    let choice = match what {
        "back" => Choice::Back,
        "stay" => Choice::Stay,
        "go-on" => Choice::GoOn,
        _ => {
            let (knowledge, mut found) = site_parts::look(&transport, &folder, &host)?;
            if what == "list" {
                let mut parts: Vec<Part> = found.drain(..).map(|one| one.part).collect();
                part::sort(&mut parts);
                let last = desk.last();
                if json_out {
                    let last = last.map(|last| json!({ "from": last.from, "to": last.to, "at_ms": last.at_ms }));
                    say(out, &format!("{:#}\n", json!({ "v": 1, "site": host, "parts": parts, "last": last })))?;
                } else {
                    parts.iter().try_for_each(|part| say(out, &line_of(part)))?;
                    if let Some(last) = last {
                        say(out, &format!("updated {}: {} -> {}\n", when(last.at_ms, env.now), last.from, last.to))?;
                    }
                }
                return Ok(exit::OK);
            }
            let names = parsed.values("part");
            let is_named = |found: &Found, name: &str| found.part.id.split('@').next() == Some(name) || found.part.name == name || found.part.id.split('@').next().and_then(|id| id.split_once(':')).is_some_and(|(_, slug)| slug == name);
            if let Some(unknown) = names.iter().find(|name| !found.iter().any(|one| is_named(one, name))) {
                return Err(Failure::usage(format!("parts: the site has no part {unknown:?}. azproxy parts list names them")));
            }
            let wanted: Vec<&Found> = found.iter().filter(|one| one.part.newer().is_some() && (names.is_empty() || names.iter().any(|name| is_named(one, name)))).collect();
            if wanted.is_empty() {
                let text = if json_out { format!("{:#}\n", json!({ "v": 1, "site": host, "end": "current" })) } else { format!("{host}: nothing newer\n") };
                say(out, &text)?;
                return Ok(exit::OK);
            }
            let report = site_parts::update(&transport, &desk, &folder, &host, knowledge, &wanted, &mut servers, &clock, &mut on)?;
            return tell(&host, &report, json_out, out);
        }
    };
    match site_parts::choose(choice, &desk, &folder, &host, &mut servers, &clock, &mut on)? {
        Some(report) => tell(&host, &report, json_out, out),
        None => Err(Failure::new(exit::REFUSED, "nothing-open", format!("{host}: there is no update to {}", match choice { Choice::Back => "take back", Choice::Stay => "decide about", Choice::GoOn => "go on with" }))),
    }
}

fn tell(host: &str, report: &Report, json_out: bool, out: &mut dyn Write) -> Result<i32, Failure> {
    let text = if json_out { format!("{:#}\n", end_json(host, report)) } else { end_text(host, report) };
    say(out, &text)?;
    Ok(match report.end {
        End::Done { .. } => exit::OK,
        End::StayedOld { .. } | End::WentBack { .. } | End::Undecided { .. } | End::Broken { .. } => exit::FAILED,
    })
}

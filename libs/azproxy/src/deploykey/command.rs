//! `azproxy deploy-key ...`: the keys that put versions on a site without a login on its servers. On the owner's computer with `--proxy NAME` or
//! `--network NAME`, over ssh ([`super::owner`]); for a proxy on this computer with `--root DIR`. `raw` is for the owner's computer to call on the
//! server.

use std::{io::Write, path::Path};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    asks::{written, Asks, Group},
    text::hex,
};
use serde_json::{json, Value};

use super::{
    list::{self, Keys, May, Yes},
    owner::{self, Change, Wish},
    short,
    take::MOST_WAITING,
    ticket::{self, Do, Signed},
    Secret,
};
#[cfg(not(feature = "install"))]
use crate::cli::no_ssh;
#[cfg(feature = "install")]
use crate::cli::CliSsh;
use crate::{
    args::Parsed,
    cli::{home_of, say, Env},
    home::Home,
    http::http_date,
    limits::Limits,
    outcome::{self, Answer, Answers, End},
    store::Store,
};

/// The first line of what `azproxy deploy-key raw` prints ([`owner::raw`]); a word follows it: `no-site`, `none`, `damaged` or `held`.
pub const RAW_HEADER: &str = "azproxy-deploy-keys-raw 1";

/// What the servers say.
#[derive(Default)]
struct Seen {
    /// The newest list.
    held: Option<Keys>,
    /// Each server with its state or why it did not answer. The state of a server without the site is null.
    servers: Vec<(String, Result<Value, String>)>,
    /// The keys that a signed list still has and that are over, and who says so.
    over: Vec<(String, String)>,
    /// The servers of the list that this computer does not know.
    unknown: Vec<String>,
}

/// Where the command works.
enum Where {
    Here(Store),
    Servers(Vec<String>),
}

/// Runs `azproxy deploy-key`.
///
/// # Errors
///
/// A usage failure for words that do not go together, and the failures of the deploy keys and of ssh.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let word = parsed.positionals.first().map_or("list", String::as_str);
    let named = parsed.positionals.get(1).map(String::as_str);
    if word == "list" && parsed.value("site").is_none() && parsed.value("by").is_some() {
        return everywhere(parsed, env, out);
    }
    let site = parsed.value("site").ok_or_else(|| Failure::usage("deploy-key: --site HOST is needed"))?;
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    let here = parsed.value("root").map(|root| std::path::absolute(root).map(Store::new).map_err(|error| Failure::io(root, &error))).transpose()?;
    if word == "raw" {
        let store = here.ok_or_else(|| Failure::usage("deploy-key raw: --root DIR is needed: the owner's computer asks for it on the server"))?;
        return raw(&store, site, env.now, out);
    }
    let home = home_of(env)?;
    let place = match here {
        Some(_) if parsed.has("proxy") || parsed.has("network") => return Err(Failure::usage("deploy-key: give --proxy, --network or --root, only one of them")),
        Some(store) => Where::Here(store),
        None => Where::Servers(crate::visitor::command::site_servers("deploy-key", "the same deploy keys", parsed, &home)?),
    };
    let need = |what: &str| named.ok_or_else(|| Failure::usage(format!("deploy-key {word}: say {what}. Try: azproxy help deploy-key")));
    match word {
        "list" => {
            if named.is_some() {
                return Err(Failure::usage("deploy-key list takes no name"));
            }
            let mut seen = read(&home, env, &place, site)?;
            let end = seen.end();
            seen.only_by(parsed.value("by"));
            let shown = shown(site, &seen, env.now);
            if parsed.has("json") {
                say(out, &format!("{}\n", serde_json::to_string_pretty(&shown).unwrap_or_default()))?;
            } else {
                say(out, &lines(site, &seen, env.now))?;
            }
            Ok(end.code())
        }
        "create" => create(parsed, env, &home, &place, site, need("a name for the key, as in: deploy-key create GitHub")?, out, err),
        "rotate" => {
            let name = need("the name or the id of the key")?;
            let new = owner::new_key_for(site, name, parsed.value("by").unwrap_or_default(), &mut azul_crypto::rng::OsRng)?;
            hand_over(parsed, env, &home, &place, site, name, new, out, err)
        }
        "revoke" => {
            let name = need("the name or the id of the key")?;
            let sent = change(&home, env, &place, site, &Change::Stop(name.to_string()), err)?;
            let end = sent.answers.end().code();
            if parsed.has("json") {
                let mut shown = outcome::to_value(&sent.answers);
                shown["site"] = json!(site);
                shown["key"] = json!(name);
                say(out, &format!("{shown}\n"))?;
                return Ok(end);
            }
            sent.said(out, err, &format!("the deploy key {name} of {site} is stopped"), "whoever has it can still put versions there, and its previews are open there. That ends when the server hears of it from another one")?;
            let previews = match sent.answers.all_done() {
                Some(_proof) => "Its previews are closed. ",
                None => "",
            };
            say(out, &format!("{previews}A version of it that is live stays live: azproxy site show {site} names it, azproxy rollback goes back.\n"))?;
            Ok(end)
        }
        "approve" => approve(parsed, env, &home, &place, site, need("the number of the version that waits")?, out, err),
        other => Err(Failure::usage(format!("deploy-key: there is no {other:?}: create, list, rotate, revoke or approve"))),
    }
}

fn raw(store: &Store, site: &str, now: u64, out: &mut dyn Write) -> Result<i32, Failure> {
    let here = store.site_names().iter().any(|name| name == site);
    let folder = if here { Some(store.site(site)?) } else { None };
    say(out, &owner::raw(folder.as_ref(), now))?;
    Ok(exit::OK)
}

fn read(home: &Home, env: &Env, place: &Where, site: &str) -> Result<Seen, Failure> {
    match place {
        Where::Here(store) => {
            let folder = store.site(site)?;
            if !store.site_names().iter().any(|name| name == site) {
                return Err(Failure::new(exit::REFUSED, "deploy-no-site", format!("this proxy has no site {site}")));
            }
            Ok(Seen { held: list::held(&folder, env.now)?, servers: vec![("this computer".to_string(), Ok(owner::state(&folder, env.now)))], ..Seen::default() })
        }
        Where::Servers(names) => read_servers(home, env, names, site),
    }
}

#[cfg(feature = "install")]
fn read_servers(home: &Home, env: &Env, names: &[String], site: &str) -> Result<Seen, Failure> {
    let read = owner::read(&CliSsh::of(env), home, names, site, env.now)?;
    let state = |holding: &Answer<owner::Holding>| match holding {
        Answer::Done(holding) | Answer::Partly { did: holding, .. } => Ok(if holding.site { holding.state.clone() } else { Value::Null }),
        Answer::Refused(reason) | Answer::Failed(reason) | Answer::NoAnswer { reason, .. } | Answer::NotKnown(reason) | Answer::NotAsked(reason) => Err(reason.text.clone()),
    };
    let servers = read.servers.rows().iter().map(|(name, holding)| (name.clone(), state(holding))).collect();
    Ok(Seen { held: read.held, servers, over: read.over, unknown: read.unknown })
}

#[cfg(not(feature = "install"))]
fn read_servers(_home: &Home, _env: &Env, _names: &[String], _site: &str) -> Result<Seen, Failure> {
    Err(no_ssh())
}

/// A change that was sent.
struct Sent {
    /// The list as it is now.
    keys: Keys,
    /// Which servers have it.
    answers: Answers<()>,
}

impl Sent {
    /// Says that `what` is so on the servers that have the list, and names the others, with `else_there`: what goes on there.
    fn said(&self, out: &mut dyn Write, err: &mut dyn Write, what: &str, else_there: &str) -> Result<(), Failure> {
        outcome::say_troubles(&self.answers, err);
        say(out, &format!("{}\n", outcome::sentence(&self.answers, what, else_there)))
    }
}

/// Makes the next list and gives it to the servers. The rows are noted for a program that calls this one.
fn change(home: &Home, env: &Env, place: &Where, site: &str, change: &Change, err: &mut dyn Write) -> Result<Sent, Failure> {
    let sent = send(home, env, place, site, change, err)?;
    env.heard.note(&sent.answers);
    Ok(sent)
}

fn send(home: &Home, env: &Env, place: &Where, site: &str, change: &Change, err: &mut dyn Write) -> Result<Sent, Failure> {
    match place {
        Where::Here(store) => {
            let keys = home.control_keys(false)?;
            let keys = owner::change_here(store, site, change, &keys.keys, &Limits::default(), env.now, &mut azul_crypto::rng::OsRng)?;
            Ok(Sent { keys, answers: Answers::ask(&["this computer"], |_| Answer::Done(())) })
        }
        Where::Servers(names) => change_servers(home, env, names, site, change, err),
    }
}

#[cfg(feature = "install")]
fn change_servers(home: &Home, env: &Env, names: &[String], site: &str, change: &Change, err: &mut dyn Write) -> Result<Sent, Failure> {
    let report = owner::change(&CliSsh::of(env), home, names, site, change, env.now, &mut azul_crypto::rng::OsRng, err)?;
    Ok(Sent { keys: report.keys, answers: report.answers })
}

#[cfg(not(feature = "install"))]
fn change_servers(_home: &Home, _env: &Env, _names: &[String], _site: &str, _change: &Change, _err: &mut dyn Write) -> Result<Sent, Failure> {
    Err(no_ssh())
}

impl Seen {
    /// How the look ended: whole when every server that has the site showed the newest list, and this computer knows all that the list names. What
    /// a server with an older list lets in is not in it.
    fn end(&self) -> End {
        let newest = self.held.as_ref().map_or(0, |held| held.serial);
        let shows_it = |state: &Value| state.is_null() || state["serial"].as_u64() == Some(newest);
        let whole = self.unknown.is_empty() && self.servers.iter().all(|(_, state)| state.as_ref().is_ok_and(shows_it));
        if whole { End::Done } else { End::NotKnown }
    }

    /// Leaves the keys that the account `by` made.
    fn only_by(&mut self, by: Option<&str>) {
        if let (Some(by), Some(held)) = (by, &mut self.held) {
            held.keys.retain(|key| key.by == by);
        }
    }
}

/// `list --by ID` without a site: the keys that an account made, on every site of the servers.
#[cfg(feature = "install")]
fn everywhere(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    use crate::sitelist::{self, Scope};
    let home = home_of(env)?;
    let by = parsed.value("by").unwrap_or_default();
    let scope = match (parsed.value("proxy"), parsed.value("network"), parsed.value("root")) {
        (Some(name), None, None) => Scope::Proxy(name.to_string()),
        (None, Some(name), None) => Scope::Network(name.to_string()),
        (None, None, None) => Scope::All,
        _ => return Err(Failure::usage("deploy-key list --by: give --proxy or --network, or say which --site")),
    };
    let listing = sitelist::listing(&CliSsh::of(env), &home, &scope, None, env.now)?;
    let mut all = Vec::new();
    let mut whole = listing.proxies.iter().all(|proxy| proxy.sites.is_ok());
    for host in listing.hosts() {
        let names: Vec<String> = listing.proxies.iter().filter(|proxy| proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(|site| site.host == host))).map(|proxy| proxy.proxy.clone()).collect();
        let mut seen = read_servers(&home, env, &names, &host)?;
        whole &= seen.end() == End::Done;
        seen.only_by(Some(by));
        if seen.held.as_ref().is_some_and(|held| !held.keys.is_empty()) {
            all.push((host, seen));
        }
    }
    if parsed.has("json") {
        let sites: Vec<Value> = all.iter().map(|(host, seen)| json!({"site": host, "keys": shown(host, seen, env.now)["keys"]})).collect();
        say(out, &format!("{}\n", serde_json::to_string_pretty(&json!({"by": by, "sites": sites, "whole": whole})).unwrap_or_default()))?;
    } else if all.is_empty() {
        say(out, &format!("{by} made no deploy keys{}\n", if whole { "" } else { " on the servers that answered" }))?;
    } else {
        for (host, seen) in &all {
            say(out, &format!("== {host} ==\n{}", lines(host, seen, env.now)))?;
        }
    }
    Ok(if whole { exit::OK } else { exit::TRY_LATER })
}

#[cfg(not(feature = "install"))]
fn everywhere(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn number(parsed: &Parsed, flag: &str, usual: u64) -> Result<u64, Failure> {
    parsed.value(flag).map_or(Ok(usual), |text| text.parse::<u64>().map_err(|_| Failure::usage(format!("deploy-key create: --{flag} is a number"))))
}

#[allow(clippy::too_many_arguments)]
fn create(parsed: &Parsed, env: &Env, home: &Home, place: &Where, site: &str, name: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let may = parsed.value("may").ok_or_else(|| Failure::usage("deploy-key create: say what the key may: --may preview (previews only), --may ask (a person lets each version live) or --may live"))?;
    let may = May::from_word(may).ok_or_else(|| Failure::usage(format!("deploy-key create: --may {may:?} is none of preview, ask and live")))?;
    let wish = Wish { name: name.to_string(), may, days: number(parsed, "days", list::DEFAULT_DAYS)?, previews: number(parsed, "previews", list::DEFAULT_PREVIEWS)?, mb_day: number(parsed, "mb-day", list::DEFAULT_MB_DAY)?, by: parsed.value("by").unwrap_or_default().to_string() };
    let new = owner::new_key(site, wish, &mut azul_crypto::rng::OsRng)?;
    hand_over(parsed, env, home, place, site, name, new, out, err)
}

/// Signs a new key onto the list and gives its secret half to the person: into `--key-file`, or shown once.
#[allow(clippy::too_many_arguments)]
fn hand_over(parsed: &Parsed, env: &Env, home: &Home, place: &Where, site: &str, name: &str, (secret, add): (Secret, Change), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.value("key-file").map(Path::new);
    if site.contains(super::SECRET_WORD) || name.contains(super::SECRET_WORD) {
        return Err(Failure::usage("deploy-key create: that is a deploy key and no name"));
    }
    if let Some(file) = file.filter(|file| file.exists()) {
        return Err(Failure::usage(format!("deploy-key create: {} is there already", file.display())));
    }
    // The file first: a key that is on the servers and in nobody's hands would only have to be stopped again.
    if let Some(file) = file {
        perm::write_file(file, format!("{}\n", *secret.to_text()).as_bytes(), 0o600, true)?;
    }
    let sent = match change(home, env, place, site, &add, err) {
        Ok(sent) => sent,
        Err(failure) => {
            if let Some(file) = file {
                let _ = std::fs::remove_file(file);
            }
            return Err(failure);
        }
    };
    let id = secret.id().map_err(|refusal| Failure::new(exit::FAILED, refusal.code, refusal.text))?;
    let key = sent.keys.key(&id).cloned().ok_or_else(|| Failure::new(exit::FAILED, "deploy-key", "the new key is not on the list"))?;
    let (name, may, until) = (key.name.as_str(), key.may, key.until);
    if parsed.has("json") {
        let key = if file.is_some() { Value::Null } else { Value::String(secret.to_text().to_string()) };
        let mut shown = outcome::to_value(&sent.answers);
        for (field, value) in [("site", json!(site)), ("name", json!(name)), ("id", json!(hex(&id))), ("may", json!(may.word())), ("until", json!(until)), ("key", key)] {
            shown[field] = value;
        }
        say(out, &zeroize::Zeroizing::new(format!("{shown}\n")))?;
        return Ok(sent.answers.end().code());
    }
    let else_there = match add {
        Change::Rotate { .. } => "the old key works there and the new one does not. That ends when the server hears of it from another one",
        Change::Add { .. } | Change::Stop(_) | Change::Yes(_) | Change::Servers => "it does not work there. That ends when the server hears of it from another one",
    };
    sent.said(out, err, &format!("the deploy key {name} of {site} may {} until {}", may.word(), http_date(until)), else_there)?;
    match file {
        Some(file) => say(out, &format!("It is in {}, which only you can read.\n", file.display()))?,
        None => say(out, &zeroize::Zeroizing::new(format!("The key, shown this once:\n{}\n", *secret.to_text())))?,
    }
    say(out, &format!("Next: put it into the secrets of the job as AZPAGES_KEY, and run: azproxy deploy FOLDER --site {site} --key-env AZPAGES_KEY\n"))?;
    Ok(sent.answers.end().code())
}

/// The most new asks of one group that are written out.
const MOST_OF_GROUP: usize = 40;

/// A version that waits, as the computer of the owner sees it: from the ticket that its key signed, and from what the servers say that it asks for.
struct Waiting {
    signed: Signed,
    /// The name of its key on the list of the owner.
    key: String,
    /// The servers that name it.
    on: Vec<String>,
    /// The digest of what it asks for, and what of it is new, a few lines of each group.
    asks: Result<([u8; 32], Vec<String>), String>,
    /// The same lines for all that it asks for.
    all: Vec<String>,
}

/// What of `asks` is new over `approved`: at most [`MOST_OF_GROUP`] lines of each group, so that many small things hide no large one.
fn new_lines(asks: &Asks, approved: &Asks) -> Vec<String> {
    let new = asks.new_over(approved);
    let mut lines = Vec::new();
    for group in Group::ALL {
        let of: Vec<&&azlin_sdt::asks::Ask> = new.iter().filter(|ask| ask.group == group).collect();
        lines.extend(of.iter().take(MOST_OF_GROUP).map(|ask| if group == Group::Closed { format!("no longer {}", written(&ask.to_string())) } else { written(&ask.to_string()) }));
        if of.len() > MOST_OF_GROUP {
            lines.push(format!("and {} more of the kind {}", of.len() - MOST_OF_GROUP, group.word()));
        }
    }
    lines
}

/// The versions that wait on the servers. A ticket that no key of the list signed is left out: a server makes nothing up. What a version asks for,
/// and what the owner let last, is the word of the servers, so it counts only when all that say it say the same.
fn waiting(seen: &Seen) -> Vec<Waiting> {
    let mut found: Vec<(Signed, Vec<(String, Option<String>)>)> = Vec::new();
    let Some(keys) = &seen.held else { return Vec::new() };
    let states = || seen.servers.iter().filter_map(|(server, state)| Some((server, state.as_ref().ok().filter(|state| !state.is_null())?)));
    for (server, state) in states() {
        for one in state.get("waiting").and_then(Value::as_array).into_iter().flatten().take(MOST_WAITING) {
            let Some(signed) = one.get("ticket").and_then(Value::as_str).and_then(|text| ticket::read(text).ok()) else { continue };
            if signed.ticket.site != keys.site || signed.ticket.what != Do::Ask || super::take::key_of(keys, &signed).is_err() || !signed.holds() {
                continue;
            }
            let asks = one.get("asks").and_then(Value::as_str).map(str::to_string);
            match found.iter_mut().find(|(known, _)| known.ticket.build == signed.ticket.build) {
                Some((_, said)) => said.push((server.clone(), asks)),
                None => found.push((signed, vec![(server.clone(), asks)])),
            }
        }
    }
    let mut lets: Vec<Option<&str>> = states().map(|(_, state)| state.get("let").and_then(Value::as_str)).collect();
    lets.sort_unstable();
    lets.dedup();
    let approved = match lets.as_slice() {
        [Some(text)] => Asks::from_text(text).map_err(|_| "a server says something that this program does not read".to_string()),
        [None] | [] => Asks::from_list(Vec::new()).map_err(|error| error.detail),
        _ => Err("the servers do not say the same of the last version that you put there: put one version on all of them first (azproxy deploy)".to_string()),
    };
    let mut waiting: Vec<Waiting> = found
        .into_iter()
        .map(|(signed, said)| {
            let mut texts: Vec<Option<&str>> = said.iter().map(|(_, asks)| asks.as_deref()).collect();
            texts.sort_unstable();
            texts.dedup();
            let asks = match (texts.as_slice(), &approved) {
                (_, Err(why)) => Err(why.clone()),
                ([Some(text)], Ok(approved)) => Asks::from_text(text).map(|asks| (super::take::asks_digest(&asks), new_lines(&asks, approved))).map_err(|_| "a server says something that this program does not read".to_string()),
                ([None], _) => Err("it asks for more than can be shown here: put it live yourself (azproxy deploy)".to_string()),
                _ => Err("the servers do not say the same of what it asks for".to_string()),
            };
            let all = match (texts.as_slice(), Asks::from_list(Vec::new())) {
                ([Some(text)], Ok(nothing)) => Asks::from_text(text).map(|asks| new_lines(&asks, &nothing)).unwrap_or_default(),
                _ => Vec::new(),
            };
            Waiting { all, key: keys.key(&signed.key).map(|key| key.name.clone()).unwrap_or_default(), on: said.into_iter().map(|(server, _)| server).collect(), signed, asks }
        })
        .collect();
    waiting.sort_by_key(|one| one.signed.ticket.version);
    waiting
}

#[allow(clippy::too_many_arguments)]
fn approve(parsed: &Parsed, env: &Env, home: &Home, place: &Where, site: &str, word: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let seen = read(home, env, place, site)?;
    let all = waiting(&seen);
    let named: Vec<&Waiting> = all.iter().filter(|one| one.signed.ticket.version.to_string() == word || (word.len() >= 8 && hex(&one.signed.ticket.build).starts_with(word))).collect();
    let one = match named.as_slice() {
        [one] => *one,
        [] => return Err(Failure::new(exit::REFUSED, "deploy-none-waits", format!("no version {word} of {site} waits for you: azproxy deploy-key list --site {site} names the ones that do"))),
        many => {
            let builds: Vec<String> = many.iter().map(|one| short(&one.signed.ticket.build)).collect();
            return Err(Failure::usage(format!("two versions {word} wait: say which by its build, {}", builds.join(" or "))));
        }
    };
    let version = one.signed.ticket.version;
    // What was shown on another screen: a yes to that is no yes to something else.
    if let (Some(shown), Ok((asks, _))) = (parsed.value("asks"), &one.asks) {
        if hex(asks) != shown {
            return Err(Failure::new(exit::REFUSED, "deploy-changed", format!("what version {version} of {site} asks for is not what was shown: look again (azproxy deploy-key list --site {site})")));
        }
    }
    let (asks, new) = one.asks.as_ref().map_err(|why| Failure::new(exit::REFUSED, "deploy-unsure", format!("version {version} of {site} cannot be let live: {why}")))?;
    say(out, &format!("version {version} of {site}, uploaded with the key {}{}\n", one.key, commit_words(&one.signed)))?;
    let silent = silent(&seen);
    let without: Vec<&str> = seen.servers.iter().filter(|(name, state)| state.as_ref().is_ok_and(|state| !state.is_null()) && !one.on.contains(name)).map(|(name, _)| name.as_str()).collect();
    if !without.is_empty() || !silent.is_empty() {
        say(out, &format!("  what it asks for is the word of {} only: {}\n", one.on.join(", "), [without.iter().map(|name| format!("{name} does not have it yet")).collect::<Vec<_>>(), silent.clone()].concat().join(", ")))?;
    }
    if !silent.is_empty() && !parsed.has("yes") {
        // What the owner let last is the word of the servers too, so what is new over it is no more sure than that: all of it is shown.
        let mut text = "  all that it asks for:\n".to_string();
        for ask in &one.all {
            text.push_str(&format!("    {ask}\n"));
        }
        say(out, &text)?;
        return Err(Failure::new(exit::REFUSED, "deploy-unsure", format!("which of it you let before is the word of {} only. To let it live all the same: azproxy deploy-key approve {word} --site {site} --yes, with the same servers", one.on.join(", "))));
    }
    if !new.is_empty() && !parsed.has("yes") {
        let mut text = "  it asks for something new:\n".to_string();
        for ask in new {
            text.push_str(&format!("    {ask}\n"));
        }
        say(out, &text)?;
        return Err(Failure::new(exit::REFUSED, "deploy-asks-new", format!("to let it live with that: azproxy deploy-key approve {word} --site {site} --yes, with the same servers")));
    }
    let sent = send(home, env, place, site, &Change::Yes(Yes { build: one.signed.ticket.build, asks: *asks }), err)?;
    // A server that has the yes may still find that the version asks for something else, or not have it yet: visitors are asked for, not the list.
    let answers = match place {
        Where::Here(_) => sent.answers,
        Where::Servers(_) => seen_live(env, home, sent.answers, site, version, one.signed.ticket.build),
    };
    env.heard.note(&answers);
    match answers.all_done() {
        Some(_proof) => say(out, &format!("{}\n", outcome::sentence(&answers, &format!("version {version} of {site} is live"), "")))?,
        None => say(out, &crate::shows::words_of(site, &answers))?,
    }
    Ok(answers.end().code())
}

/// Looks until each server that has the yes gives the version to its visitors.
#[cfg(feature = "install")]
fn seen_live(env: &Env, home: &Home, answers: Answers<()>, site: &str, version: u64, build: [u8; 32]) -> Answers<()> {
    let want = crate::shows::Want { host: site, everybody: Some(build), numbers: &[(version, build)], ..crate::shows::Want::default() };
    crate::shows::settle(answers, &want, &env.patience, &mut |names| Ok(crate::sitelist::listing_of(&CliSsh::of(env), home, names, Some(site))))
}

#[cfg(not(feature = "install"))]
fn seen_live(_env: &Env, _home: &Home, answers: Answers<()>, _site: &str, _version: u64, _build: [u8; 32]) -> Answers<()> {
    answers
}

/// The servers that said nothing about the versions that wait: the ones that did not answer, and the ones that this computer cannot ask.
fn silent(seen: &Seen) -> Vec<String> {
    let mute = seen.servers.iter().filter(|(_, state)| state.is_err()).map(|(name, _)| format!("{name} did not answer"));
    mute.chain(seen.unknown.iter().map(|id| format!("this computer does not know the server {}", short_id(id)))).collect()
}

/// The first digits of the id of a server.
fn short_id(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

fn commit_words(signed: &Signed) -> String {
    if signed.ticket.commit.is_empty() { String::new() } else { format!(", commit {}", signed.ticket.commit) }
}

/// The text of a server made safe to show, wherever it stands in `value`.
fn safe(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(written(text)),
        Value::Array(list) => Value::Array(list.iter().map(safe).collect()),
        Value::Object(members) => Value::Object(members.iter().map(|(name, value)| (written(name), safe(value))).collect()),
        other => other.clone(),
    }
}

/// The keys with what the servers know of them, as JSON: for AzWorkspace and for programs.
fn shown(site: &str, seen: &Seen, now: u64) -> Value {
    let keys: Vec<Value> = seen.held.iter().flat_map(|held| &held.keys).map(|key| {
        let last = last_use(seen, &hex(&key.id));
        json!({"id": hex(&key.id), "name": key.name, "may": key.may.word(), "made": key.made, "until": key.until, "ended": key.until <= now, "previews": key.previews, "mb_day": key.mb_day, "by": key.by, "last": last})
    }).collect();
    let waits: Vec<Value> = waiting(seen).into_iter().map(|one| {
        let ticket = &one.signed.ticket;
        let (new, unsure) = match &one.asks {
            Ok((_, new)) => (json!(new), Value::Null),
            Err(why) => (Value::Null, json!(why)),
        };
        json!({"version": ticket.version, "build": hex(&ticket.build), "commit": ticket.commit, "key": one.key, "at": ticket.issued, "on": one.on, "new": new, "all": one.all, "asks": one.asks.as_ref().ok().map(|(asks, _)| hex(asks)), "unsure": unsure})
    }).collect();
    let servers: Vec<Value> = seen.servers.iter().map(|(name, state)| match state {
        Ok(Value::Null) => json!({"proxy": name, "site": false}),
        Ok(state) => {
            // The tickets and the long lists are shown above, in words.
            let part = |name: &str| state.get(name).map_or(Value::Null, safe);
            json!({"proxy": name, "cut": part("cut"), "serial": part("serial"), "live": part("live"), "live_by": part("live_by"), "previews": part("previews"), "uses": part("uses")})
        }
        Err(why) => json!({"proxy": name, "error": written(why)}),
    }).collect();
    let over: Vec<Value> = seen.over.iter().map(|(name, who)| json!({"name": name, "says": who})).collect();
    json!({"site": site, "keys": keys, "waiting": waits, "servers": servers, "over": over, "unknown": seen.unknown})
}

/// The newest use of the key with this id on any of the servers, with the name of that server.
fn last_use(seen: &Seen, id: &str) -> Option<Value> {
    let of = |state: &Value| state.get("uses").and_then(Value::as_array).into_iter().flatten().find(|used| used.get("key").and_then(Value::as_str) == Some(id)).cloned();
    let at = |used: &Value| used.get("at").and_then(Value::as_u64).unwrap_or(0);
    let safe_of = |state: &Value| of(state).map(|used| safe(&used));
    let (server, mut newest) = seen.servers.iter().filter_map(|(name, state)| Some((name, safe_of(state.as_ref().ok()?)?))).max_by_key(|(_, used)| at(used))?;
    newest["proxy"] = Value::String(server.clone());
    Some(newest)
}

fn lines(site: &str, seen: &Seen, now: u64) -> String {
    let mut text = String::new();
    let keys = seen.held.as_ref().map(|held| held.keys.as_slice()).unwrap_or_default();
    if keys.is_empty() {
        text.push_str(&format!("{site} has no deploy keys\n"));
    }
    for key in keys {
        let ends = if key.until <= now { format!("ended {}", http_date(key.until)) } else { format!("until {}", http_date(key.until)) };
        let by = if key.by.is_empty() { "the owner" } else { key.by.as_str() };
        text.push_str(&format!("{}  {}  may {}  {ends}  made by {by}\n", short(&key.id), key.name, key.may.word()));
        if let Some(last) = last_use(seen, &hex(&key.id)) {
            let word = |name: &str| last.get(name).and_then(Value::as_str).filter(|text| !text.is_empty()).map(written);
            let number = |name: &str| last.get(name).and_then(Value::as_u64).unwrap_or(0);
            let commit = word("commit").map_or_else(String::new, |commit| format!(", commit {commit}"));
            let from = word("from").map_or_else(String::new, |from| format!(", from {from}"));
            text.push_str(&format!("              last used {}: version {}{commit}{from}\n", http_date(number("at")), number("version")));
        }
    }
    for one in waiting(seen) {
        let asks = match &one.asks {
            Ok((_, new)) if new.is_empty() => "asks for nothing new".to_string(),
            Ok((_, new)) => format!("asks for something new: {}", new.join(", ")),
            Err(why) => why.clone(),
        };
        text.push_str(&format!("version {} waits for you (build {}, key {}{}): {asks}\n", one.signed.ticket.version, short(&one.signed.ticket.build), one.key, commit_words(&one.signed)));
    }
    for (name, who) in &seen.over {
        text.push_str(&format!("{name}: stopped, says {who}, and a signed list still has it: azproxy deploy-key revoke {name:?} --site {site} signs it off\n"));
    }
    if !seen.unknown.is_empty() {
        let digits: Vec<&str> = seen.unknown.iter().map(|id| short_id(id)).collect();
        text.push_str(&format!("the list names servers that this computer does not know: {}\n", digits.join(", ")));
    }
    // A server with an older list still takes a key that is stopped elsewhere.
    let serial = |state: &Value| state.get("serial").and_then(Value::as_u64).unwrap_or(0);
    let newest = seen.servers.iter().filter_map(|(_, state)| state.as_ref().ok()).map(serial).max().unwrap_or(0);
    for (name, state) in &seen.servers {
        if state.as_ref().is_ok_and(|state| !state.is_null() && state.get("cut").is_none() && serial(state) < newest) {
            text.push_str(&format!("{name}: has an older list of the keys, and goes on with it until it hears from another server of the site\n"));
        }
    }
    for (name, state) in &seen.servers {
        match state {
            Ok(Value::Null) => text.push_str(&format!("{name}: does not have the site\n")),
            Ok(_) => {}
            Err(why) => text.push_str(&format!("{name}: did not answer: {why}\n")),
        }
    }
    text
}

/// Reads the key for an upload: `--key-env NAME`, `--key-file FILE` or `--key-stdin`. `None` when none of them is there.
///
/// # Errors
///
/// A usage failure for more than one, a variable that is not set, or text that is no key. The text is in no message.
pub fn secret_of(parsed: &Parsed, env: &Env) -> Result<Option<Secret>, Failure> {
    let given = ["key-env", "key-file", "key-stdin"].iter().filter(|flag| parsed.has(flag)).count();
    if given == 0 {
        return Ok(None);
    }
    if given > 1 {
        return Err(Failure::usage("deploy: give the deploy key one way: --key-env, --key-file or --key-stdin"));
    }
    // A message about a file or a variable names it: the key itself in its place would be in the log of the job.
    if let Some(flag) = ["key-env", "key-file"].iter().find(|flag| parsed.value(flag).is_some_and(|text| text.contains(super::SECRET_WORD))) {
        return Err(Failure::usage(format!("deploy: --{flag} takes the NAME of a variable or of a file, and this is the key itself. It is in the history of your shell now: stop it (azproxy deploy-key revoke) and make another")));
    }
    let not_text = |_| Failure::usage("deploy: the deploy key is no text");
    let text = zeroize::Zeroizing::new(if let Some(name) = parsed.value("key-env") {
        env.vars.get(name).filter(|text| !text.trim().is_empty()).ok_or_else(|| Failure::usage(format!("deploy: the variable {name} is not set: put the deploy key into the secrets of the job under that name")))?
    } else if let Some(file) = parsed.value("key-file") {
        String::from_utf8(perm::read_capped(Path::new(file), 1024)?).map_err(not_text)?
    } else {
        let input = env.stdin.as_ref().ok_or_else(|| Failure::usage("deploy: --key-stdin needs the key on the standard input"))?;
        String::from_utf8(input.read(1024).map_err(|error| Failure::io("stdin", &error))?).map_err(not_text)?
    });
    Secret::from_text(&text).map(Some).map_err(|refusal| Failure::usage(format!("deploy: {}", refusal.text)))
}

#[cfg(all(test, unix))]
#[path = "command_test.rs"]
mod tests;

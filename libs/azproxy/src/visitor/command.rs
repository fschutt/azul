//! `azproxy access ...`: who may visit a site. On the owner's computer with `--proxy NAME` or `--network NAME`, which reads and writes over
//! ssh ([`super::owner`]), and on the server itself with `--root DIR`. `raw`, `check` and `visitor` are for the owner's computer to call on the server.

use std::{io::Write, path::Path};

use azdrive_cli::tools::exit::{self, Failure};

use super::{access, journal, owner};
#[cfg(not(feature = "install"))]
use crate::cli::no_ssh;
#[cfg(feature = "install")]
use crate::cli::CliSsh;
use crate::{
    args::Parsed,
    cli::{home_of, say, Env},
    home::Home,
    machines, networks,
    outcome::End,
    relay::command::{root_of, said},
    store::Store,
};
#[cfg(feature = "install")]
use crate::outcome::{self, Answer};
#[cfg(feature = "install")]
use azlin_mesh::answer::Cause as _;

/// The first line of what `azproxy access raw` prints; a word follows it: `no-site`, `none`, `damaged`, or `held` with the signed text after it.
pub const RAW_HEADER: &str = "azproxy-access-raw 1";

/// The servers that `azproxy access` changes: the proxy or the network that was named. A server of a network is not changed alone: the others
/// would go on with other settings.
fn access_servers(parsed: &Parsed, home: &Home) -> Result<Vec<String>, Failure> {
    site_servers("access", "the same settings", parsed, home)
}

/// The servers that `azproxy COMMAND` changes for a site, where every server of the site has `what`.
pub(crate) fn site_servers(command: &str, what: &str, parsed: &Parsed, home: &Home) -> Result<Vec<String>, Failure> {
    match (parsed.value("proxy"), parsed.value("network")) {
        (Some(name), None) => {
            if let Some(network) = machines::networks_of(home, name).into_iter().find(|network| home.network(network).is_ok_and(|one| one.members.len() > 1)) {
                return Err(Failure::usage(format!("{command}: {name} is a server of the network {network}, and every server of a site has {what}: say --network {network}")));
            }
            Ok(vec![name.to_string()])
        }
        (None, Some(network)) => Ok(networks::members_of(home, network)?.members),
        _ => Err(Failure::usage(format!("{command}: say where: --proxy NAME, --network NAME, or --root DIR for a proxy on this computer"))),
    }
}

/// Runs `azproxy access`.
///
/// # Errors
///
/// A usage failure for a call that names no site or no server, and the failures of the access settings and of ssh.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let word = parsed.positionals.first().map_or("show", String::as_str);
    let site = parsed.value("site").ok_or_else(|| Failure::usage("access: --site HOST is needed"))?;
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    let here = parsed.value("root").map(|root| std::path::absolute(root).map(Store::new).map_err(|error| Failure::io(root, &error))).transpose()?;
    if here.is_some() && (parsed.value("proxy").is_some() || parsed.value("network").is_some()) {
        return Err(Failure::usage("access: give --proxy, --network or --root, only one of them"));
    }
    let change = match word {
        "show" | "invite" => None,
        "passkeys" => return passkeys(parsed, env, site, None, out),
        "remove" => {
            let member = parsed.value("member").ok_or_else(|| Failure::usage("access remove: --member ID is the person, as azproxy access passkeys lists them"))?;
            return passkeys(parsed, env, site, Some(member), out);
        }
        "raw" => {
            let store = here.ok_or_else(|| Failure::usage("access raw: --root DIR is needed: the owner's computer asks for it on the server"))?;
            let folder = store.site(site)?;
            let here = store.site_names().iter().any(|name| name == site);
            let text = match (here, access::held_text(&folder)) {
                (false, _) => format!("{RAW_HEADER} no-site\n"),
                (true, Ok(None)) => format!("{RAW_HEADER} none\n"),
                // Only what this server has checked itself, by the keys that it trusts or trusted.
                (true, Ok(Some(text))) if access::held(&folder, env.now).is_ok() => format!("{RAW_HEADER} held\n{}", *text),
                (true, _) => format!("{RAW_HEADER} damaged\n"),
            };
            say(out, &zeroize::Zeroizing::new(text))?;
            return Ok(exit::OK);
        }
        "check" if here.is_none() => {
            let home = home_of(env)?;
            return check_on(&home, env, &access_servers(parsed, &home)?, site, out);
        }
        "check" => {
            let store = here.ok_or_else(|| Failure::usage("access check: --root DIR is needed"))?;
            let folder = store.site(site)?;
            let held = access::held(&folder, env.now)?.ok_or_else(|| Failure::new(exit::REFUSED, "access-none", format!("{site} has no access settings")))?;
            let found = owner::check(&folder, &held, env.now);
            for (part, found) in &found {
                let line = if parsed.has("quiet") { owner::check_line(*part, found) } else { found_words(*part, found) };
                say(out, &format!("{line}\n"))?;
            }
            // The owner's computer reads what was found from the lines: the status says that all of it was looked at.
            return Ok(if parsed.has("quiet") { exit::OK } else { found_end(&found).code() });
        }
        "visitor" if here.is_none() => {
            let home = home_of(env)?;
            return Ok(strangers(&home, env, &access_servers(parsed, &home)?, site, out, err)?.code());
        }
        "visitor" => {
            let store = here.ok_or_else(|| Failure::usage("access visitor: --root DIR is needed"))?;
            let at = parsed.value("at").and_then(|at| at.parse().ok()).ok_or_else(|| Failure::usage("access visitor: --at ADDRESS:PORT is where the proxy of this server answers"))?;
            for asked in super::stranger::ask(&store, site, at, env.now)? {
                say(out, &format!("{}\n", asked.line()))?;
            }
            return Ok(exit::OK);
        }
        "set" => {
            let most = access::MAX_BYTES;
            let raw = match (parsed.value("file"), &env.stdin) {
                (Some(path), _) => azdrive_cli::tools::perm::read_capped(Path::new(path), most as u64)?,
                (None, Some(input)) => input.read(most).map_err(|error| Failure::io("stdin", &error))?,
                (None, None) => return Err(Failure::usage("access set: give the settings as JSON on standard input or with --file PATH")),
            };
            let value = serde_json::from_slice(&raw).map_err(|error| Failure::usage(format!("access set: the settings are no JSON: line {}", error.line())))?;
            Some(owner::Change::Settings(value))
        }
        "rotate" => Some(owner::Change::Rotate),
        "sign-out" => Some(owner::Change::SignOutAll),
        other => return Err(Failure::usage(format!("access: there is no {other:?}: show, set, visitor, invite, passkeys, remove, rotate, sign-out or check"))),
    };
    let home = home_of(env)?;
    let trust = match (parsed.has("adopt"), parsed.has("replace")) {
        (true, true) => return Err(Failure::usage("access: --adopt keeps the settings and --replace begins again: give one of them")),
        (_, true) if word != "set" => return Err(Failure::usage("access: --replace goes with set")),
        given => given,
    };
    let mut rng = azul_crypto::rng::OsRng;
    let (held, servers, end) = match (&here, &change) {
        (Some(store), Some(change)) => {
            let keys = home.control_keys(false)?;
            let taken = owner::change_here(store, site, change, &keys.keys, env.now, &mut rng)?;
            say(out, &format!("{}\n", taken.line()))?;
            return Ok(exit::OK);
        }
        (Some(store), None) => (access::held(&store.site(site)?, env.now)?, Vec::new(), End::Done),
        (None, _) => {
            let names = access_servers(parsed, &home)?;
            if let Some(change) = &change {
                let status = access_change(&home, env, &names, site, change, trust, out, err)?;
                #[cfg(feature = "install")]
                crate::cli::site_changed(env, &home, parsed.value("network"), site, &|text| text.closed = super::known::asks_for_sign_in(&home, site), err);
                return Ok(status);
            }
            access_read(&home, env, &names, site, trust)?
        }
    };
    if word == "invite" {
        let held = held.ok_or_else(|| Failure::new(exit::REFUSED, "access-none", format!("{site} has no access settings: every visitor sees it")))?;
        let days = parsed.value("days").map_or(Ok(owner::INVITE_DAYS), |text| text.parse::<u64>().map_err(|_| Failure::usage("access invite: --days is a number")))?;
        say(out, &format!("{}\n", *owner::invite(&held, parsed.value("member"), days, env.now)?))?;
        // A server that did not answer may hold newer settings, whose keys do not know this invitation.
        for row in servers.iter().filter(|row| row.get("error").is_some()) {
            // drop: a reader that went away ends no command that is under way, and the status says it too
            let _ = writeln!(err, "azproxy: {}: {}", row["proxy"].as_str().unwrap_or_default(), row["error"].as_str().unwrap_or_default());
        }
        return Ok(end.code());
    }
    let mut shown = owner::shown(site, held.as_ref(), env.now);
    shown["servers"] = serde_json::Value::Array(servers);
    say(out, &crate::json::pretty(&shown))?;
    Ok(end.code())
}

/// How many passkeys one answer lists.
const MOST_LISTED: usize = 500;

/// `access passkeys` says who has a passkey for the site. With `remove`, a person, every passkey of that person goes and their sessions end.
fn passkeys(parsed: &Parsed, env: &Env, site: &str, remove: Option<&str>, out: &mut dyn Write) -> Result<i32, Failure> {
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        // Every server of the site knows them, so a call for one of several is refused as for the settings.
        access_servers(parsed, &home_of(env)?)?;
        let mut words = vec!["access", if remove.is_some() { "remove" } else { "passkeys" }, "--site", site, "--json"];
        words.extend(remove.into_iter().flat_map(|member| ["--member", member]));
        return crate::relay::remote::run_on(env, &servers, &words, parsed.has("json"), out);
    }
    let done = passkeys_here(parsed, env, site, remove).and_then(|text| {
        say(out, &if parsed.has("json") { crate::json::pretty(&serde_json::json!({ "ok": true, "message": text })) } else { format!("{text}\n") })?;
        Ok(exit::OK)
    });
    said(parsed, out, done)
}

fn passkeys_here(parsed: &Parsed, env: &Env, site: &str, remove: Option<&str>) -> Result<String, Failure> {
    let folder = Store::new(root_of(parsed, "access")?).site(site)?;
    if !folder.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("{site} is not a site of this server")));
    }
    let held = access::held(&folder, env.now)?;
    let team = held.as_ref().map_or(&[][..], |held| held.settings.team.as_slice());
    if let Some(name) = remove {
        let person = team.iter().find(|person| person.id == name || person.email == name.to_ascii_lowercase()).map_or(name, |person| person.id.as_str());
        let went = journal::update(&folder, |journal| journal.remove_person(person, env.now))?.0.map_err(|code| Failure::new(exit::REFUSED, code, format!("nothing was removed: {person:?} is no id of a person, or the list of removed passkeys is full")))?;
        return Ok(match went {
            0 => format!("{person} has no passkey here; every session of theirs has ended"),
            1 => format!("1 passkey of {person} is removed, and every session of theirs has ended"),
            more => format!("{more} passkeys of {person} are removed, and every session of theirs has ended"),
        });
    }
    let journal = journal::load(&folder)?;
    let mut all: Vec<_> = journal.passkeys().map(|(_, key)| key).collect();
    all.sort_by(|a, b| (&a.subject, a.made).cmp(&(&b.subject, b.made)));
    let mut lines = vec![if all.is_empty() { "nobody has a passkey".to_string() } else { format!("passkeys: {}", all.len()) }];
    lines.extend(all.iter().take(MOST_LISTED).map(|key| {
        let who = team.iter().find(|person| person.id == key.subject).map_or_else(String::new, |person| format!(" ({})", person.email));
        format!("{}{who}: {}, since {}", key.subject, if key.name.is_empty() { "no name" } else { &key.name }, crate::http::http_date(key.made))
    }));
    if all.len() > MOST_LISTED {
        lines.push(format!("and {} more", all.len() - MOST_LISTED));
    }
    Ok(lines.join("\n"))
}

/// How it stands with a part of the settings, for a person.
fn found_words(part: owner::Part, found: &owner::Found) -> String {
    match found {
        owner::Found::Works => format!("{}: ok", part.word()),
        owner::Found::Fails(why) => format!("{}: {why}", part.word()),
    }
}

/// A part that does not work is not done, and all of them were looked at.
fn found_end(found: &[(owner::Part, owner::Found)]) -> End {
    found.iter().fold(End::Done, |end, (_, found)| {
        end.and(match found {
            owner::Found::Works => End::Done,
            owner::Found::Fails(_) => End::NotDone,
        })
    })
}

/// The newest settings of the servers, what each of them said, and whether all of them said it.
type AccessRead = (Option<access::Access>, Vec<serde_json::Value>, End);

/// `--adopt` and `--replace`.
#[cfg(feature = "install")]
fn trust_of((adopt, replace): (bool, bool)) -> owner::Trust {
    match (adopt, replace) {
        (_, true) => owner::Trust::Nothing,
        (true, _) => owner::Trust::Earlier,
        _ => owner::Trust::Own,
    }
}

#[cfg(feature = "install")]
fn access_read(home: &Home, env: &Env, names: &[String], site: &str, trust: (bool, bool)) -> Result<AccessRead, Failure> {
    let read = owner::read(&CliSsh::of(env), home, names, site, trust_of(trust), env.now)?;
    let mut servers: Vec<serde_json::Value> = read
        .servers
        .rows()
        .iter()
        .map(|(name, answer)| match answer {
            Answer::Done(holding) | Answer::Partly { did: holding, .. } if !holding.site => serde_json::json!({"proxy": name, "state": answer.word(), "site": false}),
            Answer::Done(holding) | Answer::Partly { did: holding, .. } => serde_json::json!({"proxy": name, "state": answer.word(), "serial": holding.serial, "digest": holding.digest}),
            Answer::Refused(reason) | Answer::Failed(reason) | Answer::NoAnswer { reason, .. } | Answer::NotKnown(reason) | Answer::NotAsked(reason) => serde_json::json!({"proxy": name, "state": answer.word(), "why": reason.why.word(), "error": reason.text}),
        })
        .collect();
    servers.extend(read.unknown.iter().map(|id| {
        use azlin_mesh::answer::Cause as _;
        serde_json::json!({"proxy": id.get(..12).unwrap_or(id), "state": "not-known", "why": outcome::Cause::Stranger.word(), "error": "the settings name this server and this computer does not know it"})
    }));
    let end = if read.unknown.is_empty() { read.servers.end() } else { read.servers.end().and(End::NotKnown) };
    Ok((read.held, servers, end))
}

#[cfg(not(feature = "install"))]
fn access_read(_home: &Home, _env: &Env, _names: &[String], _site: &str, _trust: (bool, bool)) -> Result<AccessRead, Failure> {
    Err(no_ssh())
}

#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn access_change(home: &Home, env: &Env, names: &[String], site: &str, change: &owner::Change, trust: (bool, bool), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let report = owner::change(&CliSsh::of(env), home, names, site, change, trust_of(trust), env.now, &mut azul_crypto::rng::OsRng, err)?;
    env.heard.note(&report.answers);
    outcome::say_troubles(&report.answers, err);
    say(out, &format!("access of {site}: mode {}, serial {}: {}\n", report.access.settings.mode.word(), report.access.serial, outcome::summary(&report.answers, "servers took it")))?;
    if !report.left.is_empty() {
        // A sign-out makes the keys new, so what is left to change is not in the file.
        let first = match change {
            owner::Change::SignOutAll => "",
            owner::Change::Settings(_) | owner::Change::Rotate => "run azproxy access sign-out, and ",
        };
        // drop: a reader that went away ends no command that is under way
        let _ = writeln!(err, "azproxy: {} server{} had the settings before and gets no new ones: {first}change the client secret of the identity provider and the password of the mail server", report.left.len(), if report.left.len() == 1 { "" } else { "s" });
    }
    // Who may sign in is what the owner wrote. What everybody else gets, only the servers know.
    let seen = match change {
        owner::Change::Settings(_) => {
            let took: Vec<String> = report.answers.split().done.iter().map(|(name, _)| (*name).to_string()).collect();
            strangers(home, env, &took, site, out, err)?
        }
        owner::Change::Rotate | owner::Change::SignOutAll => End::Done,
    };
    Ok(report.answers.end().and(seen).code())
}

/// Says of each server what a visitor gets who has not signed in. A path that asks for a sign-in and is open is not done, and it is said in red.
#[cfg(feature = "install")]
fn strangers(home: &Home, env: &Env, names: &[String], site: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<End, Failure> {
    let answers = owner::strangers_on(&CliSsh::of(env), home, names, site)?;
    let mut end = answers.end();
    let is_open = answers.rows().iter().any(|(_, answer)| matches!(answer, Answer::Done(asked) | Answer::Partly { did: asked, .. } if asked.iter().any(super::stranger::Asked::is_open)));
    for (name, answer) in answers.rows() {
        match answer {
            Answer::Done(asked) | Answer::Partly { did: asked, .. } => {
                for one in asked {
                    // An open path is what the owner has to hear, not that he may try again.
                    if !is_open && matches!(one.gets, super::stranger::Gets::Unsaid(_)) {
                        end = end.and(End::NotKnown);
                    }
                    if one.is_open() {
                        end = end.and(End::NotDone);
                        // drop: a reader that went away ends no command that is under way, and the status says it too
                        let _ = writeln!(err, "{}", env.red(&format!("azproxy: {name}: {}", one.words())));
                    } else {
                        say(out, &format!("{name}: {}\n", one.words()))?;
                    }
                }
            }
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => {}
        }
        if let Some(trouble) = answer.trouble() {
            // drop: as above
            let _ = writeln!(err, "azproxy: {name}: what a visitor gets who has not signed in is not known: {trouble}");
        }
    }
    Ok(end)
}

#[cfg(not(feature = "install"))]
fn strangers(_home: &Home, _env: &Env, _names: &[String], _site: &str, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<End, Failure> {
    Err(no_ssh())
}

#[cfg(not(feature = "install"))]
#[allow(clippy::too_many_arguments)]
fn access_change(_home: &Home, _env: &Env, _names: &[String], _site: &str, _change: &owner::Change, _trust: (bool, bool), _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// `check` on each server.
#[cfg(feature = "install")]
fn check_on(home: &Home, env: &Env, names: &[String], site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let answers = owner::check_on(&CliSsh::of(env), home, names, site)?;
    let mut end = answers.end();
    for (name, answer) in answers.rows() {
        match answer {
            Answer::Done(found) | Answer::Partly { did: found, .. } => {
                for (part, found) in found {
                    say(out, &format!("{name}: {}\n", found_words(*part, found)))?;
                }
                end = end.and(found_end(found));
            }
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => {}
        }
        if let Some(trouble) = answer.trouble() {
            say(out, &format!("{name}: {trouble}\n"))?;
        }
    }
    Ok(end.code())
}

#[cfg(not(feature = "install"))]
fn check_on(_home: &Home, _env: &Env, _names: &[String], _site: &str, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;

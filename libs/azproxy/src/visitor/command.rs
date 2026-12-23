//! `azproxy access ...`: who may visit a site. On the owner's computer with `--proxy NAME` or `--network NAME`, which reads and writes over
//! ssh ([`super::owner`]), and on the server itself with `--root DIR`. `raw` and `check` are for the owner's computer to call on the server.

use std::{io::Write, path::Path};

use azdrive_cli::tools::exit::{self, Failure};

use super::{access, owner};
#[cfg(not(feature = "install"))]
use crate::cli::no_ssh;
#[cfg(feature = "install")]
use crate::cli::CliSsh;
use crate::{
    args::Parsed,
    cli::{home_of, say, Env},
    home::Home,
    machines, networks,
    store::Store,
};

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
            for (name, result) in &found {
                say(out, &format!("{name}: {}\n", result.as_ref().map_or_else(String::as_str, |()| "ok")))?;
            }
            return Ok(if parsed.has("quiet") || found.iter().all(|(_, result)| result.is_ok()) { exit::OK } else { exit::REFUSED });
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
        other => return Err(Failure::usage(format!("access: there is no {other:?}: show, set, invite, rotate, sign-out or check"))),
    };
    let home = home_of(env)?;
    let trust = match (parsed.has("adopt"), parsed.has("replace")) {
        (true, true) => return Err(Failure::usage("access: --adopt keeps the settings and --replace begins again: give one of them")),
        (_, true) if word != "set" => return Err(Failure::usage("access: --replace goes with set")),
        given => given,
    };
    let mut rng = azul_crypto::rng::OsRng;
    let (held, mut servers) = match (&here, &change) {
        (Some(store), Some(change)) => {
            let keys = home.control_keys(false)?;
            let taken = owner::change_here(store, site, change, &keys.keys, env.now, &mut rng)?;
            say(out, &format!("{}\n", taken.line()))?;
            return Ok(exit::OK);
        }
        (Some(store), None) => (access::held(&store.site(site)?, env.now)?, Vec::<serde_json::Value>::new()),
        (None, _) => {
            let names = access_servers(parsed, &home)?;
            if let Some(change) = &change {
                let status = access_change(&home, env, &names, site, change, trust, out, err)?;
                #[cfg(feature = "install")]
                crate::cli::site_changed(env, &home, parsed.value("network"), site, &|text| text.closed = owner::asks_for_sign_in(&home, site), err);
                return Ok(status);
            }
            access_read(&home, env, &names, site, trust)?
        }
    };
    if word == "invite" {
        let held = held.ok_or_else(|| Failure::new(exit::REFUSED, "access-none", format!("{site} has no access settings: every visitor sees it")))?;
        let days = parsed.value("days").map_or(Ok(owner::INVITE_DAYS), |text| text.parse::<u64>().map_err(|_| Failure::usage("access invite: --days is a number")))?;
        say(out, &format!("{}\n", *owner::invite(&held, parsed.value("member"), days, env.now)?))?;
        return Ok(exit::OK);
    }
    let mut shown = owner::shown(site, held.as_ref(), env.now);
    shown["servers"] = serde_json::Value::Array(servers.drain(..).collect());
    say(out, &format!("{}\n", serde_json::to_string_pretty(&shown).unwrap_or_default()))?;
    Ok(exit::OK)
}

/// The newest settings of the servers, and what each of them said.
type AccessRead = (Option<access::Access>, Vec<serde_json::Value>);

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
    let servers = read
        .servers
        .into_iter()
        .map(|(name, holding)| match holding {
            Ok(holding) if !holding.site => serde_json::json!({"proxy": name, "site": false}),
            Ok(holding) => serde_json::json!({"proxy": name, "serial": holding.serial, "digest": holding.digest}),
            Err(why) => serde_json::json!({"proxy": name, "error": why}),
        })
        .collect();
    Ok((read.held, servers))
}

#[cfg(not(feature = "install"))]
fn access_read(_home: &Home, _env: &Env, _names: &[String], _site: &str, _trust: (bool, bool)) -> Result<AccessRead, Failure> {
    Err(no_ssh())
}

#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn access_change(home: &Home, env: &Env, names: &[String], site: &str, change: &owner::Change, trust: (bool, bool), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let report = owner::change(&CliSsh::of(env), home, names, site, change, trust_of(trust), env.now, &mut azul_crypto::rng::OsRng, err)?;
    say(out, &format!("access of {site}: mode {}, serial {}, on {}\n", report.access.settings.mode.word(), report.access.serial, report.given.join(", ")))?;
    for (name, why) in &report.failed {
        let _ = writeln!(err, "azproxy: {name} did not take it: {why}");
    }
    if !report.left.is_empty() {
        let _ = writeln!(err, "azproxy: {} server{} had the settings before and knows the keys still: run azproxy access sign-out, and change the client secret of the identity provider and the password of the mail server", report.left.len(), if report.left.len() == 1 { "" } else { "s" });
    }
    Ok(if report.failed.is_empty() { exit::OK } else { exit::TRY_LATER })
}

#[cfg(not(feature = "install"))]
#[allow(clippy::too_many_arguments)]
fn access_change(_home: &Home, _env: &Env, _names: &[String], _site: &str, _change: &owner::Change, _trust: (bool, bool), _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// `check` on each server.
#[cfg(feature = "install")]
fn check_on(home: &Home, env: &Env, names: &[String], site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let mut good = true;
    for (name, said) in owner::check_on(&CliSsh::of(env), home, names, site)? {
        let lines = said.unwrap_or_else(|why| vec![format!("no answer: {why}")]);
        good &= lines.iter().all(|line| line.ends_with(": ok"));
        for line in lines {
            say(out, &format!("{name}: {line}\n"))?;
        }
    }
    Ok(if good { exit::OK } else { exit::REFUSED })
}

#[cfg(not(feature = "install"))]
fn check_on(_home: &Home, _env: &Env, _names: &[String], _site: &str, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;

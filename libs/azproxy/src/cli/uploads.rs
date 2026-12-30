//! What a server has of a site from the network before, and what the owner says about it: `azproxy site uploads HOST --from-before | --empty`, the question of a
//! deploy, and `azproxy site remove HOST --from-before`.
//!
//! The question comes before anything is sent. A server that took the new version first would start its app with a new key, and could then read nothing that the app
//! had encrypted. Without a terminal the command stops and names both answers; it never chooses.
//!
//! In a network the answer is a part of the signed text of the site ([`crate::netsite::Start`]), so each server knows it before the first version comes. A server
//! alone writes it down for itself ([`served::note_start`]).

use std::{io::Write, path::Path};

use serde_json::json;

use azdrive_cli::tools::exit::{self, Failure};

use super::{host_of_site, say, scope_words, Env};
use crate::{
    args::Parsed,
    changes::{self, Change},
    former::{Answer, Former},
    netsite,
    sitelist::Listing,
    store::{
        served::{self, Served, Start},
        Store,
    },
};

/// What the flags of a command say, before the person is asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Said {
    pub answer: Option<Answer>,
    /// The server whose files are taken, when more than one has some.
    pub server: Option<String>,
}

impl Said {
    pub(super) fn of(command: &str, parsed: &Parsed) -> Result<Said, Failure> {
        let answer = match (parsed.has("from-before"), parsed.has("empty")) {
            (true, true) => return Err(Failure::usage(format!("{command}: give --from-before or --empty, not both"))),
            (true, false) => Some(Answer::FromBefore),
            (false, true) => Some(Answer::Empty),
            (false, false) => None,
        };
        let server = parsed.value("runs-on").map(str::to_string);
        if server.is_some() && answer != Some(Answer::FromBefore) {
            return Err(Failure::usage(format!("{command}: --runs-on names the server whose files are taken over, so it goes with --from-before")));
        }
        Ok(Said { answer, server })
    }
}

/// The word of the owner about the files and the secrets from before.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Chosen {
    Empty,
    /// The site takes over what this server has.
    FromBefore(String),
}

/// What is to be done before a version of the site is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Word {
    pub chosen: Chosen,
    /// The servers that wait for it.
    pub waiting: Vec<String>,
}

/// The servers whose copies from before wait for the word of the owner.
fn that_ask<'a>(listing: &'a Listing, host: &str) -> Vec<(&'a str, &'a Former)> {
    listing.formers().into_iter().filter(|(_, former)| former.host == host && former.asks).collect()
}

/// The server whose files the site takes over: the one that ran the app with its files. A server that has the secrets alone comes after it: in the network before
/// all servers had the same ones.
fn source(asking: &[(&str, &Former)], host: &str, named: Option<&str>) -> Result<String, Failure> {
    if let Some(named) = named {
        return asking.iter().find(|(name, _)| *name == named).map(|(name, _)| (*name).to_string()).ok_or_else(|| Failure::usage(format!("--runs-on {named}: that server has no files of {host} that wait for an answer. These have some: {}", names(asking))));
    }
    let of = |wanted: &dyn Fn(&Former) -> bool| asking.iter().filter(|(_, former)| wanted(former)).copied().collect::<Vec<_>>();
    let best = [of(&|former| former.files && former.runs), of(&|former| former.files), of(&|_| true)].into_iter().find(|found| !found.is_empty()).unwrap_or_default();
    let Some((first, former)) = best.first() else { return Err(Failure::new(exit::REFUSED, "nothing-from-before", format!("no server has files of {host} from a network before that wait for an answer"))) };
    let is_one = best.len() == 1 || (!former.files && best.iter().all(|(_, other)| other.from.whose() == former.from.whose()));
    if is_one { Ok((*first).to_string()) } else { Err(Failure::new(exit::REFUSED, "which-files", format!("more than one server has files of {host} from the network before: {}. Say whose the site takes over: --from-before --runs-on {first}", names(&best)))) }
}

fn names(asking: &[(&str, &Former)]) -> String {
    asking.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")
}

/// The word that a deploy of `host` needs before it sends something; `None` when no server has something that waits for one. `noted` are the servers that this
/// computer moved with such files. `again` is the command that the person types with one of the two answers.
///
/// # Errors
///
/// A refusal (2, `uploads-ask`) without an answer; (75) for a server that has such files and does not answer.
pub(super) fn decide(listing: &Listing, host: &str, said: &Said, noted: &[String], again: &str, ask: &mut dyn FnMut(&str) -> bool, err: &mut dyn Write) -> Result<Option<Word>, Failure> {
    let asking = that_ask(listing, host);
    let silent = listing.formers_unknown();
    let is_new = !listing.hosts().iter().any(|known| known == host);
    // Of a site that the network has already, a server that is off gets nothing that it could begin with.
    if is_new && said.answer != Some(Answer::Empty) {
        if let Some((name, why)) = silent.iter().find(|(name, _)| noted.iter().any(|noted| noted == name)) {
            return Err(Failure::new(exit::TRY_LATER, "uploads-ask", format!("{name} has files or secrets of {host} from the network before, and it does not say more now ({why}). Nothing was sent. Try again when it answers, or begin without them: {again} --empty")));
        }
        for (name, why) in &silent {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: {name} was not asked whether it has files of {host} from a network before ({why})");
        }
    }
    if asking.is_empty() {
        return Ok(None);
    }
    let waiting: Vec<String> = asking.iter().map(|(name, _)| (*name).to_string()).collect();
    let holds: String = asking.iter().map(|(name, former)| format!("  {name}: {}\n", former.holds())).collect();
    let own: Vec<&str> = listing.proxies.iter().filter(|proxy| !waiting.contains(&proxy.proxy) && proxy.sites.iter().flatten().any(|row| row.host == host && row.live.is_some())).map(|proxy| proxy.proxy.as_str()).collect();
    let chosen = |answer: Answer| match answer {
        Answer::Empty => Ok(Chosen::Empty),
        Answer::FromBefore if !own.is_empty() => Err(Failure::new(exit::REFUSED, "has-its-own-files", format!("{host} is live in this network on {} with files of its own, so it takes none over from the network before. The ones from before stay where they are. To end the copy from before: azproxy site uploads {host} --empty", own.join(", ")))),
        Answer::FromBefore => source(&asking, host, said.server.as_deref()).map(Chosen::FromBefore),
    };
    if let Some(answer) = said.answer {
        return Ok(Some(Word { chosen: chosen(answer)?, waiting }));
    }
    let question = format!("There is something of {host} from the network before:\n{holds}");
    // drop: as above
    let _ = write!(err, "{question}");
    if own.is_empty() && ask(&format!("Does {host} take it over in this network?")) {
        return Ok(Some(Word { chosen: chosen(Answer::FromBefore)?, waiting }));
    }
    if ask(&format!("Does {host} begin without it? The files stay on the servers and are not shown any more.")) {
        return Ok(Some(Word { chosen: Chosen::Empty, waiting }));
    }
    let take = if own.is_empty() { format!("\n  {again} --from-before") } else { String::new() };
    Err(Failure::new(exit::REFUSED, "uploads-ask", format!("say whether {host} takes over what is there from the network before. Nothing was sent, and the copy from before goes on:\n{holds}To take it over, or to begin without it:{take}\n  {again} --empty")))
}

/// What the person has to know when the secrets of an app go on in another network.
pub(super) fn who_knows(listing: &Listing, host: &str, word: &Word) -> String {
    let Chosen::FromBefore(server) = &word.chosen else { return format!("{host}: begins without the files from the network before. They stay on {}\n", word.waiting.join(", ")) };
    let keys: Vec<String> = that_ask(listing, host).into_iter().filter(|(name, _)| name == server).flat_map(|(_, former)| former.keys.clone()).collect();
    let secrets = if keys.is_empty() { String::new() } else { format!(". Its app goes on with {} from there, and the other servers of the network before know {} too", keys.join(", "), if keys.len() == 1 { "it" } else { "them" }) };
    format!("{host}: takes over what {server} has from the network before{secrets}\n")
}

/// `azproxy site uploads HOST --from-before | --empty` in the state folder of a server.
fn note(store: &Store, env: &Env, host: &str, answer: Answer) -> Result<String, Failure> {
    let served = Served::look(store)?;
    let Some(old) = served.before(host)?.filter(|_| store.room_name().is_some()) else {
        return Err(Failure::new(exit::REFUSED, "nothing-from-before", format!("this server has no copy of {host} from a network before that visitors still get")));
    };
    if let Some(signed) = netsite::start_of(store, host)? {
        let same = matches!((&signed, answer), (netsite::Start::Empty, Answer::Empty));
        let is_mine = matches!((&signed, answer), (netsite::Start::FromBefore(server), Answer::FromBefore) if *server == crate::control::proxy_fingerprint(store)?);
        if same || is_mine {
            return Ok(format!("{host}: that is what the owner said already"));
        }
        return Err(Failure::new(exit::REFUSED, "said-in-the-network", format!("the owner said something else about {host} for the whole network. To change it: azproxy site uploads {host} --{} --network NAME", answer.flag())));
    }
    match served::start_of(store, host)? {
        Some(Start::Copying) => return Err(Failure::new(exit::TRY_LATER, "copy-under-way", format!("the files of {host} are being copied now: try again when that is done"))),
        Some(Start::Brought) if answer == Answer::FromBefore => return Ok(format!("{host}: the files from before are here already")),
        Some(Start::FromBefore | Start::NotCopied) if answer == Answer::FromBefore => return Ok(format!("{host}: takes over the files from before")),
        Some(Start::FromBefore | Start::Empty | Start::NotCopied | Start::Brought) | None => {}
    }
    if answer == Answer::FromBefore && !old.has_something_to_take_over()? {
        return Err(Failure::new(exit::REFUSED, "nothing-from-before", format!("the copy of {host} from the network before has no files of visitors and no secrets of its app")));
    }
    served::note_start(store, host, match answer {
        Answer::FromBefore => Start::FromBefore,
        Answer::Empty => Start::Empty,
    })?;
    changes::note_or_say(store.base_root(), env.now, &Change { who: &changes::login(env), what: changes::what::SETTINGS, site: host, name: "uploads", more: answer.flag() });
    Ok(match answer {
        Answer::FromBefore => format!("{host}: takes over the files from before"),
        Answer::Empty => format!("{host}: begins without the files from before"),
    })
}

/// The word of a deploy to the state folder `store`.
pub(super) fn note_here(store: &Store, env: &Env, host: &str, chosen: &Chosen) -> Result<(), Failure> {
    let answer = match chosen {
        Chosen::Empty => Answer::Empty,
        Chosen::FromBefore(_) => Answer::FromBefore,
    };
    note(store, env, host, answer).map(|_line| ())
}

/// The answer of a command in a state folder, as a line or as JSON for the computer of the owner.
fn told(parsed: &Parsed, out: &mut dyn Write, done: Result<String, Failure>) -> Result<i32, Failure> {
    let done = done.and_then(|text| say(out, &if parsed.has("json") { crate::json::pretty(&json!({ "ok": true, "message": text })) } else { format!("{text}\n") }).map(|()| exit::OK));
    crate::relay::command::said(parsed, out, done)
}

/// `azproxy site uploads HOST`: the owner says what happens to the files and the secrets from the network before.
pub(super) fn command(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host] = rest else { return Err(Failure::usage("site uploads: say one site: azproxy site uploads HOST --from-before (or --empty). Try: azproxy help site")) };
    let host = host_of_site("site uploads", host)?;
    let said = Said::of("site uploads", parsed)?;
    let Some(answer) = said.answer else {
        let scope = scope_words(parsed);
        return Err(Failure::usage(format!("site uploads: say what happens to the files of {host} from the network before:\n  azproxy site uploads {host} --from-before{scope}   (the site takes them over)\n  azproxy site uploads {host} --empty{scope}   (it begins without them)")));
    };
    match parsed.value("root") {
        Some(root) => told(parsed, out, Store::open(Path::new(root)).and_then(|store| note(&store, env, host, answer))),
        None => on_servers(parsed, env, host, &said, out, err),
    }
}

/// `azproxy site remove [HOST] --from-before`: ends the copies from the network before, and leaves the site of now as it is. Without a host all of them.
pub(super) fn remove(parsed: &Parsed, env: &Env, rest: &[&str], ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = match rest {
        [] => None,
        [host] => Some(host_of_site("site remove", host)?),
        _ => return Err(Failure::usage("site remove: it takes one host. Try: azproxy help site")),
    };
    if parsed.has("out") || parsed.has("valid-days") || parsed.has("empty") {
        return Err(Failure::usage("site remove: --from-before asks the servers at once, so --out, --valid-days and --empty do not go with it"));
    }
    if let Some(root) = parsed.value("root") {
        let store = Store::open(Path::new(root))?;
        if !parsed.has("yes") {
            let listing = crate::sitelist::list_root(&store, env.now, host)?;
            agreed(&listing, host, ask, err)?;
        }
        return told(parsed, out, crate::control::remove_from_before(&store, host, env.now).map(|gone| if gone.is_empty() { "there is no copy from the network before".to_string() } else { gone.join("\n") }));
    }
    remove_remote(parsed, env, host, ask, out, err)
}

/// Says which copies go and what their visitors get then, and asks.
fn agreed(listing: &Listing, host: Option<&str>, ask: &mut dyn FnMut(&str) -> bool, err: &mut dyn Write) -> Result<(), Failure> {
    let formers: Vec<(&str, &Former)> = listing.formers().into_iter().filter(|(_, former)| host.is_none_or(|host| host == former.host)).collect();
    let mut text = String::new();
    for (name, former) in &formers {
        // Whether visitors who come to another server get the site there.
        let others: Vec<&str> = listing.proxies.iter().filter(|proxy| proxy.proxy != *name && proxy.sites.iter().flatten().any(|row| row.host == former.host && row.live.is_some())).map(|proxy| proxy.proxy.as_str()).collect();
        let then = match (former.answers, others.is_empty()) {
            (true, true) => "nobody else that was asked shows this site, so its visitors get nothing any more".to_string(),
            (true, false) => format!("{} still shows the site", others.join(", ")),
            (false, _) => "visitors do not get this copy any more".to_string(),
        };
        text.push_str(&format!("{name}: the copy of {} from the network before goes. {then}. It holds {}: that stays on the server\n", former.host, former.holds()));
    }
    // drop: a reader that went away ends no command that is under way
    let _ = write!(err, "{text}");
    if formers.is_empty() || ask("Take these copies away?") {
        return Ok(());
    }
    Err(Failure::new(exit::REFUSED, "not-agreed", "site remove: nothing was changed. Without a terminal to ask on: --yes"))
}

#[cfg(feature = "install")]
pub(super) use over_ssh::{give_note, give_signed, noted, start};
#[cfg(feature = "install")]
use over_ssh::remove_remote;
#[cfg(feature = "install")]
use over_ssh::on_servers;

#[cfg(feature = "install")]
mod over_ssh {
    use std::io::Write;

    use azdrive_cli::tools::exit::{self, Failure};
    use azworkspace_core::ssh::SshTransport;

    use super::{agreed, decide, who_knows, Chosen, Said, Word};
    use crate::{
        args::Parsed,
        cli::{home_of, say, scope_words, site_listing, CliSsh, Env},
        former::Answer,
        home::Home,
        netsite,
        outcome::Answers,
        relay::remote,
        serverlist,
    };

    /// The servers of `network` that this computer moved there with files or secrets of `host`.
    pub(in crate::cli) fn noted(home: &Home, network: Option<&str>, host: &str) -> Result<Vec<String>, Failure> {
        network.map_or_else(|| Ok(Vec::new()), |network| serverlist::came_with(home, network, host))
    }

    /// Has the servers write the word down, each for itself.
    pub(in crate::cli) fn give_note(ssh: &dyn SshTransport, home: &Home, host: &str, word: &Word) -> Result<(), Failure> {
        let answers = Answers::ask(&word.waiting, |name| {
            let answer = if matches!(&word.chosen, Chosen::FromBefore(server) if server == name) { Answer::FromBefore } else { Answer::Empty };
            remote::shown(ssh, home, name, &["site", "uploads", host, &format!("--{}", answer.flag()), "--json"])
        });
        match answers.rows().iter().find_map(|(name, answer)| Some(format!("{name}: {}", answer.trouble()?))) {
            Some(why) => Err(Failure::new(exit::TRY_LATER, "uploads-not-told", format!("not every server has the word about the files of {host} from before: {why}. The same command again tells it"))),
            None => Ok(()),
        }
    }

    pub(super) fn on_servers(parsed: &Parsed, env: &Env, host: &str, said: &Said, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let home = home_of(env)?;
        let ssh = CliSsh::of(env);
        let (listing, _, _) = site_listing(parsed, env, Some(host))?;
        let network = parsed.value("network");
        let again = format!("azproxy site uploads {host}{}", scope_words(parsed));
        let Some(word) = decide(&listing, host, said, &noted(&home, network, host)?, &again, &mut |_| false, err)? else {
            return Err(Failure::new(exit::REFUSED, "nothing-from-before", format!("no server that answered has something of {host} from a network before that waits for an answer")));
        };
        let signed = network.map(|network| netsite::last(&home, network, host)).transpose()?.flatten().filter(|site| !site.gone);
        match (network, signed) {
            (Some(network), Some(site)) => {
                let members = crate::networks::members_of(&home, network)?.members;
                let site = netsite::NetworkSite { start: Some(start(&home, &word.chosen)?), ..site };
                give_signed(&ssh, &home, env, &site, &word, &members, err)?;
            }
            (Some(_) | None, _) => give_note(&ssh, &home, host, &word)?,
        }
        say(out, &who_knows(&listing, host, &word))?;
        Ok(exit::OK)
    }

    /// The word as the signed text of a site has it: with the id of the server.
    pub(in crate::cli) fn start(home: &Home, chosen: &Chosen) -> Result<netsite::Start, Failure> {
        Ok(match chosen {
            Chosen::Empty => netsite::Start::Empty,
            Chosen::FromBefore(server) => netsite::Start::FromBefore(crate::records::fingerprint(&home.record(server)?.bridge_public)),
        })
    }

    /// Signs the text of the site with the word in it and gives it to the servers of the network, before any of them gets a version.
    ///
    /// # Errors
    ///
    /// (75, `uploads-not-told`) when a server that waits for the word did not take it.
    pub(in crate::cli) fn give_signed(ssh: &dyn SshTransport, home: &Home, env: &Env, site: &netsite::NetworkSite, word: &Word, members: &[String], err: &mut dyn Write) -> Result<(), Failure> {
        let told = netsite::tell(ssh, home, site, members, env.now, &mut azul_crypto::rng::OsRng, err)?;
        match told.and_then(|told| word.waiting.iter().find(|name| !told.contains(name)).cloned()) {
            Some(name) => Err(Failure::new(exit::TRY_LATER, "uploads-not-told", format!("{name} did not take the word about the files of {} from before, so no version was sent. The same command again tells it", site.host))),
            None => Ok(()),
        }
    }

    pub(in crate::cli) fn remove_remote(parsed: &Parsed, env: &Env, host: Option<&str>, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let Some(to) = remote::servers_of(parsed)? else { return Err(Failure::usage("site remove: --from-before needs the server: --proxy NAME, --network NAME or --root DIR")) };
        if !parsed.has("yes") {
            let (listing, _, _) = site_listing(parsed, env, host)?;
            for (name, why) in listing.formers_unknown() {
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: {name} does not say which copies it has: {why}");
            }
            agreed(&listing, host, ask, err)?;
        }
        let words: Vec<&str> = ["site", "remove"].into_iter().chain(host).chain(["--from-before", "--yes", "--json"]).collect();
        remote::run_on(env, &to, &words, parsed.has("json"), out)
    }
}

#[cfg(not(feature = "install"))]
fn on_servers(_parsed: &Parsed, _env: &Env, _host: &str, _said: &Said, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(super::no_ssh())
}

#[cfg(not(feature = "install"))]
fn remove_remote(_parsed: &Parsed, _env: &Env, _host: Option<&str>, _ask: &mut dyn FnMut(&str) -> bool, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(super::no_ssh())
}

#[cfg(test)]
#[path = "uploads_test.rs"]
mod tests;

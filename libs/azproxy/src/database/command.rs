//! `azproxy database SUB`: a database on the owner's own server. From the owner's computer with `--proxy` (the server of the database) and
//! `--network` (all servers whose site uses it); `here` and `forget` run on a server, with `--root`.

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};

use crate::{
    args::Parsed,
    cli::{say, Env},
    relay::command::{root_of, site_of},
};

/// `azproxy database SUB --site HOST ...`.
///
/// # Errors
///
/// A usage failure (64), a refusal (2) that says what stands in the way, the failure of a step on a server.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let sub = parsed.positionals.first().map_or("", String::as_str);
    if sub == "here" {
        let host = site_of(parsed, "database here")?;
        let root = root_of(parsed, "database here")?;
        say(out, &format!("{}\n", super::here::answer(&root, host)?))?;
        return Ok(exit::OK);
    }
    if sub == "forget" {
        let host = site_of(parsed, "database forget")?;
        let root = root_of(parsed, "database forget")?;
        let from = parsed.value("from");
        if from.is_some_and(|name| !super::valid_backup(name)) {
            return Err(Failure::usage("database forget: --from is the name of a backup"));
        }
        let left = super::copies::forget(&root, host, from).map_err(|why| Failure::new(exit::IO, "io", why))?;
        say(out, &format!("{}\n", serde_json::json!({ "ok": true, "left": left.len(), "newest": left.first().map(|copy| copy.name.as_str()) })))?;
        return Ok(exit::OK);
    }
    #[cfg(feature = "install")]
    return remote::run(sub, parsed, env, out, err);
    #[cfg(not(feature = "install"))]
    {
        let _ = (env, err);
        Err(Failure::usage("database: this program is the one of a server and knows only: database here and database forget, with --site HOST --root DIR"))
    }
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::OsRng;
    use serde_json::{json, Value};

    use super::*;
    use crate::{
        cli::{home_of, CliSsh},
        database::{
            look::{Look, Own},
            owner::{removal_code, Ask, Done, Leave, Owner, Step},
            time_of, CHANGES_ROWS,
        },
    };

    pub(super) fn run(sub: &str, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
        let (ssh, home) = (CliSsh::of(env), home_of(env)?);
        let owner = Owner { ssh: &ssh, home: &home };
        let server = parsed.value("proxy").ok_or_else(|| Failure::usage(format!("database {sub}: say which server has the database: --proxy NAME")))?.to_string();
        let ask = || -> Result<Ask, Failure> { Ok(Ask { site: site_of(parsed, "database")?.to_string(), server: server.clone(), network: parsed.value("network").map(str::to_string) }) };
        let as_json = parsed.has("json");
        let mut on = |step: Step| {
            let _ = writeln!(err, "[{}/{}] {}", step.at, step.of, words(step.word));
        };
        if !CHANGES_ROWS && ["restore", "update", "remove"].contains(&sub) {
            return Err(Failure::new(exit::REFUSED, "database-later", format!("database {sub} comes with the next version of azproxy: this one sets a database up, connects the site and makes backups")));
        }
        match sub {
            "plan" => {
                let plan = owner.plan(&ask()?)?;
                say(out, &if as_json { format!("{}\n", plan.to_json()) } else { plan.to_text() })?;
                if let Some(word) = &plan.blocked {
                    return Err(crate::database::owner::blocked(word, &server));
                }
                Ok(exit::OK)
            }
            "install" => {
                let ask = ask()?;
                let done = owner.set_up(&ask, &mut OsRng, &mut on)?;
                finish(&done, as_json, out, &format!("{} uses a database on {server}", ask.site), "Run the command again when that is mended")
            }
            "status" => {
                let look = owner.look(&server)?;
                say(out, &if as_json { format!("{}\n", status_json(&look)) } else { status_text(&look, &server, env.now) })?;
                Ok(if look.sites.iter().any(|own| !is_backed_up(own, env.now)) { exit::FAILED } else { exit::OK })
            }
            "backups" => {
                let kept = owner.backups(&ask()?)?;
                if as_json {
                    let own: Vec<Value> = kept.own.iter().map(|one| json!({ "name": one.name, "bytes": one.bytes })).collect();
                    let copies: Vec<Value> = kept.copies.iter().map(|(name, bytes)| json!({ "name": name, "bytes": bytes })).collect();
                    let elsewhere: Vec<Value> = kept.elsewhere.iter().map(|one| json!({ "server": one.server, "count": one.count, "newest": one.newest })).collect();
                    say(out, &format!("{}\n", json!({ "backups": own, "copies": copies, "elsewhere": elsewhere })))?;
                } else {
                    let size = crate::sitelist::bytes_text;
                    kept.own.iter().try_for_each(|one| say(out, &format!("{}  {}\n", one.name, size(one.bytes))))?;
                    kept.copies.iter().try_for_each(|(name, bytes)| say(out, &format!("copy:{name}  {}\n", size(*bytes))))?;
                    kept.elsewhere.iter().try_for_each(|one| say(out, &format!("{} holds {} copies, the newest of {}\n", one.server, one.count, time_of(&one.newest))))?;
                }
                Ok(exit::OK)
            }
            "backup" => {
                let name = owner.back_up(&server, &ask()?.site, true)?;
                say(out, &if as_json { format!("{}\n", json!({ "backup": name })) } else { format!("{name} is written, and was read back into an empty server\n") })?;
                Ok(exit::OK)
            }
            "restore" => {
                let ask = ask()?;
                let done = if parsed.has("back") {
                    owner.go_back(&ask, &mut on)?
                } else {
                    let from = parsed.value("from").ok_or_else(|| Failure::usage("database restore: say which backup: --from NAME (azproxy database backups lists them), or --back for the database from before the last restore"))?;
                    let (name, copy) = from.strip_prefix("copy:").map_or((from, false), |name| (name, true));
                    owner.restore(&ask, name, copy, &mut on)?
                };
                let network = ask.network.as_ref().map_or_else(String::new, |name| format!(" --network {name}"));
                // Not this command again: it would begin from the backup once more, without what the missed server wrote since.
                let again = format!("When that is mended, connect it: azproxy database install --site {} --proxy {server}{network}", ask.site);
                finish(&done, as_json, out, &format!("{} is on the restored database. The one from before stays: azproxy database restore --back", ask.site), &again)
            }
            "update" => {
                let (before, now) = owner.update(&server, &mut on)?;
                say(out, &if as_json { format!("{}\n", json!({ "before": before, "version": now })) } else if before == now { format!("{now} is the newest version of this system\n") } else { format!("{before} -> {now}\n") })?;
                Ok(exit::OK)
            }
            "remove" => {
                let leave = match (parsed.has("with-backups"), parsed.has("without-last-backup")) {
                    (true, true) => return Err(Failure::usage("database remove: give --with-backups or --without-last-backup, not both")),
                    (true, false) => Leave::Nothing,
                    (false, true) => Leave::AsTheyAre,
                    (false, false) => Leave::WithLast,
                };
                let ask = ask()?;
                let code = removal_code(&ask, leave);
                if parsed.value("confirm") != Some(code.as_str()) {
                    let backups = match leave {
                        Leave::Nothing => "its backups, also the copies on the other servers",
                        Leave::WithLast => "NOT its backups, which stay on that server, with a last one that is made now and the copies on the others",
                        Leave::AsTheyAre => "NOT its backups, which stay on that server, with the copies on the others. No last one is made: what was written since the last backup is lost",
                    };
                    return Err(Failure::new(exit::REFUSED, "database-confirm", format!("this deletes the database of {} on {server} with all its rows, and {backups}; the site has no database after it. If that is right, run the command again with --confirm {code}", ask.site)));
                }
                let done = owner.remove(&ask, leave, &mut on)?;
                finish(&done, as_json, out, &format!("{} has no database on {server} any more", ask.site), "Run the command again when that is mended")
            }
            other => Err(Failure::usage(format!("database: {other:?} is none of plan, install, status, backup, backups, restore, update and remove"))),
        }
    }

    /// What the command line says while a step runs.
    fn words(word: &str) -> &'static str {
        match word {
            "look" => "looking at the servers",
            "packages" => "installing the packages",
            "database" => "making the database and its user",
            "connect" => "connecting the site",
            "backup" => "making a backup",
            "load" => "loading the backup into a new database",
            "remove" => "removing the database",
            _ => "checking",
        }
    }

    /// Whether the last backup of a database is a good one of the last two days.
    fn is_backed_up(own: &Own, now: u64) -> bool {
        own.last.as_ref().is_some_and(|last| last.ok && now.saturating_sub(last.at) <= 2 * 86_400)
    }

    fn finish(done: &Done, as_json: bool, out: &mut dyn Write, line: &str, again: &str) -> Result<i32, Failure> {
        if as_json {
            let missed: Vec<Value> = done.missed.iter().map(|(server, why)| json!({ "server": server, "error": why })).collect();
            say(out, &format!("{}\n", json!({ "servers": done.servers, "missed": missed, "version": done.version, "backup": done.backup, "unsaved": done.unsaved, "kept": done.kept, "left": done.left.iter().map(|one| json!({ "server": one.server, "count": one.count, "newest": one.newest })).collect::<Vec<Value>>(), "server_removed": done.server_gone })))?;
        } else {
            say(out, &format!("{line}\n"))?;
            if let Some(kept) = &done.kept {
                say(out, &format!("its backups are in {kept} on that server; the other servers keep their copies\n"))?;
            }
            if let Some(why) = &done.unsaved {
                say(out, &format!("the state from before could not be saved into a backup ({why}); it stays on the server as the database from before\n"))?;
            }
            for one in &done.left {
                say(out, &format!("{} still holds {} copies of an older database of this site, the newest of {}: they may be the last ones, and stay. To delete them, on that server: azproxy database forget --site HOST --root DIR\n", one.server, one.count, time_of(&one.newest)))?;
            }
            for (server, why) in &done.missed {
                say(out, &format!("not on {server}: {why}. {again}\n"))?;
            }
        }
        Ok(if done.missed.is_empty() { exit::OK } else { exit::TRY_LATER })
    }

    fn status_json(look: &Look) -> Value {
        let sites: Vec<Value> = look
            .sites
            .iter()
            .map(|own| {
                let last = own.last.as_ref().map(|last| json!({ "ok": last.ok, "at": last.at, "bytes": last.bytes, "tables": last.tables, "tested": last.tested, "why": last.why }));
                json!({ "site": own.site, "database": own.database, "before": own.before, "used": own.live.is_some(), "kilobytes": own.kilobytes, "tables": own.tables, "backups": own.backups.len(), "last_backup": last })
            })
            .collect();
        json!({ "os": look.os, "version": look.have, "ours": look.ours, "newest": look.candidate, "sites": sites })
    }

    fn status_text(look: &Look, server: &str, now: u64) -> String {
        let mut out = match (&look.have, look.ours) {
            (None, _) => format!("{server} has no database server\n"),
            (Some(have), true) => format!("{server}: {have} ({})\n", look.os),
            (Some(have), false) => format!("{server}: {have} ({}), not set up by azproxy\n", look.os),
        };
        for own in &look.sites {
            let Own { site, database, live, kilobytes, tables, last, backups, .. } = own;
            let database = live.as_ref().unwrap_or(database);
            let size = kilobytes.map_or_else(|| "size not known".to_string(), |size| crate::sitelist::bytes_text(size * 1024));
            let backup = match last {
                None => "no backup yet".to_string(),
                Some(last) if last.ok => format!("{} backups, the last one {} hours ago{}{}", backups.len(), now.saturating_sub(last.at) / 3_600, if last.tested { " was read back" } else { "" }, if is_backed_up(own, now) { "" } else { ": THAT IS TOO LONG AGO" }),
                Some(last) => format!("THE LAST BACKUP FAILED ({}), {} are there", last.why, backups.len()),
            };
            let used = if live.is_some() { "" } else { "  NOT USED: the site is on another database" };
            out.push_str(&format!("  {site}  {database}  {size}, {} tables  {backup}{used}\n", tables.map_or_else(|| "?".to_string(), |tables| tables.to_string())));
        }
        out
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;

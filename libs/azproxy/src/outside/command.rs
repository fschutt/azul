//! `azproxy mail (set | test | status | off) --site HOST`: the mail server through which the app of a site sends its mails. As for the
//! database, the command runs on the server itself with `--root DIR`, and from the owner's computer over ssh with `--proxy` or `--network`.
//! The password comes on the standard input and goes on it: it is in no argument list, no environment and no file but the one of the server.

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};
use azul_crypto::rng::{OsRng, Rng};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    held::{self, Held},
    outcome::Outcome,
    settings::{self, MailSettings, Previews, Stand},
};
use crate::{
    args::Parsed,
    changes::{self, Change},
    cli::{say, Env},
    lock::{self, Thing},
    outcome::{self as rows, Cause, Left, Reason},
    relay::{
        audit,
        command::{answer_text, root_of, said, secret_input, site_of},
    },
    store::Store,
    visitor::{
        access::mail_address,
        letter::{self, Letter},
        mail::Handing,
        mail_tls,
    },
};

/// The mails that `status` shows, and the most of them.
const LAST: usize = 20;
const MOST_LAST: usize = 500;

/// What the command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Set,
    Test,
    Status,
    Off,
}

impl Verb {
    const ALL: [Verb; 4] = [Verb::Set, Verb::Test, Verb::Status, Verb::Off];

    const fn word(self) -> &'static str {
        match self {
            Verb::Set => "set",
            Verb::Test => "test",
            Verb::Status => "status",
            Verb::Off => "off",
        }
    }
}

/// Runs the command, here with `--root DIR` or on the servers that are named.
///
/// # Errors
///
/// A usage failure (64), a refusal for settings that cannot be right, the failures of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "mail")?;
    let named = match parsed.positionals.as_slice() {
        [word] => Verb::ALL.into_iter().find(|verb| verb.word() == word),
        _ => None,
    };
    let Some(verb) = named else { return Err(Failure::usage("mail: say set, test, status or off")) };
    let words = words_of(parsed, verb, host)?;
    // A user on the command line has a password, unless the one that is kept is meant.
    let password = if verb == Verb::Set && parsed.has("user") && !parsed.has("keep-password") { Some(secret_input(parsed, env, "mail set")?) } else { None };
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        return crate::relay::remote::run_with(env, &servers, &words, password.as_ref().map(|password| password.as_slice()), parsed.has("json"), out);
    }
    let _ = words;
    let done = here(parsed, env, host, verb, password, out);
    said(parsed, out, done)
}

/// The command on the server itself.
fn here(parsed: &Parsed, env: &Env, host: &str, verb: Verb, password: Option<Zeroizing<Vec<u8>>>, out: &mut dyn Write) -> Result<i32, Failure> {
    let proxy = Store::open(&root_of(parsed, "mail")?)?;
    let site = proxy.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("this proxy has no site {host}")));
    }
    let root = proxy.base_root();
    let note = |name: &str, more: &str| changes::note_or_say(root, env.now, &Change { who: &changes::login(env), what: changes::what::MAIL, site: host, name, more });
    // Two commands at once, each with one new value: the second one reads what the first one wrote.
    let turn = || lock::turn(site.root(), Thing::MailServer, lock::OWN_NAME, lock::WAIT);
    let answer = match verb {
        Verb::Set => {
            let _turn = turn()?;
            let password = password.map(|bytes| String::from_utf8(bytes.to_vec()).map(Zeroizing::new)).transpose().map_err(|_| Failure::usage("mail set: the password has to be text"))?;
            let settings = changed(parsed, password.as_ref().map(|text| text.as_str()), &settings::stand(&proxy, host))?;
            settings::keep(&proxy, host, &settings)?;
            note(&settings.server.host, of_previews(settings.previews));
            json!({ "ok": true, "message": format!("{host} sends its mails through {} as {}; {}", settings.server.host, settings.server.from, of_previews(settings.previews)) })
        }
        Verb::Off => {
            let _turn = turn()?;
            settings::forget(&proxy, host)?;
            note("off", "");
            json!({ "ok": true, "message": format!("{host} has no mail server") })
        }
        Verb::Test => {
            let to = parsed.value("to").ok_or_else(|| Failure::usage("mail test: say who gets it: --to ADDRESS"))?;
            tested(&test(&settings::stand(&proxy, host), host, to, env.now)?)
        }
        Verb::Status => status(&site, &settings::stand(&proxy, host), host, limit_of(parsed)?, env.now)?,
    };
    say(out, &if parsed.has("json") { crate::json::pretty(&answer) } else { answer_text(&answer) })?;
    Ok(rows::of_value(answer).end().code())
}

/// The answer of a server for a test mail. One that was not sent, or of which nobody knows it, stands in `"left"`, so it reaches the exit status.
fn tested(outcome: &Outcome) -> Value {
    let (word, detail) = (outcome.kind().word(), outcome.detail());
    let words = if detail.is_empty() { word.to_string() } else { format!("{word}: {detail}") };
    let reason = Reason::new(Cause::of_code(word), words.clone());
    let left = match outcome {
        Outcome::Sent { .. } => return json!({ "ok": true, "outcome": outcome.to_json(), "message": words }),
        Outcome::Unknown { .. } => Left::Open(reason),
        Outcome::Held { .. } | Outcome::Changing | Outcome::Refused(_) | Outcome::NotSetUp | Outcome::Unreadable { .. } | Outcome::LimitReached(_) | Outcome::Away { .. } | Outcome::GivenUp => Left::Undone(reason),
    };
    json!({ "ok": true, "outcome": outcome.to_json(), "message": "the test mail", "left": [rows::left_to_value(&left)] })
}

fn limit_of(parsed: &Parsed) -> Result<usize, Failure> {
    match parsed.value("limit") {
        None => Ok(LAST),
        Some(text) => text.parse::<usize>().ok().filter(|limit| (1..=MOST_LAST).contains(limit)).ok_or_else(|| Failure::usage(format!("mail status: --limit is from 1 to {MOST_LAST}"))),
    }
}

/// The words of the command for a server. The flags that belong to another one of the four commands are refused.
fn words_of(parsed: &Parsed, verb: Verb, host: &str) -> Result<Vec<String>, Failure> {
    let word = verb.word();
    let mut words = vec!["mail".to_string(), word.to_string(), "--site".to_string(), host.to_string(), "--json".to_string()];
    for (flag, of) in [("host", Verb::Set), ("port", Verb::Set), ("user", Verb::Set), ("from", Verb::Set), ("per-hour", Verb::Set), ("previews", Verb::Set), ("to", Verb::Test), ("limit", Verb::Status)] {
        let Some(value) = parsed.value(flag) else { continue };
        if of != verb {
            return Err(Failure::usage(format!("mail {word}: --{flag} belongs to mail {}", of.word())));
        }
        // One word: a value that begins with a dash is a value on the server, too.
        words.push(format!("--{flag}={value}"));
    }
    for flag in ["keep-password", "no-login", "file"] {
        if !parsed.has(flag) {
            continue;
        }
        if verb != Verb::Set {
            return Err(Failure::usage(format!("mail {word}: --{flag} belongs to mail set")));
        }
        // The password of a file goes on the standard input.
        if flag != "file" {
            words.push(format!("--{flag}"));
        }
    }
    if parsed.has("no-login") && (parsed.has("user") || parsed.has("keep-password")) {
        return Err(Failure::usage("mail set: give --user or --no-login, not both"));
    }
    Ok(words)
}

/// The settings with what the command says; what it does not say stays.
fn changed(parsed: &Parsed, password: Option<&str>, stand: &Stand) -> Result<MailSettings, Failure> {
    let before = match stand {
        Stand::Set(settings) => Some(settings.as_ref()),
        // Settings that cannot be read are replaced: the owner has to say all of them again.
        Stand::NotSetUp | Stand::Unreadable { .. } => None,
    };
    let old = before.map(|before| &before.server);
    let need = |flag: &str, old: Option<&String>| parsed.value(flag).map(str::to_string).or_else(|| old.cloned()).ok_or_else(|| Failure::usage(format!("mail set: --{flag} is needed for a site without a mail server")));
    let number = |flag: &str| parsed.value(flag).map(|text| text.parse::<u64>().map_err(|_| Failure::usage(format!("mail set: --{flag} is a number")))).transpose();
    let host = need("host", old.map(|old| &old.host))?;
    let from = need("from", old.map(|old| &old.from))?;
    let port = number("port")?.or(old.map(|old| u64::from(old.port))).unwrap_or(587);
    let user = if parsed.has("no-login") { None } else { parsed.value("user").map(str::to_string).or_else(|| old.and_then(|old| old.user.clone())) };
    let secret = match (&user, password) {
        (None, _) => Value::Bool(false),
        (Some(_), Some(password)) => Value::String(password.to_string()),
        (Some(_), None) => Value::Bool(true),
    };
    let per_hour = number("per-hour")?.or(before.map(|before| before.per_hour)).unwrap_or(settings::PER_HOUR);
    let previews = match parsed.value("previews") {
        Some(word) => Previews::of_word(word).ok_or_else(|| Failure::usage("mail set: --previews is hold or send"))?,
        None => before.map(|before| before.previews).unwrap_or_default(),
    };
    let value = json!({ "server": { "host": host, "port": port, "user": user, "password": secret, "from": from }, "per_hour": per_hour, "previews": previews.word() });
    MailSettings::from_json(&value, before).map_err(|why| Failure::new(exit::REFUSED, rows::MAIL_REFUSED, why))
}

/// Sends one mail and says what became of it.
///
/// # Errors
///
/// A usage failure for an address that is none, a failure when the system gives no random bytes.
pub fn test(stand: &Stand, host: &str, to: &str, now: u64) -> Result<Outcome, Failure> {
    if !mail_address(to) {
        return Err(Failure::usage(format!("{to:?} is no mail address")));
    }
    let settings = match stand {
        Stand::Set(settings) => settings,
        Stand::NotSetUp => return Ok(Outcome::NotSetUp),
        Stand::Unreadable { why } => return Ok(Outcome::Unreadable { why: why.clone() }),
    };
    let mut id = [0u8; 16];
    OsRng.fill(&mut id).map_err(|_| Failure::new(exit::FAILED, "mail-test", "the system gives no random bytes"))?;
    let letter = Letter { to: vec![to.to_string()], subject: format!("Test: {host}"), text: Some(format!("Test: {host}\n")), html: None, reply_to: None };
    let text = letter::write(&letter, to, &settings.server.from, host, &azlin_sdt::text::hex(&id), now);
    let sent = Handing::open(&settings.server, &|| mail_tls(&settings.server.host)).and_then(|mut handing| {
        handing.recipient(to)?;
        handing.text()?;
        handing.part(text.as_bytes())?;
        handing.end()
    });
    Ok(sent.map_or_else(Outcome::from, |answer| Outcome::Sent { answer }))
}

/// What becomes of the mails of the previews, in words. The version of a preview that visitors of the site get as well has one app for both.
const fn of_previews(previews: Previews) -> &'static str {
    match previews {
        Previews::Hold => "the mails of a version that only a preview shows go to nobody",
        Previews::Send => "the mails of its previews go out, too",
    }
}

/// How the mail of a site stands, without its password, what became of the last mails, and how many of its previews went to nobody.
fn status(site: &Store, stand: &Stand, host: &str, limit: usize, now: u64) -> Result<Value, Failure> {
    let file = site.mail_log_file();
    let last = if file.is_file() { audit::newest(&file, limit).map_err(|why| Failure::new(exit::FAILED, "mail-log", why))? } else { Vec::new() };
    let rows: Vec<Value> = last.iter().filter(|line| line.alias == "mail").map(|line| json!({ "at": line.ts, "is": line.kind, "to": line.stmt, "recipients": line.count, "refused": line.rows, "words": line.reason })).collect();
    let (settings, words) = match stand {
        Stand::NotSetUp => (Value::Null, format!("{host} has no mail server")),
        Stand::Set(settings) => (settings.to_json(false), format!("{host} sends its mails through {}:{} as {}, to at most {} recipients in one hour on this server; {}", settings.server.host, settings.server.port, settings.server.from, settings.per_hour, of_previews(settings.previews))),
        Stand::Unreadable { why } => (Value::Null, format!("the mail settings of {host} cannot be read: {why}")),
    };
    let lines: Vec<String> = last.iter().filter(|line| line.alias == "mail").map(|line| format!("\n{} {} to {} ({}) {}", crate::http::http_date(line.ts), line.kind, if line.stmt.is_empty() { "nobody" } else { &line.stmt }, line.count, line.reason)).collect();
    // A list that cannot be read is no empty one, and the rest is said all the same.
    let (held, held_lines) = match held::read(site, now) {
        Ok(held) => {
            let lines: Vec<String> = held.iter().map(|one| format!("\nheld {} of the preview of version {}, the last one on {} to {}", if one.mails == 1 { "1 mail".to_string() } else { format!("{} mails", one.mails) }, one.version, crate::http::http_date(one.at), one.to)).collect();
            (Value::Array(held.iter().map(Held::to_json).collect()), lines)
        }
        Err(why) => (Value::Null, vec![format!("\nhow many mails of its previews were held is not known: {}", why.message)]),
    };
    Ok(json!({ "ok": true, "is": stand.is().word(), "settings": settings, "last": rows, "held": held, "message": format!("{words}{}{}", held_lines.concat(), lines.concat()) }))
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;

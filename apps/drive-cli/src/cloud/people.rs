//! `azdrive cloud people` and `azdrive cloud share`: who is in an account on storage servers, and with whom its files are shared.
//!
//! ```text
//! anna$ azdrive cloud people invite --name Bob --out ./for-bob.txt         (a secret line: only Bob gets it)
//! bob$  azdrive cloud people come --invitation ./for-bob.txt --recovery-out ./paper.txt --out ./answer.txt --yes
//! anna$ azdrive cloud people let-in --code-file ./answer.txt               (shows six words; Bob reads his to her)
//! anna$ azdrive cloud people let-in --code-file ./answer.txt --words "tamo rida pelo nuka sibo vera" --out ./welcome.txt
//! bob$  azdrive cloud people come --code-file ./welcome.txt                (Bob is in)
//! anna$ azdrive cloud share Bob --as editor
//! ```
//!
//! A person is named by the name in the list, or by the first digits of her number when two have the same name or somebody has none.

use std::{path::Path, sync::Arc};

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::{
    devices::{
        connect, here, AccountFolder, AnswerSeen, AzlinText, CameIn, Colleague, ColleagueStands, Compared, Decided, Fault, GivenRole, Here, Invitation,
        InvitedAs, Invitee, Later, LaterIs, Name, NameIs, Needs, NotChanged, PersonComing, RightStands, SharedAs, SharedWith, Sooner, ThisDevice,
    },
    state::OutFile,
};
use azlin_seams::{MemberId, SpaceId};
use serde_json::{json, Value};

use super::{
    args::Args,
    servers::{named, same_words, starts, stop, text_in},
    Output,
};
use crate::this_program;

/// So many digits of a number are enough to name somebody.
const DIGITS: usize = 8;

static USAGE: &str = "azdrive cloud people [invite --name NAME [--mail ADDRESS] [--as member|guest] --out FILE | let-in --code-file FILE [--words WORDS] \
                      [--out FILE] | withdraw PERSON --yes | role PERSON owner|admin|member|guest --yes | suspend PERSON --yes | resume PERSON --yes | \
                      remove PERSON --yes | come ...]. Nothing was done";

/// Whether somebody lacks a key now, or has one that he must not have any more. Then the program looks after the keys next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keys {
    AreGood,
    ToLookAfter,
}

/// Everything but [`comes`], which a computer does that is in no account.
pub(super) fn people(device: &ThisDevice, args: &Args) -> Result<(Output, Keys)> {
    let words: Vec<&str> = args.rest().iter().map(String::as_str).collect();
    let keys = match words.as_slice() {
        // Whoever goes on lacks the keys that were made in the meantime.
        ["suspend" | "resume" | "remove", _] => Keys::ToLookAfter,
        _ => Keys::AreGood,
    };
    Ok((does(device, args, &words)?, keys))
}

fn does(device: &ThisDevice, args: &Args, words: &[&str]) -> Result<Output> {
    match words {
        [] => list(device),
        ["invite"] => invite(device, args),
        ["let-in"] => let_in(device, args),
        ["withdraw", said] => {
            let (member, name) = person(device, said)?;
            asked(args, &format!("this ends the invitation of {name}"))?;
            device.take_back(member)?;
            Ok((json!({"ok": true, "member": member.to_string()}), format!("the invitation of {name} is worth nothing any more\n")))
        }
        ["role", said, role] => {
            let role = role_of(role)?;
            let (member, name) = person(device, said)?;
            asked(args, &format!("this changes what {name} may do in the account"))?;
            said_of(member, &name, "has the new role", device.set_person_role(member, role)?)
        }
        ["suspend", said] => {
            let (member, name) = person(device, said)?;
            asked(args, &format!("this locks every device of {name} out until an owner or an administrator runs azdrive cloud people resume"))?;
            said_of(member, &name, "is suspended", device.suspend_person(member)?)
        }
        ["resume", said] => {
            let (member, name) = person(device, said)?;
            asked(args, &format!("this lets {name} go on with the devices, groups and rights of before"))?;
            said_of(member, &name, "is no longer suspended", device.resume_person(member)?)
        }
        ["remove", said] => {
            let (member, name) = person(device, said)?;
            asked(args, &format!("this takes {name} and every device of {name} out of the account"))?;
            said_of(member, &name, "is out of the account", device.remove_person(member)?)
        }
        _ => bail!(USAGE),
    }
}

/// Whether the command is for somebody who is in no account yet.
pub(super) fn is_for_a_newcomer(args: &Args) -> bool {
    args.rest().first().is_some_and(|word| word == "come")
}

fn asked(args: &Args, says: &str) -> Result<()> {
    if args.on("--yes") {
        Ok(())
    } else {
        bail!("{says}. Nothing was done; with --yes it is")
    }
}

fn list(device: &ThisDevice) -> Result<Output> {
    let people = device.people()?;
    let mut text = String::new();
    let rows: Vec<Value> = people
        .iter()
        .map(|row| {
            let (stands, says) = match row.stands {
                ColleagueStands::Invited { .. } => ("invited", ", invited and not here yet"),
                ColleagueStands::In => ("in", ""),
                ColleagueStands::Suspended => ("suspended", ", suspended"),
            };
            let me = if row.is_me { ", you" } else { "" };
            let (later, says_later): (Vec<Value>, Vec<String>) = row.later.iter().map(comes_later).unzip();
            text.push_str(&format!("{} ({}), {}{me}{says}{}\n", name_of(row), row.member, row.role, says_later.concat()));
            json!({
                "member": row.member.to_string(),
                "name": row.name.as_ref().map(Name::as_str),
                "role": row.role.to_string(),
                "stands": stands,
                "is_me": row.is_me,
                "later": later,
            })
        })
        .collect();
    Ok((json!({"ok": true, "people": rows}), text))
}

/// An order that waits, for example `; from 2027-01-02T09:00:00Z on: out of the account`.
fn comes_later(later: &Later) -> (Value, String) {
    let from = azul_storage::time::iso8601(later.from.as_secs());
    let (is, role, says) = match later.is {
        LaterIs::Role(role) => ("role", Some(role.to_string()), role.to_string()),
        LaterIs::Suspended => ("suspended", None, String::from("suspended")),
        LaterIs::In => ("in", None, String::from("no longer suspended")),
        LaterIs::Out => ("out", None, String::from("out of the account")),
    };
    (json!({"is": is, "role": role, "from": from}), format!("; from {from} on: {says}"))
}

/// A name for a text. Somebody without one is no empty line.
fn name_of(row: &Colleague) -> String {
    match &row.name {
        Some(name) => name.to_string(),
        None => format!("member {}", first_digits(&row.member)),
    }
}

fn first_digits(member: &MemberId) -> String {
    member.to_string().chars().take(DIGITS).collect()
}

fn person(device: &ThisDevice, said: &str) -> Result<(MemberId, String)> {
    let people = device.people()?;
    let row = one_of(&people, said)?;
    Ok((row.member, name_of(row)))
}

/// The one person whom somebody means. With two of them nothing is done: the wrong one would get the files.
fn one_of<'a>(people: &'a [Colleague], said: &str) -> Result<&'a Colleague> {
    let digits = said.to_ascii_lowercase();
    let is_meant = |row: &&Colleague| {
        let by_name = row.name.as_ref().is_some_and(|name| name.as_str() == said.trim());
        by_name || (digits.len() >= DIGITS && row.member.to_string().starts_with(&digits))
    };
    let meant: Vec<&Colleague> = people.iter().filter(is_meant).collect();
    match meant.as_slice() {
        [one] => Ok(one),
        [] => bail!("nobody in this account has the name or the number {said:?} (azdrive cloud people). Nothing was done"),
        several => {
            let numbers: Vec<String> = several.iter().map(|row| first_digits(&row.member)).collect();
            bail!("several people are called {said:?}. Give the number instead: {}. Nothing was done", numbers.join(", "))
        }
    }
}

fn role_of(said: &str) -> Result<GivenRole> {
    match said {
        "owner" => Ok(GivenRole::Owner),
        "admin" => Ok(GivenRole::Admin),
        "member" => Ok(GivenRole::Member),
        "guest" => Ok(GivenRole::Guest),
        other => bail!("{other:?} is no role: owner, admin, member or guest. Nothing was done"),
    }
}

/// What became of an order about a person.
fn said_of(member: MemberId, name: &str, done: &str, decided: Decided) -> Result<Output> {
    let member = member.to_string();
    match decided {
        Decided::Counts => Ok((json!({"ok": true, "member": member, "counts_from": Value::Null}), format!("{name} {done}\n"))),
        Decided::Waits { until } => {
            let until = azul_storage::time::iso8601(until.as_secs());
            let text = format!("the order is signed. From {until} on {name} {done}, if nobody stops it until then\n");
            Ok((json!({"ok": true, "member": member, "counts_from": until}), text))
        }
        Decided::NotSent(needs) => bail!("{}. Nothing was sent", missing(needs)),
    }
}

pub(super) fn missing(needs: Needs) -> String {
    match needs {
        Needs::People { have, need } => format!("{have} of {need} people have signed this, and azdrive cannot ask the others for it: use AzDrive"),
        Needs::Passkeys => String::from("this takes a passkey, and azdrive cannot ask for one: use AzDrive"),
        // Neither of them stops an order from being sent.
        Needs::Time { until, sooner } => {
            let until = azul_storage::time::iso8601(until.as_secs());
            match sooner {
                Sooner::WithPasskeys => format!("this counts from {until} on, or at once with a passkey"),
                Sooner::No => format!("this counts from {until} on"),
            }
        }
        Needs::OnlySending => String::from("the order was made and not sent"),
        Needs::InTheLog { .. } => String::from("this is done already"),
    }
}

fn invite(device: &ThisDevice, args: &Args) -> Result<Output> {
    let name = named(args, "--name")?.ok_or_else(|| anyhow!("--name NAME is missing: the people of the account read it, and no server can. {USAGE}"))?;
    let role = match args.value("--as") {
        None | Some("member") => InvitedAs::Member,
        Some("guest") => InvitedAs::Guest,
        Some(other) => bail!("--as {other:?}: somebody is invited as member or guest, and gets more afterwards (azdrive cloud people role). Nothing was done"),
    };
    // Before anything is signed: an invitation whose line is lost stays open until somebody withdraws it.
    let out = args.path("--out").ok_or_else(|| anyhow!("--out FILE is missing: the line has a secret in it, so it goes into a file that only you can read"))?;
    let out = OutFile::prepare(&out).with_context(|| format!("{}", out.display()))?;
    let whom = Invitee { name, mail: named(args, "--mail")?, role, groups: std::collections::BTreeSet::new() };
    let invited = device.invite(&whom)?;
    out.write(format!("{}\n", invited.line).as_bytes()).with_context(|| format!("{}", out.path().display()))?;
    let (name_is_there, note) = match invited.name_is {
        NameIs::InTheLog => (true, ""),
        NameIs::Missing => (false, "Note: this computer cannot write names yet, so the others see a number.\n"),
    };
    let (member, file) = (invited.member.to_string(), out.path().display().to_string());
    let text = format!(
        "{} is invited. The line in {file} is a secret: whoever has it can answer in this name. Send it to this person alone, then delete the file.\n{note}",
        whom.name
    );
    Ok((json!({"ok": true, "member": member, "line_file": file, "name_is_there": name_is_there}), text))
}

/// Signs beside the entry of somebody who was invited, once the six words are the same on both screens.
fn let_in(device: &ThisDevice, args: &Args) -> Result<Output> {
    let file = args.path("--code-file").ok_or_else(|| anyhow!("--code-file FILE is missing: the answer of the person whom you have invited. {USAGE}"))?;
    let (seen, warns) = match device.seen(&text_in(&file)?).with_context(|| format!("{}", file.display()))? {
        AnswerSeen::ComparedBefore(compared) => return welcomes(device, args, &compared),
        AnswerSeen::New(seen) => (seen, ""),
        AnswerSeen::Another(seen) => (
            seen,
            "You have compared other words for this invitation before. Somebody else can have read the line, or the person has begun anew. ",
        ),
    };
    let shown = seen.answer().words().to_string();
    let said = args.value("--words").ok_or_else(|| {
        anyhow!("{warns}the words of this answer are \"{shown}\". When the other person reads the same six words to you, run this again with --words and these words")
    })?;
    if !same_words(said, &shown) {
        bail!("{warns}the words are not those of this answer, so somebody may have changed it. Nothing was signed. Ask the other person for the answer once more");
    }
    welcomes(device, args, &seen.same_words())
}

fn welcomes(device: &ThisDevice, args: &Args, compared: &Compared) -> Result<Output> {
    let out = args.path("--out").map(|out| OutFile::prepare(&out).with_context(|| format!("{}", out.display()))).transpose()?;
    let text = device.let_person_in(compared)?;
    // It is no secret.
    let (value, says) = match out {
        Some(out) => {
            out.write(text.as_bytes()).with_context(|| format!("{}", out.path().display()))?;
            let file = out.path().display().to_string();
            (json!({"ok": true, "welcome_file": file}), format!("send the text in {file} to the person"))
        }
        None => (json!({"ok": true, "welcome": text}), format!("send this text to the person:\n{text}\n")),
    };
    let note = "It is good until somebody changes the account. Then run this command again with the same answer.";
    Ok((value, format!("{says}. {note}\n")))
}

/// The side of the person who was invited. No account is in this folder yet.
pub(super) fn comes(folder: &AccountFolder, args: &Args) -> Result<Output> {
    match (args.rest(), args.path("--invitation"), args.path("--code-file"), args.on("--end")) {
        ([_come], Some(line), None, false) => answers(folder, &line, args),
        ([_come], None, Some(welcome), false) => is_welcome(folder, &welcome),
        ([_come], None, None, true) => gives_up(folder, args),
        _ => bail!(
            "azdrive cloud people come --invitation FILE --recovery-out FILE [--out FILE] --yes begins with the line that you got. azdrive cloud people come \
             --code-file FILE ends it with the text that you get back. azdrive cloud people come --end --yes forgets an invitation that was begun here. A \
             dash reads standard input"
        ),
    }
}

fn answers(folder: &AccountFolder, file: &Path, args: &Args) -> Result<Output> {
    let line = text_in(file)?;
    let line = match AzlinText::read(line.trim()).map_err(|why| anyhow!("{}: {why}", file.display()))? {
        AzlinText::Person(line) => line,
        AzlinText::Account(_) => bail!("this line is for one more computer of somebody who is in the account (azdrive cloud join)"),
        AzlinText::Storage(_) | AzlinText::Invited(_) | AzlinText::App(_) => bail!("this line invites nobody into an account"),
    };
    match here(folder)? {
        Here::Nobody | Here::Coming(_) => {}
        Here::Opening(_) | Here::LetIn(_) | Here::Back(_) | Here::In(_) => return Err(Fault::HasAccount.into()),
    }
    if !args.on("--yes") {
        // Read again after the yes. Until then no key is drawn and nothing is written down.
        let asks = Invitation::read(&line).with_context(|| format!("{}", file.display()))?;
        let role = match asks.role {
            InvitedAs::Member => "a member",
            InvitedAs::Guest => "a guest",
        };
        let company = match asks.company {
            Some(_) => "The people who keep the recovery key of this account can open your files when its rules are kept to.",
            None => "Nobody but you and the people with whom you share can open your files.",
        };
        bail!("this makes you {role} of the account {} on {}. {company} Nothing was done; with --yes it is", line.account.account, line.account.storage);
    }
    let paper = args.path("--recovery-out");
    let paper = paper.ok_or_else(|| anyhow!("--recovery-out FILE is missing: without this paper nobody can bring you back when this computer is lost"))?;
    let paper = OutFile::prepare(&paper).with_context(|| format!("{}", paper.display()))?;
    let out = args.path("--out").map(|out| OutFile::prepare(&out).with_context(|| format!("{}", out.display()))).transpose()?;
    let coming = PersonComing::begin(folder, &line)?;
    paper.write(coming.paper().as_bytes()).with_context(|| format!("{}", paper.path().display()))?;
    let shown = coming.shown()?;
    let paper = paper.path().display().to_string();
    let mut value = json!({"ok": true, "words": shown.words, "recovery_code_file": paper});
    let place = match out {
        Some(out) => {
            out.write(shown.code.as_bytes()).with_context(|| format!("{}", out.path().display()))?;
            let file = out.path().display().to_string();
            value["answer_file"] = json!(file);
            format!("the answer in {file}")
        }
        None => {
            value["answer"] = json!(shown.code);
            format!("this answer:\n{}\n", shown.code)
        }
    };
    let text = format!(
        "Send whoever has invited you {place}\nIt is no secret. Call this person and read these six words aloud: {}\nThen run azdrive cloud people come \
         --code-file FILE with the text that you get back.\nYour paper is in {paper}: print it, keep it apart from this computer, then delete the file.\n",
        shown.words
    );
    Ok((value, text))
}

fn is_welcome(folder: &AccountFolder, file: &Path) -> Result<Output> {
    let coming = PersonComing::goes_on(folder)?;
    let text = text_in(file)?;
    let client = connect(folder, &coming.address().storage, &starts)?;
    let came = coming.comes(&text, Arc::clone(&client), this_program::version());
    let CameIn { device, role, let_in_by } = came.inspect_err(|_| stop(&client))?;
    let by = let_in_by.map(|by| by.to_string());
    let value = json!({
        "ok": true,
        "account": device.account().to_string(),
        "device": device.id().to_string(),
        "role": role.to_string(),
        "let_in_by": by,
    });
    let text = format!("you are in the account {} as {role}\n", device.account());
    device.stop();
    Ok((value, text))
}

fn gives_up(folder: &AccountFolder, args: &Args) -> Result<Output> {
    asked(args, "this forgets the invitation that was begun here, and its paper is worth nothing any more")?;
    let coming = PersonComing::goes_on(folder)?;
    let client = connect(folder, &coming.address().storage, &starts)?;
    let done = coming.gives_up(Arc::clone(&client), this_program::version());
    stop(&client);
    done?;
    Ok((json!({"ok": true}), String::from("the invitation is forgotten on this computer\n")))
}

/// With whom the files are shared, and who gets them or does not get them any more.
pub(super) fn share(device: &ThisDevice, space: SpaceId, args: &Args) -> Result<(Output, Keys)> {
    let role = args.value("--as").map(shared_as).transpose()?;
    match (args.rest(), role, args.on("--end")) {
        ([], None, false) => Ok((shared(device, space)?, Keys::AreGood)),
        ([said], Some(role), false) => {
            let (member, name) = person(device, said)?;
            let stands = device.share(space, SharedWith::Member(member), role).map_err(of_space)?;
            let (mut value, text) = has_now(&name, stands);
            value["ok"] = json!(true);
            Ok(((value, text), Keys::ToLookAfter))
        }
        ([said], None, true) => {
            let (member, name) = person(device, said)?;
            asked(args, &format!("this takes the files away from {name}. What {name} has copied stays there"))?;
            device.end_share(space, SharedWith::Member(member)).map_err(of_space)?;
            let text = format!("{name} gets nothing of the files any more\n");
            Ok(((json!({"ok": true, "stands": "out"}), text), Keys::ToLookAfter))
        }
        _ => bail!("azdrive cloud share [PERSON --as viewer|editor|manager | PERSON --end --yes]. Nothing was done"),
    }
}

fn shared_as(said: &str) -> Result<SharedAs> {
    match said {
        "viewer" => Ok(SharedAs::Viewer),
        "editor" => Ok(SharedAs::Editor),
        "manager" => Ok(SharedAs::Manager),
        other => bail!("--as {other:?}: files are shared as viewer, editor or manager. Nothing was done"),
    }
}

const fn as_what(role: SharedAs) -> &'static str {
    match role {
        SharedAs::Viewer => "viewer",
        SharedAs::Editor => "editor",
        SharedAs::Manager => "manager",
    }
}

fn shared(device: &ThisDevice, space: SpaceId) -> Result<Output> {
    let people = device.people()?;
    let mut text = String::new();
    let mut rows = Vec::new();
    for (whom, stands) in device.shared_with(space)? {
        let (kind, number, name) = match whom {
            SharedWith::Member(member) => {
                let row = people.iter().find(|row| row.member == member);
                let name = row.map_or_else(|| format!("member {}", first_digits(&member)), name_of);
                ("member", member.to_string(), name)
            }
            SharedWith::Group(group) => {
                let number = group.to_string();
                let first: String = number.chars().take(DIGITS).collect();
                ("group", number, format!("group {first}"))
            }
        };
        let (mut value, says) = has_now(&name, stands);
        value[kind] = json!(number);
        text.push_str(&says);
        rows.push(value);
    }
    Ok((json!({"ok": true, "shared_with": rows}), text))
}

fn has_now(name: &str, stands: RightStands) -> Output {
    match stands {
        RightStands::Counts(role) => {
            let role = as_what(role);
            (json!({"stands": role, "from": Value::Null}), format!("{name} is {role}\n"))
        }
        RightStands::Waits { role, until, now } => {
            let (role, until) = (as_what(role), azul_storage::time::iso8601(until.as_secs()));
            let before = now.map(as_what);
            let until_then = before.map_or(String::new(), |now| format!(", and {now} until then"));
            (json!({"stands": before, "from": until, "then": role}), format!("{name} is {role} from {until} on{until_then}\n"))
        }
        RightStands::NotThere => (json!({"stands": "out"}), format!("{name} has nothing of the files\n")),
    }
}

/// The caller looks for a [`Fault`], to tell a computer that was taken out from a storage that says no.
fn of_space(why: NotChanged) -> anyhow::Error {
    match why {
        NotChanged::Fault(why) => why.into(),
        why @ (NotChanged::Refused(_) | NotChanged::NoKey(_)) => why.into(),
    }
}

#[cfg(test)]
#[path = "people_test.rs"]
mod tests;

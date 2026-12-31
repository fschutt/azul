//! `azdrive cloud ask`: asks somebody for files, and takes in what he has sent.
//!
//! ```text
//! anna$ azdrive cloud ask --name "Photos of the party" --days 14           (prints an address: Anna sends it to her friends)
//! anna$ azdrive cloud ask                                                  (49c1a0b2  Photos of the party, 2 files)
//! anna$ azdrive cloud ask 49c1a0b2                                         (0c3f77a1  IMG 1.jpg)
//! anna$ azdrive cloud ask 49c1a0b2 keep 0c3f77a1 Party/                    (into the folder "Party" of her drive)
//! anna$ azdrive cloud ask 49c1a0b2 delete all --yes
//! anna$ azdrive cloud ask 49c1a0b2 --end --yes                             (nobody can send anything more)
//! ```
//!
//! Whoever opens the address in AzDrive can send files, without an account. He sees none of Anna's, and none of what others have sent.
//!
//! What comes in is from a stranger. So nothing comes into the drive by itself, and the name of a file is shown on one line with a mark for each
//! sign that cannot be seen.

use anyhow::{bail, Context, Result};
use azcloud_kit::{
    devices::{AskedFor, Cleared, Full, Incoming, ItsLink, Most, NotAsked, NotChanged, SentAs, SentFile, ThisDevice, WhyByHand},
    state::OutFile,
};
use azlin_regbase::DropId;
use azlin_seams::{SpaceId, Stamp};
use azul_storage::{
    beneath::{Meaning, SharedName},
    ctl::Quiet,
    time::iso8601,
    Drive,
};
use serde_json::{json, Value};

use super::{args::Args, Output};

static USAGE: &str = "azdrive cloud ask [--name NAME [--days DAYS] [--out FILE] | REQUEST | REQUEST keep FILE|all [FOLDER/] | REQUEST delete FILE|all --yes | \
                      REQUEST --end --yes]. Nothing was done";

/// The page that opens a link in a browser. It has the button that opens AzDrive. The setting of AzDrive begins with the same one.
const PAGE: &str = "https://open.azlin.io/";
/// So many digits of a number name a request or a file.
const DIGITS: usize = 8;
/// How long a request takes files when nobody says how long.
const DAYS: u32 = 30;
const DAYS_MOST: u32 = 3_650;
const DAY: u64 = 86_400;

/// Whether the command writes into the drive.
pub(super) fn keeps(args: &Args) -> bool {
    args.rest().get(1).is_some_and(|word| word == "keep")
}

/// Everything but [`keep`], which needs the drive.
pub(super) fn ask(device: &ThisDevice, args: &Args) -> Result<Output> {
    let space = device.first_space()?;
    let words: Vec<&str> = args.rest().iter().map(String::as_str).collect();
    match (words.as_slice(), args.value("--name"), args.on("--end")) {
        ([], Some(name), false) => asks(device, space, name, args),
        ([], None, false) => list(device, space),
        ([request], None, false) => {
            let (asked, incoming) = one(device, space, request)?;
            files(&asked, &incoming)
        }
        ([request], None, true) => ends(device, space, request, args.on("--yes")),
        ([request, "delete", file], None, false) => {
            let (_, incoming) = one(device, space, request)?;
            deletes(&incoming, file, args.on("--yes"))
        }
        _ => bail!(USAGE),
    }
}

/// `NotChanged` for the caller, who looks for the fault in it to tell a computer that was taken out from a storage that says no.
fn not_changed(why: NotChanged) -> anyhow::Error {
    match why {
        NotChanged::Fault(why) => why.into(),
        why @ (NotChanged::Refused(_) | NotChanged::NoKey(_)) => why.into(),
    }
}

/// The first digits of a number.
fn short(id: &impl ToString) -> String {
    id.to_string().chars().take(DIGITS).collect()
}

/// The end that `--days` names.
fn until(days: Option<u32>, now: Stamp) -> Result<Stamp> {
    let days = days.unwrap_or(DAYS);
    if days == 0 || days > DAYS_MOST {
        bail!("--days {days}: from 1 to {DAYS_MOST}. Nothing was done");
    }
    Ok(Stamp::from_secs(now.as_secs().saturating_add(u64::from(days) * DAY)))
}

fn asks(device: &ThisDevice, space: SpaceId, name: &str, args: &Args) -> Result<Output> {
    let until = until(args.number("--days")?, device.now()?)?;
    // Before anybody is asked: an address that cannot be written is one that nobody has.
    let out = args.path("--out").map(|path| OutFile::prepare(&path).with_context(|| format!("{}", path.display())));
    let out = out.transpose()?;
    let asked = device.ask_for_files(space, name, Some(until), Most::default()).map_err(|why| match why {
        NotAsked::Request(why) => not_changed(why),
        NotAsked::Link(why) => why.into(),
    })?;
    let address = asked.link.address(PAGE)?.at_storage(device.address().storage.clone()).to_text();
    let ends = asked.until.map(|until| iso8601(until.as_secs()));
    let mut value = json!({"ok": true, "request": asked.request.to_string(), "name": name, "until": ends});
    let mut text = format!("{}  takes files{}\n", short(&asked.request), ends.map(|ends| format!(" until {ends}")).unwrap_or_default());
    match out {
        Some(out) => {
            out.write(address.as_bytes()).with_context(|| format!("{}", out.path().display()))?;
            let file = out.path().display().to_string();
            text.push_str(&format!("The address is in {file} (readable by you only). Whoever has it can send files, and sees none.\n"));
            value["address_file"] = json!(file);
        }
        None => {
            text.push_str(&format!("{}\nWhoever has this address can send files, and sees none.\n", *address));
            value["address"] = json!(*address);
        }
    }
    Ok((value, text))
}

fn list(device: &ThisDevice, space: SpaceId) -> Result<Output> {
    let now = device.now()?;
    let (mut rows, mut text) = (Vec::new(), String::new());
    for asked in device.asked_for(space)? {
        let count = device.incoming(space, &asked.row)?.files()?.len();
        let is_open = asked.is_open(now);
        // One that has ended is of use as long as something lies in it.
        if !is_open && count == 0 {
            continue;
        }
        text.push_str(&line_of(&asked, is_open, count));
        rows.push(row_of(&asked, is_open, count));
    }
    if rows.is_empty() {
        text.push_str("you have asked nobody for files\n");
    }
    Ok((json!({"ok": true, "requests": rows}), text))
}

fn line_of(asked: &AskedFor, is_open: bool, files: usize) -> String {
    let name = asked.name().unwrap_or("(a request whose name this computer cannot read)");
    let until = match (is_open, asked.row.request.expires) {
        (false, _) => String::from(", takes nothing any more"),
        (true, Some(until)) => format!(", until {}", iso8601(until.as_secs())),
        (true, None) => String::new(),
    };
    let files = match files {
        0 => String::from("nothing has come"),
        1 => String::from("1 file"),
        many => format!("{many} files"),
    };
    format!("{}  {name}{until}: {files}\n", short(&asked.row.request.request))
}

fn row_of(asked: &AskedFor, is_open: bool, files: usize) -> Value {
    json!({
        "request": asked.row.request.request.to_string(),
        "name": asked.name(),
        "open": is_open,
        "until": asked.row.request.expires.map(|until| iso8601(until.as_secs())),
        "files": files,
    })
}

/// The one thing that these digits name.
fn named<T>(all: Vec<T>, id_of: impl Fn(&T) -> String, digits: &str, what: &str) -> Result<T> {
    if digits.len() < DIGITS {
        bail!("{digits}: a {what} is named by the first {DIGITS} digits of its number, or more. Nothing was done");
    }
    let digits = digits.to_ascii_lowercase();
    let mut found = all.into_iter().filter(|one| id_of(one).starts_with(&digits));
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => bail!("there is no {what} {digits}. Nothing was done"),
        (Some(_), Some(_)) => bail!("more than one {what} begins with {digits}: give more digits. Nothing was done"),
    }
}

fn one(device: &ThisDevice, space: SpaceId, digits: &str) -> Result<(AskedFor, Incoming)> {
    let id = |asked: &AskedFor| asked.row.request.request.to_string();
    let asked = named(device.asked_for(space)?, id, digits, "request")?;
    let incoming = device.incoming(space, &asked.row)?;
    Ok((asked, incoming))
}

/// Why a file does not fit its request.
fn doubt_of(why: WhyByHand) -> &'static str {
    match why {
        WhyByHand::NoRequest => "the signed list has no such request",
        WhyByHand::Ended => "the request has ended",
        WhyByHand::TooLate => "it came after the end of the request",
        WhyByHand::NotSigned | WhyByHand::SignedByAnother => "it does not come from the one who may send",
        WhyByHand::Full(Full::Files) => "more files came than the request takes",
        WhyByHand::Full(Full::Bytes) => "the files are larger than the request takes",
    }
}

fn files(asked: &AskedFor, incoming: &Incoming) -> Result<Output> {
    let (mut rows, mut text) = (Vec::new(), String::new());
    for file in incoming.files()? {
        let called = incoming.called(&file)?;
        let doubt = file.doubt.map(doubt_of);
        text.push_str(&row_text(&file.id, file.size, file.at, &called, doubt));
        rows.push(row_of_file(&file, &called, doubt));
    }
    if rows.is_empty() {
        text.push_str("nothing has come\n");
    }
    let request = asked.row.request.request.to_string();
    Ok((json!({"ok": true, "request": request, "name": asked.name(), "files": rows}), text))
}

fn row_text(id: &DropId, size: u64, came: Stamp, called: &SentAs, doubt: Option<&str>) -> String {
    let name = match called {
        SentAs::By(name) => name.shown(),
        SentAs::Instead { sent, name } => format!("{}  (the sender has called it {sent:?})", name.shown()),
        SentAs::Closed(why) => format!("({why})"),
    };
    let doubt = doubt.map(|why| format!("  ({why})")).unwrap_or_default();
    format!("{}  {size:>12}  {}  {name}{doubt}\n", short(id), iso8601(came.as_secs()))
}

fn row_of_file(file: &SentFile, called: &SentAs, doubt: Option<&str>) -> Value {
    let (name, sent, closed) = match called {
        SentAs::By(name) => (Some(name.as_str()), Some(name.as_str()), None),
        SentAs::Instead { sent, name } => (Some(name.as_str()), Some(sent.as_str()), None),
        SentAs::Closed(why) => (None, None, Some(why.to_string())),
    };
    json!({
        "file": file.id.to_string(),
        "name": name,
        "sent_as": sent,
        "bytes_sealed": file.size,
        "came": iso8601(file.at.as_secs()),
        "doubt": doubt,
        "cannot_be_kept": closed,
    })
}

/// The files that `digits` or the word `all` name.
fn chosen(incoming: &Incoming, digits: &str) -> Result<Vec<SentFile>> {
    let files = incoming.files()?;
    match digits {
        "all" if files.is_empty() => bail!("nothing has come. Nothing was done"),
        "all" => Ok(files),
        digits => Ok(vec![named(files, |file| file.id.to_string(), digits, "file")?]),
    }
}

/// The folder in the drive. A word without a slash at its end is a slip: `keep 0c3f77a1 a.jpg` would make a folder "a.jpg". And no file of a stranger
/// goes into the folder `.git`, where its name alone can make it a program that git starts.
fn folder_in(said: Option<&str>) -> Result<&str> {
    let is_ordinary = |name: &str| SharedName::new(name).is_ok_and(|name| name.meaning() == Meaning::Ordinary);
    match said {
        None => Ok(""),
        Some(folder) if folder.strip_suffix('/').is_some_and(|names| names.split('/').all(is_ordinary)) => Ok(folder),
        Some(folder) => bail!("{folder}: this is no folder for the file. It ends in a slash, for example Party/. Nothing was done"),
    }
}

/// Writes files into the drive, and deletes them from the request.
pub(super) fn keep(device: &ThisDevice, space: SpaceId, drive: &dyn Drive, args: &Args) -> Result<Output> {
    let words: Vec<&str> = args.rest().iter().map(String::as_str).collect();
    let (request, digits, folder) = match words.as_slice() {
        [request, "keep", digits] => (request, digits, folder_in(None)?),
        [request, "keep", digits, folder] => (request, digits, folder_in(Some(*folder))?),
        _ => bail!(USAGE),
    };
    if args.value("--name").is_some() || args.on("--end") {
        bail!(USAGE);
    }
    let (_, incoming) = one(device, space, request)?;
    let (mut rows, mut text) = (Vec::new(), String::new());
    let mut is_all = true;
    for file in chosen(&incoming, digits)? {
        let done = keep_one(&incoming, &file, drive, folder);
        is_all &= done.is_ok();
        let (row, line) = done.unwrap_or_else(|why| {
            let id = file.id.to_string();
            (json!({"file": id, "error": format!("{why:#}")}), format!("{}  was not kept: {why:#}\n", short(&file.id)))
        });
        rows.push(row);
        text.push_str(&line);
    }
    Ok((json!({"ok": is_all, "files": rows}), text))
}

fn keep_one(incoming: &Incoming, file: &SentFile, drive: &dyn Drive, folder: &str) -> Result<(Value, String)> {
    let name = match incoming.called(file)? {
        SentAs::By(name) | SentAs::Instead { name, .. } => name,
        SentAs::Closed(why) => return Err(why.into()),
    };
    let kept = incoming.keep(file, drive, folder, &name, &Quiet)?;
    let id = file.id.to_string();
    let note = left(&kept.sent);
    let line = format!("{}  is {} now{}\n", short(&file.id), kept.key, note.as_deref().map(|note| format!("; {note}")).unwrap_or_default());
    Ok((json!({"file": id, "key": kept.key, "bytes": kept.size, "note": note}), line))
}

/// What a person has to know about the sealed file in the request. `None`: it is gone.
fn left(sent: &Cleared) -> Option<String> {
    match sent {
        Cleared::Gone => None,
        Cleared::Stays => Some(String::from("the storage keeps the sent one, because nothing may be deleted here now")),
        Cleared::NotNow(why) => Some(format!("the sent one is still in the request, delete it there: {why}")),
    }
}

fn deletes(incoming: &Incoming, digits: &str, is_sure: bool) -> Result<Output> {
    let files = chosen(incoming, digits)?;
    if !is_sure {
        bail!("this deletes {} of what has come, and nobody can bring it back. Nothing was done; with --yes it is", files.len());
    }
    let (mut rows, mut text) = (Vec::new(), String::new());
    for file in files {
        let note = left(&incoming.delete(&file)?);
        let said = note.as_deref().unwrap_or("is gone");
        text.push_str(&format!("{}  {said}\n", short(&file.id)));
        rows.push(json!({"file": file.id.to_string(), "note": note}));
    }
    Ok((json!({"ok": true, "files": rows}), text))
}

fn ends(device: &ThisDevice, space: SpaceId, digits: &str, is_sure: bool) -> Result<Output> {
    let (asked, incoming) = one(device, space, digits)?;
    let request = asked.row.request.request;
    if !is_sure {
        bail!(
            "nobody can send anything to {} any more then. The {} files that have come stay until you keep them or delete them. Nothing was \
             done; with --yes it is",
            asked.name().map_or_else(|| short(&request), |name| format!("{name:?}")),
            incoming.files()?.len()
        );
    }
    let link = device.stop_asking(space, request).map_err(not_changed)?;
    let note = match &link {
        ItsLink::Ended | ItsLink::None => None,
        ItsLink::ShowsFiles => Some(String::from("its link still shows your files")),
        ItsLink::NotEnded(why) => Some(format!("its link still opens an empty page: {why}")),
    };
    let text = format!("{}  takes nothing any more{}\n", short(&request), note.as_deref().map(|note| format!("; {note}")).unwrap_or_default());
    Ok((json!({"ok": true, "request": request.to_string(), "note": note}), text))
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod tests;

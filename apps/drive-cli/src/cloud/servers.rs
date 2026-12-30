//! `azdrive cloud` for an account on Azlin servers that speak azlin/1: `signup --storage`, `join`, `invite`, `recover --paper`, `way-back`, `lockdown`,
//! `sign-out`, `refresh`, `status`, `mail-server`, `up`, `down`, `ls`, `rm`, and in test builds `sync`.
//!
//! The first command of an account names the storage by its `azlin://` line. From then on the state folder says whose it is, and every other
//! command of the same folder goes to these servers ([`takes`]). No token server and no S3 is asked.
//!
//! ```text
//! laptop$ azdrive cloud signup --storage azlin://203.0.113.7:12611/<key>?map=<root key> --name "Anna" --recovery-out ./paper.txt
//! phone$  azdrive cloud join --out ./shown.json          (shows a code and six words, and waits for a line)
//! laptop$ azdrive cloud invite --code-file ./code.txt --words "tamo ruda ..." --out ./line.txt
//! phone$  (gets the line on its standard input, and is in)
//! ```

use std::{
    io::{BufRead, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::{
    devices::{
        connect, here, sign_out, words, AccountAddress, AccountFolder, AccountKind, AzlinText, Called, CameBack, Cards, ComingBack, Counts, Decided, EntryNames, Fault, FilesThere, Here, IfClosed, Joining, KeysNow,
        MadeWays, Name, NewKey, NewWay, NextKeyBy, OthersThatWait, Paper, PaperNow, Returned, SeenCode, SignUp, SignedOut, SpaceKeyNow, StillHas, StillOnTheWay, StorageAddress, ThisDevice, Voucher, Way, Whom, Wipe,
    },
    settings::Settings,
    space::SpaceDrive,
    state::OutFile,
};
use azlin_client::{ClientSettings, Limits};
use azlin_regbase::DayStart;
use azlin_seams::SpaceId;
use azul_storage::{ctl::Quiet, ByteRange, Drive, DriveError, Precondition};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    account::open_state,
    args::Args,
    files,
    mail_server::mail_server,
    new_key::new_key,
    notice,
    people::{self, Keys},
    Output,
};
use crate::this_program;

/// The longest code or line that is read. A code has about 6 KB.
const MOST_TEXT: u64 = 64 * 1024;

/// Whether this command goes to the servers of an azlin/1 account: because it begins one, or because the state folder has one.
///
/// # Errors
///
/// The state folder cannot be read. Then nobody knows whose it is, and no command runs.
pub(super) fn takes(command: &str, settings: &Settings, args: &Args) -> Result<bool> {
    if ["--storage", "--paper", "--contacts"].iter().any(|flag| args.value(flag).is_some()) {
        return Ok(true);
    }
    // A code of the older kind comes in a file or by a dash, and one among the arguments is refused there. Here the computer that wants to come
    // in shows a code itself.
    if command == "join" {
        return Ok(args.value("--code-file").is_none() && args.rest().is_empty());
    }
    // Whoever was invited comes into an account that is not here yet.
    if command == "people" && people::is_for_a_newcomer(args) {
        return Ok(true);
    }
    let state = settings.state_path()?;
    if !state.is_dir() {
        return Ok(false);
    }
    // Also when nobody is signed in here: the last time the program can have ended before it had deleted all keys.
    if command == "sign-out" {
        return Ok(true);
    }
    Ok(match here(&folder_of(settings, args)?)? {
        Here::Nobody => false,
        Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) | Here::In(_) => true,
    })
}

/// Runs one command.
///
/// # Errors
///
/// It did not do its work. [`Fault`] is in the chain when the account or the storage is the reason.
pub(super) fn run(command: &str, settings: &Settings, args: &Args) -> Result<Output> {
    match command {
        "signup" => signup(settings, args),
        "join" => join(settings, args),
        "invite" => with_device(settings, args, |device| invite(device, args)),
        "recover" => recover(settings, args),
        "way-back" => with_device(settings, args, |device| way_back(device, args)),
        "new-key" => with_device(settings, args, |device| new_key(device, args)),
        "lockdown" => with_device(settings, args, |device| lockdown(device, settings, args)),
        "sign-out" => leaves(settings, args),
        "refresh" => with_device(settings, args, refresh),
        "status" => status(settings, args),
        "devices" => with_device(settings, args, devices),
        "people" if people::is_for_a_newcomer(args) => people::comes(&folder_of(settings, args)?, args),
        "people" => with_device(settings, args, |device| and_keys(device, settings, args, people::people(device, args)?)),
        "share" => with_device(settings, args, |device| and_keys(device, settings, args, people::share(device, device.first_space()?, args)?)),
        "mail-server" => with_device(settings, args, |device| mail_server(device, args)),
        "up" => writes(settings, args, |drive| up(drive, args)),
        "down" => {
            let (key, file) = files::down_words(args)?;
            with_drive(settings, args, |drive| down(drive, key, &file, args.on("--yes")))
        }
        "ls" => with_drive(settings, args, |drive| ls(drive, args)),
        "rm" => writes(settings, args, |drive| rm(drive, args)),
        #[cfg(feature = "test-hooks")]
        "sync" => sync(settings, args),
        other => bail!("azdrive cloud {other}: not for an account on storage servers. Nothing was done"),
    }
}

/// The folder of the account in the state folder. The command line reaches no keyring, so the keys go into the secrets file, and only when
/// `--allow-plain-secrets` was given.
fn folder_of(settings: &Settings, args: &Args) -> Result<AccountFolder> {
    Ok(AccountFolder::of(&open_state(settings, args)?))
}

/// How this program starts the client of a storage.
pub(super) fn starts(folder: PathBuf, way: Way) -> ClientSettings {
    ClientSettings {
        folder,
        anchors: way.anchors,
        nodes: way.nodes,
        version: this_program::version(),
        platform: this_program::platform(),
        uploads: None,
        limits: Limits::STANDARD,
        provider: Arc::new(azlin_tls::quic::quic_provider()),
    }
}

/// Opens the account, does one thing, and says goodbye to the servers in each case, so that the next command finds the folder free.
fn with_device<T>(settings: &Settings, args: &Args, work: impl FnOnce(&ThisDevice) -> Result<T>) -> Result<T> {
    let device = ThisDevice::open(&folder_of(settings, args)?, &starts)?;
    let done = still_in(&device, work(&device));
    // No e-mail says it, so every command does. The answer of the command stays as it is.
    if let Some(notice) = device.notice() {
        eprintln!("azdrive cloud: {}", notice::text_of(notice));
    }
    device.stop();
    done
}

/// A server only says "no", and a pass of the sync only says that some files wait. Whether that is because this computer was taken out, the
/// answer to a new sign-in says.
fn still_in<T>(device: &ThisDevice, done: Result<T>) -> Result<T> {
    let why = match done {
        Err(why) if why.downcast_ref::<Fault>().is_none_or(|why| !matches!(why, Fault::SignedOut(_))) => why,
        done => return done,
    };
    match device.renew() {
        Err(out @ Fault::SignedOut(_)) => Err(why.context(out)),
        Ok(()) | Err(_) => Err(why),
    }
}

fn with_drive<T>(settings: &Settings, args: &Args, work: impl FnOnce(&SpaceDrive) -> Result<T>) -> Result<T> {
    with_device(settings, args, |device| work(&drive_of(device, settings, args)?.1))
}

fn drive_of(device: &ThisDevice, settings: &Settings, args: &Args) -> Result<(SpaceId, SpaceDrive)> {
    let space = device.first_space()?;
    Ok((space, drive_of_space(device, space, settings, args)?))
}

fn drive_of_space(device: &ThisDevice, space: SpaceId, settings: &Settings, args: &Args) -> Result<SpaceDrive> {
    let name = open_state(settings, args)?.device(args.value("--device-name"))?.name;
    Ok(device.drive(space, &name, Some(device.folder_of(space)))?)
}

/// The same for a command that writes.
fn writes(settings: &Settings, args: &Args, work: impl FnOnce(&SpaceDrive) -> Result<Output>) -> Result<Output> {
    with_device(settings, args, |device| {
        let (space, drive) = drive_of(device, settings, args)?;
        let keys = keys_first(device, space, &drive);
        Ok(with_note(work(&drive)?, &keys))
    })
}

/// Makes the keys that are due and gives them to whoever does not have them, before something new is sealed. Example: this morning Anna took Bob out, and
/// the file that she saves now gets a key that he never had.
///
/// The answer is what she has to know. Nothing in it stops her from saving the file: the servers give Bob nothing more, with whatever key it is sealed.
fn keys_first(device: &ThisDevice, space: SpaceId, drive: &SpaceDrive) -> Vec<String> {
    let mut says = Vec::from_iter(account_keys(device));
    says.extend(space_keys(device, space, drive));
    says.dedup();
    says
}

/// The same for every space, after somebody has been taken out. A space that nobody opens for a month would keep its old key that long.
fn all_keys(device: &ThisDevice, settings: &Settings, args: &Args) -> Result<Vec<String>> {
    let mut says = Vec::from_iter(account_keys(device));
    for space in device.spaces()? {
        match drive_of_space(device, space, settings, args) {
            Ok(drive) => says.extend(space_keys(device, space, &drive)),
            Err(why) => says.push(format!("the space {space}: {why:#}")),
        }
    }
    says.dedup();
    Ok(says)
}

/// The change is made. What is left to do with the keys is no reason to say anything else.
fn and_keys(device: &ThisDevice, settings: &Settings, args: &Args, (done, keys): (Output, Keys)) -> Result<Output> {
    Ok(match keys {
        Keys::AreGood => done,
        Keys::ToLookAfter => with_note(done, &all_keys(device, settings, args).unwrap_or_else(|why| vec![format!("the keys: {why:#}")])),
    })
}

const NO_TIME: &str = "the servers do not know the time now, so new keys wait until they do";

fn account_keys(device: &ThisDevice) -> Option<String> {
    match device.keep_keys() {
        Ok(KeysNow::Good) => None,
        Ok(KeysNow::NoSignedTime) => Some(String::from(NO_TIME)),
        Ok(KeysNow::NobodyHasHerKey) => Some(String::from(
            "this computer does not have your key, and you have no other computer in the account that could give it. Your paper has it: azdrive \
             cloud new-key --paper FILE",
        )),
        Err(why) => Some(format!("the keys of the account: {why}")),
    }
}

fn space_keys(device: &ThisDevice, space: SpaceId, drive: &SpaceDrive) -> Option<String> {
    let says = match device.keep_keys_of(space, drive) {
        Ok(SpaceKeyNow::Good | SpaceKeyNow::OfAnotherAccount) => return None,
        Ok(SpaceKeyNow::NoSignedTime) => NO_TIME,
        Ok(SpaceKeyNow::OthersHaveIt(NextKeyBy::AManager)) => {
            "somebody who is out still has the key of these files; it changes when a computer of a manager is on"
        }
        Ok(SpaceKeyNow::OthersHaveIt(NextKeyBy::NobodyWithAGuest)) => {
            "somebody who is out still has the key of these files; it cannot change while a guest from another account is in the space"
        }
        Err(why) => return Some(format!("the keys of the files: {why}")),
    };
    Some(String::from(says))
}

fn with_note((mut value, mut text): Output, keys: &[String]) -> Output {
    value["keys"] = json!(keys);
    for said in keys {
        text.push_str(&format!("Note: {said}.\n"));
    }
    (value, text)
}

/// Where a new account is opened, and the secret of an invitation when the line has one.
struct Opens {
    storage: StorageAddress,
    /// The rules with which it begins. The one who invites picks them, for example those of a company.
    kind: AccountKind,
    voucher: Option<Voucher>,
}

/// The storage that the line behind `--storage` names. A dash stands for a line on standard input, and an invitation comes only that way: with
/// its secret anybody opens the account, and every user of this computer sees the arguments of a program.
fn storage_of(said: &str, input: impl BufRead) -> Result<Opens> {
    let from_input = said == "-";
    let mut line = String::from(said);
    if from_input {
        line.clear();
        input.take(MOST_TEXT).read_line(&mut line).context("the line on standard input")?;
    }
    match AzlinText::read(&line).map_err(|why| anyhow!("--storage: {why}"))? {
        AzlinText::Storage(storage) => Ok(Opens { storage, kind: AccountKind::Personal, voucher: None }),
        AzlinText::Invited(invited) if from_input => Ok(Opens {
            storage: invited.storage,
            kind: invited.kind,
            voucher: Some(Voucher::from_bytes(*invited.secret.bytes())),
        }),
        AzlinText::Invited(_) => {
            bail!("--storage: this line is an invitation, and other users of this computer can see it there. Give it on standard input: --storage -")
        }
        AzlinText::Account(_) => bail!("--storage: this line is for a computer that joins an account (azdrive cloud join)"),
        AzlinText::Person(_) => bail!("--storage: this line invites a person into an account that is there already. It opens no account of its own"),
        AzlinText::App(_) => bail!("--storage: this line is for an app and names no storage"),
    }
}

fn signup(settings: &Settings, args: &Args) -> Result<Output> {
    if args.value("--tier").is_some() || args.value("--operator").is_some() {
        bail!("azdrive cloud signup --storage takes no --tier and --operator: the storage has its own plans. Nothing was done");
    }
    let line = args.value("--storage").ok_or_else(|| anyhow!("azdrive cloud signup --storage LINE --name NAME --recovery-out FILE"))?;
    let name = named(args, "--name")?.ok_or_else(|| {
        anyhow!("--name NAME is missing: the people whom you let into your spaces read it. No server can read it, and it cannot be changed later")
    })?;
    let who = EntryNames::Person { name, mail: None, device: named(args, "--device-name")? };
    let Opens { storage, kind, voucher } = storage_of(line, std::io::stdin().lock())?;
    // Before the account is opened: nobody shall have an account whose paper could not be written.
    let paper = args.path("--recovery-out");
    let paper = paper.ok_or_else(|| anyhow!("--recovery-out FILE is missing: without this paper nobody can bring the account back"))?;
    let paper = OutFile::prepare(&paper).with_context(|| format!("{}", paper.display()))?;
    let folder = folder_of(settings, args)?;
    let new = SignUp::begin(&folder, &storage, kind, &who)?;
    paper.write(new.paper().as_bytes()).with_context(|| format!("{}", paper.path().display()))?;

    let client = connect(&folder, &storage, &starts)?;
    let sent = new.send(Arc::clone(&client), this_program::version(), voucher);
    let device = match sent {
        Ok(device) => device,
        Err(why) => {
            stop(&client);
            return Err(why.into());
        }
    };
    let value = json!({
        "ok": true,
        "account": device.account().to_string(),
        "device": device.id().to_string(),
        "recovery_code_file": paper.path().display().to_string(),
    });
    let text = format!(
        "signed up: account {}\nThe paper with the code is in {} (readable by you only): print it, keep it apart from this computer, then \
         delete the file. Nobody else can bring the account back.\n",
        device.account(),
        paper.path().display()
    );
    device.stop();
    Ok((value, text))
}

/// A name that others will read. Nothing is guessed when the flag is missing.
pub(super) fn named(args: &Args, flag: &str) -> Result<Option<Name>> {
    args.value(flag).map(|name| Name::new(name).with_context(|| format!("{flag} {name:?}"))).transpose()
}

fn join(settings: &Settings, args: &Args) -> Result<Output> {
    let folder = folder_of(settings, args)?;
    match here(&folder)? {
        Here::Nobody => {}
        // It has shown its code already, and somebody has let it in.
        Here::LetIn(_) => return has_come(ThisDevice::open(&folder, &starts)),
        Here::Opening(_) | Here::Coming(_) | Here::Back(_) | Here::In(_) => return Err(Fault::HasAccount.into()),
    }
    let joining = Joining::begin()?;
    let shown = joining.shown()?;
    match args.path("--out") {
        Some(out) => {
            // Whole or not at all: whoever waits for this file never reads half a code.
            let text = json!({"code": shown.code, "words": shown.words}).to_string();
            azcloud_kit::state::write_atomic(&out, text.as_bytes(), true).with_context(|| format!("{}", out.display()))?;
        }
        None => eprintln!(
            "On a computer that is in the account:\n  azdrive cloud invite --code-file FILE --words \"{}\"\nwith this code in FILE:\n\n{}\n\nThen paste \
             the line that it gives:",
            shown.words, shown.code
        ),
    }
    let mut line = String::new();
    let input = std::io::stdin().lock().take(MOST_TEXT).read_line(&mut line);
    input.context("the line of the other computer")?;
    let address = match AzlinText::read(&line).map_err(|why| anyhow!("the line of the other computer: {why}"))? {
        AzlinText::Account(address) => address,
        AzlinText::Person(_) => bail!("this line invites a person, and not one more computer of somebody who is in the account"),
        AzlinText::Storage(_) | AzlinText::Invited(_) | AzlinText::App(_) => bail!("this line names no account: take the one that `azdrive cloud invite` gives"),
    };
    has_come(comes_in(&joining, &folder, &address))
}

/// A computer that has to wait has done its part: the next `azdrive cloud join` goes on with the same keys.
fn has_come(came: Result<ThisDevice, Fault>) -> Result<Output> {
    let device = match came {
        Ok(device) => device,
        Err(Fault::Waits { until }) => {
            let until = until.map(|until| azul_storage::time::iso8601(until.as_secs()));
            let when = until.as_deref().unwrap_or("the end of its wait");
            let text = format!("this computer is let in. It counts from {when} on: run azdrive cloud join again then.\n");
            return Ok((json!({"ok": true, "waits_until": until}), text));
        }
        Err(why) => return Err(why.into()),
    };
    let value = json!({
        "ok": true,
        "account": device.account().to_string(),
        "device": device.id().to_string(),
    });
    let text = format!("this computer is in the account {}\n", device.account());
    device.stop();
    Ok((value, text))
}

fn comes_in(joining: &Joining, folder: &AccountFolder, address: &AccountAddress) -> Result<ThisDevice, Fault> {
    let client = connect(folder, &address.storage, &starts)?;
    joining.hears(folder, address, Arc::clone(&client), this_program::version()).inspect_err(|_| stop(&client))
}

pub(super) fn stop(client: &azlin_client::Client) {
    // drop: without a runtime there is no client that could be running
    drop(azul_storage::runtime::block_on(client.stop()));
}

/// Comes back with the paper, or with the cards of two people. The first time this computer is let in and has to wait. When the wait is over, the
/// same command ends it.
fn recover(settings: &Settings, args: &Args) -> Result<Output> {
    let (file, is_paper) = match (args.path("--paper"), args.path("--contacts")) {
        (Some(paper), None) => (paper, true),
        (None, Some(cards)) => (cards, false),
        (Some(_), Some(_)) => bail!("the paper alone is enough: give --paper or --contacts. Nothing was done"),
        (None, None) => bail!(
            "azdrive cloud recover --paper FILE | --contacts FILE: the text of your paper, or of the cards of two people one below the other. A dash \
             reads standard input"
        ),
    };
    let new_paper = args.path("--recovery-out");
    if new_paper.as_ref().is_some_and(|new| same_file(&file, new)) {
        bail!("--recovery-out names the file that this computer reads. That one counts until the new one does, so give another file. Nothing was done");
    }
    let folder = folder_of(settings, args)?;
    let is_first_time = matches!(here(&folder)?, Here::Nobody);
    if is_first_time && !args.on("--yes") {
        bail!(
            "this takes every other device of yours out of the account at once, and this computer waits before it is in: two days with the paper, two \
             weeks with the cards. When you still have a device in the account, let this computer in with it instead (azdrive cloud join here). \
             Nothing was done; with --yes it is"
        );
    }
    let text = Zeroizing::new(text_in(&file)?);
    let (paper, cards);
    let has = if is_paper {
        paper = Paper::read(&text).with_context(|| format!("{}", file.display()))?;
        StillHas::Paper(&paper)
    } else {
        cards = Cards::read(&text).with_context(|| format!("{}", file.display()))?;
        StillHas::Cards(&cards)
    };
    let new_paper = new_paper.map(|new| OutFile::prepare(&new).with_context(|| format!("{}", new.display()))).transpose()?;

    let client = connect(&folder, &has.address().storage, &starts)?;
    let print = |text: &str| match &new_paper {
        Some(new) => write_secret(new, text),
        None => Err(Fault::Computer(String::from(
            "whoever has one of your old devices can have your key, so there is a new one now and a new paper with it. Nothing was changed yet: run \
             this again with --recovery-out FILE for that paper",
        ))),
    };
    let back = ComingBack::begin(&folder, has, Arc::clone(&client), this_program::version());
    let came = back.and_then(|back| back.comes(Wipe::Keep, print));
    stop(&client);
    Ok(match came? {
        CameBack::Waits { until } => {
            let until = until.map(|until| azul_storage::time::iso8601(until.as_secs()));
            let when = until.clone().unwrap_or_else(|| String::from("the end of its wait"));
            (
                json!({"ok": true, "waits_until": until}),
                format!(
                    "every other device of yours is out. This computer counts from {when} on: run the same command again then, with --recovery-out \
                     FILE for your new paper.\n"
                ),
            )
        }
        CameBack::In(Returned { device, paper }) => {
            let file = new_paper.as_ref().map(|new| new.path().display().to_string());
            let new = file.as_deref().unwrap_or("the file of --recovery-out");
            let (counts, says) = match paper {
                PaperNow::PrintedLast => (None, String::from("The paper that this command wrote the last time is the one that brings you back.")),
                PaperNow::New(counts) => (Some(counts), format!("Print the paper in {new}, then delete the file. {}", old_paper_until(counts))),
            };
            (
                json!({
                    "ok": true,
                    "account": device.account().to_string(),
                    "device": device.id().to_string(),
                    "new_paper": counts.is_some(),
                    "counts_from": counts.and_then(starts_later),
                }),
                format!("this computer is in the account {}. {says}\n", device.account()),
            )
        }
    })
}

/// Writes a text that lets somebody into the account, into a file that only the user can read.
pub(super) fn write_secret(file: &OutFile, text: &str) -> Result<(), Fault> {
    file.write(text.as_bytes()).map_err(|why| Fault::Computer(format!("{}: {why}", file.path().display())))
}

/// `None`: it counts already.
pub(super) fn starts_later(counts: Counts) -> Option<String> {
    match counts {
        Counts::AtOnce => None,
        Counts::From(from) => Some(azul_storage::time::iso8601(from.as_secs())),
    }
}

fn old_paper_until(counts: Counts) -> String {
    match starts_later(counts) {
        None => String::from("The old one is worth nothing any more."),
        Some(from) => format!("It counts from {from} on: keep the old one until then."),
    }
}

/// "Sign out on this computer". The files of the folders stay, the keys go.
fn leaves(settings: &Settings, args: &Args) -> Result<Output> {
    let folder = folder_of(settings, args)?;
    if matches!(here(&folder)?, Here::In(_)) && !args.on("--yes") {
        bail!(
            "this takes the computer out of your account and deletes its keys here. The files in your folders stay. Another device of yours, your paper \
             or your cards let you in again. Nothing was done; with --yes it is"
        );
    }
    let on_the_way = if args.on("--leave-uploads") { StillOnTheWay::LeaveBehind } else { StillOnTheWay::Wait };
    let if_closed = if args.on("--closed") { IfClosed::RemoveAnyway } else { IfClosed::Ask };
    let out = match sign_out(&folder, &starts, on_the_way, if_closed)? {
        SignedOut::Done(out) => out,
        SignedOut::StillWaited => {
            let text = "this computer was let in and still had to wait. Its keys are deleted. Take it out of the list on your other computer, too.\n";
            return Ok((json!({"ok": true, "out_since": Value::Null}), String::from(text)));
        }
        SignedOut::StillSends { uploads } => bail!(
            "{uploads} uploads of this computer are not in the storage yet. Nothing was done. Try it again later, or with --leave-uploads: then your \
             other devices never get them"
        ),
        SignedOut::AccountClosed => bail!(
            "the storage says that this account is closed. Nothing was done. With --closed as well the account is removed from this computer. If it \
             opens again, you need your paper or another computer of yours to come back"
        ),
        SignedOut::LeftClosed => {
            let text = "the storage says that this account is closed. It is removed from this computer, and its keys are deleted. The files in your \
                        folders are still here.\n";
            return Ok((json!({"ok": true, "out_since": Value::Null}), String::from(text)));
        }
    };
    let since = azul_storage::time::iso8601(out.at.as_secs());
    let text = format!("this computer is out of the account since {since}, and its keys are deleted. The files in your folders are still here.\n");
    Ok((json!({"ok": true, "out_since": since}), text))
}

/// Makes a new paper, or cards for three people, or both.
fn way_back(device: &ThisDevice, args: &Args) -> Result<Output> {
    let (paper, cards) = (args.path("--recovery-out"), args.path("--cards-out"));
    let what = match (&paper, &cards) {
        (Some(_), None) => NewWay::Paper,
        (None, Some(_)) => NewWay::Cards,
        (Some(_), Some(_)) => NewWay::PaperAndCards,
        (None, None) => bail!(
            "azdrive cloud way-back --recovery-out FILE | --cards-out FILE: a new paper goes into the first file. For --cards-out ./card.txt the cards \
             of three people go into ./card.txt.1, ./card.txt.2 and ./card.txt.3"
        ),
    };
    // All files are there before anything is sent: a card that could not be written would be one that nobody has.
    let prepared = |file: PathBuf| OutFile::prepare(&file).with_context(|| format!("{}", file.display()));
    let paper = paper.map(prepared).transpose()?;
    let numbered = |cards: &PathBuf, number: usize| {
        let mut name = cards.clone().into_os_string();
        name.push(format!(".{number}"));
        prepared(PathBuf::from(name))
    };
    let cards: Vec<OutFile> = match &cards {
        Some(cards) => (1..=Cards::MADE).map(|number| numbered(cards, number)).collect::<Result<_>>()?,
        None => Vec::new(),
    };
    let others = if args.on("--yes") { OthersThatWait::End } else { OthersThatWait::Stay };
    let made = device.new_ways(what, others, |texts| {
        let new_paper = paper.iter().zip(texts.paper.iter());
        let new_cards = cards.iter().zip(texts.cards.iter());
        new_paper.chain(new_cards).try_for_each(|(file, text)| write_secret(file, text))
    })?;
    let counts = match made {
        MadeWays::Made(counts) => counts,
        MadeWays::OthersWait { until } => bail!(
            "a paper or cards that were made before count from {} on. New ones would take their place, so those would never count. Nothing was done; \
             with --yes it is",
            azul_storage::time::iso8601(until.as_secs())
        ),
    };
    let shown = |file: &OutFile| file.path().display().to_string();
    let (paper, cards) = (paper.as_ref().map(shown), cards.iter().map(shown).collect::<Vec<_>>());
    let mut text = String::new();
    if let Some(paper) = &paper {
        text.push_str(&format!("Print the paper in {paper}, keep it apart from your devices, then delete the file.\n"));
    }
    if !cards.is_empty() {
        text.push_str(&format!(
            "Give each card to another person whom you trust: {}. Two of them together can bring you back, and take over your account. Then delete the \
             files.\n",
            cards.join(", ")
        ));
    }
    match starts_later(counts) {
        None => text.push_str("What you had before of the same kind is worth nothing any more.\n"),
        Some(from) => text.push_str(&format!("This counts from {from} on. What you had before counts until then.\n")),
    }
    Ok((json!({"ok": true, "paper_file": paper, "card_files": cards, "counts_from": starts_later(counts)}), text))
}

/// Whether the two paths are one file. A file that is not there yet is no other one.
fn same_file(one: &Path, other: &Path) -> bool {
    match (one.canonicalize(), other.canonicalize()) {
        (Ok(one), Ok(other)) => one == other,
        (Err(_), _) | (_, Err(_)) => false,
    }
}

fn invite(device: &ThisDevice, args: &Args) -> Result<Output> {
    let file = args.path("--code-file").ok_or_else(|| {
        anyhow!("azdrive cloud invite --code-file FILE --words \"...\" [--out FILE]: the code is what `azdrive cloud join` shows on the new computer")
    })?;
    let seen = SeenCode::from_text(&text_in(&file)?).with_context(|| format!("{}", file.display()))?;
    let shown = words(seen.code());
    let said = args.value("--words").ok_or_else(|| {
        anyhow!("the words of this code are \"{shown}\". When the new computer shows the same six words, run this again with --words and these words")
    })?;
    if !same_words(said, &shown) {
        bail!(
            "the words are not those of this code, so somebody may have changed it. Nothing was signed. Make a new code on the new computer and \
             bring it here another way"
        );
    }
    // Before anything is signed: a line that nobody gets leaves a computer in the account that never comes in.
    let out = args.path("--out").map(|out| OutFile::prepare(&out).with_context(|| format!("{}", out.display()))).transpose()?;
    let same = seen.same_words();
    let same = match named(args, "--new-device-name")? {
        Some(name) => same.called(name),
        None => same,
    };
    let (counts_from, comes_in) = match device.let_in(&same)? {
        Decided::Counts => (Value::Null, String::from("the new computer is let in")),
        Decided::Waits { until } => {
            let until = azul_storage::time::iso8601(until.as_secs());
            let text = format!("the order is signed. The new computer comes in from {until} on, if nobody stops it until then");
            (json!(until), text)
        }
        Decided::NotSent(needs) => bail!("{}. Nothing was sent", people::missing(needs)),
    };
    let line = device.address().to_string();
    match out {
        Some(out) => {
            out.write(format!("{line}\n").as_bytes()).with_context(|| format!("{}", out.path().display()))?;
            let file = out.path().display().to_string();
            Ok((
                json!({"ok": true, "line_file": file, "counts_from": counts_from}),
                format!("{comes_in}. Give it the line in {file}\n"),
            ))
        }
        None => Ok((
            json!({"ok": true, "line": line, "counts_from": counts_from}),
            format!("{comes_in}. Paste this line there:\n{line}\n"),
        )),
    }
}

/// The words as a person types them: small or capital letters, one space or two.
pub(super) fn same_words(said: &str, shown: &str) -> bool {
    let words = |text: &str| -> Vec<String> { text.split_whitespace().map(str::to_lowercase).collect() };
    words(said) == words(shown)
}

/// The text of a file, or of standard input for `-`.
pub(super) fn text_in(file: &Path) -> Result<String> {
    let mut text = String::new();
    let read = if file == Path::new("-") {
        std::io::stdin().lock().take(MOST_TEXT).read_to_string(&mut text)
    } else {
        std::fs::File::open(file).and_then(|file| file.take(MOST_TEXT).read_to_string(&mut text))
    };
    read.with_context(|| format!("{}", file.display()))?;
    Ok(text)
}

fn lockdown(device: &ThisDevice, settings: &Settings, args: &Args) -> Result<Output> {
    if !args.on("--yes") {
        bail!(
            "azdrive cloud lockdown --yes takes every other device out of the account. With --erase each of them also deletes the files of your drives \
             that lie on it. Nothing was done"
        );
    }
    let wipe = if args.on("--erase") { Wipe::Erase } else { Wipe::Keep };
    let gone = device.take_out(Whom::AllOthers, wipe)?;
    let ids: Vec<String> = gone.devices.iter().map(ToString::to_string).collect();
    let (new_key, later) = match gone.key {
        NewKey::Made => (true, ""),
        NewKey::Later => (false, ". Your new key comes as soon as the servers know the time"),
    };
    let (files, from, on_them) = files_on_them(gone.files, wipe);
    let text = format!("{} devices are out. Each of them has to be let in again{later}\n{on_them}", ids.len());
    let value = json!({"ok": true, "taken_out": ids, "new_key": new_key, "files": files, "files_go_from": from});
    and_keys(device, settings, args, ((value, text), Keys::ToLookAfter))
}

/// What the devices that went do with their files: a word, the time from which on it counts, and a text.
pub(super) fn files_on_them(files: FilesThere, wipe: Wipe) -> (&'static str, Option<String>, String) {
    match (files, wipe) {
        (FilesThere::Stay, Wipe::Keep) => ("stay", None, String::new()),
        (FilesThere::Stay, Wipe::Erase) => (
            "stay",
            None,
            String::from("Their files stay on them, because the servers do not know the time.\n"),
        ),
        (FilesThere::Go, _) => ("go", None, String::from("Each of them deletes its files as soon as it reaches the storage.\n")),
        (FilesThere::GoFrom(from), _) => {
            let from = azul_storage::time::iso8601(from.as_secs());
            let text = format!(
                "From {from} on each of them deletes its files as soon as it reaches the storage. Until then a device of yours that is in the account \
                 can stop that.\n"
            );
            ("go", Some(from), text)
        }
    }
}

fn refresh(device: &ThisDevice) -> Result<Output> {
    device.renew()?;
    Ok((
        json!({"ok": true, "notice": device.notice().map(notice::value_of)}),
        String::from("signed in again\n"),
    ))
}

/// What the state folder says. It asks no server.
fn status(settings: &Settings, args: &Args) -> Result<Output> {
    let account = match here(&folder_of(settings, args)?)? {
        Here::In(account) => account,
        Here::Opening(_) => return Err(Fault::HalfOpened.into()),
        Here::Coming(_) => bail!("this computer was invited, and whoever invited it has not let it in yet"),
        Here::LetIn(_) => bail!("this computer was let in and has to wait. azdrive cloud join says until when, and goes on when the wait is over"),
        Here::Back(_) => bail!("this computer came with the paper or two cards and waits. Run the same azdrive cloud recover again when the wait is over"),
        Here::Nobody => return Err(Fault::NoAccount.into()),
    };
    let spaces: Vec<String> = account.spaces.iter().map(ToString::to_string).collect();
    let value = json!({
        "ok": true,
        "account": account.address.account.to_string(),
        "storage": account.address.storage.to_string(),
        "spaces": spaces,
    });
    Ok((value, format!("account {} on {}\n", account.address.account, account.address.storage)))
}

fn devices(device: &ThisDevice) -> Result<Output> {
    let listed = device.devices()?;
    let mut text = String::new();
    let rows: Vec<Value> = listed
        .iter()
        .map(|row| {
            let since = azul_storage::time::iso8601(row.since.as_secs());
            let waits = row.waits_until.map(|until| azul_storage::time::iso8601(until.as_secs()));
            let this = if row.is_this { ", this one" } else { "" };
            let wait = waits.as_ref().map_or(String::new(), |until| format!(", waits until {until}"));
            let last = row.last_seen.map(day_of);
            let seen = last.as_ref().map_or(String::new(), |day| format!(", last seen {day}"));
            let name = match &row.called {
                Called::Name(name) => Some(name.as_str()),
                Called::Number(_) => None,
            };
            let called = name.map_or(String::new(), |name| format!("{name}, "));
            text.push_str(&format!("{called}{} since {since}{seen}{this}{wait}\n", row.device));
            let twice = row.twice_on.map(day_of);
            if let Some(day) = &twice {
                text.push_str(&format!(
                    "  Two computers used the key of this one on {day}. If you did not bring it back from a backup, take it out.\n"
                ));
            }
            json!({
                "device": row.device.to_string(),
                "name": name,
                "since": since,
                "this": row.is_this,
                "waits_until": waits,
                "last_seen": last,
                "key_used_twice_on": twice,
            })
        })
        .collect();
    Ok((json!({"ok": true, "devices": rows}), text))
}

/// A day as `2026-12-30`.
pub(super) fn day_of(day: DayStart) -> String {
    let time = azul_storage::time::iso8601(day.start().as_secs());
    time.split_once('T').map_or(time.clone(), |(day, _)| day.to_string())
}

fn up(drive: &SpaceDrive, args: &Args) -> Result<Output> {
    let (path, key) = files::up_words(args)?;
    let bytes = drive.files().put_file(&key, &path, &Quiet)?;
    Ok((
        json!({"ok": true, "key": key, "bytes": bytes, "transport": "azlin/1", "encrypted": true}),
        format!("up {key}: {bytes} bytes, encrypted\n"),
    ))
}

fn down(drive: &SpaceDrive, key: &str, file: &Path, replace: bool) -> Result<Output> {
    let mut source = OneVersion::of(drive.files().as_ref(), key)?;
    let files::Saved { bytes, blake3 } = files::save(&mut source, key, file, replace)?;
    Ok((
        json!({"ok": true, "key": key, "bytes": bytes, "blake3": blake3, "file": file.display().to_string(), "transport": "azlin/1",
               "encrypted": true}),
        format!("down {key}: {bytes} bytes, decrypted, into {} (BLAKE3 {blake3})\n", file.display()),
    ))
}

/// How much of a file is in memory at a time.
const PART: u64 = 8 * 1024 * 1024;

/// A file of the drive from its first byte to its last, a part at a time. When somebody stores another version meanwhile, the next part is an
/// error and not a piece of the other one.
struct OneVersion<'a> {
    drive: &'a dyn Drive,
    key: &'a str,
    size: u64,
    version: Precondition,
    /// The first byte that was not asked for yet.
    next: u64,
    part: std::io::Cursor<Vec<u8>>,
}

impl<'a> OneVersion<'a> {
    fn of(drive: &'a dyn Drive, key: &'a str) -> Result<OneVersion<'a>> {
        let info = drive.head(key).map_err(|why| match why {
            DriveError::NotFound { .. } => anyhow!("the drive has no {key}"),
            why => why.into(),
        })?;
        let etag = info.etag.ok_or_else(|| anyhow!("{key}: the drive does not say which version this is"))?;
        Ok(OneVersion {
            drive,
            key,
            size: info.size,
            version: Precondition::Matches(etag),
            next: 0,
            part: std::io::Cursor::new(Vec::new()),
        })
    }
}

impl Read for OneVersion<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = self.part.read(into)?;
        if read > 0 || into.is_empty() || self.next >= self.size {
            return Ok(read);
        }
        let last = (self.next + PART).min(self.size) - 1;
        let range = ByteRange {
            start: self.next,
            end: Some(last),
        };
        let part = self.drive.get_range_if(self.key, range, &self.version).map_err(std::io::Error::other)?;
        if part.len() as u64 != last + 1 - self.next {
            return Err(std::io::Error::other(format!("{}: a part came in another length", self.key)));
        }
        self.next = last + 1;
        self.part = std::io::Cursor::new(part);
        self.part.read(into)
    }
}

fn ls(drive: &SpaceDrive, args: &Args) -> Result<Output> {
    let prefix = args.rest().first().map_or("", String::as_str);
    let objects = azul_storage::ops::list_all(drive.files().as_ref(), prefix)?;
    Ok(files::listed(prefix, &objects))
}

fn rm(drive: &SpaceDrive, args: &Args) -> Result<Output> {
    let key = args.rest().first().ok_or_else(|| anyhow!("azdrive cloud rm <key>"))?;
    match drive.files().delete(key) {
        Ok(()) | Err(DriveError::NotFound { .. }) => {}
        Err(why) => return Err(why.into()),
    }
    Ok((json!({"ok": true, "key": key, "encrypted": true}), format!("deleted {key}\n")))
}

/// One pass of the sync of AzDrive, for `azctl test native`.
#[cfg(feature = "test-hooks")]
fn sync(settings: &Settings, args: &Args) -> Result<Output> {
    use azcloud_kit::sync::session::{AutoDownload, SyncSession, SyncSetup};
    let state = open_state(settings, args)?;
    let name = state.device(args.value("--device-name"))?.name;
    let folder = super::folder::folder_to_sync(&state, args)?;
    with_device(settings, args, |device| {
        let (space, drive) = drive_of(device, settings, args)?;
        let keys = keys_first(device, space, &drive);
        let mut setup = SyncSetup::new(drive.id(), "", &folder);
        setup.auto_download = AutoDownload::Everything;
        let pairing = setup.state_dir(&state.sync_dir());
        let asks = drive.clone();
        let session = SyncSession::named(setup, pairing, &name, Arc::clone(drive.files()) as Arc<dyn Drive>)
            .with_restores(Arc::new(move || asks.restore_notice()));
        let done = super::folder::one_pass(session, &folder)?;
        if done.0["ok"] == json!(false) {
            if let Err(out @ Fault::SignedOut(_)) = device.renew() {
                return Err(out.into());
            }
        }
        Ok(with_note(done, &keys))
    })
}

#[cfg(test)]
#[path = "servers_test.rs"]
mod servers_test;

//! `azdrive cloud new-key`: for a computer that is in the account and does not have the key of its person.
//!
//! Example: Bob, a second owner, has let Anna's new laptop in after all her computers were stolen. The laptop reads the list of the account and can open
//! nothing. With her paper it finds her key again (`--paper`), and nothing is lost. When she has no paper either, it makes the next key, and the files
//! that only she could open stay closed until she finds an old paper one day.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use azcloud_kit::{
    devices::{Cards, FoundKey, HerPaper, MadeKey, OldDevices, Paper, StillComes, StillHas, ThisDevice, WhoHasHerKey, Wipe},
    state::OutFile,
};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    args::Args,
    servers::{files_on_them, starts_later, text_in, write_secret},
    Output,
};

pub(super) fn new_key(device: &ThisDevice, args: &Args) -> Result<Output> {
    match (args.path("--paper"), args.path("--contacts")) {
        (Some(file), None) => {
            let paper = Paper::read(&secret_in(&file)?).with_context(|| format!("{}", file.display()))?;
            found(device.finds_her_key(StillHas::Paper(&paper))?)
        }
        (None, Some(file)) => {
            let cards = Cards::read(&secret_in(&file)?).with_context(|| format!("{}", file.display()))?;
            found(device.finds_her_key(StillHas::Cards(&cards))?)
        }
        (Some(_), Some(_)) => bail!("the paper alone is enough: give --paper or --contacts. Nothing was done"),
        (None, None) => makes(device, args),
    }
}

fn secret_in(file: &Path) -> Result<Zeroizing<String>> {
    Ok(Zeroizing::new(text_in(file)?))
}

fn found(found: FoundKey) -> Result<Output> {
    match found {
        FoundKey::OfToday => Ok((json!({"ok": true, "key": "of_today"}), String::from("this computer has your key now\n"))),
        FoundKey::Older { opened } => {
            let opened: Vec<String> = opened.iter().map(ToString::to_string).collect();
            let text = match opened.len() {
                0 => String::from("this paper has an older key of yours, and it opens nothing that was closed\n"),
                1 => String::from("this paper has an older key of yours. One place for files is open again, on every device of yours\n"),
                more => format!("this paper has an older key of yours. {more} places for files are open again, on every device of yours\n"),
            };
            Ok((json!({"ok": true, "key": "older", "opened": opened}), text))
        }
        FoundKey::OlderWithoutToday => bail!(
            "this paper has an older key of yours, and this computer does not have the one of today. Make a new key first (azdrive cloud new-key \
             --recovery-out FILE --yes), then run this command again with the same paper"
        ),
    }
}

fn makes(device: &ThisDevice, args: &Args) -> Result<Output> {
    let others = match (args.on("--lock-others"), args.on("--erase")) {
        (false, false) => OldDevices::Stay,
        (true, false) => OldDevices::Out { wipe: Wipe::Keep },
        (true, true) => OldDevices::Out { wipe: Wipe::Erase },
        (false, true) => bail!("--erase is for the devices that --lock-others takes out. Nothing was done"),
    };
    let new_paper = args.path("--recovery-out");
    if !args.on("--yes") {
        let paper = match new_paper {
            Some(_) => "You get a new paper with it.",
            None => "The paper that you have stays the one that brings you back; when you have none, add --recovery-out FILE for a new one.",
        };
        bail!(
            "this makes a new key for you. The files that only you could open stay closed until you find a paper of yours, so look for one first \
             (azdrive cloud new-key --paper FILE). Files that others have too open again. {paper} Nothing was done; with --yes it is"
        );
    }
    let prepared = |file: PathBuf| OutFile::prepare(&file).with_context(|| format!("{}", file.display()));
    let new_paper = new_paper.map(prepared).transpose()?;
    // The text comes only when a new paper was asked for.
    let print = |text: &str| new_paper.iter().try_for_each(|file| write_secret(file, text));
    let paper = if new_paper.is_some() { HerPaper::New } else { HerPaper::Stays };
    let file = new_paper.as_ref().map(|file| file.path().display().to_string());
    Ok(match device.makes_her_key(paper, others, print)? {
        MadeKey::Made { paper, files, still_come } => {
            let from = paper.and_then(starts_later);
            let mut text = String::from("you have a new key. What others have too opens as soon as one of their computers is on.\n");
            if let Some(file) = &file {
                text.push_str(&format!("Print the paper in {file}, keep it apart from this computer, then delete the file."));
                match &from {
                    Some(from) => text.push_str(&format!(" It counts from {from} on.\n")),
                    None => text.push('\n'),
                }
            }
            let mut value = json!({"ok": true, "made": true, "recovery_code_file": file, "paper_counts_from": from, "still_come": coming(&still_come)});
            match others {
                OldDevices::Stay => {}
                OldDevices::Out { wipe } => {
                    let (files, files_go_from, on_them) = files_on_them(files, wipe);
                    text.push_str(&format!("Your other devices are out.\n{on_them}"));
                    value["files"] = json!(files);
                    value["files_go_from"] = json!(files_go_from);
                }
            }
            for StillComes { device, until } in still_come {
                let until = azul_storage::time::iso8601(until.as_secs());
                text.push_str(&format!(
                    "Device {device} comes in on {until}, and this computer cannot stop it. When it is not yours, ask an owner of the account to stop it \
                     before that.\n"
                ));
            }
            (value, text)
        }
        MadeKey::OnlyLocked => (
            json!({"ok": true, "made": false, "recovery_code_file": Value::Null, "paper_counts_from": Value::Null}),
            String::from(
                "your other devices are out. The servers do not know the time now, so there is no new key yet: run the command again later, without \
                 --lock-others\n",
            ),
        ),
        MadeKey::NotMade(who) => bail!("{}. No key was made", has_it(who)),
    })
}

/// The devices that wait, for a program.
fn coming(still_come: &[StillComes]) -> Vec<Value> {
    let row = |StillComes { device, until }: &StillComes| json!({"device": device.to_string(), "until": azul_storage::time::iso8601(until.as_secs())});
    still_come.iter().map(row).collect()
}

fn has_it(who: WhoHasHerKey) -> String {
    match who {
        WhoHasHerKey::ThisComputer => String::from("this computer has your key already"),
        WhoHasHerKey::AnotherOfHers => String::from(
            "another device of yours is in the account and has your key. Open AzDrive there once, and this computer gets it. When you do not have that device \
             any more, run this again with --lock-others",
        ),
        WhoHasHerKey::OneThatComes { until } => {
            let until = azul_storage::time::iso8601(until.as_secs());
            format!(
                "a computer comes in with your paper or your cards, and it has your key from {until} on. When it is not yours, somebody else has your paper: \
                 run this again with --lock-others and --recovery-out FILE, for a new one"
            )
        }
    }
}

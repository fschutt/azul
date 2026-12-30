//! What a person sees and saves when a stranger wrote it: the names of files, the title and the message of a link.

use std::collections::BTreeSet;

use azlin_beneath::name::System;
use azlin_beneath::{Meaning, NameRead, SharedName};
use azlin_escalate_e56::damage::damaged;
use azlin_escalate_e56::texts::{misleads, names, signs};
use azlin_escalate_e56::{check, Dice, Fault};
use azlin_linkkit::names::plain;
use azlin_linkkit::text::{
    open_message, open_title, seal_message, seal_title, NoText, MESSAGE_MOST, TITLE_MOST,
};
use azlin_requests::SentName;

/// One run names everything that is wrong, and not only the first of it.
fn none_of(what: &str, wrong: &[String]) -> Result<(), Fault> {
    check(&format!("{what}: {wrong:#?}"), wrong.is_empty())
}

/// Every hostile name, and a harmless one with each sign that misleads in the middle.
fn texts() -> Vec<String> {
    let mut texts = names();
    texts.extend(signs().map(|sign| format!("inv{sign}oice.pdf")));
    texts
}

/// Why a visitor should not save a file under this name, on any of his computers.
fn trouble(name: &str) -> Option<String> {
    if let Some(sign) = misleads(name) {
        return Some(format!("U+{:04X} is in it", u32::from(sign)));
    }
    name.split('/').find_map(|part| {
        let shared = match SharedName::new(part) {
            Ok(shared) => shared,
            Err(why) => return Some(why.to_string()),
        };
        match shared.meaning() {
            Meaning::Ordinary => {}
            // Whoever opens the folder with a program that knows Git starts what stands in there.
            Meaning::Repository => return Some(String::from("it is a repository")),
        }
        System::ALL.into_iter().find_map(|system| {
            let problem = shared.on(system).err()?;
            Some(format!("{}: {}", system.label(), problem.reason()))
        })
    })
}

/// Whoever makes a link names its files. The visitor saves them, and each lies in the folder that he chose, under a
/// name that every computer takes and that no program reads as its settings.
#[test]
fn a_file_of_a_link_is_saved_as_a_plain_file() -> Result<(), Fault> {
    let written = texts();
    let saved = plain(written.iter().map(String::as_str));
    check("each has a name", saved.len() == written.len())?;
    let wrong: Vec<String> = written
        .iter()
        .zip(&saved)
        .filter_map(|(written, saved)| {
            let why = trouble(saved)?;
            let short: String = written.chars().take(40).collect();
            Some(format!("{short:?}: {why}"))
        })
        .collect();
    none_of("files that a visitor should not save", &wrong)?;
    let different: BTreeSet<String> = saved.iter().map(|name| name.to_lowercase()).collect();
    check(
        "no file takes the place of another",
        different.len() == saved.len(),
    )
}

/// A title is one line and a message has several, and both show what is in them. *Example:* a person reads "Your
/// bill". Behind it stands, in signs that no screen shows, an order for a program that reads the title for her.
#[test]
fn the_title_and_the_message_of_a_link_show_themselves() -> Result<(), Fault> {
    let mut dice = Dice::new(5_401);
    let key = [7; 32];
    let mut wrong = Vec::new();
    for text in texts() {
        let short: String = text.chars().take(40).collect();
        match seal_title(&key, &text, dice.entropy()) {
            Err(why) => {
                check("only a long one is refused", text.len() > TITLE_MOST)?;
                check("and it says so", why == NoText::TooLong)?;
            }
            Ok(sealed) => {
                let shown = open_title(&key, &sealed).unwrap_or_default();
                if let Some(sign) = misleads(&shown) {
                    let code = u32::from(sign);
                    wrong.push(format!("the title {short:?}: U+{code:04X} is in it"));
                }
            }
        }
        match seal_message(&key, &text, dice.entropy()) {
            Err(why) => {
                check("only a long one is refused", text.len() > MESSAGE_MOST)?;
                check("and it says so", why == NoText::TooLong)?;
            }
            Ok(sealed) => {
                // A message may have lines, in each of the ways to begin one.
                let shown = open_message(&key, &sealed).unwrap_or_default();
                let shown = shown.replace(['\n', '\u{2028}', '\u{2029}'], " ");
                if let Some(sign) = misleads(&shown) {
                    let code = u32::from(sign);
                    wrong.push(format!("the message {short:?}: U+{code:04X} is in it"));
                }
            }
        }
    }
    none_of("texts that say more than they show", &wrong)
}

/// A stranger sends a file into a request, or another program writes a name into a shared folder. The list on the
/// screen shows each sign that nobody would see, also for a name that is put on no disk.
#[test]
fn a_name_that_is_shown_has_no_hidden_sign() -> Result<(), Fault> {
    let mut dice = Dice::new(5_402);
    let mut rows: Vec<Vec<u8>> = Vec::new();
    for text in texts() {
        match SentName::new(&text) {
            Ok(name) => rows.push(name.as_sent().to_vec()),
            Err(_) => check(
                "it is empty or too long",
                text.is_empty() || text.len() > 255,
            )?,
        }
    }
    let good = "Rechnung für Müller.pdf".as_bytes();
    rows.extend(damaged(good, &mut dice)?.into_iter().map(|case| case.bytes));
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            let shown = match SharedName::read(row) {
                NameRead::Good(name) => name.shown(),
                NameRead::Bad(name) => name.shown,
            };
            let sign = misleads(&shown)?;
            Some(format!("U+{:04X} in {shown:?}", u32::from(sign)))
        })
        .collect();
    none_of("names with a sign that nobody sees", &wrong)
}

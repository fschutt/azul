//! A second person comes into the account, gets the files, and loses them again.
//!
//! | step | what has to come of it |
//! |---|---|
//! | Anna invites Bob, and Bob looks at the invitation without saying yes | nothing is written down on his computer |
//! | Bob answers, and Anna types other words than Bob's screen shows | she signs nothing |
//! | she types the right ones, and Bob ends it with the text that he gets | he is in the account, each of the two sees both names, and he has no file yet |
//! | Anna shares her files with him, and he syncs | he has the folder, byte for byte |
//! | he writes a file | Anna has it |
//! | she takes the files away from him, then writes a new one | he gets neither the new file nor an old one, and he is still in the account |
//! | she takes him out of the account | the storage knows his computer no longer, and hers goes on |
//!
//! That he gets the files in the middle makes the end count: a node that refuses everybody would pass the last two steps alone.

use std::path::Path;
use std::time::Instant;

use azlin_proto::outcome::Evidence;
use azlin_proto::units::ByteSize;
use serde_json::Value;

use super::computers::{Computer, Why};
use super::devices::{got_nothing, refused, since, Household, Lines, SECRET};
use super::joining::Shown;
use super::tree::{self, Tree};
use super::Bench;

/// What Anna writes when Bob has lost the files.
const LATER: &str = "after bob.bin";

/// The test.
///
/// # Errors
/// A step does not come to what the table above says.
pub async fn round(bench: &mut Bench<'_>, program: &Path, round: u32) -> Result<Evidence, String> {
    let mut house = Household::new(bench, program, format!("colleagues-{round}")).await?;
    let lines = Lines::to(&house.bench.nodes)?;
    let text = format!("colleagues {round}");

    let anna = house.signs_up("anna's laptop").await?;
    tree::first(&anna.folder(), &text)?;
    house.syncs_until_done(&anna, &lines).await?;

    let bob = house.computer("bob's laptop").await?;
    comes_in(&anna, &bob).await?;
    for who in [&anna, &bob] {
        are_there(who, &["Anna", "Bob"]).await?;
    }
    let came = bob.asks("ls", &[]).await?;
    refused(
        "ls of somebody with whom nothing is shared",
        &came,
        &[Why::Other],
    )?;

    let said = anna.does("share", &["Bob", "--as", "editor"]).await?;
    if said["stands"] != "editor" {
        return Err(format!("Bob has to be an editor at once: {said}"));
    }
    house.same_on_both(&anna, &bob, &lines).await?;
    tree::write(&bob.folder(), "from bob.bin", ByteSize::mb(1), &text)?;
    let both = house.same_on_both(&bob, &anna, &lines).await?;
    if !both.has("from bob.bin") {
        return Err("what Bob wrote is not in his own folder".to_string());
    }

    anna.does("share", &["Bob", "--end", "--yes"]).await?;
    tree::write(&anna.folder(), LATER, SECRET, &text)?;
    house.syncs_until_done(&anna, &lines).await?;
    // A pass of the sync only says that it did not do everything.
    let reasons = [Why::Other, Why::Unfinished];
    let asked = has_nothing(&house, &bob, &lines, &reasons).await?;
    bob.does("refresh", &[]).await?;

    anna.does("people", &["remove", "Bob", "--yes"]).await?;
    let came = bob.asks("refresh", &[]).await?;
    refused("refresh of somebody who is out", &came, &[Why::SignedOut])?;
    let again = has_nothing(&house, &bob, &lines, &[Why::SignedOut]).await?;
    are_there(&anna, &["Anna"]).await?;
    let more = Tree::of(&anna.folder())?;
    house.syncs_until_done(&anna, &lines).await?;
    more.same_as(&Tree::of(&anna.folder())?)
        .map_err(|why| format!("Anna's folder, after Bob was taken out: {why}"))?;
    house.the_old_door_is_gone().await?;
    let detail = format!(
        "{} files for two people, {} questions refused after that",
        both.files(),
        asked + again
    );
    Evidence::looked(both.files(), "files", detail)
}

/// Bob comes in with an invitation of Anna.
///
/// # Errors
/// He does not, or something was signed before both had said yes to it.
async fn comes_in(anna: &Computer, bob: &Computer) -> Result<(), String> {
    let line = path(anna, "for-bob.txt");
    let (paper, answer, welcome) = (
        path(bob, "paper.txt"),
        path(bob, "answer.txt"),
        path(anna, "welcome.txt"),
    );
    let invite = ["invite", "--name", "Bob", "--out", &line];
    anna.does("people", &invite).await?;

    let looks = ["come", "--invitation", &line];
    let came = bob.asks("people", &looks).await?;
    refused(
        "an invitation to which nobody said yes",
        &came,
        &[Why::Other],
    )?;
    let ends = ["come", "--code-file", &answer];
    let came = bob.asks("people", &ends).await?;
    refused("the end of what was never begun", &came, &[Why::Other])?;

    let answers = [
        "come",
        "--invitation",
        &line,
        "--recovery-out",
        &paper,
        "--out",
        &answer,
        "--yes",
    ];
    let said = bob.does("people", &answers).await?;
    let words = said["words"].as_str().map(String::from);
    let words = words.ok_or_else(|| format!("Bob has no words to read aloud: {said}"))?;
    let shown = Shown {
        code: String::new(),
        words,
    };

    let other = shown.other_words()?;
    let wrong = ["let-in", "--code-file", &answer, "--words", &other];
    let came = anna.asks("people", &wrong).await?;
    refused("let-in with other words", &came, &[Why::Other])?;
    let right = [
        "let-in",
        "--code-file",
        &answer,
        "--words",
        &shown.words,
        "--out",
        &welcome,
    ];
    anna.does("people", &right).await?;
    let ends = ["come", "--code-file", &welcome];
    let said = bob.does("people", &ends).await?;
    let account = anna.does("status", &[]).await?;
    if said["account"].is_string() && said["account"] == account["account"] {
        Ok(())
    } else {
        Err(format!("Bob is in {said}, and Anna in {account}"))
    }
}

fn path(computer: &Computer, name: &str) -> String {
    computer.beside(name).display().to_string()
}

/// Compares the list of the people that `who` shows with these names.
///
/// # Errors
/// One is missing, has no name, or is too many.
async fn are_there(who: &Computer, names: &[&str]) -> Result<(), String> {
    let said = who.does("people", &[]).await?;
    let rows = said["people"].as_array();
    let rows = rows.ok_or_else(|| format!("{} people: no list in {said}", who.name()))?;
    let name = |row: &Value| {
        let name = row["name"].as_str();
        name.map_or_else(|| row.to_string(), String::from)
    };
    let mut shown: Vec<String> = rows.iter().map(name).collect();
    shown.sort_unstable();
    if shown == names {
        Ok(())
    } else {
        Err(format!(
            "{} shows the people {shown:?}, and there are {names:?}",
            who.name()
        ))
    }
}

/// Bob asks for everything, and his folder has to stay as it is. The answer is how many questions that were.
///
/// # Errors
/// He got something, or he heard another reason than one of `reasons`.
async fn has_nothing(
    house: &Household<'_, '_>,
    bob: &Computer,
    lines: &Lines,
    reasons: &[Why],
) -> Result<usize, String> {
    let before = Tree::of(&bob.folder())?;
    let stolen = bob.beside("stolen.bin");
    let into = stolen.display().to_string();
    let folder = bob.folder().display().to_string();
    let questions: [(&str, &[&str]); 4] = [
        ("ls", &[]),
        ("down", &[LATER, &into]),
        // he had this one, and wrote another one himself
        ("down", &["film.bin", &into]),
        ("sync", &[&folder]),
    ];
    for (verb, more) in questions {
        let (started, at) = (Instant::now(), lines.counted());
        let came = bob.asks(verb, more).await?;
        let moved = since(at, lines.counted());
        house.say(bob, verb, &came, moved, started.elapsed())?;
        got_nothing(verb, &came, reasons, moved, &stolen)?;
    }
    before
        .same_as(&Tree::of(&bob.folder())?)
        .map_err(|why| format!("the folder of somebody who lost the files changed: {why}"))?;
    Ok(questions.len())
}

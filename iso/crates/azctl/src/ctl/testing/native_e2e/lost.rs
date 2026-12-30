//! Every computer of a person is stolen, and she comes back with her paper.
//!
//! | step | what has to come of it |
//! |---|---|
//! | a new computer reads the paper, and she has not said yes | nothing happens, and the old ones go on |
//! | she says yes | the storage has taken the new computer, and says when its wait ends |
//! | the two old computers ask for everything | both are refused at once, and no file on them changes |
//! | the new one asks for the files | not before its wait is over |
//! | she runs the same command again, as after a restart | the same end of the wait: the computer has kept its keys |
//!
//! The wait is two days by the clock of the storage, and nothing makes it shorter. So no test with real servers sees its end. What comes then
//! is tested with a real log and another clock in `way_back_test.rs` of azlin-cloud-kit.

use std::path::Path;

use azlin_proto::outcome::Evidence;

use super::computers::{Computer, Why};
use super::devices::{refused, Household, Lines};
use super::tree::{self, Tree};
use super::Bench;

/// The test.
///
/// # Errors
/// A step does not come to what the table above says.
pub async fn round(bench: &mut Bench<'_>, program: &Path, round: u32) -> Result<Evidence, String> {
    let mut house = Household::new(bench, program, format!("lost-{round}")).await?;
    let lines = Lines::to(&house.bench.nodes)?;
    let laptop = house.signs_up("laptop").await?;
    tree::first(&laptop.folder(), &format!("lost {round}"))?;
    house.syncs_until_done(&laptop, &lines).await?;
    let (phone, _) = house.joins(&laptop, "phone").await?;
    let files = house.same_on_both(&laptop, &phone, &lines).await?;

    let new = house.computer("new laptop").await?;
    let paper = laptop.beside("recovery.txt").display().to_string();
    let came = new.asks("recover", &["--paper", &paper]).await?;
    refused(
        "recover before she has said yes to it",
        &came,
        &[Why::Other],
    )?;
    for old in [&laptop, &phone] {
        old.does("refresh", &[]).await?;
    }

    let until = waits_until(&new, &paper).await?;
    for old in [&laptop, &phone] {
        for (verb, more) in [
            ("refresh", None),
            ("ls", None),
            ("sync", Some(old.folder())),
        ] {
            let folder = more.map(|folder| folder.display().to_string());
            let more: Vec<&str> = folder.iter().map(String::as_str).collect();
            let came = old.asks(verb, &more).await?;
            let what = format!("{verb} of the stolen {}", old.name());
            refused(&what, &came, &[Why::SignedOut])?;
        }
        files
            .same_as(&Tree::of(&old.folder())?)
            .map_err(|why| format!("the folder of the stolen {} changed: {why}", old.name()))?;
    }
    let came = new.asks("ls", &[]).await?;
    refused(
        "ls of a computer whose wait is not over",
        &came,
        &[Why::Other],
    )?;
    let again = waits_until(&new, &paper).await?;
    if again != until {
        return Err(format!(
            "the new computer waits until {until}, and when it is asked once more, until {again}"
        ));
    }
    house.the_old_door_is_gone().await?;
    let detail = format!("two computers are out, and the new one waits until {until}");
    Evidence::looked(files.files(), "files", detail)
}

/// Comes back with the paper. The answer is the end of the wait.
///
/// # Errors
/// The storage does not take it, or the new computer is in at once.
async fn waits_until(new: &Computer, paper: &str) -> Result<String, String> {
    let said = new.does("recover", &["--paper", paper, "--yes"]).await?;
    let until = said["waits_until"].as_str().map(String::from);
    until.ok_or_else(|| format!("whoever finds the paper would be in at once: {said}"))
}

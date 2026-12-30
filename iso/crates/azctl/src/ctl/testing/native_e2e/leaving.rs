//! What the list of the devices says, and a computer that signs itself out.
//!
//! | step | what has to come of it |
//! |---|---|
//! | the person looks at her devices on another computer | each one has the name that it got when it came in, and no server knows it |
//! | the tablet signs out, and she has not said yes | nothing happens |
//! | the tablet signs out | its files are as they were, and in the folder of the program is no key and no number of the account |
//! | the person looks at her devices | the tablet is not there any more |

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::computers::{Came, Computer, Why};
use super::tree::Tree;

/// How long the list may be behind: the node that is asked can be another one than the one that took the entry.
const BEHIND: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_millis(500);

/// Compares the list that `who` shows with the names of the devices.
///
/// # Errors
/// One is missing, has no name, or is too many.
pub async fn are_called(who: &Computer, names: &[&str]) -> Result<(), String> {
    let mut wanted: Vec<String> = names.iter().map(|name| String::from(*name)).collect();
    wanted.sort_unstable();
    let began = Instant::now();
    loop {
        let shown = shown_by(who).await?;
        if shown == wanted {
            return Ok(());
        }
        if began.elapsed() > BEHIND {
            return Err(format!(
                "{} shows the devices {shown:?}, and there are {wanted:?}",
                who.name()
            ));
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// The names in the list of the devices, in the order of the letters. One without a name stands there with its whole row.
async fn shown_by(who: &Computer) -> Result<Vec<String>, String> {
    let said = who.does("devices", &[]).await?;
    let rows = said["devices"].as_array();
    let rows = rows.ok_or_else(|| format!("{} devices: no list in {said}", who.name()))?;
    let shown = |row: &Value| {
        row["name"]
            .as_str()
            .map_or_else(|| row.to_string(), String::from)
    };
    let mut shown: Vec<String> = rows.iter().map(shown).collect();
    shown.sort_unstable();
    Ok(shown)
}

/// `leaves` signs itself out, and `stays` belongs to the same person.
///
/// # Errors
/// Something of the table above is not so.
pub async fn signs_out(leaves: &Computer, stays: &Computer) -> Result<(), String> {
    let name = leaves.name();
    let state = leaves.beside("state");
    let account = leaves.does("status", &[]).await?;
    let account = account["account"].as_str().map(String::from);
    let account = account.ok_or_else(|| format!("{name} status: no number of the account"))?;
    let before = Tree::of(&leaves.folder())?;

    not_done(&leaves.asks("sign-out", &[]).await?)?;
    leaves
        .does("refresh", &[])
        .await
        .map_err(|why| format!("{name} asked first and did nothing, and yet it is out: {why}"))?;
    if files_with(&state, &account)?.is_empty() {
        return Err(format!(
            "{name} is in the account, and its number is in no file of the program: this test would see no key either"
        ));
    }

    leaves.does("sign-out", &["--yes"]).await?;
    let still = files_with(&state, &account)?;
    if !still.is_empty() {
        return Err(format!(
            "{name} has signed out, and the account is still in {still:?}"
        ));
    }
    before
        .same_as(&Tree::of(&leaves.folder())?)
        .map_err(|why| format!("the folder of a computer that signed out changed: {why}"))?;
    not_done(&leaves.asks("devices", &[]).await?)?;
    are_called(stays, &[stays.name()]).await
}

/// # Errors
/// The command did its work, or it says that a server has refused it.
fn not_done(came: &Came) -> Result<(), String> {
    match came {
        Came::NotDone {
            why: Why::Other, ..
        } => Ok(()),
        other => Err(format!(
            "it must say what is missing and do nothing: {other:?}"
        )),
    }
}

/// The files below `folder` that have this text in them.
///
/// # Errors
/// The disk.
fn files_with(folder: &Path, text: &str) -> Result<Vec<String>, String> {
    let fault = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).map_err(|e| fault(&folder, e))? {
            let entry = entry.map_err(|e| fault(&folder, e))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| fault(&path, e))?;
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let bytes = std::fs::read(&path).map_err(|e| fault(&path, e))?;
                if bytes
                    .windows(text.len())
                    .any(|part| part == text.as_bytes())
                {
                    found.push(path.display().to_string());
                }
            }
        }
    }
    Ok(found)
}

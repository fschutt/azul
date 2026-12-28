//! `azci native server --defender full|jobs-left-out`: what Microsoft Defender does with the folder in which azci runs the programs of other machines. The person at
//! the machine decides: by default Defender looks at every file there. With `jobs-left-out` it leaves out exactly this folder, after a yes at the
//! keyboard. Where a company sets Defender, azci says so and leaves it as it is.

use std::{
    io::{BufRead, IsTerminal, Read},
    time::Duration,
};

use crate::{
    machine_check::{self, Facts, Switch, Watch},
    windows_setup::{is_yes, powershell},
};

const SCRIPT: &str = include_str!("windows_defender.ps1");
const TIME: Duration = Duration::from_secs(120);

/// What a person can choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Full,
    JobsLeftOut,
}

impl Choice {
    pub fn of(word: &str) -> Option<Choice> {
        match word {
            "full" => Some(Choice::Full),
            "jobs-left-out" => Some(Choice::JobsLeftOut),
            _ => None,
        }
    }

    /// What this choice means on a machine that stands like this.
    fn on(self, facts: &Facts) -> Next {
        let Some(watch) = facts.defender_jobs else { return Next::NotKnown };
        match (self, watch) {
            (_, Watch::SetByCompany) => Next::Company,
            (_, Watch::MoreLeftOut) => Next::MoreLeftOut,
            (Choice::Full, Watch::Full) | (Choice::JobsLeftOut, Watch::JobsLeftOut) => Next::AlreadySo,
            (Choice::Full, Watch::JobsLeftOut) => Next::TakeBack,
            (Choice::JobsLeftOut, Watch::Full) => match facts.defender {
                Some(Switch::On) => Next::Ask,
                Some(Switch::Off) => Next::DefenderOff,
                None => Next::NotKnown,
            },
        }
    }
}

/// What azci does about a choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Next {
    /// The exception is made after a yes.
    Ask,
    TakeBack,
    AlreadySo,
    Company,
    MoreLeftOut,
    DefenderOff,
    NotKnown,
}

const REFUSED: &str = "Nothing was changed";

pub fn choose(choice: Choice) -> Result<(), String> {
    let facts = machine_check::here()?;
    let folder = facts.jobs_folder.clone().unwrap_or_else(|| "the folder of the jobs".to_string());
    match choice.on(&facts) {
        Next::Ask => {
            if !std::io::stdin().is_terminal() {
                return Err(format!("this needs a yes at the keyboard. {REFUSED}"));
            }
            crate::say(&format!("Defender will not look at {folder} any more. A harmful program that a job brings there is then not found by Defender. The locks of azci stay as they are."));
            crate::say("Leave this folder out? y or n");
            let mut line = String::new();
            std::io::stdin().lock().take(16).read_line(&mut line).map_err(|e| e.to_string())?;
            if !is_yes(&line) {
                crate::say("Defender goes on looking at every file");
                return Ok(());
            }
            powershell(SCRIPT, &["-LeaveOut"], TIME)?;
            seen(Watch::JobsLeftOut)?;
            crate::say("Defender leaves this folder out. To take that back: azci native server --defender full");
            Ok(())
        }
        Next::TakeBack => {
            powershell(SCRIPT, &["-Back"], TIME)?;
            seen(Watch::Full)?;
            crate::say("Defender looks at every file again");
            Ok(())
        }
        Next::AlreadySo => {
            crate::say(match choice {
                Choice::Full => "Defender looks at every file already",
                Choice::JobsLeftOut => "Defender leaves the folder of the jobs out already",
            });
            Ok(())
        }
        Next::Company => Err(format!("your company sets Defender on this machine: ask its administrators. {REFUSED}")),
        Next::MoreLeftOut => Err(format!("somebody told Defender to leave out more than {folder}, and this folder with it. azci did not do that: look under Windows Security, Exclusions. {REFUSED}")),
        Next::DefenderOff => Err(format!("Defender does not run here. {REFUSED}")),
        Next::NotKnown => Err(format!("what Defender leaves out is not known here: start this line in a PowerShell of an administrator. {REFUSED}")),
    }
}

/// Reads the machine again after a change.
fn seen(wanted: Watch) -> Result<(), String> {
    if machine_check::here()?.defender_jobs == Some(wanted) { Ok(()) } else { Err("Defender did not take the change: azci check --machine shows how it stands".to_string()) }
}

/// Takes out the exception that azci made, when there is one: a part of `azci native server --undo`.
pub fn undo() -> Result<(), String> {
    powershell(SCRIPT, &["-Undo"], TIME).map(|_| ()).map_err(|why| format!("the exception in Defender: {why}"))
}

#[cfg(test)]
#[path = "defender_set_test.rs"]
mod tests;

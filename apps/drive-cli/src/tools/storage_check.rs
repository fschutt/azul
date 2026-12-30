//! `azdrive storage check`: asks each server of the storage whether it is there, and names those that are silent.
//!
//! It asks for a while and not once, because one packet can get lost. When a server counts as silent is written in
//! [`azlin_contract::silent`]; AzDrive and AzWorkspace go by the same rule while they run.
//!
//! An answer says that a server is there. How it is, for example whether a disk is full, a server tells only its operator,
//! and `azctl status` shows it. So this command says "answers" and never "healthy".

use std::{collections::BTreeMap, time::Duration};

use azlin_contract::silent::{Heard, Miss, Network, Pace, Round, Verdict, Watch};
use serde_json::{json, Value};

use super::{
    exit::{self, Failure},
    plain, Ctx,
};

/// The most rounds. A server that answers now and then would hold the person for ever otherwise.
const ROUNDS: u32 = 6;

/// Who asks the servers.
pub trait Asks {
    /// Asks each server of the storage once, all at the same time. The name of a server is what a person can recognise it
    /// by, for example `1f03a6b2c4d5 at 192.0.2.7:4433`.
    ///
    /// It takes no longer than `longest`. Who has not answered by then is [`Heard::Nothing`], also a server that took the
    /// connection and then hangs. A longer round would count as a pause ([`Pace::round`]), and the server would never be
    /// named.
    ///
    /// # Errors
    ///
    /// No server is known, for example because this computer has no login.
    fn ask(&mut self, longest: Duration) -> Result<BTreeMap<String, Heard>, Failure>;
}

/// The time, for a test that does not want to wait.
pub trait Pauses {
    /// The time since some moment before the first call.
    fn now(&self) -> Duration;
    fn wait(&mut self, time: Duration);
}

/// The clock of this computer.
pub struct SystemPauses(std::time::Instant);

impl SystemPauses {
    #[must_use]
    pub fn new() -> SystemPauses {
        SystemPauses(std::time::Instant::now())
    }
}

impl Default for SystemPauses {
    fn default() -> SystemPauses {
        SystemPauses::new()
    }
}

impl Pauses for SystemPauses {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn wait(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// What the check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub verdict: Verdict<String>,
    /// What came of the last question to each server.
    pub servers: BTreeMap<String, Heard>,
    pub rounds: u32,
}

/// Asks until it is clear.
///
/// # Errors
///
/// No server is known.
pub fn check(asks: &mut dyn Asks, pauses: &mut dyn Pauses) -> Result<Checked, Failure> {
    let mut watch = Watch::new(Pace::BY_HAND);
    let mut rounds = 0;
    loop {
        rounds += 1;
        let at = pauses.now();
        let servers = asks.ask(Pace::BY_HAND.round)?;
        if servers.is_empty() {
            return Err(Failure::config("no-server", "storage check: no server of the storage is known"));
        }
        watch.take(Round { at, network: Network::NotKnown, servers: servers.clone() });
        let verdict = watch.verdict();
        let is_clear = match verdict {
            Verdict::AllAnswer | Verdict::Silent(_) | Verdict::NobodyAnswers(_) => true,
            // The network can come back while the person waits.
            Verdict::NotYet | Verdict::NoNetwork | Verdict::NotAllAsked(_) => false,
        };
        if is_clear || rounds == ROUNDS {
            return Ok(Checked { verdict, servers, rounds });
        }
        let took = pauses.now().saturating_sub(at);
        pauses.wait(Pace::BY_HAND.every.saturating_sub(took));
    }
}

impl Checked {
    /// A stable word for scripts.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self.verdict {
            Verdict::AllAnswer => "all-answer",
            Verdict::Silent(_) => "server-silent",
            Verdict::NobodyAnswers(Miss::NoAnswer) => "nobody-answers",
            Verdict::NobodyAnswers(Miss::NoProof) => "nobody-proves",
            Verdict::NotAllAsked(_) => "not-all-asked",
            Verdict::NoNetwork => "no-network",
            Verdict::NotYet => "server-unsteady",
        }
    }

    #[must_use]
    pub const fn exit(&self) -> i32 {
        match self.verdict {
            Verdict::AllAnswer => exit::OK,
            Verdict::Silent(_) | Verdict::NobodyAnswers(_) | Verdict::NotAllAsked(_) | Verdict::NoNetwork | Verdict::NotYet => {
                exit::TRY_LATER
            }
        }
    }

    fn sentence(&self) -> String {
        let all = self.servers.len();
        match &self.verdict {
            Verdict::AllAnswer if all == 1 => "the storage server answers".to_string(),
            Verdict::AllAnswer => format!("all {all} storage servers answer"),
            Verdict::Silent(silent) => format!("{} of {all} storage servers silent", silent.len()),
            Verdict::NobodyAnswers(Miss::NoAnswer) if all == 1 => {
                "the storage server does not answer this computer. It is off, or this network does not let the question through".to_string()
            }
            Verdict::NobodyAnswers(Miss::NoAnswer) => {
                format!("none of the {all} storage servers answers this computer. They are off, or this network does not let the questions through")
            }
            Verdict::NobodyAnswers(Miss::NoProof) => {
                // An update comes first: after one of the servers, it is what is missing most of the time.
                "somebody answers and does not prove to be a server of this storage. This azdrive may be too old for the servers: update it. Or this network answers in their place, with its login page for example".to_string()
            }
            Verdict::NotAllAsked(not_asked) => {
                format!("{} of {all} storage servers answer. The questions to the others did not leave this computer, for example because its network has no IPv6", all - not_asked.len())
            }
            Verdict::NoNetwork => "the questions did not leave this computer. Check its network".to_string(),
            Verdict::NotYet => format!("a storage server answered only some of {} questions", self.rounds),
        }
    }

    /// What came of a server, in the words for people and as the word for scripts.
    fn of_server(&self, name: &str, heard: Heard) -> (&'static str, &'static str) {
        let miss = match &self.verdict {
            Verdict::Silent(silent) => silent.iter().find(|(server, _)| server == name).map(|(_, miss)| *miss),
            Verdict::AllAnswer | Verdict::NobodyAnswers(_) | Verdict::NotAllAsked(_) | Verdict::NoNetwork | Verdict::NotYet => None,
        };
        match (miss, heard) {
            (Some(Miss::NoAnswer), _) => ("silent", "silent"),
            (Some(Miss::NoProof), _) | (None, Heard::NoProof) => ("does not prove who it is", "no-proof"),
            (None, Heard::Answer) => ("answers", "answers"),
            (None, Heard::Nothing) => ("did not answer the last question", "no-answer"),
            (None, Heard::NotAsked) => ("not asked", "not-asked"),
        }
    }

    /// The first line says it all, and then each server has one.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = format!("{}\n", self.sentence());
        for (name, heard) in &self.servers {
            let (words, _) = self.of_server(name, *heard);
            text.push_str(&format!("  {}: {words}\n", plain(name)));
        }
        text
    }

    /// One JSON object.
    #[must_use]
    pub fn json(&self) -> Value {
        let servers = self.servers.iter().map(|(name, heard)| {
            let (_, word) = self.of_server(name, *heard);
            json!({ "server": name, "state": word })
        });
        json!({
            "ok": self.exit() == exit::OK,
            "code": self.code(),
            "message": self.sentence(),
            "servers": servers.collect::<Vec<_>>(),
        })
    }
}

/// The command, with the one who asks handed in.
///
/// # Errors
///
/// No server is known, or not all of them answer. What was found is printed in both cases.
pub fn run(cx: &mut Ctx<'_, '_>, asks: &mut dyn Asks, pauses: &mut dyn Pauses) -> Result<(), Failure> {
    let checked = check(asks, pauses)?;
    if cx.settings.json {
        cx.print_json(&checked.json())?;
    } else {
        cx.print(&checked.text())?;
    }
    if checked.exit() == exit::OK {
        Ok(())
    } else {
        // The sentence stands in the output already.
        Err(Failure::new(checked.exit(), exit::REPORTED, checked.sentence()))
    }
}

#[cfg(test)]
#[path = "storage_check_test.rs"]
mod tests;

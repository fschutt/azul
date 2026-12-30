//! The upgrade of the mail server. The server does it by itself once it has begun, and the app only looks how far it is.
//!
//! ```text
//! the app      fetches the new version and sends it with `Bring`
//!              `Upgrade`                 from here on the connection may break
//! the server   copies the mail, tests the new version while nobody else reaches it, and opens it, or takes the old one back
//! the app      `Look`, every few seconds, until it ended
//! ```

use std::collections::BTreeSet;

use azlin_orders::send::Processor;

use crate::{
    mail_setup::MailServer,
    server_orders::{
        program::{Data, Done, Order, Stand, Step, Trouble, Upgrade, Version},
        watch::unreadable,
        Seen,
    },
    stalwart_plan::triple_for,
    timing::Pace,
    words::{Outcome, Words},
};

/// How many seconds pass between two looks.
const BETWEEN: u64 = 3;
/// A server that gives no answer for so many seconds is no longer waited for.
const SILENT: i64 = 600;
/// The most seconds that the app watches one upgrade. The copy of a large mailbox takes long, and the server tries a step again that failed.
const MOST: i64 = 4 * 3600;

/// A step of an upgrade, as a person sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpStep {
    Fetch,
    Copies,
    Tests,
    Opens,
    GoesBack,
}

/// The steps of an upgrade that goes well, in their order.
pub static WELL: [UpStep; 4] = [UpStep::Fetch, UpStep::Copies, UpStep::Tests, UpStep::Opens];

impl UpStep {
    /// A name that stays the same.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            UpStep::Fetch => "fetch",
            UpStep::Copies => "copies",
            UpStep::Tests => "tests",
            UpStep::Opens => "opens",
            UpStep::GoesBack => "goes-back",
        }
    }

    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            UpStep::Fetch => "azworkspace-upgrade-step-fetch",
            UpStep::Copies => "azworkspace-upgrade-step-copies",
            UpStep::Tests => "azworkspace-upgrade-step-tests",
            UpStep::Opens => "azworkspace-upgrade-step-opens",
            UpStep::GoesBack => "azworkspace-upgrade-step-goes-back",
        })
    }

    fn of(step: Step) -> UpStep {
        match step {
            Step::Copies => UpStep::Copies,
            Step::Tests => UpStep::Tests,
            Step::Opens => UpStep::Opens,
            Step::GoesBack => UpStep::GoesBack,
        }
    }
}

/// How a step is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    Running,
    /// The last try failed, and the server tries again.
    Again(Words),
    Done,
    Failed(Words),
}

/// How an upgrade ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The new version runs. The data from before it are in the folder `copy`.
    Upgraded { to: Version, copy: String },
    /// The old version runs again.
    WentBack { from: Version, why: BTreeSet<Trouble>, now: BTreeSet<Trouble>, data: Data },
}

impl Finish {
    /// What it came to, the most important line first.
    #[must_use]
    pub fn lines(&self) -> Vec<Words> {
        match self {
            Finish::Upgraded { to, copy } => vec![Words::new("azworkspace-upgrade-done").arg("release", to), Words::new("azworkspace-upgrade-backup-kept").arg("backup", copy)],
            Finish::WentBack { from, data, .. } => {
                let line = Words::new("azworkspace-upgrade-rolled-back").arg("version", from);
                match data {
                    Data::Untouched => vec![line],
                    Data::FromTheCopy { new } => vec![line, Words::new("azworkspace-upgrade-kept-data").arg("kept", new.as_str())],
                }
            }
        }
    }

    /// Why the new version did not stay.
    #[must_use]
    pub fn why(&self) -> Vec<Words> {
        match self {
            Finish::Upgraded { .. } => Vec::new(),
            Finish::WentBack { why, .. } => why.iter().map(trouble_words).collect(),
        }
    }

    /// What is worse than before although the old version runs again.
    #[must_use]
    pub fn worse(&self) -> Vec<Words> {
        match self {
            Finish::Upgraded { .. } => Vec::new(),
            Finish::WentBack { now, .. } => now.iter().map(trouble_words).collect(),
        }
    }
}

/// How far an upgrade is that this app does not watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Last {
    None,
    Works,
    Ended(Finish),
    NotKnown,
}

impl Last {
    #[must_use]
    pub fn of(stand: &Stand) -> Last {
        match &stand.upgrade {
            Upgrade::None => Last::None,
            Upgrade::Works { .. } => Last::Works,
            Upgrade::Done { to, copy, .. } => Last::Ended(Finish::Upgraded { to: *to, copy: copy.as_str().to_string() }),
            Upgrade::WentBack { from, why, now, data, .. } => Last::Ended(Finish::WentBack { from: *from, why: why.clone(), now: now.clone(), data: data.clone() }),
            Upgrade::NotKnown => Last::NotKnown,
        }
    }
}

/// Why nobody can say how an upgrade ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Not {
    /// It did not begin, and the mail server is as it was.
    Begun(Words),
    /// It began, and the server goes on with it. Only the connection to it is lost.
    Watched(Words),
}

/// A trouble as a sentence.
#[must_use]
pub fn trouble_words(trouble: &Trouble) -> Words {
    match trouble {
        Trouble::DoesNotStop => Words::new("azworkspace-upgrade-stop"),
        Trouble::NoCopy => Words::new("azworkspace-upgrade-trouble-copy"),
        Trouble::NotPutBack => Words::new("azworkspace-upgrade-trouble-put-back"),
        Trouble::NotWritten | Trouble::NotAtStart => Words::new("azworkspace-upgrade-trouble-service"),
        Trouble::Firewall => Words::new("azworkspace-upgrade-trouble-firewall"),
        Trouble::DoesNotStart => Words::new("azworkspace-upgrade-trouble-start"),
        Trouble::DoesNotAnswer => Words::new("azworkspace-upgrade-trouble-answer"),
        Trouble::PortClosed(port) => Words::new("azworkspace-upgrade-differs-port").arg("port", port),
        Trouble::PortsNotKnown => Words::new("azworkspace-check-ports-unknown"),
        Trouble::DomainGone(domain) => Words::new("azworkspace-upgrade-differs-domain").arg("domain", domain.as_str()),
        Trouble::KeyGone(selector) => Words::new("azworkspace-upgrade-differs-key").arg("selector", selector.as_str()),
    }
}

impl MailServer<'_> {
    /// Replaces the mail server by the version `to`, and watches until that ended.
    ///
    /// # Errors
    ///
    /// [`Not`] says whether it began.
    pub fn upgrade(&self, to: Version, pace: &dyn Pace, on_step: &mut dyn FnMut(UpStep, Mark)) -> Result<Finish, Not> {
        on_step(UpStep::Fetch, Mark::Running);
        if let Err(words) = self.begin(to) {
            on_step(UpStep::Fetch, Mark::Failed(words.clone()));
            return Err(Not::Begun(words));
        }
        on_step(UpStep::Fetch, Mark::Done);
        self.watch_upgrade(pace, on_step).map_err(Not::Watched)
    }

    fn begin(&self, to: Version) -> Outcome<()> {
        let brought = match self.look()?.brought {
            Seen::Known(brought) => brought.contains(&to),
            Seen::NotKnown => false,
        };
        if !brought {
            let Done::Machine(machine) = self.orders.mail(Order::LookAtMachine, &[])? else { return Err(unreadable()) };
            let processor = match machine.processor {
                Processor::X86_64 => "x86_64",
                Processor::Aarch64 => "aarch64",
            };
            self.bring(to, triple_for(processor)?)?;
        }
        let Done::UpgradeBegun = self.orders.mail(Order::Upgrade { to }, &[])? else { return Err(unreadable()) };
        Ok(())
    }

    /// Watches an upgrade that has begun until it ended.
    ///
    /// # Errors
    ///
    /// The server gave no answer for ten minutes (the words of the last one), or the upgrade still goes on after four hours
    /// (`azworkspace-upgrade-still`).
    pub fn watch_upgrade(&self, pace: &dyn Pace, on_step: &mut dyn FnMut(UpStep, Mark)) -> Outcome<Finish> {
        let began = pace.now();
        let mut answered = began;
        let mut at = UpStep::Copies;
        let mut last: Option<(UpStep, Mark)> = None;
        let mut mark = |step: UpStep, mark: Mark| {
            // most looks find what the one before them found
            if last.as_ref() != Some(&(step, mark.clone())) {
                last = Some((step, mark.clone()));
                on_step(step, mark);
            }
        };
        loop {
            match self.look() {
                Ok(stand) => {
                    answered = pace.now();
                    if let Upgrade::Works { step, trouble, .. } = &stand.upgrade {
                        let now = UpStep::of(*step);
                        ends(at, now, &mut mark);
                        at = now;
                        mark(now, trouble.first().map_or(Mark::Running, |trouble| Mark::Again(trouble_words(trouble))));
                    }
                    match Last::of(&stand) {
                        Last::Works => {}
                        Last::Ended(finish) => {
                            let step = match finish {
                                Finish::Upgraded { .. } => UpStep::Opens,
                                Finish::WentBack { .. } => UpStep::GoesBack,
                            };
                            ends(at, step, &mut mark);
                            mark(step, Mark::Done);
                            return Ok(finish);
                        }
                        Last::None | Last::NotKnown => return Err(unreadable()),
                    }
                }
                Err(words) if pace.now() - answered > SILENT => return Err(words),
                // the server restarts, or the network is gone for a moment
                Err(_) => {}
            }
            if pace.now() - began > MOST {
                return Err(Words::new("azworkspace-upgrade-still"));
            }
            pace.sleep(BETWEEN);
        }
    }
}

/// Marks what is behind an upgrade that went from the step `from` to the step `to` between two looks.
fn ends(from: UpStep, to: UpStep, mark: &mut dyn FnMut(UpStep, Mark)) {
    if from == to {
        return;
    }
    if to == UpStep::GoesBack {
        mark(from, Mark::Failed(Words::new("azworkspace-upgrade-step-worse")));
        return;
    }
    for step in WELL.iter().skip_while(|step| **step != from).take_while(|step| **step != to) {
        mark(*step, Mark::Done);
    }
}

#[cfg(test)]
#[path = "mail_upgrade_test.rs"]
mod mail_upgrade_test;

//! How many jobs the window waits for. Every such job has a [`Claim`] for as long as it lives: it goes with the job to its thread, comes
//! back with the last word of the job, and ends there. A thread that dies takes its claim with it, so the window is never busy for ever,
//! and nobody lists which answers are a step and which one is the end.
//!
//! `Ws::running` is what the pages read. It is written here and nowhere else (the gate `answers_gate` of azlin-srcgate): one more with
//! a press ([`Ws::waits_for`]), one less with a last word ([`Ws::last_word`]), and what the claims say with every answer and every step of
//! the timer ([`Ws::recount`]).

use std::sync::{Arc, Weak};

use azworkspace_core::words::Words;

use crate::{
    ws::Ws,
    ws_jobs::{WsJob, WsResult},
    ws_login::Stop,
    ws_sshagent::AgentAnswer,
    ws_sshkeys::SshAnswer,
};

/// The window waits for one job as long as this lives.
#[derive(Debug, Default)]
pub(crate) struct Claim(Arc<()>);

struct Given {
    claim: Weak<()>,
    /// Somebody can say that he does not wait any more, while the job goes on until it notices.
    stop: Option<Stop>,
}

/// The claims that were given to jobs.
#[derive(Default)]
pub(crate) struct Claims {
    given: Vec<Given>,
}

impl Claims {
    fn give(&mut self, stop: Option<Stop>) -> Claim {
        let claim = Claim::default();
        self.given.push(Given { claim: Arc::downgrade(&claim.0), stop });
        claim
    }

    /// How many jobs still run that somebody waits for.
    fn count(&mut self) -> usize {
        self.given.retain(|given| given.claim.strong_count() > 0 && !given.stop.as_ref().is_some_and(Stop::is_set));
        self.given.len()
    }
}

/// Whether the window waits for a job of this kind.
#[must_use]
#[derive(Clone, Debug)]
enum Waits {
    /// Until its last word.
    ToTheEnd,
    /// Until its last word, or until `Stop` is set.
    UntilStopped(Stop),
    /// It runs beside the window, and no page is busy with it.
    Not,
}

fn waits(job: &WsJob) -> Waits {
    match job {
        WsJob::Login(job) => Waits::UntilStopped(job.stop.clone()),
        WsJob::Account(job) => Waits::UntilStopped(job.stop().clone()),
        WsJob::Save { .. } | WsJob::Monitor(_) | WsJob::Runs(_) | WsJob::Team(_) | WsJob::Ci(_) => Waits::Not,
        WsJob::File(job) if job.is_quiet() => Waits::Not,
        WsJob::File(_)
        | WsJob::Discover { .. }
        | WsJob::Identify { .. }
        | WsJob::Available { .. }
        | WsJob::Wait { .. }
        | WsJob::CfCheck { .. }
        | WsJob::CfWrite { .. }
        | WsJob::Look { .. }
        | WsJob::ApplyLink { .. }
        | WsJob::ImportKey { .. }
        | WsJob::MakeKey { .. }
        | WsJob::ScanHostKey { .. }
        | WsJob::PinHostKey { .. }
        | WsJob::FirstContact { .. }
        | WsJob::RotateHostKey { .. }
        | WsJob::HostCheck { .. }
        | WsJob::Install { .. }
        | WsJob::Health { .. }
        | WsJob::ServerFix { .. }
        | WsJob::MakeMailbox { .. }
        | WsJob::TestMail { .. }
        | WsJob::Releases { .. }
        | WsJob::Facts { .. }
        | WsJob::Sync(_)
        | WsJob::KeepShare { .. }
        | WsJob::Mail(_)
        | WsJob::Drive(_)
        | WsJob::Publish(_)
        | WsJob::GroupsFile(_)
        | WsJob::Vm(_)
        | WsJob::Upgrade(_)
        | WsJob::Move(_)
        | WsJob::Buy(_)
        | WsJob::Secrets(_)
        | WsJob::Programs(_)
        | WsJob::Pages(_)
        | WsJob::NewSite(_)
        | WsJob::Ssh(_)
        | WsJob::Mesh(_)
        | WsJob::Fleet(_)
        | WsJob::PageConnect(_)
        | WsJob::Zone(_)
        | WsJob::Requests(_)
        | WsJob::Databases(_)
        | WsJob::Site(_)
        | WsJob::Access(_)
        | WsJob::Times(_)
        | WsJob::Recovery(_)
        | WsJob::LookInstall { .. }
        | WsJob::ApplyStep { .. } => Waits::ToTheEnd,
    }
}

/// Which word of its job an answer is.
#[must_use]
#[derive(Debug)]
pub(crate) enum Word {
    /// The job goes on.
    Step,
    /// The window waited for this one.
    Last(Claim),
    /// The job is over, and the window did not wait for it.
    Quiet,
}

/// The word of an answer that comes while its job goes on. The agent of the keys serves until the window closes: the window waits only
/// until it has started.
pub(crate) fn on_the_way(said: &WsResult, claim: &mut Option<Claim>) -> Word {
    let has_started = matches!(said, WsResult::Ssh(answer) if matches!(&**answer, SshAnswer::Agent(AgentAnswer::Started(_))));
    if has_started {
        at_the_end(claim.take())
    } else {
        Word::Step
    }
}

/// The word of the answer that ends a job.
pub(crate) fn at_the_end(claim: Option<Claim>) -> Word {
    claim.map_or(Word::Quiet, Word::Last)
}

/// What the claims say of the number that the window had.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Counted {
    Right,
    /// More runs than the window knew.
    More,
    /// Work ended and nobody heard its last word.
    Lost,
}

impl Ws {
    /// One more job is on its way. `words`: what the foot says of it.
    pub(crate) fn waits_for(&mut self, job: &WsJob, words: Option<&str>) {
        self.running += 1;
        self.holds |= crate::ws_close::holds(job, words);
        if let Some(account) = self.login.signed_in_id() {
            self.acted = Some(account.to_string());
        }
    }

    /// The jobs that follow an answer are on their way.
    pub(crate) fn waits_for_all(&mut self, jobs: &[WsJob]) {
        for job in jobs {
            match waits(job) {
                Waits::ToTheEnd | Waits::UntilStopped(_) => self.waits_for(job, None),
                Waits::Not => {}
            }
        }
        self.is_free();
    }

    /// The last word of a job came. What the foot says of it stays until it is known whether more follows ([`Ws::waits_for_all`]); it holds
    /// the window no longer, and what follows says for itself whether it does.
    pub(crate) fn last_word(&mut self) {
        self.running = self.running.saturating_sub(1);
        self.holds &= self.running > 0;
    }

    /// A job is over and nothing follows it, or nobody waits for it any more.
    pub(crate) fn one_less(&mut self) {
        self.last_word();
        self.is_free();
    }

    /// The count after `put_in` is the one before it: whoever takes the jobs that follow an answer counts them, also those that a screen
    /// started with `work`. Work that nobody waits for any more is off the count.
    pub(crate) fn uncounted<T>(&mut self, put_in: impl FnOnce(&mut Ws) -> T) -> T {
        let before = self.running;
        let done = put_in(self);
        self.running = self.running.min(before);
        done
    }

    /// `job` goes to its thread with this, when the window waits for it.
    pub(crate) fn claim_for(&mut self, job: &WsJob) -> Option<Claim> {
        let stop = match waits(job) {
            Waits::ToTheEnd => None,
            Waits::UntilStopped(stop) => Some(stop),
            Waits::Not => return None,
        };
        let claim = self.claims.give(stop);
        self.running = self.running.max(self.claims.count());
        Some(claim)
    }

    /// The count is what the claims say, and the jobs of `coming`, which start next.
    pub(crate) fn recount(&mut self, coming: &[WsJob]) -> Counted {
        let coming = coming.iter().filter(|job| !matches!(waits(job), Waits::Not)).count();
        let said = std::mem::replace(&mut self.running, self.claims.count() + coming);
        self.is_free();
        match self.running.cmp(&said) {
            std::cmp::Ordering::Equal => Counted::Right,
            std::cmp::Ordering::Greater => Counted::More,
            std::cmp::Ordering::Less => Counted::Lost,
        }
    }

    /// A step of the timer: work that ended without a word is told, and the buttons work again.
    pub(crate) fn miss_lost_work(&mut self, now: u64) -> Counted {
        let counted = self.recount(&[]);
        match counted {
            Counted::Lost => {
                let words = Words::new("azworkspace-work-lost");
                self.log(now, words.clone());
                self.notice = Some(words);
            }
            Counted::Right | Counted::More => {}
        }
        counted
    }

    /// What runs for the workspace before is this one's to wait for.
    pub(crate) fn takes_over(&mut self, before: &mut Ws) {
        self.running = before.running;
        self.holds = before.holds;
        self.claims = std::mem::take(&mut before.claims);
    }

    fn is_free(&mut self) {
        if self.running == 0 {
            self.busy = None;
            self.holds = false;
        }
    }
}

#[cfg(test)]
#[path = "ws_claims_test.rs"]
mod ws_claims_test;

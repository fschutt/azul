//! What two members say to each other, as tagged messages: `{"t":"ping",..}`. A tag that this azci has no name for is [`Ask::NotKnown`] or
//! [`Said::NotKnown`], and whoever reads it says so: it is never taken for a yes.
//!
//! How the messages travel is in `link.rs`. Two questions are not here, because they are the ones of `azlin-mesh` and go as it writes them: which list a
//! machine holds (`mesh-list`), and the pieces of files (`mesh-file`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    job::Status,
    refusal::{Fault, Refusal},
};

/// A question. What is long goes in the body behind it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Ask {
    /// How are you? `keys` are the public keys of the machine that asks.
    Ping { keys: String },
    /// Here is the signed list of the members (the body). `hints`: where the members were seen.
    /// `rights`: the settings of the runners, null for none. The list says from which number on a machine has to have them.
    ListPush { hints: Value, rights: Value },
    /// Which settings of the runners do you hold?
    Rights,
    RightsPush { rights: Value },
    /// Which release of azci do you hold for this kind of machine?
    Release { target: String },
    /// A machine that wants to join asked this member, which passes it on to the machine with the owner key.
    JoinRelay { ask: Value, code: String, fp: String, hint: Option<String> },
    /// The signed message of a machine that leaves, and its public keys. The answer is the end of the connection (`link::LEFT`): nothing goes to a machine
    /// that is out of the list.
    Leave { leave: Value, keys: String },
    /// A question about the sums of the jobs.
    Stats { ask: String },
    /// Update yourself: an order that the owner of the network signed ([`super::update_net`]).
    UpdateNow { order: Value },
    /// What came of the last ordered update?
    UpdateAnswer,
    /// A key for the secrets of one job.
    SealKey { n: String },
    /// A signed job. The envelope is the body, as JSON; behind its first `envelope` bytes come the sealed secrets.
    Job { keys: String, envelope: usize },
    /// A signed message about a job that was sent.
    Control { req: Value, keys: String },
    /// Give me these files: the body has one hash in each line. Only the files that belong to the job or the release on this link are given.
    Files,
    /// Said on the stream of a job that has ended: its files are here, and the machine that ran it does not have to keep them.
    Fetched,
    /// How large are these files? The body is as for [`Ask::Files`].
    Sizes,
    #[serde(other)]
    NotKnown,
}

/// What came of a list, or of settings, that were handed over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListNews {
    /// It was there already.
    Same,
    Newer,
    /// It holds now, and a change that was made at the same moment elsewhere is lost: the person must hear it.
    LostChange,
    /// It holds now, and the one before is too old to say whether a change is lost.
    NewerNotKnown,
    /// It is not newer, and takes out a machine that the other list did not.
    Removal,
    /// It is not taken: the machine has another list with the same number, and keeps it until the owner signs the next one.
    Conflict,
    #[serde(other)]
    NotKnown,
}

/// How a job is on the machine that runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobStatus {
    Running,
    Passed,
    /// It passed, and something that belongs to it is not there.
    Partly,
    Failed,
    Cancelled,
    Lost,
    /// A word that this azci has no name for. It is no end that can be believed.
    #[serde(other)]
    NotKnown,
}

impl JobStatus {
    /// The state of a job of the store, which has the words. `None`: no state that this azci can believe.
    const fn status(self) -> Option<Status> {
        match self {
            JobStatus::Running => Some(Status::Running),
            JobStatus::Passed => Some(Status::Passed),
            JobStatus::Partly => Some(Status::Partly),
            JobStatus::Failed => Some(Status::Failed),
            JobStatus::Cancelled => Some(Status::Cancelled),
            JobStatus::Lost => Some(Status::Lost),
            JobStatus::NotKnown => None,
        }
    }

    pub fn word(self) -> &'static str {
        self.status().map_or("not known", Status::name)
    }

    /// The word of the runner of this machine.
    pub fn of_word(word: &str) -> JobStatus {
        match Status::parse(word) {
            Some(Status::Running) => JobStatus::Running,
            Some(Status::Passed) => JobStatus::Passed,
            Some(Status::Partly) => JobStatus::Partly,
            Some(Status::Failed) => JobStatus::Failed,
            Some(Status::Cancelled) => JobStatus::Cancelled,
            Some(Status::Lost) => JobStatus::Lost,
            // the runner of a machine says a word only about a job that it started
            Some(Status::Preparing) | None => JobStatus::NotKnown,
        }
    }
}

/// Whether the command of a job that failed had begun.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Begun {
    /// Nothing of it ran: it can run elsewhere.
    No,
    /// It may have run. It is never started a second time by itself.
    Maybe,
    /// Read as [`Begun::Maybe`].
    #[serde(other)]
    NotKnown,
}

/// The files that a job wrote, as the machine that ran it gives them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "how")]
pub enum Outputs {
    /// The list of the files is the body behind the answer, as a manifest.
    Listed { count: usize },
    /// They do not come back, and why.
    Withheld { count: usize, why: String },
    #[serde(other)]
    NotKnown,
}

/// An answer. What is long goes in the body behind it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Said {
    /// How the machine is, and its public keys.
    Pong { keys: String, about: Value },
    ListTaken { serial: u64, news: ListNews },
    /// The settings that the machine holds: null for none.
    Rights { rights: Value },
    RightsTaken { epoch: u64, news: ListNews },
    /// The settings were not taken: a `crate::refusal::Fault` as JSON.
    RightsRefused { fault: Value },
    /// The signed record: null for none. The file of it is given on this link from now on.
    Release { record: Value },
    /// The machine with the owner key shows the request.
    RelaySeen { handle: String },
    /// It was accepted. The body is the signed list.
    RelayAccepted { hints: Value },
    Stats { first: String },
    UpdateBegun,
    /// The answer that the machine keeps of it, as text; empty before the first update.
    UpdateAnswer { text: String },
    SealKey { key: String, sig: String },
    /// The job is taken: its files are fetched now.
    Accepted,
    /// The command runs, under this code.
    Started { job: String },
    /// The job was not taken, and nothing of it ran.
    Rejected { why: String },
    /// The settings of the machine, or its list of members, do not allow the job: a `crate::refusal::Refusal` as JSON.
    NotAllowed { refusal: Value, begun: Begun },
    /// The job was taken and ended before it could be followed.
    Failed { why: String, begun: Begun },
    Attached { job: String },
    JobState { job: String, status: JobStatus, exit: Option<i64>, seconds: u64 },
    /// The job has ended. Its files are given on this link until the asker closes the stream.
    Done { status: JobStatus, exit: Option<i64>, seconds: u64, outputs: Outputs },
    /// Where the files are that were asked for, and which are not given: the body is a `blobs::Load`.
    Carriers,
    /// The question was understood, and what it asks for is not done.
    Refused { why: String },
    /// The question has a tag that the machine does not know: its azci is older or newer.
    NotUnderstood,
    #[serde(other)]
    NotKnown,
}

impl Said {
    /// Why this is not the answer that was asked for, in words. `wanted` names what was asked for: `a pong`.
    pub fn instead_of(&self, wanted: &str) -> String {
        match self {
            Said::Refused { why } | Said::Rejected { why } | Said::Failed { why, .. } => why.clone(),
            Said::NotAllowed { refusal, .. } => Refusal::from_json(refusal).to_string(),
            Said::RightsRefused { fault } => Fault::from_json(fault).to_string(),
            Said::NotUnderstood => format!("its azci does not know the question for {wanted}; one of the two is older (azci update)"),
            Said::NotKnown => format!("its azci gave an answer that this one does not know instead of {wanted} (azci update)"),
            Said::Pong { .. }
            | Said::ListTaken { .. }
            | Said::Rights { .. }
            | Said::RightsTaken { .. }
            | Said::Release { .. }
            | Said::RelaySeen { .. }
            | Said::RelayAccepted { .. }
            | Said::Stats { .. }
            | Said::UpdateBegun
            | Said::UpdateAnswer { .. }
            | Said::SealKey { .. }
            | Said::Accepted
            | Said::Started { .. }
            | Said::Attached { .. }
            | Said::JobState { .. }
            | Said::Done { .. }
            | Said::Carriers => format!("it answered something other than {wanted}"),
        }
    }
}

#[cfg(test)]
#[path = "talk_test.rs"]
mod tests;

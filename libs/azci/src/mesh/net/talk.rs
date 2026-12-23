//! What two members say to each other, as tagged messages: `{"t":"ping",..}`. A tag that this azci has no name for is [`Ask::NotKnown`] or
//! [`Said::NotKnown`], and whoever reads it says so: it is never taken for a yes.
//!
//! How the messages travel is in `link.rs`. Two questions are not here, because they are the ones of `azlin-mesh` and go as it writes them: which list a
//! machine holds (`mesh-list`), and the pieces of files (`mesh-file`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A question. What is long goes in the body behind it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Ask {
    /// How are you? `keys` are the public keys of the machine that asks.
    Ping { keys: String },
    /// Here is the signed list of the members (the body). `hints`: where the members were seen.
    ListPush { hints: Value },
    /// Which settings of the runners do you hold?
    Rights,
    RightsPush { rights: Value },
    /// Which release of azci do you hold for this kind of machine?
    Release { target: String },
    /// A machine that wants to join asked this member, which passes it on to the machine with the owner key.
    JoinRelay { ask: Value, code: String, fp: String, hint: Option<String> },
    /// The signed message of a machine that leaves, and its public keys.
    Leave { leave: Value, keys: String },
    /// A question about the sums of the jobs.
    Stats { ask: String },
    /// A key for the secrets of one job.
    SealKey { n: String },
    /// A signed job. The envelope is the body, as JSON; behind its first `envelope` bytes come the sealed secrets.
    Job { keys: String, envelope: usize },
    /// A signed message about a job that was sent.
    Control { req: Value, keys: String },
    /// The machine that runs a job asks for files of it, by hash: the body has one hash in each line.
    Files,
    #[serde(other)]
    NotKnown,
}

/// What came of a list that was handed over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListNews {
    /// It was there already.
    Same,
    Newer,
    /// It holds now, and a change that was made at the same moment elsewhere is lost: the person must hear it.
    LostChange,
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
    pub const fn word(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Passed => "passed",
            JobStatus::Partly => "partly",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
            JobStatus::Lost => "lost",
            JobStatus::NotKnown => "not known",
        }
    }

    /// The word of the runner of this machine.
    pub fn of_word(word: &str) -> JobStatus {
        match word {
            "running" => JobStatus::Running,
            "passed" => JobStatus::Passed,
            "partly" => JobStatus::Partly,
            "failed" => JobStatus::Failed,
            "cancelled" => JobStatus::Cancelled,
            "lost" => JobStatus::Lost,
            _ => JobStatus::NotKnown,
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

/// A file that carries others: see `blobs.rs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carrier {
    /// The id of the file for `azlin_mesh::files`, 96 hex digits.
    pub file: String,
    /// The files in it, one behind the other: hash and size.
    pub holds: Vec<(String, u64)>,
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
    RightsTaken { epoch: u64, kept: bool },
    /// The signed record: null for none. The file of it is given on this connection from now on; `file` is its id there.
    Release { record: Value, file: Option<String> },
    /// The machine with the owner key shows the request.
    RelaySeen { handle: String },
    /// It was accepted. The body is the signed list.
    RelayAccepted { hints: Value },
    /// The machine that left is out of the list.
    Left { serial: u64 },
    Stats { first: String },
    SealKey { key: String, sig: String },
    /// The job is taken: its files are fetched now.
    Accepted,
    /// The command runs, under this code.
    Started { job: String },
    /// The job was not taken, and nothing of it ran.
    Rejected { why: String },
    /// The job was taken and ended before it could be followed.
    Failed { why: String, begun: Begun },
    Attached { job: String },
    JobState { job: String, status: JobStatus, exit: Option<i64>, seconds: u64 },
    /// The job has ended. Its files are given on this connection until the asker says [`Ask`] no more.
    Done { status: JobStatus, exit: Option<i64>, seconds: u64, outputs: Outputs },
    /// Where the files are that were asked for, and the hashes that this machine does not give for this job.
    Carriers { carriers: Vec<Carrier>, missing: Vec<String> },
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
            Said::NotUnderstood => format!("its azci does not know the question for {wanted}; one of the two is older (azci update)"),
            Said::NotKnown => format!("its azci gave an answer that this one does not know instead of {wanted} (azci update)"),
            Said::Pong { .. }
            | Said::ListTaken { .. }
            | Said::Rights { .. }
            | Said::RightsTaken { .. }
            | Said::Release { .. }
            | Said::RelaySeen { .. }
            | Said::RelayAccepted { .. }
            | Said::Left { .. }
            | Said::Stats { .. }
            | Said::SealKey { .. }
            | Said::Accepted
            | Said::Started { .. }
            | Said::Attached { .. }
            | Said::JobState { .. }
            | Said::Done { .. }
            | Said::Carriers { .. } => format!("it answered something other than {wanted}"),
        }
    }
}

#[cfg(test)]
#[path = "talk_test.rs"]
mod tests;

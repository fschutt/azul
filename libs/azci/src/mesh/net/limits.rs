//! Every cap of the mesh, with its reason. A value over a cap is cut or refused with a diagnostic that names the cap; it is
//! never a crash. What a person may change is in `ci.toml` (`settings.rs`), the rest is here.

use std::time::Duration;

/// The mDNS service of a serving machine, apart from the `irohv1` of every other iroh program: only AzCI looks for it.
pub const MDNS_SERVICE: &str = "azcimesh1";
/// The user data a serving machine announces; a machine that joins asks only these endpoints.
pub const BOX_TAG: &str = "azci1:box";

/// One control message (JSON): a request, an answer, a signed job. Larger is refused.
pub const MAX_CONTROL: usize = 1 << 20;
/// The most bytes of the small files that go together in one file.
pub const MAX_CARRIER_BYTES: u64 = 64 << 20;
/// A file of this size goes by itself.
pub const OWN_CARRIER_BYTES: u64 = 4 << 20;
/// Files that are asked for in one question.
pub const MAX_FILES_ASKED: usize = 4096;
/// The bytes of the files of one question, unless it is one file. The machine that gives them needs so much of its disk for a while.
pub const MAX_ASKED_BYTES: u64 = 512 << 20;
/// Streams on which the pieces of one file come at the same time.
pub const MAX_FETCHES: usize = 4;
/// Files in a source tree.
pub const MAX_TREE_FILES: usize = 200_000;
/// Bytes of a source tree.
pub const MAX_TREE_BYTES: u64 = 8 << 30;
/// Files a job sends back.
pub const MAX_OUTPUT_FILES: usize = 20_000;
/// The most bytes of the list of them.
pub const MAX_OUTPUT_LIST: usize = 16 << 20;
/// Bytes of the files a job sends back.
pub const MAX_OUTPUT_BYTES: u64 = 4 << 30;
/// The longest path of a file in a tree.
pub const MAX_PATH_BYTES: usize = 1024;
/// Members in one list: the founder and the machines that joined.
pub const MAX_DEVICES: usize = 16;
/// Connections at once from members: a workflow run holds one for each of its jobs here and one to ask how the machine is.
pub const MAX_CONNECTIONS: usize = 48;
/// Streams at once on one connection.
pub const MAX_STREAMS: usize = 64;
/// Jobs at once on a box. On Windows one: what is left of a program is found there by its account, which all of them have.
pub const MAX_JOBS: usize = if cfg!(windows) { 1 } else { 2 };
/// How long a ready-made program waits for a place: tests come as one program after the other, faster than a place is free again.
pub const PLACE_WAIT: Duration = Duration::from_secs(600);
/// Requests to join that one serving machine holds open at once.
pub const MAX_REQUESTS: usize = 8;
/// Requests to join one serving machine takes per minute, from all addresses.
pub const JOIN_PER_MINUTE: usize = 30;
/// Requests to join one serving machine takes per minute from one address.
pub const JOIN_PER_ADDRESS: usize = 6;
/// Connections at once from machines that are not members (they may ask to join and do nothing else).
pub const MAX_STRANGERS: usize = 4;
/// How long (seconds) a stranger connection may sit idle with every stream closed.
pub const STRANGER_IDLE_S: u64 = 30;
/// How long (seconds) a submitter waits for the first answer of a box.
pub const FRAME_WAIT_S: u64 = 120;
/// How long (seconds) a submitter waits between two words of a box that took the job and pulls its files. As long as the box works on it, it says so every
/// `SAY_EVERY`: one that is silent for this long has stopped, and the job ends with "not known whether it began".
pub const START_WAIT_S: u64 = 180;
pub const SAY_EVERY: Duration = Duration::from_secs(30);
/// The longest that a box may take for both, although it says that it works on it. In that time the largest tree comes over a line of 5 Mbit/s.
pub const START_MOST: Duration = Duration::from_secs(4 * 3600);
/// The longest text a machine may say about itself (its system, its architecture, its version).
pub const MAX_ABOUT: usize = 32;
/// A job is valid for this long when it is signed.
pub const JOB_VALID_S: u64 = 300;
/// A job that is valid for longer than this is refused.
pub const JOB_MAX_VALID_S: u64 = 600;
/// How far a clock may differ, in seconds.
pub const SKEW_S: u64 = 60;
/// Nonces the box remembers.
pub const MAX_NONCES: usize = 100_000;
/// Nonces of one machine the box remembers: a machine that sends jobs in a loop leaves room for the others.
pub const MAX_NONCES_PER_MEMBER: usize = 25_000;
/// A part file of a transfer that was left alone for this long (seconds) is what a cut transfer or a crash left.
pub const PART_STALE_S: u64 = 600;
/// A carrier that was left alone for this long (seconds) belongs to no transfer any more: a day.
pub const CARRIER_STALE_S: u64 = 24 * 3600;
/// The longest code of a job that a box names in a message.
pub const MAX_JOB_CODE: usize = 64;
/// Jobs of which a box remembers the machine that sent them: the others may not follow or stop a job.
pub const MAX_SENDERS: usize = 4096;
/// How often a box looks at a job that runs on its own (the submitter went away).
pub const WATCH_POLL: Duration = Duration::from_secs(1);
/// The longest the machine that follows a job tries to reach the box, before it says so and stops trying.
pub const FOLLOW_GIVE_UP: Duration = Duration::from_secs(600);
/// The wait between two tries to reach the box: it doubles from the first up to the second.
pub static FOLLOW_RETRY: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(15)];
/// The longest command of a job.
pub const MAX_COMMAND_BYTES: usize = 64 << 10;
/// Tools of one job.
pub const MAX_TOOLS: usize = 32;
/// The wait for a connection.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// How long `join` listens on the network for a serving machine.
pub const FIND_BOX: Duration = Duration::from_secs(25);
/// The most serving machines `join` tries.
pub const MAX_CANDIDATES: usize = 8;
/// How often the log of a running job is looked at.
pub const LOG_POLL: Duration = Duration::from_millis(150);
/// How often the log of a job goes to a machine that asked for it compressed.
pub const PACK_EVERY: Duration = Duration::from_secs(1);
/// How long the machine with a job of a workflow run may stay silent before the run ends the job without it.
pub const CI_GIVE_UP: Duration = Duration::from_secs(180);
/// How long such a machine is asked after that. It ends the job by itself when nobody has asked for 15 minutes (`ci_box::LEASE`).
pub const CI_LATE: Duration = Duration::from_secs(20 * 60);
/// The most bytes of a job's log that the machine that sent it takes. A workflow job is stopped by its own machine a little earlier.
pub const MAX_LOG_BYTES: u64 = (1 << 30) + (64 << 20);
/// How long the machine that sent a job waits for its end, in seconds: longer than a job may run there. After that the job is lost,
/// whatever the other machine says.
pub const MAX_FOLLOW_S: u64 = MAX_JOB_S + 1800;
/// How long the other machine has to end a job after a cancel.
pub const CANCEL_WAIT: Duration = Duration::from_secs(30);
/// The longest a job may run on a box, in seconds. A longer job is cancelled and said so.
pub const MAX_JOB_S: u64 = 6 * 3600;
/// The largest file of a release of azci: a static program is 35 MB today.
pub const MAX_RELEASE_BYTES: u64 = 256 << 20;
/// A file smaller than this is no program of AzCI.
pub const MIN_RELEASE_BYTES: u64 = 1 << 20;
/// The signed record of a release, as text.
pub const MAX_RELEASE_RECORD: usize = 64 << 10;
/// The releases (one for each kind: a target, and for x86_64 a target at each of its three processor levels) a member says it holds.
pub const MAX_RELEASES: usize = 24;

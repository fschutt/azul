//! The restore latch (ARCH29 9.11, lane ARCH31-4R: a STOPGAP until the signed restore record of the metadata group,
//! `planning/architecture.md` 2.17 and build unit S43, replaces it).
//!
//! `restore_requests.status` and the other report columns are a node's word: a node token holds every verb on the
//! table. So the leader SIGNS its report with its node key (`report_node`, `report_sig`: [`RestoreReport`], opened only
//! by [`nodesig::NodeSigned::verify`]), the token server verifies the first terminal report of a request on its tick
//! and writes it, signed by its token master, into `restore_outcomes` ([`Outcome`]), and everything that acts reads that
//! latch and never the word: the poll, the cap and the leader. [`decide`] is the leader's loop as a pure function of
//! three inputs, the request's [`Age`], what the leader's own replica holds ([`Replica`]) and the furthest verified
//! latch ([`Latch`]): its 48 points are the spec (`tests/restore_latch_tests.rs`, written from `truth.py` of the lane).
//!
//! Three properties (R2) every test of this feature names, with the architecture section that keeps it:
//! - **P-A** a signed restore request is answered whatever a node writes into the database (`planning/architecture.md`
//!   2.17 "What a restore re-anchors", S43; 4.1);
//! - **P-B** a round's work is bounded by what it asks for, never by the size of a table a node can fill (4.1 "one writer
//!   each"; S43);
//! - **P-C** the poll never reads a node's word as the truth about a restore (4.1 "Node-written rows are signed by the
//!   node"; 2.17).
//!
//! The page statement ([`page_stmt`]) is ONE statement, a row-value keyset with the limit inside, before any other
//! filter: 10,305 VM steps with 2,000 and with 16,000 junk rows above the cursor, at its stamp below it and at older
//! stamps (ARCH29 9.11.5, measured on SQLite 3.43.2). The leader and the token server's tick read the same one,
//! each by its own clock ([`PageClock`]).

use crate::hrana::{Row, Rows, Stmt, Value};
use crate::nodesig::NodeReport;
use crate::restore_status::{self as rs, Request, RestoreRan};
use crate::rowsig::Msg;
use crate::units::{NodeClock, Secs, UnixSecs, WorkerClock};

/// How far back a leader that has just taken over reaches for a request a leader began (9.11.2): an hour; a leader that
/// has led without a break reaches back to its first look minus this (`RestoreMemory::floor`).
pub const RESTORE_REACH: Secs = Secs::hours(1);
/// The rows one page VISITS before any other filter, and so the work one read of the table can cost whatever it holds.
pub const RESTORE_PAGE_ROWS: usize = 200;
/// How long the leader waits before it writes a terminal report again for a request whose latch has not caught up (a
/// write that failed, a latch a node token deleted, a tick that has not run).
pub const REPORT_RETRY: Secs = Secs::mins(10);
/// A `running` report or latch older than this does not count as a report: a restore nobody finished is unreported
/// (X-DELTA-4RD-4), so a node key's `running` can mute the page for a day and not for ever.
pub const RUNNING_STALE: Secs = Secs::hours(24);
/// The statuses a latch row can hold.
pub const LATCH_STATUSES: &str = "'running', 'done', 'failed'";

// ---- the truth table ---------------------------------------------------------------------------------------------

/// How old a request is, read in SQL against the control database's clock (never a node's): `Reach` when it was made since
/// the leader's floor, `Within` when older but inside the six days a restore request can be run, `Past` when older than
/// that and inside the answers' memory (a day more).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Age {
    Reach,
    Within,
    Past,
}

impl Age {
    pub const ALL: [Age; 3] = [Age::Reach, Age::Within, Age::Past];
}

/// What the leader's own state machine holds of a request ([`RestoreRan`] without its payloads).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Replica {
    /// No answer of the first page.
    Not,
    /// The first page's answer and not the whole chain.
    Partly,
    /// Every page applied.
    Whole,
    /// A page answered with something that is no restored page.
    Failed,
}

impl Replica {
    pub const ALL: [Replica; 4] = [
        Replica::Not,
        Replica::Partly,
        Replica::Whole,
        Replica::Failed,
    ];

    /// The kind of `ran`.
    #[must_use]
    pub fn of(ran: &RestoreRan) -> Replica {
        match ran {
            RestoreRan::Not => Replica::Not,
            RestoreRan::Partly => Replica::Partly,
            RestoreRan::Whole { .. } => Replica::Whole,
            RestoreRan::Failed { .. } => Replica::Failed,
        }
    }
}

/// The furthest VERIFIED row of `restore_outcomes` for a request: a row that does not verify is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Latch {
    None,
    Running,
    Done,
    Failed,
}

impl Latch {
    pub const ALL: [Latch; 4] = [Latch::None, Latch::Running, Latch::Done, Latch::Failed];

    /// Whether the latch says the request ended.
    #[must_use]
    pub const fn ended(self) -> bool {
        matches!(self, Latch::Done | Latch::Failed)
    }
}

/// What a `Report` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ends {
    Done,
    Failed,
}

/// Why the leader tells instead of acting (9.11.2). `EndedInPart`, `HalfDone` and `Contradicts` leave a half-done or false
/// restore behind and open the page; `Unreported` and `NoAnswers` are for the operator's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// A request this leader did not begin and will not run: older than the reach and a leader had begun it, or past the
    /// answers' memory.
    Unreported,
    /// The latch says ended and this replica holds no answer: a group rebuilt from an older snapshot, or a false latch.
    NoAnswers,
    /// The latch says ended and this replica holds half of it.
    EndedInPart,
    /// Half applied and past the answers' memory: nothing can finish it.
    HalfDone,
    /// The replica applied every page and the latch says failed, or the other way round.
    Contradicts,
}

impl Why {
    pub const ALL: [Why; 5] = [
        Why::Unreported,
        Why::NoAnswers,
        Why::EndedInPart,
        Why::HalfDone,
        Why::Contradicts,
    ];

    /// Whether the telling opens the page (`restore-altered`, the Warn event) and not only the operator's record.
    #[must_use]
    pub const fn paged(self) -> bool {
        matches!(self, Why::EndedInPart | Why::HalfDone | Why::Contradicts)
    }
}

/// What the leader does with a request that verifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Propose its pages (a `running` report first, once a stint).
    Run,
    /// Write a signed terminal report of what the replica proves.
    Report(Ends),
    /// Say it.
    Tell(Why),
    /// Nothing.
    Leave,
}

/// The leader's whole decision about a signed request (ARCH29 9.11.2; the 48 points are the test).
///
/// - A terminal latch PREVENTS a run, at any age and whatever the replica holds, and `Not x ended` is told (a rebuilt group
///   or a false latch); it never stops a run in progress (the loop reads no latch between pages).
/// - The replica is the witness: `Not x None` runs inside the six days (nobody reported on it: a queued request keeps
///   running after a leader change, 4RD-1); `Not x Running` runs inside the reach and is told outside it (a leader began
///   it and its answers are gone); `Partly` resumes up to six days and is `HalfDone` past them.
/// - A report is the replica's truth, never an order, and never written over a latched end.
#[must_use]
pub fn decide(age: Age, replica: Replica, latch: Latch) -> Action {
    let ended = latch.ended();
    match replica {
        Replica::Not => {
            if ended {
                return Action::Tell(Why::NoAnswers);
            }
            match (latch, age) {
                (Latch::None, Age::Reach | Age::Within) => Action::Run,
                (Latch::Running, Age::Reach) => Action::Run,
                _ => Action::Tell(Why::Unreported),
            }
        }
        Replica::Partly => {
            if ended {
                Action::Tell(Why::EndedInPart)
            } else if age == Age::Past {
                Action::Tell(Why::HalfDone)
            } else {
                Action::Run
            }
        }
        Replica::Whole => match latch {
            Latch::Done => Action::Leave,
            Latch::Failed => Action::Tell(Why::Contradicts),
            Latch::None | Latch::Running => Action::Report(Ends::Done),
        },
        Replica::Failed => match latch {
            Latch::Failed => Action::Leave,
            Latch::Done => Action::Tell(Why::Contradicts),
            Latch::None | Latch::Running => Action::Report(Ends::Failed),
        },
    }
}

// ---- the node's report ---------------------------------------------------------------------------------------------

/// The status a report says: nothing in 4R signs `queued` or `refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportStatus {
    Running,
    Done,
    Failed,
}

impl ReportStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ReportStatus::Running => "running",
            ReportStatus::Done => "done",
            ReportStatus::Failed => "failed",
        }
    }

    /// The status `word` names; none for any other text.
    #[must_use]
    pub fn parse(word: &str) -> Option<ReportStatus> {
        [
            ReportStatus::Running,
            ReportStatus::Done,
            ReportStatus::Failed,
        ]
        .into_iter()
        .find(|s| s.as_str() == word)
    }

    /// Whether the report ends the request.
    #[must_use]
    pub const fn terminal(self) -> bool {
        !matches!(self, ReportStatus::Running)
    }

    /// The latch value a verified row of this status makes.
    #[must_use]
    pub const fn latch(self) -> Latch {
        match self {
            ReportStatus::Running => Latch::Running,
            ReportStatus::Done => Latch::Done,
            ReportStatus::Failed => Latch::Failed,
        }
    }

    /// The report of an end.
    #[must_use]
    pub const fn of_end(end: Ends) -> ReportStatus {
        match end {
            Ends::Done => ReportStatus::Done,
            Ends::Failed => ReportStatus::Failed,
        }
    }
}

/// The SHA-256 (hex) of what the token server signed for `request` (`rowsig::restore_msg`): the report is about exactly
/// this content (bucket, prefix, as_of, requested_at) and is never moved to another request.
#[must_use]
pub fn request_digest(request: &Request) -> String {
    crate::hex(&crate::sha256(&request.msg()))
}

/// What a node says about a request it worked: the four report columns and which node says it. Signed with the node's
/// identity key ([`crate::nodesig::NodeSigned`]); the domain tag `restore_report` keeps it from being a signature of a
/// request (`restore_requests`) or of a latch row (`restore_outcomes`), which are made by other keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    pub node_id: u64,
    pub request_id: String,
    /// [`request_digest`] of the request.
    pub digest: String,
    pub status: ReportStatus,
    /// The node's clock when it ended the request (none for a `running` report).
    pub done_at: Option<UnixSecs<NodeClock>>,
    pub objects: Option<i64>,
    pub error: Option<String>,
}

impl NodeReport for RestoreReport {
    const TABLE: &'static str = "restore_report";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        Msg::new(Self::TABLE)
            .text(&self.request_id)
            .text(&self.digest)
            .int(i64::try_from(self.node_id).unwrap_or(-1))
            .text(self.status.as_str())
            .opt_int(self.done_at.map(UnixSecs::get))
            .opt_int(self.objects)
            .opt_text(self.error.as_deref())
            .bytes()
    }
}

/// The leader's statement for a TERMINAL report: the four report columns, the node and its signature, in one UPDATE of its
/// own request row (the statement kind it writes today; the word beside the signed report keeps an old token server's poll
/// as it was). Arguments: status, done_at, objects, error, report_node, report_sig, id.
pub const REPORT_SQL: &str = "update restore_requests set status = ?, done_at = ?, objects = ?, error = ?, report_node = ?, report_sig = ? where id = ?";

/// The leader's `running` report: informational, and never over a row that left `queued` (it cannot regress a terminal
/// report, also under a second leader's race, X-DELTA-4RD-4). Arguments: report_node, report_sig, id.
pub const RUNNING_REPORT_SQL: &str = "update restore_requests set status = 'running', done_at = null, objects = null, error = null, report_node = ?, report_sig = ? where id = ? and status = 'queued'";

// ---- the latch row ---------------------------------------------------------------------------------------------------

/// A row of `restore_outcomes`: how a request ended (or that a leader began it), as the token server verified a node's
/// report, signed by a token master (`sig`; the leader opens it with its `Trust`, which holds public keys only: it is no MAC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub request_id: String,
    pub status: ReportStatus,
    pub done_at: Option<UnixSecs<NodeClock>>,
    pub objects: Option<i64>,
    pub error: Option<String>,
    pub node_id: i64,
    /// The node's signature over the report: the evidence, kept.
    pub report_sig: String,
    /// The token server's clock when it verified the report.
    pub latched_at: UnixSecs<WorkerClock>,
    pub sig: Option<String>,
}

/// What the token master signs for a latch row of the request whose digest is `digest`: every column and the request's
/// digest, the node's own signature included, so the whole row is the token server's statement.
#[must_use]
pub fn outcome_msg(o: &Outcome, digest: &str) -> Vec<u8> {
    Msg::new("restore_outcomes")
        .text(&o.request_id)
        .text(digest)
        .text(o.status.as_str())
        .opt_int(o.done_at.map(UnixSecs::get))
        .opt_int(o.objects)
        .opt_text(o.error.as_deref())
        .int(o.node_id)
        .text(&o.report_sig)
        .int(o.latched_at.get())
        .bytes()
}

impl Outcome {
    /// The report this row carries, as the node signed it: `digest` is the request's.
    #[must_use]
    pub fn report(&self, digest: &str) -> Option<RestoreReport> {
        Some(RestoreReport {
            node_id: u64::try_from(self.node_id).ok()?,
            request_id: self.request_id.clone(),
            digest: digest.to_string(),
            status: self.status,
            done_at: self.done_at,
            objects: self.objects,
            error: self.error.clone(),
        })
    }

    /// The row of a read that selected [`outcome_columns_sql`] under `prefix`: none for no row (a left join without a
    /// match) and for one whose columns do not read as the token server writes them (a text that is no UTF-8, a status that is
    /// no status): such a row is no latch and decides nothing.
    #[must_use]
    pub fn of_row(r: &Row<'_>, prefix: &str) -> Option<Outcome> {
        let col = |name: &str| format!("{prefix}{name}");
        let int = |name: &str| match r.column(&col(name)) {
            Ok(Value::Integer(i)) => Some(*i),
            _ => None,
        };
        let text = |name: &str, min: usize, max: usize| {
            let bytes = rs::bytes_of(r, &col(name))?;
            if !(min..=max).contains(&bytes.len()) {
                return None;
            }
            String::from_utf8(bytes).ok()
        };
        let status = ReportStatus::parse(&text("status", 1, rs::STATUS_MAX)?)?;
        Some(Outcome {
            request_id: text("request_id", 1, rs::ID_MAX)?,
            status,
            done_at: int("done_at").map(UnixSecs::new),
            objects: int("objects"),
            error: text("error", 0, rs::ERROR_MAX),
            node_id: int("node_id")?,
            report_sig: text("report_sig", 1, crate::keys::ed::SIG_B64_LEN)?,
            latched_at: UnixSecs::new(int("latched_at")?),
            sig: text("sig", 0, crate::keys::ed::SIG_B64_LEN),
        })
    }
}

/// The select list of a latch row, each column typed, bounded and hex like the request's (`rs::leader_columns_sql`): what
/// a node token wrote into a column of this table can fail no read. `alias` names the table in the statement, `prefix` the
/// output names (`o_status`).
#[must_use]
pub fn outcome_columns_sql(alias: &str, prefix: &str) -> String {
    let text = |name: &str, max: usize| {
        let c = format!("{alias}.{name}");
        format!("case when typeof({c}) = 'text' and length(cast({c} as blob)) <= {max} then hex(cast({c} as blob)) end as {prefix}{name}")
    };
    let int = |name: &str| {
        let c = format!("{alias}.{name}");
        format!("case when typeof({c}) = 'integer' then {c} end as {prefix}{name}")
    };
    [
        text("request_id", rs::ID_MAX),
        text("status", rs::STATUS_MAX),
        int("done_at"),
        int("objects"),
        format!(
            "case when typeof({alias}.error) = 'text' then hex(substr(cast({alias}.error as blob), 1, {})) end as {prefix}error",
            rs::ERROR_MAX
        ),
        int("node_id"),
        text("report_sig", crate::keys::ed::SIG_B64_LEN),
        int("latched_at"),
        text("sig", crate::keys::ed::SIG_B64_LEN),
    ]
    .join(", ")
}

/// The token server's write of a latch row: written once (`insert or ignore`; the partial unique index refuses a second
/// terminal row of a request). Arguments: request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig.
pub const OUTCOME_INSERT_SQL: &str = "insert or ignore into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values(?, ?, ?, ?, ?, ?, ?, ?, ?)";

/// The delete of a latch row that does not verify, by its key and the signature it was read with (a compare-and-swap: a row
/// another writer made meanwhile is none of this delete's). Arguments: request_id, status, sig.
pub const OUTCOME_DELETE_SQL: &str =
    "delete from restore_outcomes where request_id = ? and status = ? and sig is ?";

/// The delete of the rows of a request that no token server wrote and no read can name, which would keep the true row out for ever: the
/// unique index (`restore_outcomes_one_end`: one row of a request whose status is not `running`, whatever the text of that status) and the
/// primary key refuse an insert beside them, and the compare-and-swap above is made on a signature a row whose columns do not read cannot
/// give. For a TERMINAL write: every row of the request that is not `running` whose status is none of the two terminal ones or whose
/// columns have not the shape the token server writes; for a `running` write: the running row that has not the shape. A row the token
/// server wrote has the shape and a status of the three, and is never among them. Arguments: request_id.
#[must_use]
pub fn outcome_unshaped_delete_sql(terminal: bool) -> String {
    let sig = crate::keys::ed::SIG_B64_LEN;
    let err = rs::ERROR_MAX;
    let shape = format!(
        "typeof(node_id) = 'integer' and typeof(latched_at) = 'integer' \
         and typeof(report_sig) = 'text' and length(cast(report_sig as blob)) between 1 and {sig} \
         and (sig is null or (typeof(sig) = 'text' and length(cast(sig as blob)) <= {sig})) \
         and (done_at is null or typeof(done_at) = 'integer') and (objects is null or typeof(objects) = 'integer') \
         and (error is null or (typeof(error) = 'text' and length(cast(error as blob)) <= {err}))"
    );
    if terminal {
        format!("delete from restore_outcomes where request_id = ? and status <> 'running' and (status not in ('done', 'failed') or not ({shape}))")
    } else {
        format!("delete from restore_outcomes where request_id = ? and status = 'running' and not ({shape})")
    }
}

/// The latch rows of ONE request (at most three: one per status, whatever a node token inserts under its id).
#[must_use]
pub fn outcomes_of_sql() -> String {
    format!(
        "select {} from restore_outcomes o where o.request_id = ? and o.status in ({LATCH_STATUSES})",
        outcome_columns_sql("o", "o_")
    )
}

// ---- the page --------------------------------------------------------------------------------------------------------

/// Where a pass over the table stands: the position of the last row a page VISITED, whatever its shape, typed (a text id
/// as its bytes cast back to text, a BLOB as a BLOB, a NULL ends its stamp), so a page of junk advances the pass as a page of
/// requests does and no write of a node token moves a signed request across it.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    /// The row's `requested_at` as stored (an integer, or a REAL a node token wrote).
    pub stamp: Value,
    /// `typeof(id)`: `text`, `blob` or `null` (the column has TEXT affinity).
    pub kind: String,
    /// The first 65 bytes of the id, as bytes: a longer id is no request id, and its prefix puts the cursor past it and
    /// before any id that is one.
    pub id_prefix: Vec<u8>,
}

/// One row the page visited, with the latch rows it has.
#[derive(Debug, Clone)]
pub struct Entry {
    pub position: Position,
    /// `database now - requested_at`, none when the stamp is no integer.
    pub age: Option<Secs>,
    /// The bucket is one of the leader's (the token server's tick: any bucket).
    pub mine: bool,
    /// The row carries a `report_sig`.
    pub reported: bool,
    /// The request the row is, none when a signed column has no shape or is no UTF-8 text.
    pub request: Option<Request>,
    /// What the row says now (a node's word: told, never acted on).
    pub word: String,
    pub sig: Option<String>,
    /// The latch rows, as stored (not verified).
    pub outcomes: Vec<Outcome>,
}

/// A page: the visited rows in order, newest first.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub entries: Vec<Entry>,
}

impl Page {
    /// Whether the page visited as many rows as it may: the window goes on past it.
    #[must_use]
    pub fn full(&self) -> bool {
        self.entries.len() >= RESTORE_PAGE_ROWS
    }

    /// The position the next page starts after: the last row visited.
    #[must_use]
    pub fn last(&self) -> Option<&Position> {
        self.entries.last().map(|e| &e.position)
    }
}

/// The clock a page is cut by: the age of a row, the floor of the window and the bound of the first page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageClock {
    /// The control database's own clock in SQL ([`crate::control::DB_NOW_SQL`]): the leader's (a node's clock never cuts the
    /// window of requests a Worker stamped).
    Database,
    /// A clock the caller binds: the token server's tick reads the window by the Worker's clock, the one that stamped the
    /// requests and that the poll and the cap are cut by (and a test's world has no other).
    Bound(UnixSecs<WorkerClock>),
}

/// The statement of one page of the table, newest first, [`RESTORE_PAGE_ROWS`] rows VISITED, after `after` (none: from the
/// newest). `blocks`: the leader's blocks (`buckets.block_id`); none for the token server's tick, which reads every bucket.
///
/// The inner select orders and limits on the index `restore_requests_stamp_id (requested_at, id)` BEFORE any filter, so what a
/// page costs does not depend on what the table holds (ARCH29 9.11.5); the first page is bounded above by the clock's now
/// plus [`rs::STAMP_AHEAD`] (a text or BLOB stamp sorts above every number), the next ones by the cursor's row value; the
/// window is the answers' memory. The outer select joins `buckets`, LEFT JOINs the latch rows (only the three statuses the
/// table can hold, so the answer cannot fan out) and selects the leader's columns bounded and hex. Arguments in the order of the
/// marks of the text: for a bound clock its stamp twice (the age, the floor of the window) and, without a cursor, a third time (the
/// bound of the first page); for a cursor the stamp, the type, the id's bytes twice; the blocks.
#[must_use]
pub fn page_stmt(blocks: Option<&[i64]>, after: Option<&Position>, clock: PageClock) -> Stmt {
    let (now, bound) = match clock {
        PageClock::Database => (crate::control::DB_NOW_SQL, None),
        PageClock::Bound(at) => ("?", Some(Value::Integer(at.get()))),
    };
    let ttl = crate::raft::REQUEST_TTL_SECS.get();
    let ahead = rs::STAMP_AHEAD.get();
    let keyset = if after.is_some() {
        "(r.requested_at, r.id) < (?, case ? when 'blob' then ? else cast(? as text) end)"
            .to_string()
    } else {
        format!("r.requested_at <= {now} + {ahead}")
    };
    let block_filter = match blocks {
        Some(b) => format!(" and b.block_id in ({})", vec!["?"; b.len()].join(", ")),
        None => String::new(),
    };
    // the marks in the order of the text: the age in the inner select's list, the floor of its window, its keyset, then the
    // blocks of the join after it
    let mut args: Vec<Value> = Vec::new();
    if let Some(v) = &bound {
        args.push(v.clone());
        args.push(v.clone());
    }
    match after {
        Some(p) => args.extend([
            p.stamp.clone(),
            Value::Text(p.kind.clone()),
            blob_or_null(p),
            blob_or_null(p),
        ]),
        None => args.extend(bound),
    }
    args.extend(blocks.unwrap_or(&[]).iter().map(|b| Value::Integer(*b)));
    Stmt::new(
        format!(
            "select p.n as n, p.ts as ts, p.t as id_type, p.k as id_key, p.age as age_secs, (b.name is not null) as mine, \
             (p.report_sig is not null) as reported, {}, {} \
             from (select row_number() over (order by r.requested_at desc, r.id desc) as n, r.requested_at as ts, \
             typeof(r.id) as t, hex(substr(cast(r.id as blob), 1, 65)) as k, {now} - r.requested_at as age, \
             r.id as id, r.bucket as bucket, r.prefix as prefix, r.as_of as as_of, r.requested_at as requested_at, \
             r.status as status, r.sig as sig, r.report_sig as report_sig \
             from restore_requests r where r.requested_at >= {now} - {ttl} and {keyset} \
             order by r.requested_at desc, r.id desc limit {RESTORE_PAGE_ROWS}) p \
             left join buckets b on b.name = p.bucket{block_filter} \
             left join restore_outcomes o on o.request_id = p.id and b.name is not null and o.status in ({LATCH_STATUSES}) \
             order by p.n, o.status",
            rs::leader_columns_sql("p"),
            outcome_columns_sql("o", "o_"),
        ),
        args,
    )
}

fn blob_or_null(p: &Position) -> Value {
    if p.kind == "null" {
        Value::Null
    } else {
        Value::Blob(p.id_prefix.clone())
    }
}

/// The page `rows` answer: every visited row once, with the latch rows of each, in the order of the statement. An error for a
/// row whose position does not read (no pass can go on from it) and for a column the statement should have selected.
///
/// # Errors
/// The column that does not read.
pub fn read_page(rows: &Rows) -> Result<Page, crate::hrana::ColumnError> {
    let mut page = Page::default();
    let mut last_n = None;
    for r in rows.iter() {
        let n = r.int("n")?;
        if last_n == Some(n) {
            if let (Some(entry), Some(o)) = (page.entries.last_mut(), Outcome::of_row(&r, "o_")) {
                entry.outcomes.push(o);
            }
            continue;
        }
        last_n = Some(n);
        let stamp = r.column("ts")?.clone();
        let kind = match r.column("id_type")? {
            Value::Text(t) => t.clone(),
            other => {
                return Err(crate::hrana::ColumnError::Type {
                    col: "id_type".into(),
                    want: "text",
                    found: other.kind_name(),
                })
            }
        };
        let id_prefix = match r.column("id_key")? {
            Value::Text(hex) => crate::hex_decode(hex).unwrap_or_default(),
            _ => Vec::new(),
        };
        let age = match r.column("age_secs")? {
            // a stamp ahead of the clock has no age (D11)
            Value::Integer(i) => Some(Secs::from_i64(*i).unwrap_or(Secs::ZERO)),
            _ => None,
        };
        let mut entry = Entry {
            position: Position {
                stamp,
                kind,
                id_prefix,
            },
            age,
            mine: r.int("mine")? != 0,
            reported: r.int("reported")? != 0,
            request: Request::of_row(&r),
            word: rs::status_of(&r),
            sig: rs::sig_of(&r),
            outcomes: Vec::new(),
        };
        if let Some(o) = Outcome::of_row(&r, "o_") {
            entry.outcomes.push(o);
        }
        page.entries.push(entry);
    }
    Ok(page)
}

/// The token server's retention of the latch rows, [`rs::DROP_BATCH_ROWS`] at a time like the requests' (the statement names a rowid
/// only to select and delete in itself): one argument, the stamp before which a row goes.
#[must_use]
pub fn drop_outcomes_sql() -> String {
    format!(
        "delete from restore_outcomes where rowid in (select rowid from restore_outcomes where latched_at < ? limit {})",
        rs::DROP_BATCH_ROWS
    )
}

/// The statement that reads the database's clock: the first one of a stint (it sets the leader's floor). One column, `now`.
#[must_use]
pub fn db_now_stmt() -> Stmt {
    Stmt::new(
        format!("select {} as now", crate::control::DB_NOW_SQL),
        Vec::new(),
    )
}

#[cfg(test)]
#[path = "tests/restore_latch_tests.rs"]
mod tests;

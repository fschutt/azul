//! The status words of a restore request, and what may be decided from them (REVIEW28 X-AR2-A4).
//!
//! `restore_requests` is the queue of the drives' point-in-time restores (D38): the token server
//! queues a row, signed by a token-master generation over its request (`rowsig::restore_msg`: id,
//! bucket, prefix, as_of, requested_at), and the leader of the bucket's block works it. The row's
//! `status`, `done_at`, `objects` and `error` are a REPORT the leader writes. Turso grants a node's
//! token its verbs per table and never per column ([`crate::authority`]), so any node token can put
//! any word into `status`, and the signature does not cover it: a node that wrote `done` over a
//! signed, queued request made the leader, which worked only the rows that said `queued`, skip it
//! for good, and the customer's restore was cancelled without a word.
//!
//! So nothing that acts is decided from the word. Whether a request RAN is the leader's own replica:
//! every page of a restore is proposed under a request id derived from the request's id
//! (`repair::restore_page_id`), and the state machine keeps the answer of each page under it
//! ([`RestoreRan`]); a page proposed again answers with its first answer and applies nothing twice
//! (K2-4). [`leader_next`] is that decision, one function and a truth table, for every word a
//! writer may leave in the column, the unknown ones too.
//!
//! A node token can also edit a SIGNED column of a queued row (or its `sig`) together with a word.
//! The leader then finds a row that does not verify and runs nothing for it, and the customer's
//! poll must not read the word either: the token server re-verifies the row before it answers
//! ([`ALTERED`], `rowsig::restore_signed`) and the leader says so once per request
//! (`repair::RestoreMemory`). What the executor reports (status, objects, error, done_at) is
//! still an unsigned report in a row any node token may write: its cure, the report in a
//! node-signed row, is RF19's and B30-T-SCHEMA's (X-DELTA-NODE5-1).
//!
//! # The shape of a row (X-DELTA-OFFSITE5-1, -2, X-DELTA-OFFSITE6-6)
//!
//! Turso grants the same node token every verb on the table, and SQLite keeps any value in any
//! column (a BLOB or a NULL in `id`, which is no `not null`, a 1 MiB text in `prefix`, `9e999` in an
//! integer column, a text that is no UTF-8). Three rounds of review found a hole each in a different shape of one row, so the
//! class is closed here, once: EVERY read of this table - the leader's queue and sweep, the token
//! server's cap, poll and tick, the key rotation, `azctl` - selects only columns that are TYPED, BOUNDED and LOSSLESS
//! IN SQL ([`leader_columns_sql`], [`report_columns_sql`]: a value out of shape reads as NULL, and a text column is
//! selected as the HEX of its bytes, so an answer holds nothing the control database could fail to write as JSON - no NUL,
//! no control character, no byte that is not UTF-8, which SQL cannot tell from a text that is), keeps out the rows whose
//! signed columns are not of the shape the token server writes ([`signed_shape_sql`], [`request_shape_sql`]) and
//! has a limit; the same shape is read in Rust, strictly ([`Request::of_row`]: a column that is not of
//! its type, or a text that is no UTF-8, reads as no request, never as a default that a signature could match, such as
//! `""` or `0`). The two are one definition, the Rust one stricter for exactly the UTF-8 that SQL cannot state: a test
//! holds them together over every shape a node token can store (`restore_matrix`).
//!
//! # The key of a row (X-DELTA-OFFSITE7-1)
//!
//! The shape closes what a node token can WRITE into a row; the key closes what it can DO to one between two reads. Every value of
//! every row can change (an UPDATE), rows come and go (an INSERT, a DELETE), and the `rowid` - no column of the schema, covered by no
//! signature - can be chosen at an insert and reassigned by an update. A reader that pages, orders or names a row by a value the node
//! token controls loses a signed request the moment the token moves it across the reader's cursor, page or list: the fourth review
//! round found the sweep's cursor on the `rowid` (1,000 junk rows and two UPDATEs a pass kept a request out of an hour of sweeps).
//! So no statement over the table does: [`key_sql`] is the hex of the id's bytes, which the token server signs and the primary key
//! makes unique, and every statement that orders, pages or names a row across two reads stands on it. The matrix tests it as a
//! second dimension (`restore_matrix::edits`: every UPDATE of every column, the rowid included, applied between two reads of a
//! reader) and a source gate reads the whole backend for a statement over the table that names a `rowid`
//! (`tests/restore_keys_gate_tests.rs`). The key fixes the place of a SIGNED row; it does not fix the rows around it: a node token
//! writes junk rows and moves the ones it wrote, so the number of rows between a reader's cursor and a signed request is its
//! choice, and a bounded read that goes on from a cursor can be kept off the request for as long as the token moves its rows in
//! front of it again (1,000 rows and one UPDATE after each sweep: the price in `authority.rs`, X-DELTA-OFFSITE8B-4, open).

use crate::hrana::{Row, Value};

/// A status word the leader or the token server writes. Anything else in the column is somebody's
/// garbage and reads as no word ([`RestoreStatus::parse`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RestoreStatus {
    /// Queued by the token server (the column's default).
    Queued,
    /// A leader works it (no leader writes this today; the token server counts it as waiting).
    Running,
    /// Every page applied.
    Done,
    /// A page answered with something that is no restored page.
    Failed,
    /// The leader refused it: not signed, or past the answers' memory.
    Refused,
}

impl RestoreStatus {
    /// Every word, in the order of the lifecycle.
    pub const ALL: [RestoreStatus; 5] = [
        RestoreStatus::Queued,
        RestoreStatus::Running,
        RestoreStatus::Done,
        RestoreStatus::Failed,
        RestoreStatus::Refused,
    ];

    /// The word as the column holds it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            RestoreStatus::Queued => "queued",
            RestoreStatus::Running => "running",
            RestoreStatus::Done => "done",
            RestoreStatus::Failed => "failed",
            RestoreStatus::Refused => "refused",
        }
    }

    /// The word `word` is; none for any other text.
    #[must_use]
    pub fn parse(word: &str) -> Option<RestoreStatus> {
        RestoreStatus::ALL.into_iter().find(|s| s.as_str() == word)
    }

    /// Whether the request still waits for the leader (it counts toward a drive's cap of restores
    /// at once).
    #[must_use]
    pub const fn waiting(self) -> bool {
        matches!(self, RestoreStatus::Queued | RestoreStatus::Running)
    }

    /// Whether the request has ended (the token server drops such rows once they are old).
    #[must_use]
    pub const fn finished(self) -> bool {
        !self.waiting()
    }
}

/// The words of the status column that satisfy `keep`, as an SQL list (`'done', 'failed', ...`): the
/// one place a statement gets its words from, so none carries a hand-typed list.
fn words_sql(keep: fn(&RestoreStatus) -> bool) -> String {
    RestoreStatus::ALL
        .iter()
        .filter(|s| keep(s))
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The words of a request that ended ([`RestoreStatus::finished`]) as an SQL list.
#[must_use]
pub fn ended_words_sql() -> String {
    words_sql(|s| s.finished())
}

/// The words of a request that waits ([`RestoreStatus::waiting`]) as an SQL list.
#[must_use]
pub fn waiting_words_sql() -> String {
    words_sql(|s| s.waiting())
}

/// What the token server's poll of a restore request answers (as the `error` of a `refused`
/// request, the shape the drive already reads) when the row does not verify under any token-master
/// generation the server holds: a signed column (id, bucket, prefix, as_of, requested_at) or the
/// `sig` was edited after the request was queued, or the row was written by someone else. Never
/// the stored word: a row whose signed columns were edited must not read `done`
/// (X-DELTA-NODE5-1). It says what is known and no more: the poll cannot tell an edit from a generation
/// the server no longer holds (a rotation signs every row again, so that is a request older than two
/// rotations), and the request may have RUN. Asking again would roll the prefix back to its `as_of` a
/// second time and take every later write with it, so the safe answer is to look at the drive first
/// (X-DELTA-OFFSITE4-4: it said "altered: run the restore again" to a customer whose restore had run).
pub const ALTERED: &str =
    "this request could not be verified: look at the drive before you ask again";

/// How far past the clock it is read against a request's `requested_at` may lie. The token server
/// stamps a request with its own clock (a Worker's) a moment before the insert, and a reader's - the
/// control database's - is seconds from it, never minutes: a stamp further ahead is no request's
/// ([`stamp_shape_sql`]).
pub const STAMP_AHEAD: crate::units::Secs = crate::units::Secs::mins(5);

/// The longest `id` of a request, in bytes: the token server makes `r_` and 26 characters
/// (`random_id`), and an id this wide is a row nobody can address, name or page by.
pub const ID_MAX: usize = 64;
/// The longest bucket name a request names, in bytes (S3's 63, and the token server's own `d-` and 26
/// characters).
pub const BUCKET_MAX: usize = 64;
/// The longest prefix a restore request names, in bytes: an S3 key's. The token server refuses a longer
/// one; every reader of the table holds a row to it (moved here from the token server's route:
/// X-DELTA-OFFSITE5-2).
pub const PREFIX_MAX: usize = 1_024;
/// The most bytes of a status a reader takes: the longest word is `refused`. A text that is longer, one with a NUL in it
/// (`queued`, a NUL and more must never read as the word `queued`), one that is no UTF-8 or none at all reads as
/// [`NOT_A_WORD`] ([`status_of`]), never as a prefix that could be a word of the vocabulary. The row is still selected:
/// the word is a report that cancels nothing, so a row must not drop out of a read for it (X-DELTA-OFFSITE5-2).
pub const STATUS_MAX: usize = 16;
/// The most BYTES of the `error` text the poll answers.
pub const ERROR_MAX: usize = 512;
/// What a status that is no clean word reads as (a BLOB, a text past [`STATUS_MAX`] bytes, a text with a NUL in it, a text
/// that is no UTF-8).
pub const NOT_A_WORD: &str = "(not a word)";

/// `name` of the table as a statement names it: `alias.name`, or `name` alone for no alias.
fn col_of(alias: &str, name: &str) -> String {
    if alias.is_empty() {
        name.to_string()
    } else {
        format!("{alias}.{name}")
    }
}

/// SQL for "`col` is TEXT of `min` to `max` BYTES". The length is counted over the value cast to a blob:
/// `length` of a text stops at the first NUL, so a text of 88 characters, a NUL and a megabyte beyond it
/// would pass a character count and be selected whole.
#[must_use]
pub fn text_shape_sql(col: &str, min: usize, max: usize) -> String {
    format!("(typeof({col}) = 'text' and length(cast({col} as blob)) between {min} and {max})")
}

/// SQL for "this `id` is one a reader can address": text of one to [`ID_MAX`] bytes (never a BLOB or a NULL, which
/// [`Row::str`] reads as `""`, and never a megabyte): X-DELTA-OFFSITE5-1.
#[must_use]
pub fn id_shape_sql(col: &str) -> String {
    text_shape_sql(col, 1, ID_MAX)
}

/// SQL for "`col` is an integer" (the storage class: a REAL, a text or a NULL in an integer column is not one).
#[must_use]
pub fn int_shape_sql(col: &str) -> String {
    format!("typeof({col}) = 'integer'")
}

/// SQL for "this `requested_at` has the shape the token server writes": an integer (a node token may
/// store any text in the INTEGER column, SQLite keeps what is not a number and sorts it after every
/// number) not after `now` plus [`STAMP_AHEAD`]. `col` is the column as the statement names it, `now` an
/// SQL expression for the clock the stamp is read against: the database's own
/// ([`crate::control::DB_NOW_SQL`]) or a `?` the caller binds. A stamp that has no such shape orders
/// before every real request in a newest-first read, so the leader's sweep takes only rows that have it
/// and the token server's tick drops the rows that have not (X-DELTA-OFFSITE4-1, -5): the shape is one
/// definition for both.
#[must_use]
pub fn stamp_shape_sql(col: &str, now: &str) -> String {
    format!(
        "(typeof({col}) = 'integer' and {col} <= {now} + {})",
        STAMP_AHEAD.get()
    )
}

/// SQL for "this `sig` has the shape the token server writes": text of the length of a signature
/// ([`crate::keys::ed::SIG_B64_LEN`], counted in bytes: [`text_shape_sql`]). A row without one (a node token's
/// insert that skips the column, or writes a short text, or a blob) is no signed request whatever the leader's
/// check would say, and costs the leader nothing if SQL keeps it out of the sweep.
#[must_use]
pub fn sig_shape_sql(col: &str) -> String {
    text_shape_sql(
        col,
        crate::keys::ed::SIG_B64_LEN,
        crate::keys::ed::SIG_B64_LEN,
    )
}

/// SQL for "the five columns the token server signs (id, bucket, prefix, as_of, requested_at) have the
/// shape it writes": the ids and the texts of the lengths above, the two numbers integers. `alias` names the
/// table in the statement (none: the columns alone). A row that has not is no request: nothing can address it
/// and no signature of the token server covers it, and what is selected of it must never reach a reader.
#[must_use]
pub fn signed_shape_sql(alias: &str) -> String {
    let c = |name: &str| col_of(alias, name);
    format!(
        "({} and {} and {} and {} and {})",
        id_shape_sql(&c("id")),
        text_shape_sql(&c("bucket"), 1, BUCKET_MAX),
        text_shape_sql(&c("prefix"), 0, PREFIX_MAX),
        int_shape_sql(&c("as_of")),
        int_shape_sql(&c("requested_at")),
    )
}

/// [`signed_shape_sql`] and a `sig` of the shape of a signature ([`sig_shape_sql`]): a row SQL cannot tell from a
/// request the token server made, and the only kind a reader has to check. Clock free; the sweep and the tick add
/// [`stamp_shape_sql`].
#[must_use]
pub fn request_shape_sql(alias: &str) -> String {
    format!(
        "({} and {})",
        signed_shape_sql(alias),
        sig_shape_sql(&col_of(alias, "sig"))
    )
}

/// A column of `restore_requests`, for the lists the statements select.
#[derive(Clone, Copy)]
enum Col {
    Id,
    Bucket,
    Prefix,
    AsOf,
    RequestedAt,
    Status,
    DoneAt,
    Objects,
    Error,
    Sig,
    ReportNode,
    ReportSig,
}

/// The seven columns the leader uses of a row.
const LEADER_COLS: [Col; 7] = [
    Col::Id,
    Col::Bucket,
    Col::Prefix,
    Col::AsOf,
    Col::RequestedAt,
    Col::Status,
    Col::Sig,
];

/// Every column, for the readers that show the report too (the poll, `azctl`).
const REPORT_COLS: [Col; 12] = [
    Col::Id,
    Col::Bucket,
    Col::Prefix,
    Col::AsOf,
    Col::RequestedAt,
    Col::Status,
    Col::DoneAt,
    Col::Objects,
    Col::Error,
    Col::Sig,
    Col::ReportNode,
    Col::ReportSig,
];

impl Col {
    fn name(self) -> &'static str {
        match self {
            Col::Id => "id",
            Col::Bucket => "bucket",
            Col::Prefix => "prefix",
            Col::AsOf => "as_of",
            Col::RequestedAt => "requested_at",
            Col::Status => "status",
            Col::DoneAt => "done_at",
            Col::Objects => "objects",
            Col::Error => "error",
            Col::Sig => "sig",
            Col::ReportNode => "report_node",
            Col::ReportSig => "report_sig",
        }
    }

    /// The column as a read takes it: its value when that is of the column's type and size, else NULL. A text column is the
    /// HEX of its bytes (`hex(cast(c as blob))`, decoded by [`text_of`], [`status_of`], [`error_of`]): what comes back is
    /// ASCII whatever the text holds, so a NUL, a control character or a byte that is no UTF-8 never reaches the control
    /// database's JSON, which may refuse an answer it cannot write (X-DELTA-OFFSITE6-6: nobody can say how the pinned sqld
    /// does it, and SQL cannot say whether a text is UTF-8). An error is cut to its first [`ERROR_MAX`] BYTES. Whatever a
    /// node token stored, the value that comes back is small, of the type the code reads and at most twice the bytes
    /// of the shape.
    fn bounded_sql(self, alias: &str) -> String {
        let c = col_of(alias, self.name());
        let text = |max: usize| {
            format!(
                "case when typeof({c}) = 'text' and length(cast({c} as blob)) <= {max} then hex(cast({c} as blob)) end"
            )
        };
        let int = || format!("case when typeof({c}) = 'integer' then {c} end");
        match self {
            Col::Id => text(ID_MAX),
            Col::Bucket => text(BUCKET_MAX),
            Col::Prefix => text(PREFIX_MAX),
            Col::Status => text(STATUS_MAX),
            Col::Sig | Col::ReportSig => text(crate::keys::ed::SIG_B64_LEN),
            Col::AsOf | Col::RequestedAt | Col::DoneAt | Col::Objects | Col::ReportNode => int(),
            Col::Error => format!(
                "case when typeof({c}) = 'text' then hex(substr(cast({c} as blob), 1, {ERROR_MAX})) end"
            ),
        }
    }
}

/// The select list of `cols`, each bounded ([`Col::bounded_sql`]) and named as the column.
fn list_sql(alias: &str, cols: &[Col]) -> String {
    cols.iter()
        .map(|c| format!("{} as {}", c.bounded_sql(alias), c.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the leader selects of a request row: `id, bucket, prefix, as_of, requested_at, status, sig` and nothing
/// else, each typed, bounded and lossless in SQL ([`Col::bounded_sql`]: a text is the hex of its bytes). A page of 200
/// such rows is about 115 KB for requests of the usual size and at most about 0.53 MB whatever the table holds (every
/// text as long as the shape lets it be: two characters a byte, whatever the byte is), against the 10,000,000 bytes the
/// control database answers, so no column the leader does not use (the report) can fail it, and no value of a shape the
/// code does not read ever reaches it. `alias` names `restore_requests` in the statement.
#[must_use]
pub fn leader_columns_sql(alias: &str) -> String {
    list_sql(alias, &LEADER_COLS)
}

/// Every column of a request row, each typed and bounded in SQL: what the poll and `azctl` show.
#[must_use]
pub fn report_columns_sql(alias: &str) -> String {
    list_sql(alias, &REPORT_COLS)
}

/// A restore request as the token server wrote it: the five columns its signature covers, each read as the
/// type and size it has when the token server writes it (X-DELTA-OFFSITE5-1). The one reading of a row for the
/// leader's check, the token server's poll and cap, the key rotation and `azctl`: [`Request::of_row`] is none
/// for a row with a column of another type or a size beyond the shape, and the lenient reads of [`Row::str`] and
/// [`Row::i64`] are never used for these columns (a BLOB id read as `""` skipped every later row of its stamp in
/// the sweep's cursor; a BLOB prefix read as `""` could match the signature of a whole-drive request that the
/// leader's SQL had kept out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub bucket: String,
    pub prefix: String,
    pub as_of: i64,
    /// When the token server queued it, on its clock (a Worker's).
    pub requested_at: crate::units::UnixSecs<crate::units::WorkerClock>,
}

/// The bytes of a text column of a row one of this module's select lists made: the hex it carries ([`Col::bounded_sql`])
/// decoded. None for NULL (a column that was no text, or longer than its bound) and for anything that is not hex, such
/// as the plain text of a column some reader selected as it is: that is never taken for the bytes of one.
pub fn bytes_of(r: &Row<'_>, name: &str) -> Option<Vec<u8>> {
    match r.column(name) {
        Ok(Value::Text(hex)) => crate::hex_decode(hex),
        _ => None,
    }
}

/// A text column of `min` to `max` BYTES that is UTF-8, strictly: none for NULL, for a length outside the shape and for
/// bytes that are no UTF-8 (SQL cannot state the last, so this is where it is held).
pub fn text_of(r: &Row<'_>, name: &str, min: usize, max: usize) -> Option<String> {
    let bytes = bytes_of(r, name)?;
    if !(min..=max).contains(&bytes.len()) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

impl Request {
    /// The request `r` holds: none when a signed column is not of the shape of [`signed_shape_sql`] (the same
    /// definition in Rust: the storage class, the byte lengths) or is a text that is no UTF-8, or the row lacks the
    /// column.
    #[must_use]
    pub fn of_row(r: &Row<'_>) -> Option<Request> {
        let int = |name: &str| match r.column(name) {
            Ok(Value::Integer(i)) => Some(*i),
            _ => None,
        };
        Some(Request {
            id: text_of(r, "id", 1, ID_MAX)?,
            bucket: text_of(r, "bucket", 1, BUCKET_MAX)?,
            prefix: text_of(r, "prefix", 0, PREFIX_MAX)?,
            as_of: int("as_of")?,
            requested_at: crate::units::UnixSecs::new(int("requested_at")?),
        })
    }

    /// What the token server signed for this request ([`crate::rowsig::restore_msg`]).
    #[must_use]
    pub fn msg(&self) -> Vec<u8> {
        crate::rowsig::restore_msg(
            &self.id,
            &self.bucket,
            &self.prefix,
            self.as_of,
            self.requested_at.get(),
        )
    }
}

/// The signature of a row, strictly: its text, and none for a NULL, a BLOB (whose base64 [`Row::opt_str`] read
/// as a signature), bytes that are no UTF-8 or a column the row lacks.
#[must_use]
pub fn sig_of(r: &Row<'_>) -> Option<String> {
    text_of(r, "sig", 0, crate::keys::ed::SIG_B64_LEN)
}

/// SQL for the KEY of a row: the hex of its id's bytes (`hex(cast(r.id as blob))`, upper case, ASCII whatever the id holds).
/// The one key every reader of the table orders, pages and names a row by (X-DELTA-OFFSITE7-1). It is a function of the
/// `id`, which the token server signs, so a node token cannot change it without making the row a different, unverifiable one;
/// the `rowid`, which the first fix of this class used, is the one key of a row a node token CAN change with a plain UPDATE.
/// Over the rows of the shape ([`signed_shape_sql`]: a TEXT id of 1 to [`ID_MAX`] bytes) it is injective - a text is its
/// bytes, and `id` is the primary key - so the order it makes is TOTAL: the place of a SIGNED row against a cursor on it is
/// fixed by its signed columns, whatever a node token writes into the others, however often it does (the place of a row the node
/// token wrote itself is not: it moves it). (A BLOB `id` with the same bytes has the same hex; the shape keeps it out.) `alias`
/// names the table in the statement.
#[must_use]
pub fn key_sql(alias: &str) -> String {
    format!("hex(cast({} as blob))", col_of(alias, "id"))
}

/// The key of a row (its `id` column as a select list of this module makes it: [`key_sql`]'s hex, which [`Col::Id`]
/// selects) as the text the next page binds. An error for a NULL (an id that is no text of the shape), for a text that is no hex
/// and for one that holds no bytes or more than [`ID_MAX`]: a row whose key does not read is never a position.
pub fn key_of(r: &Row<'_>) -> Result<String, crate::hrana::ColumnError> {
    let bad = |found: &'static str| crate::hrana::ColumnError::Type {
        col: "id".into(),
        want: "the hex of an id of 1 to 64 bytes",
        found,
    };
    match r.column("id")? {
        Value::Text(hex) => match crate::hex_decode(hex) {
            Some(b) if (1..=ID_MAX).contains(&b.len()) => Ok(hex.to_ascii_uppercase()),
            _ => Err(bad("text that is no such hex")),
        },
        Value::Null => Err(crate::hrana::ColumnError::Null("id".into())),
        other => Err(bad(other.kind_name())),
    }
}

/// The BYTES of the id of a row of one of this module's select lists (the hex [`Col::Id`] selects, decoded): none for a NULL, a
/// text that is no hex and a length outside the shape. It names a row whose id is no UTF-8 text, which no `String` can hold
/// ([`REFUSE_BYTES_SQL`]).
#[must_use]
pub fn id_bytes_of(r: &Row<'_>) -> Option<Vec<u8>> {
    bytes_of(r, "id").filter(|b| (1..=ID_MAX).contains(&b.len()))
}

/// The word a row says, as a reader gets it: a text of at most [`STATUS_MAX`] bytes that is UTF-8 and has no NUL in it,
/// whole; any other status - a megabyte, a BLOB, a NUL in it, bytes that are no UTF-8, none - is [`NOT_A_WORD`], never a
/// prefix of the stored text (which could be a word of the vocabulary: `queued`, a NUL and more).
#[must_use]
pub fn status_of(r: &Row<'_>) -> String {
    match bytes_of(r, "status").map(String::from_utf8) {
        Some(Ok(word)) if !word.contains('\0') => word,
        _ => NOT_A_WORD.to_string(),
    }
}

/// A text column of a row for a reader that only SHOWS it (`azctl`, the poll's `error`): its bytes read lossily, a byte
/// that is no UTF-8 shown as U+FFFD; none for NULL. Never for a column that is signed or acted on: those are read strictly
/// ([`Request::of_row`]).
#[must_use]
pub fn lossy_of(r: &Row<'_>, name: &str) -> Option<String> {
    bytes_of(r, name).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The report's `error` of a row, for a reader that shows it ([`lossy_of`]): its first [`ERROR_MAX`] bytes.
#[must_use]
pub fn error_of(r: &Row<'_>) -> Option<String> {
    lossy_of(r, "error")
}

/// The leader's refusal of a queued request (not signed, or older than the answers' memory): only
/// a row that still says `queued` takes it, so a refusal never overwrites an end.
pub const REFUSE_SQL: &str =
    "update restore_requests set status = 'refused', error = ? where id = ? and status = 'queued'";

/// The leader's refusal of a queued row that is no request by the BYTES of its id: a row with a text that is no UTF-8 in a
/// column SQL cannot tell it for (X-DELTA-OFFSITE6-6), which may be the id itself, so no `String` names it. Its two arguments are
/// the reason and the id's bytes as a BLOB ([`id_bytes_of`]); `cast(? as text)` makes the text the row holds, so the primary key
/// finds it and no other. Written only while the row still says `queued`, so a refusal never overwrites an end. It named the row
/// by its `rowid` before (X-DELTA-OFFSITE7-1): a number a node token reassigns between the leader's read and this write, so the
/// refusal could land on the row that held it by then - a signed request - and the id is the one name of a row that is signed.
pub const REFUSE_BYTES_SQL: &str =
    "update restore_requests set status = 'refused', error = ? where id = cast(? as text) and status = 'queued'";

/// The leader's refusal of a request that does not verify and says a word nobody ends a request with (`running`, or
/// no word at all): its three arguments are the reason, the id and the word it read. Written only while the row
/// still says that word, and never over an end ([`ended_words_sql`] kept out in SQL as well), so a node's
/// word-edit cannot be turned into a lost report. The row then ends as `refused` and leaves the six days the sweep
/// reads such a word for, for the one hour and the 30 days of an ended request (X-DELTA-OFFSITE5-3).
pub const REFUSE_ODD_SQL: &str = "update restore_requests set status = 'refused', error = ? where id = ? and status = ? and status not in ('done', 'failed', 'refused') and status <> 'queued'";

/// The leader's word of how a request ended: status, when, how many objects, and why not.
pub const FINISH_SQL: &str =
    "update restore_requests set status = ?, done_at = ?, objects = ?, error = ? where id = ?";

/// The restores of a bucket that WAIT, as the token server reads them before it queues another (ARCH31-4R, ARCH29 9.11.5, X-DELTA-4RD-3
/// and -12): a request waits when it has the shape the token server writes, was made since the stamp the six-day window starts at, has no
/// terminal latch row (`restore_outcomes`: the anti-join cannot verify a row, so a latch a node token forged can only LOWER the count) and
/// is either made since the stamp the one-hour reach starts at or has a `running` latch row (a leader began it: a long restore counts for
/// as long as it runs). A request older than the reach that nobody reported on does not count: its customer's poll says "not started: ask
/// again" and the new request must be accepted. The word of the row is read by nothing here: a node's `queued` over a finished request
/// counts for nothing (X-OFFSITE2-1). The rows come with the columns the leader reads, bounded and hex ([`leader_columns_sql`]), by the
/// index `restore_requests_bucket (bucket, requested_at)`, the oldest first, and the LIMIT is inside, before the shape: what the read costs
/// does not grow with the rows a node token writes for the bucket. The token server verifies each row's signature and counts the ones it
/// signed. Arguments: the bucket, the stamp the six-day window starts at, [`WAITING_ROWS_MAX`], the stamp the reach starts at.
#[must_use]
pub fn waiting_rows_sql() -> String {
    format!(
        "select {} from (select r.id as id, r.bucket as bucket, r.prefix as prefix, r.as_of as as_of, r.requested_at as requested_at, \
         r.status as status, r.sig as sig from restore_requests r where r.bucket = ? and r.requested_at >= ? \
         order by r.requested_at limit ?) p \
         where {} and not exists (select 1 from restore_outcomes o where o.request_id = p.id and o.status <> 'running') \
         and (p.requested_at >= ? or exists (select 1 from restore_outcomes o where o.request_id = p.id and o.status = 'running')) \
         order by p.requested_at",
        leader_columns_sql("p"),
        request_shape_sql("p")
    )
}

/// The most waiting rows one count reads. Rows past it are not seen, so the guard below counts them
/// whatever their signature says: a drive with more than this many unsigned rows waiting is refused, which
/// takes that many node-token writes per bucket of the shape the token server writes (a row of another shape is
/// neither read nor counted). Nothing writes or refuses a `running` row (the leader's queue and its
/// refusals take `queued`), so such a row ends when the token server's tick drops it
/// ([`drop_waiting_sql`], [`drop_unsigned_waiting_sql`], [`drop_unshaped_sql`], and the tick's own check of the
/// signature): once it is older than the leader would refuse a request anyway, an hour after it was written when
/// it carries no signature of the shape the token server writes or one that does not verify, or at once when its
/// columns have no shape (X-DELTA-OFFSITE4-5, X-DELTA-OFFSITE5-3).
pub const WAITING_ROWS_MAX: i64 = 100;

/// The same count as a guard of the queueing transaction, after the new request is in it: the requests of the bucket made since the stamp
/// the ONE-HOUR reach starts at (the window of the guard only: a row of any word that the tick keeps for 30 days must not count for ever,
/// and do not widen it alone) that have the shape and no terminal latch row, less the ones the token server read and found unsigned
/// (`json_each` of their keys, a JSON array of the hex texts [`key_sql`] makes), at most `limit` of them counted (the new request is one;
/// a flood of rows naming the bucket cannot make the customer's POST slow). A concurrent request's row is signed and is not in the list, so
/// it counts and two requests sent at once never both pass; a row a node token writes after the read counts until the next request reads
/// it. A row of another shape never counts. Arguments: the bucket, the stamp the reach starts at, the JSON array, the most rows to count
/// (one more than the cap), the cap.
#[must_use]
pub fn waiting_limit_sql() -> String {
    format!(
        "select 1 where (select count(*) from (select 1 from restore_requests r where r.bucket = ? and r.requested_at >= ? and {} \
         and not exists (select 1 from restore_outcomes o where o.request_id = r.id and o.status <> 'running') \
         and {} not in (select value from json_each(?)) limit ?)) <= ?",
        request_shape_sql("r"),
        key_sql("r")
    )
}

/// The token server's read of one request for the poll: every column, each typed and bounded
/// ([`report_columns_sql`]), by id and bucket. A column a node token filled with a megabyte or a BLOB reads as NULL,
/// the row then does not verify ([`Request::of_row`]) and the poll answers [`ALTERED`], where `select *` answered
/// an error for the one row that is too large (X-DELTA-OFFSITE5-2).
#[must_use]
pub fn poll_sql() -> String {
    format!(
        "select {} from restore_requests r where r.id = ? and r.bucket = ?",
        report_columns_sql("r")
    )
}

/// How many rows one delete of the tick takes at most: a flood of N rows is N / this many statements over several
/// ticks, never one delete of N rows under the control database's write lock (X-DELTA-OFFSITE5-6).
pub const DROP_BATCH_ROWS: usize = 1_000;

/// How many such deletes of each kind one tick runs; what is left waits for the next tick and is told
/// ([`DROP_BATCH_ROWS`]).
pub const DROP_BATCHES: usize = 5;

/// A `delete` of at most [`DROP_BATCH_ROWS`] rows that satisfy `pred`.
fn drop_batch_sql(pred: &str) -> String {
    format!(
        "delete from restore_requests where rowid in (select rowid from restore_requests where {pred} limit {DROP_BATCH_ROWS})"
    )
}

/// The token server's drop of the requests that ended ([`RestoreStatus::finished`]) once they are
/// old, [`DROP_BATCH_ROWS`] at a time. The one argument is the stamp before which a row goes. The words are held
/// to the enum's by a test.
#[must_use]
pub fn drop_finished_sql() -> String {
    drop_batch_sql(&format!(
        "status in ({}) and requested_at < ?",
        ended_words_sql()
    ))
}

/// The token server's drop of the requests that have not ended - `queued`, `running` and any other word, which
/// the leader reads for the six days of [`crate::order::RESTORE_MAX_AGE`] too - once they are
/// older than the age after which the leader refuses a request (repair.rs `restore_rows`: a queued one older than
/// `RESTORE_MAX_AGE` gets `refused`, a row with any other word is left alone). The one argument is the stamp
/// before which a row goes. A `running` row nobody writes or refuses stayed for ever, and a hundred forged ones
/// shut a drive's cap of restores for good (X-DELTA-OFFSITE4-5); a row with a word none of the five stayed for ever
/// as well (X-DELTA-OFFSITE5-3). The words are the enum's, built from it.
#[must_use]
pub fn drop_waiting_sql() -> String {
    drop_batch_sql(&format!(
        "status not in ({}) and requested_at < ?",
        ended_words_sql()
    ))
}

/// The token server's drop of the requests that have not ended and carry no `sig` of the shape the token
/// server writes ([`sig_shape_sql`]: none, a short one, a blob), once they are older than the stamp its
/// one argument names. The token server writes a request with its signature in the same insert, so a
/// waiting row without one is a node token's, whatever its stamp: the leader refuses a queued one within
/// seconds, nobody touches a `running` one, and a hundred of them shut a drive's cap of restores for as long
/// as they stay (X-DELTA-OFFSITE4-5). The grace lets the leader tell a queued one first.
#[must_use]
pub fn drop_unsigned_waiting_sql() -> String {
    drop_batch_sql(&format!(
        "status not in ({}) and requested_at < ? and not {}",
        ended_words_sql(),
        sig_shape_sql("sig")
    ))
}

/// The token server's drop of the rows whose signed columns have no shape the token server writes
/// ([`signed_shape_sql`]: a BLOB or NULL id, a megabyte of prefix, a text stamp) or whose `requested_at` lies after
/// `now` plus [`STAMP_AHEAD`], whatever their word: such a row orders before every real request of a newest-first
/// read, cannot be addressed by its id, and no other drop reaches it (a text stamp is never below a number, a
/// stamp in the far future never below a cutoff). The one argument is `now`, the clock the stamp is read against:
/// the tick passes the clock AT THE DELETE, not the one it started with, so a request queued while the earlier
/// steps of a long tick ran is no row from the future (X-DELTA-OFFSITE5-6).
#[must_use]
pub fn drop_unshaped_sql() -> String {
    drop_batch_sql(&format!(
        "not ({} and {})",
        signed_shape_sql(""),
        stamp_shape_sql("requested_at", "?")
    ))
}

/// The rows of the tick's own check of signatures: the requests that have not ended, after the KEY the first argument names
/// (the hex of an id, [`key_sql`]; the empty text for the first page: every key has bytes) and older than the stamp the
/// second names, whose columns have the shape of a request ([`request_shape_sql`], so a signature can be checked at all), in
/// the order of their keys, [`CANDIDATES_ROWS`] at a time. The tick verifies each under the masters it holds and drops the ones
/// that do not verify: such a row costs the leader a check in every sweep for six days and nothing else removes it before the
/// tick's last drop (X-DELTA-OFFSITE5-3). A signed request is never among the rows dropped: it is the one the leader still has
/// to run. The pages went by `rowid` (X-DELTA-OFFSITE7-1): a row a node token renumbers behind the page that is being read is
/// never read in that tick. The key is a function of the signed id, so the pages are a total order no UPDATE of a node token
/// changes, and every row there was when the tick began is read once.
#[must_use]
pub fn unverified_candidates_sql() -> String {
    let key = key_sql("r");
    format!(
        "select {} from restore_requests r where {key} > ? and r.status not in ({}) and r.requested_at < ? and {} order by {key} limit {CANDIDATES_ROWS}",
        leader_columns_sql("r"),
        ended_words_sql(),
        request_shape_sql("r")
    )
}

/// How many rows one read of [`unverified_candidates_sql`] returns.
pub const CANDIDATES_ROWS: usize = 500;

/// The delete of the rows [`unverified_candidates_sql`] found that do not verify: one argument, a JSON array of their keys
/// (the hex texts of [`key_sql`]). Only rows that still have the word of a request that has not ended are taken, so a request
/// the leader finished meanwhile is never dropped. It named them by their `rowid` (X-DELTA-OFFSITE7-1): a node token that
/// swapped the `rowid` of a doomed row with the one of a signed request that waits, between the tick's read and this delete,
/// made the delete take the request. The key is the id's: the row it names is the row that was read.
#[must_use]
pub fn drop_keys_sql() -> String {
    format!(
        "delete from restore_requests where typeof(id) = 'text' and {} in (select value from json_each(?)) and status not in ({})",
        key_sql(""),
        ended_words_sql()
    )
}

/// How far the leader's own replica got with a request: the answers kept under the request ids of
/// its pages, read from the first page on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreRan {
    /// The replica holds no answer of the first page: the request never applied here.
    Not,
    /// It holds the first page's answer and not the whole chain: a leader stopped half way.
    Partly,
    /// Every page applied; the objects they restored.
    Whole { objects: u64 },
    /// A page answered with something that is no restored page, said as the leader says it.
    Failed { why: String },
}

/// What the leader writes into the row once the replica says how the request stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusWrite {
    pub status: RestoreStatus,
    pub objects: Option<i64>,
    pub error: Option<String>,
}

/// What the leader does with a request whose signature and age it checked already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreNext {
    /// Propose its pages under their request ids; the pages that applied answer again and nothing
    /// applies twice.
    Run,
    /// The replica applied it and the row does not say so: write what the replica says. Nothing is
    /// proposed.
    Report(StatusWrite),
    /// The replica applied it and the row says so: nothing to do.
    Leave,
}

/// The leader's whole decision about a signed request in its window, `word` being what the row's
/// `status` holds NOW: a node's word, a leftover of a crashed leader, the leader's own, or garbage.
/// The word never cancels: a request the replica did not apply (wholly) runs, whatever the word.
///
/// | the replica      | the word        | the leader                                            |
/// |------------------|-----------------|-------------------------------------------------------|
/// | never applied    | any             | runs it                                               |
/// | applied in part  | any             | runs it (the pages applied answer again)              |
/// | applied whole    | `done`          | leaves it                                             |
/// | applied whole    | any other       | writes `done` and the object count, proposes nothing  |
/// | a page failed    | `failed`        | leaves it                                             |
/// | a page failed    | any other       | writes `failed` and why, proposes nothing             |
#[must_use]
pub fn leader_next(word: &str, ran: &RestoreRan) -> RestoreNext {
    match ran {
        RestoreRan::Not | RestoreRan::Partly => RestoreNext::Run,
        RestoreRan::Whole { objects } => {
            if word == RestoreStatus::Done.as_str() {
                RestoreNext::Leave
            } else {
                RestoreNext::Report(StatusWrite {
                    status: RestoreStatus::Done,
                    // a count past i64 is saturated: the column is a report
                    objects: Some(i64::try_from(*objects).unwrap_or(i64::MAX)),
                    error: None,
                })
            }
        }
        RestoreRan::Failed { why } => {
            if word == RestoreStatus::Failed.as_str() {
                RestoreNext::Leave
            } else {
                RestoreNext::Report(StatusWrite {
                    status: RestoreStatus::Failed,
                    objects: None,
                    error: Some(why.clone()),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every word a writer may leave in the column, and two that are no word.
    fn words() -> Vec<&'static str> {
        let mut w: Vec<&'static str> = RestoreStatus::ALL.iter().map(|s| s.as_str()).collect();
        w.extend(["", "DONE", "cancelled"]);
        w
    }

    /// X-AR2-A4: the truth table, cell by cell. A request the replica did not apply wholly runs,
    /// whatever its row says; one it applied is never run again, and its row is told what the
    /// replica says.
    #[test]
    fn x_ar2_a4_leader_next_is_the_replicas_and_never_the_words() {
        for word in words() {
            assert_eq!(
                leader_next(word, &RestoreRan::Not),
                RestoreNext::Run,
                "a request nothing applied, row says {word:?}"
            );
            assert_eq!(
                leader_next(word, &RestoreRan::Partly),
                RestoreNext::Run,
                "a request half applied, row says {word:?}"
            );
            let whole = leader_next(word, &RestoreRan::Whole { objects: 7 });
            if word == "done" {
                assert_eq!(whole, RestoreNext::Leave);
            } else {
                assert_eq!(
                    whole,
                    RestoreNext::Report(StatusWrite {
                        status: RestoreStatus::Done,
                        objects: Some(7),
                        error: None
                    }),
                    "a request applied whole, row says {word:?}"
                );
            }
            let failed = leader_next(
                word,
                &RestoreRan::Failed {
                    why: "Error(\"x\")".into(),
                },
            );
            if word == "failed" {
                assert_eq!(failed, RestoreNext::Leave);
            } else {
                assert_eq!(
                    failed,
                    RestoreNext::Report(StatusWrite {
                        status: RestoreStatus::Failed,
                        objects: None,
                        error: Some("Error(\"x\")".into())
                    }),
                    "a request whose page failed, row says {word:?}"
                );
            }
        }
    }

    #[test]
    fn the_words_parse_back_and_only_queued_and_running_wait() {
        for s in RestoreStatus::ALL {
            assert_eq!(RestoreStatus::parse(s.as_str()), Some(s));
            assert_eq!(s.finished(), !s.waiting());
        }
        assert_eq!(RestoreStatus::parse("Done"), None);
        let waiting: Vec<_> = RestoreStatus::ALL
            .into_iter()
            .filter(|s| s.waiting())
            .map(RestoreStatus::as_str)
            .collect();
        assert_eq!(waiting, ["queued", "running"]);
    }

    /// The statements the leader writes with carry the words of the vocabulary and no other.
    #[test]
    fn the_leaders_statements_name_the_vocabulary() {
        assert!(REFUSE_SQL.contains(&format!("'{}'", RestoreStatus::Refused.as_str())));
        assert!(REFUSE_SQL.contains(&format!("status = '{}'", RestoreStatus::Queued.as_str())));
        assert!(FINISH_SQL.starts_with("update restore_requests set status = ?"));
        // the refusal of an odd word takes a row only while it still says the word read, and never an end: the words
        // of its list are the enum's finished ones
        assert!(REFUSE_ODD_SQL.contains("status = ?"), "{REFUSE_ODD_SQL}");
        assert!(
            REFUSE_ODD_SQL.contains(&format!("status not in ({})", ended_words_sql())),
            "{REFUSE_ODD_SQL}"
        );
        assert!(
            REFUSE_ODD_SQL.contains(&format!("status <> '{}'", RestoreStatus::Queued.as_str())),
            "{REFUSE_ODD_SQL}"
        );
        assert_eq!(
            REFUSE_ODD_SQL.matches('?').count(),
            3,
            "the reason, the id, the word"
        );
    }

    /// X-DELTA-OFFSITE4-1: the shape the leader's sweep keeps and the token server's tick holds rows to
    /// is ONE definition, built from the signature's length (`keys::ed::SIG_B64_LEN`, held to a real
    /// signature in keys.rs) and the stamp's reach ([`STAMP_AHEAD`]); a reader names the column and the
    /// clock it reads against and nothing else. X-DELTA-OFFSITE5-1, -2: the id and the other texts are held to
    /// their byte lengths, counted over the value as a blob (a NUL cuts `length` of a text short).
    #[test]
    fn the_shape_sql_is_built_from_the_one_length_and_the_one_reach() {
        let stamp = stamp_shape_sql("r.requested_at", "?");
        assert!(
            stamp.contains("typeof(r.requested_at) = 'integer'"),
            "{stamp}"
        );
        assert!(
            stamp.contains(&format!("r.requested_at <= ? + {}", STAMP_AHEAD.get())),
            "{stamp}"
        );
        let sig = sig_shape_sql("r.sig");
        assert!(sig.contains("typeof(r.sig) = 'text'"), "{sig}");
        let len = crate::keys::ed::SIG_B64_LEN;
        assert!(
            sig.contains(&format!(
                "length(cast(r.sig as blob)) between {len} and {len}"
            )),
            "{sig}"
        );
        let id = id_shape_sql("r.id");
        assert!(id.contains("typeof(r.id) = 'text'"), "{id}");
        assert!(
            id.contains(&format!(
                "length(cast(r.id as blob)) between 1 and {ID_MAX}"
            )),
            "{id}"
        );
        // the five signed columns, then the signature: every part of a request row is named once
        let signed = signed_shape_sql("r");
        for col in ["id", "bucket", "prefix", "as_of", "requested_at"] {
            assert!(signed.contains(&format!("r.{col}")), "{col}: {signed}");
        }
        assert!(!signed.contains("r.sig"), "{signed}");
        assert!(
            request_shape_sql("r").contains(&sig),
            "the whole shape holds the signature's"
        );
        // a stamp may lie minutes ahead of the clock it is read against, not hours
        assert!(STAMP_AHEAD.get() >= 60 && STAMP_AHEAD.get() <= 600);
        // no alias: the columns alone
        assert!(
            !signed_shape_sql("").contains('.'),
            "{}",
            signed_shape_sql("")
        );
    }

    /// X-DELTA-OFFSITE5-2: what a reader selects of a row is the columns it uses, each bounded: a page of 200 rows
    /// of the leader's seven columns is small whatever a node token stored (the report columns are not selected at
    /// all), and the poll's and `azctl`'s ten are bounded too. A status is its whole word or reads as no word (a text with
    /// a NUL is none: `substr` would cut it at the NUL); nothing selects `*`.
    #[test]
    fn the_leaders_select_list_is_seven_bounded_columns_and_the_poll_s_ten() {
        let leader = leader_columns_sql("r");
        for col in [
            "id",
            "bucket",
            "prefix",
            "as_of",
            "requested_at",
            "status",
            "sig",
        ] {
            assert!(leader.contains(&format!(" as {col}")), "{col}: {leader}");
        }
        for col in ["done_at", "objects", "error"] {
            assert!(!leader.contains(col), "the leader reads no {col}: {leader}");
        }
        assert!(
            leader.contains(&format!("length(cast(r.status as blob)) <= {STATUS_MAX}")),
            "{leader}"
        );
        assert!(
            leader.contains(&format!("length(cast(r.prefix as blob)) <= {PREFIX_MAX}")),
            "{leader}"
        );
        // every text column comes back as the hex of its bytes: nothing the control database could fail to write as JSON, and
        // no cut by `substr`, which stops at a NUL (X-DELTA-OFFSITE6-6)
        for col in ["id", "bucket", "prefix", "status", "sig"] {
            assert!(
                leader.contains(&format!("then hex(cast(r.{col} as blob)) end as {col}")),
                "{col}: {leader}"
            );
        }
        assert!(!leader.contains("substr(r.status"), "{leader}");
        assert!(!leader.contains('*'), "{leader}");
        let report = report_columns_sql("r");
        for col in ["done_at", "objects", "error"] {
            assert!(report.contains(&format!(" as {col}")), "{col}: {report}");
        }
        assert!(
            report.contains(&format!(
                "then hex(substr(cast(r.error as blob), 1, {ERROR_MAX})) end as error"
            )),
            "{report}"
        );
        assert!(!report.contains('*'), "{report}");
        // the poll reads one row by id and bucket, and every statement of the cap carries the shape
        assert!(poll_sql().ends_with("where r.id = ? and r.bucket = ?"));
        assert!(
            waiting_rows_sql().contains(&request_shape_sql("p")),
            "{}",
            waiting_rows_sql()
        );
        assert!(
            waiting_limit_sql().contains(&request_shape_sql("r")),
            "{}",
            waiting_limit_sql()
        );
        // the cap's read has its LIMIT inside, before the shape, so what it costs does not grow with the rows a node token writes for the bucket
        assert!(
            waiting_rows_sql().contains("order by r.requested_at limit ?) p"),
            "{}",
            waiting_rows_sql()
        );
        assert!(waiting_rows_sql().ends_with("order by p.requested_at"));
        // the cap names the rows it found unsigned by their KEY, the hex of the id: an id can be a text no JSON array holds, and
        // no number a node token reassigns names a row (X-DELTA-OFFSITE7-1)
        assert!(
            waiting_rows_sql().contains("then hex(cast(p.id as blob)) end as id, "),
            "{}",
            waiting_rows_sql()
        );
        assert!(waiting_limit_sql().contains(&format!(
            "{} not in (select value from json_each(?))",
            key_sql("r")
        )));
        assert!(!waiting_limit_sql().contains("r.id not in"));
        for sql in [waiting_rows_sql(), waiting_limit_sql()] {
            assert!(!sql.contains("rowid"), "{sql}");
        }
    }

    /// X-DELTA-OFFSITE6-6: the strict readers take the hex a select list makes and nothing else. A column that is no hex,
    /// no UTF-8, too long or NULL reads as no request; a status of that kind, or with a NUL in it, is no word (never
    /// the prefix of the stored text); a text that is the plain text of a column some reader selected as it is - which
    /// can also be valid hex - is never taken for the bytes of one.
    #[test]
    fn x_delta_offsite6_6_the_readers_take_the_hex_of_a_select_and_nothing_else() {
        let cols: Vec<String> = [
            "id",
            "bucket",
            "prefix",
            "as_of",
            "requested_at",
            "status",
            "sig",
            "error",
        ]
        .map(String::from)
        .to_vec();
        // SQLite's hex() is upper case
        let hex = |b: &[u8]| Value::Text(crate::hex(b).to_uppercase());
        let sig = [b'A'; crate::keys::ed::SIG_B64_LEN];
        let row = |id: Value, prefix: Value, status: Value, sig: Value, error: Value| {
            vec![
                id,
                hex(b"d-x"),
                prefix,
                Value::Integer(1),
                Value::Integer(2),
                status,
                sig,
                error,
            ]
        };
        let ok = row(
            hex(b"r_1"),
            hex(b"docs/"),
            hex(b"queued"),
            hex(&sig),
            hex(b"nope"),
        );
        let read = |values: &[Value]| {
            let r = Row {
                cols: &cols,
                values,
            };
            (Request::of_row(&r), status_of(&r), sig_of(&r), error_of(&r))
        };
        let (request, word, signature, error) = read(&ok);
        let request = request.expect("a request as the select makes it");
        assert_eq!(
            (request.id.as_str(), request.prefix.as_str(), word.as_str()),
            ("r_1", "docs/", "queued")
        );
        assert_eq!(signature.map(|s| s.len()), Some(sig.len()));
        assert_eq!(error.as_deref(), Some("nope"));
        // the empty prefix of a whole-drive request is a text of no bytes: SQL's hex of it is the empty text
        let whole = row(
            hex(b"r_1"),
            Value::Text(String::new()),
            hex(b"queued"),
            hex(&sig),
            Value::Null,
        );
        let (request, _, _, error) = read(&whole);
        assert_eq!(request.map(|q| q.prefix), Some(String::new()));
        assert_eq!(error, None);
        // bytes that are no UTF-8, in each column that is read as a text
        let bad: &[u8] = &[0xFF, 0xFE, b'x'];
        let (request, _, _, _) = read(&row(
            hex(bad),
            hex(b"p/"),
            hex(b"queued"),
            hex(&sig),
            Value::Null,
        ));
        assert!(request.is_none(), "an id that is no UTF-8");
        let (request, _, _, _) = read(&row(
            hex(b"r_1"),
            hex(bad),
            hex(b"queued"),
            hex(&sig),
            Value::Null,
        ));
        assert!(request.is_none(), "a prefix that is no UTF-8");
        let (_, word, signature, error) =
            read(&row(hex(b"r_1"), hex(b"p/"), hex(bad), hex(bad), hex(bad)));
        assert_eq!(word, NOT_A_WORD, "a status that is no UTF-8");
        assert_eq!(signature, None, "a signature that is no UTF-8");
        assert_eq!(
            error.as_deref(),
            Some("\u{FFFD}\u{FFFD}x"),
            "an error that is shown, lossily"
        );
        // a status with a NUL in it is no word, never the prefix `queued`; the empty status is a word of no letters
        let (_, word, _, _) = read(&row(
            hex(b"r_1"),
            hex(b"p/"),
            hex(b"queued\0more"),
            hex(&sig),
            Value::Null,
        ));
        assert_eq!(word, NOT_A_WORD);
        let (_, word, _, _) = read(&row(
            hex(b"r_1"),
            hex(b"p/"),
            Value::Text(String::new()),
            hex(&sig),
            Value::Null,
        ));
        assert_eq!(word, "");
        // NULL (a column that was no text or too long) and the plain text of a column nobody hexed
        let (request, word, signature, _) = read(&row(
            Value::Null,
            hex(b"p/"),
            Value::Null,
            Value::Null,
            Value::Null,
        ));
        assert!((request.is_none(), word.as_str(), signature) == (true, NOT_A_WORD, None));
        for plain in ["r_1", "ab", "zz", "0"] {
            let (request, _, _, _) = read(&row(
                Value::Text(plain.into()),
                hex(b"p/"),
                hex(b"queued"),
                hex(&sig),
                Value::Null,
            ));
            assert!(
                request.is_none(),
                "{plain:?}: plain text is not the hex of a column"
            );
        }
        // too long for the shape: the select returns NULL for it, and a longer hex (a reader that bypassed the bound) is none too
        let long = vec![b'i'; ID_MAX + 1];
        let (request, _, _, _) = read(&row(
            hex(&long),
            hex(b"p/"),
            hex(b"queued"),
            hex(&sig),
            Value::Null,
        ));
        assert!(request.is_none());
    }

    /// The token server's statements (the cap's count and its guard, the drops) carry exactly the words of the
    /// enum: the waiting ones in the first two, the finished ones in the drop of finished requests, the ones that
    /// have not ended (`not in` the finished) in the drops of what waits - the token server and the node read one
    /// vocabulary.
    #[test]
    fn the_token_servers_statements_name_the_words_the_enum_says() {
        let words_of = |sql: &str, open: &str| -> Vec<String> {
            let at = sql.find(open).unwrap_or_else(|| panic!("{open} in {sql}")) + open.len();
            let list = &sql[at..at + sql[at..].find(')').expect("its end")];
            list.split(',')
                .map(|w| w.trim().trim_matches('\'').to_string())
                .collect()
        };
        let named = |keep: fn(&RestoreStatus) -> bool| -> Vec<String> {
            RestoreStatus::ALL
                .iter()
                .filter(|s| keep(s))
                .map(|s| s.as_str().to_string())
                .collect()
        };
        // the cap counts by the token server's latch and reads the word of a row in no statement (ARCH31-4R, X-OFFSITE2-1): the latch's two
        // kinds of row, an end (`<> 'running'`) and a running one
        for sql in [waiting_rows_sql(), waiting_limit_sql()] {
            assert!(
                !sql.contains("status in (") && !sql.contains("'queued'"),
                "a word of the row is read: {sql}"
            );
            assert!(sql.contains("o.status <> 'running'"), "{sql}");
        }
        assert!(
            waiting_rows_sql().contains("o.status = 'running'"),
            "{}",
            waiting_rows_sql()
        );
        assert_eq!(
            words_of(&drop_finished_sql(), "status in ("),
            named(|s| s.finished())
        );
        for sql in [drop_waiting_sql(), drop_unsigned_waiting_sql()] {
            assert_eq!(
                words_of(&sql, "status not in ("),
                named(|s| s.finished()),
                "{sql}"
            );
        }
        for sql in [unverified_candidates_sql(), drop_keys_sql()] {
            assert_eq!(
                words_of(&sql, "status not in ("),
                named(|s| s.finished()),
                "{sql}"
            );
        }
        assert_eq!(
            ended_words_sql(),
            "'done', 'failed', 'refused'",
            "the enum's finished words, in the order of the lifecycle"
        );
        assert_eq!(waiting_words_sql(), "'queued', 'running'");
    }

    /// X-DELTA-OFFSITE5-6: every drop of the tick deletes at most [`DROP_BATCH_ROWS`] rows, by `rowid`, so a flood is
    /// several statements and never one delete of the whole table; the first argument of each is unchanged (the stamp
    /// before which a row goes) and the unshaped drop takes the clock it is read against.
    #[test]
    fn every_drop_of_the_tick_is_a_batch_of_at_most_a_thousand_rows() {
        let limit = format!("limit {DROP_BATCH_ROWS})");
        for sql in [
            drop_finished_sql(),
            drop_waiting_sql(),
            drop_unsigned_waiting_sql(),
            drop_unshaped_sql(),
        ] {
            assert!(
                sql.starts_with("delete from restore_requests where rowid in (select rowid from restore_requests where "),
                "{sql}"
            );
            assert!(sql.ends_with(&limit), "{sql}");
        }
        // one `?` in each: the stamp, or the clock
        for sql in [drop_finished_sql(), drop_waiting_sql(), drop_unshaped_sql()] {
            assert_eq!(sql.matches('?').count(), 1, "{sql}");
        }
        assert_eq!(drop_unsigned_waiting_sql().matches('?').count(), 1);
        const { assert!(DROP_BATCHES >= 1 && DROP_BATCH_ROWS >= 100) };
    }
    /// X-DELTA-OFFSITE7-1: the key. It is the hex of the id's bytes and the one expression every statement that orders, pages or
    /// names a row of the token server's side uses; the tick's check pages after it and orders by it, its delete takes the rows
    /// by it, and none of them names the `rowid` (the in-statement batches of the drops select and delete in ONE statement).
    #[test]
    fn x_delta_offsite7_1_the_key_is_the_hex_of_the_id_and_the_token_servers_statements_stand_on_it(
    ) {
        assert_eq!(key_sql("r"), "hex(cast(r.id as blob))");
        assert_eq!(key_sql(""), "hex(cast(id as blob))");
        let key = key_sql("r");
        let read = unverified_candidates_sql();
        assert!(
            read.contains(&format!("where {key} > ? and r.status not in (")),
            "{read}"
        );
        assert!(
            read.contains(&format!("order by {key} limit {CANDIDATES_ROWS}")),
            "{read}"
        );
        let drop = drop_keys_sql();
        assert!(
            drop.contains(&format!(
                "typeof(id) = 'text' and {} in (select value from json_each(?))",
                key_sql("")
            )),
            "{drop}"
        );
        for sql in [read, drop] {
            assert!(!sql.contains("rowid"), "{sql}");
        }
        // the refusal by the bytes of the id: the primary key, no number
        assert!(REFUSE_BYTES_SQL.contains("where id = cast(? as text) and status = 'queued'"));
        assert!(!REFUSE_BYTES_SQL.contains("rowid"));
        // a key reads from the select list's hex, and nothing else: no NULL, no text that is no hex, no length outside the shape
        let cols = vec!["id".to_string()];
        let one = |v: Value| {
            let values = [v];
            let r = Row {
                cols: &cols,
                values: &values,
            };
            (key_of(&r).ok(), id_bytes_of(&r))
        };
        assert_eq!(
            one(Value::Text("72".into())),
            (Some("72".into()), Some(vec![0x72]))
        );
        assert_eq!(
            one(Value::Text("ab".into())),
            (Some("AB".into()), Some(vec![0xAB])),
            "upper case, as SQLite writes it: a cursor binds what the order compares"
        );
        for bad in [
            Value::Null,
            Value::Text(String::new()),
            Value::Text("zz".into()),
            Value::Text("7".into()),
            Value::Text("00".repeat(ID_MAX + 1)),
            Value::Integer(7),
            Value::Blob(vec![1]),
        ] {
            assert_eq!(one(bad.clone()), (None, None), "{bad:?}");
        }
        assert_eq!(
            one(Value::Text("00".repeat(ID_MAX))).0.map(|k| k.len()),
            Some(2 * ID_MAX),
            "an id of the longest length is a key"
        );
    }
}

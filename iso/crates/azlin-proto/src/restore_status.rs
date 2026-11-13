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
/// ([`crate::keys::ed::SIG_B64_LEN`]). A row without one (a node token's insert that skips the column,
/// or writes a short text, or a blob) is no signed request whatever the leader's check would say, and
/// costs the leader nothing if SQL keeps it out of the sweep.
#[must_use]
pub fn sig_shape_sql(col: &str) -> String {
    format!(
        "(typeof({col}) = 'text' and length({col}) = {})",
        crate::keys::ed::SIG_B64_LEN
    )
}

/// The leader's refusal of a queued request (not signed, or older than the answers' memory): only
/// a row that still says `queued` takes it, so a refusal never overwrites an end.
pub const REFUSE_SQL: &str =
    "update restore_requests set status = 'refused', error = ? where id = ? and status = 'queued'";

/// The leader's word of how a request ended: status, when, how many objects, and why not.
pub const FINISH_SQL: &str =
    "update restore_requests set status = ?, done_at = ?, objects = ?, error = ? where id = ?";

/// The restores of a bucket that wait (queued or running), as the token server reads them before it
/// queues another: it verifies each row's signature and counts the ones it signed (a node token can
/// write rows of its own, and an unsigned `queued` row used up a drive's cap of three: X-OFFSITE2-1).
/// The words are [`RestoreStatus::waiting`]'s, held to them by a test; the second argument is
/// [`WAITING_ROWS_MAX`], the most rows one count reads.
pub const WAITING_ROWS_SQL: &str = "select id, bucket, prefix, as_of, requested_at, sig from restore_requests where bucket = ? and status in ('queued', 'running') order by requested_at limit ?";

/// The most waiting rows one count reads. Rows past it are not seen, so the guard below counts them
/// whatever their signature says: a drive with more than this many unsigned rows waiting is refused,
/// which takes that many node-token writes per bucket. Nothing writes or refuses a `running` row (the
/// leader's queue and its refusals take `queued`), so such a row ends when the token server's tick drops
/// it ([`drop_waiting_sql`], [`drop_unsigned_waiting_sql`], [`drop_unshaped_sql`]): once it is older than
/// the leader would refuse a request anyway, an hour after it was written when it carries no signature
/// of the shape the token server writes, or at once when its stamp has no shape. A node token that keeps
/// writing rows with a signature's length of garbage and a plausible stamp keeps the denial up for as long
/// as the first drop takes, and ends with the rotation of its token (X-DELTA-OFFSITE4-5).
pub const WAITING_ROWS_MAX: i64 = 100;

/// The same count as a guard of the queueing transaction, after the new request is in it: the rows
/// that wait, less the ones the token server read and found unsigned (`json_each` of their ids, a
/// JSON array of text). A concurrent request's row is signed and is not in the list, so it counts and
/// two requests sent at once never both pass; a row a node token writes after the read counts until
/// the next request reads it.
pub const WAITING_LIMIT_SQL: &str = "select 1 where (select count(*) from restore_requests where bucket = ? and status in ('queued', 'running') and id not in (select value from json_each(?))) <= ?";

/// The token server's drop of the requests that ended ([`RestoreStatus::finished`]) once they are
/// old. The words are held to the enum's by a test.
pub const DROP_FINISHED_SQL: &str = "delete from restore_requests where status in ('done', 'failed', 'refused') and requested_at < ?";

/// The token server's drop of the requests that still wait ([`RestoreStatus::waiting`]) once they are
/// older than the age after which the leader refuses a request (repair.rs `restore_rows`: a queued one
/// older than `RESTORE_MAX_AGE` gets `refused`, a row with any other word is left alone). The one
/// argument is the stamp before which a row goes. A `running` row nobody writes or refuses stayed for
/// ever, and a hundred forged ones shut a drive's cap of restores for good (X-DELTA-OFFSITE4-5). The
/// words are the enum's, built from it.
#[must_use]
pub fn drop_waiting_sql() -> String {
    let waiting = RestoreStatus::ALL
        .iter()
        .filter(|s| s.waiting())
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("delete from restore_requests where status in ({waiting}) and requested_at < ?")
}

/// The token server's drop of the requests that still wait and carry no `sig` of the shape the token
/// server writes ([`sig_shape_sql`]: none, a short one, a blob), once they are older than the stamp its
/// one argument names. The token server writes a request with its signature in the same insert, so a
/// waiting row without one is a node token's, whatever its stamp: the leader refuses a queued one within
/// seconds, nobody touches a `running` one, and a hundred of them shut a drive's cap of restores for as long
/// as they stay (X-DELTA-OFFSITE4-5). The grace lets the leader tell a queued one first.
#[must_use]
pub fn drop_unsigned_waiting_sql() -> String {
    let waiting = RestoreStatus::ALL
        .iter()
        .filter(|s| s.waiting())
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "delete from restore_requests where status in ({waiting}) and requested_at < ? and not {}",
        sig_shape_sql("sig")
    )
}

/// The token server's drop of the rows whose `requested_at` has no shape the token server writes
/// ([`stamp_shape_sql`]: a text stamp, or one after `now` plus [`STAMP_AHEAD`]), whatever their word:
/// such a row orders before every real request of a newest-first read, and no other drop reaches it (a
/// text stamp is never below a number, a stamp in the far future never below a cutoff). The one
/// argument is `now`, the clock the token server stamps a request with.
#[must_use]
pub fn drop_unshaped_sql() -> String {
    format!(
        "delete from restore_requests where not {}",
        stamp_shape_sql("requested_at", "?")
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

    /// The two statements the leader writes with carry the words of the vocabulary and no other.
    #[test]
    fn the_leaders_statements_name_the_vocabulary() {
        assert!(REFUSE_SQL.contains(&format!("'{}'", RestoreStatus::Refused.as_str())));
        assert!(REFUSE_SQL.contains(&format!("status = '{}'", RestoreStatus::Queued.as_str())));
        assert!(FINISH_SQL.starts_with("update restore_requests set status = ?"));
    }

    /// X-DELTA-OFFSITE4-1: the shape the leader's sweep keeps and the token server's tick holds rows to
    /// is ONE definition, built from the signature's length (`keys::ed::SIG_B64_LEN`, held to a real
    /// signature in keys.rs) and the stamp's reach ([`STAMP_AHEAD`]); a reader names the column and the
    /// clock it reads against and nothing else.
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
        assert!(
            sig.contains(&format!("length(r.sig) = {}", crate::keys::ed::SIG_B64_LEN)),
            "{sig}"
        );
        // a stamp may lie minutes ahead of the clock it is read against, not hours
        assert!(STAMP_AHEAD.get() >= 60 && STAMP_AHEAD.get() <= 600);
    }

    /// The token server's three statements (the cap's count and its guard, the drop of ended
    /// requests) carry exactly the words of the enum: the waiting ones in the first two, the
    /// finished ones in the third - the token server and the node read one vocabulary.
    #[test]
    fn the_token_servers_statements_name_the_words_the_enum_says() {
        let words_of = |sql: &str| -> Vec<String> {
            let open = "status in (";
            let at = sql.find(open).expect("a status list") + open.len();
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
        assert_eq!(words_of(WAITING_ROWS_SQL), named(|s| s.waiting()));
        assert_eq!(words_of(WAITING_LIMIT_SQL), named(|s| s.waiting()));
        assert_eq!(words_of(DROP_FINISHED_SQL), named(|s| s.finished()));
        assert_eq!(words_of(&drop_waiting_sql()), named(|s| s.waiting()));
        assert_eq!(
            words_of(&drop_unsigned_waiting_sql()),
            named(|s| s.waiting())
        );
    }
}

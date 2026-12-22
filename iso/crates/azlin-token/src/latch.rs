//! The restore latch on the token server (ARCH29 9.11, lane ARCH31-4R: a stopgap until S43's signed restore record).
//!
//! The leader signs its report of a restore with its node key (`restore_requests.report_node`, `report_sig`:
//! [`azlin_proto::restore_latch::RestoreReport`]). This module verifies it and is the ONLY writer of `restore_outcomes`, and
//! only on the tick ([`tick`]): the poll ([`poll_answer`]) verifies the evidence it answers from and writes nothing, so a GET
//! never fails for a write (X-DELTA-4RD-10). A node token can write any table of the control database (Turso grants nothing per
//! table), so a row is believed only with a signature: the node's over the report under the key of its master-signed `nodes`
//! row, a token master's over the latch row. A read that FAILS is an error, never an absent report: the poll answers it as a
//! database error and the tick says it.
//!
//! Properties (R2): P-A a signed restore request is answered whatever a node writes into the database; P-B a round's work is
//! bounded by what it asks for, never by the size of a table a node can fill; P-C the poll never reads a node's word as the
//! truth about a restore (`planning/architecture.md` 2.17, S43, 4.1).

use azlin_proto::args;
use azlin_proto::hrana::{HranaError, HttpPost, Row, Rows};
use azlin_proto::master::MasterKey;
use azlin_proto::nodesig::NodeSigned;
use azlin_proto::restore_latch::{
    self as rl, Outcome, Page, ReportStatus, RestoreReport, RESTORE_REACH, RUNNING_STALE,
};
use azlin_proto::restore_status::{self as rs, Request};
use azlin_proto::rowsig::{self, RowSig};
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};

use crate::Service;

/// The most pages one tick reads, each of [`rl::RESTORE_PAGE_ROWS`] visited rows (a Worker keeps no cursor between ticks): the
/// newest thousand rows of the window.
pub const TICK_PAGES: usize = 5;
/// More rows of a window that have the shape of a request and do not verify than this are said as a tick problem.
pub const JUNK_TELL: usize = 20;

/// How long ago `then` was at `now`: a stamp ahead of the clock has no age (D11).
fn since(now: UnixSecs<WorkerClock>, then: UnixSecs<WorkerClock>) -> Secs {
    match Secs::from_i64(now.get().saturating_sub(then.get())) {
        Some(age) => age,
        None => Secs::ZERO,
    }
}

/// How old `request` is at `now`.
fn age_of(now: UnixSecs<WorkerClock>, request: &Request) -> Secs {
    since(now, request.requested_at)
}

/// Whether `request` is one a token master this server holds signed: the leader's page and the poll read the same five columns.
fn request_signed(masters: &[MasterKey], request: &Request, sig: Option<&str>) -> bool {
    rowsig::signed_by_any(masters, &request.msg(), sig)
}

/// The report of `row` (a read of [`rs::report_columns_sql`]) for `request`, when it verifies: the node's master-signed `nodes`
/// row names a key, that key signed the report as the row holds it (every column typed as the leader writes it), and the report
/// is about this request's digest. A node's word-only edit of a report column, a report of another node or of another request
/// verifies as nothing (`Ok(None)`); a read of the node's row that fails is an error.
///
/// # Errors
/// The control database's refusal of the read of the node's row.
pub(crate) async fn verify_report<H: HttpPost>(
    svc: &Service<H>,
    masters: &[MasterKey],
    request: &Request,
    row: &Row<'_>,
) -> Result<Option<(RestoreReport, String)>, HranaError> {
    let Some(status) = ReportStatus::parse(&rs::status_of(row)) else {
        return Ok(None);
    };
    let Some(node) = row.opt_i64("report_node") else {
        return Ok(None);
    };
    let (Ok(node_id), Some(sig)) = (
        u64::try_from(node),
        rs::text_of(row, "report_sig", 1, azlin_proto::keys::ed::SIG_B64_LEN),
    ) else {
        return Ok(None);
    };
    let report = RestoreReport {
        node_id,
        request_id: request.id.clone(),
        digest: rl::request_digest(request),
        status,
        done_at: row.opt_i64("done_at").map(UnixSecs::new),
        objects: row.opt_i64("objects"),
        error: rs::error_of(row),
    };
    if report.objects.is_some_and(|o| o < 0)
        || (status == ReportStatus::Running && report.done_at.is_some())
    {
        return Ok(None);
    }
    let nodes = svc
        .dbs
        .ctl
        .query("select * from nodes where id = ?", args![node])
        .await?;
    let Some(nr) = nodes.first() else {
        return Ok(None);
    };
    let n = azlin_proto::control::rows::row_node(nr);
    let signed = RowSig {
        sig: nr.opt_str("sig"),
        version: nr.i64("version"),
    };
    if !rowsig::node_signed(masters, &n, &signed) || n.sign_pubkey.trim().is_empty() {
        return Ok(None);
    }
    match NodeSigned::new(report, sig.clone()).verify(node_id, &n.sign_pubkey) {
        Ok(verified) => Ok(Some((verified, sig))),
        // a refusal of the signature is the answer "no report", not a failed read
        Err(_) => Ok(None),
    }
}

/// The latch rows of ONE request as stored (at most three). A database that lacks the table is behind this release (the order of a
/// rollout puts the schema first): it holds no latch, said so explicitly; any other failure is an error.
///
/// # Errors
/// The control database's refusal of the read.
pub(crate) async fn latch_rows<H: HttpPost>(
    svc: &Service<H>,
    request_id: &str,
) -> Result<Vec<Outcome>, HranaError> {
    match svc
        .dbs
        .ctl
        .query(&rl::outcomes_of_sql(), args![request_id])
        .await
    {
        Ok(rows) => Ok(rows
            .iter()
            .filter_map(|r| Outcome::of_row(&r, "o_"))
            .collect()),
        Err(e) if e.is_schema_gap() => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// The verified rows among `rows` for `request`: a token master signed them as they stand, for this request's digest.
pub(crate) fn verified_outcomes(
    masters: &[MasterKey],
    request: &Request,
    rows: &[Outcome],
) -> Vec<Outcome> {
    let digest = rl::request_digest(request);
    rows.iter()
        .filter(|o| o.request_id == request.id)
        .filter(|o| rowsig::signed_by_any(masters, &rl::outcome_msg(o, &digest), o.sig.as_deref()))
        .cloned()
        .collect()
}

/// What the poll says of a request that verifies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub status: &'static str,
    pub objects: Option<i64>,
    pub error: Option<String>,
    /// The Worker's clock: the latch's `latched_at`, or the poll's own for an answer from evidence the tick has not latched
    /// yet; never a node's `done_at` (X-DELTA-4RD-7).
    pub done_at: Option<UnixSecs<WorkerClock>>,
}

fn queued(error: Option<&str>) -> Answer {
    Answer {
        status: rs::RestoreStatus::Queued.as_str(),
        objects: None,
        error: error.map(str::to_string),
        done_at: None,
    }
}

/// The furthest VERIFIED report of `request`, else `queued` (ARCH29 9.11.5, the poll's table): a verified terminal latch row; else
/// a terminal report in the request row that verifies (the tick latches it within five minutes); else `running` from a verified
/// latch row or report; else `queued`, and for a request older than [`RESTORE_REACH`] with nothing behind it `queued` with the
/// error "not started: ask again" (derived, never stored: the remedy of the operator's page reaches the customer, X-DELTA-4RD-12).
/// A column a node token edited breaks the report's signature, so it is no report: P-C.
///
/// # Errors
/// The control database's refusal of a read.
pub(crate) async fn poll_answer<H: HttpPost>(
    svc: &Service<H>,
    masters: &[MasterKey],
    request: &Request,
    row: &Row<'_>,
    now: UnixSecs<WorkerClock>,
) -> Result<Answer, HranaError> {
    let latched = verified_outcomes(masters, request, &latch_rows(svc, &request.id).await?);
    if let Some(o) = latched.iter().find(|o| o.status.terminal()) {
        return Ok(Answer {
            status: o.status.as_str(),
            objects: o.objects,
            error: o.error.clone(),
            done_at: Some(o.latched_at),
        });
    }
    let evidence = verify_report(svc, masters, request, row).await?;
    if let Some((report, _)) = &evidence {
        if report.status.terminal() {
            return Ok(Answer {
                status: report.status.as_str(),
                objects: report.objects,
                error: report.error.clone(),
                done_at: Some(now),
            });
        }
    }
    if !latched.is_empty() || evidence.is_some() {
        return Ok(Answer {
            status: ReportStatus::Running.as_str(),
            objects: None,
            error: None,
            done_at: None,
        });
    }
    if age_of(now, request) > RESTORE_REACH {
        return Ok(queued(Some("not started: ask again")));
    }
    Ok(queued(None))
}

/// Writes the latch row of `report` for `request`: deletes the rows that do not verify and would keep the true one out (a node token's
/// squatter: an unverified row of the status to write, or of either terminal status for an end, by compare-and-swap on its own signature;
/// a row whose columns or status no read can name, by its shape), skips when a verified terminal row stands (the first terminal report wins) or
/// the same status is latched, and writes the row signed by the newest generation. Whether the row was written.
///
/// # Errors
/// The control database's refusal of a write.
pub(crate) async fn write_latch<H: HttpPost>(
    svc: &Service<H>,
    masters: &[MasterKey],
    master: &MasterKey,
    request: &Request,
    report: &RestoreReport,
    report_sig: &str,
    existing: &[Outcome],
    now: UnixSecs<WorkerClock>,
) -> Result<bool, HranaError> {
    let digest = rl::request_digest(request);
    let good = verified_outcomes(masters, request, existing);
    if good.iter().any(|o| o.status.terminal()) || good.iter().any(|o| o.status == report.status) {
        return Ok(false);
    }
    // a squatter whose columns or status no read can name (a text where a number belongs, a status that is none): the unique index and the
    // key refuse the true row beside it, so it goes, the shape being the proof
    svc.dbs
        .ctl
        .execute(
            &rl::outcome_unshaped_delete_sql(report.status.terminal()),
            args![request.id.clone()],
        )
        .await?;
    // a terminal write clears an unverified row of EITHER terminal status (the index refuses a second end), a running one its own
    for bad in existing.iter().filter(|o| {
        if report.status.terminal() {
            o.status.terminal()
        } else {
            o.status == report.status
        }
    }) {
        svc.dbs
            .ctl
            .execute(
                rl::OUTCOME_DELETE_SQL,
                args![bad.request_id.clone(), bad.status.as_str(), bad.sig.clone()],
            )
            .await?;
    }
    let mut row = Outcome {
        request_id: request.id.clone(),
        status: report.status,
        done_at: report.done_at,
        objects: report.objects,
        error: report.error.clone(),
        node_id: match i64::try_from(report.node_id) {
            Ok(n) => n,
            Err(_) => return Ok(false),
        },
        report_sig: report_sig.to_string(),
        latched_at: now,
        sig: None,
    };
    row.sig = Some(master.sign_row(&rl::outcome_msg(&row, &digest)));
    let wrote = svc
        .dbs
        .ctl
        .execute(
            rl::OUTCOME_INSERT_SQL,
            args![
                row.request_id.clone(),
                row.status.as_str(),
                row.done_at.map(UnixSecs::get),
                row.objects,
                row.error.clone(),
                row.node_id,
                row.report_sig.clone(),
                row.latched_at.get(),
                row.sig.clone()
            ],
        )
        .await?;
    Ok(wrote > 0)
}

/// What one tick found in the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TickFound {
    /// Latch rows written (terminal and running).
    pub latched: usize,
    /// Requests older than [`RESTORE_REACH`] that nobody reported on (no verified terminal latch, and no verified `running` latch
    /// younger than [`RUNNING_STALE`]).
    pub unreported: usize,
    /// The age of the oldest of them.
    pub oldest: Secs,
    /// Rows of the window with the shape of a request that do not verify (a node token's junk or a retired generation's rows).
    pub junk: usize,
    /// The window was cut: the newest rows were read and more lay beyond them.
    pub cut: bool,
}

/// The tick's half of the latch (`tick_held`, every five minutes): reads the newest [`TICK_PAGES`] pages of the window, latches the
/// verified report of every request that has none yet (this is how every finished restore gets its latch, polled or not) and
/// counts the requests nobody reported on. The same page statement as the leader's, over every bucket, no cursor kept; a window
/// padded past the thousand rows blinds the count for the request behind them, and says so (`junk`).
///
/// # Errors
/// The sentence of the read or write that failed: the tick says it as a problem and goes on.
pub(crate) async fn tick<H: HttpPost>(
    svc: &Service<H>,
    now: UnixSecs<WorkerClock>,
) -> Result<TickFound, String> {
    let masters = svc.config().masters();
    if masters.is_empty() {
        return Ok(TickFound::default());
    }
    let master = svc
        .current_master()
        .await
        .map_err(|_| "the token server holds no current token master".to_string())?;
    // a database of an older schema: the table is made here, as the token server makes its other tables on first use
    svc.dbs
        .ctl
        .execute(&crate::schema_table("restore_outcomes"), vec![])
        .await
        .map_err(|e| format!("the latch table could not be made: {e}"))?;
    let mut found = TickFound::default();
    let mut after: Option<rl::Position> = None;
    for pageno in 0..TICK_PAGES {
        let stmt = rl::page_stmt(None, after.as_ref(), rl::PageClock::Bound(now));
        let rows = match svc.dbs.ctl.query(&stmt.sql, stmt.args).await {
            Ok(rows) => rows,
            // no table, no request: nothing to latch (the schema gap is the tick's to say elsewhere)
            Err(e) if e.is_schema_gap() => return Ok(found),
            Err(e) => return Err(format!("the page of restore requests did not read: {e}")),
        };
        let page: Page = rl::read_page(&rows)
            .map_err(|e| format!("a row of the restore page does not read: {e}"))?;
        for entry in &page.entries {
            let Some(request) = &entry.request else {
                continue;
            };
            if !entry.mine {
                continue;
            }
            if !request_signed(&masters, request, entry.sig.as_deref()) {
                found.junk += 1;
                continue;
            }
            let good = verified_outcomes(&masters, request, &entry.outcomes);
            let mut terminal = good.iter().any(|o| o.status.terminal());
            let mut running_since = good
                .iter()
                .find(|o| !o.status.terminal())
                .map(|o| o.latched_at);
            if !terminal && entry.reported {
                let evidence = fetch_evidence(svc, request)
                    .await
                    .map_err(|e| format!("the report of a restore request did not read: {e}"))?;
                let verified = match evidence.as_ref().and_then(|rows| rows.first()) {
                    Some(row) => verify_report(svc, &masters, request, &row)
                        .await
                        .map_err(|e| format!("the node of a restore report did not read: {e}"))?,
                    None => None,
                };
                if let Some((report, sig)) = verified {
                    // a terminal report latches; a running one only when no running row stands (the first stamp is kept)
                    if (report.status.terminal() || running_since.is_none())
                        && write_latch(
                            svc,
                            &masters,
                            &master,
                            request,
                            &report,
                            &sig,
                            &entry.outcomes,
                            now,
                        )
                        .await
                        .map_err(|e| format!("a latch row was not written: {e}"))?
                    {
                        found.latched += 1;
                        if report.status.terminal() {
                            terminal = true;
                        } else {
                            running_since = Some(now);
                        }
                    }
                }
            }
            if terminal {
                continue;
            }
            let age = age_of(now, request);
            let running_fresh = running_since.is_some_and(|at| since(now, at) < RUNNING_STALE);
            if age > RESTORE_REACH && !running_fresh {
                found.unreported += 1;
                found.oldest = found.oldest.max(age);
            }
        }
        if !page.full() {
            return Ok(found);
        }
        after = page.last().cloned();
        if pageno + 1 == TICK_PAGES {
            found.cut = true;
        }
    }
    Ok(found)
}

/// The report columns of one request row, read by its id, for [`tick`]: the page statement carries only whether a report is there.
async fn fetch_evidence<H: HttpPost>(
    svc: &Service<H>,
    request: &Request,
) -> Result<Option<Rows>, HranaError> {
    let rows = svc
        .dbs
        .ctl
        .query(
            &format!(
                "select {} from restore_requests r where r.id = ? and r.bucket = ?",
                rs::report_columns_sql("r")
            ),
            args![request.id.clone(), request.bucket.clone()],
        )
        .await?;
    Ok((!rows.rows.is_empty()).then_some(rows))
}

/// The message of the tick's event `restore_unreported`: counts and an age, never a drive, a bucket or a checkout (D37).
#[must_use]
pub fn unreported_message(found: &TickFound) -> String {
    let hours = found.oldest.get() / 3_600;
    format!(
        "restore requests: {} request(s) are older than {} minutes and nobody reported on them (the oldest {hours} hours): a leader that never began them, a node token's rows in front of its cursor, or a leader of an older release that wrote no signed report; their customers' polls say 'not started: ask again'. Look at the leader's `restore` events and at `azctl incident list`; the node of the block must run the release that signs its report, and a customer asks again once the leader is healthy",
        found.unreported,
        RESTORE_REACH.get() / 60
    )
}

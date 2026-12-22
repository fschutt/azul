//! The ledgers in the database. A movement reads the account, applies one event to its ledger
//! (`azlin_credits::Ledger`, no I/O) and writes the journal row, the account and whatever goes with
//! them in ONE transaction that holds only while the account is at the version it was read at. Two
//! requests at once never spend the same credit: the second finds the version changed, writes
//! nothing and starts again from what the first left. A source counts once, by a unique index.

use azlin_contract::credits::RunCostWire;
use azlin_contract::Currency;
use azlin_credits::audit::Line;
use azlin_credits::server::{answer::MOST_RUNS, id_of, snapshot};
use azlin_credits::{Day, Event, Ledger, Micros, Outcome, Source};
use azlin_proto::args;
use azlin_proto::hrana::{HranaError, HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::rowsig;

use crate::credits::{day, day_of, refuse, refused_by, Now};
use crate::{db_err, log_err, Response, Service};

/// How often a movement starts again after another one of the same account came first. Each time
/// one of them got through, so this many at once all do.
pub(crate) const TRIES: usize = 40;
/// Why a transaction is refused: the account, or a row that goes with it, moved meanwhile.
pub(crate) const STALE: &str = "the account changed meanwhile";

/// An amount or a number as the database keeps it.
pub(crate) fn int(v: u64) -> Result<i64, Response> {
    i64::try_from(v).map_err(|_| refuse(400, "bad_request", "A number is out of range."))
}

pub(crate) fn no_account() -> Response {
    refuse(404, "no_account", "This account is unknown.")
}

pub(crate) fn busy() -> Response {
    refuse(503, "try_again", "The account is busy; try again.")
}

/// One account as it was read.
#[derive(Debug, Clone)]
pub(crate) struct Book {
    pub account: String,
    /// The whole id of the network, which the account belongs to for good.
    pub owner: String,
    pub epoch: i64,
    pub version: i64,
    /// The last row of the journal, and its hash.
    pub seq: i64,
    pub head: String,
    pub ledger: Ledger,
    /// The MAC the row had.
    mac: Option<String>,
}

/// The hash the first row of a journal follows.
fn first_head(account: &str, owner: &str) -> String {
    id_of(&[
        b"azlin-credits-journal-1",
        account.as_bytes(),
        owner.as_bytes(),
    ])
}

impl Book {
    pub fn first(account: &str, owner: &str, epoch: i64, currency: Currency) -> Book {
        Book {
            account: account.to_string(),
            owner: owner.to_string(),
            epoch,
            version: 0,
            seq: 0,
            head: first_head(account, owner),
            ledger: Ledger::new(currency),
            mac: None,
        }
    }

    /// The columns a change writes, in the order of the two statements below, the MAC last. The
    /// version is the one the row gets.
    fn values(
        &self,
        master: &MasterKey,
        version: i64,
        today: Day,
    ) -> Result<Vec<azlin_proto::hrana::Value>, Response> {
        let l = &self.ledger;
        let state = snapshot::save(l);
        let (balance, held, owed) = (int(l.balance().0)?, int(l.held().0)?, int(l.owed().0)?);
        let mac = rowsig::row_mac(
            master,
            &account_msg(
                &self.account,
                &self.owner,
                self.epoch,
                version,
                self.seq,
                &self.head,
                &state,
                (balance, held, owed),
            ),
        );
        let auto = l.auto();
        // due is decided by the ledger again, on the day of the tick: this only finds the row
        let auto_state = match (&auto.pending, auto.rule.on) {
            (Some(_), _) => 2i64,
            (None, true) if l.available() < auto.rule.below => 1,
            _ => 0,
        };
        Ok(args![
            self.epoch,
            version,
            self.seq,
            self.head.as_str(),
            state,
            balance,
            held,
            owed,
            auto_state,
            i64::from(l.auto_from(today).0),
            i64::from(l.stores() && l.unpaid()),
            l.unpaid_day().map(|d| i64::from(d.0)),
            mac
        ])
    }

    /// Whether `master` MAC'd the row as it was read.
    pub fn mac_is_by(&self, master: &MasterKey) -> bool {
        let l = &self.ledger;
        let sums = [l.balance(), l.held(), l.owed()].map(|m| i64::try_from(m.0).unwrap_or(-1));
        let msg = account_msg(
            &self.account,
            &self.owner,
            self.epoch,
            self.version,
            self.seq,
            &self.head,
            &snapshot::save(l),
            (sums[0], sums[1], sums[2]),
        );
        rowsig::mac_ok(std::slice::from_ref(master), &msg, self.mac.as_deref())
    }

    /// The change of the account to what `self` says, while it is at the version it was read at.
    pub fn save(&self, master: &MasterKey, today: Day, tx: &mut Tx) -> Result<(), Response> {
        let mut a = self.values(master, self.version + 1, today)?;
        a.extend(args![self.account.as_str(), self.version]);
        tx.cas(
            Stmt::new(
                "update credit_accounts set epoch = ?, version = ?, seq = ?, head = ?, state = ?, balance_micros = ?, held_micros = ?, owed_micros = ?, auto_state = ?, auto_day = ?, unpaid = ?, counted_day = ?, mac = ? where account = ? and version = ?",
                a,
            ),
            STALE,
        );
        Ok(())
    }

    pub fn insert(&self, master: &MasterKey, today: Day, tx: &mut Tx) -> Result<(), Response> {
        let mut a = args![self.account.as_str(), self.owner.as_str()];
        a.extend(self.values(master, 0, today)?);
        tx.push(Stmt::new(
            "insert into credit_accounts(account, owner, epoch, version, seq, head, state, balance_micros, held_micros, owed_micros, auto_state, auto_day, unpaid, counted_day, mac) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            a,
        ));
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn account_msg(
    account: &str,
    owner: &str,
    epoch: i64,
    version: i64,
    seq: i64,
    head: &str,
    state: &str,
    sums: (i64, i64, i64),
) -> Vec<u8> {
    rowsig::Msg::new("credit_accounts")
        .text(account)
        .text(owner)
        .int(epoch)
        .int(version)
        .int(seq)
        .text(head)
        .text(state)
        .int(sums.0)
        .int(sums.1)
        .int(sums.2)
        .bytes()
}

/// The account `account`; none when nobody made it. One whose MAC no master of this server made,
/// whose ledger does not read, or whose journal does not end where it says is refused: somebody
/// else wrote it, and nothing is spent from it.
pub(crate) async fn load<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    now: Now,
) -> Result<Option<Book>, Response> {
    let sql = "select a.*, (select max(j.seq) from credit_journal j where j.account = a.account) as last from credit_accounts a where a.account = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account])
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let wrong = |what: &str| {
        // no account in the line: the nightly check's page counts them
        log_err(&format!("credits: {what}"));
        refuse(
            500,
            "account_check",
            "This account is being checked; nothing was changed.",
        )
    };
    let (owner, state, head) = (r.str("owner"), r.str("state"), r.str("head"));
    let (epoch, version, seq) = (r.i64("epoch"), r.i64("version"), r.i64("seq"));
    let sums = (
        r.i64("balance_micros"),
        r.i64("held_micros"),
        r.i64("owed_micros"),
    );
    let mac = r.opt_str("mac");
    let msg = account_msg(account, &owner, epoch, version, seq, &head, &state, sums);
    if !rowsig::mac_ok(
        &svc.verifying_masters(now.get()).await?,
        &msg,
        mac.as_deref(),
    ) {
        return Err(wrong("an account no master MAC'd"));
    }
    if r.i64("last") != seq {
        return Err(wrong("an account whose journal ends elsewhere"));
    }
    let ledger = snapshot::load(&state).map_err(|e| wrong(&e))?;
    let same = |v: Micros, column: i64| i64::try_from(v.0) == Ok(column);
    if !same(ledger.balance(), sums.0)
        || !same(ledger.held(), sums.1)
        || !same(ledger.owed(), sums.2)
    {
        return Err(wrong("an account whose ledger is not its columns"));
    }
    Ok(Some(Book {
        account: account.to_string(),
        owner,
        epoch,
        version,
        seq,
        head,
        ledger,
        mac,
    }))
}

/// A row of the journal as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    pub kind: String,
    pub subject: String,
    pub project: String,
    pub amount: Micros,
    pub hash: String,
}

/// What came of a movement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Moved {
    New(azlin_credits::Row),
    /// Its source counted before: the row it made then.
    Again(Stored),
}

/// The row `source` made in the journal of `account`.
pub(crate) async fn by_source<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    source: &Source,
) -> Result<Option<Stored>, Response> {
    let sql = "select kind, subject, project, amount_micros, hash from credit_journal where account = ? and source = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account, source.0.as_str()])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| Stored {
        kind: r.str("kind"),
        subject: r.str("subject"),
        project: r.str("project"),
        amount: Micros(u64::try_from(r.i64("amount_micros")).unwrap_or(0)),
        hash: r.str("hash"),
    }))
}

/// The hash of a row that follows `prev`: every column of it.
pub(crate) fn row_hash(
    prev: &str,
    account: &str,
    day: i64,
    source: &str,
    subject: &str,
    project: &str,
    line: &Line<'_>,
) -> String {
    let n = |v: u64| v.to_be_bytes();
    id_of(&[
        prev.as_bytes(),
        account.as_bytes(),
        &day.to_be_bytes(),
        source.as_bytes(),
        subject.as_bytes(),
        project.as_bytes(),
        line.kind.as_bytes(),
        &n(line.seq),
        &n(line.amount),
        &n(line.extra),
        &n(line.balance),
        &n(line.held),
        &n(line.owed),
    ])
}

/// How a transaction ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Done {
    Yes,
    /// Something it stood on changed, or a row it makes is there: read again.
    Stale,
}

/// Commits `tx` on the account side.
pub(crate) async fn commit<H: HttpPost>(svc: &Service<H>, tx: &Tx) -> Result<Done, Response> {
    match svc.dbs.accounts.commit(tx).await {
        Ok(_) => Ok(Done::Yes),
        Err(TxError::Refused(_)) => Ok(Done::Stale),
        Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => Ok(Done::Stale),
        Err(TxError::Failed(e)) => Err(db_err(e)),
    }
}

/// Applies `event` to `account`, once. `currency` is the one its amounts are in: a deposit's fixes
/// the account's, and no movement in another one counts. `with` gives what goes into the same
/// transaction as the row it is told.
///
/// # Errors
/// The ledger's refusal, with nothing written; 503 when the database did not answer.
pub(crate) async fn movement<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    event: Event,
    currency: Option<&Currency>,
    with: &(dyn Fn(&azlin_credits::Row) -> Result<Tx, Response> + Sync),
    now: Now,
) -> Result<Moved, Response> {
    movements(svc, account, vec![event], currency, with, now).await
}

/// Several events in one transaction: all of them or none. The first one's source says whether
/// they applied before, and its row is the answer.
pub(crate) async fn movements<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    events: Vec<Event>,
    currency: Option<&Currency>,
    with: &(dyn Fn(&azlin_credits::Row) -> Result<Tx, Response> + Sync),
    now: Now,
) -> Result<Moved, Response> {
    let nothing = || refuse(500, "internal", "a movement made no row");
    let source = events.first().ok_or_else(nothing)?.source().clone();
    let master = svc.current_master().await?;
    'again: for _ in 0..TRIES {
        // the source first: a row another request adds after this read moves the version, or meets
        // the unique index
        if let Some(row) = by_source(svc, account, &source).await? {
            return Ok(Moved::Again(row));
        }
        let mut book = load(svc, account, now).await?.ok_or_else(no_account)?;
        if let Some(c) = currency {
            book.ledger
                .take_currency(c)
                .map_err(|r| refused_by(&book, &r))?;
        }
        let mut rows = Vec::new();
        for event in &events {
            match book.ledger.apply(event.clone(), day(now)) {
                Outcome::Applied(more) => rows.extend(more),
                Outcome::Refused(r) => return Err(refused_by(&book, &r)),
                // an open hold's source is in the ledger, and its row was not there a moment ago
                Outcome::Repeat => continue 'again,
            }
        }
        let mut tx = Tx::new();
        // each movement's own row, and the one that pays what was owed from what it left free
        let mut made = Vec::with_capacity(rows.len());
        for row in rows {
            let hash = push_row(&mut book, &row, &mut tx)?;
            made.push((row, hash));
        }
        let (row, hash) = made.into_iter().next().ok_or_else(nothing)?;
        book.save(&master, day(now), &mut tx)?;
        tx.merge(with(&row)?);
        match svc.dbs.accounts.commit(&tx).await {
            Ok(_) => return Ok(Moved::New(row)),
            Err(TxError::Refused(_)) => continue,
            Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => continue,
            Err(TxError::Failed(e)) if e.may_have_applied() => {
                return lost(svc, account, &source, row, &hash, e).await
            }
            Err(TxError::Failed(e)) => return Err(db_err(e)),
        }
    }
    Err(busy())
}

/// The answer of a transaction was lost: its row says whether it went in. Not there, it may still
/// land, so the request ends without a word about it and is asked again; its source keeps it to one.
async fn lost<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    source: &Source,
    row: azlin_credits::Row,
    hash: &str,
    e: HranaError,
) -> Result<Moved, Response> {
    match by_source(svc, account, source).await {
        Ok(Some(s)) if s.hash == hash => Ok(Moved::New(row)),
        Ok(Some(s)) => Ok(Moved::Again(s)),
        _ => Err(db_err(e)),
    }
}

/// The insert of `row` as the next one of the journal, and `book` as it stands after it.
fn push_row(book: &mut Book, row: &azlin_credits::Row, tx: &mut Tx) -> Result<String, Response> {
    let line = Line::of(row);
    if int(row.seq)? != book.seq + 1 {
        log_err("credits: a ledger and its journal count their rows differently");
        return Err(refuse(
            500,
            "account_check",
            "This account is being checked; nothing was changed.",
        ));
    }
    let (subject, project, day) = (row.kind.subject(), row.kind.project(), i64::from(row.day.0));
    let hash = row_hash(
        &book.head,
        &book.account,
        day,
        &row.source.0,
        &subject,
        project,
        &line,
    );
    tx.push(Stmt::new(
        "insert into credit_journal(account, seq, day, source, kind, subject, project, amount_micros, extra_micros, balance_micros, held_micros, owed_micros, prev_hash, hash) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        args![
            book.account.as_str(),
            book.seq + 1,
            day,
            row.source.0.as_str(),
            line.kind,
            subject.as_str(),
            project,
            int(line.amount)?,
            int(line.extra)?,
            int(line.balance)?,
            int(line.held)?,
            int(line.owed)?,
            book.head.as_str(),
            hash.as_str()
        ],
    ));
    book.seq += 1;
    book.head = hash.clone();
    Ok(hash)
}

/// The latest charged runs of an account, newest first.
pub(crate) async fn runs<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
) -> Result<Vec<RunCostWire>, Response> {
    let sql = "select subject, project, amount_micros, day from credit_journal where account = ? and kind = 'settle' and amount_micros > 0 order by seq desc limit ?";
    let most = i64::try_from(MOST_RUNS).unwrap_or(20);
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account, most])
        .await
        .map_err(db_err)?;
    Ok(rows
        .iter()
        .map(|r| RunCostWire {
            job: r.str("subject"),
            project: r.str("project"),
            cost_micros: u64::try_from(r.i64("amount_micros")).unwrap_or(0),
            day: day_of(r.i64("day")).to_string(),
        })
        .collect())
}

/// Saves a change of the ledger that is no movement of money (a counted day): the version moves,
/// the journal does not.
pub(crate) async fn quiet<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    change: &(dyn Fn(&mut Ledger) -> bool + Sync),
    now: Now,
) -> Result<(), Response> {
    let master = svc.current_master().await?;
    for _ in 0..TRIES {
        let mut book = load(svc, account, now).await?.ok_or_else(no_account)?;
        if !change(&mut book.ledger) {
            return Ok(());
        }
        let mut tx = Tx::new();
        book.save(&master, day(now), &mut tx)?;
        if commit(svc, &tx).await? == Done::Yes {
            return Ok(());
        }
    }
    Err(busy())
}

/// The head of an account's journal before its first row.
pub(crate) fn journal_start(b: &Book) -> String {
    first_head(&b.account, &b.owner)
}

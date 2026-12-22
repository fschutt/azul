//! The credits' periodic work, a step of [`crate::Service::tick`] and under its lease: money that
//! nobody asked about, refunds and automatic charges that were cut, holds without a receipt, the
//! storage of the days that are over, and once a day the check that every journal still adds up to
//! its account. Each step takes a bounded batch; what is left waits for the next tick.

use azlin_credits::audit::{Line, Sum};
use azlin_credits::server::orders;
use azlin_credits::{Event, Micros};
use azlin_proto::args;
use azlin_proto::hrana::{Check, HttpPost, Stmt, Tx};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use azlin_proto::units::Secs;

use crate::credits::{self, day, day_of, today, Now, Receipt};
use crate::credits_money::{said, waits};
use crate::{
    credits_auto, credits_book as book, credits_money, credits_refund, db_err, tx_err, Response,
    Service,
};

/// The rows one step takes: a Worker's run may ask the databases about a thousand times, and one
/// movement asks five times. The tick comes 288 times a day.
const BATCH: i64 = 40;
/// The accounts one tick checks, and the rows of a journal it reads at once.
const CHECKS: i64 = 10;
const CHECK_ROWS: i64 = 2_000;
/// The most pages of a journal one check reads; a longer one goes on at the next tick.
const CHECK_PAGES: usize = 10;

/// Every step; what a person has to look at.
pub(crate) async fn run<H: HttpPost>(svc: &Service<H>, now: Now) -> Vec<String> {
    let Ok(set) = credits::settings(svc) else {
        return Vec::new();
    };
    // the credits run last in the server's tick: their own time starts here
    let now = svc.clock_after(now);
    // the day's first run looks at what is looked at once a day; one that was cut does so again
    let (first, unread) = match mark(svc, DAY).await {
        Ok(day) => (day != today(now), None),
        Err(e) => (
            false,
            Some(format!("credits: the day's mark: {}", said(&e))),
        ),
    };
    let mut problems: Vec<String> = unread.into_iter().collect();
    problems.extend(credits_money::tick(svc, first, now).await);
    problems.extend(credits_refund::tick(svc, first, now).await);
    let mut step = |what: &str, r: Result<(), Response>| {
        if let Err(e) = r {
            problems.push(format!("credits: {what}: {}", said(&e)));
        }
    };
    step("holds without a receipt", expire(svc, now).await);
    step("storage", storage(svc, set, now).await);
    step("storage without credit", unpaid(svc, now).await);
    step(
        "accounts of an earlier token master",
        remac_all(svc, now).await,
    );
    step("rows of an earlier token master", reseal(svc).await);
    problems.extend(credits_auto::tick(svc, now).await);
    problems.extend(check(svc, now).await);
    if first {
        problems.extend(credits_money::check(svc).await);
        if let Err(e) = set_mark(svc, DAY, today(now)).await {
            problems.push(format!("credits: the day's check: {}", said(&e)));
        }
    }
    problems
}

/// How long the credits wait for payment providers in one tick: the rest of the server's work, the
/// tick's lease and the platform's own limit are longer.
const WAITS: Secs = Secs::new(240);

/// Whether this tick has waited long enough: what is left is the next one's.
pub(crate) fn late<H: HttpPost>(svc: &Service<H>, now: Now) -> bool {
    svc.clock_after(now) > now.plus(WAITS)
}

/// The mark of the last day whose daily checks ran.
const DAY: &str = "day";
/// The mark of the last payment event that was followed.
pub(crate) const EVENTS: &str = "events";

/// What the tick kept under `name`: 0 before it kept anything.
async fn mark<H: HttpPost>(svc: &Service<H>, name: &str) -> Result<i64, Response> {
    let sql = "select value from credit_marks where name = ?";
    let rows = svc.dbs.biz.query(sql, args![name]).await.map_err(db_err)?;
    Ok(rows.first().map_or(0, |r| r.i64("value")))
}

pub(crate) async fn set_mark<H: HttpPost>(
    svc: &Service<H>,
    name: &str,
    value: i64,
) -> Result<(), Response> {
    let sql = "insert into credit_marks(name, value) values(?, ?) on conflict(name) do update set value = excluded.value";
    svc.dbs
        .biz
        .execute(sql, args![name, value])
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Holds whose receipt did not come in the hour after their lease go back in full.
async fn expire<H: HttpPost>(svc: &Service<H>, now: Now) -> Result<(), Response> {
    let wait = Secs::new(azlin_credits::server::config::RECEIPT_S);
    // in no order, here and below: a row that fails every time takes nobody's place for good
    let sql = "select hold, node from credit_holds where state = 'open' and expires_at < ? order by random() limit ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![now.minus(wait).get(), BATCH])
        .await
        .map_err(db_err)?;
    let mut failed = Ok(());
    for r in rows.iter() {
        match credits::close(svc, &r.str("hold"), Receipt::None, None, now).await {
            // settled in this moment
            Err(e) if e.status == 409 => {}
            // one account that does not move holds back no other
            Err(e) => failed = Err(e),
            // Azlin bears the run: the operator's log says whose receipt is missing
            Ok(_) => {
                if let Some(node) = r.opt_str("node") {
                    crate::log_err(&format!("credits: node {node} sent no receipt for a job it started; its hold was released"));
                }
            }
        }
    }
    failed
}

/// Charges each account's day that is over, once: the charge and its marks go in together.
async fn storage<H: HttpPost>(
    svc: &Service<H>,
    set: &credits::Settings,
    now: Now,
) -> Result<(), Response> {
    let sql = "select account, day from credit_storage where booked = 0 and day < ? group by account, day order by random() limit ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![today(now), BATCH])
        .await
        .map_err(db_err)?;
    let mut failed = Ok(());
    for r in rows.iter() {
        if let Err(e) = storage_day(svc, set, &r.str("account"), r.i64("day"), now).await {
            failed = Err(e);
        }
    }
    failed
}

/// What the account stored on the day `of`, a charge for each project, in one movement: however
/// many names it stores under, it takes one place among the others.
async fn storage_day<H: HttpPost>(
    svc: &Service<H>,
    set: &credits::Settings,
    account: &str,
    of: i64,
    now: Now,
) -> Result<(), Response> {
    let b = book::load(svc, account, now)
        .await?
        .ok_or_else(book::no_account)?;
    // without prices the day stays, and is charged once there are some
    let prices = orders::prices(&set.config, b.ledger.currency()).map_err(credits::no)?;
    let sql = "select project, sum(case when booked = 0 then bytes else 0 end) as bytes, sum(booked = 0) as fresh, sum(booked) as booked \
               from credit_storage where account = ? and day = ? group by project having fresh > 0 order by project";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account, of])
        .await
        .map_err(db_err)?;
    let day = day_of(of);
    let number = |v: i64| u64::try_from(v).unwrap_or(0);
    let (mut names, mut bytes, mut events) = (0, 0i64, Vec::new());
    for r in rows.iter() {
        let (project, stored) = (r.str("project"), r.i64("bytes"));
        names += r.i64("fresh");
        bytes = bytes.saturating_add(stored);
        let cost = prices.storage_day(number(stored), day.month().days());
        if cost > Micros::ZERO {
            // a report that came after the day was charged is a charge of its own
            let source = orders::storage_source(&project, day.0, number(r.i64("booked")));
            events.push(Event::StorageDay {
                source,
                of: day,
                project,
                cost,
            });
        }
    }
    // the rows that were read are the rows that are marked: a count that rose meanwhile is read again
    let same = "select 1 from (select count(*) as n, coalesce(sum(bytes), 0) as b from credit_storage where account = ? and day = ? and booked = 0) where n = ? and b = ?";
    let mark = || {
        let mut tx = Tx::new();
        tx.check(
            Check::Exists(same.into(), args![account, of, names, bytes]),
            book::STALE,
        );
        tx.push(Stmt::new(
            "update credit_storage set booked = 1 where account = ? and day = ? and booked = 0",
            args![account, of],
        ));
        tx
    };
    if events.is_empty() {
        return book::commit(svc, &mark()).await.map(|_| ());
    }
    match book::movements(svc, account, events, None, &|_| Ok(mark()), now).await? {
        book::Moved::New(_) => Ok(()),
        // the charge and its marks are one transaction, so the marks are there already; anything
        // else under this source is a mistake that must not cost nothing in silence
        book::Moved::Again(row) if row.kind == "storage_day" && row.subject == day.to_string() => {
            Ok(())
        }
        book::Moved::Again(_) => Err(credits::refuse(
            500,
            "internal",
            "another row has the source of a storage day",
        )),
    }
}

/// Counts one more day of the accounts that keep storage without credit. A day counted further
/// ahead than tomorrow is of a clock that was wrong.
async fn unpaid<H: HttpPost>(svc: &Service<H>, now: Now) -> Result<(), Response> {
    let today = day(now);
    let sql = "select account from credit_accounts where unpaid = 1 and (coalesce(counted_day, -1) < ?1 or counted_day > ?1 + 1) order by random() limit ?2";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![i64::from(today.0), BATCH])
        .await
        .map_err(db_err)?;
    let mut failed = Ok(());
    for account in rows.iter().map(|r| r.str("account")) {
        if let Err(e) = book::quiet(svc, &account, &|l| l.count_unpaid_day(today), now).await {
            failed = Err(e);
        }
    }
    failed
}

/// Rows sealed or tagged under a generation this server does not mint with any more are written
/// again under the one it does, so that a generation can be retired.
async fn reseal<H: HttpPost>(svc: &Service<H>) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let gen = i64::from(master.gen);
    let sql = "select topup, link, gen from credit_topups where gen < ? order by random() limit ?";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![gen, BATCH])
        .await
        .map_err(db_err)?;
    // one that does not open holds back no other
    let mut failed = Ok(());
    for r in rows.iter() {
        let old = r.str("link");
        if let Err(e) = reseal_topup(svc, &master, &r.str("topup"), r.i64("gen"), &old).await {
            failed = Err(e);
        }
    }
    let sql = "select account_tag, kept, gen, paid_event from credit_methods where gen < ? order by random() limit ?";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![gen, BATCH])
        .await
        .map_err(db_err)?;
    for r in rows.iter() {
        let (tag, kept, paid) = (r.str("account_tag"), r.str("kept"), r.i64("paid_event"));
        if let Err(e) = reseal_method(svc, &master, &tag, r.i64("gen"), &kept, paid).await {
            failed = Err(e);
        }
    }
    failed
}

async fn reseal_topup<H: HttpPost>(
    svc: &Service<H>,
    master: &MasterKey,
    id: &str,
    gen: i64,
    old: &str,
) -> Result<(), Response> {
    let text = credits::unseal(svc, gen, id, old)?;
    let link: crate::credits_topup::Link = serde_json::from_str(&text)
        .map_err(|_| credits::refuse(500, "internal", "A record of the credits does not read."))?;
    let sql = "update credit_topups set link = ?, gen = ?, account_tag = ?, request = ?, code_tag = ? where topup = ? and link = ?";
    let a = args![
        credits::seal(master, id, &text),
        i64::from(master.gen),
        credits::tag(master, "account", &link.account),
        credits::tag(master, "request", &link.request),
        credits::tag(master, "code", &link.code),
        id,
        old
    ];
    svc.dbs
        .biz
        .execute(sql, a)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// The kept way to pay under the new tag, unless a later one stands there already.
async fn reseal_method<H: HttpPost>(
    svc: &Service<H>,
    master: &MasterKey,
    tag: &str,
    gen: i64,
    kept: &str,
    paid: i64,
) -> Result<(), Response> {
    let text = credits::unseal(svc, gen, tag, kept)?;
    let keeps: credits_auto::Keeps = serde_json::from_str(&text)
        .map_err(|_| credits::refuse(500, "internal", "A record of the credits does not read."))?;
    let new = credits::tag(master, "account", &keeps.account);
    let sealed = credits::seal(master, &new, &text);
    let tx = Tx::from([
        Stmt::new(
            "delete from credit_methods where account_tag = ? and paid_event < ?",
            args![new.as_str(), paid],
        ),
        Stmt::new(
            "update or ignore credit_methods set account_tag = ?, kept = ?, gen = ? where account_tag = ? and kept = ?",
            args![new.as_str(), sealed, i64::from(master.gen), tag, kept],
        ),
        Stmt::new(
            "delete from credit_methods where account_tag = ? and kept = ?",
            args![tag, kept],
        ),
    ]);
    svc.dbs.biz.commit(&tx).await.map(|_| ()).map_err(tx_err)
}

// ---- the nightly check ------------------------------------------------------------------------

/// Where the check of a journal stands: everything up to `seq` was added up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Checked {
    sum: Sum,
    hash: String,
}

fn check_msg(account: &str, day: i64, c: &Checked) -> Option<Vec<u8>> {
    let n = |v: i128| i64::try_from(v).ok();
    Some(
        rowsig::Msg::new("credit_checks")
            .text(account)
            .int(day)
            .int(i64::try_from(c.sum.seq).ok()?)
            .int(n(c.sum.balance)?)
            .int(n(c.sum.held)?)
            .int(n(c.sum.owed)?)
            .text(&c.hash)
            .bytes(),
    )
}

/// Adds up the journals of the accounts that were not checked today, from where the last check
/// stopped; from their first row on the first day of a month.
async fn check<H: HttpPost>(svc: &Service<H>, now: Now) -> Vec<String> {
    let today = i64::from(day(now).0);
    let sql = "select a.account from credit_accounts a left join credit_checks c on c.account = a.account where coalesce(c.day, -1) < ? order by coalesce(c.day, -1), a.account limit ?";
    let rows = match svc.dbs.accounts.query(sql, args![today, CHECKS]).await {
        Ok(rows) => rows,
        Err(e) => return vec![format!("credits: the accounts to check were not read: {e}")],
    };
    let (mut wrong, mut unread) = (Vec::new(), 0);
    for account in rows.iter().map(|r| r.str("account")) {
        match check_one(svc, &account, now).await {
            Ok(None) => {}
            Ok(Some(why)) => {
                wrong.push(why);
                // said today; the check goes on behind it and says it again tomorrow
                let sql = "insert into credit_checks(account, day, seq, balance_micros, held_micros, owed_micros, hash, mac) values(?,?,0,0,0,0,'','') on conflict(account) do update set day = excluded.day, seq = 0, hash = '', mac = ''";
                if let Err(e) = svc.dbs.accounts.execute(sql, args![account, today]).await {
                    wrong.push(format!("its check was not noted: {e}"));
                }
            }
            Err(_) => unread += 1,
        }
    }
    let mut out = Vec::new();
    if let Some(first) = wrong.first() {
        out.push(format!(
            "credits: {} account(s) do not add up to their journal ({first}): nothing is spent from an account whose row does not verify; `credit_checks` names them (seq 0, day {today})",
            wrong.len()
        ));
    }
    if unread > 0 {
        out.push(format!("credits: {unread} account(s) could not be checked"));
    }
    out
}

/// Checks one account: none when it adds up, else what is wrong.
async fn check_one<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    now: Now,
) -> Result<Option<String>, Response> {
    let today = i64::from(day(now).0);
    let b = match book::load(svc, account, now).await {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(None),
        Err(e) if waits(&e) => return Err(e),
        Err(_) => return Ok(Some("its row does not verify".into())),
    };
    let first = Checked {
        sum: Sum::default(),
        hash: book::journal_start(&b),
    };
    let mut at = if day(now).date().2 == 1 {
        first
    } else {
        last_check(svc, account, now).await?.unwrap_or(first)
    };
    let end = u64::try_from(b.seq).unwrap_or(0);
    for _ in 0..CHECK_PAGES {
        if at.sum.seq >= end {
            break;
        }
        let sql = "select * from credit_journal where account = ? and seq > ? and seq <= ? order by seq limit ?";
        let from = i64::try_from(at.sum.seq).unwrap_or(i64::MAX);
        let rows = svc
            .dbs
            .accounts
            .query(sql, args![account, from, b.seq, CHECK_ROWS])
            .await
            .map_err(db_err)?;
        if rows.is_empty() {
            return Ok(Some(format!("rows after {} are missing", at.sum.seq)));
        }
        for r in rows.iter() {
            let n = |c: &str| u64::try_from(r.i64(c)).unwrap_or(u64::MAX);
            let kind = r.str("kind");
            let line = Line {
                seq: n("seq"),
                kind: &kind,
                amount: n("amount_micros"),
                extra: n("extra_micros"),
                balance: n("balance_micros"),
                held: n("held_micros"),
                owed: n("owed_micros"),
            };
            let hash = book::row_hash(
                &at.hash,
                account,
                r.i64("day"),
                &r.str("source"),
                &r.str("subject"),
                &r.str("project"),
                &line,
            );
            if r.str("prev_hash") != at.hash || r.str("hash") != hash {
                return Ok(Some(format!(
                    "row {} is not the one that was written",
                    line.seq
                )));
            }
            match at.sum.add(&line) {
                Ok(sum) => at = Checked { sum, hash },
                Err(why) => return Ok(Some(why.to_string())),
            }
        }
    }
    let whole = at.sum.seq >= end;
    if whole {
        let l = &b.ledger;
        let same = at.sum.balance == i128::from(l.balance().0)
            && at.sum.held == i128::from(l.held().0)
            && at.sum.owed == i128::from(l.owed().0);
        if !same || at.hash != b.head {
            return Ok(Some("its balance is not the sum of its journal".into()));
        }
        // the holds by name are the ledger's holds: none leaked on either side
        let sql = "select count(*) as n, coalesce(sum(cap_micros), 0) as caps from credit_holds where account = ? and state = 'open'";
        let rows = svc
            .dbs
            .accounts
            .query(sql, args![account])
            .await
            .map_err(db_err)?;
        let found = rows.first().map(|r| (r.i64("n"), r.i64("caps")));
        let want = (
            i64::try_from(l.holds().count()).unwrap_or(0),
            i64::try_from(l.held().0).unwrap_or(0),
        );
        if found != Some(want)
            && book::load(svc, account, now)
                .await?
                .is_some_and(|again| again.version == b.version)
        {
            return Ok(Some("its open holds are not the ones of its ledger".into()));
        }
        remac(svc, &b, now).await?;
    }
    // a journal longer than one tick reads goes on at the next one: its day stays yesterday's
    let done = if whole { today } else { today - 1 };
    let master = svc.current_master().await?;
    let Some(msg) = check_msg(account, done, &at) else {
        return Ok(Some("its sums are out of range".into()));
    };
    let n = |v: i128| i64::try_from(v).unwrap_or(0);
    let sql = "insert into credit_checks(account, day, seq, balance_micros, held_micros, owed_micros, hash, mac) values(?,?,?,?,?,?,?,?) \
               on conflict(account) do update set day = excluded.day, seq = excluded.seq, balance_micros = excluded.balance_micros, held_micros = excluded.held_micros, owed_micros = excluded.owed_micros, hash = excluded.hash, mac = excluded.mac";
    let a = args![
        account,
        done,
        n(i128::from(at.sum.seq)),
        n(at.sum.balance),
        n(at.sum.held),
        n(at.sum.owed),
        at.hash.as_str(),
        rowsig::row_mac(&master, &msg)
    ];
    svc.dbs.accounts.execute(sql, a).await.map_err(db_err)?;
    Ok(None)
}

/// Where the last check stopped; none for one that no master of this server MAC'd: the journal is
/// then added up from its first row.
async fn last_check<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    now: Now,
) -> Result<Option<Checked>, Response> {
    let rows = svc
        .dbs
        .accounts
        .query(
            "select * from credit_checks where account = ?",
            args![account],
        )
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let n = |c: &str| i128::from(r.i64(c));
    let seq = u64::try_from(r.i64("seq")).unwrap_or(0);
    let c = Checked {
        sum: Sum {
            seq,
            balance: n("balance_micros"),
            held: n("held_micros"),
            owed: n("owed_micros"),
        },
        hash: r.str("hash"),
    };
    let masters = svc.verifying_masters(now.get()).await?;
    let good = check_msg(account, r.i64("day"), &c)
        .is_some_and(|m| rowsig::mac_ok(&masters, &m, r.opt_str("mac").as_deref()));
    Ok((good && seq > 0).then_some(c))
}

/// The accounts one tick MACs again: a replaced master counts for thirteen hours more, 156 ticks.
const REMACS: i64 = 100;

/// Every account that nobody moved since the token master changed, while the earlier one still counts:
/// after that its row verifies nowhere, and its balance would be out of reach.
async fn remac_all<H: HttpPost>(svc: &Service<H>, now: Now) -> Result<(), Response> {
    let current = format!("g{}:%", svc.current_master().await?.gen);
    let sql = "select account from (select account from credit_accounts where mac not like ?1 union select account from credit_devices where mac not like ?1) order by random() limit ?2";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![current, REMACS])
        .await
        .map_err(db_err)?;
    // one that does not verify is the daily check's to say, and holds back no other
    let mut failed = Ok(());
    for account in rows.iter().map(|r| r.str("account")) {
        match book::load(svc, &account, now).await {
            Ok(Some(b)) => {
                if let Err(e) = remac(svc, &b, now).await {
                    failed = Err(e);
                }
            }
            Err(e) if waits(&e) => failed = Err(e),
            _ => {}
        }
    }
    failed
}

/// An account that nobody moved since the token master changed is MAC'd by the one in use, and so
/// are its machines, whose rows no movement of the account writes: then the old one can be retired.
async fn remac<H: HttpPost>(svc: &Service<H>, b: &book::Book, now: Now) -> Result<(), Response> {
    let master = svc.current_master().await?;
    let mut machines = Tx::new();
    credits::remac_devices(svc, &b.account, &master, &mut machines).await?;
    if b.mac_is_by(&master) && machines.is_empty() {
        return Ok(());
    }
    let mut tx = Tx::new();
    b.save(&master, day(now), &mut tx)?;
    tx.merge(machines);
    // changed meanwhile: whoever changed it MAC'd it
    book::commit(svc, &tx).await.map(|_| ())
}

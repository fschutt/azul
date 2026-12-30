//! What an account of a storage has paid for: the row of `paid_accounts` for it, and the ways to change that row.
//!
//! The servers of the storage know no payment and no price. All they get is an entitlement, a paper that says "this account
//! has 1 TB until 30 January", signed with the payments key. This module decides what stands in the paper; the program with
//! the key signs it, and `azctl pay deliver` brings it to the storage.
//!
//! ```text
//! somebody shows a period token --> redeem()     one more month in the row
//! somebody types a voucher code --> voucher()    its days in the row
//!                                   owed()       the rows whose newest version nobody brought to the storage yet
//! the storage has answered     --> delivered()   that version is brought, or the storage knew a higher one
//! ```
//!
//! - **Nobody can tell from here who paid** (D37). A period token is signed blind, so its signature does not say for which
//!   order it was made, and the row has the number of the account and nothing of a person.
//! - **A token gives its month once.** Its hash is written into `period_tokens` in the transaction that changes the row, and
//!   that table takes a hash one time. A second note is in the other database ([`Spend`]).
//! - **A row that somebody else wrote is refused.** It has a seal over every field ([`crate::money_seal`]). So who can write
//!   the database, but does not have the seal key, gets no storage by it.
//! - What becomes of the days when the plan changes is decided by [`azlin_entitle::Ledger`], which has no database and is
//!   tested without one.

use azlin_contract::{RedeemAnswer, RedeemRefusal, Rfc3339};
use azlin_entitle::{
    daily_pass, AccountId, AccountState, AccountStore, Day, DuePage, EntitlementDraft, Event,
    EventId, Ledger, LedgerError, PageToken, PendingReversals, PlanBook, PlanFacts, Rest, SeenIds,
    Source, SourceKind, StoreError, TierId,
};
use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Row, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{mac_ok, Msg, CAS_TRIES};
use azlin_proto::units::{ByteSize, Days, UnixSecs, WorkerClock};
use azlin_proto::voucher as voucher_code;
use azlin_regbase::{AccountKind, Features, RegionSet};
use serde_json::Value;

use crate::blind::{redeem_refused, scaled, worths, ShownToken};
use crate::money_seal::{self, Spend};
use crate::{
    db_err, error_code, log_err, payments, tiers, tx_err, ApiResult, Problem, Response, Service,
    EVENT_TICK,
};

/// The days of one month that is paid for.
const MONTH: u32 = 30;

/// How long deleted files and old versions are kept.
const KEPT_DAYS: Days = Days::new(14);

/// Why the transaction of a change is refused when the row changed after it was read.
const MOVED: &str = "the account changed meanwhile";

/// The columns that [`state_of`] reads, and the seal.
const COLUMNS: &str =
    "account, rev, tier, period_until, version, last_issued, handed_over, seen, pending, gifts, mac";

/// What each plan gives. The name of a tier is its size (`1TB`), whichever price list sold it, so no price list is asked.
///
/// ```
/// use azlin_entitle::{PlanBook, TierId};
/// use azlin_token::paid::Plans;
/// use azlin_regbase::{RegionId, RegionSet};
///
/// let plans = Plans { regions: RegionSet::new(vec![RegionId::new(1)]).unwrap() };
/// let plan = plans.plan(&TierId::new("1TB").unwrap()).unwrap();
/// assert_eq!((plan.seats, plan.quota.get()), (1, 1_000_000_000_000));
/// assert!(plans.plan(&TierId::new("free").unwrap()).is_none());
/// ```
#[derive(Debug, Clone)]
pub struct Plans {
    /// Where an account may keep its files.
    pub regions: RegionSet,
}

impl PlanBook for Plans {
    fn plan(&self, tier: &TierId) -> Option<PlanFacts> {
        let (_, bytes) = tiers::quota_of(tier.as_str())?;
        Some(PlanFacts {
            kind: AccountKind::Personal,
            seats: 1,
            quota: ByteSize::from_i64(bytes)?,
            retention: KEPT_DAYS,
            features: Features::empty(),
            regions_allowed: self.regions.clone(),
        })
    }
}

/// The one account of a request, as the ledger sees it. What the ledger writes stays here until [`change`] puts it into the
/// database, together with the note of what it was paid with.
struct OneAccount {
    account: AccountId,
    state: Option<AccountState>,
}

impl OneAccount {
    fn rev(&self) -> u64 {
        self.state.as_ref().map_or(0, |state| state.rev)
    }
}

impl AccountStore for OneAccount {
    fn get(&self, account: &AccountId) -> Result<Option<AccountState>, StoreError> {
        // of any other account this knows nothing, which is not the same as "it is not there"
        if *account != self.account {
            return Err(StoreError::Unavailable);
        }
        Ok(self.state.clone())
    }

    fn put_cas(
        &mut self,
        account: &AccountId,
        expect_rev: u64,
        new: AccountState,
    ) -> Result<(), StoreError> {
        new.check().map_err(|_| StoreError::Corrupt)?;
        if *account != self.account {
            return Err(StoreError::Unavailable);
        }
        if self.rev() != expect_rev {
            return Err(StoreError::Conflict);
        }
        self.state = Some(AccountState {
            rev: expect_rev + 1,
            ..new
        });
        Ok(())
    }

    fn accounts_due(&self, day: Day, page: PageToken, _: usize) -> Result<DuePage, StoreError> {
        let due = page == PageToken::START && self.state.as_ref().is_some_and(|s| s.due_at(day));
        Ok((due.then_some(self.account).into_iter().collect(), None))
    }
}

/// Something of the row does not read. It has the seal of this server, so this is a fault of ours and not of the caller.
fn unreadable(what: &str) -> Response {
    log_err(&format!("paid_accounts: {what} of a row does not read"));
    Response::error(
        500,
        "internal",
        "a record of the payment database does not read",
    )
}

fn int(number: u64) -> Result<i64, Response> {
    i64::try_from(number).map_err(|_| unreadable("a number"))
}

/// The once-only ids of a row, the oldest first: 64 hex digits each, with commas between them.
fn seen_text(seen: &SeenIds) -> String {
    let ids: Vec<String> = seen
        .iter()
        .map(|id| azlin_proto::hex(id.as_bytes()))
        .collect();
    ids.join(",")
}

/// The refunds that came before their payment: `<id of the payment>:<days>`, with commas between them.
fn pending_text(pending: &PendingReversals) -> String {
    let held: Vec<String> = pending
        .iter()
        .map(|(id, days)| format!("{}:{}", azlin_proto::hex(id.as_bytes()), days.get()))
        .collect();
    held.join(",")
}

fn event_id(text: &str) -> Option<EventId> {
    let bytes = azlin_proto::hex_decode(text)?;
    Some(EventId::from_bytes(bytes.try_into().ok()?))
}

fn seen_of(text: &str) -> Option<SeenIds> {
    let ids: Option<Vec<EventId>> = text
        .split(',')
        .filter(|part| !part.is_empty())
        .map(event_id)
        .collect();
    SeenIds::from_ids(ids?).ok()
}

fn pending_of(text: &str) -> Option<PendingReversals> {
    let held: Option<Vec<(EventId, Days)>> = text
        .split(',')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (id, days) = part.split_once(':')?;
            Some((event_id(id)?, Days::new(days.parse().ok()?)))
        })
        .collect();
    PendingReversals::from_entries(held?).ok()
}

/// What the seal of a row covers: every column but the seal.
fn sealed_text(account: &AccountId, state: &AccountState) -> Result<Vec<u8>, Response> {
    let day = |day: Option<Day>| day.map(|day| i64::from(day.get()));
    Ok(Msg::new("paid_accounts")
        .text(&account.to_string())
        .int(int(state.rev)?)
        .opt_text(state.tier.as_ref().map(TierId::as_str))
        .opt_int(day(state.period_until))
        .int(int(state.version)?)
        .opt_int(day(state.last_issued))
        .int(int(state.handed_over)?)
        .text(&seen_text(&state.seen))
        .text(&pending_text(&state.pending))
        .int(i64::from(state.gifts.get()))
        .bytes())
}

/// The account and the state in the row `r` ([`COLUMNS`]). The seal is not looked at.
fn state_of(r: &Row<'_>) -> Result<(AccountId, AccountState), Response> {
    let bad = unreadable;
    let account: AccountId = r.str("account").parse().map_err(|_| bad("the account"))?;
    let number = |name: &str| u64::try_from(r.i64(name)).map_err(|_| bad(name));
    let day = |name: &str| {
        r.opt_i64(name)
            .map(|day| u32::try_from(day).map(Day::new).map_err(|_| bad(name)))
            .transpose()
    };
    let state = AccountState {
        rev: number("rev")?,
        tier: r
            .opt_str("tier")
            .map(|tier| TierId::new(&tier).map_err(|_| bad("tier")))
            .transpose()?,
        period_until: day("period_until")?,
        version: number("version")?,
        last_issued: day("last_issued")?,
        handed_over: number("handed_over")?,
        seen: seen_of(&r.str("seen")).ok_or_else(|| bad("seen"))?,
        pending: pending_of(&r.str("pending")).ok_or_else(|| bad("pending"))?,
        gifts: Days::from_i64(r.i64("gifts")).ok_or_else(|| bad("gifts"))?,
    };
    Ok((account, state))
}

/// The name of the row `r` and what its seal covers, for [`money_seal::reseal`]. A row that does not read has an empty text,
/// which no seal is for, so it keeps the seal it has.
pub(crate) fn seal_of(r: &Row<'_>) -> (String, Vec<u8>) {
    let text = state_of(r).and_then(|(account, state)| sealed_text(&account, &state));
    (r.str("account"), text.unwrap_or_default())
}

/// The state in the row `r`, which has to carry the seal of this server.
async fn checked<H: HttpPost>(
    svc: &Service<H>,
    r: &Row<'_>,
    now: UnixSecs<WorkerClock>,
) -> Result<(AccountId, AccountState), Response> {
    let (account, state) = state_of(r)?;
    let msg = sealed_text(&account, &state)?;
    let kept = r.opt_str("mac");
    money_seal::check(
        svc,
        "what an account has paid for",
        &msg,
        kept.as_deref(),
        now,
    )
    .await?;
    Ok((account, state))
}

/// The account as the database has it. `None`: nobody ever paid for it here.
async fn read<H: HttpPost>(
    svc: &Service<H>,
    account: &AccountId,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<AccountState>, Response> {
    let sql = format!("select {COLUMNS} from paid_accounts where account = ?");
    let rows = svc
        .dbs
        .accounts
        .query(&sql, args![account.to_string()])
        .await
        .map_err(db_err)?;
    match rows.first() {
        Some(r) => Ok(Some(checked(svc, &r, now).await?.1)),
        None => Ok(None),
    }
}

/// The statement that writes `state` over the row that was read at the revision before it. It changes no row when somebody
/// else was faster.
async fn written<H: HttpPost>(
    svc: &Service<H>,
    account: &AccountId,
    state: &AccountState,
) -> Result<Stmt, Response> {
    let master = svc.current_master().await?;
    row_of(&master, account, state)
}

/// [`written`] with the seal key at hand.
fn row_of(master: &MasterKey, account: &AccountId, state: &AccountState) -> Result<Stmt, Response> {
    let mac = money_seal::seal(master, &sealed_text(account, state)?);
    let day = |day: Option<Day>| day.map(|day| i64::from(day.get()));
    let (rev, version) = (int(state.rev)?, int(state.version)?);
    let brought = int(state.handed_over)?;
    let tier = state.tier.as_ref().map(|tier| tier.as_str().to_string());
    let (seen, pending) = (seen_text(&state.seen), pending_text(&state.pending));
    let gifts = i64::from(state.gifts.get());
    let name = account.to_string();
    Ok(if rev == 1 {
        Stmt::new(
            "insert into paid_accounts(account, rev, tier, period_until, version, last_issued, handed_over, seen, pending, gifts, mac) values(?,?,?,?,?,?,?,?,?,?,?) on conflict(account) do nothing",
            args![name, rev, tier, day(state.period_until), version, day(state.last_issued), brought, seen, pending, gifts, mac],
        )
    } else {
        Stmt::new(
            "update paid_accounts set rev = ?, tier = ?, period_until = ?, version = ?, last_issued = ?, handed_over = ?, seen = ?, pending = ?, gifts = ?, mac = ? where account = ? and rev = ?",
            args![rev, tier, day(state.period_until), version, day(state.last_issued), brought, seen, pending, gifts, mac, name, rev - 1],
        )
    })
}

/// Why AzCtl cannot read what an account has.
#[derive(Debug)]
pub(crate) enum NotRead {
    Db(HranaError),
    /// The row does not read, or it has no seal of ours: somebody else wrote it.
    NotOurs,
}

/// [`read`] for AzCtl, which has the seal keys itself.
pub(crate) async fn read_with<H: HttpPost>(
    accounts: &Client<H>,
    masters: &[MasterKey],
    account: &AccountId,
) -> Result<Option<AccountState>, NotRead> {
    let sql = format!("select {COLUMNS} from paid_accounts where account = ?");
    let rows = accounts
        .query(&sql, args![account.to_string()])
        .await
        .map_err(NotRead::Db)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let (account, state) = state_of(&r).map_err(|_| NotRead::NotOurs)?;
    let msg = sealed_text(&account, &state).map_err(|_| NotRead::NotOurs)?;
    if mac_ok(masters, &msg, r.opt_str("mac").as_deref()) {
        Ok(Some(state))
    } else {
        Err(NotRead::NotOurs)
    }
}

/// The statement that takes `days` off `account`, whose row is `state`: an order ended, and they go back as money. It changes no row
/// when somebody else was faster.
///
/// # Errors
///
/// The account does not have so many days that were paid for.
pub(crate) fn taken_back(
    master: &MasterKey,
    account: &AccountId,
    state: &AccountState,
    days: Days,
    today: Day,
) -> Result<Stmt, Response> {
    let one = OneAccount {
        account: *account,
        state: Some(state.clone()),
    };
    // Only the row counts here. The paper for the storage is made when it is brought ([`owed`]), with the regions of that program.
    let plans = Plans {
        regions: RegionSet::empty(),
    };
    // The note of the end has the order's hash and is written once. An id made of the order would show here whose order it was (D37).
    let id = <[u8; 32]>::try_from(azlin_proto::random_vec(32))
        .map_err(|_| Response::error(500, "internal", "no random numbers"))?;
    let mut ledger = Ledger::new(one, &plans);
    let event = Event::TakenBack {
        account: *account,
        days,
        source: Source {
            id: EventId::from_bytes(id),
            kind: SourceKind::Operator,
        },
    };
    ledger.apply(today, event).map_err(not_applied)?;
    match ledger.into_store().state {
        // as in [`write`]: one more than the row that was read
        Some(after) => row_of(
            master,
            account,
            &AccountState {
                rev: state.rev + 1,
                ..after
            },
        ),
        None => Err(try_again()),
    }
}

/// How a change of a row ended.
enum Written {
    /// It is in the database, or there was nothing to change.
    Yes,
    /// The row changed after it was read: nothing was written, the caller reads again.
    Moved,
}

/// Puts what the ledger made of the account into the database, together with `also`: both or neither.
async fn write<H: HttpPost>(
    svc: &Service<H>,
    read_at: u64,
    one: &OneAccount,
    also: Vec<Stmt>,
) -> Result<Written, TxOr> {
    let Some(state) = one.state.as_ref().filter(|state| state.rev > read_at) else {
        return Ok(Written::Yes);
    };
    let mut tx = Tx::new();
    // One call of the ledger may write twice, for example an end and a version. The row goes up by one.
    let state = AccountState {
        rev: read_at + 1,
        ..state.clone()
    };
    tx.cas(written(svc, &one.account, &state).await?, MOVED);
    tx.extend(also);
    match svc.dbs.accounts.commit(&tx).await {
        Ok(_) => Ok(Written::Yes),
        Err(TxError::Refused(why)) if why == MOVED => Ok(Written::Moved),
        Err(e) => Err(TxOr::Tx(e)),
    }
}

/// Why [`write`] did not write: an answer, or a transaction that failed, which the caller may understand.
enum TxOr {
    Answer(Response),
    Tx(TxError),
}

impl From<Response> for TxOr {
    fn from(answer: Response) -> TxOr {
        TxOr::Answer(answer)
    }
}

impl From<TxOr> for Response {
    fn from(why: TxOr) -> Response {
        match why {
            TxOr::Answer(answer) => answer,
            TxOr::Tx(e) => tx_err(e),
        }
    }
}

/// The answer for something that the ledger refused.
fn not_applied(why: LedgerError) -> Response {
    match why {
        LedgerError::PeriodTooLong | LedgerError::DaysTooLong => Response::error(
            409,
            "too_long",
            "the storage is paid for a hundred years already",
        ),
        LedgerError::UnknownAccount => Response::error(
            404,
            "no_such_account",
            "nobody has paid for this account here",
        ),
        why => {
            log_err(&format!("what an account has paid for: {why}"));
            Response::error(500, "internal", "the payment was not applied")
        }
    }
}

fn try_again() -> Response {
    let why = "the account changed meanwhile; try again";
    redeem_refused(RedeemRefusal::TryAgain, why)
}

fn today(now: UnixSecs<WorkerClock>) -> Result<Day, Response> {
    Day::of(now).ok_or_else(|| Response::error(500, "internal", "the clock of the server"))
}

/// The account that `body` names, as 32 hex digits.
fn account_of(body: &Value) -> Result<AccountId, Response> {
    body.get("account")
        .and_then(Value::as_str)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| Response::error(400, "bad_request", "account: 32 hex digits"))
}

/// What a token or a voucher gives to an account.
struct Gift {
    tier: TierId,
    days: Days,
    rest: Rest,
    /// The days of before, counted in the new plan, when the plan changes.
    credited: Option<u32>,
}

/// `days` of the plan `bought` for an account in the state `before`.
///
/// Without `change_tier` the account keeps its plan and gets what the days are worth in it: 30 days of 100 GB can be 3 days
/// of 1 TB. With it the account gets the plan `bought`, and its remaining days are counted in that.
async fn gift<H: HttpPost>(
    svc: &Service<H>,
    before: Option<&AccountState>,
    bought: &TierId,
    days: u32,
    change_tier: bool,
    today: Day,
    now: UnixSecs<WorkerClock>,
) -> Result<Gift, Response> {
    let left = before
        .and_then(|state| state.period_until)
        .and_then(|end| end.since(today))
        .map_or(0, Days::get);
    if before.is_some_and(|state| state.version > 0 && state.period_until.is_none()) {
        let why = "this storage is paid for without an end; keep the token for another one";
        return Err(Response::error(409, "no_end", why));
    }
    let in_days = |days: i64| Days::from_i64(days).map_or(Days::MAX, |days| days.min(Days::MAX));
    let own = before.and_then(|state| state.tier.as_ref());
    let Some(own) = own.filter(|own| *own != bought) else {
        return Ok(Gift {
            tier: bought.clone(),
            days: in_days(i64::from(days)),
            rest: if left == 0 {
                Rest::BeginsToday
            } else {
                Rest::DayForDay
            },
            credited: None,
        });
    };
    let (new, old) = worths(svc, bought.as_str(), own.as_str(), now.get()).await;
    if change_tier {
        let worth = in_days(scaled(i64::from(left), old, new));
        return Ok(Gift {
            tier: bought.clone(),
            days: in_days(i64::from(days)),
            rest: if left == 0 {
                Rest::BeginsToday
            } else {
                Rest::Worth(worth)
            },
            credited: Some(worth.get()),
        });
    }
    let worth = scaled(i64::from(days), new, old).max(1);
    Ok(Gift {
        tier: own.clone(),
        days: in_days(worth),
        rest: if left == 0 {
            Rest::BeginsToday
        } else {
            Rest::DayForDay
        },
        credited: None,
    })
}

/// Something that gives days once.
struct Once<'a> {
    /// Its name in `period_tokens`.
    key: &'a str,
    /// Its name in the row of the account.
    id: EventId,
    kind: SourceKind,
    bought: TierId,
    days: u32,
    change_tier: bool,
}

/// The account that `period_tokens` names as the owner of a token. `None` for a drive of the old servers.
pub(crate) fn account_in_note(note: &str) -> Option<AccountId> {
    note.strip_prefix("account:")?.parse().ok()
}

/// The account that had `key`, as `period_tokens` writes it. `None`: nobody had it.
async fn spent_by<H: HttpPost>(svc: &Service<H>, key: &str) -> Result<Option<String>, Response> {
    let sql = "select drive from period_tokens where nonce_hash = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![key])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| r.str("drive")))
}

fn answer(state: &AccountState, credited_days: Option<u32>) -> ApiResult {
    let Some(end) = state.period_until else {
        return Err(Response::error(500, "internal", "the end of the period"));
    };
    let answer = RedeemAnswer {
        period_until: Rfc3339::from_unix(i64::from(end.get()) * 86_400),
        tier: state.tier.as_ref().map(|tier| tier.as_str().to_string()),
        credited_days,
        archive: None,
    };
    Ok(Response::answer(200, &answer))
}

/// Gives what `once` is worth to `account`. The same one again for the same account answers what the account has now, and
/// for any other account it is refused.
async fn give<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    account: &AccountId,
    once: &Once<'_>,
    spend: Spend<'_>,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let used = || redeem_refused(RedeemRefusal::TokenUsed, "it was redeemed before");
    let owner = format!("account:{account}");
    let today = today(now)?;
    let unspent = spend.begin(svc).await?;
    for _ in 0..CAS_TRIES {
        match spent_by(svc, once.key).await? {
            Some(by) if by == owner => {
                spend.finish(svc).await;
                let state = read(svc, account, now).await?.ok_or_else(try_again)?;
                return answer(&state, None);
            }
            Some(_) => return Err(used()),
            None if !unspent => {
                log_err("something that was spent has no note in accounts any more");
                return Err(used());
            }
            None => {}
        }
        let before = read(svc, account, now).await?;
        let gift = gift(
            svc,
            before.as_ref(),
            &once.bought,
            once.days,
            once.change_tier,
            today,
            now,
        )
        .await?;
        let one = OneAccount {
            account: *account,
            state: before,
        };
        let read_at = one.rev();
        let mut ledger = Ledger::new(one, plans);
        let event = Event::PeriodGranted {
            account: *account,
            tier: gift.tier.clone(),
            days: gift.days,
            rest: gift.rest,
            source: Source {
                id: once.id,
                kind: once.kind,
            },
        };
        ledger.apply(today, event).map_err(not_applied)?;
        let one = ledger.into_store();
        let note = Stmt::new(
            "insert into period_tokens(nonce_hash, tier, drive) values(?, ?, ?)",
            args![once.key, once.bought.as_str(), owner.clone()],
        );
        match write(svc, read_at, &one, vec![note]).await {
            Ok(Written::Yes) => {
                spend.finish(svc).await;
                return match &one.state {
                    Some(state) => answer(state, gift.credited),
                    None => Err(try_again()),
                };
            }
            Ok(Written::Moved) => {}
            Err(TxOr::Answer(answer)) => return Err(answer),
            Err(TxOr::Tx(why)) => {
                // Is the note there already? Then the next round reads who had it.
                if spent_by(svc, once.key).await?.is_none() {
                    return Err(tx_err(why));
                }
            }
        }
    }
    Err(try_again())
}

/// A period token for an account: `{"account", "tier", "year", "nonce", "signature", "randomizer"?, "change_tier"?}`. The
/// answer is a [`RedeemAnswer`].
///
/// # Errors
///
/// [`RedeemRefusal`], each with its status. The token is not spent then.
pub async fn redeem<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    body: &Value,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let account = account_of(body)?;
    let shown = ShownToken::of(body)?;
    let unknown = || {
        redeem_refused(
            RedeemRefusal::WrongTier,
            "the token is for a size that is not sold",
        )
    };
    let bought = TierId::new(&shown.tier)
        .ok()
        .filter(|tier| plans.plan(tier).is_some())
        .ok_or_else(unknown)?;
    let hash = shown.check(svc, now.get()).await?;
    let once = Once {
        key: &hash,
        id: event_id(&hash).ok_or_else(|| Response::error(500, "internal", "the token's hash"))?,
        kind: SourceKind::Token,
        bought,
        days: MONTH,
        change_tier: body.get("change_tier").and_then(Value::as_bool) == Some(true),
    };
    give(svc, plans, &account, &once, Spend::Token(&hash), now).await
}

/// A voucher for an account: `{"account", "code"}`. Whole months are 30 days each in any plan. An amount of money is as many
/// days as the plan of the account costs. The answer is a [`RedeemAnswer`].
///
/// # Errors
///
/// `voucher_invalid`, `voucher_too_small`, `no_price_ladder`, and `no_plan` for an amount of money and an account that has no
/// plan yet: nobody can say how many days it buys. The voucher is not spent then.
pub async fn voucher<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    body: &Value,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let account = account_of(body)?;
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let invalid = || Response::error(400, "voucher_invalid", "this voucher is not valid");
    let hash = voucher_code::normalize(code)
        .map(|code| voucher_code::hash(&code))
        .ok_or_else(invalid)?;
    // The names of tokens in `period_tokens` are 64 hex digits, so none of them is the name of a voucher.
    let key = format!("voucher:{hash}");
    if let Some(by) = spent_by(svc, &key).await? {
        // asked again, because the answer was lost
        if by == format!("account:{account}") {
            let state = read(svc, &account, now).await?.ok_or_else(try_again)?;
            return answer(&state, None);
        }
        return Err(invalid());
    }
    let own = read(svc, &account, now).await?.and_then(|state| state.tier);
    let (_, tier, months, cents) = payments::find_code(svc, code, now)
        .await?
        .ok_or_else(invalid)?;
    let tier = match (own, tier) {
        (Some(own), _) => own,
        (None, Some(tier)) => TierId::new(&tier).map_err(|_| invalid())?,
        (None, None) => {
            let why = "this storage has no plan yet, so the voucher has no number of days";
            return Err(Response::error(409, "no_plan", why));
        }
    };
    let price = if cents > 0 {
        let view = tiers::view(svc, now.get()).await;
        view.tier_anywhere(tier.as_str())
            .and_then(|sold| tiers::cents_per_month(&sold, payments::VOUCHER_CURRENCY))
            .ok_or_else(|| {
                let why = "no price in euros for the plan of this storage";
                Response::error(503, "no_price_ladder", why)
            })?
    } else {
        0
    };
    let days = payments::voucher_days(months, cents, price);
    if days.get() == 0 {
        let why = "this voucher is worth less than a day of this plan; it was not redeemed";
        return Err(Response::error(400, "voucher_too_small", why));
    }
    let id = azlin_proto::sha256(key.as_bytes());
    let once = Once {
        key: &key,
        id: EventId::from_bytes(id),
        kind: SourceKind::Voucher,
        bought: tier,
        days: days.get(),
        change_tier: false,
    };
    let given = give(svc, plans, &account, &once, Spend::Voucher(&hash), now).await?;
    // Its row says so too. When this fails, the note in `period_tokens` still refuses it.
    let sql = "update vouchers set redeemed = 1 where code_hash = ? and redeemed = 0";
    if let Err(e) = svc.dbs.biz.execute(sql, args![hash]).await {
        log_err(&format!(
            "a voucher that gave its days reads as unspent: {e}"
        ));
    }
    Ok(given)
}

/// What an account has, for the page of its owner: `{"account"}` in, a [`RedeemAnswer`] out.
///
/// # Errors
///
/// 404 `no_such_account`: nobody has paid for this account here.
pub async fn look<H: HttpPost>(
    svc: &Service<H>,
    body: &Value,
    now: UnixSecs<WorkerClock>,
) -> ApiResult {
    let account = account_of(body)?;
    match read(svc, &account, now).await? {
        Some(state) if state.period_until.is_some() => answer(&state, None),
        Some(_) | None => Err(not_applied(LedgerError::UnknownAccount)),
    }
}

/// Some of the entitlements that the storage has to get.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwedPage {
    /// Of each account the newest. One that is not brought today is there again tomorrow, with the same content.
    pub drafts: Vec<EntitlementDraft>,
    /// The next page begins behind this account. `None`: that was the last one.
    pub next: Option<AccountId>,
}

/// The entitlements that the storage has to get, from at most `most` accounts behind `after`. An account whose entitlement the
/// storage refuses again and again does not stand in the way of the others.
///
/// # Errors
///
/// The database does not answer, or a row has no good seal. One bad row stops the list: somebody wrote into the database.
pub async fn owed<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    after: Option<&AccountId>,
    most: u32,
    now: UnixSecs<WorkerClock>,
) -> Result<OwedPage, Response> {
    let sql = format!(
        "select {COLUMNS} from paid_accounts where version > handed_over and account > ? order by account limit ?"
    );
    let after = after.map(AccountId::to_string).unwrap_or_default();
    let rows = svc
        .dbs
        .accounts
        .query(&sql, args![after, i64::from(most)])
        .await
        .map_err(db_err)?;
    let mut page = OwedPage {
        drafts: Vec::new(),
        next: None,
    };
    for r in rows.iter() {
        let (account, state) = checked(svc, &r, now).await?;
        page.next = Some(account);
        page.drafts
            .extend(newest(svc, plans, account, state, now).await?);
    }
    if rows.len() < most as usize {
        page.next = None;
    }
    Ok(page)
}

/// The entitlement that the storage has to get for `account`, for its owner who has just paid and brings it himself. `None`:
/// the storage has the newest one, or nobody paid for this account here.
///
/// # Errors
///
/// As [`owed`].
pub async fn owed_to<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    account: &AccountId,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<EntitlementDraft>, Response> {
    match read(svc, account, now).await? {
        Some(state) if state.version > state.handed_over => {
            newest(svc, plans, *account, state, now).await
        }
        Some(_) | None => Ok(None),
    }
}

/// The newest entitlement of one account that has not got it: the same one again, or a new one when its period ended
/// meanwhile. `None` when the row changed after it was read, or no entitlement can be made of it.
async fn newest<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    account: AccountId,
    state: AccountState,
    now: UnixSecs<WorkerClock>,
) -> Result<Option<EntitlementDraft>, Response> {
    let read_at = state.rev;
    let one = OneAccount {
        account,
        state: Some(state),
    };
    let mut ledger = Ledger::new(one, plans);
    let mut page = daily_pass(&mut ledger, today(now)?, PageToken::START).map_err(not_applied)?;
    for skipped in &page.skipped {
        log_err(&format!("an entitlement is not made: {}", skipped.why));
    }
    Ok(
        match write(svc, read_at, ledger.store(), Vec::new()).await? {
            Written::Yes => page.drafts.pop(),
            Written::Moved => None,
        },
    )
}

/// What the storage said to an entitlement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "storage", rename_all = "snake_case")]
pub enum Delivered {
    /// It has this version now, or had it already.
    Has {
        /// The version.
        version: u64,
    },
    /// It has this one, which is higher, or the same number with another content. That happens after the database of the
    /// payments came back from an older backup. The next [`owed`] has a version above it.
    HasAnother {
        /// The version that the storage has.
        newest: u64,
    },
    /// The account never gets this one. It is not brought again, and the operator is told once, because somebody pays for
    /// nothing.
    ///
    /// This is the word of one server, and it is not signed. If it was false, [`again`] makes a newer version, which is brought
    /// like any other.
    Never {
        /// The version that was brought.
        version: u64,
        why: WhyNever,
    },
}

/// Why an account never gets what was paid for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyNever {
    /// The account was deleted.
    Erased,
    /// The account is of a larger kind than the one that was paid for.
    SmallerKind,
}

/// The highest number of versions that a database can have lost when it came back from a backup. A server that somebody took over
/// could else name the highest number there is, and no version would ever come after it.
const LOST_MOST: u64 = 1_000_000;

/// Tells the operator about an entitlement that an account never gets. Once for each: when the version is noted as brought, it is
/// not new any more.
async fn tell_never<H: HttpPost>(
    svc: &Service<H>,
    account: &AccountId,
    version: u64,
    why: WhyNever,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let state = read(svc, account, now).await?;
    if !state.is_some_and(|state| state.handed_over < version && version <= state.version) {
        return Ok(());
    }
    let why = match why {
        WhyNever::Erased => "the account was deleted, and somebody still pays for it",
        WhyNever::SmallerKind => "the account is of a larger kind than what was paid for",
    };
    // The first eight characters are enough to find it, and the message is a line of the log too.
    let account = account.to_string();
    let account = account.get(..8).unwrap_or(&account);
    let what = format!(
        "a server of the storage says that account {account}.. never gets entitlement {version}: {why}. The money may have to go back. If the server is wrong, `azctl pay sign-again` brings it once more"
    );
    if svc
        .record_noted(&[Problem::new(EVENT_TICK, what)], &[], now)
        .await
    {
        Ok(())
    } else {
        // It comes again with the next run, and so does the entitlement.
        Err(try_again())
    }
}

/// Notes what the storage said to the entitlement of `account`.
///
/// # Errors
///
/// 404 for an account that has no row, 409 for a version that nobody can have made, 503 `try_again` when the row keeps changing or
/// the operator could not be told.
pub async fn delivered<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    account: &AccountId,
    what: Delivered,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let today = today(now)?;
    match what {
        Delivered::Never { version, why } => tell_never(svc, account, version, why, now).await?,
        Delivered::Has { .. } | Delivered::HasAnother { .. } => {}
    }
    for _ in 0..CAS_TRIES {
        let one = OneAccount {
            account: *account,
            state: read(svc, account, now).await?,
        };
        let read_at = one.rev();
        let mut ledger = Ledger::new(one, plans);
        match what {
            Delivered::Has { version } | Delivered::Never { version, .. } => {
                ledger
                    .handed_over(account, version)
                    .map_err(|why| match why {
                        LedgerError::VersionAhead => Response::error(
                            409,
                            "no_such_version",
                            "no entitlement with this version was made",
                        ),
                        why => not_applied(why),
                    })?;
            }
            Delivered::HasAnother { newest } => {
                let version = ledger
                    .store()
                    .state
                    .as_ref()
                    .map_or(0, |state| state.version);
                if newest > version.saturating_add(LOST_MOST) {
                    return Err(Response::error(
                        409,
                        "no_such_version",
                        "no backup is so old that the storage could have this version",
                    ));
                }
                ledger
                    .fast_forward(account, newest, today)
                    .map_err(not_applied)?;
            }
        }
        match write(svc, read_at, ledger.store(), Vec::new()).await? {
            Written::Yes => return Ok(()),
            Written::Moved => {}
        }
    }
    Err(try_again())
}

/// Accounts that [`again`] has gone through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgainPage {
    /// So many of them get a new entitlement.
    pub accounts: u32,
    /// The next page begins behind this account. `None`: that was the last one.
    pub next: Option<AccountId>,
}

/// Every account gets its entitlement once more, with a higher number and the day of today: at most `most` accounts behind
/// `after`. This is for the day on which somebody stole the payments key. The storage forgets what that key signed since then,
/// and an account whose own entitlement is older than the theft may have got one from the thief as well. So all of them get a
/// new one, and the new key signs it.
///
/// # Errors
///
/// The database does not answer. The same page can be asked for again.
pub async fn again<H: HttpPost>(
    svc: &Service<H>,
    plans: &Plans,
    after: Option<&AccountId>,
    most: u32,
    now: UnixSecs<WorkerClock>,
) -> Result<AgainPage, Response> {
    let sql = "select account, version from paid_accounts where version > 0 and account > ? order by account limit ?";
    let after = after.map(AccountId::to_string).unwrap_or_default();
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![after, i64::from(most)])
        .await
        .map_err(db_err)?;
    let mut page = AgainPage {
        accounts: 0,
        next: None,
    };
    for r in rows.iter() {
        let account: AccountId = r
            .str("account")
            .parse()
            .map_err(|_| unreadable("the account"))?;
        let newest = u64::try_from(r.i64("version")).map_err(|_| unreadable("version"))?;
        page.next = Some(account);
        match delivered(svc, plans, &account, Delivered::HasAnother { newest }, now).await {
            Ok(()) => page.accounts += 1,
            // The database or a seal: the page stops, and nobody is left out without a word.
            Err(why) if why.status >= 500 => return Err(why),
            Err(why) => log_err(&format!(
                "an account gets no new entitlement: {}",
                error_code(&why)
            )),
        }
    }
    if rows.len() < most as usize {
        page.next = None;
    }
    Ok(page)
}

#[cfg(test)]
#[path = "paid_test.rs"]
mod tests;

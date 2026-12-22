//! The price ladder the token server sells from: the operator's frozen, signed ladder in Turso
//! ([`azlin_proto::prices`]), never a list compiled into the server, so a price changes without a
//! redeploy and no row the operator's key did not sign is ever sold.
//!
//! - **The price view** ([`view`]): the verified ladders and price changes, the cluster map that
//!   sizes the capacity gate (verified with the same operator key the nodes trust), and the quota
//!   already sold. Kept for [`VIEW_REFRESH_SECS`]; when Turso fails the last good view stays, and
//!   a version lower than one this server already took (rows deleted) does not replace it.
//! - **`GET /v1/tiers`** ([`answer`]): the active ladder's tiers that fit, the ones that do not
//!   (unavailable, with a waitlist), the announced price changes, the methods and the legal texts.
//! - **The capacity gate:** each sold tier reserves its full quota; a tier is sold only while
//!   the sold quota plus its quota fits the usable capacity ([`prices::gate`]). A tier whose
//!   period tokens cannot be issued yet (no issuer key for the year) is not sold either.
//! - **[`report`]** (the tick): the gate, the growth alert, the fill of the watched tiers and what
//!   did not verify, written to `capacity_status` for AzCtl and the watcher.
//! - A dev server (loopback only) without a signed ladder sells the `default` seed, and without
//!   a signed map it sells without a capacity limit.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_proto::args;
use azlin_proto::hrana::{HranaError, HttpPost, Rows, Stmt};
use azlin_proto::ladder::{self, GB};
use azlin_proto::master::{GenerationRow, Pin};
use azlin_proto::placement::sign::{self as mapsign, MapMemory, MapRow};
use azlin_proto::prices::{
    self, Book, Capacity, Closed, FillSample, FillTrend, Gate, Ladder, LadderTier, RowRefusal,
    SignedRow, Sold, SoldTier, TierPrice, TierState,
};
use serde::Serialize;
use serde_json::{json, Value};

use azlin_contract::{
    Currency, LadderRef, Legal, Months, Prepay, RetentionAddon, Rfc3339, ScheduledChange,
    StoredBytes, TierClosed, TierId, TierOffer, TierPriceWire, TiersAnswer,
};

use crate::{log_err, Config, Problem, Response, Service};

/// How long a price view is used before it is read again.
pub const VIEW_REFRESH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);
/// After a failed read, the next try waits this long (the last good view serves meanwhile).
pub const RETRY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);
/// The fill of the watched tiers is read this often (it reads 35 days of daily samples).
pub const FILL_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
/// The `node_events` kind of a price or capacity problem of the token server.
pub const EVENT_PRICES: &str = "token_prices";

/// What the server is told about prices besides the database: the operator key's anchors and the
/// cluster whose signed map sizes the gate.
#[derive(Debug, Clone, Default)]
pub struct PriceConfig {
    /// The operator's map key anchors (`g<N>:<base64 public key>`), as node.toml's `[map] keys`.
    /// Without one nothing verifies on a production server, so nothing is sold.
    pub map_keys: Vec<String>,
    /// The cluster of the map (`eu1`); empty: `eu1`.
    pub cluster: String,
}

impl PriceConfig {
    pub fn cluster(&self) -> &str {
        if self.cluster.trim().is_empty() {
            "eu1"
        } else {
            self.cluster.trim()
        }
    }
}

/// Everything prices and the gate need, read at one moment.
#[derive(Debug, Clone, Default)]
pub struct PriceView {
    pub fetched_at: i64,
    /// The signed versions and changes that verified.
    pub book: Book,
    /// Rows that did not verify, and why.
    pub refused: Vec<RowRefusal>,
    /// The usable capacity of the newest signed map this server took; none without one.
    pub capacity: Option<Capacity>,
    /// That map's cluster, epoch and hash: what a client's requests name (`x-azlin-map`).
    pub map: Option<MapMemory>,
    /// Why map rows did not count.
    pub map_refused: Vec<String>,
    /// Whether any operator key is trusted at all.
    pub trusted: bool,
    /// The quota sold when the view was read (checkouts count again before they sell).
    pub sold: Sold,
    /// The pool's ready drives per tier: made ahead, sold to nobody yet.
    pub slots: BTreeMap<String, u64>,
    /// A dev server: the `default` seed and no capacity limit stand in for missing rows.
    pub dev: bool,
    /// What the tick records as the token server's errors.
    pub problems: Vec<String>,
    /// The currencies without an official rate the tax office allowed us to declare at their
    /// settlement (`s3_permission:` settings); the others of that kind are not sold.
    pub s3_permitted: BTreeSet<String>,
}

/// The capacity a dev server without a signed map sells against: no limit.
fn dev_capacity() -> Capacity {
    Capacity {
        cluster: "dev".into(),
        epoch: 0,
        stage: "dev-unlimited".into(),
        in_disks: 0,
        raw_bytes: u64::MAX / 2,
        usable_bytes: u64::MAX / 4,
    }
}

fn dev_ladder() -> Option<Ladder> {
    let mut l = prices::seed("default")?;
    l.active_from = Some(0);
    Some(l)
}

impl PriceView {
    /// Whether a checkout may charge `currency`: the euro and the ECB's currencies, and one
    /// without an official rate once the tax office allowed it (§ 16 (6) S. 3 UStG).
    pub fn sells_in(&self, currency: &str) -> bool {
        crate::tax::officially_quoted(currency)
            || self.s3_permitted.contains(&currency.to_ascii_uppercase())
    }

    /// The ladder new checkouts buy from: the active signed one; on a dev server without one, the
    /// `default` seed as version 0.
    pub fn active(&self, now: i64) -> Option<Ladder> {
        match self.book.active(now) {
            Some(l) => Some(l.clone()),
            None if self.dev => dev_ladder(),
            None => None,
        }
    }

    /// The capacity the gate uses.
    pub fn capacity(&self) -> Option<Capacity> {
        self.capacity
            .clone()
            .or_else(|| self.dev.then(dev_capacity))
    }

    /// A tier as any version describes it (its quota is its id's), for a drive bought earlier.
    pub fn tier_anywhere(&self, id: &str) -> Option<LadderTier> {
        self.book
            .tier_anywhere(id)
            .cloned()
            .or_else(|| self.dev.then(dev_ladder).flatten()?.tier(id).cloned())
    }

    /// Every tier a period token may be issued for: those of every verified version (and of the
    /// dev seed on a dev server).
    pub fn issued_tiers(&self) -> BTreeSet<String> {
        let mut out = self.book.tier_ids();
        if self.dev {
            if let Some(l) = dev_ladder() {
                out.extend(l.tiers.into_iter().map(|t| t.id));
            }
        }
        out
    }
}

/// The tier ids of every seed (the standard sizes and the older fixed ladders): what an offline
/// `azctl token keys` makes issuer keys for when it cannot read the signed ladders.
pub fn known_tier_ids() -> Vec<String> {
    let mut ids: Vec<(u64, String)> = prices::seeds()
        .into_iter()
        .flat_map(|l| l.tiers.into_iter())
        .map(|t| (t.size_gb(), t.id))
        .collect();
    // the fixed ladder before the signed ones sold these too; their drives still renew
    for id in ["6TB", "12TB"] {
        if let Some(gb) = ladder::parse_size(id) {
            ids.push((u64::from(gb), id.to_string()));
        }
    }
    ids.sort();
    ids.dedup();
    ids.into_iter().map(|(_, id)| id).collect()
}

/// A tier's id as stored (`1TB`) and its quota: a tier id is its size, whichever ladder sold it.
pub fn quota_of(tier_id: &str) -> Option<(String, i64)> {
    let gb = ladder::parse_size(tier_id)?;
    let bytes = i64::try_from(u64::from(gb).checked_mul(GB)?).ok()?;
    Some((ladder::size_id(gb), bytes))
}

/// A tier's price of a month in `currency`: the monthly price, or a twelfth of the year for a
/// tier sold only yearly (what a voucher's value buys).
pub fn cents_per_month(t: &LadderTier, currency: &str) -> Option<i64> {
    let p = t.price(currency)?;
    Some(if t.yearly_only || p.month_cents <= 0 {
        p.year_cents / 12
    } else {
        p.month_cents
    })
}

/// Rows of `sql`. A database that lacks the table is behind the code: the read fails, the view
/// keeps the last good one or says so in its problems (`refresh`), and nothing is sold on a
/// ladder nobody could read - not "no rows" from a table that is not there (REVIEW28 X-AR3-N6).
async fn rows_or_empty<H: HttpPost>(
    db: &azlin_proto::hrana::Client<H>,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
) -> Result<Rows, HranaError> {
    db.query(sql, args).await
}

/// The live drives per tier and their quota (pool drives included: they are counted out by
/// their slots).
pub const SOLD_SQL: &str = "select tier, count(*) as n, sum(quota_bytes) as q from drives where status in ('pool', 'active', 'read_only') and deleted_at is null group by tier";
/// The pool's ready slots per tier: drives made ahead and sold to nobody yet.
pub const SLOTS_SQL: &str = "select tier, count(*) as n from drive_pool group by tier";

/// The quota sold from the rows of [`SOLD_SQL`] and [`SLOTS_SQL`]: each tier's live drives minus
/// its ready slots (whose quota is the tier's size), and the slots per tier.
pub fn sold_from(drives: &Rows, pool: &Rows) -> (Sold, BTreeMap<String, u64>) {
    let count = |v: i64| u64::try_from(v).unwrap_or(0);
    let slots: BTreeMap<String, u64> = pool
        .iter()
        .map(|r| (prices::normalize_id(&r.str("tier")), count(r.i64("n"))))
        .collect();
    let mut sold = Sold::default();
    for r in drives.iter() {
        let tier = prices::normalize_id(&r.str("tier"));
        let ready = slots.get(&tier).copied().unwrap_or(0);
        let size = ladder::parse_size(&tier).map_or(0, |gb| u64::from(gb) * GB);
        let t = SoldTier {
            drives: count(r.i64("n")).saturating_sub(ready),
            quota_bytes: count(r.i64("q")).saturating_sub(ready.saturating_mul(size)),
        };
        sold.tiers.insert(tier, t);
    }
    (sold, slots)
}

/// The quota sold now ([`sold_from`]).
pub async fn sold_now<H: HttpPost>(
    svc: &Service<H>,
) -> Result<(Sold, BTreeMap<String, u64>), HranaError> {
    let drives = rows_or_empty(&svc.dbs.accounts, SOLD_SQL, vec![]).await?;
    let pool = rows_or_empty(&svc.dbs.accounts, SLOTS_SQL, vec![]).await?;
    Ok(sold_from(&drives, &pool))
}

/// A signed row as Turso lists it; `id` names its key column (`version` or `id`).
fn signed_row(r: &azlin_proto::hrana::Row, id: &str) -> SignedRow {
    SignedRow {
        version: u64::try_from(r.i64(id)).unwrap_or(0),
        body: r.str("body"),
        hash: r.str("hash"),
        key_gen: r.opt_i64("key_gen").and_then(|g| u32::try_from(g).ok()),
        sig: r.opt_str("sig"),
        created_at: r.i64("created_at"),
    }
}

/// Reads and verifies everything the view holds.
async fn load<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<PriceView, HranaError> {
    let cfg = svc.config();
    let pc = svc.prices.clone();
    let cluster = pc.cluster().to_string();
    let max = i64::try_from(prices::MAX_ROWS).unwrap_or(256);
    let ladders = rows_or_empty(
        &svc.dbs.ctl,
        "select version, body, hash, key_gen, sig, created_at from price_ladders order by version desc limit ?",
        args![max],
    )
    .await?;
    let changes = rows_or_empty(
        &svc.dbs.ctl,
        "select id, body, hash, key_gen, sig, created_at from price_changes order by id desc limit ?",
        args![max],
    )
    .await?;
    let keys = rows_or_empty(
        &svc.dbs.ctl,
        "select * from map_keys order by gen limit 64",
        vec![],
    )
    .await?;
    let maps_sql = format!(
        "select cluster, epoch, case when length(body) <= ? then body else '' end as body, hash, key_gen, sig, created_at from cluster_maps where cluster = ? order by epoch desc limit {}",
        mapsign::POLL_ROWS
    );
    let body_max = i64::try_from(mapsign::MAX_BODY).unwrap_or(i64::MAX);
    let maps = rows_or_empty(&svc.dbs.ctl, &maps_sql, args![body_max, cluster.clone()]).await?;
    let (sold, slots) = sold_now(svc).await?;
    let like = format!("{}%", crate::tax::S3_PERMISSION_PREFIX);
    let permits = rows_or_empty(
        &svc.dbs.biz,
        "select key from tax_settings where key like ?",
        args![like],
    )
    .await?;
    let s3_permitted: BTreeSet<String> = permits
        .iter()
        .filter_map(|r| {
            r.str("key")
                .strip_prefix(crate::tax::S3_PERMISSION_PREFIX)
                .map(|c| c.to_ascii_uppercase())
        })
        .collect();

    let mut problems = Vec::new();
    let mut anchors: Vec<Pin> = Vec::new();
    for a in &pc.map_keys {
        match Pin::parse_anchor(a) {
            Ok(p) => anchors.push(p),
            Err(e) => problems.push(format!("MAP_KEYS: {e}")),
        }
    }
    let key_rows: Vec<GenerationRow> = keys
        .iter()
        .map(azlin_proto::control::rows::row_generation)
        .collect();
    // a dev server trusts the first map key it sees, as a dev node does
    let trust = mapsign::key_trust(&anchors, &[], &key_rows, cfg.dev);
    if trust.trusted.is_empty() && !cfg.dev {
        problems.push(
            "no operator key is trusted (MAP_KEYS): no price ladder and no map counts, nothing is sold"
                .to_string(),
        );
    }
    let ladder_rows: Vec<SignedRow> = ladders.iter().map(|r| signed_row(&r, "version")).collect();
    let change_rows: Vec<SignedRow> = changes.iter().map(|r| signed_row(&r, "id")).collect();
    let (mut book, refused) = prices::Book::from_rows(&trust, &ladder_rows, &change_rows, now);
    for r in &refused {
        problems.push(format!("{} row {} refused: {}", r.table, r.id, r.refusal));
    }
    let map_rows: Vec<MapRow> = maps
        .iter()
        .map(|r| MapRow {
            cluster: r.str("cluster"),
            epoch: u64::try_from(r.i64("epoch")).unwrap_or(0),
            body: r.str("body"),
            hash: r.str("hash"),
            key_gen: u32::try_from(r.i64("key_gen")).unwrap_or(u32::MAX),
            sig: r.str("sig"),
            created_at: r.i64("created_at"),
        })
        .collect();

    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    let held: Option<MapMemory> = st.map_memory.clone();
    let outcome = mapsign::accept(&trust, held.as_ref(), &cluster, &map_rows, now);
    let map_refused: Vec<String> = outcome
        .refused
        .iter()
        .map(|r| format!("epoch {}: {}", r.epoch, r.refusal))
        .collect();
    for r in outcome.refused.iter().filter(|r| r.refusal.alerts()) {
        problems.push(format!(
            "cluster map epoch {} refused: {}",
            r.epoch, r.refusal
        ));
    }
    if let Some((row, map)) = outcome.take {
        st.map_memory = Some(MapMemory {
            cluster: cluster.clone(),
            epoch: row.epoch,
            hash: row.hash.trim().to_ascii_lowercase(),
            // this server judges by `accept` and keeps no generation: the node's own guard is its own
            // (X-DELTA-NODE5-11)
            key_gen: None,
        });
        st.capacity = Some(prices::capacity_of(&map));
    }
    // a lower newest version than one taken before: rows were deleted; keep what was taken
    let top = book.newest().map_or(0, |l| l.version);
    if top < st.ladder_high_water {
        problems.push(format!(
            "the newest signed price ladder is version {top}, but version {} was taken before: rows were deleted; the earlier view stays",
            st.ladder_high_water
        ));
        if let Some(prev) = &st.prices {
            book = prev.book.clone();
        }
    } else {
        st.ladder_high_water = top;
    }
    Ok(PriceView {
        fetched_at: now,
        book,
        refused,
        capacity: st.capacity.clone(),
        map: st.map_memory.clone(),
        map_refused,
        trusted: !trust.trusted.is_empty(),
        sold,
        slots,
        dev: cfg.dev,
        problems,
        s3_permitted,
    })
}

/// The price view at `now`: the cached one while fresh, else a new read. A failed read keeps the
/// last good view and is tried again after [`RETRY_SECS`]; with none, nothing is sold.
pub async fn view<H: HttpPost>(svc: &Service<H>, now: i64) -> Arc<PriceView> {
    let (cached, failed_at) = {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        (st.prices.clone(), st.prices_failed_at)
    };
    if let Some(v) = &cached {
        let age = now.saturating_sub(v.fetched_at);
        if (0..VIEW_REFRESH_SECS.to_i64()).contains(&age) {
            return v.clone();
        }
        if (0..RETRY_SECS.to_i64()).contains(&now.saturating_sub(failed_at)) {
            return v.clone();
        }
    }
    refresh(svc, now, cached).await
}

/// A new read now, whatever the cache holds.
async fn refresh<H: HttpPost>(
    svc: &Service<H>,
    now: i64,
    cached: Option<Arc<PriceView>>,
) -> Arc<PriceView> {
    match load(svc, now).await {
        Ok(v) => {
            let v = Arc::new(v);
            let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
            st.prices = Some(v.clone());
            v
        }
        Err(e) => {
            log_err(&format!("prices: the price view was not read: {e}"));
            svc.state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .prices_failed_at = now;
            cached.unwrap_or_else(|| {
                Arc::new(PriceView {
                    fetched_at: now,
                    dev: svc.config().dev,
                    problems: vec![format!("the price view was not read: {e}")],
                    ..PriceView::default()
                })
            })
        }
    }
}

/// The tiers whose period tokens this server cannot issue in the issuing year: a Worker cannot
/// make an issuer key that its other isolates would know, so a tier without one in
/// `ISSUER_KEYS` is not sold there. A native server makes its keys on first use.
pub fn missing_issuer_keys<'a>(
    cfg: &Config,
    tiers: impl Iterator<Item = &'a str>,
    now: i64,
) -> Vec<String> {
    if cfg.state_dir.is_some() {
        return Vec::new();
    }
    let year = cfg.issuer_year(now);
    tiers
        .filter(|t| !cfg.issuer_keys.contains_key(&format!("{t}/{year}")))
        .map(String::from)
        .collect()
}

/// The gate for `ladder` with `sold`, and the tiers without an issuer key closed as not ready.
pub fn sellable<H: HttpPost>(
    svc: &Service<H>,
    view: &PriceView,
    ladder: &Ladder,
    sold: &Sold,
    now: i64,
) -> Gate {
    let mut gate = prices::gate(ladder, view.capacity().as_ref(), sold);
    let cfg = svc.config();
    for t in missing_issuer_keys(&cfg, ladder.tiers.iter().map(|t| t.id.as_str()), now) {
        gate.tiers.insert(t, TierState::Closed(Closed::NotReady));
    }
    gate
}

/// Counts a checkout refused because its tier was closed: the demand the operator sees while it
/// is (`capacity_refusals`, per day and tier, no checkout named).
pub async fn count_refusal<H: HttpPost>(svc: &Service<H>, tier: &str, now: i64) {
    let day = now.div_euclid(86_400);
    let stmts = [
        Stmt::new(crate::schema_table("capacity_refusals"), vec![]),
        Stmt::new(
            "insert into capacity_refusals(day, tier, n) values(?, ?, 1) on conflict(day, tier) do update set n = n + 1",
            args![day, tier],
        ),
    ];
    if let Err(e) = svc.dbs.biz.execute_many(&stmts).await {
        log_err(&format!("prices: a refusal was not counted: {e}"));
    }
}

fn all_methods(cash: bool) -> Vec<&'static str> {
    prices::METHODS
        .iter()
        .copied()
        .filter(|m| cash || *m != crate::cash::METHOD)
        .collect()
}

/// The prices of a ladder tier in the contract's words (a currency that is not one is left out,
/// and logged: a signed ladder names ISO codes only).
fn prices_wire(prices: &BTreeMap<String, TierPrice>) -> BTreeMap<Currency, TierPriceWire> {
    prices
        .iter()
        .filter_map(|(code, p)| match Currency::parse(code) {
            Ok(currency) => Some((
                currency,
                TierPriceWire {
                    month_cents: u64::try_from(p.month_cents).unwrap_or(0),
                    year_cents: u64::try_from(p.year_cents).unwrap_or(0),
                },
            )),
            Err(e) => {
                log_err(&format!("prices: {e}"));
                None
            }
        })
        .collect()
}

/// A ladder tier as `GET /v1/tiers` offers it, priced in `currency`; `None` (logged) for a tier
/// whose id or currency the contract cannot carry.
fn tier_offer(t: &LadderTier, currency: &str, cash: bool) -> Option<TierOffer> {
    let p = t.price(currency);
    let methods: Vec<String> = if t.methods.is_empty() {
        all_methods(cash).into_iter().map(String::from).collect()
    } else {
        t.methods
            .iter()
            .filter(|m| cash || m.as_str() != crate::cash::METHOD)
            .cloned()
            .collect()
    };
    let months: &[i64] = if t.yearly_only {
        &[12, 24]
    } else {
        &prices::PREPAY_MONTHS
    };
    let prepay = months
        .iter()
        .filter_map(|m| {
            u32::try_from(*m)
                .ok()
                .and_then(|m| Months::try_from(m).ok())
        })
        .collect();
    let (id, currency, prepay) = match (
        TierId::parse(&t.id),
        Currency::parse(currency),
        Prepay::new(prepay),
    ) {
        (Ok(id), Ok(currency), Ok(prepay)) => (id, currency, prepay),
        _ => {
            log_err(&format!(
                "prices: the tier {:?} in {currency:?} is not offered: no contract id",
                t.id
            ));
            return None;
        }
    };
    let cents = |c: i64| u64::try_from(c).ok();
    Some(TierOffer {
        id,
        quota: StoredBytes(u64::try_from(t.quota_bytes).unwrap_or(0)),
        price_cents_month: p
            .filter(|_| !t.yearly_only)
            .and_then(|p| cents(p.month_cents)),
        price_cents_year: p.and_then(|p| cents(p.year_cents)),
        currency,
        prices: prices_wire(&t.prices),
        yearly_only: t.yearly_only,
        methods,
        first_month_free: true,
        prepay,
        closed: None,
        waitlist: false,
        reason: None,
    })
}

/// Why a tier is closed, in the contract's words.
fn closed_wire(why: Closed) -> TierClosed {
    match why {
        Closed::CapacityFull => TierClosed::CapacityFull,
        Closed::CapacityUnknown => TierClosed::CapacityUnknown,
        Closed::NotSold => TierClosed::NotSold,
        Closed::NotReady => TierClosed::NotReady,
    }
}

/// The announced price changes, with the prices they move each tier to (null: the tier's price
/// ends). AzDrive compares them with the version its checkout recorded.
fn scheduled_changes(view: &PriceView, now: i64) -> Vec<ScheduledChange> {
    view.book
        .scheduled(now)
        .into_iter()
        .map(|c| {
            let from = view.book.version(c.from_version);
            let to = view.book.version(c.to_version);
            let mut moves = BTreeMap::new();
            for t in from.map(|l| l.tiers.as_slice()).unwrap_or(&[]) {
                let Ok(id) = TierId::parse(&t.id) else {
                    continue;
                };
                if !c.covers(&t.id) {
                    continue;
                }
                let next = to
                    .and_then(|l| l.tier(&t.id))
                    .map(|n| prices_wire(&n.prices));
                moves.insert(id, next);
            }
            ScheduledChange {
                id: c.id,
                from_version: c.from_version,
                to_version: c.to_version,
                announced_at: Rfc3339::from_unix(c.announced_at),
                effective_at: Rfc3339::from_unix(c.effective_at),
                prices: moves,
                note: c.note.clone(),
            }
        })
        .collect()
}

/// The legal texts the order screen shows, in the contract's words.
fn legal_wire() -> Legal {
    Legal {
        withdrawal_consent: Some(String::from("I agree that the service starts immediately and acknowledge that I lose my right of withdrawal once the service has begun (§ 356 (5) BGB).")),
        withdrawal_consent_by_language: std::collections::BTreeMap::new(),
        sepa_prenotification: Some(String::from("The amount will be debited from your account on the 1st of each month; the first debit follows the free month.")),
        small_amount_invoice: true,
    }
}

/// The legal texts the order screen shows (`GET /v1/tiers`, `GET /v1/checkout/options`).
pub fn legal() -> serde_json::Value {
    serde_json::to_value(legal_wire()).unwrap_or_else(|_| json!({}))
}

/// `GET /v1/tiers?country=XX&currency=XYZ`, the contract's `TiersAnswer`: the active ladder's
/// open tiers, the closed ones (`unavailable`, with a waitlist), the announced changes, the
/// methods (`cash` only where the server takes cash by post, CONTRACT cash v1), the retention
/// add-ons and the legal texts. Each tier is priced in the payer's currency (the asked one,
/// else the declared country's own) where the signed ladder has a frozen row in it, else in the
/// ladder's own, and names the periods it is sold for; a country Azlin does not sell to is 403
/// `blocked_country`.
pub async fn answer<H: HttpPost>(
    svc: &Service<H>,
    req: &crate::Request,
    now: i64,
) -> Result<Response, Response> {
    let country = req
        .query_param("country")
        .and_then(|c| azlin_tax::Country::parse(c.trim()));
    if let Some(c) = country {
        crate::tax::refuse_country(&svc.dbs.biz, c).await?;
    }
    let asked = req
        .query_param("currency")
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| c.len() == 3);
    let wanted = asked.or_else(|| {
        let c = country?;
        crate::providers::routes::local_currency(svc, c.as_str())
    });
    let cash = svc.config().cash.is_some();
    let view = view(svc, now).await;
    let wanted = wanted.filter(|c| view.sells_in(c));
    let mut out = TiersAnswer {
        tiers: Vec::new(),
        unavailable: Vec::new(),
        unavailable_reason: None,
        methods: all_methods(cash).into_iter().map(String::from).collect(),
        retention_addons: vec![
            RetentionAddon {
                id: String::from("90d"),
                days: 90,
                cents_per_tb_month: 99,
            },
            RetentionAddon {
                id: String::from("1y"),
                days: 365,
                cents_per_tb_month: 199,
            },
        ],
        legal: legal_wire(),
        scheduled_changes: scheduled_changes(&view, now),
        ladder: None,
        signed_changes: Vec::new(),
    };
    let Some(ladder) = view.active(now) else {
        out.unavailable_reason = Some(String::from("no_price_ladder"));
        return Ok(Response::answer(200, &out));
    };
    let gate = sellable(svc, &view, &ladder, &view.sold, now);
    for t in &ladder.tiers {
        let currency = wanted
            .as_deref()
            .filter(|w| t.price(w).is_some())
            .unwrap_or(ladder.currency.as_str());
        let Some(mut offer) = tier_offer(t, currency, cash) else {
            continue;
        };
        match gate.state(&t.id) {
            TierState::Open => out.tiers.push(offer),
            TierState::Closed(why) => {
                offer.reason = Some(String::from("temporarily_unavailable"));
                offer.waitlist = true;
                offer.closed = Some(closed_wire(why));
                out.unavailable.push(offer);
            }
        }
    }
    out.ladder = Currency::parse(&ladder.currency)
        .ok()
        .map(|currency| LadderRef {
            version: ladder.version,
            currency,
            active_from: ladder.active_from.map(Rfc3339::from_unix),
            // this server does not send the operator's signatures yet: the app says that it could not check
            signed: None,
        });
    Ok(Response::answer(200, &out))
}

/// One watched tier's fill, as the capacity status shows it.
#[derive(Debug, Clone, Serialize)]
pub struct FillReport {
    pub tier: String,
    pub trend: Option<FillTrend>,
    pub alert: bool,
    /// The daily samples the trend was computed from.
    pub samples: usize,
}

/// The fill of every watched tier from the nodes' daily `quota_usage` (the midnight hour of the
/// last 35 days), the pool's empty slots left out.
pub(crate) async fn fills<H: HttpPost>(
    svc: &Service<H>,
    ladder: &Ladder,
    slots: &BTreeMap<String, u64>,
    now: i64,
) -> Result<Vec<FillReport>, HranaError> {
    let since = now - (prices::TREND_DAYS.to_i64() + 5) * 86_400;
    // the window is the control database's receipt of the sample (a node whose clock is hours off
    // would show a stale or future one); the sample is still the node's midnight hour, which is
    // how a daily one is told from the others (X-DELTA-SCHEMA-MONEY2-22)
    let rows = rows_or_empty(
        &svc.dbs.ctl,
        &format!("select at, quota_bytes, sum(buckets) as buckets, sum(stored_bytes) as stored from quota_usage where {} > ? and at % 86400 = 0 group by at, quota_bytes order by at", azlin_proto::watcher::SEEN_AT),
        args![since],
    )
    .await?;
    let mut out = Vec::new();
    for t in ladder.tiers.iter().filter(|t| t.watch_fill) {
        let ready = slots.get(&t.id).copied().unwrap_or(0);
        let quota = u64::try_from(t.quota_bytes).unwrap_or(0);
        let samples: Vec<FillSample> = rows
            .iter()
            .filter(|r| r.i64("quota_bytes") == t.quota_bytes)
            .filter_map(|r| {
                let sold = u64::try_from(r.i64("buckets")).ok()?.checked_sub(ready)?;
                (sold > 0).then(|| FillSample {
                    at: r.i64("at"),
                    stored_bytes: u64::try_from(r.i64("stored")).unwrap_or(0),
                    quota_bytes: sold.saturating_mul(quota),
                })
            })
            .collect();
        let trend = prices::fill_trend(&samples, now);
        out.push(FillReport {
            tier: t.id.clone(),
            alert: trend.is_some_and(|tr| prices::fill_alert(ladder, &tr)),
            trend,
            samples: samples.len(),
        });
    }
    Ok(out)
}

/// The tick's look at prices and capacity: a fresh view and sold quota, the gate, the fill of the
/// watched tiers (every [`FILL_EVERY_SECS`]), written to `capacity_status`; what did not verify,
/// a missing ladder or issuer key and a failed read come back as problems for the error events.
pub async fn report<H: HttpPost>(svc: &Service<H>, now: i64) -> Vec<Problem> {
    let cached = svc
        .state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .prices
        .clone();
    let view = refresh(svc, now, cached).await;
    let mut problems: Vec<Problem> = view
        .problems
        .iter()
        .map(|m| Problem::new(EVENT_PRICES, m.clone()))
        .collect();
    let Some(ladder) = view.active(now) else {
        if !view.dev {
            problems.push(Problem::new(
                EVENT_PRICES,
                "no signed price ladder is active: nothing is sold (`azctl prices apply`)".into(),
            ));
        }
        return problems;
    };
    let sold = match sold_now(svc).await {
        Ok((s, _)) => s,
        Err(e) => {
            problems.push(Problem::new(EVENT_PRICES, format!("sold quota: {e}")));
            view.sold.clone()
        }
    };
    let gate = sellable(svc, &view, &ladder, &sold, now);
    let missing = missing_issuer_keys(
        &svc.config(),
        ladder.tiers.iter().map(|t| t.id.as_str()),
        now,
    );
    if !missing.is_empty() {
        let year = svc.config().issuer_year(now);
        problems.push(Problem::new(
            EVENT_PRICES,
            format!(
                "no issuer key for {missing:?} in {year}: those tiers are not sold (`azctl token keys --year {year}`, `azctl secrets push token-server`)"
            ),
        ));
    }
    let due = {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        now.saturating_sub(st.last_fill_at) >= FILL_EVERY_SECS.to_i64()
    };
    if due {
        match fills(svc, &ladder, &view.slots, now).await {
            Ok(f) => {
                let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
                st.last_fill_at = now;
                st.fills = f;
            }
            Err(e) => problems.push(Problem::new(EVENT_PRICES, format!("fill: {e}"))),
        }
    }
    let fills = svc
        .state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .fills
        .clone();
    let capacity = view.capacity();
    let tiers: Vec<Value> = ladder
        .tiers
        .iter()
        .map(|t| {
            let s = sold.tiers.get(&t.id).cloned().unwrap_or_default();
            json!({
                "id": t.id,
                "quota_bytes": t.quota_bytes,
                "state": gate.state(&t.id),
                "sold_drives": s.drives,
                "sold_bytes": s.quota_bytes,
                "watch_fill": t.watch_fill,
            })
        })
        .collect();
    let closed = gate
        .tiers
        .values()
        .filter(|s| matches!(s, TierState::Closed(_)))
        .count();
    let fill_alert = fills.iter().any(|f| f.alert);
    let body = json!({
        "at": now,
        "ladder_version": ladder.version,
        "stage": capacity.as_ref().map(|c| c.stage.clone()),
        "map_epoch": capacity.as_ref().map(|c| c.epoch),
        "usable_bytes": capacity.as_ref().map(|c| c.usable_bytes),
        "limit_bytes": gate.limit_bytes,
        "sold_bytes": gate.sold_bytes,
        "free_bytes": gate.free_bytes,
        "used_permille": gate.used_permille,
        "growth_alert": gate.growth_alert,
        "growth_alert_permille": ladder.growth_alert_permille,
        "fill_alert_permille": ladder.fill_alert_permille,
        "tiers": tiers,
        "fills": fills,
        "refused_rows": view.refused,
        "map_refused": view.map_refused,
        "missing_issuer_keys": missing,
        "trusted": view.trusted,
        "dev": view.dev,
    });
    let stmts = [
        Stmt::new(crate::schema_table("capacity_status"), vec![]),
        Stmt::new(
            "insert or replace into capacity_status(id, at, body, growth, fill, closed) values(1, ?, ?, ?, ?, ?)",
            args![
                now,
                body.to_string(),
                gate.growth_alert,
                fill_alert,
                i64::try_from(closed).unwrap_or(i64::MAX)
            ],
        ),
    ];
    if let Err(e) = svc.dbs.ctl.execute_many(&stmts).await {
        problems.push(Problem::new(
            EVENT_PRICES,
            format!("capacity_status not written: {e}"),
        ));
    }
    problems
}

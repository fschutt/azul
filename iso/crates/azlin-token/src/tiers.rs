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
//! - **The signature goes with the prices:** the answer carries the rows as the operator signed them
//!   ([`azlin_priceview`]), so an app checks each price itself, and **`GET /v1/operator`** ([`operator_card`]) hands out
//!   the card an app knows the operator by.
//! - **[`report`]** (the tick): the gate, the growth alert, the fill of the watched tiers and what
//!   did not verify, written to `capacity_status` for AzCtl and the watcher.
//! - A dev server (loopback only) without a signed ladder sells the `default` seed, and without
//!   a signed map it sells without a capacity limit.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Rows, Stmt};
use azlin_proto::ladder::{self, GB};
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::names::{ClusterName, RootId};
use azlin_proto::placement::prices::SignedList;
use azlin_proto::placement::rows;
use azlin_proto::placement::sign::{
    self as mapsign, Issuer, KeyRow, MapMemory, MapRefusal, MapRow, MapTrust, Refusal,
};
use azlin_proto::prices::{
    self, Book, Capacity, Closed, FillSample, FillTrend, Gate, Ladder, LadderTier, RowRefusal,
    SignedRow, Sold, SoldTier, TierState,
};
use azlin_proto::units::{UnixSecs, WorkerClock};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};

use azlin_contract::{Legal, RetentionAddon, TiersAnswer, LOCK_AFTER_SECS};

use crate::tax_settings::{self, Reading};
use crate::{log_err, Config, Problem, Response, Service};

/// How long a price view is used before it is read again.
pub const VIEW_REFRESH_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);
/// After a failed read, the next try waits this long (the last good view serves meanwhile).
pub const RETRY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);
/// The fill of the watched tiers is read this often (it reads 35 days of daily samples).
pub const FILL_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
/// The `node_events` kind of a price or capacity problem of the token server.
pub const EVENT_PRICES: &str = "token_prices";

/// The key of `tax_settings` - the operator's choices the token server reads - that holds the operator's card.
pub const OPERATOR_CARD_KEY: &str = "operator_card";
/// The longest card an app reads.
pub const MAX_OPERATOR_CARD: usize = 32 * 1024;

/// Whose map key counts here: the setting `MAP_ROOT`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MapRoot {
    /// Not set. On a production server nothing verifies then, so nothing is sold; a dev server believes the root key that the first
    /// row of `map_keys` for its cluster names.
    #[default]
    NotNamed,
    /// The name of the root key, as `[map] root` of node.toml: the map keys that this key vouches for sign the prices and the map.
    Named(RootId),
    /// Something is set, and it is no name of a root key: nothing counts, on a dev server neither.
    Unreadable,
}

impl MapRoot {
    #[must_use]
    pub fn read(text: &str) -> MapRoot {
        match text.trim() {
            "" => MapRoot::NotNamed,
            name => RootId::parse(name).map_or(MapRoot::Unreadable, MapRoot::Named),
        }
    }

    /// The root key to believe, about the map keys of `cluster` alone, given the rows of `map_keys`. None as well when `cluster` is no
    /// name that a cluster can have.
    fn believed(self, dev: bool, cluster: &str, rows: &[KeyRow]) -> Option<Issuer> {
        let cluster = ClusterName::parse(cluster).ok()?;
        match self {
            MapRoot::Named(root) => Some(Issuer { root, cluster }),
            MapRoot::NotNamed if dev => {
                let mut claimed = rows.iter().filter_map(KeyRow::claimed_issuer);
                claimed.find(|issuer| issuer.cluster == cluster)
            }
            MapRoot::NotNamed | MapRoot::Unreadable => None,
        }
    }
}

/// What the server is told about prices besides the database: the operator's root key and the
/// cluster whose signed map sizes the gate.
#[derive(Debug, Clone, Default)]
pub struct PriceConfig {
    pub map_root: MapRoot,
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
    /// The signed rows of the versions in `book`: what an app checks the prices with.
    pub signed: BTreeMap<u64, SignedList>,
    /// The rows of the map keys that count here: with them an app sees that the root key vouches for the one that signed.
    pub keys: Vec<KeyRow>,
    /// The rows that `book` was read from. When rows are deleted, these are read once more, by the keys that count by then.
    pub rows: PriceRows,
    /// The operator's card (`azctl operator-card`), as it was stored; none: this server has no
    /// other operator's customers to introduce itself to.
    pub operator_card: Option<String>,
}

/// The rows of the price lists and of their changes, as the database gave them out.
#[derive(Debug, Clone, Default)]
pub struct PriceRows {
    ladders: Vec<SignedRow>,
    changes: Vec<SignedRow>,
}

/// The highest version of the price list that this server took, for each root key with its cluster and each generation of the map keys.
///
/// When the control database suddenly ends with a lower version, rows were deleted, or a backup was restored; then the server goes on with
/// what it has read before. The marks lie in the other database as well ([`marks`]), so a server that was started after the restore knows
/// that list 7 is not the last one, and sells nothing by it. But a version counts here only as long as its key: somebody who stole map key 0 signed list 900 with it, the
/// operator replaced the key and left list 900 out. A day later key 0 has ended, and list 8 of the operator is the newest one again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListMarks(BTreeMap<(Issuer, u32), u64>);

impl ListMarks {
    /// The highest version under a key that signs at `now`; 0 when there is none.
    fn taken(&self, trust: &MapTrust, now: UnixSecs<WorkerClock>) -> u64 {
        let counts =
            |of: &Issuer, gen: u32| trust.issuer() == Some(of) && trust.accepts(gen, now.get());
        let taken = self.0.iter().filter(|((of, gen), _)| counts(of, *gen));
        taken.map(|(_, version)| *version).max().unwrap_or(0)
    }

    fn keep(&mut self, issuer: Issuer, key_gen: u32, version: u64) {
        let highest = self.0.entry((issuer, key_gen)).or_default();
        *highest = version.max(*highest);
    }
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
    db: &Client<H>,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
) -> Result<Rows, HranaError> {
    db.query(sql, args).await
}

/// The live drives per tier and their quota (pool drives included: they are counted out by
/// their slots).
const DRIVES_SQL: &str = "select tier, count(*) as n, sum(quota_bytes) as q from drives where status in ('pool', 'active', 'read_only') and deleted_at is null group by tier";
/// The pool's ready slots per tier: drives made ahead and sold to nobody yet.
const SLOTS_SQL: &str = "select tier, count(*) as n from drive_pool group by tier";
/// The accounts of a storage per plan, those whose period ended after the day that is asked for and those that have no end.
const ACCOUNTS_SQL: &str = "select tier, count(*) as n from paid_accounts where tier is not null and (period_until is null or period_until > ?) group by tier";

/// The rows that say what is sold.
pub(crate) struct SoldRows {
    /// The answer to [`DRIVES_SQL`].
    pub drives: Rows,
    /// The answer to [`SLOTS_SQL`].
    pub pool: Rows,
    /// The answer to [`ACCOUNTS_SQL`].
    pub accounts: Rows,
}

/// The quota sold, and the ready slots per tier. A tier has sold its live drives without the ready slots, and its accounts. An account
/// takes the whole size of its plan, however little is in it: somebody with 1 TB may fill it tomorrow.
pub(crate) fn sold_from(rows: &SoldRows) -> (Sold, BTreeMap<String, u64>) {
    let count = |v: i64| u64::try_from(v).unwrap_or(0);
    let size = |tier: &str| ladder::parse_size(tier).map_or(0, |gb| u64::from(gb) * GB);
    let slots: BTreeMap<String, u64> = rows
        .pool
        .iter()
        .map(|r| (prices::normalize_id(&r.str("tier")), count(r.i64("n"))))
        .collect();
    let mut sold = Sold::default();
    for r in rows.drives.iter() {
        let tier = prices::normalize_id(&r.str("tier"));
        let ready = slots.get(&tier).copied().unwrap_or(0);
        let of_ready = ready.saturating_mul(size(&tier));
        let t = SoldTier {
            drives: count(r.i64("n")).saturating_sub(ready),
            quota_bytes: count(r.i64("q")).saturating_sub(of_ready),
        };
        sold.tiers.insert(tier, t);
    }
    for r in rows.accounts.iter() {
        let tier = prices::normalize_id(&r.str("tier"));
        let (accounts, each) = (count(r.i64("n")), size(&tier));
        let t = sold.tiers.entry(tier).or_default();
        t.drives = t.drives.saturating_add(accounts);
        t.quota_bytes = t.quota_bytes.saturating_add(accounts.saturating_mul(each));
    }
    (sold, slots)
}

/// The quota sold at `now` ([`sold_from`]), from the database that has the drives and the accounts.
///
/// An account counts until it is locked, [`LOCK_AFTER_SECS`] after the end of its period: its files stay on the servers until then,
/// and its owner can pay and write again. *Example:* a period ended on 1 January. On 1 February the account is read-only and still
/// takes its 1 TB of the cluster.
///
/// # Errors
/// The database does not answer, or it has no such table.
pub async fn sold_in<H: HttpPost>(
    db: &Client<H>,
    now: i64,
) -> Result<(Sold, BTreeMap<String, u64>), HranaError> {
    let locked = now.saturating_sub(LOCK_AFTER_SECS).div_euclid(86_400);
    let rows = SoldRows {
        drives: rows_or_empty(db, DRIVES_SQL, vec![]).await?,
        pool: rows_or_empty(db, SLOTS_SQL, vec![]).await?,
        accounts: rows_or_empty(db, ACCOUNTS_SQL, args![locked]).await?,
    };
    Ok(sold_from(&rows))
}

/// How far this server has come with the maps and the map keys. It is kept in `biz`, because the maps and the keys come from `ctl`: a
/// restored `ctl` that ends with map 5 does not bring map 5 back once map 7 was taken, and whoever deletes the row of map key 2 there
/// does not make key 1 count again, also not after a restart. The sale waits until azctl has put back what is missing.
///
/// The names have the root key and the cluster in them: with another root or in another cluster it counts from the beginning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Marks {
    /// The highest number of a map that was taken; 0 before the first.
    epoch: u64,
    /// The highest generation of a map key that was believed.
    key_gen: u32,
    /// The highest version of a price list that was taken, by the generation of the map key that signed it.
    lists: BTreeMap<u32, u64>,
}

fn epoch_mark(of: &Issuer) -> String {
    format!("map_epoch:{}:{}", of.root, of.cluster)
}

fn key_mark(of: &Issuer) -> String {
    format!("map_key_gen:{}:{}", of.root, of.cluster)
}

/// The start of the names of the marks for the price lists; the generation of the map key follows.
fn list_marks(of: &Issuer) -> String {
    format!("price_list:{}:{}:", of.root, of.cluster)
}

async fn marks<H: HttpPost>(svc: &Service<H>, issuer: &Issuer) -> Result<Marks, HranaError> {
    let (epoch, key_gen, lists) = (epoch_mark(issuer), key_mark(issuer), list_marks(issuer));
    let sql = "select name, value from credit_marks where name in (?, ?) or name like ?";
    let named = args![epoch.clone(), key_gen.clone(), format!("{lists}%")];
    let rows = rows_or_empty(&svc.dbs.biz, sql, named).await?;
    let mark = |name: &str| {
        let row = rows.iter().find(|r| r.str("name") == name);
        row.map_or(0, |r| r.i64("value"))
    };
    Ok(Marks {
        epoch: u64::try_from(mark(&epoch)).unwrap_or(0),
        key_gen: u32::try_from(mark(&key_gen)).unwrap_or(0),
        lists: rows
            .iter()
            .filter_map(|r| {
                let gen = r.str("name").strip_prefix(&lists)?.parse().ok()?;
                Some((gen, u64::try_from(r.i64("value")).ok()?))
            })
            .collect(),
    })
}

/// Keeps the highest version of the lists in `signed` for each map key that signed them, where it is higher than what `known` says.
async fn keep_lists<H: HttpPost>(
    svc: &Service<H>,
    issuer: &Issuer,
    known: &Marks,
    signed: &BTreeMap<u64, SignedList>,
) -> Result<(), HranaError> {
    // by version, so the last one of a key is its highest
    let highest: BTreeMap<u32, u64> = signed.iter().map(|(v, row)| (row.key_gen, *v)).collect();
    for (gen, version) in highest {
        if known.lists.get(&gen).is_none_or(|kept| *kept < version) {
            keep_mark(svc, format!("{}{gen}", list_marks(issuer)), version).await?;
        }
    }
    Ok(())
}

/// Keeps `value` for [`marks`]. Two servers may write at the same time, so the number only rises.
async fn keep_mark<H: HttpPost>(
    svc: &Service<H>,
    name: String,
    value: u64,
) -> Result<(), HranaError> {
    let sql = "insert into credit_marks(name, value) values(?, ?) on conflict(name) do update set value = max(credit_marks.value, excluded.value)";
    let value = i64::try_from(value).unwrap_or(i64::MAX);
    svc.dbs
        .biz
        .execute(sql, args![name, value])
        .await
        .map(|_| ())
}

/// The most pages of maps in one look.
const MAP_PAGES: usize = 4;

/// The rows among which the newest map of `cluster` is: the newest page, and older ones as long as no row can be a map.
///
/// *Example:* somebody has a token for the control database and writes 16 rows with higher numbers than the newest map. No row has
/// a good signature. Whoever reads one page sees only these, takes no map, and sells nothing from then on.
///
/// He can write more rows than anybody wants to read. So the last page begins with `known`, the highest number that was taken
/// before: that map goes on counting, and the refused rows are in the problems of the view.
async fn newest_maps<H: HttpPost>(
    svc: &Service<H>,
    cluster: &str,
    trust: &MapTrust,
    held: Option<&MapMemory>,
    known: u64,
    now: i64,
) -> Result<Vec<MapRow>, HranaError> {
    let body_most = i64::try_from(mapsign::MAX_BODY).unwrap_or(i64::MAX);
    let known = i64::try_from(known).unwrap_or(i64::MAX);
    let (mut all, mut top) = (Vec::new(), rows::FROM_THE_TOP);
    for left in (0..MAP_PAGES).rev() {
        let asked = args![body_most, cluster, rows::POLL_BUDGET.to_i64(), top];
        let page = rows_or_empty(&svc.dbs.ctl, &rows::maps_sql(), asked).await?;
        let page: Vec<MapRow> = page.iter().map(rows::map_row).collect();
        let is_there = page
            .iter()
            .any(|row| mapsign::may_be_newest(trust, held, row, now).is_ok());
        let lowest = page.iter().map(|row| row.epoch).min().unwrap_or(0);
        all.extend(page);
        let below = i64::try_from(lowest).unwrap_or(i64::MAX).saturating_sub(1);
        if is_there || below < 1 {
            break;
        }
        top = if left == 1 && (1..below).contains(&known) {
            known
        } else {
            below
        };
    }
    Ok(all)
}

/// Reads and verifies everything the view holds.
async fn load<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<PriceView, HranaError> {
    let cfg = svc.config();
    let pc = svc.prices.clone();
    let cluster = pc.cluster().to_string();
    let max = i64::try_from(prices::MAX_ROWS).unwrap_or(256);
    // the card before the lists: after a rotation of the map key the lists are signed first, so a new card never comes with old lists
    let settings = rows_or_empty(&svc.dbs.biz, tax_settings::ALL_SQL, args![]).await?;
    let ladders = rows_or_empty(
        &svc.dbs.ctl,
        "select version, body, hash, key_gen, sig, created_at from price_ladders order by version desc limit ?",
        args![max],
    )
    .await?;
    let changes = rows_or_empty(
        &svc.dbs.ctl,
        "select id as version, body, hash, key_gen, sig, created_at from price_changes order by id desc limit ?",
        args![max],
    )
    .await?;
    let keys = rows_or_empty(
        &svc.dbs.ctl,
        "select * from map_keys order by gen limit 64",
        vec![],
    )
    .await?;
    let (sold, slots) = sold_in(&svc.dbs.accounts, now).await?;
    let mut problems = Vec::new();
    // a permission counts only in a set that is all there and the operator's
    let s3_permitted: BTreeSet<String> = match svc.tax_trust(now).await {
        Ok(trust) => match tax_settings::of_rows(&settings, &trust) {
            Reading::Known(settings) => settings.s3_permitted().collect(),
            Reading::NotThere => BTreeSet::new(),
            Reading::NotOurs => {
                problems.push("the tax settings do not carry the operator's seal".to_string());
                BTreeSet::new()
            }
        },
        Err(e) => {
            problems.push(format!("the tax settings: {}", crate::error_code(&e)));
            BTreeSet::new()
        }
    };

    let operator_card = settings
        .iter()
        .find(|r| r.str("key") == OPERATOR_CARD_KEY)
        .map(|r| r.str("value"))
        .filter(|card| !card.is_empty() && card.len() <= MAX_OPERATOR_CARD);

    let key_rows: Vec<KeyRow> = keys.iter().filter_map(rows::key_row).collect();
    let issuer = pc.map_root.believed(cfg.dev, &cluster, &key_rows);
    let marks = match &issuer {
        Some(issuer) => marks(svc, issuer).await?,
        None => Marks::default(),
    };
    let held = {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        st.map_key_rows.clone()
    };
    let listed = mapsign::key_trust(issuer.as_ref(), &[], &key_rows).newest();
    let mut trust = mapsign::key_trust(issuer.as_ref(), &held, &key_rows);
    let newest_key = trust.newest().unwrap_or(0);
    let highest = marks.key_gen.max(newest_key);
    if listed.unwrap_or(0) < highest {
        problems.push(format!(
            "map key generation {highest} was taken before, and the control database has none after generation {}: rows were deleted from map_keys, or a backup was restored. `azctl map key init`, on the computer with the map key, puts the row back",
            listed.unwrap_or(0)
        ));
    }
    // a server that was started after the row had gone does not know the key itself, only that there was one
    let key_missing = newest_key < marks.key_gen;
    if key_missing {
        problems.push("no price ladder and no map counts until then, nothing is sold".to_string());
        trust = MapTrust::default();
    }
    if let Some(issuer) = issuer.as_ref().filter(|_| newest_key > marks.key_gen) {
        // kept before the key counts: were it not kept, a restart could go back behind it
        keep_mark(svc, key_mark(issuer), u64::from(newest_key)).await?;
    }
    let trusted = !trust.trusted().is_empty();
    match pc.map_root {
        MapRoot::Unreadable => problems.push(
            "MAP_ROOT is no name of a root key (`azctl map key show` prints it): no price ladder and no map counts, nothing is sold"
                .to_string(),
        ),
        MapRoot::NotNamed | MapRoot::Named(_) if !trusted && !key_missing && !cfg.dev => problems.push(
            "no operator key is trusted (MAP_ROOT): no price ladder and no map counts, nothing is sold"
                .to_string(),
        ),
        MapRoot::NotNamed | MapRoot::Named(_) => {}
    }
    let mut read = PriceRows {
        ladders: ladders.iter().map(rows::price_row).collect(),
        changes: changes.iter().map(rows::price_row).collect(),
    };
    let (mut book, refused) = prices::Book::from_rows(&trust, &read.ladders, &read.changes, now);
    for r in &refused {
        problems.push(format!("{} row {} refused: {}", r.table, r.id, r.refusal));
    }
    if let Some(issuer) = trust.issuer() {
        // kept before anything is sold by them, like the number of the map below
        let signed = azlin_priceview::signed_rows(&book, &read.ladders);
        keep_lists(svc, issuer, &marks, &signed).await?;
    }
    let held = {
        let st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        st.map_memory.clone()
    };
    let map_rows = newest_maps(svc, &cluster, &trust, held.as_ref(), marks.epoch, now).await?;
    let mut outcome = mapsign::accept(&trust, held.as_ref(), &cluster, &map_rows, now);
    if let Some((row, _)) = outcome.take.take_if(|(_, map)| map.epoch < marks.epoch) {
        outcome.refused.push(MapRefusal {
            epoch: row.epoch,
            refusal: Refusal::Older { held: marks.epoch },
        });
    }
    let higher = outcome.take.as_ref().map(|(_, map)| map.epoch);
    if let (Some(issuer), Some(epoch)) = (&issuer, higher.filter(|epoch| *epoch > marks.epoch)) {
        // kept before the map counts, for the same reason
        keep_mark(svc, epoch_mark(issuer), epoch).await?;
    }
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
    let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
    // another read may have taken a newer map meanwhile
    let newer = |m: &ClusterMap| st.map_memory.as_ref().is_none_or(|h| h.epoch <= m.epoch);
    if let Some((row, map)) = outcome.take.filter(|(_, map)| newer(map)) {
        st.map_memory = Some(MapMemory {
            dispute: outcome.dispute,
            ..MapMemory::of(&row, &map)
        });
        st.capacity = Some(prices::capacity_of(&map));
    } else if let (Some(held), Some(dispute)) = (st.map_memory.as_mut(), outcome.dispute) {
        // two valid maps with one number: the one that was read before stays until the root key has said which one counts
        held.dispute = Some(dispute);
    }
    if trusted {
        st.map_key_rows = trust.rows().to_vec();
    }
    // a lower newest version than one taken before: rows were deleted; keep what was taken
    if let Some(issuer) = trust.issuer() {
        for (gen, version) in &marks.lists {
            st.ladder_marks.keep(*issuer, *gen, *version);
        }
    }
    let top = book.newest().map_or(0, |l| l.version);
    let taken = st.ladder_marks.taken(&trust, UnixSecs::new(now));
    if top < taken {
        let missing = format!(
            "the newest signed price ladder is version {top}, but version {taken} was taken before: rows were deleted, or a backup was restored"
        );
        if let Some(prev) = &st.prices {
            problems.push(format!("{missing}; the rows read before stay"));
            read = prev.rows.clone();
            // by the keys of now: what a replaced key signed ends with it, also here
            (book, _) = prices::Book::from_rows(&trust, &read.ladders, &read.changes, now);
        } else {
            // this server was started after that and never saw the later list, so it cannot know today's prices
            problems.push(format!(
                "{missing}. Nothing is sold until `azctl prices apply` has signed the prices of today again"
            ));
            (book, read) = (Book::default(), PriceRows::default());
        }
    }
    let signed = azlin_priceview::signed_rows(&book, &read.ladders);
    if let Some(issuer) = trust.issuer() {
        for (version, row) in &signed {
            st.ladder_marks.keep(*issuer, row.key_gen, *version);
        }
    }
    Ok(PriceView {
        fetched_at: now,
        book,
        refused,
        capacity: st.capacity.clone(),
        map: st.map_memory.clone(),
        map_refused,
        trusted,
        sold,
        slots,
        dev: cfg.dev,
        problems,
        s3_permitted,
        signed,
        keys: trust.rows().to_vec(),
        rows: read,
        operator_card,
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

/// The buyer's consent to a start before the fourteen days are over (docs/PRICES.md §11.5). A drive is a service: the right to
/// withdraw stays for the fourteen days, and the used days are paid for (§ 356 (4), § 357a (2) BGB in the wording since
/// 2022). A lawyer reads both texts before the first sale.
const CONSENT_DE: &str = "Ich verlange ausdrücklich, dass Azlin vor Ende der Widerrufsfrist mit der Leistung beginnt. Mir ist bekannt, dass ich bei einem Widerruf Wertersatz für die bis dahin erbrachte Leistung zahle und dass mein Widerrufsrecht mit vollständiger Vertragserfüllung erlischt.";
const CONSENT_EN: &str = "I expressly ask Azlin to start the service before the withdrawal period ends. I know that if I withdraw I pay for the service provided until then, and that my right to withdraw ends once the contract is fully performed.";

/// The legal texts the order screen shows, in the contract's words.
fn legal_wire() -> Legal {
    Legal {
        withdrawal_consent: Some(String::from(CONSENT_EN)),
        withdrawal_consent_by_language: [("de", CONSENT_DE), ("en", CONSENT_EN)]
            .map(|(language, text)| (language.to_string(), text.to_string()))
            .into(),
        sepa_prenotification: Some(String::from("The amount will be debited from your account on the 1st of each month; the first debit follows the free month.")),
        small_amount_invoice: true,
    }
}

/// The legal texts the order screen shows (`GET /v1/tiers`, `GET /v1/checkout/options`).
pub fn legal() -> serde_json::Value {
    serde_json::to_value(legal_wire()).unwrap_or_else(|_| json!({}))
}

/// `GET /v1/operator`: the operator's card, for a customer who follows the operator's link or QR code. The app takes it only
/// when its signature is right and it is the operator the link names, so this server is trusted with nothing: it stores a
/// text. 404 `no_operator_card` on a server without one.
pub async fn operator_card<H: HttpPost>(
    svc: &Service<H>,
    now: UnixSecs<WorkerClock>,
) -> Result<Response, Response> {
    let view = view(svc, now.get()).await;
    let card = view
        .operator_card
        .as_deref()
        .and_then(|card| serde_json::from_str::<Value>(card).ok())
        .filter(Value::is_object);
    match card {
        Some(card) => Ok(Response::json(200, card)),
        None => Err(Response::json(
            404,
            json!({ "error": "no_operator_card", "message": "this server has no operator card" }),
        )),
    }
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
        crate::tax::refuse_country(&svc.dbs.biz, &svc.tax_trust(now).await?, c).await?;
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
    let mut problems = Vec::new();
    let (scheduled_changes, coming) =
        azlin_priceview::scheduled_changes(&view.book, &view.signed, now, &mut problems);
    let mut out = TiersAnswer {
        tiers: Vec::new(),
        unavailable: Vec::new(),
        unavailable_reason: None,
        methods: azlin_priceview::all_methods(cash)
            .into_iter()
            .map(String::from)
            .collect(),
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
        scheduled_changes,
        ladder: None,
        signed: None,
    };
    let Some(ladder) = view.active(now) else {
        out.unavailable_reason = Some(String::from("no_price_ladder"));
        return Ok(Response::answer(200, &out));
    };
    let gate = sellable(svc, &view, &ladder, &view.sold, now);
    (out.tiers, out.unavailable) =
        azlin_priceview::offers(&ladder, &gate, wanted.as_deref(), cash, &mut problems);
    out.ladder = azlin_priceview::ladder_ref(&ladder);
    match azlin_priceview::signed_prices(&ladder, coming, &view.signed, &view.keys)
        .map(|prices| prices.to_bytes())
    {
        Some(Ok(bytes)) => out.signed = Some(STANDARD.encode(bytes)),
        Some(Err(why)) => problems.push(format!("no app can check the prices: {why}")),
        None => {}
    }
    for problem in problems {
        log_err(&format!("prices: {problem}"));
    }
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
    let sold = match sold_in(&svc.dbs.accounts, now).await {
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

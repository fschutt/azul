//! `azctl prices`: the price ladders from the operator's side.
//!
//! The token server sells only from ladders the operator's map key signed (`price_ladders`, see
//! `azlin_proto::prices`), and only fixed tiers. Here the operator:
//! - computes a ladder with the ladder function (`azlin_proto::ladder`) against the signed
//!   competitor table and sees every size, the margins at 30 / 50 / 70 / 100 % fill per stage,
//!   the worst case with the server sold out, a what-if scenario and the charts (`compute`);
//! - keeps ladders as drafts (`price_drafts`: seeded, computed, or written by hand);
//! - plans a draft against the active version (the version it gets, what changes for new
//!   customers, the capacity, the issuer keys a new tier needs) and applies it: signed with the
//!   key from the keychain, sold to new customers from its start;
//! - schedules a change for the customers of an older version, never with less notice than the
//!   law needs (`azlin_proto::prices::NOTICE_DAYS`);
//! - writes the offline comparison report (`report`);
//! - keeps the exchange rates a signed version freezes its other currencies with (`rates`): the
//!   converter's built-in ECB rates unless the operator stored newer ones, refreshed from the ECB
//!   only when asked (`prices rates --ecb`), never by itself.
//!
//! Every change is planned first (`--dry-run`) and asks before it runs, as the rest of azctl.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use azlin_proto::args;
use azlin_proto::ladder::{self, Competitors, LadderParams, Margin, Period, Price, Share};
use azlin_proto::placement::sign::MapKey;
use azlin_proto::prices::{
    self, Book, Capacity, Gate, Ladder, LadderTier, PriceChange, RowRefusal, SignedRow, Sold,
    TierPrice, TierState,
};
use azul_pay_methods::currency::{parse_rate, CurrencyConverter, MICRO};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use azinit::util::now;

use super::config::CtlConfig;
use super::control::Ctl;
use super::map;
use super::out::{self, Action};
pub use super::prices_charts::Chart;
use super::signed_lists::ListKind;
use super::target::{Target, TargetKind, Targets};

/// The fills the margins are shown at, permille of the quota used.
pub const FILLS: [u32; 4] = [300, 500, 700, 1000];

// ---- reading the signed rows ------------------------------------------------------------------

/// A signed row as Turso lists it; `id` names its key column (`version` or `id`).
pub(super) fn signed_row(r: &azlin_proto::hrana::Row, id: &str) -> SignedRow {
    SignedRow {
        version: u64::try_from(r.i64(id)).unwrap_or(0),
        body: r.str("body"),
        hash: r.str("hash"),
        key_gen: r.opt_i64("key_gen").and_then(|g| u32::try_from(g).ok()),
        sig: r.opt_str("sig"),
        created_at: r.i64("created_at"),
    }
}

/// Rows of `sql`. A database that lacks the table (or a column of it) refuses and names the way
/// out (`azctl schema apply`): it is no "nothing signed", no "nothing sold", no "no rates" (X-AR3-N6,
/// class A: every read here feeds a price - the book, the quota sold, the competitors, the stored
/// rates, the keys served - and a price decided over a database that is not whole is a wrong
/// price). Every table read here is control.sql's.
pub(super) async fn price_rows(
    ctl: &Ctl,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
) -> anyhow::Result<azlin_proto::hrana::Rows> {
    ctl.client
        .query(sql, args)
        .await
        .map_err(|e| super::schema::hint(e, "the price tables are missing"))
}

/// The signed ladders and price changes as the token server sees them, verified with the
/// operator's own key chain ([`map::own_trust`]), and the rows that did not verify.
///
/// The map key is asked for only when there is a row to check: in a new environment nobody has
/// signed a price and nobody has made the key yet (the first `prices apply` of the dev environment
/// makes it).
///
/// # Errors
/// The database did not answer or lacks a table, or there are rows and this computer has no key to
/// check them with (`not_configured`).
pub async fn book(ctl: &Ctl, env: &str) -> anyhow::Result<(Book, Vec<RowRefusal>)> {
    let max = i64::try_from(prices::MAX_ROWS).unwrap_or(256);
    let ladders = price_rows(
        ctl,
        "select version, body, hash, key_gen, sig, created_at from price_ladders order by version desc limit ?",
        args![max],
    )
    .await?;
    let changes = price_rows(
        ctl,
        "select id, body, hash, key_gen, sig, created_at from price_changes order by id desc limit ?",
        args![max],
    )
    .await?;
    let ladders: Vec<SignedRow> = ladders.iter().map(|r| signed_row(&r, "version")).collect();
    let changes: Vec<SignedRow> = changes.iter().map(|r| signed_row(&r, "id")).collect();
    if ladders.is_empty() && changes.is_empty() {
        return Ok((Book::default(), Vec::new()));
    }
    let trust = map::own_trust(ctl, env).await?;
    Ok(Book::from_rows(&trust, &ladders, &changes, now()))
}

/// The ladder new customers buy from now, if a signed one is active.
pub async fn active_ladder(ctl: &Ctl, env: &str) -> anyhow::Result<Option<Ladder>> {
    let (book, _) = book(ctl, env).await?;
    Ok(book.active(now()).cloned())
}

/// Tier ids ascending by size.
fn by_size(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut v: Vec<(u32, String)> = ids
        .into_iter()
        .map(|id| (ladder::parse_size(&id).unwrap_or(0), id))
        .collect();
    v.sort();
    v.dedup();
    v.into_iter().map(|(_, id)| id).collect()
}

/// The tiers issuer keys are needed for: every tier of every signed ladder, else (nothing signed
/// yet) every tier a seed names. Ascending by size. A book that could not be read is an error:
/// read as "nothing signed" it made keys for the seeds' tiers only, and a tier of a signed ladder
/// stayed without its key, unsold, until the watcher's "no issuer key" problem showed it
/// (REVIEW28 C6-13).
pub async fn ladder_tier_ids(ctl: &Ctl, env: &str) -> anyhow::Result<Vec<String>> {
    let (b, refused) = book(ctl, env).await?;
    let ids: BTreeSet<String> = b.tier_ids();
    if ids.is_empty() {
        // ladders that do not verify with this environment's key chain are not "nothing signed":
        // read so, the seeds' tiers got their keys and the tiers of those ladders none - the same
        // failure as an unreadable book (REVIEW28-delta MONEY-APPS-19). The token server refuses
        // the same rows and sells nothing of them, so which tiers they hold cannot be told here.
        let ladders: Vec<&RowRefusal> = refused
            .iter()
            .filter(|r| r.table == "price_ladders")
            .collect();
        if let Some(newest) = ladders.iter().max_by_key(|r| r.id) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{} signed price ladder row(s) do not verify with this environment's key chain (the newest, version {}: {}): the tiers they sell cannot be told, so no key is made for the seeds' tiers instead - check the operator key chain of {env}",
                    ladders.len(),
                    newest.id,
                    newest.refusal
                ),
            ));
        }
        return Ok(azlin_token::tiers::known_tier_ids());
    }
    Ok(by_size(ids))
}

/// The signed competitor tables, newest first, verified with the operator's key chain. As in
/// [`book`], a table without a row asks for no key.
pub async fn competitor_tables(
    ctl: &Ctl,
    env: &str,
) -> anyhow::Result<(Vec<Competitors>, Vec<RowRefusal>)> {
    let rows = price_rows(
        ctl,
        "select version, body, hash, key_gen, sig, created_at from competitor_tables order by version desc limit 32",
        vec![],
    )
    .await?;
    let (mut good, mut refused) = (Vec::new(), Vec::new());
    if rows.is_empty() {
        return Ok((good, refused));
    }
    let trust = map::own_trust(ctl, env).await?;
    for r in rows.iter().map(|r| signed_row(&r, "version")) {
        match prices::verify_competitors(&trust, &r, now()) {
            Ok(c) => good.push(c),
            Err(refusal) => refused.push(RowRefusal {
                table: "competitor_tables".into(),
                id: r.version,
                refusal,
            }),
        }
    }
    Ok((good, refused))
}

/// The quota sold now, as the token server counts it.
async fn sold(ctl: &Ctl) -> anyhow::Result<Sold> {
    let drives = price_rows(ctl, azlin_token::tiers::SOLD_SQL, vec![]).await?;
    let pool = price_rows(ctl, azlin_token::tiers::SLOTS_SQL, vec![]).await?;
    Ok(azlin_token::tiers::sold_from(&drives, &pool).0)
}

/// What the newest signed map of the cluster says about its room.
#[derive(Debug, Clone, PartialEq)]
pub enum MapCapacity {
    /// The usable capacity by that map.
    Known(Capacity),
    /// No map is published.
    NoMap,
    /// There may be a map: it could not be read, or this computer cannot check it. The reason.
    NotChecked(String),
}

/// The usable capacity of the newest signed map of the cluster.
async fn capacity(ctl: &Ctl, env: &str) -> MapCapacity {
    match map::published(ctl, env, map::DEFAULT_CLUSTER).await {
        Ok(Some((_, m))) => MapCapacity::Known(prices::capacity_of(&m)),
        Ok(None) => MapCapacity::NoMap,
        Err(why) => MapCapacity::NotChecked(format!("{why:#}")),
    }
}

/// The tiers whose issuer key for `year` the token server has served (`issuer_keys`).
///
/// # Errors
/// The table could not be read: that is not "no key is served", which every tier would look like.
async fn served_keys(ctl: &Ctl, year: i64) -> anyhow::Result<BTreeSet<String>> {
    let rows = price_rows(
        ctl,
        "select tier from issuer_keys where year = ?",
        args![year],
    )
    .await?;
    Ok(rows.iter().map(|r| r.str("tier")).collect())
}

fn this_year() -> i64 {
    azlin_proto::time::parts(now()).0
}

/// A time as the operator writes it: `now`, a day (`2026-11-01`, its start in UTC) or an
/// RFC 3339 time.
pub fn when(s: &str, now: i64) -> anyhow::Result<i64> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("now") {
        return Ok(now);
    }
    let full = if s.len() == 10 {
        format!("{s}T00:00:00Z")
    } else {
        s.to_string()
    };
    azlin_proto::time::parse_iso(&full).ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!("{s:?} is not a time: now, YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ"),
        )
    })
}

// ---- drafts -----------------------------------------------------------------------------------

/// A working copy of a ladder in `price_drafts`: never sold, never read by the token server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The ladder as it would be signed (version and start are set by `apply`).
    pub ladder: Ladder,
    /// The parameters the ladder function computed it with; none for a ladder written by hand.
    #[serde(default)]
    pub params: Option<LadderParams>,
    /// The signed competitor table it was computed against.
    #[serde(default)]
    pub competitors_version: Option<u64>,
}

/// One draft as `prices show` lists it.
#[derive(Debug, Clone, Serialize)]
pub struct DraftLine {
    pub name: String,
    pub tiers: usize,
    pub computed: bool,
    pub updated_at: i64,
    pub draft: Draft,
}

pub async fn drafts(ctl: &Ctl) -> anyhow::Result<Vec<DraftLine>> {
    let rows = price_rows(
        ctl,
        "select name, body, updated_at from price_drafts order by name",
        vec![],
    )
    .await?;
    let mut out = Vec::new();
    for r in rows.iter() {
        let Ok(draft) = serde_json::from_str::<Draft>(&r.str("body")) else {
            log::warn!("price_drafts: {} is not a draft; skipped", r.str("name"));
            continue;
        };
        out.push(DraftLine {
            name: r.str("name"),
            tiers: draft.ladder.tiers.len(),
            computed: draft.params.is_some(),
            updated_at: r.i64("updated_at"),
            draft,
        });
    }
    Ok(out)
}

pub async fn draft(ctl: &Ctl, name: &str) -> anyhow::Result<Draft> {
    let rows = price_rows(
        ctl,
        "select body from price_drafts where name = ?",
        args![name],
    )
    .await?;
    let body = rows.first().map(|r| r.str("body")).ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!("no draft {name:?} (`azctl prices draft list`)"),
        )
    })?;
    serde_json::from_str(&body)
        .map_err(|e| out::err(out::REFUSED, format!("draft {name:?} is not a draft: {e}")))
}

async fn save_draft(ctl: &Ctl, name: &str, d: &Draft) -> anyhow::Result<()> {
    let stmts = [
        azlin_proto::hrana::Stmt::new(azlin_token::schema_table("price_drafts"), vec![]),
        azlin_proto::hrana::Stmt::new(
            "insert or replace into price_drafts(name, body, updated_at) values(?, ?, ?)",
            args![name, serde_json::to_string(d)?, now()],
        ),
    ];
    ctl.client.execute_many(&stmts).await?;
    Ok(())
}

fn draft_name_ok(name: &str) -> anyhow::Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(out::err(
            out::REFUSED,
            "a draft's name is 1-32 of a-z, 0-9 and -",
        ))
    }
}

/// `prices draft seed`: the four seed drafts (`default` from the ladder function, `decided`,
/// `strict`, `competitive`); a draft of that name that exists is kept.
pub async fn draft_seed(ctl: &Ctl, dry_run: bool, yes: bool) -> anyhow::Result<Action> {
    let have: BTreeSet<String> = drafts(ctl).await?.into_iter().map(|d| d.name).collect();
    let mut a = Action::new("prices draft seed", dry_run, "the seed price drafts");
    let mut new = Vec::new();
    for l in prices::seeds() {
        if have.contains(&l.name) {
            a.steps
                .push(format!("keep the draft {} (it exists)", l.name));
            continue;
        }
        a.steps.push(format!(
            "add the draft {} ({} tiers)",
            l.name,
            l.tiers.len()
        ));
        new.push(l);
    }
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm("add the seed drafts?", yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let params = LadderParams::default();
    for l in &new {
        let computed = l.name == "default";
        let d = Draft {
            ladder: l.clone(),
            params: computed.then(|| params.clone()),
            competitors_version: computed.then_some(ladder::competitors_2026_10_14().version),
        };
        save_draft(ctl, &l.name, &d).await?;
    }
    let names: Vec<&str> = new.iter().map(|l| l.name.as_str()).collect();
    a.finish(json!({ "added": names }));
    Ok(a)
}

/// `prices draft set <name> --file <ladder.json>`: a ladder written by hand as a draft.
pub async fn draft_set(
    ctl: &Ctl,
    name: &str,
    file: &Path,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    draft_name_ok(name)?;
    let text = std::fs::read_to_string(file)?;
    let mut l: Ladder = serde_json::from_str(&text).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("{} is not a ladder: {e}", file.display()),
        )
    })?;
    l.version = 0;
    l.active_from = None;
    l.active_until = None;
    l.validate()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let mut a = Action::new(
        "prices draft set",
        dry_run,
        format!("the draft {name} from {}", file.display()),
    );
    a.steps
        .push(format!("store {} tiers as the draft {name}", l.tiers.len()));
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("store the draft {name}?"), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let d = Draft {
        ladder: l,
        params: None,
        competitors_version: None,
    };
    save_draft(ctl, name, &d).await?;
    a.finish(json!({ "name": name }));
    Ok(a)
}

pub async fn draft_delete(
    ctl: &Ctl,
    name: &str,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let mut a = Action::destructive(
        "prices draft delete",
        dry_run,
        format!("delete the draft {name}"),
        Targets::one(Target::new(
            TargetKind::Database,
            format!("the price draft {name} in the control database (signed versions stay)"),
        )),
    );
    a.steps
        .push(format!("delete the draft {name} (signed versions stay)"));
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("delete the draft {name}?"), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let n = ctl
        .client
        .execute("delete from price_drafts where name = ?", args![name])
        .await?;
    a.finish(json!({ "deleted": n }));
    Ok(a)
}

/// The ladder function's frozen tiers as a draft ladder named `name`.
pub fn ladder_from_prices(
    name: &str,
    rows: &[Price],
    p: &LadderParams,
    competitors_version: u64,
) -> Ladder {
    let tiers = rows
        .iter()
        .map(|r| {
            let mut prices = BTreeMap::new();
            prices.insert(
                p.currency.clone(),
                TierPrice {
                    month_cents: r.month_cents,
                    year_cents: r.year_cents,
                },
            );
            LadderTier {
                id: ladder::size_id(r.size_gb),
                quota_bytes: i64::from(r.size_gb) * ladder::GB as i64,
                prices,
                methods: Vec::new(),
                yearly_only: false,
                watch_fill: r.size_gb >= 1000,
            }
        })
        .collect();
    let undercut: Vec<String> = p
        .undercut
        .iter()
        .map(|u| format!("{} % to {}", u.permille / 10, ladder::size_id(u.up_to_gb)))
        .collect();
    Ladder {
        version: 0,
        name: name.to_string(),
        currency: p.currency.clone(),
        active_from: None,
        active_until: None,
        tiers,
        sell_limit_permille: 1000,
        growth_alert_permille: 700,
        fill_alert_permille: 500,
        rates: BTreeMap::new(),
        note: format!(
            "Computed by the ladder function: no loss at {} % fill, cost {} per stored TB, undercut {}, competitor table version {competitors_version}.",
            p.fill_floor_permille / 10,
            money(i64::from(p.cost_cents_per_tb_month)),
            if undercut.is_empty() { "none".to_string() } else { undercut.join(", ") }
        ),
    }
}

/// `prices draft compute <name>`: the ladder function's tiers stored as a draft.
#[allow(clippy::too_many_arguments)]
pub async fn draft_compute(
    ctl: &Ctl,
    env: &str,
    name: &str,
    params: Option<&Path>,
    flags: &ParamFlags,
    competitors: Option<u64>,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    draft_name_ok(name)?;
    let mut p = load_params(params)?;
    flags.apply(&mut p)?;
    let picked = pick_competitors(ctl, env, competitors).await?;
    let c = picked.table;
    let frozen = ladder::freeze(&p, &c).map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let l = ladder_from_prices(name, &frozen, &p, c.version);
    let mut a = Action::new(
        "prices draft compute",
        dry_run,
        format!("the draft {name} from the ladder function"),
    );
    for r in &frozen {
        a.steps.push(format!(
            "{}: {} a month, {} a year",
            ladder::size_id(r.size_gb),
            money(r.month_cents),
            money(r.year_cents)
        ));
    }
    if !picked.signed {
        a.warnings.push(
            "no competitor table is signed: computed against the seed table (`azctl prices competitors seed`)"
                .to_string(),
        );
    }
    a.warnings.extend(picked.warning);
    a.details = json!({ "ladder": l, "params": p, "competitors_version": c.version });
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("store the draft {name}?"), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let d = Draft {
        ladder: l,
        params: Some(p),
        competitors_version: Some(c.version),
    };
    save_draft(ctl, name, &d).await?;
    a.finish(json!({ "name": name }));
    Ok(a)
}

/// The ladder function's inputs as flags (AzCtl's Compute tab), on top of the defaults or a
/// parameters file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParamFlags {
    /// The fill at which the floor makes no loss, per cent.
    pub floor_fill: Option<f64>,
    /// The margin the floor keeps there, per cent.
    pub floor_margin: Option<f64>,
    /// What a stored TB costs a month, EUR.
    pub cost_per_tb: Option<f64>,
    /// `200GB:25,2TB:10`: the undercut up to each size, per cent.
    pub undercut: Option<String>,
    /// `49,99`: the cents prices end in.
    pub endings: Option<String>,
}

fn permille(pct: f64, what: &str, max: f64) -> anyhow::Result<u32> {
    if !pct.is_finite() || !(0.0..=max).contains(&pct) {
        return Err(out::err(out::REFUSED, format!("{what} is 0 to {max} %")));
    }
    Ok((pct * 10.0).round() as u32)
}

impl ParamFlags {
    pub fn apply(&self, p: &mut LadderParams) -> anyhow::Result<()> {
        if let Some(v) = self.floor_fill {
            p.fill_floor_permille = permille(v, "the floor fill", 100.0)?;
        }
        if let Some(v) = self.floor_margin {
            p.floor_margin_permille = permille(v, "the floor margin", 50.0)?;
        }
        if let Some(v) = self.cost_per_tb {
            if !v.is_finite() || !(0.0..=1000.0).contains(&v) {
                return Err(out::err(
                    out::REFUSED,
                    "the cost per stored TB is 0 to 1000 EUR",
                ));
            }
            p.cost_cents_per_tb_month = (v * 100.0).round() as u32;
        }
        if let Some(u) = &self.undercut {
            let mut steps = Vec::new();
            for part in u.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                let (size, pct) = part.split_once(':').ok_or_else(|| {
                    out::err(
                        out::REFUSED,
                        format!("{part:?}: an undercut is <tier>:<percent>"),
                    )
                })?;
                let up_to_gb = ladder::parse_size(size)
                    .ok_or_else(|| out::err(out::REFUSED, format!("{size:?} is not a size")))?;
                let pct: f64 = pct
                    .trim()
                    .parse()
                    .map_err(|_| out::err(out::REFUSED, format!("{pct:?} is not a percent")))?;
                steps.push(ladder::UndercutStep {
                    up_to_gb,
                    permille: permille(pct, "an undercut", 90.0)?,
                });
            }
            p.undercut = steps;
        }
        if let Some(e) = &self.endings {
            let mut endings = Vec::new();
            for part in e.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                endings.push(part.parse::<u32>().map_err(|_| {
                    out::err(out::REFUSED, format!("{part:?} is not a cent ending"))
                })?);
            }
            p.endings = endings;
        }
        p.validate()
            .map_err(|e| out::err(out::REFUSED, e.to_string()))
    }
}

fn load_params(file: Option<&Path>) -> anyhow::Result<LadderParams> {
    let p = match file {
        Some(f) => {
            serde_json::from_str::<LadderParams>(&std::fs::read_to_string(f)?).map_err(|e| {
                out::err(
                    out::REFUSED,
                    format!("{} is not ladder parameters: {e}", f.display()),
                )
            })?
        }
        None => LadderParams::default(),
    };
    p.validate()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    Ok(p)
}

/// The competitor table that prices are computed with.
struct Picked {
    table: Competitors,
    /// Whether it is a signed version, else it is the seed table.
    signed: bool,
    /// Says that a newer table does not pass the check, so that this one is an older one.
    warning: Option<String>,
}

/// The competitor table to compute with: the signed `version`, else the newest signed one, else
/// the seed table (unsigned: the answer says so).
///
/// # Errors
/// There is no signed `version`, or the tables could not be read or checked, or none of them passes
/// the check: that is not "none is signed", and prices computed from the seed would follow it.
async fn pick_competitors(ctl: &Ctl, env: &str, version: Option<u64>) -> anyhow::Result<Picked> {
    let (tables, refused) = competitor_tables(ctl, env).await?;
    let good = match version {
        Some(v) => tables.into_iter().find(|c| c.version == v),
        None => tables.into_iter().next(),
    };
    let asked = |r: &&RowRefusal| version.is_none_or(|v| r.id == v);
    let newest_refused = refused.iter().filter(asked).max_by_key(|r| r.id);
    if let Some(table) = good {
        let newer = newest_refused.filter(|row| row.id > table.version);
        let warning = newer.map(|row| {
            format!(
                "competitor table {} does not verify with this environment's key chain ({}): the older table {} is used",
                row.id, row.refusal, table.version
            )
        });
        return Ok(Picked {
            table,
            signed: true,
            warning,
        });
    }
    match (newest_refused, version) {
        (Some(row), _) => Err(out::err(
            out::REFUSED,
            format!(
                "competitor table {} does not verify with this environment's key chain: {}. No prices are computed from the seed table instead: check the operator key chain of {env}",
                row.id, row.refusal
            ),
        )),
        (None, Some(v)) => Err(out::err(
            out::REFUSED,
            format!("no signed competitor table {v}"),
        )),
        (None, None) => Ok(seed_table()),
    }
}

/// The table that comes with azctl.
fn seed_table() -> Picked {
    Picked {
        table: ladder::seed_competitors(),
        signed: false,
        warning: None,
    }
}

// ---- margins ----------------------------------------------------------------------------------

/// One fill's margins of a tier: a month paid monthly, a year paid yearly (per month).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FillMargin {
    pub fill_permille: u32,
    pub month: Option<Margin>,
    pub year: Margin,
}

/// A tier's margins on one stage.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageMargins {
    pub stage: String,
    pub label: String,
    pub cents_per_tb_month: u32,
    pub fills: Vec<FillMargin>,
    /// The fill above which a customer loses money (more than 1000: never).
    pub break_even_month_permille: Option<u32>,
    pub break_even_year_permille: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TierMargins {
    pub tier: String,
    pub size_gb: u32,
    pub month_cents: Option<i64>,
    pub year_cents: i64,
    pub stages: Vec<StageMargins>,
}

/// Every tier's margins at [`FILLS`] on every stage of [`ladder::STAGES`], with `p`'s VAT, fees
/// and support.
pub fn tier_margins(l: &Ladder, p: &LadderParams) -> Vec<TierMargins> {
    let mut out = Vec::new();
    for t in &l.tiers {
        let Some(price) = t.price(&l.currency) else {
            continue;
        };
        let gb = u32::try_from(t.size_gb()).unwrap_or(u32::MAX);
        let month = (!t.yearly_only).then_some(price.month_cents);
        let stages = ladder::STAGES
            .iter()
            .map(|s| StageMargins {
                stage: s.stage.to_string(),
                label: s.label.to_string(),
                cents_per_tb_month: s.cents_per_tb_month,
                fills: FILLS
                    .iter()
                    .map(|f| FillMargin {
                        fill_permille: *f,
                        month: month.map(|m| {
                            ladder::margin(gb, m, Period::Month, *f, s.cents_per_tb_month, p)
                        }),
                        year: ladder::margin(
                            gb,
                            price.year_cents,
                            Period::Year,
                            *f,
                            s.cents_per_tb_month,
                            p,
                        ),
                    })
                    .collect(),
                break_even_month_permille: month.and_then(|m| {
                    ladder::break_even_fill_permille(gb, m, Period::Month, s.cents_per_tb_month, p)
                }),
                break_even_year_permille: ladder::break_even_fill_permille(
                    gb,
                    price.year_cents,
                    Period::Year,
                    s.cents_per_tb_month,
                    p,
                ),
            })
            .collect();
        out.push(TierMargins {
            tier: t.id.clone(),
            size_gb: gb,
            month_cents: month,
            year_cents: price.year_cents,
            stages,
        });
    }
    out
}

// ---- plan -------------------------------------------------------------------------------------

/// What a draft changes for one tier.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TierChange {
    pub id: String,
    pub before: Option<TierPrice>,
    pub after: Option<TierPrice>,
    /// `new`, `same`, `cheaper`, `dearer`, `mixed` or `dropped`.
    pub change: String,
}

/// `prices plan`: a draft against the active version.
#[derive(Debug, Clone, Serialize)]
pub struct PlanDoc {
    pub draft: String,
    /// The version it would be signed as.
    pub version: u64,
    /// The active version now.
    pub against: Option<u64>,
    /// The ladder as it would be signed.
    pub ladder: Ladder,
    pub tiers: Vec<TierChange>,
    pub margins: Vec<TierMargins>,
    /// The capacity gate if it were active now; none without a signed map.
    pub gate: Option<Gate>,
    /// Its tiers that would be closed now.
    pub closed: Vec<String>,
    /// Tiers no signed version had: their blind-signature issuers are new.
    pub new_tiers: Vec<String>,
    /// Tiers whose issuer key for the year the token server has not served yet.
    pub missing_issuer_keys: Vec<String>,
    pub year: i64,
    /// The rates the other currencies' rows were frozen at, by currency.
    pub rates: Vec<RateLine>,
    pub warnings: Vec<String>,
    pub ok: bool,
    pub error: Option<String>,
}

/// One exchange rate as `prices plan` and `prices rates` show it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RateLine {
    pub currency: String,
    /// Units per euro, six decimals (`4.370000`).
    pub per_eur: String,
    pub date: String,
    pub source: String,
}

fn rate_line(currency: &str, per_eur_micro: i64, date: &str, source: &str) -> RateLine {
    RateLine {
        currency: currency.to_string(),
        per_eur: format!("{}.{:06}", per_eur_micro / MICRO, per_eur_micro % MICRO),
        date: date.to_string(),
        source: source.to_string(),
    }
}

fn compare(before: Option<&TierPrice>, after: Option<&TierPrice>) -> String {
    match (before, after) {
        (None, Some(_)) => "new",
        (Some(_), None) => "dropped",
        (None, None) => "same",
        (Some(b), Some(a)) => {
            let up = a.month_cents > b.month_cents || a.year_cents > b.year_cents;
            let down = a.month_cents < b.month_cents || a.year_cents < b.year_cents;
            match (up, down) {
                (false, false) => "same",
                (true, false) => "dearer",
                (false, true) => "cheaper",
                (true, true) => "mixed",
            }
        }
    }
    .to_string()
}

/// The stage of a capacity: the map rule names stage 0 (`one-server`); a bigger cluster is 1'.
fn stage_of(cap: Option<&Capacity>) -> &'static ladder::StageCost {
    let name = match cap.map(|c| c.stage.as_str()) {
        Some("one-server") | None => "0",
        Some(_) => "1'",
    };
    ladder::stage_cost(name).unwrap_or(&ladder::STAGES[0])
}

/// The number of the next list of a kind (`table`): the first one after the newest good list that no row holds. A row that does not
/// count holds its number too, for example the price list 3 of somebody who had stolen the map key. The database takes no second 3.
fn next_number(newest: Option<u64>, table: &str, refused: &[RowRefusal]) -> u64 {
    let held: BTreeSet<u64> = refused
        .iter()
        .filter(|row| row.table == table)
        .map(|row| row.id)
        .collect();
    let first = newest.map_or(1, |n| n.saturating_add(1));
    (first..=u64::MAX)
        .find(|number| !held.contains(number))
        .unwrap_or(u64::MAX)
}

/// A line for every row between the newest good list and `next` ([`next_number`]): why the number goes up by more than one.
fn passed_over(newest: Option<u64>, next: u64, table: &str, refused: &[RowRefusal]) -> Vec<String> {
    refused
        .iter()
        .filter(|row| row.table == table && row.id < next && newest.is_none_or(|n| row.id > n))
        .map(|row| {
            format!(
                "{table}:{} does not count ({}), and still holds its number: this one gets {next}",
                row.id, row.refusal
            )
        })
        .collect()
}

/// The plan of draft `name` signed as the next version from `from`: what new customers would pay
/// against today, the margins, the gate with today's sold quota, the issuer keys of `year` that
/// are not served yet (`keys`), and warnings.
#[allow(clippy::too_many_arguments)]
pub fn plan_doc(
    name: &str,
    d: &Draft,
    book: &Book,
    refused: &[RowRefusal],
    room: &MapCapacity,
    sold: &Sold,
    keys: &BTreeSet<String>,
    year: i64,
    from: i64,
    now: i64,
) -> PlanDoc {
    let cap = match room {
        MapCapacity::Known(cap) => Some(cap),
        MapCapacity::NoMap | MapCapacity::NotChecked(_) => None,
    };
    let mut l = d.ladder.clone();
    let newest = book.newest().map(|l| l.version);
    let version = next_number(newest, ListKind::Ladder.table(), refused);
    l.version = version;
    l.active_from = Some(from);
    let active = book.active(now);
    let mut warnings = vec![
        "a new version prices new customers only: customers of older versions keep their prices until `azctl prices schedule` moves them, with notice".to_string(),
    ];
    warnings.extend(passed_over(
        newest,
        version,
        ListKind::Ladder.table(),
        refused,
    ));
    let mut error = l.validate().err().map(|e| e.to_string());
    if error.is_none() {
        let prev: Vec<Ladder> = book.ladders.clone();
        error = prices::check_successor(&prev, &l)
            .err()
            .map(|e| e.to_string());
    }
    if from + 300 < now {
        warnings.push("it starts in the past: new customers pay it at once".to_string());
    }
    let mut ids: Vec<String> = l.tiers.iter().map(|t| t.id.clone()).collect();
    if let Some(a) = active {
        ids.extend(a.tiers.iter().map(|t| t.id.clone()));
    }
    let tiers = by_size(ids)
        .into_iter()
        .map(|id| {
            let before = active
                .and_then(|a| a.tier(&id))
                .and_then(|t| t.price(&l.currency))
                .cloned();
            let after = l.tier(&id).and_then(|t| t.price(&l.currency)).cloned();
            let change = compare(before.as_ref(), after.as_ref());
            TierChange {
                id,
                before,
                after,
                change,
            }
        })
        .collect();
    let params = d.params.clone().unwrap_or_default();
    let margins = tier_margins(&l, &params);
    let stage = stage_of(cap);
    for m in &margins {
        let Some(s) = m.stages.iter().find(|s| s.stage == stage.stage) else {
            continue;
        };
        if let Some(full) = s.fills.iter().find(|f| f.fill_permille == 1000) {
            let month_loss = full.month.is_some_and(|m| m.cents_month < 0);
            if month_loss || full.year.cents_month < 0 {
                warnings.push(format!(
                    "{} loses money at 100 % fill on stage {} ({} a month per customer, yearly)",
                    m.tier,
                    stage.stage,
                    money(full.year.cents_month)
                ));
            }
        }
    }
    let gate = cap.map(|c| prices::gate(&l, Some(c), sold));
    let closed: Vec<String> = gate
        .as_ref()
        .map(|g| {
            l.tiers
                .iter()
                .filter(|t| g.state(&t.id) != TierState::Open)
                .map(|t| t.id.clone())
                .collect()
        })
        .unwrap_or_default();
    match room {
        MapCapacity::Known(_) => {}
        MapCapacity::NoMap => warnings.push(
            "no signed cluster map: the token server would sell nothing until one is published"
                .to_string(),
        ),
        MapCapacity::NotChecked(why) => warnings.push(format!(
            "the cluster map could not be read or checked, so this plan takes the costs of stage 0 and does not say which tiers would be closed: {why}"
        )),
    }
    if !closed.is_empty() {
        warnings.push(format!(
            "{} would be closed now: their full quota does not fit the capacity",
            closed.join(", ")
        ));
    }
    let known = book.tier_ids();
    let new_tiers: Vec<String> = l
        .tiers
        .iter()
        .filter(|t| !known.contains(&t.id))
        .map(|t| t.id.clone())
        .collect();
    let missing_issuer_keys: Vec<String> = l
        .tiers
        .iter()
        .filter(|t| !keys.contains(&t.id))
        .map(|t| t.id.clone())
        .collect();
    if !missing_issuer_keys.is_empty() {
        warnings.push(format!(
            "no issuer key for {} served in {year} yet: apply makes the missing ones (`azctl secrets issuer-keys`), then push them (`azctl secrets push token-server`); a Worker sells a tier only with its key",
            missing_issuer_keys.join(", ")
        ));
    }
    PlanDoc {
        draft: name.to_string(),
        version,
        against: active.map(|a| a.version),
        ladder: l,
        tiers,
        margins,
        gate,
        closed,
        new_tiers,
        missing_issuer_keys,
        year,
        rates: Vec::new(),
        warnings,
        ok: error.is_none(),
        error,
    }
}

/// `p` with its ladder's euro rows frozen into `currencies` at `conv`'s rates
/// ([`prices::freeze_currencies`]): what `prices apply` signs. A currency without a rate refuses
/// the plan; the rates' days are a warning, since a rate that changed since is a new version.
pub fn frozen_plan(mut p: PlanDoc, conv: &CurrencyConverter, currencies: &[String]) -> PlanDoc {
    if !p.ok || currencies.is_empty() {
        return p;
    }
    match prices::freeze_currencies(&p.ladder, conv, currencies) {
        Ok(l) => {
            p.rates = l
                .rates
                .iter()
                .map(|(c, r)| rate_line(c, r.per_eur_micro, &r.date, &r.source))
                .collect();
            let days: BTreeSet<&str> = p.rates.iter().map(|r| r.date.as_str()).collect();
            let days: Vec<&str> = days.into_iter().collect();
            p.warnings.push(format!(
                "{} currencies frozen at the rates of {}: `azctl prices rates --ecb` refreshes them first if they are old",
                p.rates.len(),
                days.join(", ")
            ));
            p.ladder = l;
        }
        Err(e) => {
            p.ok = false;
            p.error = Some(e.to_string());
        }
    }
    p
}

/// The currencies a version is frozen into: `all` (the default: every local currency of the
/// payment methods registry's countries), `none`, or a comma list; each must have a rate.
pub fn currencies_of(flag: Option<&str>, conv: &CurrencyConverter) -> anyhow::Result<Vec<String>> {
    let flag = flag.map(str::trim).unwrap_or("all");
    if flag.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let wanted: Vec<String> = if flag.eq_ignore_ascii_case("all") {
        let registry = azul_pay_methods::Registry::builtin()
            .map_err(|e| out::err(out::FAILED, e.to_string()))?;
        let local: BTreeSet<String> = registry
            .countries
            .iter()
            .map(|c| c.currency.clone())
            .filter(|c| !c.is_empty() && c != "EUR")
            .collect();
        local.into_iter().collect()
    } else {
        flag.split(',')
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .collect()
    };
    for c in &wanted {
        if !azlin_proto::ladder::currency_ok(c) {
            return Err(out::err(
                out::REFUSED,
                format!("{c:?} is not a currency code like PLN"),
            ));
        }
        if conv.rate(c).is_none() {
            return Err(out::err(
                out::REFUSED,
                format!("no exchange rate for {c}: `azctl prices rates --set {c}=...`"),
            ));
        }
    }
    Ok(wanted)
}

// ---- the exchange rates -----------------------------------------------------------------------

/// A rate the operator stored (`price_rates`): it replaces the converter's built-in one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredRate {
    pub currency: String,
    /// Units per euro, in millionths.
    pub per_eur_micro: i64,
    pub date: String,
    pub source: String,
}

/// `PLN=4.37` -> (`PLN`, 4_370_000): a code and a plain decimal rate, nothing else.
pub fn rate_arg(s: &str) -> anyhow::Result<(String, i64)> {
    let bad = || {
        out::err(
            out::REFUSED,
            format!("{s:?} is not a rate like PLN=4.37 (zloty per euro)"),
        )
    };
    let (code, value) = s.split_once('=').ok_or_else(bad)?;
    let code = code.trim().to_ascii_uppercase();
    if !azlin_proto::ladder::currency_ok(&code) || code == "EUR" {
        return Err(bad());
    }
    let q = parse_rate(value.trim()).ok_or_else(bad)?;
    Ok((code, q.per_eur_micro))
}

/// The built-in rates with `stored` on top; a stored rate that is not a rate is an error.
pub fn converter_with(stored: &[StoredRate]) -> anyhow::Result<CurrencyConverter> {
    let mut conv = CurrencyConverter::default();
    for r in stored {
        conv = conv
            .with_rate(&r.currency, r.per_eur_micro, &r.date, &r.source)
            .map_err(|e| out::err(out::FAILED, format!("price_rates: {}: {e}", r.currency)))?;
    }
    Ok(conv)
}

async fn stored_rates(ctl: &Ctl) -> anyhow::Result<Vec<StoredRate>> {
    let rows = price_rows(
        ctl,
        "select currency, per_eur_micro, date, source from price_rates order by currency",
        vec![],
    )
    .await?;
    Ok(rows
        .iter()
        .map(|r| StoredRate {
            currency: r.str("currency"),
            per_eur_micro: r.i64("per_eur_micro"),
            date: r.str("date"),
            source: r.str("source"),
        })
        .collect())
}

/// The converter `prices apply` freezes with: the built-in rates and the operator's stored ones.
pub async fn converter(ctl: &Ctl) -> anyhow::Result<CurrencyConverter> {
    converter_with(&stored_rates(ctl).await?)
}

/// `prices rates`.
#[derive(Debug, Clone, Serialize)]
pub struct RatesDoc {
    pub rates: Vec<RateLine>,
    /// How many of them the operator stored (the rest are built in).
    pub stored: usize,
}

pub async fn rates_show(ctl: &Ctl) -> anyhow::Result<RatesDoc> {
    let stored = stored_rates(ctl).await?;
    let conv = converter_with(&stored)?;
    let rates = conv
        .rates()
        .filter(|(c, _)| *c != "EUR")
        .map(|(c, r)| rate_line(c, r.per_eur_micro, &r.date, &r.source))
        .collect();
    Ok(RatesDoc {
        rates,
        stored: stored.len(),
    })
}

pub fn rates_text(d: &RatesDoc) -> String {
    let mut out = format!(
        "exchange rates per euro ({} stored by the operator, the rest built in):
",
        d.stored
    );
    for r in &d.rates {
        out.push_str(&format!(
            "  {} {:>20}  {}  {}
",
            r.currency, r.per_eur, r.date, r.source
        ));
    }
    out
}

/// What `prices rates --ecb | --set | --reset` stores.
#[derive(Debug, Clone, Default)]
pub struct RatesUpdate {
    /// Today's ECB rates, fetched now.
    pub ecb: bool,
    /// `PLN=4.37`, ...
    pub set: Vec<String>,
    /// The day of the `set` rates (default: today).
    pub date: Option<String>,
    /// Their source (default: "the operator").
    pub source: Option<String>,
    /// Forget every stored rate: back to the built-in ones.
    pub reset: bool,
}

/// `prices rates --ecb | --set CUR=RATE ... | --reset`: the operator's rates, stored for the next
/// `prices apply`. Nothing is fetched or changed unless asked; signed versions keep the rates they
/// were frozen at.
pub async fn rates_update(
    ctl: &Ctl,
    u: &RatesUpdate,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let mut new: Vec<StoredRate> = Vec::new();
    if u.ecb {
        let day = super::abroad::fetch_ecb_day()
            .await
            .map_err(|e| out::err(out::FAILED, e))?;
        for (code, q) in &day.rates {
            new.push(StoredRate {
                currency: code.clone(),
                per_eur_micro: q.per_eur_micro,
                date: day.date.clone(),
                source: azul_pay_methods::currency::ECB_SOURCE.to_string(),
            });
        }
    }
    let today = azlin_proto::time::rfc3339(now())
        .chars()
        .take(10)
        .collect::<String>();
    for item in &u.set {
        let (currency, per_eur_micro) = rate_arg(item)?;
        new.push(StoredRate {
            currency,
            per_eur_micro,
            date: u.date.clone().unwrap_or_else(|| today.clone()),
            source: u
                .source
                .clone()
                .unwrap_or_else(|| "the operator".to_string()),
        });
    }
    // the same checks the converter makes, before anything is stored
    converter_with(&new)?;
    let mut a = Action::destroying(
        "prices rates",
        dry_run,
        "the exchange rates the next signed version is frozen at",
        u.reset.then(|| {
            Targets::one(Target::own(
                TargetKind::Database,
                "every stored exchange rate in the control database: the built-in ones count again",
            ))
        }),
    );
    if u.reset {
        a.steps
            .push("forget every stored rate: the built-in ones count again".to_string());
    }
    for r in &new {
        let line = rate_line(&r.currency, r.per_eur_micro, &r.date, &r.source);
        a.steps.push(format!(
            "store {} at {} per euro ({}, {})",
            line.currency, line.per_eur, line.date, line.source
        ));
    }
    a.warnings.push("signed versions keep the rates they were frozen at: `azctl prices apply` signs a new version with these".to_string());
    if new.is_empty() && !u.reset {
        return Err(out::err(
            out::REFUSED,
            "nothing to store: --ecb, --set CUR=RATE or --reset",
        ));
    }
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm("store these exchange rates?", yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let mut stmts = vec![azlin_proto::hrana::Stmt::new(
        azlin_token::schema_table("price_rates"),
        vec![],
    )];
    if u.reset {
        stmts.push(azlin_proto::hrana::Stmt::new(
            "delete from price_rates",
            vec![],
        ));
    }
    let at = now();
    for r in &new {
        stmts.push(azlin_proto::hrana::Stmt::new(
            "insert or replace into price_rates(currency, per_eur_micro, date, source, updated_at) values(?, ?, ?, ?, ?)",
            args![r.currency.clone(), r.per_eur_micro, r.date.clone(), r.source.clone(), at],
        ));
    }
    // the reset and the new rates are one transaction: a rate that fails to store must not leave
    // the others gone, and the next signed version frozen at the built-in ones (REVIEW28 C6-14)
    ctl.client.transaction(&stmts).await?;
    a.finish(json!({ "stored": new.len(), "reset": u.reset }));
    Ok(a)
}

pub async fn plan(
    ctl: &Ctl,
    env: &str,
    name: &str,
    from: Option<&str>,
    currencies: Option<&str>,
) -> anyhow::Result<PlanDoc> {
    let d = draft(ctl, name).await?;
    plan_of(ctl, env, name, &d, from, currencies).await
}

/// [`plan`] of the draft `d` (named `name`) as read.
async fn plan_of(
    ctl: &Ctl,
    env: &str,
    name: &str,
    d: &Draft,
    from: Option<&str>,
    currencies: Option<&str>,
) -> anyhow::Result<PlanDoc> {
    let conv = converter(ctl).await?;
    let currencies = currencies_of(currencies, &conv)?;
    let (b, refused) = book(ctl, env).await?;
    let t = now();
    let from = match from {
        Some(f) => when(f, t)?,
        None => t,
    };
    let cap = capacity(ctl, env).await;
    // a capacity gate from sales that did not read would show every tier open (K5)
    let sold = sold(ctl).await?;
    let year = this_year();
    let keys = served_keys(ctl, year).await?;
    let p = plan_doc(name, d, &b, &refused, &cap, &sold, &keys, year, from, t);
    Ok(frozen_plan(p, &conv, &currencies))
}

/// A price draft's fingerprint (`draft_hash` of `prices apply`'s plan): the confirmed run signs
/// that draft or nothing (TESTREVIEW27 prices_tests.rs:99).
pub fn draft_hash(d: &Draft) -> String {
    let bytes = serde_json::to_vec(d).unwrap_or_default();
    blake3::hash(&bytes).to_hex().to_string()
}

pub fn plan_text(p: &PlanDoc) -> String {
    let mut out = format!(
        "draft {} as version {} (active now: {}), from {}\n",
        p.draft,
        p.version,
        p.against.map_or("none".to_string(), |v| v.to_string()),
        p.ladder
            .active_from
            .map(azlin_proto::time::rfc3339)
            .unwrap_or_default()
    );
    for t in &p.tiers {
        let show = |x: &Option<TierPrice>| {
            x.as_ref().map_or("-".to_string(), |p| {
                format!("{} / {}", money(p.month_cents), money(p.year_cents))
            })
        };
        out.push_str(&format!(
            "  {:<7} {:>18} -> {:<18} {}\n",
            t.id,
            show(&t.before),
            show(&t.after),
            t.change
        ));
    }
    if !p.rates.is_empty() {
        let codes: Vec<&str> = p.rates.iter().map(|r| r.currency.as_str()).collect();
        out.push_str(&format!("  also priced in {}\n", codes.join(", ")));
    }
    for w in &p.warnings {
        out.push_str(&format!("  warning: {w}\n"));
    }
    if let Some(e) = &p.error {
        out.push_str(&format!("  REFUSED: {e}\n"));
    }
    out
}

// ---- apply and schedule -----------------------------------------------------------------------

/// The operator's key from the keychain: what signs ladders, competitor tables and changes. Its row in
/// `map_keys` is there afterwards, so the token server can follow the root's word to it.
async fn operator_key(ctl: &Ctl, env: &str) -> anyhow::Result<MapKey> {
    map::signing_key(ctl, env).await
}

/// `prices apply <draft>`: the plan, then the draft signed as the next version and stored; the
/// issuer keys a new tier needs are made. `planned`: the [`draft_hash`] of the plan that was
/// confirmed; a draft edited since is refused, nothing signed.
#[allow(clippy::too_many_arguments)]
pub async fn apply(
    cfg: &CtlConfig,
    ctl: &Ctl,
    env: &str,
    name: &str,
    from: Option<&str>,
    until: Option<&str>,
    currencies: Option<&str>,
    yes: bool,
    dry_run: bool,
    planned: Option<&str>,
) -> anyhow::Result<Action> {
    let d = draft(ctl, name).await?;
    let fingerprint = draft_hash(&d);
    super::map::same_as_planned(planned, &fingerprint, &format!("the price draft {name}"))?;
    let mut p = plan_of(ctl, env, name, &d, from, currencies).await?;
    if let Some(u) = until {
        let u = when(u, now())?;
        p.ladder.active_until = Some(u);
        if let Err(e) = p.ladder.validate() {
            p.ok = false;
            p.error = Some(e.to_string());
        }
    }
    let mut a = Action::new(
        "prices apply",
        dry_run,
        format!(
            "sign the draft {name} as price ladder version {} for new customers from {}",
            p.version,
            p.ladder
                .active_from
                .map(azlin_proto::time::rfc3339)
                .unwrap_or_default()
        ),
    );
    a.steps = vec![
        format!(
            "check the draft against version {}",
            p.against.map_or("none".into(), |v| v.to_string())
        ),
        format!(
            "sign version {} with the operator's key (keychain)",
            p.version
        ),
        "insert it into price_ladders; the token server takes it within 10 minutes".to_string(),
    ];
    if !p.missing_issuer_keys.is_empty() {
        a.steps.push(format!(
            "make the missing issuer keys of {} ({})",
            p.year,
            p.missing_issuer_keys.join(", ")
        ));
    }
    a.warnings = p.warnings.clone();
    a.details = serde_json::to_value(&p)?;
    a.details["draft_hash"] = json!(fingerprint);
    if !p.ok {
        return Err(out::err(
            out::REFUSED,
            format!("the draft cannot be applied:\n{}", plan_text(&p)),
        ));
    }
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("sign and sell version {}?", p.version), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let key = operator_key(ctl, env).await?;
    let row = prices::sign_ladder(&key, &p.ladder, now())
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    insert_signed(ctl, ListKind::Ladder, &row).await?;
    let mut keys = Value::Null;
    let mut keys_failed = false;
    if !p.missing_issuer_keys.is_empty() {
        keys = match super::secrets::issuer_keys(cfg, env, Some(p.year), false).await {
            Ok(k) => json!({ "done": k.done, "summary": k.summary }),
            Err(e) => {
                // the ladder is signed and stored, and never changes: the failure is said where
                // the operator reads, not only as a field of the JSON (REVIEW28 C6-13)
                keys_failed = true;
                let why = format!("{e:#}");
                a.warnings.push(issuer_keys_warning(
                    row.version,
                    p.year,
                    &p.missing_issuer_keys,
                    &why,
                ));
                json!({ "error": why })
            }
        };
    }
    let dev = super::env::Env::of(env).is_dev();
    a.finish(json!({
        "version": row.version,
        "hash": row.hash,
        "key_gen": row.key_gen,
        "issuer_keys": keys,
        "next": next_after_apply(dev, keys_failed, p.year),
    }));
    // the ladder is signed and stored, and the tiers that have no key are not sold: done in part,
    // so that `prices apply && secrets push token-server` stops (REVIEW28-delta MONEY-APPS-18)
    Ok(if keys_failed { a.degraded() } else { a })
}

/// What a signed ladder's missing issuer keys that could not be made mean: the tiers are not sold
/// until they have theirs (a Worker sells a tier only with its key).
pub fn issuer_keys_warning(version: u64, year: i64, tiers: &[String], why: &str) -> String {
    format!(
        "version {version} is signed and stored, but the issuer keys of {year} for {} could not be made ({why}): those tiers are not sold until they have theirs - `azctl secrets issuer-keys --year {year}`, then `azctl secrets push token-server`",
        tiers.join(", ")
    )
}

/// The command to run after `prices apply`: the keys first when they could not be made, else the
/// push (a dev server reads its state itself).
pub fn next_after_apply(dev: bool, keys_failed: bool, year: i64) -> Option<String> {
    if keys_failed {
        return Some(format!("azctl secrets issuer-keys --year {year}"));
    }
    (!dev).then(|| "azctl secrets push token-server".to_string())
}

/// Inserts a signed row; an existing key (two operators applying at once) is refused by the
/// primary key, so one version is never signed twice. This computer remembers that it signed the row, so that a rotation of the map
/// key signs it again without a question.
pub(super) async fn insert_signed(
    ctl: &Ctl,
    kind: ListKind,
    row: &SignedRow,
) -> anyhow::Result<()> {
    let (table, id) = (kind.table(), kind.id());
    let stmts = [
        azlin_proto::hrana::Stmt::new(azlin_token::schema_table(table), vec![]),
        azlin_proto::hrana::Stmt::new(
            format!("insert into {table}({id}, body, hash, key_gen, sig, created_at) values(?, ?, ?, ?, ?, ?)"),
            args![
                row.version,
                row.body.clone(),
                row.hash.clone(),
                row.key_gen,
                row.sig.clone(),
                row.created_at
            ],
        ),
    ];
    let own = kind.name(row.version);
    ctl.client.execute_many(&stmts).await.map_err(|e| {
        if e.kind() == Some(azlin_proto::hrana::StmtKind::Unique) {
            out::err(
                out::REFUSED,
                format!("{own} is there already: somebody else signed it a moment ago, or a row that does not count holds the number (`azctl prices show` names it). Run the command again"),
            )
        } else {
            e.into()
        }
    })?;
    if let Err(e) = ctl
        .seen
        .change(|seen| seen.signed_list(own.clone(), &row.hash))
        .await
    {
        say!("{own} is stored, but this computer did not remember that it signed it: {e:#}");
    }
    Ok(())
}

/// The change `prices schedule` would sign: the next id, the versions it names, an announcement
/// not dated back, and the notice a change that costs customers more needs. `refused`: the rows that do not count.
#[allow(clippy::too_many_arguments)]
pub fn schedule_plan(
    book: &Book,
    refused: &[RowRefusal],
    from_version: u64,
    to_version: u64,
    tiers: &[String],
    announced_at: i64,
    effective_at: i64,
    note: &str,
    now: i64,
) -> anyhow::Result<PriceChange> {
    if announced_at + 3600 < now {
        return Err(out::err(
            out::REFUSED,
            "an announcement is dated now or later: the notice counts from when customers can see it",
        ));
    }
    let newest = book.changes.iter().map(|c| c.id).max();
    let id = next_number(newest, ListKind::Change.table(), refused);
    let c = PriceChange {
        id,
        from_version,
        to_version,
        tiers: tiers.iter().map(|t| prices::normalize_id(t)).collect(),
        announced_at,
        effective_at,
        note: note.to_string(),
    };
    let (Some(from), Some(to)) = (book.version(from_version), book.version(to_version)) else {
        return Err(out::err(
            out::REFUSED,
            format!("versions {from_version} and {to_version} must both be signed"),
        ));
    };
    prices::check_change(&c, from, to).map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    Ok(c)
}

/// `prices schedule`: sign a change for the customers of one version.
#[allow(clippy::too_many_arguments)]
pub async fn schedule(
    ctl: &Ctl,
    env: &str,
    from_version: u64,
    to_version: u64,
    tiers: &[String],
    effective: &str,
    announce: Option<&str>,
    note: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let t = now();
    let (b, refused) = book(ctl, env).await?;
    let announced = match announce {
        Some(s) => when(s, t)?,
        None => t,
    };
    let effective = when(effective, t)?;
    let c = schedule_plan(
        &b,
        &refused,
        from_version,
        to_version,
        tiers,
        announced,
        effective,
        note,
        t,
    )?;
    let mut a = Action::new(
        "prices schedule",
        dry_run,
        format!(
            "move the customers of version {from_version} to version {to_version}'s prices from {}",
            azlin_proto::time::rfc3339(effective)
        ),
    );
    a.steps = vec![
        format!("sign change {} with the operator's key", c.id),
        "insert it into price_changes: AzDrive shows it from the announcement".to_string(),
        format!(
            "from {} renewals of version {from_version} pay version {to_version}'s prices",
            azlin_proto::time::rfc3339(effective)
        ),
    ];
    a.warnings.push(
        "customers must get the notice on a durable medium (AzDrive saves it as a document); a recurring payment needs their consent: see iso/docs/PRICES.md".to_string(),
    );
    let newest = b.changes.iter().map(|c| c.id).max();
    a.warnings.extend(passed_over(
        newest,
        c.id,
        ListKind::Change.table(),
        &refused,
    ));
    a.details = serde_json::to_value(&c)?;
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("sign change {}?", c.id), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let key = operator_key(ctl, env).await?;
    let row =
        prices::sign_change(&key, &c, t).map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    insert_signed(ctl, ListKind::Change, &row).await?;
    a.finish(json!({ "id": c.id, "hash": row.hash }));
    Ok(a)
}

// ---- competitors ------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct CompetitorsDoc {
    pub newest: Option<Competitors>,
    pub versions: Vec<u64>,
    pub refused: Vec<RowRefusal>,
    /// The seed table, for comparison while none is signed.
    pub seed: Competitors,
}

pub async fn competitors_show(ctl: &Ctl, env: &str) -> anyhow::Result<CompetitorsDoc> {
    let (tables, refused) = competitor_tables(ctl, env).await?;
    Ok(CompetitorsDoc {
        versions: tables.iter().map(|c| c.version).collect(),
        newest: tables.into_iter().next(),
        refused,
        seed: ladder::seed_competitors(),
    })
}

pub fn competitors_text(d: &CompetitorsDoc) -> String {
    let mut out: String = d
        .refused
        .iter()
        .map(|r| format!("REFUSED {} {}: {}\n", r.table, r.id, r.refusal))
        .collect();
    let Some(c) = d.newest.as_ref() else {
        out.push_str(if d.refused.is_empty() {
            "no competitor table is signed (`azctl prices competitors seed`)\n"
        } else {
            "no competitor table passes the check: look at the operator key chain\n"
        });
        return out;
    };
    out.push_str(&format!(
        "competitor table version {} (read {})\n",
        c.version, c.read_on
    ));
    for p in &c.plans {
        out.push_str(&format!(
            "  {:<13} {:<20} {:>6} GB  {:>9} a month  {:>9} a year\n",
            p.provider,
            p.plan,
            p.size_gb,
            p.month_cents.map_or("-".into(), money),
            p.year_cents.map_or("-".into(), money)
        ));
    }
    out
}

/// `prices competitors seed` / `apply --file`: sign a competitor table as the next version.
pub async fn competitors_apply(
    ctl: &Ctl,
    env: &str,
    file: Option<&Path>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let mut c = match file {
        Some(f) => {
            serde_json::from_str::<Competitors>(&std::fs::read_to_string(f)?).map_err(|e| {
                out::err(
                    out::REFUSED,
                    format!("{} is not a competitor table: {e}", f.display()),
                )
            })?
        }
        None => ladder::seed_competitors(),
    };
    let (tables, refused) = competitor_tables(ctl, env).await?;
    if let Some(top) = tables.first() {
        if top.plans == c.plans {
            return Err(out::err(
                out::REFUSED,
                format!("version {} lists the same plans already", top.version),
            ));
        }
    }
    let newest = tables.iter().map(|t| t.version).max();
    c.version = next_number(newest, ListKind::Competitors.table(), &refused);
    c.validate()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let mut a = Action::new(
        "prices competitors apply",
        dry_run,
        format!("sign the competitor table as version {}", c.version),
    );
    a.steps = vec![
        format!(
            "sign {} plans read on {} with the operator's key",
            c.plans.len(),
            c.read_on
        ),
        "insert them into competitor_tables".to_string(),
    ];
    a.warnings = passed_over(newest, c.version, ListKind::Competitors.table(), &refused);
    a.details = serde_json::to_value(&c)?;
    if dry_run {
        return Ok(a);
    }
    if !super::config::confirm(&format!("sign competitor table {}?", c.version), yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let key = operator_key(ctl, env).await?;
    let row = prices::sign_competitors(&key, &c, now())
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    insert_signed(ctl, ListKind::Competitors, &row).await?;
    a.finish(json!({ "version": c.version, "hash": row.hash }));
    Ok(a)
}

// ---- compute ----------------------------------------------------------------------------------

/// The what-if: a customer mix, a share paying yearly, an average fill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioInput {
    pub mix: Vec<Share>,
    pub customers: u32,
    pub yearly_permille: u32,
    pub fill_permille: u32,
}

impl Default for ScenarioInput {
    /// The storage design's assumed mix of paying users, 100 of them, 40 % paying yearly, 30 % fill.
    fn default() -> Self {
        let mix = [
            (100, 300),
            (200, 150),
            (500, 200),
            (1000, 180),
            (2000, 100),
            (5000, 50),
            (10_000, 15),
            (20_000, 5),
        ]
        .iter()
        .map(|(size_gb, permille)| Share {
            size_gb: *size_gb,
            permille: *permille,
        })
        .collect();
        ScenarioInput {
            mix,
            customers: 100,
            yearly_permille: 400,
            fill_permille: 300,
        }
    }
}

impl ScenarioInput {
    /// `--mix 100GB:30,1TB:20,...` (shares in percent) on top of the defaults.
    pub fn parse_mix(&mut self, s: &str) -> anyhow::Result<()> {
        let mut mix = Vec::new();
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (id, pct) = part.split_once(':').ok_or_else(|| {
                out::err(
                    out::REFUSED,
                    format!("{part:?}: a share is <tier>:<percent>"),
                )
            })?;
            let size_gb = ladder::parse_size(id)
                .ok_or_else(|| out::err(out::REFUSED, format!("{id:?} is not a tier")))?;
            let pct: f64 = pct
                .trim()
                .parse()
                .map_err(|_| out::err(out::REFUSED, format!("{pct:?} is not a percent")))?;
            mix.push(Share {
                size_gb,
                permille: (pct * 10.0).round().clamp(0.0, 1000.0) as u32,
            });
        }
        self.mix = mix;
        Ok(())
    }
}

/// A what-if on one stage.
#[derive(Debug, Clone, Serialize)]
pub struct ScenarioDoc {
    pub stage: String,
    pub label: String,
    pub result: ladder::Scenario,
}

/// The worst case on one stage: the capacity sold out as the worst tier and period at 100 % fill.
#[derive(Debug, Clone, Serialize)]
pub struct StageWorst {
    pub stage: String,
    pub label: String,
    pub usable_tb: u32,
    pub worst: Option<ladder::Exposure>,
}

/// `prices compute`: the ladder function's answer for the Prices page and the report.
#[derive(Debug, Clone, Serialize)]
pub struct ComputeDoc {
    pub params: LadderParams,
    pub competitors: Competitors,
    /// Whether the table is a signed version (else the seed).
    pub competitors_signed: bool,
    /// What to know about these numbers: a newer competitor table was left out.
    pub warnings: Vec<String>,
    /// Every 50 GB step: the curve.
    pub rows: Vec<Price>,
    /// The fixed tiers it would freeze.
    pub tiers: Vec<Price>,
    pub margins: Vec<TierMargins>,
    pub worst: Vec<StageWorst>,
    pub scenario_input: ScenarioInput,
    pub scenarios: Vec<ScenarioDoc>,
    pub charts: Vec<Chart>,
}

/// The ladder function over `competitors` with `p`: the curve, the tiers, the margins, the worst
/// case and the what-if per stage, and the charts.
pub fn compute_doc(
    p: &LadderParams,
    competitors: &Competitors,
    signed: bool,
    s: &ScenarioInput,
) -> anyhow::Result<ComputeDoc> {
    let rows = ladder::table(p, competitors, p.max_gb)
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    let tiers: Vec<Price> = rows
        .iter()
        .filter(|r| p.sizes_gb.contains(&r.size_gb))
        .cloned()
        .collect();
    let frozen = ladder_from_prices("computed", &tiers, p, competitors.version);
    let margins = tier_margins(&frozen, p);
    let worst = ladder::STAGES
        .iter()
        .map(|st| StageWorst {
            stage: st.stage.to_string(),
            label: st.label.to_string(),
            usable_tb: st.usable_tb,
            worst: ladder::worst_case(
                &tiers,
                u64::from(st.usable_tb) * 1_000_000_000_000,
                st.cents_per_tb_month,
                p,
            ),
        })
        .collect();
    let scenarios = ladder::STAGES
        .iter()
        .map(|st| ScenarioDoc {
            stage: st.stage.to_string(),
            label: st.label.to_string(),
            result: ladder::scenario(
                &tiers,
                &s.mix,
                s.customers,
                s.yearly_permille,
                s.fill_permille,
                st,
                p,
            ),
        })
        .collect();
    let mut doc = ComputeDoc {
        params: p.clone(),
        competitors: competitors.clone(),
        competitors_signed: signed,
        warnings: Vec::new(),
        rows,
        tiers,
        margins,
        worst,
        scenario_input: s.clone(),
        scenarios,
        charts: Vec::new(),
    };
    doc.charts = super::prices_charts::charts(&doc, &[], None);
    Ok(doc)
}

pub async fn compute(
    ctl: Option<&Ctl>,
    env: &str,
    params: Option<&Path>,
    flags: &ParamFlags,
    competitors: Option<u64>,
    s: &ScenarioInput,
) -> anyhow::Result<ComputeDoc> {
    let mut p = load_params(params)?;
    flags.apply(&mut p)?;
    let picked = match ctl {
        Some(ctl) => pick_competitors(ctl, env, competitors).await?,
        None => seed_table(),
    };
    let mut doc = compute_doc(&p, &picked.table, picked.signed, s)?;
    doc.warnings.extend(picked.warning);
    Ok(doc)
}

pub fn compute_text(d: &ComputeDoc) -> String {
    let mut out = format!(
        "the ladder function: no loss at {} % fill, competitor table {}{}\n",
        d.params.fill_floor_permille / 10,
        d.competitors.version,
        if d.competitors_signed {
            ""
        } else {
            " (the seed, not signed)"
        }
    );
    for w in &d.warnings {
        out.push_str(&format!("  warning: {w}\n"));
    }
    for r in &d.tiers {
        let near = r.competitor_month.as_ref().map_or("-".to_string(), |c| {
            format!("{} {} {}", c.provider, c.plan, money(c.cents))
        });
        out.push_str(&format!(
            "  {:<7} {:>8} a month  {:>9} a year   floor {} / {}   cheapest elsewhere: {}\n",
            ladder::size_id(r.size_gb),
            money(r.month_cents),
            money(r.year_cents),
            money(r.floor_month_cents),
            money(r.floor_year_cents),
            near
        ));
    }
    for w in &d.worst {
        if let Some(e) = &w.worst {
            out.push_str(&format!(
                "  stage {}: sold out at 100 % fill as {} ({}), {} a month\n",
                w.stage,
                ladder::size_id(e.size_gb),
                e.period.as_str(),
                money(e.sold_out_cents_month)
            ));
        }
    }
    out
}

// ---- show -------------------------------------------------------------------------------------

/// One signed version as `prices show` lists it.
#[derive(Debug, Clone, Serialize)]
pub struct VersionLine {
    pub version: u64,
    pub name: String,
    pub active_from: Option<i64>,
    pub active_until: Option<i64>,
    pub tiers: usize,
    /// `active`, `scheduled` (starts later), `ended` or `superseded`.
    pub state: String,
}

/// `prices show`.
#[derive(Debug, Clone, Serialize)]
pub struct ShowDoc {
    pub active: Option<Ladder>,
    pub versions: Vec<VersionLine>,
    pub changes: Vec<PriceChange>,
    pub scheduled: Vec<PriceChange>,
    pub refused: Vec<RowRefusal>,
    pub drafts: Vec<DraftLine>,
    /// The token server's capacity status (`capacity_status`), as it wrote it.
    pub capacity: Option<Value>,
    pub capacity_at: Option<i64>,
    pub margins: Vec<TierMargins>,
    pub missing_issuer_keys: Vec<String>,
    pub year: i64,
    pub open_decisions: Vec<String>,
}

/// The user's calls this tool cannot make.
pub fn open_decisions() -> Vec<String> {
    vec![
        "Which ladder is signed is the user's call: the drafts default (the ladder function with the lead's suggested parameters), decided (the user's fixed ladder of 2026-10-15), strict and competitive.".to_string(),
        "The ladder function's parameters (no loss at 30 % fill; 25 % under the competitors to 200 GB, 10 % to 2 TB, none above) are the lead's suggestion.".to_string(),
        "pCloud's 10 TB at 29.99 is matched by default and is the riskiest tier: at 100 % fill it loses about 43 EUR a month per customer on stage 0 and 23 on stage 1'.".to_string(),
        "The notice for price increases is 60 days and AzDrive's saved notice as the durable medium: to be confirmed by a lawyer (iso/docs/PRICES.md).".to_string(),
    ]
}

pub async fn show(ctl: &Ctl, env: &str) -> anyhow::Result<ShowDoc> {
    let t = now();
    let (b, refused) = book(ctl, env).await?;
    let active = b.active(t).cloned();
    let versions = b
        .ladders
        .iter()
        .map(|l| {
            let state = if active.as_ref().is_some_and(|a| a.version == l.version) {
                "active"
            } else if l.active_from.is_some_and(|f| f > t) {
                "scheduled"
            } else if l.active_until.is_some_and(|u| u <= t) {
                "ended"
            } else {
                "superseded"
            };
            VersionLine {
                version: l.version,
                name: l.name.clone(),
                active_from: l.active_from,
                active_until: l.active_until,
                tiers: l.tiers.len(),
                state: state.to_string(),
            }
        })
        .collect();
    let status = price_rows(
        ctl,
        "select at, body from capacity_status where id = 1",
        vec![],
    )
    .await?;
    let capacity = status
        .first()
        .and_then(|r| serde_json::from_str::<Value>(&r.str("body")).ok());
    let capacity_at = status.first().map(|r| r.i64("at"));
    let year = this_year();
    let keys = served_keys(ctl, year).await?;
    let missing_issuer_keys = active
        .as_ref()
        .map(|a| {
            a.tiers
                .iter()
                .filter(|t| !keys.contains(&t.id))
                .map(|t| t.id.clone())
                .collect()
        })
        .unwrap_or_default();
    let margins = active
        .as_ref()
        .map(|a| tier_margins(a, &LadderParams::default()))
        .unwrap_or_default();
    Ok(ShowDoc {
        scheduled: b.scheduled(t).into_iter().cloned().collect(),
        changes: b.changes.clone(),
        active,
        versions,
        refused,
        drafts: drafts(ctl).await?,
        capacity,
        capacity_at,
        margins,
        missing_issuer_keys,
        year,
        open_decisions: open_decisions(),
    })
}

pub fn show_text(d: &ShowDoc) -> String {
    let mut out = String::new();
    match &d.active {
        Some(a) => {
            out.push_str(&format!(
                "active: version {} ({}) since {}\n",
                a.version,
                a.name,
                a.active_from
                    .map(azlin_proto::time::rfc3339)
                    .unwrap_or_default()
            ));
            for t in &a.tiers {
                if let Some(p) = t.price(&a.currency) {
                    let month = if t.yearly_only {
                        "yearly only".to_string()
                    } else {
                        format!("{} a month", money(p.month_cents))
                    };
                    out.push_str(&format!(
                        "  {:<7} {:>18}  {:>10} a year\n",
                        t.id,
                        month,
                        money(p.year_cents)
                    ));
                }
            }
        }
        None if d.versions.is_empty() && d.refused.is_empty() => {
            out.push_str("no price is set: nothing is sold (`azctl prices apply <draft>`)\n")
        }
        None => out.push_str(
            "no signed ladder is active: nothing is sold (`azctl prices apply <draft>`)\n",
        ),
    }
    for c in &d.scheduled {
        out.push_str(&format!(
            "scheduled: version {} customers pay version {} from {}\n",
            c.from_version,
            c.to_version,
            azlin_proto::time::rfc3339(c.effective_at)
        ));
    }
    match &d.capacity {
        Some(c) => out.push_str(&format!(
            "capacity: {} of {} sold ({} permille){}\n",
            bytes_text(c["sold_bytes"].as_u64().unwrap_or(0)),
            bytes_text(c["limit_bytes"].as_u64().unwrap_or(0)),
            c["used_permille"],
            if c["growth_alert"] == true {
                "  GROWTH ALERT: order capacity"
            } else {
                ""
            }
        )),
        // said, not left out: no line read as "nothing to say" (CHAOSBLOCK28 cli prices show)
        None => out.push_str(
            "capacity: not reported yet (the token server reports it while a ladder is active)\n",
        ),
    }
    if !d.missing_issuer_keys.is_empty() {
        out.push_str(&format!(
            "issuer keys of {} not served yet: {}\n",
            d.year,
            d.missing_issuer_keys.join(", ")
        ));
    }
    for r in &d.refused {
        out.push_str(&format!("REFUSED {}:{}: {}\n", r.table, r.id, r.refusal));
    }
    out.push_str(&format!("{} draft(s): ", d.drafts.len()));
    out.push_str(
        &d.drafts
            .iter()
            .map(|x| x.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    );
    out.push('\n');
    out
}

// ---- formatting -------------------------------------------------------------------------------

/// Cents as people read them: `8.99`, `-43.15`, `1,099.00`.
pub fn money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let c = cents.unsigned_abs();
    let euros = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in euros.chars().enumerate() {
        if i > 0 && (euros.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}{grouped}.{:02}", c % 100)
}

fn bytes_text(b: u64) -> String {
    const TB: u64 = 1_000_000_000_000;
    if b >= TB {
        format!("{:.1} TB", b as f64 / TB as f64)
    } else {
        format!("{} GB", b / 1_000_000_000)
    }
}

//! `azctl prices`: the price ladders from the operator's side.
//!
//! The token server sells only from ladders the operator's map key signed (`price_ladders`, see
//! `azlin_proto::prices`). Here the operator computes a ladder with the ladder function
//! (`azlin_proto::ladder`) against the signed competitor table, keeps it as a draft
//! (`price_drafts`), plans it against the active version (the prices, the margins at 30 % and
//! 100 % fill per stage, the capacity, the issuer keys a new tier needs), and applies it: signed
//! with the key from the keychain, for new customers from its start. Existing customers keep the
//! version they bought until `prices schedule` signs a change with the notice the law needs.

use std::collections::BTreeSet;

use azlin_proto::args;
use azlin_proto::prices::{self, Book, Ladder, RowRefusal, SignedRow};

use azinit::util::now;

use super::control::Ctl;
use super::map;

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

/// Rows of `sql`, none from a database that lacks the table (before `schema apply`).
async fn rows_or_empty(
    ctl: &Ctl,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
) -> anyhow::Result<azlin_proto::hrana::Rows> {
    match ctl.client.query(sql, args).await {
        Ok(r) => Ok(r),
        Err(azlin_proto::hrana::HranaError::Stmt(msg, _)) if msg.contains("no such table") => {
            Ok(azlin_proto::hrana::Rows::default())
        }
        Err(e) => Err(e.into()),
    }
}

/// The signed ladders and price changes as the token server sees them, verified with the
/// operator's own key chain ([`map::own_trust`]), and the rows that did not verify.
pub async fn book(ctl: &Ctl, env: &str) -> anyhow::Result<(Book, Vec<RowRefusal>)> {
    let keys = map::key_rows(ctl).await.unwrap_or_default();
    let trust = map::own_trust(env, &keys);
    let max = i64::try_from(prices::MAX_ROWS).unwrap_or(256);
    let ladders = rows_or_empty(
        ctl,
        "select version, body, hash, key_gen, sig, created_at from price_ladders order by version desc limit ?",
        args![max],
    )
    .await?;
    let changes = rows_or_empty(
        ctl,
        "select id, body, hash, key_gen, sig, created_at from price_changes order by id desc limit ?",
        args![max],
    )
    .await?;
    let ladders: Vec<SignedRow> = ladders.iter().map(|r| signed_row(&r, "version")).collect();
    let changes: Vec<SignedRow> = changes.iter().map(|r| signed_row(&r, "id")).collect();
    Ok(Book::from_rows(&trust, &ladders, &changes, now()))
}

/// The ladder new customers buy from now, if a signed one is active.
pub async fn active_ladder(ctl: &Ctl, env: &str) -> anyhow::Result<Option<Ladder>> {
    let (book, _) = book(ctl, env).await?;
    Ok(book.active(now()).cloned())
}

/// The tiers issuer keys are needed for: every tier of every signed ladder, else (nothing signed
/// yet) every tier a seed names. Ascending by size.
pub async fn ladder_tier_ids(ctl: &Ctl, env: &str) -> Vec<String> {
    let ids: BTreeSet<String> = match book(ctl, env).await {
        Ok((b, _)) => b.tier_ids(),
        Err(_) => BTreeSet::new(),
    };
    if ids.is_empty() {
        return azlin_token::tiers::known_tier_ids();
    }
    let mut by_size: Vec<(u32, String)> = ids
        .into_iter()
        .map(|id| (azlin_proto::ladder::parse_size(&id).unwrap_or(0), id))
        .collect();
    by_size.sort();
    by_size.into_iter().map(|(_, id)| id).collect()
}

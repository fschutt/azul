//! `azctl canary [--bucket azlin-canary] [--loop]`: the storage canary's round
//! ([`azinit::s3d::canary`]) from an operator's computer: a bucket written and verified around the
//! clock, so a store that loses or damages bytes is noticed by us before a customer notices it.
//! Each round writes a few objects whose bytes follow from their keys (any runner checks any
//! object without a ledger), reads back what it wrote, what the round before wrote and a sample
//! of the older objects, checks that the listing still has every object it expects, and deletes
//! what passed the retention. Every round goes into `canary_runs`; the watcher pages on a round
//! with damage (`canary-failed`) and warns when the rounds stop (`canary-stalled`).

use azlin_proto::creds::Perms;

pub use azinit::s3d::canary::{pattern, CanaryOpts, Round};

use super::control::Ctl;

/// One round against `o.bucket` through its block's endpoint, with a credential from the token
/// master ([`azinit::s3d::canary::run_round`]; each block's leader runs the same every 15
/// minutes, M41). Returns the round and the keys it wrote.
pub async fn run_round(
    ctl: &Ctl,
    o: &CanaryOpts,
    previous: &[String],
) -> anyhow::Result<(Round, Vec<String>)> {
    let c = super::verify::client_for(ctl, &o.bucket, "d_canary", Perms::Rw).await?;
    let http = super::testing::http_client();
    azinit::s3d::canary::run_round(&http, &c, o, previous).await
}

/// The round into `canary_runs`, the rows past their time out of it.
pub async fn record(ctl: &Ctl, r: &Round) -> anyhow::Result<()> {
    azinit::s3d::canary::record(&ctl.client, r).await
}

/// The newest rounds from `canary_runs`, for `azctl canary --report`.
pub async fn recent(ctl: &Ctl) -> anyhow::Result<Vec<std::collections::BTreeMap<String, String>>> {
    ctl.rows(
        "select at, bucket, ok, written, verified, lost, wrong, unreadable, detail from canary_runs order by at desc limit 20",
        vec![],
    )
    .await
}

pub fn text(r: &Round) -> String {
    format!(
        "canary {} round {}: {} written, {} read back, {} deleted: {}\n",
        r.bucket,
        r.at.get(),
        r.written,
        r.verified,
        r.deleted,
        if r.ok {
            "ok".to_string()
        } else {
            format!("DAMAGE: {}", r.detail())
        }
    )
}

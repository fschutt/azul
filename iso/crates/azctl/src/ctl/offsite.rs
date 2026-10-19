//! `azctl offsite`: the one-server stage's off-site copy, through the leader's admin endpoint
//! (`status`, `repair` of an object's lost chunks from the copy, `restore` of a new server from
//! the copy), and the operator's own way to the copy for `backup export --offsite`. The copy is
//! any WebDAV server; the client probes it before it writes.

use std::time::Duration;

use azlin_proto::node_toml::OffsiteToml;
use serde_json::{json, Value};

use super::config::CtlConfig;
use super::ops::Ops;
use super::secrets;

/// The off-site target for the operator's uploads: `--to` (with `AZLIN_OFFSITE_USER` and
/// `AZLIN_OFFSITE_PASSWORD`), else the secrets repo's `<env>/offsite.url`, `.user`, `.password`.
pub fn target(cfg: &CtlConfig, env: &str, to: Option<String>) -> anyhow::Result<OffsiteToml> {
    let from_repo = |k: &str| secrets::get(cfg, &format!("{env}/offsite.{k}")).ok();
    let url = to.or_else(|| from_repo("url")).ok_or_else(|| {
        anyhow::anyhow!("no off-site target: --to, or {env}/offsite.url in the secrets repo")
    })?;
    let user = std::env::var("AZLIN_OFFSITE_USER")
        .ok()
        .or_else(|| from_repo("user"));
    let password = std::env::var("AZLIN_OFFSITE_PASSWORD")
        .ok()
        .or_else(|| from_repo("password"));
    Ok(OffsiteToml {
        url: Some(url),
        user,
        password,
    })
}

/// Where the Turso exports go in the copy.
const BACKUPS: &str = "backups/";

/// `backup export --offsite`: the export into the copy's `backups/` (after the probe: the target
/// is a WebDAV server, its base made), then the environment's exports older than its days out of
/// it, the newest always kept. The export's URL and the names deleted.
pub async fn upload_export(
    cfg: &CtlConfig,
    env: &str,
    to: Option<String>,
    name: &str,
    export: Vec<u8>,
    now: i64,
) -> anyhow::Result<(String, Vec<String>)> {
    use azinit::s3d::offsite::{shown_url, DavClient};
    let target = target(cfg, env, to)?;
    let dav = DavClient::new(&target, reqwest::Client::new()).map_err(|e| anyhow::anyhow!(e))?;
    let shown = shown_url(dav.target());
    dav.ready()
        .await
        .map_err(|e| anyhow::anyhow!("{shown}: {e}"))?;
    let at = format!("{BACKUPS}{name}");
    dav.put_bytes(&at, bytes::Bytes::from(export))
        .await
        .map_err(|e| anyhow::anyhow!("{at}: {e}"))?;
    let names = dav
        .list(BACKUPS)
        .await
        .map_err(|e| anyhow::anyhow!("{BACKUPS}: {e}"))?;
    let gone = super::backup::expired(env, &names, now, cfg.backup_keep_days(env));
    for n in &gone {
        dav.delete(&format!("{BACKUPS}{n}"))
            .await
            .map_err(|e| anyhow::anyhow!("{BACKUPS}{n}: {e}"))?;
    }
    Ok((format!("{shown}{at}"), gone))
}

/// `offsite status --node N`: the copier's state on that node.
pub async fn status(ops: &Ops, node: &str) -> anyhow::Result<Value> {
    let n = ops.ctl.node_by_name(node).await?;
    let text = ops
        .admin_get(&n, "/admin/offsite")
        .await
        .map_err(|e| anyhow::anyhow!("{node}: {e}"))?;
    Ok(serde_json::from_str(&text)?)
}

/// `offsite repair --node N --bucket B --key K`: the object's chunks that no longer read come
/// back from the copy.
pub async fn repair(ops: &Ops, node: &str, bucket: &str, key: &str) -> anyhow::Result<Value> {
    let n = ops.ctl.node_by_name(node).await?;
    let body = json!({ "bucket": bucket, "key": key });
    let text = super::sites::admin_post(ops, &n, "/admin/offsite/repair", body).await?;
    Ok(serde_json::from_str(&text)?)
}

/// `offsite restore --node N [--wait]`: the node writes every live object of the copy through
/// its normal write path; with `wait`, until it is done.
pub async fn restore(ops: &Ops, node: &str, wait: bool) -> anyhow::Result<Value> {
    let n = ops.ctl.node_by_name(node).await?;
    super::sites::admin_post(ops, &n, "/admin/offsite/restore", json!({})).await?;
    if !wait {
        return Ok(json!({ "started": true }));
    }
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let text = ops
            .admin_get(&n, "/admin/offsite")
            .await
            .map_err(|e| anyhow::anyhow!("{node}: {e}"))?;
        let v: Value = serde_json::from_str(&text)?;
        let r = v.get("restore").cloned().unwrap_or(Value::Null);
        if r.get("state").and_then(|s| s.as_str()) == Some("done") {
            return Ok(r);
        }
        if let Some(done) = r.get("done") {
            log::info!(
                "restore: {done} of {} objects",
                r.get("total").cloned().unwrap_or(Value::Null)
            );
        }
    }
}

/// The copier's lag from the servers' `/admin/offsite` documents: the worst one a server reports
/// (only the leader copies; the others report none). None when no server copies.
pub fn lag_of(docs: &[Value]) -> Option<i64> {
    docs.iter()
        .filter_map(|d| d.get("lag_secs").and_then(|l| l.as_i64()))
        .max()
}

/// `offsite status`'s text.
pub fn status_text(v: &Value) -> String {
    let get = |k: &str| {
        v.get(k)
            .map(|x| x.to_string())
            .unwrap_or_else(|| "-".into())
    };
    format!(
        "target {}\nlag {} s, {} objects ({} bytes) copied, snapshot {}\nlast error {}\nrestore {}\n",
        get("target"),
        get("lag_secs"),
        get("copied_objects"),
        get("copied_bytes"),
        get("snapshot_index"),
        get("last_error"),
        get("restore")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_takes_the_copiers_lag_from_the_server_that_copies() {
        let docs = vec![
            json!({ "lag_secs": null }),
            json!({ "lag_secs": 120, "updated_at": 1000 }),
            json!({ "error": "unreachable" }),
        ];
        assert_eq!(lag_of(&docs), Some(120));
        assert_eq!(
            lag_of(&[json!({ "lag_secs": null })]),
            None,
            "nobody copies"
        );
        let two = vec![json!({ "lag_secs": 30 }), json!({ "lag_secs": 7200 })];
        assert_eq!(lag_of(&two), Some(7200), "the worst lag counts");
    }
}

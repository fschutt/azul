//! `azctl offsite`: the one-server stage's off-site copy, through the leader's admin endpoint
//! (`status`, `repair` of an object's lost chunks from the copy, `restore` of a new server from
//! the copy), and the operator's own way to the copy for `backup export --offsite`.

use std::time::Duration;

use azlin_proto::node_toml::OffsiteToml;
use serde_json::{json, Value};

use super::config::CtlConfig;
use super::ops::Ops;
use super::secrets;

/// The off-site target for the operator's uploads: `--to` (with `AZLIN_OFFSITE_USER` and
/// `AZLIN_OFFSITE_PASSWORD`), else the secrets repo's `<env>/offsite.url`, `.user`, `.password`,
/// and `.roots` when the target is not under DigiCert's roots.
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
    // a target under another CA than the Storage Box's DigiCert names its roots here (PEM)
    let roots = from_repo("roots").map(|pem| vec![pem]).unwrap_or_default();
    Ok(OffsiteToml {
        url: Some(url),
        user,
        password,
        roots,
    })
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

    fn storage_box() -> OffsiteToml {
        OffsiteToml {
            url: Some("https://u123.your-storagebox.de/azlin/".into()),
            user: Some("u123".into()),
            password: Some("pw".into()),
            roots: Vec::new(),
        }
    }

    /// `node provision` and `server add` write the environment's target into the new node's
    /// node.toml, exactly as the secrets repo names it.
    #[test]
    fn a_new_node_gets_the_environment_s_off_site_target() {
        assert_eq!(for_new_node(Some(storage_box()), false), Ok(storage_box()));
    }

    /// With no target in the secrets repo the command refuses, naming the secrets to set and the
    /// flag that opts out; `--no-offsite` writes no section on purpose (the node then pages
    /// offsite-missing while it leads its metadata group).
    #[test]
    fn a_new_node_without_a_target_is_refused_unless_the_operator_opts_out() {
        let e = for_new_node(None, false).unwrap_err();
        assert!(e.contains("offsite.url") && e.contains("--no-offsite"), "{e}");
        assert_eq!(for_new_node(None, true), Ok(OffsiteToml::default()));
        assert_eq!(
            for_new_node(Some(storage_box()), true),
            Ok(OffsiteToml::default())
        );
    }

    /// A target without its WebDAV login would boot a node whose copier fails on every round:
    /// refused before anything is registered.
    #[test]
    fn a_target_without_its_login_is_refused() {
        for t in [
            OffsiteToml {
                user: None,
                ..storage_box()
            },
            OffsiteToml {
                password: None,
                ..storage_box()
            },
        ] {
            let e = for_new_node(Some(t), false).unwrap_err();
            assert!(e.contains("offsite.user") || e.contains("offsite.password"), "{e}");
        }
    }
}

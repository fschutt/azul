//! The node's own Turso token. Node tokens expire. Before that, the token server's upkeep (or
//! `azctl node token renew`) mints the next one and delivers it sealed through Turso itself, and
//! the old token keeps working until then.
//!
//! Every [`LOOK_EVERY_SECS`] the node reads its newest `node_tokens` row, unseals it with its box
//! key, and takes the token when it lasts longer than the one in use and answers a query. It then
//! carries it on every control request (no restart needed) and stores it in node.toml the same way
//! the admin token is stored, so a reboot starts with it. A token that ends within
//! [`WARN_BEFORE_SECS`] is an `azlin::control_token` event once a day.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::sync::Arc;

use azlin_proto::keys::BoxKey;

use super::admin::ConfigRequest;
use super::Node;

/// How often the node looks for a renewed token.
pub const LOOK_EVERY_SECS: u64 = 600;
/// A token this close to its end is reported every day.
pub const WARN_BEFORE_SECS: i64 = 7 * 86_400;

/// How loud a token ending at `ends` is at `now`: a warning within [`WARN_BEFORE_SECS`], an error
/// on its last day. An expired token cannot read `node_tokens`, so the node can no longer take a
/// renewal by itself; `azctl node token renew` must reach it before that.
pub fn expiry_level(ends: i64, now: i64) -> Option<log::Level> {
    let left = ends.saturating_sub(now);
    if left < 86_400 {
        Some(log::Level::Error)
    } else if left < WARN_BEFORE_SECS {
        Some(log::Level::Warn)
    } else {
        None
    }
}

/// Whether a token ending at `candidate_exp` replaces `current`: only one that lasts longer; a
/// current token without an end (`expiration=never`) is kept.
pub fn takes(current: &str, candidate_exp: Option<i64>) -> bool {
    match (azlin_proto::hrana::jwt_exp(current), candidate_exp) {
        (Some(now_ends), Some(then_ends)) => then_ends > now_ends,
        _ => false,
    }
}

/// A `node_tokens` row's token, unsealed with the node's box key.
pub fn unseal(sealed: &str, box_secret: &BoxKey) -> Result<String, String> {
    let bytes = box_secret
        .unseal_b64(sealed)
        .map_err(|e| format!("the row does not open with this node's key: {e}"))?;
    String::from_utf8(bytes).map_err(|e| format!("not a token: {e}"))
}

/// The node.toml change that keeps `token` across a reboot.
pub fn persist_request(token: &str) -> ConfigRequest {
    ConfigRequest {
        id: super::admin::request_id(),
        control_token: Some(token.to_string()),
        ..Default::default()
    }
}

/// One look: the newest row, taken when it lasts longer and answers. `Ok(Some(exp))` when the
/// node switched.
async fn look(node: &Node) -> Result<Option<i64>, String> {
    let Some(client) = node.control.client() else {
        return Ok(None);
    };
    let current = client.token().unwrap_or_default();
    let rows = client
        .query(
            "select sealed, not_after from node_tokens where node_id = ? order by not_after desc limit 1",
            azlin_proto::args![node.node_id as i64],
        )
        .await;
    let rows = match rows {
        Ok(rows) => rows,
        // a database before `schema apply` made the table: nothing to renew from
        Err(azlin_proto::hrana::HranaError::Stmt(msg, _)) if msg.contains("no such table") => {
            return Ok(None)
        }
        Err(e) => return Err(e.to_string()),
    };
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let box_secret = BoxKey(node.cfg.seed.box_secret());
    let candidate = unseal(&row.str("sealed"), &box_secret)?;
    let exp = azlin_proto::hrana::jwt_exp(&candidate);
    if candidate == current || !takes(&current, exp) {
        return Ok(None);
    }
    // it must answer before the node relies on it
    let probe = azlin_proto::hrana::Client::new(
        client.http().clone(),
        client.base_url(),
        Some(candidate.clone()),
    );
    probe
        .query("select 1", vec![])
        .await
        .map_err(|e| format!("the renewed token does not answer: {e}"))?;
    client.set_token(Some(candidate.clone()));
    if let Err(e) = super::admin::persist(&node.admin.persist, &persist_request(&candidate)).await {
        log::warn!(target: "azlin::control_token", "the renewed token is in use but not in node.toml: {e}");
    }
    Ok(exp)
}

/// The node's loop (spawned by `s3d::start` when it has a control plane).
pub async fn token_loop(node: Arc<Node>) {
    let mut warned_day = -1;
    let mut last_error: Option<String> = None;
    loop {
        match look(&node).await {
            Ok(Some(exp)) => {
                let until = azlin_proto::time::rfc3339(exp);
                log::warn!(target: "azlin::control_token", "renewed Turso token in use, until {until}");
                last_error = None;
            }
            Ok(None) => last_error = None,
            Err(e) => {
                if last_error.as_deref() != Some(e.as_str()) {
                    log::warn!(target: "azlin::control_token", "{e}");
                }
                last_error = Some(e);
            }
        }
        let now = crate::util::now();
        let ends = node
            .control
            .client()
            .and_then(|c| c.token())
            .and_then(|t| azlin_proto::hrana::jwt_exp(&t));
        if let Some(ends) = ends {
            let day = now.div_euclid(86_400);
            if let Some(level) = expiry_level(ends, now) {
                // a warning once a day; the last day's error every pass (10 minutes)
                if day != warned_day || level == log::Level::Error {
                    warned_day = day;
                    let days = ends.saturating_sub(now).div_euclid(86_400);
                    log::log!(target: "azlin::control_token", level, "the node's Turso token ends in {days} days and none newer is in node_tokens: `azctl node token renew`");
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(LOOK_EVERY_SECS)).await;
    }
}

#[cfg(test)]
mod tests {
    use azlin_proto::keys::{seal_to_b64, Seed};
    use azlin_proto::node_toml::NodeToml;

    use super::*;

    fn jwt(exp: Option<i64>) -> String {
        let claims = match exp {
            Some(e) => format!(r#"{{"iat":1,"exp":{e},"id":"db"}}"#),
            None => r#"{"iat":1,"id":"db"}"#.to_string(),
        };
        format!("h.{}.s", azlin_proto::b64url(claims.as_bytes()))
    }

    #[test]
    fn a_token_near_its_end_is_a_warning_and_on_its_last_day_an_error() {
        // An expired token cannot read node_tokens any more, so the node can never take a
        // renewal by itself: the last day must page, not just warn.
        let day = 86_400;
        assert_eq!(expiry_level(100 * day, 0), None);
        assert_eq!(expiry_level(6 * day, 0), Some(log::Level::Warn));
        assert_eq!(expiry_level(day - 1, 0), Some(log::Level::Error));
        assert_eq!(expiry_level(-5, 0), Some(log::Level::Error), "ended");
    }

    #[test]
    fn a_token_is_taken_only_when_it_lasts_longer() {
        let current = jwt(Some(1_000));
        assert!(takes(&current, Some(2_000)));
        assert!(!takes(&current, Some(900)), "an older one, replayed");
        assert!(!takes(&current, Some(1_000)));
        assert!(
            !takes(&current, None),
            "a candidate without exp is not judged"
        );
        assert!(
            !takes(&jwt(None), Some(2_000)),
            "a token that never ends is kept"
        );
    }

    #[test]
    fn a_row_opens_with_this_nodes_key_alone() {
        let seed = Seed::generate();
        let mine = BoxKey(seed.box_secret());
        let (_, box_pub) = seed.public_keys();
        let sealed = seal_to_b64(&box_pub, b"eyJnew").unwrap();
        assert_eq!(unseal(&sealed, &mine).unwrap(), "eyJnew");
        let other = BoxKey::generate();
        assert!(unseal(&sealed, &other).is_err());
    }

    #[test]
    fn the_renewed_token_reaches_node_toml_and_nothing_else_changes() {
        let n = NodeToml {
            node_id: 4,
            seed: Seed::generate(),
            control_token: "eyJold".into(),
            control_url: None,
            admin_token_sha256: Some("ab".repeat(32)),
            admin_token_set_at: None,
            master_keys: vec!["g0:AAAA".into()],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Default::default(),
            data_dirs: vec![],
            bind: None,
            dev: Default::default(),
            iroh: Default::default(),
            tls: Default::default(),
            firewall: Default::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
        };
        let req = persist_request("eyJnew");
        assert!(!req.id.is_empty());
        assert_eq!(req.control_token.as_deref(), Some("eyJnew"));
        assert_eq!(
            (req.admin_token_sha256.as_ref(), req.master_keys.as_ref()),
            (None, None)
        );
        let after = NodeToml::parse(&req.apply(&n.to_toml()).unwrap()).unwrap();
        assert_eq!(after.control_token, "eyJnew");
        assert_eq!(after.admin_token_sha256, n.admin_token_sha256);
        assert_eq!((after.node_id, after.master_keys), (4, n.master_keys));
    }
}

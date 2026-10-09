//! The node's own Turso token (§4.9 "Node Turso tokens": they end; the next one is minted before
//! that by the token server's upkeep or `azctl node token renew`, delivered sealed through Turso
//! itself, and the old one keeps working until then).
//!
//! Every [`LOOK_EVERY_SECS`] the node reads its newest `node_tokens` row, unseals it with its box
//! key, and takes the token when it lasts longer than the one in use and answers a query. It then
//! carries it on every control request (no restart) and persists it into node.toml the way the
//! admin token is (§4.8 "node.toml changes at runtime"), so a reboot starts with it. A token that
//! ends within [`WARN_BEFORE_SECS`] is an `azlin::control_token` event once a day.

use std::sync::Arc;

use azlin_proto::keys::BoxKey;

use super::admin::ConfigRequest;
use super::Node;

/// How often the node looks for a renewed token.
pub const LOOK_EVERY_SECS: u64 = 600;
/// A token this close to its end is reported every day.
pub const WARN_BEFORE_SECS: i64 = 7 * 86_400;

/// Whether a token ending at `candidate_exp` replaces `current`: only one that lasts longer; a
/// current token without an end (`expiration=never`) is kept.
pub fn takes(current: &str, candidate_exp: Option<i64>) -> bool {
    todo!("takes({}, {candidate_exp:?})", current.len())
}

/// A `node_tokens` row's token, unsealed with the node's box key.
pub fn unseal(sealed: &str, box_secret: &BoxKey) -> Result<String, String> {
    todo!("unseal({}, {})", sealed.len(), box_secret.public_b64())
}

/// The node.toml change that keeps `token` across a reboot.
pub fn persist_request(token: &str) -> ConfigRequest {
    todo!("persist_request({})", token.len())
}

/// The node's loop (spawned by `s3d::start` when it has a control plane).
pub async fn token_loop(node: Arc<Node>) {
    todo!("token_loop({})", node.name)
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
            master_keys: vec!["g0:AAAA".into()],
            net: vec![],
            dns: vec![],
            ntp: vec![],
            ports: Default::default(),
            data_dirs: vec![],
            bind: None,
            dev: Default::default(),
            iroh: Default::default(),
            tls: Default::default(),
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

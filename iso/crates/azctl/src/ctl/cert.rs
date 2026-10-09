//! `azctl cert issue|renew|status|import` (D13, §7.1, §4.9 "Public TLS cert"): the environment's
//! wildcard certificate (`*.<domain>` and `<domain>`), from Let's Encrypt over ACME DNS-01 at
//! Cloudflare ([`super::acme`]), or brought along (`import`, e.g. from certbot). It goes into
//! `tls_certs` once per block, its key sealed to that block (§4.7); the nodes serve it from their
//! next poll on. Renewal is due after two thirds of the certificate's life.

use azlin_proto::control::Block;
use azlin_proto::hrana::Stmt;
use serde::Serialize;

/// The names the environment's certificate covers: the wildcard for every block and node name
/// (`b1.<domain>`, `n1.<domain>`) and the domain itself.
pub fn cert_names(domain: &str) -> Vec<String> {
    todo!("cert_names({domain})")
}

/// One `tls_certs` row per block: the chain as it is, the key (PEM) sealed to that block's
/// `box_pubkey`.
pub fn seal_rows(
    blocks: &[Block],
    chain_pem: &str,
    key_pem: &str,
    not_after: i64,
) -> anyhow::Result<Vec<Stmt>> {
    todo!(
        "seal_rows({}, {}, {}, {not_after})",
        blocks.len(),
        chain_pem.len(),
        key_pem.len()
    )
}

/// What `cert status` shows for one block.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CertState {
    pub block: String,
    /// None: the block has no certificate.
    pub not_before: Option<i64>,
    pub not_after: Option<i64>,
    pub days_left: Option<i64>,
    /// Two thirds of its life are over (or there is none): `cert renew` issues.
    pub due: bool,
}

/// The state of every block's certificate at `now` (`rows`: block id -> chain PEM).
pub fn states(blocks: &[Block], rows: &[(i64, String)], now: i64) -> Vec<CertState> {
    todo!("states({}, {}, {now})", blocks.len(), rows.len())
}

#[cfg(test)]
mod tests {
    use azlin_proto::hrana::Value;
    use azlin_proto::keys::BoxKey;

    use super::*;

    fn block(id: i64, key: &BoxKey) -> Block {
        Block {
            id,
            name: format!("b{id}"),
            endpoint: format!("https://b{id}.s3-trial.azlin.io"),
            box_pubkey: key.public_b64(),
            k: 1,
            m: 0,
            created_at: 0,
            backend: "local".into(),
        }
    }

    fn text(v: &Value) -> String {
        match v {
            Value::Text(s) => s.clone(),
            other => panic!("not text: {other:?}"),
        }
    }

    #[test]
    fn the_certificate_covers_the_domain_and_its_wildcard() {
        assert_eq!(
            cert_names("s3-trial.azlin.io"),
            vec![
                "*.s3-trial.azlin.io".to_string(),
                "s3-trial.azlin.io".to_string()
            ]
        );
    }

    #[test]
    fn every_block_gets_the_certificate_with_the_key_sealed_to_that_block_alone() {
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2)];
        let key_pem = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
        let stmts = seal_rows(&blocks, "CHAIN", key_pem, 1_798_588_800).unwrap();
        assert_eq!(stmts.len(), 2);
        for (stmt, key) in stmts.iter().zip([&k1, &k2]) {
            assert!(stmt.sql.contains("tls_certs"), "{}", stmt.sql);
            let sealed = text(&stmt.args[2]);
            assert_eq!(key.unseal_b64(&sealed).unwrap(), key_pem.as_bytes());
            assert_eq!(text(&stmt.args[1]), "CHAIN");
        }
        let other = text(&stmts[1].args[2]);
        assert!(
            k1.unseal_b64(&other).is_err(),
            "block 1 cannot open block 2's key"
        );
    }

    #[test]
    fn a_block_without_a_certificate_or_two_thirds_into_its_life_is_due() {
        let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
        let blocks = vec![block(1, &k1), block(2, &k2)];
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(vec!["*.s3-trial.azlin.io".to_string()]).unwrap();
        p.not_before = rcgen::date_time_ymd(2026, 10, 1);
        p.not_after = rcgen::date_time_ymd(2026, 12, 30);
        let pem = p.self_signed(&key).unwrap().pem();
        let day = 86_400;
        let (nb, na) = (1_790_812_800, 1_798_588_800);
        let early = states(&blocks, &[(1, pem.clone())], nb + 10 * day);
        assert_eq!(early[0].not_after, Some(na));
        assert_eq!(early[0].not_before, Some(nb));
        assert_eq!(early[0].days_left, Some(80));
        assert!(!early[0].due);
        assert!(early[1].due && early[1].not_after.is_none(), "b2 has none");
        let late = states(&blocks, &[(1, pem)], nb + 61 * day);
        assert!(late[0].due, "60 of 90 days are over");
    }
}

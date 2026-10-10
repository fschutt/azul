//! `azctl dns failover enable|disable|status` (D36, §7.12): the failover domain switched on and off,
//! planned first (`--dry-run`) like every command that changes something. On means: every node has
//! an A record `n<ID>.<failover domain>` at Hetzner DNS, every block a certificate for the domain
//! (`tls_domain_certs`), and the signed `node_config` row `failover_domain` names it, so the
//! credential refresh lists the nodes' URLs there.

use serde::Serialize;

use super::cert::CertState;

/// What `dns failover status` shows, and what `enable` and `disable` plan from.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FailoverStatus {
    pub domain: String,
    /// `hetzner.failover_zone_id`: the domain's zone at Hetzner DNS.
    pub zone_id: Option<String>,
    /// Whether `hetzner.dns_token` is set.
    pub dns_token: bool,
    /// The `node_config` value of `failover_domain` (none: no row; empty: off).
    pub node_config: Option<String>,
    /// Whether refreshes name the failover domain now (the row holds the domain).
    pub on: bool,
    /// The node records `lb sync` wants there, and how many Hetzner DNS has (none: not asked).
    pub records_wanted: usize,
    pub records_present: Option<usize>,
    /// Every block's failover certificate.
    pub certs: Vec<CertState>,
}

/// The steps of `enable`, in order, or why it cannot run. The records and the certificate come
/// first: a client told about the failover domain must find its names and a certificate there.
pub fn enable_steps(st: &FailoverStatus, env: &str) -> Result<Vec<String>, String> {
    let _ = (st, env);
    Ok(Vec::new())
}

/// The steps of `disable`: the refresh stops naming the domain; records and certificates stay.
pub fn disable_steps(st: &FailoverStatus) -> Vec<String> {
    let _ = st;
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> FailoverStatus {
        FailoverStatus {
            domain: "azlin-dns-failover.com".into(),
            zone_id: Some("fz1".into()),
            dns_token: true,
            node_config: None,
            on: false,
            records_wanted: 3,
            records_present: Some(0),
            certs: vec![CertState {
                block: "b1".into(),
                not_before: None,
                not_after: None,
                days_left: None,
                due: true,
            }],
        }
    }

    fn position(steps: &[String], needle: &str) -> usize {
        steps
            .iter()
            .position(|s| s.contains(needle))
            .unwrap_or_else(|| panic!("no step with {needle}: {steps:#?}"))
    }

    #[test]
    fn enabling_puts_the_records_and_the_certificate_in_place_before_clients_are_told() {
        let steps = enable_steps(&status(), "trial").unwrap();
        let records = position(&steps, "A record");
        let cert = position(&steps, "certificate");
        let told = position(&steps, "node_config failover_domain");
        assert!(records < cert && cert < told, "{steps:#?}");
        assert!(steps[told].contains("azlin-dns-failover.com"), "{steps:#?}");
    }

    #[test]
    fn enabling_without_the_zone_or_the_token_says_which_secret_to_set() {
        let mut st = status();
        st.zone_id = None;
        let e = enable_steps(&st, "trial").unwrap_err();
        assert!(e.contains("trial/hetzner.failover_zone_id"), "{e}");
        let mut st = status();
        st.dns_token = false;
        let e = enable_steps(&st, "trial").unwrap_err();
        assert!(e.contains("trial/hetzner.dns_token"), "{e}");
        let mut st = status();
        st.domain = "not a domain".into();
        assert!(enable_steps(&st, "trial").is_err());
    }

    #[test]
    fn enabling_what_is_already_in_place_says_so_and_asks_for_nothing_new() {
        let mut st = status();
        st.records_present = Some(3);
        st.certs[0].not_after = Some(2_000_000_000);
        st.certs[0].due = false;
        st.on = true;
        st.node_config = Some("azlin-dns-failover.com".into());
        let steps = enable_steps(&st, "trial").unwrap();
        assert!(
            steps[position(&steps, "certificate")].contains("fresh"),
            "{steps:#?}"
        );
        assert!(
            steps[position(&steps, "node_config failover_domain")].contains("already on"),
            "{steps:#?}"
        );
    }

    #[test]
    fn disabling_stops_the_refresh_naming_the_domain_and_keeps_records_and_certificates() {
        let mut st = status();
        st.on = true;
        st.node_config = Some("azlin-dns-failover.com".into());
        let steps = disable_steps(&st);
        assert!(
            steps
                .first()
                .is_some_and(|s| s.contains("node_config failover_domain = \"\"")),
            "{steps:#?}"
        );
        assert!(steps.iter().any(|s| s.contains("kept")), "{steps:#?}");
        let off = disable_steps(&status());
        assert!(off.iter().any(|s| s.contains("already off")), "{off:#?}");
    }
}

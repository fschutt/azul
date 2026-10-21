//! Certificate Transparency: is there a certificate for our names that we did not ask for?
//!
//! Every publicly trusted certificate is logged. The watcher asks crt.sh once a day for the
//! unexpired certificates of each domain in `tls_domains` and keeps them in `ct_certs`, marked
//! known when their serial is one of ours (`tls_certs`, `tls_node_certs`) or when they were logged
//! before the watcher first looked. An unknown one pages (`cert-unknown`): it is the first sign of
//! a stolen challenge or a mis-issuing CA, and nothing else in the stack would notice it.

use std::collections::HashSet;

use serde_json::Value;

use crate::hrana::Stmt;

/// One certificate as the CT logs list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtEntry {
    /// The serial number: lower-case hex without leading zeros, as [`cert_serial`] gives it.
    pub serial: String,
    /// The names it covers, comma separated.
    pub names: String,
    /// The issuing CA's name.
    pub issuer: String,
    /// Unix seconds.
    pub not_before: i64,
    pub not_after: i64,
}

/// The entries of a crt.sh JSON answer (`?q=%.<domain>&output=json`); malformed ones are skipped.
pub fn parse_crtsh(answer: &Value) -> Vec<CtEntry> {
    let _ = answer;
    Vec::new()
}

/// The serial number of a DER certificate, lower-case hex without leading zeros.
pub fn cert_serial(der: &[u8]) -> Option<String> {
    let _ = der;
    None
}

/// The serials of every certificate in `pems` (chains included).
pub fn serials_of(pems: &[String]) -> HashSet<String> {
    let _ = pems;
    HashSet::new()
}

/// The statements that record `entries` at `now`: unexpired ones only, known when their serial
/// is in `ours` or they were valid before `baseline` (the watcher's first look). A certificate
/// once known stays known.
pub fn record_stmts(
    entries: &[CtEntry],
    ours: &HashSet<String>,
    baseline: i64,
    now: i64,
) -> Vec<Stmt> {
    let _ = (entries, ours, baseline, now);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-signed P-256 certificate for `n1.s3.example.org`, serial
    /// 0a1b2c3d4e5f60718293a4b5c6d7e8f9 (made with openssl for this test).
    const PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBiTCCAS+gAwIBAgIQChssPU5fYHGCk6S1xtfo+TAKBggqhkjOPQQDAjAcMRow
GAYDVQQDDBFuMS5zMy5leGFtcGxlLm9yZzAeFw0yNjEwMjExNzQyMTZaFw0zNjEw
MTgxNzQyMTZaMBwxGjAYBgNVBAMMEW4xLnMzLmV4YW1wbGUub3JnMFkwEwYHKoZI
zj0CAQYIKoZIzj0DAQcDQgAER8LaBxss8ZI623rQVRBcTONwtTtSgO/wiReMiV/2
Fs7DLSkpPRzoOOe2RPiQy/9TOiLTwiX9d8njVaIgIGLypqNTMFEwHQYDVR0OBBYE
FMSL5Z0vNJf/04GtH8M1eGFHfNW9MB8GA1UdIwQYMBaAFMSL5Z0vNJf/04GtH8M1
eGFHfNW9MA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDSAAwRQIgLmBgY8ya
zVC7bHM01T//cA+Jx/luOVo0EgH1Isze5twCIQD+ehn7yncQu+N91XMwVBXDnaHR
AKv4lQ8zTQwbcRMaWg==
-----END CERTIFICATE-----
";

    #[test]
    fn our_serials_come_out_of_the_certificates_we_hold() {
        let der = crate::der::pem_blocks(PEM, "CERTIFICATE").unwrap().remove(0);
        assert_eq!(
            cert_serial(&der).as_deref(),
            Some("a1b2c3d4e5f60718293a4b5c6d7e8f9")
        );
        let ours = serials_of(&[PEM.to_string(), "not a pem".to_string()]);
        assert!(ours.contains("a1b2c3d4e5f60718293a4b5c6d7e8f9"), "{ours:?}");
        assert_eq!(ours.len(), 1);
    }

    #[test]
    fn crt_sh_entries_read_with_their_serial_in_our_form() {
        let answer = serde_json::json!([
            {"issuer_name": "C=US, O=Let's Encrypt, CN=E7", "name_value": "n1.s3.example.org\nb1.s3.example.org",
             "serial_number": "0A1B2C3D4E5F60718293A4B5C6D7E8F9", "not_before": "2026-10-01T12:00:00",
             "not_after": "2026-12-30T12:00:00"},
            {"issuer_name": "x", "name_value": "y", "serial_number": "", "not_before": "bad", "not_after": "bad"}
        ]);
        let e = parse_crtsh(&answer);
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!(e[0].serial, "a1b2c3d4e5f60718293a4b5c6d7e8f9");
        assert_eq!(e[0].names, "n1.s3.example.org,b1.s3.example.org");
        assert!(e[0].not_after > e[0].not_before);
    }

    #[test]
    fn a_certificate_we_did_not_issue_is_recorded_unknown_and_ours_or_older_ones_known() {
        let now = crate::time::parse_iso("2026-10-21T00:00:00Z").unwrap();
        let entry = |serial: &str, before: &str| CtEntry {
            serial: serial.into(),
            names: "n1.s3.example.org".into(),
            issuer: "CN=E7".into(),
            not_before: crate::time::parse_iso(before).unwrap(),
            not_after: now + 30 * 86_400,
        };
        let ours: HashSet<String> = ["aa".to_string()].into();
        let baseline = crate::time::parse_iso("2026-10-10T00:00:00Z").unwrap();
        let mut expired = entry("dd", "2026-07-01T00:00:00Z");
        expired.not_after = now - 1;
        let stmts = record_stmts(
            &[
                entry("aa", "2026-10-15T00:00:00Z"),
                entry("bb", "2026-10-01T00:00:00Z"),
                entry("cc", "2026-10-15T00:00:00Z"),
                expired,
            ],
            &ours,
            baseline,
            now,
        );
        assert_eq!(stmts.len(), 3, "the expired one is not recorded");
        let known = |serial: &str| {
            let s = stmts
                .iter()
                .find(|s| s.args.first() == Some(&crate::hrana::Value::from(serial)))
                .expect(serial);
            s.args.iter().any(|a| *a == crate::hrana::Value::Integer(1))
        };
        assert!(known("aa"), "ours");
        assert!(known("bb"), "valid before the first look");
        assert!(!known("cc"), "issued since, not ours: unknown");
        assert!(stmts[0].sql.contains("known = max(known, excluded.known)"));
    }
}

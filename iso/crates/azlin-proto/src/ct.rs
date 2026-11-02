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

/// crt.sh's query for every certificate under `domain` that has not expired.
pub fn crtsh_url(domain: &str) -> String {
    format!("https://crt.sh/?q=%25.{domain}&output=json&exclude=expired")
}

/// A serial as hex in one form: lower case, without leading zeros.
fn normal_serial(hex: &str) -> Option<String> {
    let h = hex.trim().to_ascii_lowercase();
    if h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let t = h.trim_start_matches('0');
    Some(if t.is_empty() {
        "0".into()
    } else {
        t.to_string()
    })
}

/// The entries of a crt.sh JSON answer (`?q=%.<domain>&output=json`). An answer that is not the
/// list, or an entry that does not read (K5), fails the check: skipped, the one certificate that
/// matters (a forged one) could be the entry that was dropped, and the check would still count as
/// run.
pub fn parse_crtsh(answer: &Value) -> Result<Vec<CtEntry>, String> {
    let Some(list) = answer.as_array() else {
        return Err("crt.sh's answer is not a list of certificates".into());
    };
    let mut out = Vec::with_capacity(list.len());
    for (i, e) in list.iter().enumerate() {
        match crtsh_entry(e) {
            Some(c) => out.push(c),
            None => {
                let field = |k: &str| e.get(k).and_then(|v| v.as_str()).unwrap_or("");
                return Err(format!(
                    "crt.sh's entry {i} does not read (serial {:?}, not_before {:?})",
                    field("serial_number"),
                    field("not_before")
                ));
            }
        }
    }
    Ok(out)
}

/// One entry of a crt.sh answer; none when it does not read.
fn crtsh_entry(e: &Value) -> Option<CtEntry> {
    let field = |k: &str| e.get(k).and_then(|v| v.as_str()).unwrap_or("");
    Some(CtEntry {
        serial: normal_serial(field("serial_number"))?,
        names: field("name_value")
            .split('\n')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(","),
        issuer: field("issuer_name").to_string(),
        not_before: crate::time::parse_iso(field("not_before"))?,
        not_after: crate::time::parse_iso(field("not_after"))?,
    })
}

/// The serial number of a DER certificate, lower-case hex without leading zeros.
pub fn cert_serial(der: &[u8]) -> Option<String> {
    let (_, cert) = crate::der::expect(der, 0x30)?;
    let (_, tbs) = crate::der::expect(cert, 0x30)?;
    let mut rest = tbs;
    // the explicit [0] version, present in every v3 certificate
    if rest.first() == Some(&0xa0) {
        let (n, _) = crate::der::tlv(rest)?;
        rest = rest.get(n..)?;
    }
    let (_, serial) = crate::der::expect(rest, 0x02)?;
    normal_serial(&crate::hex(serial))
}

/// The serials of every certificate in `pems` (chains included).
pub fn serials_of(pems: &[String]) -> HashSet<String> {
    pems.iter()
        .filter_map(|p| crate::der::pem_blocks(p, "CERTIFICATE"))
        .flatten()
        .filter_map(|der| cert_serial(&der))
        .collect()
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
    use crate::hrana::Value;
    entries
        .iter()
        .filter(|e| e.not_after > now)
        .map(|e| {
            let known = ours.contains(&e.serial) || e.not_before < baseline;
            Stmt::new(
                "insert into ct_certs(serial, names, issuer, not_before, not_after, seen_at, known) \
                 values(?, ?, ?, ?, ?, ?, ?) on conflict(serial) do update set \
                 known = max(known, excluded.known), not_after = excluded.not_after",
                vec![
                    Value::from(e.serial.as_str()),
                    Value::from(e.names.as_str()),
                    Value::from(e.issuer.as_str()),
                    Value::Integer(e.not_before),
                    Value::Integer(e.not_after),
                    Value::Integer(now),
                    Value::Integer(i64::from(known)),
                ],
            )
        })
        .collect()
}

/// The statements that mark every recorded certificate whose serial is in `ours` known: a
/// certificate we got after crt.sh listed it.
pub fn known_stmts(ours: &HashSet<String>) -> Vec<Stmt> {
    ours.iter()
        .map(|s| {
            Stmt::new(
                "update ct_certs set known = 1 where serial = ?",
                crate::args![s.as_str()],
            )
        })
        .collect()
}

/// The CT check runs once a day: crt.sh is a free public service, and a mis-issued certificate
/// is worth a page within a day, not within minutes.
pub const CT_INTERVAL_SECS: crate::units::Secs = crate::units::Secs::new(86_400);

/// The baseline when a CT check is due at `now` (the watcher's first look, or `now` itself before
/// it ever looked), none when the last one ran less than [`CT_INTERVAL_SECS`] ago.
pub async fn due<H: crate::hrana::HttpPost>(
    db: &crate::hrana::Client<H>,
    now: i64,
) -> Result<Option<i64>, crate::hrana::HranaError> {
    let rows = db
        .query(
            "select baseline, last_run from ct_state where id = 1",
            vec![],
        )
        .await?;
    Ok(match rows.first() {
        None => Some(now),
        Some(r) if now.saturating_sub(r.i64("last_run")) >= CT_INTERVAL_SECS.to_i64() => {
            Some(r.i64("baseline"))
        }
        Some(_) => None,
    })
}

/// The domains our certificates are for: the signed `tls_domains` node setting.
pub async fn domains<H: crate::hrana::HttpPost>(
    db: &crate::hrana::Client<H>,
) -> Result<Vec<String>, crate::hrana::HranaError> {
    let rows = db
        .query(
            "select value from node_config where key = ?",
            crate::args![crate::acme::node::TLS_DOMAINS_KEY],
        )
        .await?;
    Ok(rows
        .first()
        .map(|r| crate::acme::node::parse_domains(&r.str("value")))
        .unwrap_or_default())
}

/// The serials of the certificates we hold: every block's and every node's.
pub async fn our_serials<H: crate::hrana::HttpPost>(
    db: &crate::hrana::Client<H>,
) -> Result<HashSet<String>, crate::hrana::HranaError> {
    let mut pems = Vec::new();
    for sql in [
        "select cert_pem from tls_certs",
        "select cert_pem from tls_node_certs",
    ] {
        pems.extend(
            db.query(sql, vec![])
                .await?
                .iter()
                .map(|r| r.str("cert_pem")),
        );
    }
    Ok(serials_of(&pems))
}

/// Records one check's `entries` at `now` and that it ran.
pub async fn record<H: crate::hrana::HttpPost>(
    db: &crate::hrana::Client<H>,
    entries: &[CtEntry],
    ours: &HashSet<String>,
    baseline: i64,
    now: i64,
) -> Result<(), crate::hrana::HranaError> {
    let mut stmts = record_stmts(entries, ours, baseline, now);
    stmts.extend(known_stmts(ours));
    stmts.push(Stmt::new(
        "insert into ct_state(id, baseline, last_run) values(1, ?, ?) \
         on conflict(id) do update set last_run = excluded.last_run",
        crate::args![baseline, now],
    ));
    for chunk in stmts.chunks(40) {
        db.execute_many(chunk).await?;
    }
    Ok(())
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
        let der = crate::der::pem_blocks(PEM, "CERTIFICATE")
            .unwrap()
            .remove(0);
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
             "not_after": "2026-12-30T12:00:00"}
        ]);
        let e = parse_crtsh(&answer).unwrap();
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!(e[0].serial, "a1b2c3d4e5f60718293a4b5c6d7e8f9");
        assert_eq!(e[0].names, "n1.s3.example.org,b1.s3.example.org");
        assert!(e[0].not_after > e[0].not_before);
    }

    /// K5 (TESTREVIEW27): an answer of crt.sh that is not the list, or with an entry that does
    /// not read, fails the check (the watcher records no run). Before the fix such entries were
    /// dropped, a non-list answer read as "no certificates", and the check counted as done: a
    /// forged certificate in the dropped entry was never seen.
    #[test]
    fn an_unreadable_crtsh_answer_fails_the_check() {
        let good = serde_json::json!({"issuer_name": "C=US, O=Let's Encrypt, CN=E7",
            "name_value": "n1.s3.example.org", "serial_number": "0A1B",
            "not_before": "2026-10-01T12:00:00", "not_after": "2026-12-30T12:00:00"});
        assert_eq!(
            parse_crtsh(&serde_json::json!([good.clone()])).map(|e| e.len()),
            Ok(1)
        );
        let broken = serde_json::json!({"issuer_name": "x", "name_value": "evil.s3.example.org",
            "serial_number": "", "not_before": "bad", "not_after": "bad"});
        let r = parse_crtsh(&serde_json::json!([good, broken]));
        assert!(
            r.is_err(),
            "K5: an entry that does not read was dropped: {r:?}"
        );
        for not_a_list in [
            serde_json::json!({"error": "rate limited"}),
            serde_json::json!("<html>"),
            serde_json::Value::Null,
        ] {
            assert!(
                parse_crtsh(&not_a_list).is_err(),
                "K5: {not_a_list} reads as no certificates"
            );
        }
        // an empty list is an answer: no certificate is logged for the domain
        assert_eq!(parse_crtsh(&serde_json::json!([])), Ok(Vec::new()));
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
            s.args.contains(&crate::hrana::Value::Integer(1))
        };
        assert!(known("aa"), "ours");
        assert!(known("bb"), "valid before the first look");
        assert!(!known("cc"), "issued since, not ours: unknown");
        assert!(stmts[0].sql.contains("known = max(known, excluded.known)"));
    }
}

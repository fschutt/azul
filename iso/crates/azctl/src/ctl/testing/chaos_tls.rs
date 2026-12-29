//! The chaos scenarios of the nodes' own certificates, against the local stack's mock CA
//! (`azctl dev up` starts it and turns the renewal on): the whole loop end to end (`tls-renewal`)
//! and its three faults - the CA down (`tls-ca-down`), a challenge that fails
//! (`tls-bad-challenge`), a request that does not verify (`tls-bad-csr`). Each fault must fail the
//! order once and loudly (a `tls_renew` error of the token server, the order's row `failed`), keep
//! the node serving the certificate it has, leave no TXT record behind, and heal once the fault is
//! gone. `tls-pin-mismatch` puts a certificate of a CA the node does not pin in front of its control plane.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use azlin_proto::args;
use serde_json::{json, Value};

use super::chaos::Ctx;
use super::dev_helpers as dh;
use super::Suite;
use crate::ctl::control::Ctl;
use crate::ctl::dev::DevNode;
use crate::ctl::testing::acme_mock::{ACME_PORT, LOCAL_DOMAIN};

const DAY: i64 = 86_400;

fn mock_url(path: &str) -> String {
    format!(
        "http://127.0.0.1:{}{path}",
        crate::ctl::dev::port(ACME_PORT)
    )
}

/// Switches the mock CA's faults (`down`, `corrupt_dns`, `pending`; the rest off).
async fn faults(cx: &Ctx, f: Value) -> Result<(), String> {
    let r = cx
        .target
        .http
        .post(mock_url("/mock/faults"))
        .json(&f)
        .send()
        .await
        .map_err(|e| format!("the mock CA: {e}"))?;
    if r.status().is_success() {
        Ok(())
    } else {
        Err(format!("the mock CA's faults: {}", r.status()))
    }
}

/// What the harness reads of the mock's state.
#[derive(Debug, serde::Deserialize)]
struct MockState {
    /// Certificates issued.
    issued: u64,
    /// TXT records left in the challenge zone.
    records: Vec<Value>,
}

/// The mock's state; an error when it does not answer or its answer does not read (a mock that
/// did not answer left no record behind and issued nothing, RF11).
async fn mock_state(cx: &Ctx) -> Result<MockState, String> {
    let r = cx
        .target
        .http
        .get(mock_url("/mock/state"))
        .send()
        .await
        .map_err(|e| format!("the mock CA: {e}"))?;
    r.json()
        .await
        .map_err(|e| format!("the mock CA's state: {e}"))
}

/// `tls_node_certs` by node: the end entity's SHA-256 (hex) and `not_after`; an error when
/// Turso does not answer or a row holds no certificate.
async fn cert_rows(ctl: &Ctl) -> Result<BTreeMap<i64, (String, i64)>, String> {
    let rows = ctl
        .client
        .query(
            "select node_id, cert_pem, not_after from tls_node_certs",
            vec![],
        )
        .await
        .map_err(|e| format!("tls_node_certs: {e}"))?;
    let mut out = BTreeMap::new();
    for r in rows.iter() {
        let der = azlin_proto::der::pem_blocks(&r.str("cert_pem"), "CERTIFICATE")
            .and_then(|b| b.into_iter().next())
            .ok_or_else(|| format!("node {}: a row without a certificate", r.i64("node_id")))?;
        let fp = azlin_proto::hex(&azlin_proto::sha256(&der));
        out.insert(r.i64("node_id"), (fp, r.i64("not_after")));
    }
    Ok(out)
}

/// A node's `acme_orders` row: phase, transient attempts, error; none without one. A read that
/// fails is an error, never "no order" (K5: a check passed when Turso could not be read).
async fn order_row(ctl: &Ctl, node: i64) -> Result<Option<(String, i64, Option<String>)>, String> {
    let rows = ctl
        .client
        .query(
            "select phase, attempts, error from acme_orders where node_id = ?",
            args![node],
        )
        .await
        .map_err(|e| format!("acme_orders does not read: {e}"))?;
    Ok(rows
        .first()
        .map(|r| (r.str("phase"), r.i64("attempts"), r.opt_str("error"))))
}

/// The token server's `tls_renew` errors since `t`. A read that fails is an error, never 0 (K5:
/// "no renewal error" passed when Turso could not be read).
async fn renew_errors(ctl: &Ctl, t: i64) -> Result<i64, String> {
    let rows = ctl
        .client
        .query(
            "select count(*) as n from node_events where node_id = 0 and kind = 'tls_renew' and at >= ?",
            args![t],
        )
        .await
        .map_err(|e| format!("node_events does not read: {e}"))?;
    rows.first()
        .map(|r| r.i64("n"))
        .ok_or_else(|| "node_events: a count without a row".to_string())
}

/// When the token server last ticked (its `service_status` row), none before its first tick; an
/// error when the row does not read (K5: never "it did not tick").
async fn tick_at(ctl: &Ctl) -> Result<Option<i64>, String> {
    let rows = ctl
        .client
        .query(
            "select reported_at from service_status where service = ?",
            args![azlin_proto::watcher::SERVICE_TOKEN_SERVER],
        )
        .await
        .map_err(|e| format!("service_status does not read: {e}"))?;
    Ok(rows.first().and_then(|r| r.opt_i64("reported_at")))
}

/// The `tls_renew` errors since `t` are one, and stay one while the token server ticks twice more
/// after it showed: what "said once" means, checked by the ticks that could have said it again
/// instead of a fixed wait (TESTREVIEW27 chaos_tls.rs:334, :462).
async fn said_once(ctl: &Ctl, t: i64, secs: u64) -> Result<String, String> {
    within(secs, || async {
        match renew_errors(ctl, t).await? {
            0 => Err("no tls_renew error yet".to_string()),
            k => Ok(format!("{k}")),
        }
    })
    .await?;
    let mut seen = tick_at(ctl).await?;
    let mut ticks = 0;
    let until = Instant::now() + Duration::from_secs(secs);
    while ticks < 2 {
        if Instant::now() >= until {
            return Err(format!(
                "the token server ticked {ticks} times in {secs} s after the error"
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = tick_at(ctl).await?;
        if now != seen {
            ticks += 1;
            seen = now;
        }
    }
    match renew_errors(ctl, t).await? {
        1 => Ok("one tls_renew error, none more over two ticks".into()),
        k => Err(format!("{k} tls_renew errors")),
    }
}

/// The fingerprint of the certificate a node serves as its own, from `/admin/status`; None
/// while it serves none; an error when the node does not answer.
async fn served_own(n: &DevNode) -> Result<Option<String>, String> {
    let own = dh::node_status(n).await?.tls.own;
    Ok(own.fingerprint.filter(|_| own.loaded))
}

/// Polls `check` every second for up to `secs`: its last answer.
async fn within<F, Fut>(secs: u64, mut check: F) -> Result<String, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        let r = check().await;
        if r.is_ok() || Instant::now() >= until {
            return r;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Every node has its own certificate in Turso and serves it.
async fn every_node_served(cx: &Ctx, ctl: &Ctl) -> Result<String, String> {
    let rows = cert_rows(ctl).await?;
    for n in &cx.dev.nodes {
        let Some((fp, _)) = rows.get(&n.id) else {
            return Err(format!("{}: no row in tls_node_certs yet", n.name));
        };
        match served_own(n).await? {
            Some(s) if s == *fp => {}
            Some(_) => {
                return Err(format!(
                    "{}: serves another certificate than its row",
                    n.name
                ))
            }
            None => return Err(format!("{}: serves no certificate of its own yet", n.name)),
        }
    }
    Ok(format!(
        "{} nodes serve their own certificate",
        cx.dev.nodes.len()
    ))
}

/// Makes node `id`'s certificate due for renewal (80 days into a 90-day life) as Turso shows it.
async fn make_due(ctl: &Ctl, id: i64) -> Result<(), String> {
    let now = azinit::util::now();
    ctl.client
        .execute(
            "update tls_node_certs set not_before = ?, not_after = ? where node_id = ?",
            args![now - 80 * DAY, now + 10 * DAY, id],
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Waits for a fresh certificate of node `id` (90 days ahead) after a fault is gone, its order
/// done.
async fn renewed(ctl: &Ctl, id: i64, secs: u64) -> Result<String, String> {
    within(secs, || async {
        let rows = cert_rows(ctl).await?;
        let fresh = rows
            .get(&id)
            .is_some_and(|(_, na)| *na > azinit::util::now() + 80 * DAY);
        let order = order_row(ctl, id).await?;
        match (fresh, order.as_ref().map(|o| o.0.as_str())) {
            (true, Some("done")) => Ok("a fresh certificate, the order done".into()),
            (_, phase) => Err(format!("not yet: fresh {fresh}, order {phase:?}")),
        }
    })
    .await
}

/// The common start: every node already serves its own certificate.
async fn ready(cx: &Ctx, suite: &mut Suite, ctl: &Ctl) -> bool {
    suite
        .run_text("every node serves its own certificate first", || async {
            within(180, || every_node_served(cx, ctl)).await
        })
        .await;
    suite.failed() == 0
}

/// `tls-renewal`: the loop end to end.
pub async fn renewal(cx: &Ctx, suite: &mut Suite) {
    let ctl = cx.dev.ctl();
    let t0 = azinit::util::now();
    suite
        .run_text(
            "every node publishes a request signed with its key, for its own names",
            || async {
                within(60, || async {
                    let rows = ctl
                        .client
                        .query("select node_id, names from tls_requests", vec![])
                        .await
                        .map_err(|e| e.to_string())?;
                    for n in &cx.dev.nodes {
                        let want = format!("{}.{LOCAL_DOMAIN}", n.name);
                        let has = rows
                            .iter()
                            .any(|r| r.i64("node_id") == n.id && r.str("names").contains(&want));
                        if !has {
                            return Err(format!("{}: no request for {want}", n.name));
                        }
                    }
                    Ok(format!("{} requests", rows.len()))
                })
                .await
            },
        )
        .await;
    suite
        .run_text(
            "the token server orders each certificate from the mock CA and every node serves its own",
            || async { within(180, || every_node_served(cx, &ctl)).await },
        )
        .await;
    suite
        .run_text(
            "no order failed and the token server reported no renewal error",
            || async {
                for n in &cx.dev.nodes {
                    // every node ordered (a node without an order had nothing to fail)
                    match order_row(&ctl, n.id).await? {
                        Some((phase, _, err)) if phase == "failed" => {
                            return Err(format!("{}: {err:?}", n.name));
                        }
                        Some(_) => {}
                        None => return Err(format!("{}: no order", n.name)),
                    }
                }
                match renew_errors(&ctl, t0).await? {
                    0 => Ok("none".into()),
                    k => Err(format!("{k} tls_renew error(s)")),
                }
            },
        )
        .await;
    let Some(first) = cx.dev.nodes.first().cloned() else {
        return;
    };
    suite
        .run_text(
            "a certificate two thirds through its life is renewed with a new one",
            || async {
                let before = cert_rows(&ctl)
                    .await?
                    .get(&first.id)
                    .cloned()
                    .ok_or("no certificate row before the renewal")?;
                make_due(&ctl, first.id).await?;
                let r = renewed(&ctl, first.id, 120).await?;
                let after = cert_rows(&ctl).await?.get(&first.id).cloned();
                if Some(&before.0) == after.as_ref().map(|a| &a.0) {
                    return Err("the same certificate".into());
                }
                // the node serves it, not only Turso holding it (TESTREVIEW27 chaos_tls.rs:251)
                let new_fp = after
                    .map(|a| a.0)
                    .ok_or("no certificate row after the renewal")?;
                let served = within(60, || {
                    let (n, want) = (first.clone(), new_fp.clone());
                    async move {
                        match served_own(&n).await? {
                            Some(fp) if fp == want => Ok(format!("serves {fp}")),
                            other => Err(format!("serves {other:?}, the renewed one is {want}")),
                        }
                    }
                })
                .await?;
                Ok(format!("{r}; {served}"))
            },
        )
        .await;
    suite
        .run_text("no TXT record is left in the challenge zone", || async {
            let st = mock_state(cx).await?;
            match st.records.len() {
                0 if st.issued > 0 => Ok(format!("none, {} issued", st.issued)),
                0 => Err("the mock issued no certificate".into()),
                n => Err(format!("{n} records: {:?}", st.records)),
            }
        })
        .await;
}

/// A fault that fails the order: the node keeps what it serves, the order fails once and says
/// `why`, nothing is left in the zone, and the next order after the fault renews.
async fn failing_order(cx: &Ctx, suite: &mut Suite, fault: Value, why: &str, fail_secs: u64) {
    let ctl = cx.dev.ctl();
    if !ready(cx, suite, &ctl).await {
        return;
    }
    let Some(n) = cx.dev.nodes.first().cloned() else {
        return;
    };
    let served = match served_own(&n).await {
        Ok(Some(fp)) => fp,
        Ok(None) => {
            suite.add(
                "the certificate it serves",
                Instant::now(),
                Err("none".into()),
            );
            return;
        }
        Err(e) => {
            suite.add("the certificate it serves", Instant::now(), Err(e));
            return;
        }
    };
    let t0 = azinit::util::now();
    suite
        .run_text(
            "the fault is on and the node's certificate is due",
            || async {
                faults(cx, fault.clone()).await?;
                make_due(&ctl, n.id).await?;
                Ok(format!("{fault}"))
            },
        )
        .await;
    suite
        .run_text(&format!("the order fails: {why}"), || async {
            within(fail_secs, || async {
                match order_row(&ctl, n.id).await? {
                    Some((phase, _, Some(err))) if phase == "failed" => {
                        if err.contains(why) {
                            Ok(err)
                        } else {
                            Err(format!("failed for another reason: {err}"))
                        }
                    }
                    other => Err(format!("not failed yet: {other:?}")),
                }
            })
            .await
        })
        .await;
    suite
        .run_text(
            "it is said once, as the token server's tls_renew error",
            || async { said_once(&ctl, t0, 60).await },
        )
        .await;
    suite
        .run_text(
            "the node keeps serving its certificate and no TXT record is left",
            || async {
                let now_served = served_own(&n).await?;
                if now_served.as_deref() != Some(served.as_str()) {
                    return Err(format!("{}: serves {now_served:?}", n.name));
                }
                let st = mock_state(cx).await?;
                match st.records.len() {
                    0 => Ok("unchanged, zone clean".into()),
                    k => Err(format!("{k} records: {:?}", st.records)),
                }
            },
        )
        .await;
    suite
        .run_text(
            "with the fault gone the next order renews (the six-hour wait cut short)",
            || async {
                faults(cx, json!({})).await?;
                ctl.client
                    .execute("delete from acme_orders where node_id = ?", args![n.id])
                    .await
                    .map_err(|e| e.to_string())?;
                renewed(&ctl, n.id, 120).await
            },
        )
        .await;
}

/// `tls-ca-down`: the CA answers 503; twelve tries in a row fail the order.
pub async fn ca_down(cx: &Ctx, suite: &mut Suite) {
    failing_order(cx, suite, json!({"down": true}), "503", 120).await;
}

/// `tls-bad-challenge`: the DNS stores the wrong TXT value; the CA says what it saw.
pub async fn bad_challenge(cx: &Ctx, suite: &mut Suite) {
    failing_order(
        cx,
        suite,
        json!({"corrupt_dns": true}),
        "Incorrect TXT record",
        90,
    )
    .await;
}

/// `tls-bad-csr`: a request row another key signed (a Turso writer's) is refused before the CA
/// hears of it, said once; the node's certificate stays; the node's own row back, all is well.
pub async fn bad_csr(cx: &Ctx, suite: &mut Suite) {
    let ctl = cx.dev.ctl();
    if !ready(cx, suite, &ctl).await {
        return;
    }
    let Some(n) = cx.dev.nodes.first().cloned() else {
        return;
    };
    let saved = ctl
        .client
        .query("select * from tls_requests where node_id = ?", args![n.id])
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| {
            r.first()
                .map(|r| {
                    (
                        r.str("csr_pem"),
                        r.str("key_sha256"),
                        r.str("names"),
                        r.i64("created_at"),
                        r.str("sig"),
                    )
                })
                .ok_or_else(|| "no tls_requests row".to_string())
        });
    let before = match (saved, mock_state(cx).await, cert_rows(&ctl).await) {
        (Ok(saved), Ok(mock), Ok(rows)) => (saved, mock.issued, rows.get(&n.id).cloned()),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            suite.add(
                "the node's request, the CA's count and the certificate rows",
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    let ((csr, key_sha, names, created, sig), issued_before, cert_before) = before;
    let t0 = azinit::util::now();
    suite
        .run_text(
            "a request for the node's names signed with another key is written",
            || async {
                let forger = azlin_proto::keys::Seed::generate();
                let list: Vec<String> = names.split(',').map(String::from).collect();
                let forged = azlin_proto::acme::node::TlsRequest::sign(
                    &forger,
                    n.id,
                    &csr,
                    &list,
                    azinit::util::now(),
                )?;
                let st = forged.upsert();
                ctl.client
                    .execute(&st.sql, st.args)
                    .await
                    .map_err(|e| e.to_string())?;
                // the certificate due, so the server would order now if it took the request
                make_due(&ctl, n.id).await?;
                Ok("written".into())
            },
        )
        .await;
    suite
        .run_text("the token server refuses it and says so once", || async {
            within(60, || async {
                match order_row(&ctl, n.id).await? {
                    Some((phase, _, Some(err))) if phase == "failed" && err.contains("refused") => {
                        Ok(err)
                    }
                    other => Err(format!("not refused yet: {other:?}")),
                }
            })
            .await?;
            said_once(&ctl, t0, 60).await
        })
        .await;
    suite
        .run_text(
            "the CA never heard of it and the certificate row is the node's",
            || async {
                let issued = mock_state(cx).await?.issued;
                if issued != issued_before {
                    return Err(format!(
                        "{} certificate(s) issued",
                        issued.saturating_sub(issued_before)
                    ));
                }
                let now = cert_rows(&ctl).await?.get(&n.id).cloned();
                if now.as_ref().map(|c| &c.0) != cert_before.as_ref().map(|c| &c.0) {
                    return Err("the certificate row changed".into());
                }
                Ok("nothing ordered".into())
            },
        )
        .await;
    suite
        .run_text("with the node's own request back it renews again", || async {
            ctl.client
                .execute(
                    "update tls_requests set csr_pem = ?, key_sha256 = ?, names = ?, created_at = ?, sig = ? where node_id = ?",
                    args![csr.as_str(), key_sha.as_str(), names.as_str(), created, sig.as_str(), n.id],
                )
                .await
                .map_err(|e| e.to_string())?;
            ctl.client
                .execute("delete from acme_orders where node_id = ?", args![n.id])
                .await
                .map_err(|e| e.to_string())?;
            renewed(&ctl, n.id, 120).await
        })
        .await;
}

// ---- tls-pin-mismatch ------------------------------------------------------------------------

/// A test CA and a server configuration with its certificate for `localhost`: the root's PEM and
/// the configuration.
fn front_ca(name: &str) -> Result<(String, std::sync::Arc<rustls::ServerConfig>), String> {
    let e = |e: rcgen::Error| e.to_string();
    let ca_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(e)?;
    let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(e)?;
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca.distinguished_name.push(rcgen::DnType::CommonName, name);
    let ca_cert = ca.self_signed(&ca_key).map_err(e)?;
    let root_pem = ca_cert.pem();
    let issuer = rcgen::Issuer::new(ca, ca_key);
    let leaf_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(e)?;
    let leaf = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .map_err(e)?
        .signed_by(&leaf_key, &issuer)
        .map_err(e)?;
    let chain = vec![leaf.der().clone(), ca_cert.der().clone()];
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
        leaf_key.serialize_der(),
    ));
    let cfg = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .map_err(|e| e.to_string())?;
    Ok((root_pem, std::sync::Arc::new(cfg)))
}

/// A TLS front for sqld: every connection gets the trusted CA's certificate, or the foreign
/// one's while `foreign` is set, and its bytes go on to sqld as they are. A switch ends every
/// open connection, so the node's next request makes a new handshake.
struct PinFront {
    port: u16,
    foreign: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl PinFront {
    async fn start(
        trusted: std::sync::Arc<rustls::ServerConfig>,
        foreign_cfg: std::sync::Arc<rustls::ServerConfig>,
        sqld: u16,
    ) -> Result<PinFront, String> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let (foreign, rx) = tokio::sync::watch::channel(false);
        let mut rx = rx;
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                // marked seen, so a connection's clone waits for the next switch: with `borrow`
                // every clone after the first switch saw it as new and closed its connection at
                // once, so no poll went through once trusted again (CHAOSBLOCK28)
                let cfg = if *rx.borrow_and_update() {
                    foreign_cfg.clone()
                } else {
                    trusted.clone()
                };
                let mut flip = rx.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = tokio_rustls::TlsAcceptor::from(cfg).accept(stream).await
                    else {
                        return;
                    };
                    let Ok(mut back) = tokio::net::TcpStream::connect(("127.0.0.1", sqld)).await
                    else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut tls, &mut back) => {}
                        _ = flip.changed() => {}
                    }
                });
            }
        });
        Ok(PinFront {
            port,
            foreign,
            task,
        })
    }

    fn set_foreign(&self, on: bool) {
        let _ = self.foreign.send(on);
    }
}

impl Drop for PinFront {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `tls_pin` rows of `node` since `since` in Turso.
async fn pin_events(ctl: &Ctl, node: i64, since: i64) -> Result<i64, String> {
    let rows = ctl
        .client
        .query(
            "select coalesce(sum(count), 0) as n from node_events where kind = 'tls_pin' and node_id = ? and at >= ?",
            args![node, since],
        )
        .await
        .map_err(|e| e.to_string())?;
    // a sum always answers one row: none is an answer that did not read, never 0 events (K5)
    rows.first()
        .map(|r| r.i64("n"))
        .ok_or_else(|| "the tls_pin count answered no row".to_string())
}

/// `tls-pin-mismatch` (TESTREVIEW27 chaos_tls.rs:1): a node's control plane behind a front it
/// trusts (`[tls] control_roots` names the front's test CA) switches to a certificate of another
/// CA. The node refuses it: no control poll goes through while it lasts. It says so once (a
/// `tls_pin` error event, at most one an hour), which reaches Turso once the front is trusted
/// again, and the watcher opens `tls-pin` for it. The node.toml is restored at the end.
pub async fn pin_mismatch(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    if dev.dev.mode == "vms" {
        suite
            .run_text(
                "skipped in VM mode (the guest cannot reach the host's TLS front)",
                || async { Ok("skipped".into()) },
            )
            .await;
        return;
    }
    azinit::util::install_crypto_provider();
    let ctl = dev.ctl();
    let Some(victim) = dev.nodes.get(1).or(dev.nodes.first()).cloned() else {
        suite
            .run_text("a node", || async { Err("no node".into()) })
            .await;
        return;
    };
    let toml_path = std::path::Path::new(&victim.dir).join("node.toml");
    let original = match std::fs::read_to_string(&toml_path) {
        Ok(t) => t,
        Err(e) => {
            let e = format!("{}: {e}", toml_path.display());
            suite
                .run_text("read the node.toml", || async { Err(e) })
                .await;
            return;
        }
    };
    let made = front_ca("Azlin pin test CA (trusted by the node)").and_then(|(root, ok)| {
        front_ca("Azlin pin test CA (foreign)").map(|(_, foreign)| (root, ok, foreign))
    });
    let (root, trusted, foreign_cfg) = match made {
        Ok(m) => m,
        Err(e) => {
            suite
                .run_text("make the test CAs", || async { Err(e) })
                .await;
            return;
        }
    };
    let sqld = crate::ctl::dev::port(crate::ctl::dev::SQLD_PORT);
    let front = match PinFront::start(trusted, foreign_cfg, sqld).await {
        Ok(f) => f,
        Err(e) => {
            suite
                .run_text("start the TLS front", || async { Err(e) })
                .await;
            return;
        }
    };
    let polled = |after: i64, secs: u64| {
        let victim = &victim;
        async move {
            for _ in 0..secs {
                tokio::time::sleep(Duration::from_secs(1)).await;
                // a node that does not answer (restarting) has not polled yet
                if dh::node_status(victim)
                    .await
                    .is_ok_and(|st| st.control_fetched_at.get() > after)
                {
                    return true;
                }
            }
            false
        }
    };
    suite
        .run_text(
            &format!(
                "{} polls Turso through a front its node.toml trusts",
                victim.name
            ),
            || async {
                let mut toml = azlin_proto::node_toml::NodeToml::parse(&original)
                    .map_err(|e| e.to_string())?;
                toml.control_url = Some(format!("libsql://localhost:{}", front.port));
                toml.tls.control_roots = vec![root.clone()];
                super::super::config::write_private(
                    std::path::Path::new(&toml_path),
                    toml.to_toml().as_bytes(),
                )
                .map_err(|e| e.to_string())?;
                dh::kill_node(&victim, true)?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                let t0 = azinit::util::now();
                dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                if polled(t0, 90).await {
                    Ok("polling through the front".into())
                } else {
                    Err("no control poll through the trusted front within 90 s".into())
                }
            },
        )
        .await;
    let t1 = azinit::util::now();
    suite
        .run_text(
            "the front shows another CA's certificate: the node takes nothing from it",
            || async {
                front.set_foreign(true);
                tokio::time::sleep(Duration::from_secs(2)).await;
                let after = azinit::util::now();
                if polled(after, 30).await {
                    Err("a control poll went through a certificate of a CA it does not pin".into())
                } else {
                    Ok("no poll for 30 s".into())
                }
            },
        )
        .await;
    suite
        .run_text(
            "trusted again: the node polls, and its one tls_pin event reaches Turso",
            || async {
                front.set_foreign(false);
                let t2 = azinit::util::now();
                if !polled(t2, 90).await {
                    return Err("no control poll within 90 s of the trusted certificate".into());
                }
                within(120, || async {
                    match pin_events(&ctl, victim.id, t1).await? {
                        1 => Ok("exactly one tls_pin event".to_string()),
                        0 => Err("no tls_pin event in Turso".to_string()),
                        n => Err(format!("{n} tls_pin events, at most one an hour")),
                    }
                })
                .await
            },
        )
        .await;
    suite
        .run_text("the watcher opens tls-pin", || async {
            super::store_view::expect_alert(dev, "tls-pin", Duration::from_secs(120)).await
        })
        .await;
    suite
        .run_text("node.toml restored, the node restarted", || async {
            super::super::config::write_private(
                std::path::Path::new(&toml_path),
                original.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
            // restarted whether or not it still ran; a kill that found nothing is said
            let killed = dh::kill_node(&victim, true);
            tokio::time::sleep(Duration::from_secs(1)).await;
            dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
            Ok(format!("restored; {}", killed.unwrap_or_else(|e| e)))
        })
        .await;
    drop(front);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CHAOSBLOCK28 tls-pin-mismatch: after a switch to the foreign certificate and back, a
    /// connection through the front reaches its back end and stays open: every connection after
    /// the first switch was closed right after its handshake.
    #[tokio::test]
    async fn the_pin_front_carries_a_connection_after_a_switch_and_back() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        azinit::util::install_crypto_provider();
        let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let back = echo.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = echo.accept().await {
                tokio::spawn(async move {
                    let mut b = [0u8; 64];
                    while let Ok(n) = s.read(&mut b).await {
                        if n == 0 || s.write_all(&b[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let (root, trusted) = front_ca("pin test trusted").unwrap();
        let (_, foreign) = front_ca("pin test foreign").unwrap();
        let front = PinFront::start(trusted, foreign, back).await.unwrap();
        front.set_foreign(true);
        tokio::time::sleep(Duration::from_millis(50)).await;
        front.set_foreign(false);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut roots = rustls::RootCertStore::empty();
        use rustls::pki_types::pem::PemObject;
        for c in rustls::pki_types::CertificateDer::pem_slice_iter(root.as_bytes()) {
            roots.add(c.unwrap()).unwrap();
        }
        let cfg = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", front.port))
            .await
            .unwrap();
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = tokio_rustls::TlsConnector::from(std::sync::Arc::new(cfg))
            .connect(name, tcp)
            .await
            .expect("the trusted certificate again");
        tokio::time::sleep(Duration::from_millis(200)).await;
        tls.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        let read = tokio::time::timeout(Duration::from_secs(5), tls.read_exact(&mut got)).await;
        assert!(
            matches!(read, Ok(Ok(_))) && &got == b"ping",
            "the front closed the connection: {read:?}"
        );
    }

    /// K5 (TESTREVIEW27 chaos_tls.rs:94): the renewal check's reads of Turso fail as errors, never
    /// as "0 renewal errors" and "no order": the check passed when the control database could not
    /// be read.
    #[tokio::test]
    async fn renewal_check_fails_on_unreadable_turso() {
        // nothing listens there: every read fails
        let url = "http://127.0.0.1:1".to_string();
        let ctl = Ctl {
            client: azinit::util::http::control_client(&url, None),
            env: "dev".into(),
            url,
            drive_mac_setting: None,
            split: false,
            seen: crate::ctl::seen::Memory::this_run(),
        };
        let errors = renew_errors(&ctl, 0).await;
        assert!(
            errors.is_err(),
            "K5: an unreadable Turso counts {errors:?} renewal errors"
        );
        let order = order_row(&ctl, 1).await;
        assert!(order.is_err(), "K5: an unreadable Turso reads as {order:?}");
    }
}

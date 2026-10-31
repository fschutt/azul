//! The chaos scenarios of the nodes' own certificates, against the local stack's mock CA
//! (`azctl dev up` starts it and turns the renewal on): the whole loop end to end (`tls-renewal`)
//! and its three faults - the CA down (`tls-ca-down`), a challenge that fails
//! (`tls-bad-challenge`), a request that does not verify (`tls-bad-csr`). Each fault must fail the
//! order once and loudly (a `tls_renew` error of the token server, the order's row `failed`), keep
//! the node serving the certificate it has, leave no TXT record behind, and heal once the fault is
//! gone.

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

/// The mock's state: certificates issued, orders, TXT records.
async fn mock_state(cx: &Ctx) -> Value {
    match cx.target.http.get(mock_url("/mock/state")).send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

/// `tls_node_certs` by node: the end entity's SHA-256 (hex) and `not_after`.
async fn cert_rows(ctl: &Ctl) -> BTreeMap<i64, (String, i64)> {
    let mut out = BTreeMap::new();
    let Ok(rows) = ctl
        .client
        .query(
            "select node_id, cert_pem, not_after from tls_node_certs",
            vec![],
        )
        .await
    else {
        return out;
    };
    for r in rows.iter() {
        let der = azlin_proto::der::pem_blocks(&r.str("cert_pem"), "CERTIFICATE")
            .and_then(|b| b.into_iter().next())
            .unwrap_or_default();
        let fp = azlin_proto::hex(&azlin_proto::sha256(&der));
        out.insert(r.i64("node_id"), (fp, r.i64("not_after")));
    }
    out
}

/// A node's `acme_orders` row: phase, transient attempts, error.
async fn order_row(ctl: &Ctl, node: i64) -> Option<(String, i64, Option<String>)> {
    let rows = ctl
        .client
        .query(
            "select phase, attempts, error from acme_orders where node_id = ?",
            args![node],
        )
        .await
        .ok()?;
    rows.first()
        .map(|r| (r.str("phase"), r.i64("attempts"), r.opt_str("error")))
}

/// The token server's `tls_renew` errors since `t`.
async fn renew_errors(ctl: &Ctl, t: i64) -> i64 {
    ctl.client
        .query(
            "select count(*) as n from node_events where node_id = 0 and kind = 'tls_renew' and at >= ?",
            args![t],
        )
        .await
        .ok()
        .and_then(|r| r.first().map(|r| r.i64("n")))
        .unwrap_or(0)
}

/// The fingerprint of the certificate a node serves as its own, from `/admin/status`.
async fn served_own(n: &DevNode) -> Option<String> {
    let st = dh::admin_json(n, "/admin/status").await;
    let own = &st["tls"]["own"];
    (own["loaded"] == true)
        .then(|| own["fingerprint"].as_str().map(String::from))
        .flatten()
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
    let rows = cert_rows(ctl).await;
    for n in &cx.dev.nodes {
        let Some((fp, _)) = rows.get(&n.id) else {
            return Err(format!("{}: no row in tls_node_certs yet", n.name));
        };
        match served_own(n).await {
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
        let rows = cert_rows(ctl).await;
        let fresh = rows
            .get(&id)
            .is_some_and(|(_, na)| *na > azinit::util::now() + 80 * DAY);
        let order = order_row(ctl, id).await;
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
        .run("every node serves its own certificate first", || async {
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
        .run(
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
        .run(
            "the token server orders each certificate from the mock CA and every node serves its own",
            || async { within(180, || every_node_served(cx, &ctl)).await },
        )
        .await;
    suite
        .run(
            "no order failed and the token server reported no renewal error",
            || async {
                for n in &cx.dev.nodes {
                    if let Some((phase, _, err)) = order_row(&ctl, n.id).await {
                        if phase == "failed" {
                            return Err(format!("{}: {err:?}", n.name));
                        }
                    }
                }
                match renew_errors(&ctl, t0).await {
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
        .run(
            "a certificate two thirds through its life is renewed with a new one",
            || async {
                let before = cert_rows(&ctl).await.get(&first.id).cloned();
                make_due(&ctl, first.id).await?;
                let r = renewed(&ctl, first.id, 120).await?;
                let after = cert_rows(&ctl).await.get(&first.id).cloned();
                if before.map(|b| b.0) == after.as_ref().map(|a| a.0.clone()) {
                    return Err("the same certificate".into());
                }
                // the node serves it, not only Turso holding it (TESTREVIEW27 chaos_tls.rs:251)
                let new_fp = after
                    .map(|a| a.0)
                    .ok_or("no certificate row after the renewal")?;
                let served = within(60, || {
                    let (n, want) = (first.clone(), new_fp.clone());
                    async move {
                        match served_own(&n).await {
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
        .run("no TXT record is left in the challenge zone", || async {
            let st = mock_state(cx).await;
            match st["records"].as_array().map(Vec::len) {
                Some(0) => Ok("none".into()),
                other => Err(format!("records: {other:?}")),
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
    let served = served_own(&n).await;
    let t0 = azinit::util::now();
    suite
        .run(
            "the fault is on and the node's certificate is due",
            || async {
                faults(cx, fault.clone()).await?;
                make_due(&ctl, n.id).await?;
                Ok(format!("{fault}"))
            },
        )
        .await;
    suite
        .run(&format!("the order fails: {why}"), || async {
            within(fail_secs, || async {
                match order_row(&ctl, n.id).await {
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
        .run(
            "it is said once, as the token server's tls_renew error",
            || async {
                tokio::time::sleep(Duration::from_secs(12)).await;
                match renew_errors(&ctl, t0).await {
                    1 => Ok("one".into()),
                    k => Err(format!("{k} tls_renew errors")),
                }
            },
        )
        .await;
    suite
        .run(
            "the node keeps serving its certificate and no TXT record is left",
            || async {
                let now_served = served_own(&n).await;
                if now_served.is_none() || now_served != served {
                    return Err(format!("{}: serves {now_served:?}", n.name));
                }
                let st = mock_state(cx).await;
                match st["records"].as_array().map(Vec::len) {
                    Some(0) => Ok("unchanged, zone clean".into()),
                    other => Err(format!("records: {other:?}")),
                }
            },
        )
        .await;
    suite
        .run(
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
        .ok()
        .and_then(|r| {
            r.first().map(|r| {
                (
                    r.str("csr_pem"),
                    r.str("key_sha256"),
                    r.str("names"),
                    r.i64("created_at"),
                    r.str("sig"),
                )
            })
        });
    let Some((csr, key_sha, names, created, sig)) = saved else {
        suite
            .run("the node's request is there", || async {
                Err("no tls_requests row".to_string())
            })
            .await;
        return;
    };
    let issued_before = mock_state(cx).await["issued"].as_i64().unwrap_or(0);
    let cert_before = cert_rows(&ctl).await.get(&n.id).cloned();
    let t0 = azinit::util::now();
    suite
        .run(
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
        .run("the token server refuses it and says so once", || async {
            within(60, || async {
                match order_row(&ctl, n.id).await {
                    Some((phase, _, Some(err))) if phase == "failed" && err.contains("refused") => {
                        Ok(err)
                    }
                    other => Err(format!("not refused yet: {other:?}")),
                }
            })
            .await?;
            tokio::time::sleep(Duration::from_secs(12)).await;
            match renew_errors(&ctl, t0).await {
                1 => Ok("one tls_renew error".into()),
                k => Err(format!("{k} tls_renew errors")),
            }
        })
        .await;
    suite
        .run(
            "the CA never heard of it and the certificate row is the node's",
            || async {
                let issued = mock_state(cx).await["issued"].as_i64().unwrap_or(0);
                if issued != issued_before {
                    return Err(format!("{} certificate(s) issued", issued - issued_before));
                }
                let now = cert_rows(&ctl).await.get(&n.id).cloned();
                if now.as_ref().map(|c| &c.0) != cert_before.as_ref().map(|c| &c.0) {
                    return Err("the certificate row changed".into());
                }
                Ok("nothing ordered".into())
            },
        )
        .await;
    suite
        .run("with the node's own request back it renews again", || async {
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

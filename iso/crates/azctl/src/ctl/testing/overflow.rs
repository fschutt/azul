//! `azctl test overflow --processes` (§7.10, D32, M6d): an overflow block whose nodes keep Raft and
//! `meta.db` but store every chunk in an external S3 (`s3s-fs` standing in for the provider's
//! object storage), the AzDrive and multipart profiles against it, `bucket move` to the local
//! block and back, and the remote reconciliation. Recorded in `rollout_log` as the overflow drill
//! of the trial checklist (§7.13).

use std::time::Duration;

use super::super::{dev, fleet};
use super::differential::references;
use super::{e2e, send, Suite, Target};

/// What the one failed check says when the stand-in did not start: the s3s-fs notes of
/// [`references`] (which also name MinIO, a tool this suite does not use), else the command that
/// installs it.
fn standin_missing(notes: Vec<String>) -> String {
    let why: Vec<String> = notes
        .into_iter()
        .filter(|n| n.starts_with("s3s-fs"))
        .collect();
    let why = if why.is_empty() {
        "azctl build fetch --only s3s-fs".to_string()
    } else {
        why.join("; ")
    };
    format!("not available: {why}")
}

pub async fn run(t: &Target) -> Vec<Suite> {
    let mut setup = Suite::new("overflow/setup");
    let (refs, notes) = references(&t.http, "b2-standin").await;
    let Some(standin) = refs
        .into_iter()
        .find(|r| r.name == "s3s-fs")
        .or_else(|| None)
    else {
        // one failure that says why, not a skip that fails the run beside a failed check
        let why = standin_missing(notes);
        setup
            .run_text("s3s-fs as the object storage's stand-in", || async {
                Err(why)
            })
            .await;
        return vec![setup];
    };
    let endpoint = standin.client.endpoint.clone();
    let (ak, sk) = (
        standin.client.access_key_id.clone(),
        standin.client.secret_access_key.expose_owned(),
    );
    let mut nodes = Vec::new();
    setup
        .run_text(
            "block b2 (remote-s3 backend, 3 nodes) joins the environment",
            || async {
                let added = dev::add_block(
                    "b2",
                    "2+1",
                    "remote-s3",
                    Some((
                        endpoint.clone(),
                        "b2-standin".into(),
                        ak.clone(),
                        sk.clone(),
                    )),
                )
                .await
                .map_err(|e| e.to_string())?;
                nodes = added;
                Ok(format!("{} nodes", nodes.len()))
            },
        )
        .await;
    if nodes.is_empty() {
        return vec![setup];
    }
    let d = match dev::load_dev() {
        Ok(d) => d,
        Err(e) => {
            setup
                .run_text("dev.json", || async { Err(e.to_string()) })
                .await;
            return vec![setup];
        }
    };
    let ctl = dev::dev_ctl(&d);
    let bucket = "d-overflow".to_string();
    setup
        .run_text("bucket d-overflow on b2", || async {
            let b = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
            ctl.bucket_create(
                &bucket,
                &b,
                azlin_proto::units::ByteSize::gb(100),
                false,
                azlin_proto::units::Days::new(14),
            )
            .await
            .map_err(|e| e.to_string())?;
            tokio::time::sleep(Duration::from_secs(3)).await;
            Ok("created".into())
        })
        .await;
    let creds = match dev::dev_creds_for(&d, &bucket, "d_overflow") {
        Ok(c) => c,
        Err(e) => {
            setup
                .run_text("credentials", || async { Err(e.to_string()) })
                .await;
            return vec![setup];
        }
    };
    let endpoint_b2 = format!("http://127.0.0.1:{}", nodes[0].s3);
    let t2 = Target {
        endpoint: endpoint_b2.clone(),
        nodes: nodes
            .iter()
            .map(|n| format!("http://127.0.0.1:{}", n.s3))
            .collect(),
        bucket: bucket.clone(),
        client: azlin_proto::s3req::S3Client::new(&endpoint_b2, &bucket, &creds),
        http: t.http.clone(),
        now: t.now,
        token_url: None,
    };
    let mut suites = vec![setup];
    suites.push(e2e::azdrive_profile(&t2).await);
    suites.push(e2e::multipart_profile(&t2).await);
    let mut mv = Suite::new("overflow/move");
    let key = "overflow/moved.bin";
    let body: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    mv.run_text(
        "an object written through b2 lands in the stand-in bucket",
        || async {
            let r = send(
                &t.http,
                t2.client
                    .put_object((t.now)(), key, body.clone(), "", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            if r.0 != 200 {
                return Err(format!("put {}", r.0));
            }
            let (st, _, list) = send(
                &t.http,
                standin
                    .client
                    .list_v2((t.now)(), "chunks/", None, 1000, None, None),
            )
            .await
            .map_err(|e| e.to_string())?;
            let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&list));
            if st != 200 || page.contents.is_empty() {
                return Err(format!(
                    "stand-in list {st}: {} chunk objects",
                    page.contents.len()
                ));
            }
            Ok(format!(
                "{} chunk objects at the stand-in",
                page.contents.len()
            ))
        },
    )
    .await;
    mv.run_text(
        "bucket move d-overflow --to b1: readable from b1 afterwards; b2 answers with the redirect",
        || async {
            fleet::bucket_move(&ctl, &bucket, "b1", false, true)
                .await
                .map_err(|e| e.to_string())?;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let c1 = azlin_proto::s3req::S3Client::new(&d.endpoint, &bucket, &creds);
            let r = send(&t.http, c1.get_object((t.now)(), key, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            if r.0 != 200 || r.2 != body {
                return Err(format!("get from b1: {}", r.0));
            }
            let r2 = send(&t.http, t2.client.get_object((t.now)(), key, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            if r2.0 != 301 {
                return Err(format!(
                    "b2 answered {} instead of 301 PermanentRedirect",
                    r2.0
                ));
            }
            Ok("moved, b1 serves it, b2 redirects".into())
        },
    )
    .await;
    mv.run_text(
        "and back to b2 (the old copy on b1 is deleted with --finish --yes)",
        || async {
            fleet::bucket_move(&ctl, &bucket, "b2", false, true)
                .await
                .map_err(|e| e.to_string())?;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let r = send(&t.http, t2.client.get_object((t.now)(), key, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            if r.0 != 200 || r.2 != body {
                return Err(format!("get from b2 after the move back: {}", r.0));
            }
            fleet::bucket_move(&ctl, &bucket, "b2", true, true)
                .await
                .map_err(|e| e.to_string())?;
            Ok("back on b2; old copies cleaned".into())
        },
    )
    .await;
    mv.run_text(
        "remote reconciliation removes orphaned chunk objects",
        || async {
            let r = send(&t.http, t2.client.delete_object((t.now)(), key))
                .await
                .map_err(|e| e.to_string())?;
            if r.0 != 204 {
                return Err(format!("delete {}", r.0));
            }
            // the orphan appears only after the tombstone is purged; the stand-in bucket holds every chunk
            // object otherwise, so the reconciliation must find nothing to delete now, having
            // looked at them (TESTREVIEW27 reconcile_deletes_nothing_live: any answer passed)
            let mut out = Err("no node accepted the reconcile".to_string());
            for n in &nodes {
                if let Ok(o) = super::dev_helpers::admin_post(
                    n,
                    "/admin/remote-reconcile",
                    serde_json::json!({}),
                )
                .await
                {
                    out = Ok(o);
                    break;
                }
            }
            let out = out?;
            let done: azlin_proto::admin_doc::RemoteReconcile = serde_json::from_str(&out)
                .map_err(|e| format!("the reconcile's answer {out:?}: {e}"))?;
            if done.seen == 0 {
                return Err("the reconcile looked at no chunk object".into());
            }
            if done.deleted > 0 {
                return Err(format!(
                    "the reconcile deleted {} of {} chunk objects while every one is live",
                    done.deleted, done.seen
                ));
            }
            Ok(format!(
                "{} chunk objects looked at, none deleted",
                done.seen
            ))
        },
    )
    .await;
    let _ = ctl
        .rollout_log(
            "ctl",
            "overflow-drill",
            Some(&format!(
                "b2 remote-s3 against s3s-fs: {} checks failed",
                suites.iter().map(|s| s.failed()).sum::<usize>() + mv.failed()
            )),
        )
        .await;
    suites.push(mv);
    suites
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TESTROUND29 overflow: without s3s-fs the suite fails once, and the failure names the
    /// command that installs it, not MinIO's note beside it.
    #[test]
    fn a_missing_stand_in_is_one_message_that_names_the_install_command() {
        let notes = vec![
            "s3s-fs not installed (azctl build fetch --only s3s-fs)".to_string(),
            "minio not installed (azctl build fetch --only minio)".to_string(),
        ];
        let said = standin_missing(notes);
        assert_eq!(
            said,
            "not available: s3s-fs not installed (azctl build fetch --only s3s-fs)"
        );
        assert!(!said.contains("minio"), "{said}");
        let both = standin_missing(vec![
            "s3s-fs did not come up on 9301".to_string(),
            "s3s-fs: no such file".to_string(),
        ]);
        assert!(
            both.contains("did not come up") && both.contains("no such file"),
            "{both}"
        );
        assert!(
            standin_missing(Vec::new()).contains("azctl build fetch --only s3s-fs"),
            "a stand-in that said nothing still names the command"
        );
    }
}

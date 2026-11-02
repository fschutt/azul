//! `azctl verify --bucket <name> [--records file.json] [--loop --rate 20MB]` (§16.5, D49): reads every
//! object of a bucket end to end through the S3 API and compares what comes back with the hashes the
//! client recorded at upload (`--records`: `{"key": "<blake3 hex>", ...}`, written by the load
//! generator or exported from a test drive's metadata repo). Without records it still checks that every
//! object streams completely, that its size matches, and that a single-part ETag is the MD5 of the
//! body. In trial it runs continuously at low priority (`--loop`), in live on test drives.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use azlin_proto::s3req::S3Client;
use serde::Serialize;

use super::control::Ctl;

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub bucket: String,
    pub objects: u64,
    pub bytes: azlin_proto::units::ByteSize,
    pub verified_against_records: u64,
    pub wrong_bytes: Vec<String>,
    pub unreadable: Vec<String>,
    pub size_mismatch: Vec<String>,
    pub etag_mismatch: Vec<String>,
    pub missing_from_bucket: Vec<String>,
    pub secs: f64,
    /// Nothing lost, wrong, unreadable or mismatched.
    pub ok: bool,
}

pub struct VerifyOpts {
    pub bucket: String,
    pub records: Option<String>,
    pub rate_bytes: azlin_proto::units::ByteSize,
    pub limit: Option<u64>,
}

/// An S3 client for `bucket` with credentials the operator's token master issues: read-only for
/// `verify`, read-write for the canary.
pub async fn client_for(
    ctl: &Ctl,
    bucket: &str,
    drive: &str,
    perms: azlin_proto::creds::Perms,
) -> anyhow::Result<S3Client> {
    let b = ctl
        .buckets(None)
        .await?
        .into_iter()
        .find(|x| x.name == bucket)
        .ok_or_else(|| super::out::err(super::out::NOT_FOUND, format!("no bucket {bucket}")))?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|x| x.id == b.block_id)
        .ok_or_else(|| anyhow::anyhow!("block of {bucket}"))?;
    let master = ctl.token_master()?;
    let creds = ctl.issue_creds(
        &master,
        block.id as u32,
        bucket,
        drive,
        perms,
        Some("ctl".into()),
    );
    Ok(S3Client::new(&block.endpoint, bucket, &creds))
}

pub async fn run(ctl: &Ctl, o: &VerifyOpts) -> anyhow::Result<Report> {
    let c = client_for(ctl, &o.bucket, "d_verify", azlin_proto::creds::Perms::Ro).await?;
    let records: BTreeMap<String, String> = match &o.records {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None => BTreeMap::new(),
    };
    let http = super::testing::http_client();
    let now = azinit::util::now;
    let started = Instant::now();
    let mut rep = Report {
        bucket: o.bucket.clone(),
        ..Report::default()
    };
    let mut seen: Vec<String> = Vec::new();
    let mut token: Option<String> = None;
    'outer: loop {
        let (st, _, body) = super::testing::send(
            &http,
            c.list_v2(now(), "", None, 1000, token.as_deref(), None),
        )
        .await?;
        anyhow::ensure!(st == 200, "list: {st}");
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        for obj in &page.contents {
            if o.limit.map(|l| rep.objects >= l).unwrap_or(false) {
                break 'outer;
            }
            rep.objects += 1;
            seen.push(obj.key.clone());
            let (gst, headers, data) = match super::testing::send(
                &http,
                c.get_object(now(), &obj.key, None, vec![]),
            )
            .await
            {
                Ok(r) => r,
                Err(e) => {
                    rep.unreadable.push(format!("{}: {e}", obj.key));
                    continue;
                }
            };
            if gst != 200 {
                rep.unreadable.push(format!("{}: {gst}", obj.key));
                continue;
            }
            rep.bytes = rep
                .bytes
                .saturating_add(azlin_proto::units::ByteSize::of_len(data.len()));
            if data.len() as u64 != obj.size {
                rep.size_mismatch.push(format!(
                    "{}: listed {} got {}",
                    obj.key,
                    obj.size,
                    data.len()
                ));
            }
            let etag = super::testing::header(&headers, "etag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string();
            if !etag.contains('-') && etag != azinit::util::md5_hex(&data) {
                rep.etag_mismatch
                    .push(format!("{}: etag {etag} != md5", obj.key));
            }
            if let Some(want) = records.get(&obj.key) {
                rep.verified_against_records += 1;
                let got = blake3::hash(&data).to_hex().to_string();
                if &got != want {
                    rep.wrong_bytes.push(format!(
                        "{}: blake3 {} != recorded {}",
                        obj.key,
                        &got[..16],
                        &want[..16.min(want.len())]
                    ));
                }
            }
            // low priority: pace by bytes
            if !o.rate_bytes.is_zero() {
                let want =
                    Duration::from_secs_f64(rep.bytes.get() as f64 / o.rate_bytes.get() as f64);
                if let Some(d) = want.checked_sub(started.elapsed()) {
                    tokio::time::sleep(d).await;
                }
            }
        }
        if !page.is_truncated {
            break;
        }
        token = page.next_token;
    }
    for k in records.keys() {
        if !seen.contains(k) && o.limit.is_none() {
            rep.missing_from_bucket.push(k.clone());
        }
    }
    rep.secs = started.elapsed().as_secs_f64();
    rep.ok = rep.wrong_bytes.is_empty()
        && rep.unreadable.is_empty()
        && rep.size_mismatch.is_empty()
        && rep.etag_mismatch.is_empty()
        && rep.missing_from_bucket.is_empty();
    ctl.log_done(
        "ctl",
        "verify",
        Some(&format!(
            "{}: {} objects, {} wrong, {} unreadable, {} missing",
            o.bucket,
            rep.objects,
            rep.wrong_bytes.len(),
            rep.unreadable.len(),
            rep.missing_from_bucket.len()
        )),
    )
    .await;
    Ok(rep)
}

pub fn text(rep: &Report) -> String {
    let mut s = format!(
        "{} objects, {} read in {:.1} s; {} checked against records\n",
        rep.objects,
        azinit::util::human_bytes(rep.bytes.get()),
        rep.secs,
        rep.verified_against_records
    );
    for (name, v) in [
        ("WRONG BYTES", &rep.wrong_bytes),
        ("unreadable", &rep.unreadable),
        ("size mismatch", &rep.size_mismatch),
        ("etag mismatch", &rep.etag_mismatch),
        ("missing from bucket", &rep.missing_from_bucket),
    ] {
        if !v.is_empty() {
            s.push_str(&format!("{name}: {}\n", v.len()));
            for x in v.iter().take(20) {
                s.push_str(&format!("  {x}\n"));
            }
        }
    }
    if rep.wrong_bytes.is_empty()
        && rep.unreadable.is_empty()
        && rep.size_mismatch.is_empty()
        && rep.etag_mismatch.is_empty()
        && rep.missing_from_bucket.is_empty()
    {
        s.push_str("ok: 0 lost, 0 wrong bytes\n");
    }
    s
}

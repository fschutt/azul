//! `azctl verify --bucket <name> [--records file.json] [--loop --rate 20MB]` (§16.5, D49): reads every
//! object of a bucket end to end through the S3 API and compares what comes back with the hashes the
//! client recorded at upload (`--records`: `{"key": "<blake3 hex>", ...}`, written by the load
//! generator or exported from a test drive's metadata repo). Without records it still checks that every
//! object streams completely, that its size matches, and that a single-part ETag is the MD5 of the
//! body. In trial it runs continuously at low priority (`--loop`), in live on test drives.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use azlin_proto::s3req::S3Client;
use serde::{Deserialize, Serialize};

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

/// The `rollout_log` action of a verify run's audit row.
pub const AUDIT_ACTION: &str = "verify";

/// The version of [`AuditRow`].
pub const AUDIT_V: u32 = 1;

/// What a verify run leaves in `rollout_log` (`detail`, JSON): the numbers the trial report reads
/// instead of matching text. The text row said "0 wrong, 0 unreadable, 0 missing" and left out
/// the size and ETag mismatches, so a run that found those read as clean, and it carried neither
/// the `--limit` nor the records, so a run that read three objects did too (REVIEW28 C6-7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRow {
    pub v: u32,
    pub bucket: String,
    pub objects: u64,
    pub wrong: u64,
    pub unreadable: u64,
    pub missing: u64,
    /// Objects whose size is not the record's (a count; the JSON key stays `size`).
    #[serde(rename = "size")]
    pub size_mismatches: u64,
    pub etag: u64,
    /// How many objects were compared with recorded hashes (0: a run without `--records`, which
    /// cannot find wrong bytes, only a size or ETag that disagrees).
    pub records: u64,
    /// The run stopped at `--limit`: it did not read the bucket.
    pub limited: bool,
    /// The run's own verdict ([`Report::ok`]).
    pub ok: bool,
}

impl AuditRow {
    /// The row of `rep`; `limited`: the run stopped at its `--limit`.
    #[must_use]
    pub fn of(rep: &Report, limited: bool) -> AuditRow {
        AuditRow {
            v: AUDIT_V,
            bucket: rep.bucket.clone(),
            objects: rep.objects,
            wrong: rep.wrong_bytes.len() as u64,
            unreadable: rep.unreadable.len() as u64,
            missing: rep.missing_from_bucket.len() as u64,
            size_mismatches: rep.size_mismatch.len() as u64,
            etag: rep.etag_mismatch.len() as u64,
            records: rep.verified_against_records,
            limited,
            ok: rep.ok,
        }
    }

    /// Anything lost, wrong, unreadable or mismatched.
    #[must_use]
    pub fn has_findings(&self) -> bool {
        self.wrong + self.unreadable + self.missing + self.size_mismatches + self.etag > 0
    }

    /// A run over the whole bucket that read at least one object and found nothing: the only
    /// kind that is evidence of a clean bucket.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.ok && !self.has_findings() && self.objects > 0 && !self.limited
    }
}

/// The audit row's `detail` for `rep`.
#[must_use]
pub fn audit_detail(rep: &Report, limited: bool) -> String {
    let r = AuditRow::of(rep, limited);
    serde_json::json!({
        "v": r.v, "bucket": r.bucket, "objects": r.objects, "wrong": r.wrong,
        "unreadable": r.unreadable, "missing": r.missing, "size": r.size_mismatches, "etag": r.etag,
        "records": r.records, "limited": r.limited, "ok": r.ok,
    })
    .to_string()
}

/// The audit row in `detail`; none for a row an older azctl wrote (text) or one of another
/// version: it cannot say what the size and ETag checks found.
#[must_use]
pub fn read_audit(detail: &str) -> Option<AuditRow> {
    serde_json::from_str::<AuditRow>(detail)
        .ok()
        .filter(|r| r.v == AUDIT_V)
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
    // the run ended at its --limit, with objects left unread
    let mut limited = false;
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
                limited = true;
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
    ctl.log_done("ctl", AUDIT_ACTION, Some(&audit_detail(&rep, limited)))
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

//! B12: the cold archive's whole cycle on the local stack, once. A drive with files is left
//! unpaid past its read-only time; the token server's tick locks it; the operator copies it to a
//! disk (`archive export`), reads the copy back (`archive verify`), drops the live copy
//! (`archive release-live`, the step that destroys); its owner proves it and pays (the token
//! server sets it `restore_pending`; here set directly); the operator brings the files back
//! (`archive import`). Every object then reads back with the drive's own credentials, byte for
//! byte (its SHA-256 shown) and with its headers.
//!
//! `azctl test e2e --only archive` (through `azul_apps_chaos.sh` on the shared Mac).

use std::sync::{Arc, Mutex};

use azlin_proto::s3req::S3Client;
use serde_json::{json, Value};
use sha2::Digest;

use super::super::archive;
use super::super::dev::DevJson;
use super::{header, send, Suite, Target};

/// Longer than the writable grace and the read-only time together (104 days): the tick locks it.
const UNPAID_FOR_SECS: i64 = 120 * 86_400;

/// Changes the drive `id` the way the token server changes it: its entitlement is MAC'd (WO-1), so
/// a raw `update drives` would leave a row whose MAC no longer verifies, which the server refuses.
async fn set_drive(
    ctl: &super::super::control::Ctl,
    id: &str,
    change: impl Fn(&mut azlin_proto::rowsig::DriveFields) -> bool,
) -> Result<(), String> {
    let master = ctl.token_master().map_err(|e| format!("{e:#}"))?;
    let held = ctl.token_masters().map_err(|e| format!("{e:#}"))?;
    let none = azlin_proto::hrana::Tx::new();
    let macs = azlin_proto::rowsig::DriveMacs::knob_only(&held);
    let done = azlin_proto::private::rows::update_drive_with(
        &ctl.client,
        &ctl.client,
        &master,
        macs,
        id,
        &none,
        change,
    )
    .await
    .map_err(|e| e.to_string())?;
    match done {
        azlin_proto::private::rows::DriveWrite::Written { .. } => Ok(()),
        other => Err(format!("drive {id} not changed: {other:?}")),
    }
}

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

fn data(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn sha256(b: &[u8]) -> String {
    let d: [u8; 32] = sha2::Sha256::digest(b).into();
    azlin_proto::hex(&d)
}

/// One object the drive holds: its key, bytes, content type and one header of its own.
#[derive(Clone)]
struct Obj {
    key: String,
    body: Vec<u8>,
    content_type: &'static str,
    meta: (&'static str, String),
}

fn objects() -> Vec<Obj> {
    vec![
        Obj {
            key: "notes/a.txt".into(),
            body: b"the first note\n".to_vec(),
            content_type: "text/plain",
            meta: ("x-amz-meta-azdrive", "n1".into()),
        },
        Obj {
            key: "photos/über ein bild.bin".into(),
            body: data(1024 * 1024 + 17, 7),
            content_type: "application/octet-stream",
            meta: ("x-amz-meta-azdrive", "p2".into()),
        },
        Obj {
            key: "big/nine.bin".into(),
            body: data(9 * 1024 * 1024 + 3, 9),
            content_type: "application/octet-stream",
            meta: ("x-amz-meta-azdrive", "b3".into()),
        },
        Obj {
            key: "empty".into(),
            body: Vec::new(),
            content_type: "application/octet-stream",
            meta: ("x-amz-meta-azdrive", "e4".into()),
        },
    ]
}

/// The S3 client of a signup's drive.
fn drive_client(signup: &Value) -> S3Client {
    let c = &signup["credentials"];
    let creds = azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    };
    S3Client::new(
        signup["drive"]["location"]["endpoint"]
            .as_str()
            .unwrap_or(""),
        signup["drive"]["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

fn now() -> i64 {
    azinit::util::now()
}

pub async fn archive_cycle(d: &DevJson, t: &Target, token_url: &str) -> Suite {
    let mut s = Suite::new("archive-cycle");
    let ctl = super::super::dev::dev_ctl(d);
    let http = t.http.clone();
    // (drive id, signup answer)
    let drive = Arc::new(Mutex::new((String::new(), Value::Null)));
    let disk = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(e) => {
            s.run_text("a folder for the archive disk", || async {
                Err(e.to_string())
            })
            .await;
            return s;
        }
    };
    let archived_at = Arc::new(Mutex::new(std::path::PathBuf::new()));
    let want = objects();

    s.run_text("a drive signs up and holds files", || async {
        let r = http
            .post(format!("{token_url}/v1/drives"))
            .json(&json!({"tier": "100GB"}))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let st = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        expect(st == 201, format!("signup {st}: {v}"))?;
        let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
        let c = drive_client(&v);
        for o in &want {
            let req = c.put_object(
                now(),
                &o.key,
                o.body.clone(),
                o.content_type,
                vec![(o.meta.0.to_string(), o.meta.1.clone())],
            );
            let (st, _, body) = send(&t.http, req).await.map_err(|e| e.to_string())?;
            expect(
                st == 200,
                format!("PUT {}: {st} {}", o.key, String::from_utf8_lossy(&body)),
            )?;
        }
        *drive.lock().unwrap_or_else(|p| p.into_inner()) = (id.clone(), v);
        Ok(format!("{id}: {} objects", want.len()))
    })
    .await;

    s.run_text(
        "unpaid past its read-only time, the token server's tick locks it",
        || async {
            let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
            let lapsed = azlin_proto::units::UnixSecs::new(now() - UNPAID_FOR_SECS);
            set_drive(&ctl, &id, |f| {
                f.period_until = Some(lapsed);
                true
            })
            .await?;
            let r = http
                .post(format!("{token_url}/v1/dev/tick"))
                .json(&json!({}))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            expect(r.status().is_success(), format!("tick {}", r.status()))?;
            let f = archive::facts(&ctl, &id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            expect(
                f.status == "archived" && f.bucket_locked && f.archive.is_some(),
                format!(
                    "status {}, bucket locked {}, archive row {}",
                    f.status,
                    f.bucket_locked,
                    f.archive.is_some()
                ),
            )?;
            Ok(format!("{id} archived"))
        },
    )
    .await;

    s.run_text("archive export copies it to the disk", || async {
        let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
        let a = archive::export(&ctl, &id, disk.path(), Some("e2e-disk"), true, false)
            .await
            .map_err(|e| format!("{e:#}"))?;
        let path = a.result["path"].as_str().unwrap_or("").to_string();
        expect(
            a.result["objects"] == json!(want.len()),
            format!("{}", a.result),
        )?;
        *archived_at.lock().unwrap_or_else(|p| p.into_inner()) = path.clone().into();
        Ok(path)
    })
    .await;

    // TESTREVIEW27 (e2e_archive.rs:210, :215): the one offline copy is checked before the live
    // one goes, and the latest verify decides. Release-live is refused before any verify. After a
    // verify that passed, a byte flipped in an object file on the disk fails the next verify,
    // which leaves the archive unverified, so release-live is refused again and the live copy
    // stays. The file put back as it was, a verify passes once more before the drop.
    s.run_text("release-live waits for a verify", || async {
        let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
        let ops = super::chaos::ops_for_dev().map_err(|e| format!("{e:#}"))?;
        let early = archive::release_live(&ops, &id, true, false).await;
        expect(early.is_err(), "release-live ran before any verify".into())?;
        let live = archive::live_keys(&ctl, &id)
            .await
            .map_err(|e| format!("{e:#}"))?;
        expect(
            !live.is_empty(),
            "the live copy went before a verify".into(),
        )?;
        Ok("refused before a verify".into())
    })
    .await;

    let verify_whole = |what: &'static str| {
        let ctl = &ctl;
        let drive = &drive;
        async move {
            let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
            archive::verify(ctl, &id, None)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let f = archive::facts(ctl, &id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let verified = f.archive.as_ref().and_then(|a| a.verified_at);
            expect(
                verified.is_some(),
                format!("no verified_at after the {what} verify"),
            )?;
            Ok(format!("{what} verify passed"))
        }
    };
    s.run_text("archive verify reads the copy back whole", || {
        verify_whole("first")
    })
    .await;

    s.run_text(
        "a failed verify after a good one unverifies the copy, and release-live refuses",
        || async {
            let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
            let root = archived_at
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let file = root.join(archive::object_file(1));
            let original = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let mut damaged = original.clone();
            let at = damaged.len() / 2;
            match damaged.get_mut(at) {
                Some(b) => *b ^= 0xff,
                None => damaged.push(0),
            }
            std::fs::write(&file, &damaged).map_err(|e| e.to_string())?;
            let verified = archive::verify(&ctl, &id, None).await;
            // the copy as it was, whatever the verify said
            std::fs::write(&file, &original).map_err(|e| e.to_string())?;
            expect(verified.is_err(), "a damaged copy verified".into())?;
            let f = archive::facts(&ctl, &id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let at = f.archive.as_ref().and_then(|a| a.verified_at);
            expect(
                at.is_none(),
                format!("verified_at {at:?} outlived a failed verify"),
            )?;
            let ops = super::chaos::ops_for_dev().map_err(|e| format!("{e:#}"))?;
            let released = archive::release_live(&ops, &id, true, false).await;
            expect(
                released.is_err(),
                "release-live dropped the live copy after a failed verify".into(),
            )?;
            let live = archive::live_keys(&ctl, &id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            expect(
                live.len() == want.len(),
                format!(
                    "{} of {} live keys after the refused release-live",
                    live.len(),
                    want.len()
                ),
            )?;
            Ok("a flipped byte fails the verify; release-live refused, the live copy kept".into())
        },
    )
    .await;

    s.run_text("archive verify reads the copy back whole again", || {
        verify_whole("second")
    })
    .await;

    s.run_text(
        "archive release-live drops the live copy, the disk keeps it",
        || async {
            let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
            let ops = super::chaos::ops_for_dev().map_err(|e| format!("{e:#}"))?;
            archive::release_live(&ops, &id, true, false)
                .await
                .map_err(|e| format!("{e:#}"))?;
            // the leader purges through Raft; the listing is empty once it applied
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            loop {
                let keys = archive::live_keys(&ctl, &id)
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if keys.is_empty() {
                    return Ok("the live copy is gone".into());
                }
                if std::time::Instant::now() > deadline {
                    return Err(format!("still live after 60 s: {keys:?}"));
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        },
    )
    .await;

    s.run_text(
        "its owner proved it and paid: archive import brings every file back",
        || async {
            let id = drive.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
            // what the token server does once the owner's proof and payment are in
            set_drive(&ctl, &id, |f| {
                if f.status != "archived" {
                    return false;
                }
                f.status = "restore_pending".into();
                true
            })
            .await?;
            let from = archived_at
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            archive::import(&ctl, &id, &from, true, false)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let f = archive::facts(&ctl, &id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            expect(
                f.status == "active",
                format!("status {} after the import", f.status),
            )?;
            Ok("restored".into())
        },
    )
    .await;

    s.run_text(
        "every object reads back with the drive's own credentials, SHA-256 equal, its headers kept",
        || async {
            let v = drive.lock().unwrap_or_else(|p| p.into_inner()).1.clone();
            let c = drive_client(&v);
            // the nodes take the reopened bucket row at their next control poll
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut shown = Vec::new();
            for o in &want {
                let (st, h, body) = loop {
                    let r = send(&t.http, c.get_object(now(), &o.key, None, vec![]))
                        .await
                        .map_err(|e| e.to_string())?;
                    if r.0 == 200 || std::time::Instant::now() > deadline {
                        break r;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                };
                expect(st == 200, format!("GET {}: {st}", o.key))?;
                expect(
                    sha256(&body) == sha256(&o.body),
                    format!(
                        "{}: SHA-256 {} back, {} written",
                        o.key,
                        sha256(&body),
                        sha256(&o.body)
                    ),
                )?;
                expect(
                    header(&h, "content-type") == Some(o.content_type),
                    format!("{}: content-type {:?}", o.key, header(&h, "content-type")),
                )?;
                expect(
                    header(&h, o.meta.0) == Some(o.meta.1.as_str()),
                    format!("{}: {} {:?}", o.key, o.meta.0, header(&h, o.meta.0)),
                )?;
                shown.push(format!("{} {}", o.key, &sha256(&body)[..12]));
            }
            Ok(shown.join(", "))
        },
    )
    .await;
    s
}

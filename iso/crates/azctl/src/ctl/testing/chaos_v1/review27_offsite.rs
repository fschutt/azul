//! REVIEW27 regression scenarios (REGRESS27) for the off-site restore: R15 and R44 need a whole
//! node (the restore writes through placed storage and Raft), so they run in process mode as
//! store scenarios. A known open bug is pending with "RNN open: ..." ([`OPEN`]); its fix lane
//! takes the marker out in the commit of the fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! Declared as a child of `chaos_v1` (`mod review27_offsite;` in chaos_v1.rs), so it uses the
//! store catalogue's own helpers: [`Run`], `seed_step`, `wait_copied`, `dav_fault`.

use super::*;

pub(super) const SCENARIOS: &[StoreScenario] = &[
    StoreScenario {
        name: "r15-offsite-restore-under-writes",
        injects: "the server is lost and rebuilt from the off-site copy over a slow target (1.5 s per request); while the restore writes, clients write new bytes to the 5 keys of the copy the restore reaches last",
        expect: "each of the 5 keys reads back the client's bytes, never the copy's older ones: a restore commits only where the key holds nothing newer (REVIEW27 R15); every other key reads back from the copy",
        events: &[],
        alert: None,
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r44-offsite-restore-in-parallel",
        injects: "the server is lost and rebuilt from the off-site copy of 60 objects over a target that answers each request in 300 ms",
        expect: "the restore writes the objects with bounded parallelism: its writing phase takes well under the 18 s that one object at a time costs (REVIEW27 R44: 1M objects one at a time is a day's RTO); every object reads back",
        events: &[],
        alert: None,
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
];

/// The scenarios above that reproduce a bug not fixed yet: pending with the reason. (R15: fixed
/// by 1c52411f, the restore commits with If-None-Match: *.)
/// R15 fixed by 1c52411f, R44 by ee5c1fe6: both run as regression scenarios.
pub(super) const OPEN: &[(&str, &str)] = &[];

/// Runs the body of one of [`SCENARIOS`]; false for any other name.
pub(super) async fn run_own(r: &Run<'_>, suite: &mut Suite) -> bool {
    match r.sc.name {
        "r15-offsite-restore-under-writes" => restore_under_writes(r, suite).await,
        "r44-offsite-restore-in-parallel" => restore_in_parallel(r, suite).await,
        _ => return false,
    }
    true
}

/// The server is lost and started empty, as `lose_and_restore` does it but without the restore:
/// stopped, its disks wiped but for their burn-in markers and identities (a replacement's
/// install leaves them), its metadata wiped, started, healthy. False when a step failed.
async fn lose(r: &Run<'_>, suite: &mut Suite) -> bool {
    let meta = r.status().await.meta;
    let before = suite.failed();
    suite
        .run(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run("the server is lost: disks and metadata wiped", || async {
            let keep = [MARKER_FILE, FAKE_FILE];
            for label in &r.disks {
                let d = r.disk_dir(label);
                let entries = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
                for e in entries.flatten() {
                    let p = e.path();
                    if keep.iter().any(|k| e.file_name() == *k) {
                        continue;
                    }
                    let gone = if p.is_dir() {
                        std::fs::remove_dir_all(&p)
                    } else {
                        std::fs::remove_file(&p)
                    };
                    gone.map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
            for m in std::iter::once(&meta.primary)
                .chain(meta.mirror.as_ref())
                .filter(|m| !m.is_empty())
            {
                let p = Path::new(m);
                if p.exists() {
                    std::fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
            Ok(format!("{} disks wiped", r.disks.len()))
        })
        .await;
    suite
        .run(&format!("start {} empty", r.node.name), || async {
            r.start()
        })
        .await;
    suite
        .run(&format!("{} is healthy", r.node.name), || async {
            if super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(180)).await {
                Ok("healthy".to_string())
            } else {
                Err("not healthy after 180 s".to_string())
            }
        })
        .await;
    suite.failed() == before
}

/// The restore's progress as `/admin/status` shows it (null before one ran).
async fn restore_state(r: &Run<'_>) -> Value {
    r.status()
        .await
        .offsite
        .and_then(|o| o.restore)
        .unwrap_or_default()
}

/// Waits until the restore's `state` satisfies `ok`; returns its progress then.
async fn wait_restore(
    r: &Run<'_>,
    ok: impl Fn(&str) -> bool,
    limit: Duration,
) -> Result<Value, String> {
    let deadline = Instant::now() + limit;
    loop {
        let st = restore_state(r).await;
        if ok(st["state"].as_str().unwrap_or("")) {
            return Ok(st);
        }
        if Instant::now() > deadline {
            return Err(format!("after {} s: {st}", limit.as_secs()));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// R15: the runbook brings the endpoint up before `offsite restore`, so clients write while the
/// restore runs for hours. The restore commits each object of the copy with no If-None-Match:
/// a key a client wrote meanwhile (AzDrive re-uploading its drive index) is overwritten with the
/// copy's older bytes.
async fn restore_under_writes(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 30, 64 * 1024 + 3).await;
    if objs.len() != 30 {
        return;
    }
    suite
        .run("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    if !lose(r, suite).await {
        return;
    }
    // a slow target: the restore takes about 1.5 s per object, the clients' writes milliseconds
    suite
        .run("the WebDAV target answers in 1.5 s", || {
            dav_fault(json!({"latency_ms": 1500}))
        })
        .await;
    suite
        .run("the off-site restore starts", || {
            r.admin("/admin/offsite/restore", json!({}))
        })
        .await;
    suite
        .run("the restore writes", || async {
            wait_restore(
                r,
                |s| s == "writing" || s == "done",
                Duration::from_secs(600),
            )
            .await
            .map(|v| v.to_string())
        })
        .await;
    // the restore writes the keys in their order: the last five are written last
    let mut keys: Vec<String> = objs.iter().map(|(k, _)| k.clone()).collect();
    keys.sort();
    let late: Vec<String> = keys.split_off(keys.len() - 5);
    let started = Instant::now();
    let mut newer = Vec::new();
    let mut errors = Vec::new();
    // the setup holds only for a key the restore has not written yet: it still answers 404
    let mut reached = Vec::new();
    for k in &late {
        match r.get(k).await {
            Ok((404, _)) => {}
            Ok((st, _)) => reached.push(format!("{k}: {st}")),
            Err(e) => reached.push(e),
        }
        let body = format!("R15: a client's write while the restore runs: {k}\n")
            .repeat(1000)
            .into_bytes();
        let hash = *blake3::hash(&body).as_bytes();
        match r.put(k, body).await {
            Ok((200, _)) => newer.push((k.clone(), hash)),
            Ok((st, _)) => errors.push(format!("{k}: {st}")),
            Err(e) => errors.push(e),
        }
    }
    suite.add(
        "the restore had not reached the 5 keys yet",
        started,
        if reached.is_empty() {
            Ok("each still absent".to_string())
        } else {
            Err(format!(
                "the setup does not hold (the restore wrote them before the clients): {reached:?}"
            ))
        },
    );
    suite.add(
        "clients write new bytes to 5 keys the copy holds",
        started,
        if errors.is_empty() {
            Ok(format!("{} written", newer.len()))
        } else {
            Err(format!("{errors:?}"))
        },
    );
    suite
        .run("the restore ends", || async {
            let st = wait_restore(r, |s| s == "done", Duration::from_secs(900)).await?;
            Ok(super::super::truncate(&st.to_string(), 300))
        })
        .await;
    suite
        .run("the WebDAV target is fast again", || dav_fault(json!({})))
        .await;
    suite
        .run(
            "R15: each key written during the restore reads back the client's bytes",
            || r.reads_back(&newer),
        )
        .await;
    let rest: Vec<(String, [u8; 32])> = objs
        .iter()
        .filter(|(k, _)| !late.contains(k))
        .cloned()
        .collect();
    suite
        .run("every other key reads back from the copy", || {
            r.reads_back(&rest)
        })
        .await;
    events(r, suite).await;
}

/// R44: the restore reads every sidecar of the copy into memory, then writes the objects one at
/// a time (1M objects: 0.5-1 GB of sidecars and a day of sequential GETs). Over a target that
/// answers in 300 ms, one object at a time costs at least 60 x 300 ms = 18 s of writing for 60
/// objects; bounded parallelism takes a fraction of it.
async fn restore_in_parallel(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 60, 16 * 1024 + 5).await;
    if objs.len() != 60 {
        return;
    }
    suite
        .run("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    if !lose(r, suite).await {
        return;
    }
    suite
        .run("the WebDAV target answers in 300 ms", || {
            dav_fault(json!({"latency_ms": 300}))
        })
        .await;
    let started = Instant::now();
    let posted = r.admin("/admin/offsite/restore", json!({})).await;
    let ok = posted.is_ok();
    suite.add("the off-site restore starts", started, posted);
    if !ok {
        let _ = dav_fault(json!({})).await;
        return;
    }
    // when the restore was first seen writing, and when it ended
    let mut writing_at: Option<Instant> = None;
    let deadline = Instant::now() + Duration::from_secs(900);
    let ended: Result<(Value, Instant), String> = loop {
        let st = restore_state(r).await;
        match st["state"].as_str() {
            Some("writing") if writing_at.is_none() => writing_at = Some(Instant::now()),
            Some("done") => break Ok((st, Instant::now())),
            _ => {}
        }
        if Instant::now() > deadline {
            break Err(format!("the restore is not done after 900 s: {st}"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    suite
        .run("the WebDAV target is fast again", || dav_fault(json!({})))
        .await;
    let check = match ended {
        Err(e) => Err(e),
        Ok((st, done_at)) => {
            let total = done_at.duration_since(started).as_secs_f64();
            match writing_at {
                Some(w) => {
                    let writing = done_at.duration_since(w).as_secs_f64();
                    if writing < 9.0 {
                        Ok(format!(
                            "wrote 60 objects in {writing:.1} s ({total:.1} s in all)"
                        ))
                    } else {
                        Err(format!(
                            "R44: the restore wrote 60 objects in {writing:.1} s over a target that \
                             answers in 300 ms: one object at a time (at least 18 s; 1M objects take \
                             a day); {}",
                            super::super::truncate(&st.to_string(), 200)
                        ))
                    }
                }
                // a restore that never showed a writing state: its whole run, whose listing
                // alone reads 60 sidecars (18 s one at a time)
                None if total < 30.0 => Ok(format!("restored 60 objects in {total:.1} s")),
                None => Err(format!(
                    "R44: the restore of 60 objects took {total:.1} s over a target that answers \
                     in 300 ms: one request at a time; {}",
                    super::super::truncate(&st.to_string(), 200)
                )),
            }
        }
    };
    suite.add(
        "R44: the restore writes with bounded parallelism",
        Instant::now(),
        check,
    );
    suite
        .run("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

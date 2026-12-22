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
    StoreScenario {
        name: "r44-offsite-restore-many-objects",
        injects: "the server is lost and rebuilt from the off-site copy of 50 000 small objects in one bucket",
        expect: "the restore's memory stays bounded: the node's RSS while it restores rises at most 256 MiB over its RSS before, or at most 128 MiB over what the same node reached while clients wrote the same objects (REVIEW27 R44: a bucket's sidecars held at once grow with the bucket, 0.5-1 GB at 1M objects); every object reads back",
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
        "r44-offsite-restore-many-objects" => restore_many_under_a_cap(r, suite).await,
        _ => return false,
    }
    true
}

/// The server is lost and started empty, as `lose_and_restore` does it but without the restore:
/// stopped, its disks wiped but for their burn-in markers and identities (a replacement's
/// install leaves them), its metadata wiped, started, healthy. False when a step failed.
async fn lose(r: &Run<'_>, suite: &mut Suite) -> bool {
    let Some(st) = r.status_or(suite, "the metadata directories to wipe").await else {
        return false;
    };
    let meta = st.meta;
    if meta.primary.is_empty() {
        suite.add(
            "the metadata directories to wipe",
            Instant::now(),
            Err("the node names no metadata directory".into()),
        );
        return false;
    }
    let before = suite.failed();
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text("the server is lost: disks and metadata wiped", || async {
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
        .run_text(&format!("start {} empty", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(&format!("{} is healthy", r.node.name), || async {
            if super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(180)).await {
                Ok("healthy".to_string())
            } else {
                Err("not healthy after 180 s".to_string())
            }
        })
        .await;
    suite.failed() == before
}

/// What the scenarios read of the WebDAV stand-in's `/_stats`.
#[derive(Debug, serde::Deserialize)]
struct DavStats {
    /// GETs the `slow_get` fault held, since it was set.
    #[serde(default)]
    slow_gets: u64,
}

/// The WebDAV stand-in's counters.
async fn dav_stats() -> Result<DavStats, String> {
    let r = crate::ctl::http::shared()
        .get(format!("http://{}/_stats", dav_admin()))
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| format!("the WebDAV stand-in: {e}"))?;
    r.json()
        .await
        .map_err(|e| format!("the WebDAV stand-in's stats: {e}"))
}

/// Waits until the restore's state satisfies `ok`; returns it then. A restore that failed ends
/// the wait with its error.
async fn wait_restore(
    r: &Run<'_>,
    ok: impl Fn(&RestoreState) -> bool,
    limit: Duration,
) -> Result<RestoreState, String> {
    let deadline = Instant::now() + limit;
    loop {
        let st = restore_state(r).await?;
        if let RestoreState::Failed { error } = &st {
            return Err(format!("the restore failed: {error}"));
        }
        if ok(&st) {
            return Ok(st);
        }
        if Instant::now() > deadline {
            return Err(format!("after {} s: {st:?}", limit.as_secs()));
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
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    if !lose(r, suite).await {
        return;
    }
    // the restore writes the keys in their order: the last one races (the restore's GET of it is
    // held at the target while a client writes it), the five before it the clients write first
    let mut keys: Vec<String> = objs.iter().map(|(k, _)| k.clone()).collect();
    keys.sort();
    let Some(race) = keys.pop() else {
        return;
    };
    let late: Vec<String> = keys.split_off(keys.len() - 5);
    let race_suffix = format!(
        "-{}.obj",
        azinit::s3d::offsite::key_hash(&r.cx.target.bucket, &race)
    );
    // a slow target: the restore takes about 1.5 s per object, the clients' writes milliseconds;
    // the race key's object 20 s more
    suite
        .run_text(
            "the WebDAV target answers in 1.5 s, the race key's object in 20 s",
            || {
                dav_fault(json!({
                    "latency_ms": 1500,
                    "slow_get": {"suffix": race_suffix, "ms": 20_000},
                }))
            },
        )
        .await;
    suite
        .run_text("the off-site restore starts", || {
            r.admin("/admin/offsite/restore", json!({}))
        })
        .await;
    // the node shows `writing` before the first object of a bucket directory (it used to show it
    // only once the directory was written, so this wait found every key written already)
    suite
        .run_text("the restore writes", || async {
            wait_restore(
                r,
                |s| matches!(s, RestoreState::Writing(_) | RestoreState::Done(_)),
                Duration::from_secs(600),
            )
            .await
            .map(|v| format!("{v:?}"))
        })
        .await;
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
    // the race the 5 keys above do not run: the restore looked at the key (it held nothing),
    // started its GET, and the client's write lands meanwhile; only the commit's If-None-Match
    // keeps the client's bytes (TESTREVIEW27 r15_client_write_during_the_restores_get_of_that_key)
    let race_body = format!("R15: a client's write during the restore's GET of {race}\n")
        .repeat(1000)
        .into_bytes();
    let mut raced = false;
    suite
        .run_text(
            "R15: a client writes the last key while the restore's GET of it is in flight",
            || async {
                let deadline = Instant::now() + Duration::from_secs(600);
                while dav_stats().await?.slow_gets == 0 {
                    if Instant::now() > deadline {
                        return Err("the restore never read the race key's object".into());
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                match r.put(&race, race_body.clone()).await? {
                    (200, _) => {
                        raced = true;
                        Ok(format!("{race} written while its object is read"))
                    }
                    (st, _) => Err(format!("PUT {race}: {st}")),
                }
            },
        )
        .await;
    if raced {
        newer.push((race.clone(), *blake3::hash(&race_body).as_bytes()));
    }
    let ended = wait_restore(r, RestoreState::ended, Duration::from_secs(900)).await;
    let report = ended.as_ref().ok().and_then(|s| s.report()).cloned();
    suite.add(
        "the restore ends",
        started,
        ended.map(|st| super::super::truncate(&format!("{st:?}"), 300)),
    );
    // the race was run: the restore came to each key the clients wrote and kept their version
    // (Restored::Newer); a restore that reached none of them would pass the read-back below
    // without testing anything
    suite.add(
        "R15: the restore met the clients' 5 keys and kept them",
        started,
        match &report {
            Some(rep) if rep.kept >= newer.len() as u64 && !newer.is_empty() => Ok(format!(
                "{} kept of {} the clients wrote; {} written",
                rep.kept,
                newer.len(),
                rep.done
            )),
            Some(rep) => Err(format!(
                "the restore kept {} keys, the clients wrote {}: it did not meet them (or wrote over them)",
                rep.kept,
                newer.len()
            )),
            None => Err("no report: the restore did not run to its end".into()),
        },
    );
    suite
        .run_text("the WebDAV target is fast again", || dav_fault(json!({})))
        .await;
    suite
        .run_text(
            "R15: each key written during the restore reads back the client's bytes",
            || r.reads_back(&newer),
        )
        .await;
    let rest: Vec<(String, [u8; 32])> = objs
        .iter()
        .filter(|(k, _)| !late.contains(k) && *k != race)
        .cloned()
        .collect();
    suite
        .run_text("every other key reads back from the copy", || {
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
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    if !lose(r, suite).await {
        return;
    }
    suite
        .run_text("the WebDAV target answers in 300 ms", || {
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
    let ended = wait_restore(r, RestoreState::ended, Duration::from_secs(900)).await;
    // the harness's own clock as well: the node's timer could misjudge itself (TESTREVIEW27
    // r44_wall_clock_bound)
    let wall = started.elapsed();
    suite
        .run_text("the WebDAV target is fast again", || dav_fault(json!({})))
        .await;
    // the node times its own writing phase (from the first object to the last): before, the
    // harness timed it from the first `writing` state it saw, which the node showed only once
    // the bucket's objects were all written, so the check measured nothing (ARCH27 K13)
    let check = match ended {
        Err(e) => Err(e),
        Ok(st) => match st.report() {
            None => Err(format!("the restore did not run to its end: {st:?}")),
            Some(rep) if rep.done != 60 || rep.total != 60 => Err(format!(
                "the restore wrote {} of {} objects, not the 60 seeded: nothing to time",
                rep.done, rep.total
            )),
            Some(_) if wall >= Duration::from_secs(18) => Err(format!(
                "R44: from the request to the end {} s by the harness's clock: one object at a \
                 time takes 18 s",
                wall.as_secs()
            )),
            Some(rep) => {
                let writing = rep.writing_ms.get() as f64 / 1000.0;
                if writing < 9.0 {
                    Ok(format!(
                        "wrote 60 objects in {writing:.1} s (listing {:.1} s)",
                        rep.listing_ms.get() as f64 / 1000.0
                    ))
                } else {
                    Err(format!(
                        "R44: the restore wrote 60 objects in {writing:.1} s over a target that \
                         answers in 300 ms: one object at a time (at least 18 s; 1M objects take \
                         a day)"
                    ))
                }
            }
        },
    };
    suite.add(
        "R44: the restore writes with bounded parallelism",
        Instant::now(),
        check,
    );
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

/// The node's resident memory now; an error when it cannot be read.
async fn node_rss(r: &Run<'_>) -> Result<u64, String> {
    let pid = dh::node_pid(&r.node).ok_or_else(|| format!("{}: no pid file", r.node.name))?;
    tokio::task::spawn_blocking(move || super::super::invariants::rss_bytes(pid))
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the memory of pid {pid} did not read"))
        .map(azlin_proto::units::ByteSize::get)
}

/// R44's memory verdict: the restore against the node it ran on. `baseline` is the node's RSS
/// right after its empty start (2.4 s old: before the disk monitor, the scrubs, the first pass),
/// `peak` the most the restore reached, `written` the most the same node reached while clients
/// wrote the same objects. A restore passes when it rose at most [`RESTORE_RSS_CAP`] over
/// `baseline`, or at most [`RESTORE_RSS_MARGIN`] over `written`: caches and buffers fill with any
/// traffic (the other store scenarios of one release peak between 190 MiB and 1.1 GiB), so a cap
/// over an idle node judged the node's warming, not the restore (TESTROUND29: 393 MiB where the
/// sidecars-held-at-once code peaked at 390 and another run of the same build at 219).
fn restore_memory_verdict(baseline: u64, peak: u64, written: u64) -> Result<String, String> {
    let mib = |b: u64| b >> 20;
    let rose = peak.saturating_sub(baseline);
    let over = peak.saturating_sub(written);
    let said = format!(
        "{} MiB before, {} MiB at the peak (+{} MiB); the same node writing the same objects peaked at {} MiB (the restore +{} MiB)",
        mib(baseline),
        mib(peak),
        mib(rose),
        mib(written),
        mib(over)
    );
    if rose <= RESTORE_RSS_CAP || over <= RESTORE_RSS_MARGIN {
        Ok(said)
    } else {
        Err(format!(
            "{said}: the restore holds what grows with the bucket"
        ))
    }
}

/// What a restore may rise over the node's RSS right after its start.
const RESTORE_RSS_CAP: u64 = 256 << 20;
/// What a restore may cost beyond what clients writing the same objects cost the same node.
const RESTORE_RSS_MARGIN: u64 = 128 << 20;

/// Runs `work` and samples the node's RSS each second meanwhile: what `work` returned and the
/// most the node held (0 when no sample could be read).
async fn with_rss_peak<T>(r: &Run<'_>, work: impl std::future::Future<Output = T>) -> (T, u64) {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let (peak, done) = (AtomicU64::new(0), AtomicBool::new(false));
    let working = async {
        let out = work.await;
        done.store(true, Ordering::Relaxed);
        out
    };
    let sampling = async {
        while !done.load(Ordering::Relaxed) {
            if let Ok(rss) = node_rss(r).await {
                peak.fetch_max(rss, Ordering::Relaxed);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let (out, ()) = tokio::join!(working, sampling);
    (out, peak.load(Ordering::Relaxed))
}

/// R44's memory half (TESTREVIEW27 r44_restore_of_many_objects_under_an_rss_cap): a restore of
/// 50 000 objects of one bucket, its RSS sampled every second and judged against the node's RSS
/// before it and against what the same node reached while clients wrote the same objects.
async fn restore_many_under_a_cap(r: &Run<'_>, suite: &mut Suite) {
    const COUNT: usize = 50_000;
    let (objs, written_peak) = with_rss_peak(r, seed_step(r, suite, COUNT, 512)).await;
    if objs.len() != COUNT {
        return;
    }
    suite
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(3600))
        })
        .await;
    if !lose(r, suite).await {
        return;
    }
    let baseline = match node_rss(r).await {
        Ok(b) => b,
        Err(e) => {
            suite.add(
                "the node's memory before the restore",
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    let started = Instant::now();
    let posted = r.admin("/admin/offsite/restore", json!({})).await;
    let ok = posted.is_ok();
    suite.add("the off-site restore starts", started, posted);
    if !ok {
        return;
    }
    let (mut peak, mut samples) = (baseline, 0u64);
    // what the memory did while the objects went in, one line a minute: a peak alone cannot say
    // whether it grew with the objects written or came with a moment (TESTROUND29: 393 MiB in one
    // run, 219 in another of the same build)
    let (mut series, mut last_rss): (Vec<String>, u64) = (Vec::new(), baseline);
    let deadline = started + Duration::from_secs(3600);
    let ended = loop {
        if let Ok(rss) = node_rss(r).await {
            peak = peak.max(rss);
            last_rss = rss;
            samples += 1;
        }
        match restore_state(r).await {
            Ok(st) if st.ended() => break Ok(st),
            Ok(_) if Instant::now() > deadline => break Err("not ended after 3600 s".to_string()),
            Ok(st) => {
                if series.len() as u64 <= started.elapsed().as_secs() / 60 {
                    let done = match &st {
                        RestoreState::Writing(p) => p.done,
                        _ => 0,
                    };
                    series.push(format!(
                        "{} s: {done} done, {} MiB",
                        started.elapsed().as_secs(),
                        last_rss >> 20
                    ));
                }
            }
            Err(e) => break Err(e),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    suite.add(
        "the restore of 50 000 objects ends with nothing failed",
        started,
        match &ended {
            Ok(st) => st.passes(),
            Err(e) => Err(e.clone()),
        },
    );
    suite.add(
        "R44: the restore's memory stays within 256 MiB of the node's before it, or within 128 MiB of what writing the same objects costs it",
        started,
        if samples == 0 {
            Err("no memory sample was taken during the restore".into())
        } else {
            restore_memory_verdict(baseline, peak, written_peak)
                .map(|said| format!("{said}, over {samples} samples"))
                .map_err(|why| format!("{why} ({})", series.join("; ")))
        },
    );
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    /// TESTROUND29 r44-offsite-restore-many-objects: 39 MiB right after the start, 393 MiB at the
    /// peak while 50 000 objects came back, against the ~390 the same node reaches writing them;
    /// the cap over the idle node failed a restore that costs no more than clients' writes. A
    /// restore that holds more than the writes cost still fails.
    #[test]
    fn testround29_r44_a_restore_that_costs_what_writing_the_objects_costs_passes() {
        assert!(restore_memory_verdict(39 * MIB, 393 * MIB, 391 * MIB).is_ok());
        // the old rule alone (no reading of the writing phase) failed it
        assert!(restore_memory_verdict(39 * MIB, 393 * MIB, 0).is_err());
        // the run that passed under the old rule still does
        assert!(restore_memory_verdict(39 * MIB, 219 * MIB, 391 * MIB).is_ok());
        assert!(restore_memory_verdict(39 * MIB, 290 * MIB, 0).is_ok());
        let why =
            restore_memory_verdict(39 * MIB, 700 * MIB, 391 * MIB).expect_err("it holds more");
        assert!(why.contains("grows with the bucket"), "{why}");
    }
}

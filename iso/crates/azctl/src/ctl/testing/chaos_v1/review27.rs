//! REVIEW27's regression scenarios (REGRESS27): one per finding that a real stack shows, each
//! reproducing the failure REVIEW27 describes end to end on a process-mode stack. The findings
//! below the stack's reach have their tests in azinit (`src/s3d/review27/`); the index of all 46 is
//! `docs/REVIEW27-TESTS.md`.
//!
//! A scenario of a finding that is still open is listed in [`OPEN`]: `--scenario` reports it as
//! pending ("pending: needs the RNN fix (RNN open: ...)") without bringing an environment up, and
//! the catalogue counts it apart from the failures. `AZLIN_CHAOS_RUN_OPEN` runs it anyway: `all`,
//! or scenario names / R-ids separated by spaces or commas. A fix lane runs its scenario that way
//! to see it fail before the fix and pass after it, and deletes its row from [`OPEN`] in the
//! commit of the fix.

use super::*;

use azlin_proto::s3req::S3Client;
use azlin_proto::units::ByteSize;

/// Names the open scenarios to run anyway (`all`, names, R-ids).
pub const RUN_OPEN_ENV: &str = "AZLIN_CHAOS_RUN_OPEN";

pub const CATALOGUE: &[StoreScenario] = &[
    StoreScenario {
        name: "r01-meta-disk-unmounted",
        injects: "stage 0 as production lays it out (no metadata SSD: the group on the first data disk); 20 objects; the node restarts with azlin-data0 not mounted, then again with it back",
        expect: "no seeded object reads 404 and no new, empty metadata group serves while azlin-data0 is out (the node may refuse to serve instead); every object acknowledged at any time reads back once it is back (I1)",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r03-later-server-leads",
        injects: "stage 1' (servers added as `server add` adds them: into the cluster's block since 78fdf443); a PUT and a multipart upload through every server, first while n1 leads the metadata group, then with the leadership moved to n2 or n3",
        expect: "every server takes S3 for the bucket and every write is acknowledged, whoever leads (design §8.3: any server takes an S3 request for any bucket); before the fix a later server in a staging block of its own refused the bucket (WrongBlock) and, as the leader, every write for it (\"not in this leader's control state\")",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r05-fd-shortage",
        injects: "the node starts with a soft limit of 256 open files (production's soft limit is 1024 against thousands of connections); 248 idle S3 connections (under the node's 256 per address: all come from 127.0.0.1) hold its descriptors for 40 s, then go",
        expect: "the node raises its soft limit at start, so it takes a write while 248 idle clients hold connections; no disk is failed for EMFILE; writes resume within a minute of the clients going, without an operator",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r07-disk-fails-elsewhere",
        injects: "stage 1': 300 objects; one disk of n2 fails (pulled and marked failed); no `map apply`",
        expect: "every PG of every server returns to 6 of 6 by itself: the servers acting for the disk's groups see it out through the committed liveness overlay and rebuild its shards on substitutes",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r09-scrub-with-a-lost-chunk",
        injects: "the off-site copy is down; one chunk loses 3 of its 6 shards (it cannot come back); then a needle of another group rots on a healthy disk and a deep scrub of that disk is asked for",
        expect: "the scrub finds the rotten needle within 5 minutes (a scrub_finding): one group that cannot be repaired does not stop scrubbing and auditing on the whole server",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::REPAIR, f::SCRUB],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r12-dense-drain-rate",
        injects: "1800 one-chunk objects (about 900 shards on each disk, about one per group); one disk answers every I/O 200 ms late and is drained",
        expect: "the drain settles at least 5 shards a second (strays across groups at once, one fdatasync per batch of drops; one stray at a time with a synced drop each takes over 0.4 s a shard), and a dropped stray is not logged as a bad shard (no shard_forgotten WARN)",
        events: &[],
        alert: None,
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r14-three-disks-die-with-uncopied",
        injects: "800 one-chunk objects the copy holds, then 1600 written while the copy's target refuses (versions inside the copier's lag); 3 disks die (a chunk loses 3 of its 6 shards one time in 11: about 145 never-copied chunks lost for good, so their versions are set aside, and about 73 copied ones that must come back)",
        expect: "every object the copy holds reads back within 10 minutes: lost chunks the copy lacks are not asked of it again and again, ahead of the ones it has",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::REPAIR, f::OFFSITE],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r19-blackholed-server-reads",
        injects: "stage 1': a 64 MiB object; a server that holds 2 of every chunk's 6 positions is frozen (SIGSTOP: connections hang, no RST), then the object is read through n1",
        expect: "once the leader counts the server down (about 13 s) the read skips it: the whole object reads back within 30 s, not 5-30 s per chunk",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r23-isolated-leader-holds-puts",
        injects: "stage 1' with n1 leading: every server's cluster calls are blackholed (the leader is cut off from its majority), and a PUT goes straight to the leader",
        expect: "the PUT is answered (a 503 to retry elsewhere) within 15 s, not held for as long as the partition lasts",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r24-stalled-readers",
        injects: "32 clients GET a 32 MiB object, read the response head and then stop reading for 150 s",
        expect: "the node ends each stalled response within 2 minutes (a send deadline), so a stalled reader does not hold its chunks, its read task and its slot for ever; other GETs keep working",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r26-restart-mid-backfill",
        injects: "300 objects; repair paused; 5 disks join in one signed epoch (about 5/17 of the positions move); the node restarts before any shard moved",
        expect: "no group and no chunk is counted lost after the restart (no piece_lost): the shards at their old homes count as long as the earlier epoch is unsettled; the backfill then settles and every object reads back",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::PLACEMENT, f::REPAIR],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r34-burnin-before-the-map",
        injects: "20 objects; the node restarts with its map cache removed and the control database down (no map loads), and a burn-in with wipe is asked, confirmed by the tag, for a disk that holds shards",
        expect: "the burn-in is refused (409) while shards/ holds volumes the store cannot count, and the disk keeps its shards",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "r45-disk-changes-while-turso-down",
        injects: "a disk's row is in Turso; the control database stops; the disk's SMART 5 climbs until the monitor advises draining it (the row's upload fails); the control database comes back",
        expect: "the changed row (drain-advised) reaches Turso within 2 minutes of its return, not up to an hour later",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
];

/// The open findings' scenarios and why each is pending. A fix lane deletes its row in the commit
/// of the fix.
pub const OPEN: &[(&str, &str)] = &[];

/// Scenarios that run as production lays a server out: no metadata SSD, the group on the first
/// data disk (`azctl test chaos` leaves `AZLIN_DEV_META_SSD` unset for them).
pub const WITHOUT_META_SSD: &[&str] = &["r01-meta-disk-unmounted"];

/// Scenarios that edit a node's files, signal or start its process themselves: process mode only.
const LOCAL: &[&str] = &[
    "r15-offsite-restore-under-writes",
    "r44-offsite-restore-in-parallel",
    "r01-meta-disk-unmounted",
    "r05-fd-shortage",
    "r09-scrub-with-a-lost-chunk",
    "r19-blackholed-server-reads",
    "r26-restart-mid-backfill",
    "r34-burnin-before-the-map",
    "r45-disk-changes-while-turso-down",
];

/// Every regression scenario: this file's and the off-site restore's ([`super::review27_offsite`]).
pub fn all() -> impl Iterator<Item = &'static StoreScenario> {
    CATALOGUE
        .iter()
        .chain(super::review27_offsite::SCENARIOS.iter())
}

pub fn find(name: &str) -> Option<&'static StoreScenario> {
    all().find(|s| s.name == name)
}

pub fn without_meta_ssd(name: &str) -> bool {
    WITHOUT_META_SSD.contains(&name)
}

/// Why the scenario `name` is pending: its finding is open and [`RUN_OPEN_ENV`] does not name it.
/// None for a fixed finding's scenario, or one of another catalogue.
pub fn open(name: &str) -> Option<String> {
    let (_, why) = OPEN
        .iter()
        .chain(super::review27_offsite::OPEN.iter())
        .find(|(n, _)| *n == name)?;
    let id = name.split('-').next().unwrap_or(name);
    let asked = crate::ctx::var(RUN_OPEN_ENV).unwrap_or_default();
    let forced = asked
        .split([',', ' '])
        .map(str::trim)
        .any(|w| w == "all" || w == "1" || w == name || w.eq_ignore_ascii_case(id));
    if forced {
        None
    } else {
        Some(format!(
            "open REVIEW27 finding: the {} fix ({why})",
            id.to_ascii_uppercase()
        ))
    }
}

pub(super) async fn own(r: &Run<'_>, suite: &mut Suite) {
    if r.cx.dev.dev.mode == "vms" && LOCAL.contains(&r.sc.name) {
        suite.skip_for(
            "skipped in VM mode",
            Unrun::VmMode,
            "skipped in VM mode (the scenario edits the node's files or starts its process)",
        );
        return;
    }
    if super::review27_offsite::run_own(r, suite).await {
        return;
    }
    match r.sc.name {
        "r01-meta-disk-unmounted" => r01(r, suite).await,
        "r03-later-server-leads" => r03(r, suite).await,
        "r05-fd-shortage" => r05(r, suite).await,
        "r07-disk-fails-elsewhere" => r07(r, suite).await,
        "r09-scrub-with-a-lost-chunk" => r09(r, suite).await,
        "r12-dense-drain-rate" => r12(r, suite).await,
        "r14-three-disks-die-with-uncopied" => r14(r, suite).await,
        "r19-blackholed-server-reads" => r19(r, suite).await,
        "r23-isolated-leader-holds-puts" => r23(r, suite).await,
        "r24-stalled-readers" => r24(r, suite).await,
        "r26-restart-mid-backfill" => r26(r, suite).await,
        "r34-burnin-before-the-map" => r34(r, suite).await,
        "r45-disk-changes-while-turso-down" => r45(r, suite).await,
        other => suite.add(
            "a body for the scenario",
            Instant::now(),
            Err(format!("{other} has no body in review27")),
        ),
    }
}

// ---- helpers ------------------------------------------------------------------------------------

/// An S3 client that talks to one server directly, past the balancer.
fn client_of(r: &Run<'_>, n: &DevNode) -> S3Client {
    r.cx.target.for_node(&format!("http://127.0.0.1:{}", n.s3))
}

/// The S3 error of an answer's body, in a few words.
fn s3_error(body: &[u8]) -> String {
    let xml = String::from_utf8_lossy(body);
    let e = azlin_proto::s3req::parse_error(&xml);
    if e.code.is_empty() {
        super::super::truncate(&xml, 120)
    } else {
        format!("{}: {}", e.code, super::super::truncate(&e.message, 120))
    }
}

/// PUTs one object through `c`; an answer other than 200 is an error naming it.
async fn put_via(r: &Run<'_>, c: &S3Client, key: &str, body: Vec<u8>) -> Result<String, String> {
    let t = &r.cx.target;
    let (st, _, b) = send(&t.http, c.put_object((t.now)(), key, body, "", vec![]))
        .await
        .map_err(|e| format!("PUT {key}: {e:#}"))?;
    if st == 200 {
        Ok("200".into())
    } else {
        Err(format!("PUT {st} {}", s3_error(&b)))
    }
}

/// A multipart upload of one 1 MiB part through `c`: create, part, complete.
async fn multipart_via(r: &Run<'_>, c: &S3Client, key: &str) -> Result<String, String> {
    let t = &r.cx.target;
    let (st, _, b) = send(&t.http, c.create_multipart((t.now)(), key, ""))
        .await
        .map_err(|e| format!("CreateMultipartUpload {key}: {e:#}"))?;
    if st != 200 {
        return Err(format!("CreateMultipartUpload {st} {}", s3_error(&b)));
    }
    let xml = String::from_utf8_lossy(&b).to_string();
    let id = azlin_proto::s3req::xml_text(&xml, "UploadId")
        .ok_or_else(|| format!("no UploadId in {}", super::super::truncate(&xml, 200)))?
        .to_string();
    let part = pattern(key, ByteSize::of_len(1 << 20));
    let (st, h, b) = send(&t.http, c.upload_part((t.now)(), key, &id, 1, part))
        .await
        .map_err(|e| format!("UploadPart {key}: {e:#}"))?;
    if st != 200 {
        return Err(format!("UploadPart {st} {}", s3_error(&b)));
    }
    let etag = super::super::header(&h, "etag").unwrap_or("").to_string();
    let (st, _, b) = send(
        &t.http,
        c.complete_multipart((t.now)(), key, &id, &[(1, etag)], vec![]),
    )
    .await
    .map_err(|e| format!("CompleteMultipartUpload {key}: {e:#}"))?;
    if st != 200 {
        return Err(format!("CompleteMultipartUpload {st} {}", s3_error(&b)));
    }
    Ok("200".into())
}

/// PUTs `count` objects of `size` bytes under `prefix` through `c`.
async fn seed_via(
    r: &Run<'_>,
    c: &S3Client,
    prefix: &str,
    count: usize,
    size: usize,
) -> Result<Vec<(String, [u8; 32])>, String> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let key = format!("{prefix}{i:06}");
        let body = pattern(&key, ByteSize::of_len(size));
        let hash = *blake3::hash(&body).as_bytes();
        put_via(r, c, &key, body).await?;
        out.push((key, hash));
    }
    Ok(out)
}

/// Every object in `objs` reads back with its hash through `c`.
async fn reads_back_via(
    r: &Run<'_>,
    c: &S3Client,
    objs: &[(String, [u8; 32])],
) -> Result<String, String> {
    let t = &r.cx.target;
    let mut bad = Vec::new();
    for (key, hash) in objs {
        match send(&t.http, c.get_object((t.now)(), key, None, vec![])).await {
            Ok((200, _, body)) if blake3::hash(&body).as_bytes() == hash => {}
            Ok((200, _, _)) => bad.push(format!("{key}: WRONG BYTES")),
            Ok((st, _, body)) => bad.push(format!("{key}: {st} {}", s3_error(&body))),
            Err(e) => bad.push(format!("{key}: {e:#}")),
        }
    }
    if bad.is_empty() {
        Ok(format!("{} objects read back", objs.len()))
    } else {
        Err(format!(
            "{} of {}: {:?}",
            bad.len(),
            objs.len(),
            &bad[..bad.len().min(5)]
        ))
    }
}

/// `node_events` rows of `kind` since `since` (their folded counts summed).
async fn events_count(dev: &DevView, kind: &str, since: i64) -> Result<i64, String> {
    let rows = dev
        .ctl()
        .rows(
            "select coalesce(sum(count), 0) as n from node_events where kind = ? and at >= ?",
            azlin_proto::args![kind, since],
        )
        .await
        .map_err(|e| e.to_string())?;
    rows.first()
        .and_then(|r| r.get("n"))
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| format!("the count of {kind} events did not read: {rows:?}"))
}

/// Restarts the node and waits until the balancer routes to it again.
async fn restart(r: &Run<'_>) -> Result<String, String> {
    r.stop().await?;
    r.start().await?;
    if !super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
        return Err(format!(
            "{} is not healthy 120 s after its start",
            r.node.name
        ));
    }
    r.routed(Duration::from_secs(30)).await
}

/// Waits until some node of `dev` names a metadata leader.
async fn wait_leader(dev: &DevView, limit: Duration) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(l) = dev.leader().await {
            return Ok(l);
        }
        if Instant::now() > deadline {
            return Err(format!("no metadata leader after {} s", limit.as_secs()));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Kills the leader `who` and waits until another server leads, then starts `who` again.
async fn depose(dev: &DevView, who: &DevNode) -> Result<String, String> {
    dh::kill_node(who, true)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let next = loop {
        match dev.leader().await {
            Some(l) if l != who.name => break l,
            _ if Instant::now() > deadline => {
                return Err(format!("no leader but {} 60 s after its kill", who.name))
            }
            _ => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    };
    dh::restart_node(dev, who).map_err(|e| format!("{e:#}"))?;
    if !super::super::invariants::wait_healthy(dev, Duration::from_secs(120)).await {
        return Err(format!("{} is not healthy 120 s after its start", who.name));
    }
    Ok(next)
}

/// Makes `want` the metadata leader: kills whoever else leads until an election picks it.
async fn lead_on(dev: &DevView, want: &DevNode) -> Result<String, String> {
    for _ in 0..8 {
        let leader = wait_leader(dev, Duration::from_secs(60)).await?;
        if leader == want.name {
            return Ok(format!("{leader} leads"));
        }
        let Some(other) = dev.node(&leader).cloned() else {
            return Err(format!("the leader {leader} is no node of the environment"));
        };
        depose(dev, &other).await?;
    }
    Err(format!("{} did not win one of 8 elections", want.name))
}

/// Moves the leadership off `from`: kills it while it leads until another server does.
async fn lead_off(dev: &DevView, from: &DevNode) -> Result<String, String> {
    for _ in 0..4 {
        let leader = wait_leader(dev, Duration::from_secs(60)).await?;
        if leader != from.name {
            return Ok(leader);
        }
        depose(dev, from).await?;
    }
    Err(format!("{} still leads after 4 elections", from.name))
}

// ---- R01 ----------------------------------------------------------------------------------------

/// azlin-data0 "not mounted": its directory moved aside and a plain file in its place, so the node
/// cannot use the path (as `usable_data_dirs` leaves out a mount point that does not list).
fn unmount(dir: &Path) -> Result<String, String> {
    let aside = dir.with_extension("unmounted");
    std::fs::rename(dir, &aside).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir, b"not mounted\n").map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(format!("{} moved to {}", dir.display(), aside.display()))
}

fn remount(dir: &Path) -> Result<String, String> {
    let aside = dir.with_extension("unmounted");
    if dir.is_file() {
        std::fs::remove_file(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::rename(&aside, dir).map_err(|e| format!("{}: {e}", aside.display()))?;
    Ok(format!("{} back", dir.display()))
}

async fn r01(r: &Run<'_>, suite: &mut Suite) {
    // since d8f30fa8 the group is mirrored on a second data disk without an SSD: only the SSD
    // layout (`AZLIN_DEV_META_SSD`, the stage-0 default of the other scenarios) is the wrong one
    let Some(st) = r.status_or(suite, "the node's metadata layout").await else {
        return;
    };
    if st.meta.primary.contains("/ssd") {
        suite.add(
            "the production layout: the metadata group on the data disks",
            Instant::now(),
            Err(format!(
                "the node keeps its group in {} (mirror {:?}): run the scenario alone (`--scenario r01-meta-disk-unmounted`), which starts the stack without the SSD",
                st.meta.primary, st.meta.mirror
            )),
        );
        return;
    }
    // the disk unmounted is the one the group is on: a restart without another disk proves
    // nothing about R01 (TESTREVIEW27 r01_the_unmounted_disk_holds_the_group)
    let holder = r
        .disks
        .iter()
        .find(|l| Path::new(&st.meta.primary).starts_with(r.disk_dir(l)))
        .cloned();
    let Some(first) = holder else {
        suite.add(
            "r01_the_unmounted_disk_holds_the_group",
            Instant::now(),
            Err(format!(
                "the group's {} is on none of the data disks",
                st.meta.primary
            )),
        );
        return;
    };
    suite.add(
        "r01_the_unmounted_disk_holds_the_group",
        Instant::now(),
        Ok(format!("{first} holds {}", st.meta.primary)),
    );
    let objs = seed_step(r, suite, 20, 64 * 1024).await;
    let dir = r.disk_dir(&first);
    suite
        .run_text(&format!("restart with {first} not mounted"), || async {
            r.stop().await?;
            let what = unmount(&dir)?;
            r.start().await?;
            // the node may refuse to serve without its group; it must not serve an empty one
            let healthy =
                super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(90)).await;
            Ok(format!("{what}; healthy: {healthy}"))
        })
        .await;
    let mut written = Vec::new();
    suite
        .run_text(
            &format!("R01: while {first} is out, no seeded object reads 404 and the listing is never empty"),
            || async {
                let t = &r.cx.target;
                let prefix = format!("chaos-store/{}/seed/", r.sc.name);
                let deadline = Instant::now() + Duration::from_secs(60);
                let mut answers = Vec::new();
                // GETs the node answered at all: a node that answered nothing was not judged
                let mut answered = 0usize;
                while Instant::now() < deadline {
                    for (key, _) in &objs {
                        match send(&t.http, t.client.get_object((t.now)(), key, None, vec![])).await {
                            Ok((404, _, _)) => {
                                return Err(format!(
                                    "{key} reads 404: the node formed a new, empty metadata group on the next data disk"
                                ))
                            }
                            Ok(_) => answered += 1,
                            Err(_) => {}
                        }
                    }
                    let list = t.client.list_v2((t.now)(), &prefix, None, 1000, None, None);
                    if let Ok((200, _, body)) = send(&t.http, list).await {
                        let l = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
                        if l.contents.is_empty() {
                            return Err(format!(
                                "the listing of {prefix} is empty (200): an empty metadata group serves"
                            ));
                        }
                    }
                    // a write in this window is acknowledged only if it is kept (I1, checked below)
                    let key = format!("chaos-store/{}/while-out/{:03}", r.sc.name, written.len());
                    let body = pattern(&key, ByteSize::of_len(4096));
                    let hash = *blake3::hash(&body).as_bytes();
                    let st = r.put(&key, body).await.map(|(st, _)| st).unwrap_or(0);
                    answers.push(st);
                    if st == 200 {
                        written.push((key, hash));
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                if answered == 0 {
                    return Err("no GET was answered while the disk was out: nothing judged".into());
                }
                Ok(format!(
                    "no 404 in {answered} answered GETs, no empty listing in 60 s; PUTs answered {answers:?}"
                ))
            },
        )
        .await;
    suite
        .run_text(&format!("restart with {first} back"), || async {
            r.stop().await?;
            let what = remount(&dir)?;
            restart_after_stop(r).await.map(|s| format!("{what}; {s}"))
        })
        .await;
    suite
        .run_text(
            "R01: every object acknowledged, before and while the disk was out, reads back (I1)",
            || async {
                let mut all = objs.clone();
                all.extend(written.iter().cloned());
                r.reads_back(&all).await
            },
        )
        .await;
}

/// Starts the stopped node and waits until the balancer routes to it.
async fn restart_after_stop(r: &Run<'_>) -> Result<String, String> {
    r.start().await?;
    if !super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
        return Err(format!(
            "{} is not healthy 120 s after its start",
            r.node.name
        ));
    }
    r.routed(Duration::from_secs(30)).await
}

// ---- R03 ----------------------------------------------------------------------------------------

/// A PUT and a multipart upload through every server of `dev`: one line per server, and
/// whether all took.
async fn writes_through_every_server(
    r: &Run<'_>,
    dev: &DevView,
    round: &str,
) -> Result<String, String> {
    let mut lines = Vec::new();
    let mut ok = true;
    for n in &dev.nodes {
        let c = client_of(r, n);
        let key = format!("chaos-store/{}/{round}/{}", r.sc.name, n.name);
        let put = put_via(r, &c, &key, pattern(&key, ByteSize::of_len(64 * 1024))).await;
        let mp = multipart_via(r, &c, &format!("{key}-multipart")).await;
        ok &= put.is_ok() && mp.is_ok();
        lines.push(format!(
            "{}: PUT {} / multipart {}",
            n.name,
            put.unwrap_or_else(|e| e),
            mp.unwrap_or_else(|e| e)
        ));
    }
    if ok {
        Ok(lines.join("; "))
    } else {
        Err(lines.join("; "))
    }
}

async fn r03(r: &Run<'_>, suite: &mut Suite) {
    let dev = r.dev();
    let leader = match wait_leader(dev, Duration::from_secs(60)).await {
        Ok(l) => l,
        Err(e) => {
            suite.add("the metadata group's leader", Instant::now(), Err(e));
            return;
        }
    };
    suite
        .run_text(
            &format!("R03: every server takes a PUT and a multipart upload while {leader} leads"),
            || writes_through_every_server(r, dev, "first"),
        )
        .await;
    let Some(first) = dev.nodes.first().cloned() else {
        suite.add("a first server", Instant::now(), Err("none".into()));
        return;
    };
    let mut moved = String::new();
    suite
        .run_text(
            &format!("the metadata leadership moves off {}", first.name),
            || async {
                moved = lead_off(dev, &first).await?;
                Ok(format!("{moved} leads"))
            },
        )
        .await;
    suite
        .run_text(
            &format!(
                "R03: every server takes a PUT and a multipart upload while {moved}, a later server, leads"
            ),
            || writes_through_every_server(r, dev, "moved"),
        )
        .await;
}

// ---- R05 ----------------------------------------------------------------------------------------

/// Raises this process's own soft limit of open files to `want` (within its hard limit), so the
/// scenario can hold its clients' connections.
#[cfg(unix)]
fn raise_own_nofile(want: u64) -> String {
    use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
    let cur = getrlimit(Resource::Nofile);
    let target = cur.maximum.map_or(want, |m| m.min(want));
    if cur.current.is_some_and(|c| c >= target) {
        return format!("{:?} already", cur.current);
    }
    let new = Rlimit {
        current: Some(target),
        maximum: cur.maximum,
    };
    match setrlimit(Resource::Nofile, new) {
        Ok(()) => format!("raised to {target}"),
        Err(e) => format!("left at {:?}: {e}", cur.current),
    }
}

#[cfg(not(unix))]
fn raise_own_nofile(_want: u64) -> String {
    "not on this system".into()
}

async fn r05(r: &Run<'_>, suite: &mut Suite) {
    if !cfg!(unix) {
        suite.skip_for(
            "the node's file limit",
            Unrun::UnixOnly,
            "skipped: a process's file limit is set on Unix only",
        );
        return;
    }
    let objs = seed_step(r, suite, 20, 64 * 1024).await;
    let since = azinit::util::now();
    suite
        .run_text(
            "the node starts with a soft limit of 256 open files",
            || async {
                let own = raise_own_nofile(4096);
                r.stop().await?;
                let few = dev::StartAs {
                    nofile: Some(256),
                    ..dev::StartAs::default()
                };
                dev::spawn_node_with(&r.dev().dev, &r.node, &few).map_err(|e| format!("{e:#}"))?;
                if !super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await
                {
                    return Err("not healthy 120 s after its start".into());
                }
                r.routed(Duration::from_secs(30))
                    .await
                    .map(|s| format!("{s}; this process's own limit {own}"))
            },
        )
        .await;
    // all from 127.0.0.1: stay under the node's per-address cap, which refuses the excess by design;
    // with the node's own files (disks, database, listeners) they still pass a soft limit of 256
    let mut idle = Vec::new();
    for _ in 0..azinit::s3d::s3::limits::MAX_CONNECTIONS_PER_ADDR - 8 {
        if let Ok(Ok(s)) = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::TcpStream::connect(("127.0.0.1", r.node.s3)),
        )
        .await
        {
            idle.push(s);
        }
    }
    let held = idle.len();
    // the disks' probe runs every 15 s: two of them meet the shortage
    tokio::time::sleep(Duration::from_secs(20)).await;
    suite
        .run_text(
            &format!("R05: the node takes a write while {held} idle clients hold connections"),
            || async {
                let c = client_of(r, &r.node);
                let key = format!("chaos-store/{}/during", r.sc.name);
                match tokio::time::timeout(
                    Duration::from_secs(20),
                    put_via(r, &c, &key, pattern(&key, ByteSize::of_len(4096))),
                )
                .await
                {
                    Ok(got) => got,
                    Err(_) => Err(
                        "no answer in 20 s: the node is out of file descriptors (its soft limit was never raised)"
                            .into(),
                    ),
                }
            },
        )
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    drop(idle);
    tokio::time::sleep(Duration::from_secs(5)).await;
    suite
        .run_text(
            &format!("R05: no disk is failed while {held} connections hold the node's files"),
            || async {
                let st = r.status().await?;
                if st.disks.is_empty() {
                    return Err("the node reports no disks".into());
                }
                let failed: Vec<String> = st
                    .disks
                    .iter()
                    .filter(|d| d.failed)
                    .map(|d| d.label.clone())
                    .collect();
                let events = events_count(r.dev(), k::DISK_FAILED, since).await?;
                if failed.is_empty() && events <= 0 {
                    Ok(format!("{} disks in, no disk_failed", st.disks.len()))
                } else {
                    Err(format!(
                        "{} of {} disks failed for a shortage of descriptors ({failed:?}); disk_failed events: {events}",
                        failed.len(),
                        st.disks.len()
                    ))
                }
            },
        )
        .await;
    suite
        .run_text(
            "R05: writes resume within a minute of the clients going, without an operator",
            || async {
                let deadline = Instant::now() + Duration::from_secs(60);
                let mut i = 0;
                loop {
                    let key = format!("chaos-store/{}/after/{i:03}", r.sc.name);
                    i += 1;
                    let got = r.put(&key, pattern(&key, ByteSize::of_len(4096))).await;
                    if let Ok((200, _)) = got {
                        return Ok(format!("PUT 200 after {i} tries"));
                    }
                    if Instant::now() > deadline {
                        return Err(format!("still {got:?} 60 s after the clients went"));
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            },
        )
        .await;
    // the node back as the environment runs it: its usual limit, every disk rescanned
    suite
        .run_text("the node back with its usual limit", || async {
            restart(r).await?;
            azctl(&["disk", "rescan", &r.node.name]).await?;
            Ok("restarted, disks rescanned".to_string())
        })
        .await;
    suite
        .run_text("every seeded object reads back", || r.reads_back(&objs))
        .await;
}

// ---- R07 ----------------------------------------------------------------------------------------

async fn r07(r: &Run<'_>, suite: &mut Suite) {
    let nodes = r.dev().nodes.clone();
    let (Some(first), Some(second)) = (nodes.first().cloned(), nodes.get(1).cloned()) else {
        suite.add(
            "three servers",
            Instant::now(),
            Err(format!("{} nodes", nodes.len())),
        );
        return;
    };
    // the bucket's own server leads, so its writes are taken (R03 refuses them otherwise)
    suite
        .run_text("n1 leads the metadata group", || lead_on(r.dev(), &first))
        .await;
    let c = client_of(r, &first);
    let prefix = format!("chaos-store/{}/seed/", r.sc.name);
    let mut objs = Vec::new();
    suite
        .run_text("write 300 objects of 64 KiB", || async {
            objs = seed_via(r, &c, &prefix, 300, 64 * 1024).await?;
            Ok(format!("{} written", objs.len()))
        })
        .await;
    suite
        .run_text("every PG at 6 of 6 before the fault", || {
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(300))
        })
        .await;
    let label = match sv::disk_labels(&second).await.map(|l| l.last().cloned()) {
        Ok(Some(l)) => l,
        Ok(None) => {
            suite.add(
                &format!("a disk of {}", second.name),
                Instant::now(),
                Err("none".into()),
            );
            return;
        }
        Err(e) => {
            suite.add(
                &format!("a disk of {}", second.name),
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    // the disk holds shards, so its loss degrades groups, and the repair's count before it: the
    // return to 6 of 6 below then proves a repair, not a fault that cost nothing (ARCH27 K13 R07)
    let before = match (sv::status(&second).await, repaired_total(r.dev()).await) {
        (Ok(st), Ok(total)) => match st.disk(&label).map(|d| d.shards) {
            Some(n) if n > 0 => (n, total),
            other => {
                suite.add(
                    &format!("{label} holds shards"),
                    Instant::now(),
                    Err(format!("{other:?}: its loss degrades nothing")),
                );
                return;
            }
        },
        (Err(e), _) | (_, Err(e)) => {
            suite.add(&format!("{label} holds shards"), Instant::now(), Err(e));
            return;
        }
    };
    suite
        .run_text(&format!("{label} of {} fails", second.name), || async {
            sv::disk_fault(&second, &label, json!({"removed": true})).await?;
            dh::set_fault(&second, json!({"mark_disk_failed": label})).await?;
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if sv::status(&second)
                    .await?
                    .disk(&label)
                    .is_some_and(|d| d.failed)
                {
                    return Ok(format!("out, {} shards on it", before.0));
                }
                if Instant::now() > deadline {
                    return Err(format!("{} does not report {label} failed", second.name));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await;
    suite
        .run_text(
            "R07: every PG of every server returns to 6 of 6 without `map apply`",
            || sv::wait_pgs(r.dev(), 6, Duration::from_secs(600)),
        )
        .await;
    suite
        .run_text("the repair rebuilt the lost disk's shards", || async {
            let now = repaired_total(r.dev()).await?;
            if now > before.1 {
                Ok(format!(
                    "{} shards repaired; {} were on {label}",
                    now - before.1,
                    before.0
                ))
            } else {
                Err(format!(
                    "no shard repaired: {label}'s {} were never missed",
                    before.0
                ))
            }
        })
        .await;
    suite
        .run_text("every seeded object reads back", || {
            reads_back_via(r, &c, &objs)
        })
        .await;
}

/// The shards every server's PG engine copied or rebuilt since it started.
async fn repaired_total(dev: &DevView) -> Result<u64, String> {
    let mut total = 0;
    for n in &dev.nodes {
        total += sv::status(n).await?.repair.shards_repaired;
    }
    Ok(total)
}

// ---- R09 ----------------------------------------------------------------------------------------

/// The newest needle of a disk that is not a tombstone: (volume, offset, header).
fn last_needle(
    disk_dir: &Path,
) -> Result<(PathBuf, u64, azlin_proto::needle::ShardHeader), String> {
    needles(disk_dir)?
        .into_iter()
        .rfind(|(_, _, h)| !h.is_tombstone())
        .ok_or_else(|| format!("no shard on {}", disk_dir.display()))
}

async fn r09(r: &Run<'_>, suite: &mut Suite) {
    // nothing reaches the copy from now on: the chunk lost below cannot come back from it
    suite
        .run_text("the off-site copy refuses every request", || {
            dav_fault(json!({"status": 503}))
        })
        .await;
    // other groups' shards on every disk (a fresh node holds none): one of them rots below
    suite
        .run_text("24 objects of other groups", || async {
            for i in 0..24 {
                let k = format!("chaos-store/{}/other-{i}", r.sc.name);
                match r.put(&k, pattern(&k, ByteSize::of_len(64 * 1024))).await {
                    Ok((200, _)) => {}
                    Ok((st, _)) => return Err(format!("PUT {k} {st}")),
                    Err(e) => return Err(e),
                }
            }
            Ok("24 x 200".to_string())
        })
        .await;
    let key = format!("chaos-store/{}/doomed", r.sc.name);
    suite
        .run_text(
            "one object of one chunk, the last write of the node",
            || async {
                r.put(&key, pattern(&key, ByteSize::of_len(64 * 1024)))
                    .await
                    .and_then(|(st, _)| {
                        if st == 200 {
                            Ok("200".to_string())
                        } else {
                            Err(format!("PUT {st}"))
                        }
                    })
            },
        )
        .await;
    // its six shards are the newest needles of six disks
    let mut chunk = [0u8; 16];
    let mut pg = 0u32;
    let mut cut = Vec::new();
    let mut spare = None;
    suite
        .run_text(
            "three of its six shards are cut off their disks while the node is down",
            || async {
                r.stop().await?;
                let mut lasts = Vec::new();
                for label in &r.disks {
                    if let Ok((_, _, h)) = last_needle(&r.disk_dir(label)) {
                        lasts.push((label.clone(), h));
                    }
                }
                let newest = lasts
                    .iter()
                    .max_by_key(|(_, h)| h.written_at)
                    .map(|(_, h)| (h.chunk, h.pg))
                    .ok_or("no needle on any disk")?;
                chunk = newest.0;
                pg = newest.1;
                let holders: Vec<String> = lasts
                    .iter()
                    .filter(|(_, h)| h.chunk == chunk)
                    .map(|(l, _)| l.clone())
                    .collect();
                if holders.len() < 4 {
                    return Err(format!(
                        "the newest chunk is the last needle of only {holders:?}"
                    ));
                }
                for label in holders.iter().take(3) {
                    drop_last_shard(&r.disk_dir(label))?;
                    cut.push(label.clone());
                }
                // a disk that holds a shard of another group: with few objects, not every disk does
                spare = r
                    .disks
                    .iter()
                    .filter(|l| !cut.contains(l))
                    .find(|l| {
                        needles(&r.disk_dir(l)).is_ok_and(|v| {
                            v.iter()
                                .any(|(_, _, h)| !h.is_tombstone() && h.len > 0 && h.pg != pg)
                        })
                    })
                    .cloned();
                restart_after_stop(r).await?;
                Ok(format!(
                    "chunk {} of group {pg}: cut on {cut:?}",
                    hex(&chunk)
                ))
            },
        )
        .await;
    suite
        .run_text(
            "the PG engine counts the chunk lost (it cannot come back)",
            || async {
                let deadline = Instant::now() + Duration::from_secs(240);
                loop {
                    let _ = r.repair_now().await;
                    if let Ok(h) = r.pg_report().await {
                        if h.lost_chunks > 0 {
                            return Ok(format!("{} lost, backlog {:?}", h.lost_chunks, h.backlog));
                        }
                        if Instant::now() > deadline {
                            return Err(format!("no lost chunk after 240 s: {:?}", h.histogram));
                        }
                    } else if Instant::now() > deadline {
                        return Err("no PG report".into());
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            },
        )
        .await;
    let Some(label) = spare else {
        suite.add(
            "a disk that keeps a shard of another group",
            Instant::now(),
            Err("none".into()),
        );
        return;
    };
    let since = azinit::util::now();
    suite
        .run_text(
            &format!("a needle of another group rots on {label}"),
            || async {
                let dir = r.disk_dir(&label);
                let (path, at, h) = needles(&dir)?
                    .into_iter()
                    .find(|(_, _, h)| !h.is_tombstone() && h.len > 0 && h.pg != pg)
                    .ok_or_else(|| format!("no shard of another group on {label}"))?;
                let off = at + shard_payload_at(h.len) + u64::from(h.len / 2);
                rewrite(&path, off, 1, |b| b.iter_mut().for_each(|x| *x ^= 0x5a))?;
                r.scrub(&label, true).await?;
                Ok(format!(
                    "chunk {} position {} at {off}",
                    hex(&h.chunk),
                    h.pos
                ))
            },
        )
        .await;
    suite
        .run_text(
            "R09: the scrub finds it within 5 minutes although a group cannot be repaired",
            || {
                sv::expect_events(
                    r.dev(),
                    since,
                    &[k::SHARD_CORRUPT],
                    Duration::from_secs(300),
                )
            },
        )
        .await;
    let _ = dav_fault(json!({})).await;
}

// ---- R12 ----------------------------------------------------------------------------------------

async fn r12(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 1800, 4096).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    suite
        .run_text(
            &format!("{label} answers every I/O 200 ms late"),
            || async {
                sv::disk_fault(&r.node, &label, json!({"slow_io_ms": 200}))
                    .await
                    .map(|()| "set".to_string())
            },
        )
        .await;
    // the shard store counts the disk's shards on each status request (the disk monitor's row
    // only at its looks)
    // a disk with nothing on it drains at once: the rate below would judge nothing (ARCH27 K13)
    let live = match r.status().await.map(|st| st.disk(&label).map(|d| d.shards)) {
        Ok(Some(n)) if n > 0 => n,
        Ok(n) => {
            suite.add(
                &format!("{label}'s live shards"),
                Instant::now(),
                Err(format!("{n:?}: nothing to drain")),
            );
            return;
        }
        Err(e) => {
            suite.add(&format!("{label}'s live shards"), Instant::now(), Err(e));
            return;
        }
    };
    let since = azinit::util::now();
    let started = Instant::now();
    suite
        .run_text(
            &format!("the operator drains {label} ({live} live shards)"),
            || async {
                let id = r
                    .status()
                    .await?
                    .disk(&label)
                    .and_then(|d| d.id)
                    .ok_or_else(|| format!("{label} has no map id"))?;
                azctl(&["disk", "state", &id.to_string(), "draining"]).await?;
                apply().await.map(|_| "applied".to_string())
            },
        )
        .await;
    // at 5 shards a second: a settle across groups with batched drops does several times that at
    // this latency (four reads at once, one synced batch per window); one stray at a time with a
    // synced drop each takes over 0.4 s a shard
    let limit = Duration::from_secs((live / 5).max(60) + 30);
    suite
        .run_text(
            &format!(
                "R12: the drain settles at least 5 shards a second ({live} within {} s)",
                limit.as_secs()
            ),
            || async {
                let deadline = started + limit;
                loop {
                    let left = r.status().await?.disk(&label).map(|d| d.shards);
                    if left == Some(0) {
                        return Ok(format!("drained in {} s", started.elapsed().as_secs()));
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "{left:?} of {live} live shards left after {} s",
                            limit.as_secs()
                        ));
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            },
        )
        .await;
    suite
        .run_text(
            "R12: a stray dropped by the drain is not logged as a bad shard",
            || async {
                // the heartbeat ships the events within seconds
                tokio::time::sleep(Duration::from_secs(10)).await;
                let n = events_count(r.dev(), "shard_forgotten", since).await?;
                if n == 0 {
                    Ok("no shard_forgotten".to_string())
                } else {
                    Err(format!(
                        "{n} shard_forgotten WARNs (\"is bad: marked void, to be rebuilt\") for a healthy drain"
                    ))
                }
            },
        )
        .await;
    let _ = sv::disk_fault(&r.node, &label, json!({})).await;
    suite
        .run_text("every seeded object reads back", || r.reads_back(&objs))
        .await;
}

// ---- R14 ----------------------------------------------------------------------------------------

/// R14's never-copied objects. A chunk loses 3 of its 6 shards on the three dead disks one time in
/// 11 (C(9,3) / C(12,6)), and the copied ones come back within a few passes, so the lost count
/// settles at the never-copied losses: 800 gave about 73 and fell to 64 or fewer one run in 6
/// (61 in TESTROUND29); 1600 give about 145, at most 64 once in 10^14 runs.
const R14_UNCOPIED: usize = 1600;
/// More lost chunks than this must be counted: well over the 16 a pass names for the off-site
/// repair (`LOST_NAMED`), so the never-copied ones would crowd out the copied ones without the fix.
const R14_LOST_FLOOR: u64 = 64;

async fn r14(r: &Run<'_>, suite: &mut Suite) {
    // the copy holds the first part; the second is written while its target refuses, so it stays
    // inside the copier's lag (and is set aside once its chunks are lost)
    let copied = seed_step_in(r, suite, "copied", 800, 1024).await;
    suite
        .run_text("the copy holds them", || {
            wait_copied(r, Duration::from_secs(600))
        })
        .await;
    suite
        .run_text("the off-site target refuses every request", || {
            dav_fault(json!({"status": 503}))
        })
        .await;
    let _uncopied = seed_step_in(r, suite, "uncopied", R14_UNCOPIED, 1024).await;
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    let Some(three) = r.picked::<3>(suite) else {
        return;
    };
    for label in three {
        suite
            .run_text(&format!("{label} dies"), || async {
                sv::disk_fault(&r.node, &label, json!({"removed": true})).await?;
                dh::set_fault(&r.node, json!({"mark_disk_failed": label})).await?;
                Ok("out".to_string())
            })
            .await;
    }
    suite
        .run_text("the off-site target answers again", || dav_fault(json!({})))
        .await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    suite
        .run_text(
            &format!("more than {R14_LOST_FLOOR} chunks are counted lost"),
            || async {
                let deadline = Instant::now() + Duration::from_secs(240);
                loop {
                    let _ = r.repair_now().await;
                    if let Ok(h) = r.pg_report().await {
                        if h.lost_chunks > R14_LOST_FLOOR {
                            return Ok(format!("{} lost", h.lost_chunks));
                        }
                        if Instant::now() > deadline {
                            return Err(format!("only {} chunks lost after 240 s", h.lost_chunks));
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            },
        )
        .await;
    suite
        .run_text(
            &format!(
                "R14: every one of the {} objects the copy holds reads back within 10 minutes",
                copied.len()
            ),
            || async {
                let deadline = Instant::now() + Duration::from_secs(600);
                loop {
                    // one GET each, no retries: a pass of 800 reads takes seconds
                    let got = reads_back_via(r, &r.cx.target.client, &copied).await;
                    if got.is_ok() || Instant::now() > deadline {
                        return got;
                    }
                    tokio::time::sleep(Duration::from_secs(20)).await;
                }
            },
        )
        .await;
}

// ---- R19 ----------------------------------------------------------------------------------------

async fn r19(r: &Run<'_>, suite: &mut Suite) {
    let nodes = r.dev().nodes.clone();
    let Some(first) = nodes.first().cloned() else {
        suite.add("a first server", Instant::now(), Err("none".into()));
        return;
    };
    suite
        .run_text("n1 leads the metadata group", || lead_on(r.dev(), &first))
        .await;
    let victim = nodes.iter().skip(1).last().cloned();
    let Some(victim) = victim else {
        suite.add(
            "three servers",
            Instant::now(),
            Err(format!("{} nodes", nodes.len())),
        );
        return;
    };
    let c = client_of(r, &first);
    let key = format!("chaos-store/{}/big", r.sc.name);
    let body = pattern(&key, ByteSize::of_len(64 << 20));
    let hash = *blake3::hash(&body).as_bytes();
    suite
        .run_text("a 64 MiB object, written through n1", || {
            put_via(r, &c, &key, body)
        })
        .await;
    suite
        .run_text(&format!("{} is frozen (SIGSTOP)", victim.name), || async {
            let sent = dh::signal_node(&victim, "STOP")?;
            // the freeze took: its admin port no longer answers (TESTREVIEW27 review27.rs:1196)
            match tokio::time::timeout(Duration::from_secs(3), dh::node_status(&victim)).await {
                Err(_) | Ok(Err(_)) => Ok(format!("{sent}; its admin port is silent")),
                Ok(Ok(_)) => Err(format!("{sent}, but it still answers its status")),
            }
        })
        .await;
    // right after the freeze the leader still counts the server up: each chunk that asks it is
    // hedged after 500 ms (1d4e996a), so 64 MiB reads back in about 16 chunks x 0.5 s, not after
    // a timeout per chunk (r19_read_right_after_the_freeze_is_hedged)
    suite
        .run_text(
            "R19: right after the freeze the object reads back within 15 s (the hedge)",
            || async {
                let t = &r.cx.target;
                let started = Instant::now();
                let got = tokio::time::timeout(
                    Duration::from_secs(120),
                    send(&t.http, c.get_object((t.now)(), &key, None, vec![])),
                )
                .await;
                let secs = started.elapsed().as_secs_f64();
                match got {
                    Ok(Ok((200, _, b))) if blake3::hash(&b).as_bytes() == &hash => {
                        if secs <= 15.0 {
                            Ok(format!("{secs:.1} s"))
                        } else {
                            Err(format!(
                                "{secs:.1} s for 64 MiB: the chunks were not hedged"
                            ))
                        }
                    }
                    Ok(Ok((200, _, _))) => Err("WRONG BYTES".into()),
                    Ok(Ok((st, _, b))) => Err(format!("{st} {} after {secs:.1} s", s3_error(&b))),
                    Ok(Err(e)) => Err(format!("{e:#} after {secs:.1} s")),
                    Err(_) => Err("no answer in 120 s".into()),
                }
            },
        )
        .await;
    suite
        .run_text("the leader counts the frozen server down", || async {
            // about 13 s without its heartbeat
            tokio::time::sleep(Duration::from_secs(25)).await;
            Ok("frozen 25 s".to_string())
        })
        .await;
    suite
        .run_text(
            "R19: the object reads back through n1 within 30 s while the server is frozen",
            || async {
                let t = &r.cx.target;
                let started = Instant::now();
                let got = tokio::time::timeout(
                    Duration::from_secs(300),
                    send(&t.http, c.get_object((t.now)(), &key, None, vec![])),
                )
                .await;
                let secs = started.elapsed().as_secs();
                match got {
                    Ok(Ok((200, _, b))) if blake3::hash(&b).as_bytes() == &hash => {
                        if secs <= 30 {
                            Ok(format!("{secs} s"))
                        } else {
                            Err(format!(
                                "{secs} s for 64 MiB: each chunk waited out the frozen server"
                            ))
                        }
                    }
                    Ok(Ok((200, _, _))) => Err("WRONG BYTES".into()),
                    Ok(Ok((st, _, b))) => Err(format!("{st} {} after {secs} s", s3_error(&b))),
                    Ok(Err(e)) => Err(format!("{e:#} after {secs} s")),
                    Err(_) => Err("no answer in 300 s".into()),
                }
            },
        )
        .await;
    suite
        .run_text(&format!("{} thaws", victim.name), || async {
            dh::signal_node(&victim, "CONT")?;
            if super::super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                Ok("healthy".to_string())
            } else {
                Err("not healthy 120 s after the thaw".to_string())
            }
        })
        .await;
}

// ---- R23 ----------------------------------------------------------------------------------------

async fn r23(r: &Run<'_>, suite: &mut Suite) {
    let nodes = r.dev().nodes.clone();
    let Some(first) = nodes.first().cloned() else {
        suite.add("a first server", Instant::now(), Err("none".into()));
        return;
    };
    // the bucket's own server leads: a leader of another block refuses at once (R03), which
    // would hide the hold
    suite
        .run_text("n1 leads the metadata group", || lead_on(r.dev(), &first))
        .await;
    suite
        .run_text("every server's cluster calls are blackholed", || async {
            for n in &nodes {
                dh::set_fault(n, json!({"blackhole_peers": true})).await?;
            }
            // the partition proves it cut: the leader's own calls to its peers are refused
            // (RF11: a fault that did not take passed the hold below)
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let cut = dh::node_status(&first).await?.fault_state.blackholed_calls;
                if cut > 0 {
                    return Ok(format!(
                        "{} servers cut off; {cut} calls refused",
                        nodes.len()
                    ));
                }
                if Instant::now() > deadline {
                    return Err(
                        "the leader made no cluster call the blackhole refused in 15 s".into(),
                    );
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await;
    suite
        .run_text(
            "R23: a PUT straight to the cut-off leader is answered within 15 s",
            || async {
                let t = &r.cx.target;
                let c = client_of(r, &first);
                let key = format!("chaos-store/{}/held", r.sc.name);
                let started = Instant::now();
                let got = tokio::time::timeout(
                    Duration::from_secs(60),
                    send(&t.http, c.put_object((t.now)(), &key, pattern(&key, ByteSize::of_len(4096)), "", vec![])),
                )
                .await;
                let secs = started.elapsed().as_secs();
                // a refusal the client can retry on, in time: not an acknowledgement a leader
                // without its quorum cannot give, not a dropped connection (ARCH27 K13: any
                // answer passed, a crash's reset included)
                match got {
                    Ok(Ok((st, _, b))) if secs <= 15 && (500..600).contains(&st) => {
                        Ok(format!("{st} {} after {secs} s", s3_error(&b)))
                    }
                    Ok(Ok((st, _, b))) if secs <= 15 => Err(format!(
                        "{st} {} after {secs} s: a cut-off leader answers a refusal",
                        s3_error(&b)
                    )),
                    Ok(Ok((st, _, _))) => Err(format!("{st} only after {secs} s")),
                    Ok(Err(e)) => Err(format!("no answer, the connection ended: {e:#} after {secs} s")),
                    Err(_) => Err(
                        "no answer in 60 s: the leader holds the PUT for as long as the partition lasts"
                            .into(),
                    ),
                }
            },
        )
        .await;
    suite
        .run_text("the partition heals", || async {
            for n in &nodes {
                dh::set_fault(n, json!({"blackhole_peers": false})).await?;
            }
            wait_leader(r.dev(), Duration::from_secs(60)).await
        })
        .await;
}

// ---- R24 ----------------------------------------------------------------------------------------

/// One raw HTTP/1.1 request on its own connection: the signed request's head, then its body.
async fn raw_request(
    port: u16,
    req: &azlin_proto::s3req::SignedRequest,
) -> Result<tokio::net::TcpStream, String> {
    use tokio::io::AsyncWriteExt;
    let rest = req
        .url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(&req.url);
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let mut head = format!("{} {path} HTTP/1.1\r\nhost: {host}\r\n", req.method);
    for (k, v) in &req.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    if !req.body.is_empty() {
        s.write_all(&req.body).await.map_err(|e| e.to_string())?;
    }
    Ok(s)
}

/// Reads a response's head: (status, content-length, body bytes read past the head).
async fn read_head(s: &mut tokio::net::TcpStream) -> Result<(u16, Option<u64>, u64), String> {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(30), s.read(&mut chunk))
            .await
            .map_err(|_| "no response head in 30 s".to_string())?
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("closed before the response head".into());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_string();
            let status = head
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .ok_or_else(|| format!("no status in {head:?}"))?;
            let len = head.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<u64>().ok())
                    .flatten()
            });
            return Ok((status, len, (buf.len() - end - 4) as u64));
        }
        if buf.len() > 64 * 1024 {
            return Err("a response head over 64 KiB".into());
        }
    }
}

/// Reads what is left of a response as fast as it comes: the body bytes until the node closes
/// the connection or nothing comes for 15 s.
/// How a drained response ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drained {
    /// The node closed the connection.
    Eof,
    /// The node reset it.
    Reset,
    /// 15 s without a byte and the connection still open: the node holds it (its slot and its
    /// read permit) without sending.
    Silent,
}

/// Reads what is left of a response: the bytes, and how it ended.
async fn drain_body(s: &mut tokio::net::TcpStream) -> (u64, Drained) {
    use tokio::io::AsyncReadExt;
    let mut chunk = vec![0u8; 256 * 1024];
    let mut n = 0u64;
    loop {
        match tokio::time::timeout(Duration::from_secs(15), s.read(&mut chunk)).await {
            Ok(Ok(0)) => return (n, Drained::Eof),
            Ok(Err(_)) => return (n, Drained::Reset),
            Err(_) => return (n, Drained::Silent),
            Ok(Ok(got)) => n += got as u64,
        }
    }
}

async fn r24(r: &Run<'_>, suite: &mut Suite) {
    const SIZE: usize = 32 << 20;
    const READERS: usize = 32;
    let c = client_of(r, &r.node);
    let key = format!("chaos-store/{}/big", r.sc.name);
    suite
        .run_text("a 32 MiB object", || {
            put_via(r, &c, &key, pattern(&key, ByteSize::of_len(SIZE)))
        })
        .await;
    let small = format!("chaos-store/{}/small", r.sc.name);
    suite
        .run_text("a small object", || {
            put_via(r, &c, &small, pattern(&small, ByteSize::of_len(4096)))
        })
        .await;
    let mut conns = Vec::new();
    suite
        .run_text(
            &format!("{READERS} clients GET it, read the head and stop reading"),
            || async {
                let t = &r.cx.target;
                for _ in 0..READERS {
                    let req = c.get_object((t.now)(), &key, None, vec![]);
                    let mut s = raw_request(r.node.s3, &req).await?;
                    let (st, len, _) = read_head(&mut s).await?;
                    if st != 200 {
                        return Err(format!("GET {st}"));
                    }
                    conns.push((s, len));
                }
                Ok(format!("{} stalled", conns.len()))
            },
        )
        .await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    suite
        .run_text("other GETs keep working meanwhile", || async {
            let t = &r.cx.target;
            let got = tokio::time::timeout(
                Duration::from_secs(10),
                send(&t.http, c.get_object((t.now)(), &small, None, vec![])),
            )
            .await;
            match got {
                Ok(Ok((200, _, _))) => Ok("200".to_string()),
                Ok(Ok((st, _, b))) => Err(format!("{st} {}", s3_error(&b))),
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(_) => Err("no answer in 10 s".into()),
            }
        })
        .await;
    // two minutes in all since the heads: a send deadline has ended every stalled response
    tokio::time::sleep(Duration::from_secs(120)).await;
    suite
        .run_text(
            "R24: the node ended every stalled response within 2 minutes",
            || async {
                // TESTREVIEW27 review27.rs:1383 (r24_each_stalled_response_ends_by_eof_or_reset):
                // ended only by the node's close or reset; 15 s of silence on an open
                // connection counted as ended before
                let (mut whole, mut ended, mut silent) = (0, 0, 0);
                for (s, len) in conns.iter_mut() {
                    let (got, how) = drain_body(s).await;
                    let want = len.unwrap_or(SIZE as u64);
                    if got + 1024 * 1024 >= want {
                        whole += 1;
                    } else if how == Drained::Silent {
                        silent += 1;
                    } else {
                        ended += 1;
                    }
                }
                if ended == READERS && conns.len() == READERS {
                    Ok(format!("{ended} of {READERS} responses ended by the node (closed or reset)"))
                } else {
                    Err(format!(
                        "of {} stalled responses: {ended} ended by the node, {silent} held open without a byte, {whole} delivered the whole object",
                        conns.len()
                    ))
                }
            },
        )
        .await;
    r24_read_bound(r, suite, &c, &key, &small).await;
}

/// R24's node-wide bound (`limits::reads`, d090dc2d) through the S3 front (TESTREVIEW27
/// limits.rs:501: 32 readers of one key never reached it): the node restarts with a bound of
/// [`R24_BOUND`] (`[dev] read_slots`), that many readers stall, the next GET waits its 10 s and is
/// refused as too many downloads; one stalled reader cut off gives its permit back, and a GET is
/// served again.
const R24_BOUND: usize = 4;

async fn r24_read_bound(r: &Run<'_>, suite: &mut Suite, c: &S3Client, key: &str, small: &str) {
    let toml_path = Path::new(&r.node.dir).join("node.toml");
    let original = match std::fs::read_to_string(&toml_path) {
        Ok(t) => t,
        Err(e) => {
            suite.add(
                "the node's node.toml",
                Instant::now(),
                Err(format!("{}: {e}", toml_path.display())),
            );
            return;
        }
    };
    let write = |text: &str| {
        crate::ctl::config::write_private(&toml_path, text.as_bytes()).map_err(|e| format!("{e:#}"))
    };
    suite
        .run_text(
            &format!("the node restarts with a read bound of {R24_BOUND}"),
            || async {
                let mut toml = azlin_proto::node_toml::NodeToml::parse(&original)
                    .map_err(|e| e.to_string())?;
                toml.dev.read_slots = Some(R24_BOUND);
                write(&toml.to_toml())?;
                restart(r).await
            },
        )
        .await;
    let mut held = Vec::new();
    suite
        .run_text(
            &format!("{R24_BOUND} clients GET the big object and stop reading"),
            || async {
                let t = &r.cx.target;
                for _ in 0..R24_BOUND {
                    let req = c.get_object((t.now)(), key, None, vec![]);
                    let mut s = raw_request(r.node.s3, &req).await?;
                    let (st, _, _) = read_head(&mut s).await?;
                    if st != 200 {
                        return Err(format!("GET {st}"));
                    }
                    held.push(s);
                }
                Ok(format!("{} stalled", held.len()))
            },
        )
        .await;
    suite
        .run_text(
            "R24: a GET past the bound waits its 10 s and is told too many downloads",
            || async {
                let t = &r.cx.target;
                let started = Instant::now();
                let got = tokio::time::timeout(
                    Duration::from_secs(40),
                    send(&t.http, c.get_object((t.now)(), small, None, vec![])),
                )
                .await;
                let secs = started.elapsed().as_secs_f64();
                match got {
                    Ok(Ok((503, _, b))) if s3_error(&b).contains("too many downloads") => {
                        if secs >= 9.0 {
                            Ok(format!("503 after {secs:.1} s: {}", s3_error(&b)))
                        } else {
                            Err(format!("refused after {secs:.1} s, before its wait"))
                        }
                    }
                    Ok(Ok((st, _, b))) => Err(format!(
                        "{st} {} after {secs:.1} s: the bound did not hold",
                        s3_error(&b)
                    )),
                    Ok(Err(e)) => Err(format!("{e:#} after {secs:.1} s")),
                    Err(_) => Err("no answer in 40 s".into()),
                }
            },
        )
        .await;
    suite
        .run_text(
            "R24: a stalled reader cut off gives its permit back",
            || async {
                let cut = held.pop().ok_or("no stalled reader to cut off")?;
                drop(cut);
                let t = &r.cx.target;
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    let got = tokio::time::timeout(
                        Duration::from_secs(15),
                        send(&t.http, c.get_object((t.now)(), small, None, vec![])),
                    )
                    .await;
                    match got {
                        Ok(Ok((200, _, _))) => return Ok("a GET is served again".to_string()),
                        other if Instant::now() > deadline => {
                            return Err(format!(
                                "30 s after a reader was cut off: {}",
                                match other {
                                    Ok(Ok((st, _, b))) => format!("{st} {}", s3_error(&b)),
                                    Ok(Err(e)) => format!("{e:#}"),
                                    Err(_) => "no answer".into(),
                                }
                            ))
                        }
                        _ => tokio::time::sleep(Duration::from_secs(1)).await,
                    }
                }
            },
        )
        .await;
    drop(held);
    suite
        .run_text("the node's node.toml as it was", || async {
            write(&original)?;
            restart(r).await
        })
        .await;
}

// ---- R26 ----------------------------------------------------------------------------------------

async fn r26(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 300, 64 * 1024).await;
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    let mut epoch = 0u64;
    suite
        .run_text("5 disks join the free bays in one signed epoch", || async {
            let labels: Vec<String> = (12..17).map(|n| format!("azlin-data{n}")).collect();
            disks_confirm(r, &labels).await?;
            epoch = apply().await?["result"]["epoch"]
                .as_u64()
                .ok_or("`azctl map apply` names no epoch")?;
            let deadline = Instant::now() + Duration::from_secs(120);
            while r.status().await?.map_epoch < epoch {
                if Instant::now() > deadline {
                    return Err(format!("the node does not hold epoch {epoch} after 120 s"));
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Ok(format!("epoch {epoch}"))
        })
        .await;
    // before the restart the engine knows the earlier epoch: nothing is counted lost
    suite
        .run_text("before the restart no group is counted lost", || async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let _ = r.repair_now().await;
            tokio::time::sleep(Duration::from_secs(10)).await;
            let h = r.pg_report().await?;
            if h.lost_chunks == 0 {
                Ok(format!("{:?}", h.histogram))
            } else {
                Err(format!("{} chunks lost before any restart", h.lost_chunks))
            }
        })
        .await;
    let since = azinit::util::now();
    suite
        .run_text("the node restarts mid-backfill", || restart(r))
        .await;
    suite
        .run_text(
            "R26: after the restart no group and no chunk is counted lost",
            || async {
                // TESTREVIEW27 review27.rs:1522 (r26_a_pass_after_the_restart_counts_nothing_lost):
                // only a survey the engine made after the restart counts; a report from before it
                // (or none) proved nothing about the restarted engine
                let deadline = Instant::now() + Duration::from_secs(120);
                let mut worst = 0u64;
                let mut seen = String::new();
                let mut after_restart = 0u32;
                while Instant::now() < deadline {
                    let _ = r.repair_now().await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let st = r.status().await?;
                    let lost_pgs = st.pgs_at("lost");
                    let report = r.pg_report().await?;
                    if report.survey_at.is_some_and(|at| at > since) {
                        after_restart += 1;
                    }
                    let lost_chunks = report.lost_chunks;
                    if lost_pgs.max(lost_chunks) > worst {
                        worst = lost_pgs.max(lost_chunks);
                        seen = format!("{lost_pgs} groups and {lost_chunks} chunks lost, PGs {:?}", st.pgs);
                    }
                }
                if after_restart == 0 {
                    Err("no survey of the PG engine after the restart within 120 s: nothing was counted".to_string())
                } else if worst == 0 {
                    Ok(format!("none lost in 120 s ({after_restart} surveys after the restart)"))
                } else {
                    Err(format!(
                        "{seen}: the earlier epoch was forgotten with the restart, so the old homes' shards did not count"
                    ))
                }
            },
        )
        .await;
    suite
        .run_text("R26: no piece_lost since the restart", || async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let n = events_count(r.dev(), "piece_lost", since).await?;
            if n == 0 {
                Ok("none".to_string())
            } else {
                Err(format!("{n} piece_lost events (a false chunks-lost page)"))
            }
        })
        .await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    suite
        .run_text("the backfill settles", || {
            sv::wait_settled(r.dev(), epoch, Duration::from_secs(900))
        })
        .await;
    suite
        .run_text("every seeded object reads back", || r.reads_back(&objs))
        .await;
}

// ---- R34 ----------------------------------------------------------------------------------------

/// The shards a disk holds, as its volumes show them (0 when its shard directory is gone).
fn shards_on(dir: &Path) -> usize {
    needles(dir)
        .map(|v| v.iter().filter(|(_, _, h)| !h.is_tombstone()).count())
        .unwrap_or(0)
}

async fn r34(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 20, 64 * 1024).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let dir = r.disk_dir(&label);
    let before = shards_on(&dir);
    suite
        .run_text(
            "the node restarts with no map: its cache removed, the control database down",
            || async {
                if before == 0 {
                    return Err(format!("{label} holds no shard"));
                }
                r.stop().await?;
                dh::stop_sqld()?;
                let mut gone = 0;
                for f in find_files(Path::new(&r.node.dir), azinit::s3d::map::MAP_FILE) {
                    std::fs::remove_file(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                    gone += 1;
                }
                r.start().await?;
                // the admin port answers long before a map could load
                let deadline = Instant::now() + Duration::from_secs(60);
                while dh::node_status(&r.node).await.is_err() {
                    if Instant::now() > deadline {
                        return Err("the admin port does not answer 60 s after the start".into());
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Ok(format!(
                    "{gone} cached maps removed; {before} shards on {label}"
                ))
            },
        )
        .await;
    suite
        .run_text(
            &format!("R34: a burn-in with wipe of {label} is refused while it holds shards"),
            || async {
                let rows = wait_disk_rows(&r.node, Duration::from_secs(120)).await?;
                let tag = rows
                    .iter()
                    .find(|(l, _)| *l == label)
                    .map(|(_, t)| t.clone())
                    .ok_or_else(|| format!("the disk monitor does not report {label}"))?;
                // the node holds no map when it is asked: a refusal for the map's `in` would hide
                // the bug (TESTREVIEW27 r34_refused_as_not_empty_with_no_map)
                let epoch = dh::node_status(&r.node).await?.store_v1.map_epoch;
                if epoch.is_some_and(|e| e > 0) {
                    return Err(format!("the node holds map epoch {epoch:?}: the setup does not hold"));
                }
                let body = json!({"disk": label, "confirm": tag, "wipe": true});
                let answer = dh::admin_post(&r.node, "/admin/disks/burnin", body).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                let after = shards_on(&dir);
                // refused for the live data on it, the reason R34 is about
                let not_empty = azlin_proto::disklife::burnin::StartRefusal::NotEmpty { live: 0 }
                    .to_string();
                let reason = not_empty.split_once(" bytes ").map_or("", |(_, rest)| rest);
                match answer {
                    Err(e) if after == before && !reason.is_empty() && e.contains(reason) => {
                        Ok(format!("refused ({e}); {after} shards kept"))
                    }
                    Err(e) if after == before => {
                        Err(format!("refused, but not for its live data: {e}"))
                    }
                    Err(e) => Err(format!("refused ({e}), but {after} of {before} shards are left")),
                    Ok(a) => Err(format!(
                        "accepted ({}): {after} of {before} shards left on {label}; the node had no map and counted them as 0",
                        super::super::truncate(&a, 120)
                    )),
                }
            },
        )
        .await;
    suite
        .run_text("the control database and the node back", || async {
            let _ =
                dh::admin_post(&r.node, "/admin/disks/burnin-abort", json!({"disk": label})).await;
            dh::start_sqld().map_err(|e| format!("{e:#}"))?;
            restart(r).await
        })
        .await;
    suite
        .run_text("every seeded object reads back", || r.reads_back(&objs))
        .await;
}

// ---- R45 ----------------------------------------------------------------------------------------

/// The lifecycle of the disk `tag`'s `disk_states` row in Turso; None without a row.
async fn turso_lifecycle(r: &Run<'_>, tag: &str) -> Result<Option<String>, String> {
    let rows = r
        .dev()
        .ctl()
        .rows(
            "select lifecycle from disk_states where node_id = ? and disk_tag = ?",
            azlin_proto::args![r.node.id, tag],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.first().and_then(|row| row.get("lifecycle")).cloned())
}

async fn r45(r: &Run<'_>, suite: &mut Suite) {
    use azlin_proto::disklife::Lifecycle;
    let _objs = seed_step(r, suite, 10, 64 * 1024).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let dir = r.disk_dir(&label);
    let mut tag = String::new();
    suite
        .run_text(&format!("{label}'s row is in Turso"), || async {
            let rows = wait_disk_rows(&r.node, Duration::from_secs(120)).await?;
            tag = rows
                .iter()
                .find(|(l, _)| *l == label)
                .map(|(_, t)| t.clone())
                .ok_or_else(|| format!("the disk monitor does not report {label}"))?;
            let deadline = Instant::now() + Duration::from_secs(90);
            loop {
                dh::set_fault(&r.node, json!({"smart_report_now": true})).await?;
                if let Some(l) = turso_lifecycle(r, &tag).await? {
                    return Ok(l);
                }
                if Instant::now() > deadline {
                    return Err(format!("no disk_states row for {tag} after 90 s"));
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
        .await;
    suite
        .run_text("the control database stops", || async { dh::stop_sqld() })
        .await;
    let mut counter = 0u64;
    suite
        .run_text(
            &format!("{label}'s SMART 5 climbs until the monitor advises a drain"),
            || async {
                let deadline = Instant::now() + Duration::from_secs(600);
                loop {
                    counter += 25;
                    write_health(&dir, &health(good_identity(), smart_with(5, counter)))?;
                    dh::set_fault(&r.node, json!({"smart_report_now": true})).await?;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let row = sv::disk_life(&r.node, &label).await?;
                    if row
                        .as_ref()
                        .is_some_and(|d| d.lifecycle == Lifecycle::DrainAdvised)
                    {
                        // TESTREVIEW27 review27.rs:1686 (r45_row_upload_failed_while_down): the
                        // row's upload had no Turso to reach - a read of Turso fails now, or the
                        // row could have gone up at once and the failed-upload path never ran
                        return match turso_lifecycle(r, &tag).await {
                            Err(e) => Ok(format!(
                                "drain advised at SMART 5 = {counter}; Turso does not answer ({e})"
                            )),
                            Ok(l) => Err(format!(
                                "Turso answered {l:?} while it was to be down: the upload never failed"
                            )),
                        };
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "no drain advice after 600 s: {:?}",
                            row.map(|d| d.lifecycle)
                        ));
                    }
                }
            },
        )
        .await;
    suite
        .run_text("the control database is back", || async {
            dh::start_sqld()
                .map(|()| "started".to_string())
                .map_err(|e| format!("{e:#}"))
        })
        .await;
    suite
        .run_text(
            "R45: the changed row reaches Turso within 2 minutes of its return",
            || async {
                // the counter stays where it is: every look from now on computes the same row
                let deadline = Instant::now() + Duration::from_secs(120);
                let mut seen = None;
                while Instant::now() < deadline {
                    let _ = dh::set_fault(&r.node, json!({"smart_report_now": true})).await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    seen = turso_lifecycle(r, &tag).await.ok().flatten();
                    if seen.as_deref() == Some(Lifecycle::DrainAdvised.as_str()) {
                        return Ok("drain-advised in Turso".to_string());
                    }
                }
                Err(format!(
                    "Turso still says {seen:?} 120 s after it came back: the row whose upload failed counts as written"
                ))
            },
        )
        .await;
    let _ = write_health(&dir, &health(good_identity(), smart_with(5, 0)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_open_row_names_a_scenario_and_every_name_is_unique() {
        for (name, why) in OPEN.iter().chain(super::super::review27_offsite::OPEN) {
            assert!(find(name).is_some(), "{name} is open but no scenario");
            let id = name.split('-').next().unwrap_or("").to_ascii_uppercase();
            assert!(why.starts_with(&format!("{id} open: ")), "{name}: {why}");
        }
        let mut names: Vec<&str> = all().map(|s| s.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "a scenario name twice");
        for s in all() {
            assert!(
                super::super::CATALOGUE.iter().all(|o| o.name != s.name),
                "{} is in the store catalogue too",
                s.name
            );
            assert!(
                s.name.len() > 4
                    && s.name.starts_with('r')
                    && s.name[1..3].chars().all(|c| c.is_ascii_digit())
                    && &s.name[3..4] == "-",
                "{}: review27 scenarios are named rNN-*",
                s.name
            );
        }
    }

    /// The index lists every regression scenario, so a fix lane finds the test of its finding.
    #[test]
    fn every_scenario_is_in_the_review27_index() {
        let doc = include_str!("../../../../../../docs/REVIEW27-TESTS.md");
        let missing: Vec<&str> = all()
            .map(|s| s.name)
            .filter(|n| !doc.contains(&format!("`{n}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "not in docs/REVIEW27-TESTS.md: {missing:?}"
        );
    }

    /// TESTROUND29: R14 counted only 61 lost chunks of 800 never-copied objects (a loss count
    /// that ends at the floor or below one run in 6); its never-copied losses must clear the floor
    /// in all but one run in 10^9.
    #[test]
    fn r14_never_copied_losses_clear_the_floor_all_but_once_in_a_billion() {
        // P(a chunk's 6 disks of 12 hold all 3 dead ones) = C(9,3) / C(12,6) = 1/11
        let p: f64 = 84.0 / 924.0;
        let n = R14_UNCOPIED as u64;
        let ln_choose = |n: u64, k: u64| -> f64 {
            (1..=k)
                .map(|i| ((n - k + i) as f64).ln() - (i as f64).ln())
                .sum()
        };
        let at_most_floor: f64 = (0..=R14_LOST_FLOOR)
            .map(|k| (ln_choose(n, k) + k as f64 * p.ln() + (n - k) as f64 * (1.0 - p).ln()).exp())
            .sum();
        assert!(
            at_most_floor < 1e-9,
            "P(lost <= {R14_LOST_FLOOR}) = {at_most_floor:e} with {n}"
        );
    }

    #[test]
    fn an_open_scenario_is_pending_unless_it_is_asked_for() {
        // the environment of the test process does not name any (CI sets nothing)
        if crate::ctx::var(RUN_OPEN_ENV).is_ok() {
            return;
        }
        // a fixed finding's scenario, and one of the store catalogue, are never pending
        assert_eq!(open("r07-disk-fails-elsewhere"), None);
        assert_eq!(open("three-disks-die"), None);
        // an open one is, with its R-id and reason
        let Some((name, _)) = OPEN.first() else {
            return;
        };
        let id = name.split('-').next().unwrap_or("").to_ascii_uppercase();
        let why = open(name).expect("an open scenario is pending");
        assert!(
            why.starts_with(&format!("the {id} fix ({id} open: ")),
            "{why}"
        );
    }

    /// Whether `n` is the name of a scenario of this catalogue: `rNN-` and a word.
    fn is_scenario_name(n: &str) -> bool {
        let b = n.as_bytes();
        b.len() > 4
            && b[0] == b'r'
            && b[1].is_ascii_digit()
            && b[2].is_ascii_digit()
            && b[3] == b'-'
            && n[4..]
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    }

    /// The rows of the index (`| R07 | chaos | `test` (what) | fixed by .. |`): the R id, the level,
    /// the scenarios the test cell names between backticks, and the status. A `|` inside the test
    /// cell does not split it: the first two cells and the last are the row's.
    fn index_rows(doc: &str) -> Vec<(String, String, Vec<String>, String)> {
        doc.lines()
            .filter_map(|l| {
                let cells: Vec<&str> = l
                    .trim()
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .collect();
                let id = *cells.first()?;
                let is_r = id.len() == 3
                    && id.starts_with('R')
                    && id[1..].bytes().all(|c| c.is_ascii_digit());
                if !is_r || cells.len() < 4 {
                    return None;
                }
                let test = cells[2..cells.len() - 1].join("|");
                // the text between backticks is every second piece
                let names = test
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .filter(|n| is_scenario_name(n))
                    .map(String::from)
                    .collect();
                Some((
                    id.to_string(),
                    cells[1].to_string(),
                    names,
                    cells[cells.len() - 1].to_string(),
                ))
            })
            .collect()
    }

    /// The chaos rows whose status does not begin `fixed`: open (a status that is neither is not
    /// fixed). Each with its scenarios.
    fn open_chaos_rows(doc: &str) -> Vec<(String, Vec<String>)> {
        index_rows(doc)
            .into_iter()
            .filter(|(_, level, _, status)| {
                level.contains("chaos") && !status.to_ascii_lowercase().starts_with("fixed")
            })
            .map(|(id, _, names, _)| (id, names))
            .collect()
    }

    /// AR6 G15: what the index calls open and what `OPEN` parks are the same, both ways. A lane
    /// that adds a row to `OPEN` turns a scenario's red into "pending: open REVIEW27 finding"
    /// (allowed, so the run stays green): the index must say its finding is open, in the same
    /// change, where a reader of the diff sees it; and a finding the index calls open has its
    /// scenario parked, so it does not fail every run.
    #[test]
    fn g15_open_equals_the_open_chaos_rows_of_the_review27_index_both_ways() {
        let doc = include_str!("../../../../../../docs/REVIEW27-TESTS.md");
        let rows = index_rows(doc);
        let ids: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert!(
            ids.len() >= 46,
            "the index lists R01 to R46, the reader found {} of them",
            ids.len()
        );
        // every chaos row of the catalogue names its scenario, so the comparison has names
        assert!(
            rows.iter()
                .filter(|r| r.1 == "chaos" && !r.2.is_empty())
                .count()
                >= 10,
            "the reader found the scenarios of the chaos rows"
        );
        let open = open_chaos_rows(doc);
        for (id, names) in &open {
            assert!(
                !names.is_empty(),
                "{id} is an open chaos row that names no rNN- scenario to park"
            );
        }
        let in_index: std::collections::BTreeSet<String> =
            open.into_iter().flat_map(|(_, names)| names).collect();
        let parked: std::collections::BTreeSet<String> = OPEN
            .iter()
            .chain(super::super::review27_offsite::OPEN)
            .map(|(name, _)| name.to_string())
            .collect();
        let turned_into_pending: Vec<&String> = parked.difference(&in_index).collect();
        let not_parked: Vec<&String> = in_index.difference(&parked).collect();
        assert!(
            turned_into_pending.is_empty(),
            "parked in OPEN, but the index does not call the finding open: {turned_into_pending:?}"
        );
        assert!(
            not_parked.is_empty(),
            "the index calls the finding open, but OPEN does not park the scenario: {not_parked:?}"
        );
    }

    /// The reader of the index: an open chaos row gives its scenarios, a fixed one (also in other
    /// case), a row of another level and a heading give none; a bar inside a cell does not split it.
    #[test]
    fn g15_the_index_reader_finds_the_open_chaos_rows_and_only_those() {
        let doc = "| R | level | test | status |\n|---|---|---|---|\n\
| R01 | chaos | `r01-meta-disk-unmounted` (a note) | open: the group is lost |\n\
| R02 | integration | `pg::review27::r02_x` | open: shard index |\n\
| R03 | chaos + azctl | `r03-later-server-leads`, `ctl::control::cluster_keys_tests` | fixed by 78fdf443 |\n\
| R04 | chaos | `r04-a-b`, `r04-c-d` | half fixed by abc; the rest is open |\n\
| R05 | chaos | `r05-x` | Fixed by abc |\n\
| R06 | chaos | `r06-a` (x | y) | open |\n";
        let open: Vec<(String, Vec<String>)> = open_chaos_rows(doc);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            open,
            vec![
                ("R01".to_string(), s(&["r01-meta-disk-unmounted"])),
                ("R04".to_string(), s(&["r04-a-b", "r04-c-d"])),
                ("R06".to_string(), s(&["r06-a"])),
            ]
        );
        assert!(is_scenario_name("r45-disk-changes-while-turso-down"));
        for not in ["three-disks-die", "r4-x", "r45", "r45-", "r45-Up", "R45-up"] {
            assert!(!is_scenario_name(not), "{not}");
        }
    }
}

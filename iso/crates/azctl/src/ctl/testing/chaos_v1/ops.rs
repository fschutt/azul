//! The faults of running a server, beside dying disks and crashes: the metadata SSD fills up or
//! runs out of inodes, another writer holds the control database's lock, the control database
//! answers slowly or later than the node waits, the node freezes, it starts while the control
//! plane is down, and clients send sizes past every limit or read without end. Each scenario ends
//! with the invariants, as every other one of the catalogue does.

use azlin_proto::units::ByteSize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;

use super::{copy_tree, expect_of, finish, free_port, Run};
use crate::ctl::canary::pattern;
use crate::ctl::dev;
use crate::ctl::testing::dev_helpers as dh;
use crate::ctl::testing::invariants::Expect;
use crate::ctl::testing::proof::Unrun;
use crate::ctl::testing::store_view as sv;
use crate::ctl::testing::{send, Suite};

const MIB: u64 = 1024 * 1024;

/// Runs a program to its end; its stderr is the error.
fn run_cmd(prog: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::ctx::command(prog)
        .args(args)
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!(
            "{prog} {}: {} {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// A small filesystem mounted over a directory, so a scenario can fill it: a sparse HFS+ disk
/// image on macOS (`hdiutil`, no root), a tmpfs on Linux (`sudo -n mount`) that holds at most
/// `inodes` files when given (HFS+ has no such limit).
struct SmallFs {
    at: PathBuf,
    image: Option<PathBuf>,
}

impl SmallFs {
    fn mount(at: &Path, mib: u64, inodes: Option<u64>) -> Result<SmallFs, String> {
        std::fs::create_dir_all(at).map_err(|e| format!("{}: {e}", at.display()))?;
        let dir = at.display().to_string();
        if cfg!(target_os = "macos") {
            if inodes.is_some() {
                return Err("an inode limit needs Linux (tmpfs nr_inodes)".into());
            }
            let base = format!("{dir}-img");
            run_cmd(
                "hdiutil",
                &[
                    "create",
                    "-size",
                    &format!("{mib}m"),
                    "-fs",
                    "HFS+",
                    "-type",
                    "SPARSE",
                    "-volname",
                    "azchaos",
                    "-o",
                    &base,
                ],
            )?;
            let image = PathBuf::from(format!("{base}.sparseimage"));
            let img = image.display().to_string();
            if let Err(e) = run_cmd(
                "hdiutil",
                &[
                    "attach",
                    "-nobrowse",
                    "-noautoopen",
                    "-mountpoint",
                    &dir,
                    &img,
                ],
            ) {
                let _ = std::fs::remove_file(&image);
                return Err(e);
            }
            Ok(SmallFs {
                at: at.to_path_buf(),
                image: Some(image),
            })
        } else if cfg!(target_os = "linux") {
            #[cfg(unix)]
            let (uid, gid) = {
                use std::os::unix::fs::MetadataExt;
                let md = std::fs::metadata(at).map_err(|e| format!("{dir}: {e}"))?;
                (md.uid(), md.gid())
            };
            #[cfg(not(unix))]
            let (uid, gid) = (0, 0);
            let mut opts = format!("size={mib}m,uid={uid},gid={gid},mode=0700");
            if let Some(n) = inodes {
                opts.push_str(&format!(",nr_inodes={n}"));
            }
            run_cmd(
                "sudo",
                &["-n", "mount", "-t", "tmpfs", "-o", &opts, "azchaos", &dir],
            )?;
            Ok(SmallFs {
                at: at.to_path_buf(),
                image: None,
            })
        } else {
            Err("no small filesystem on this system".into())
        }
    }

    fn unmount(&self) -> Result<String, String> {
        let dir = self.at.display().to_string();
        if let Some(image) = &self.image {
            run_cmd("hdiutil", &["detach", "-force", &dir])?;
            let _ = std::fs::remove_file(image);
        } else {
            run_cmd("sudo", &["-n", "umount", &dir])?;
        }
        Ok(format!("{dir} unmounted"))
    }
}

/// The bytes and the entries (files and directories) of a tree.
fn tree_size(dir: &Path) -> (u64, u64) {
    let mut bytes = 0;
    let mut entries = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            entries += 1;
            let p = e.path();
            if p.is_dir() {
                let (b, n) = tree_size(&p);
                bytes += b;
                entries += n;
            } else {
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (bytes, entries)
}

/// The prefix of every file the scenarios put on a filesystem to fill it.
const FILLER: &str = "chaos-fill";

/// Writes zeros into `dir` until a write fails for space: one big file, then small files for the
/// last blocks. Returns the bytes written.
fn fill_space(dir: &Path) -> Result<u64, String> {
    use std::io::Write;
    let mut written = 0u64;
    let big = vec![0u8; MIB as usize];
    let path = dir.join(FILLER);
    let mut f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    while f.write_all(&big).is_ok() {
        written += MIB;
    }
    let small = vec![0u8; 4096];
    for i in 0..4096 {
        let p = dir.join(format!("{FILLER}-{i}"));
        match std::fs::File::create(&p).and_then(|mut f| f.write_all(&small)) {
            Ok(()) => written += 4096,
            Err(_) => break,
        }
    }
    let _ = f.sync_all();
    Ok(written)
}

/// Creates empty files in `dir` until the filesystem has no inode left. Returns how many.
fn fill_inodes(dir: &Path) -> Result<u64, String> {
    let mut made = 0;
    for i in 0..1_000_000u64 {
        if std::fs::File::create(dir.join(format!("{FILLER}-{i}"))).is_err() {
            break;
        }
        made += 1;
    }
    if made == 0 {
        return Err(format!("no file could be made in {}", dir.display()));
    }
    Ok(made)
}

/// Deletes what [`fill_space`] and [`fill_inodes`] made.
fn unfill(dir: &Path) -> Result<String, String> {
    let mut n = 0;
    for e in std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        if e.file_name().to_string_lossy().starts_with(FILLER) {
            std::fs::remove_file(e.path()).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    Ok(format!("{n} files deleted"))
}

/// The node's metadata SSD (`dev up` gives a stage 0 node a directory for it).
fn ssd_dir(r: &Run<'_>) -> PathBuf {
    Path::new(&r.node.dir).join("ssd")
}

/// Stops the node, puts its SSD directory on a small filesystem `extra_mib` larger than what it
/// holds (with `inodes` more entries than it has, when given), copies the contents over and
/// starts the node on it.
async fn ssd_on_small_fs(
    r: &Run<'_>,
    extra_mib: u64,
    inodes: Option<u64>,
) -> Result<SmallFs, String> {
    let ssd = ssd_dir(r);
    if !ssd.is_dir() {
        return Err(format!("{} is no directory", ssd.display()));
    }
    r.stop().await?;
    let saved = ssd.with_extension("before");
    std::fs::rename(&ssd, &saved).map_err(|e| format!("{}: {e}", ssd.display()))?;
    let (bytes, entries) = tree_size(&saved);
    let mounted = SmallFs::mount(&ssd, bytes / MIB + extra_mib, inodes.map(|n| entries + n));
    let fs = match mounted {
        Ok(fs) => fs,
        Err(e) => {
            let _ = std::fs::remove_dir(&ssd);
            let _ = std::fs::rename(&saved, &ssd);
            let _ = r.start().await;
            return Err(e);
        }
    };
    if let Err(e) = copy_tree(&saved, &ssd) {
        let _ = fs.unmount();
        let _ = std::fs::remove_dir(&ssd);
        let _ = std::fs::rename(&saved, &ssd);
        let _ = r.start().await;
        return Err(e);
    }
    r.start().await?;
    r.routed(Duration::from_secs(90)).await?;
    Ok(fs)
}

/// Undoes [`ssd_on_small_fs`]: the node stops, what its SSD holds now goes back into a plain
/// directory, the small filesystem goes, the node starts again.
async fn ssd_back(r: &Run<'_>, fs: &SmallFs) -> Result<String, String> {
    let ssd = ssd_dir(r);
    r.stop().await?;
    let _ = unfill(&ssd);
    let after = ssd.with_extension("after");
    copy_tree(&ssd, &after)?;
    fs.unmount()?;
    std::fs::remove_dir(&ssd).map_err(|e| format!("{}: {e}", ssd.display()))?;
    std::fs::rename(&after, &ssd).map_err(|e| format!("{}: {e}", after.display()))?;
    let _ = std::fs::remove_dir_all(ssd.with_extension("before"));
    r.start().await?;
    r.routed(Duration::from_secs(90)).await
}

/// One PUT of a small object that must get an answer within a minute: its status.
async fn put_answer(r: &Run<'_>, key: &str) -> Result<u16, String> {
    let body = pattern(key, ByteSize::of_len(4096));
    match tokio::time::timeout(Duration::from_secs(60), r.put(key, body)).await {
        Ok(Ok((st, _))) => Ok(st),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(format!("PUT {key} got no answer in 60 s")),
    }
}

/// Writes go on within `limit`: a fresh object is acknowledged and reads back.
async fn writes_resume(r: &Run<'_>, prefix: &str, limit: Duration) -> Result<String, String> {
    let started = Instant::now();
    let mut i = 0;
    loop {
        let key = format!("{prefix}{i:04}");
        let body = pattern(&key, ByteSize::of_len(8192));
        let hash = *blake3::hash(&body).as_bytes();
        let last = match r.put(&key, body).await {
            Ok((200, _)) => {
                r.reads_back(&[(key, hash)]).await?;
                return Ok(format!(
                    "a write acknowledged after {} s",
                    started.elapsed().as_secs()
                ));
            }
            Ok((st, _)) => st.to_string(),
            Err(e) => e,
        };
        if started.elapsed() > limit {
            return Err(format!(
                "no write acknowledged within {} s (last: {last})",
                limit.as_secs()
            ));
        }
        i += 1;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

fn node_alive(r: &Run<'_>) -> Result<String, String> {
    match dh::node_pid(&r.node) {
        Some(pid) if dev::pid_alive(pid) => Ok(format!("{} runs (pid {pid})", r.node.name)),
        _ => Err(format!("{} is not running", r.node.name)),
    }
}

/// What the admin port answered, or why it did not.
fn said(answer: &Result<String, String>) -> String {
    match answer {
        Ok(t) => format!("ok {}", t.trim()),
        Err(e) => format!("refused: {e}"),
    }
}

/// The verdict on the writes sent while the metadata SSD is full (`answers` in order): the node
/// exited, or it refused one with 503 after acknowledging only 200s before it. None refused is
/// a full SSD that changed nothing; any other status is wrong.
fn full_ssd_writes(answers: &[u16], exited: bool) -> Result<String, String> {
    if let Some(st) = answers.iter().find(|st| **st != 200 && **st != 503) {
        return Err(format!(
            "{st}: a full SSD is no reason for anything but 503"
        ));
    }
    let acked = answers.iter().filter(|st| **st == 200).count();
    if answers.contains(&503) {
        Ok(format!("503 after {acked} acknowledged"))
    } else if exited {
        Ok(format!("the node exited after {acked} acknowledged"))
    } else {
        Err(format!(
            "{acked} writes acknowledged over a minute and none refused: the full SSD changed nothing"
        ))
    }
}

/// What the finish of `meta-ssd-full` holds the run to (`inodes`: `meta-ssd-inodes`). A full
/// metadata disk refuses every write the node would log - PUTs, deletes, multipart calls: all are
/// Raft proposals (`propose_to_log`) - so the load's puts and deletes may end in 503 (`put-503`,
/// `delete-503`, the two classes `Expect::writes_wait` allows too), and the node pages for it:
/// `meta-disk-full` is critical, opens from the node's error `disk_full` event and stays open 24 h
/// (docs/ALERTS-2026-10.md), so I8 expects the page instead of none (TESTROUND29: `delete-503:2`
/// and the open alert failed a node that did what its design says). The inode variant is not
/// proven on Linux and keeps its old expectation.
fn ssd_full_expect(inodes: bool) -> Expect {
    Expect {
        expect_serving: false,
        allowed_errors: vec!["503*".into(), "put-503".into(), "delete-503".into()],
        expect_page: !inodes,
        ..expect_of(0, 6)
    }
}

/// `meta-ssd-full` (`inodes`: `meta-ssd-inodes`): the metadata SSD fills up, or runs out of
/// inodes, under load; then the space comes back.
pub(super) async fn ssd_full(r: &Run<'_>, suite: &mut Suite, inodes: bool) {
    if inodes && !cfg!(target_os = "linux") {
        suite.skip_for(
            "the metadata SSD's inodes",
            Unrun::NeedsLinux,
            "skipped: an inode limit needs Linux (tmpfs nr_inodes; CI's chaos round runs it)",
        );
        return;
    }
    let mut small = None;
    suite
        .run_text(
            "the SSD directory on a small filesystem of its own",
            || async {
                let fs = if inodes {
                    ssd_on_small_fs(r, 512, Some(24)).await?
                } else {
                    ssd_on_small_fs(r, 48, None).await?
                };
                let what = format!("{}", fs.at.display());
                small = Some(fs);
                Ok(what)
            },
        )
        .await;
    let Some(fs) = small else {
        return;
    };
    let ssd = ssd_dir(r);
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let mut before = Vec::new();
    suite
        .run_text("objects acknowledged before the SSD fills", || async {
            before = r
                .seed(&format!("chaos-store/{}/before/", r.sc.name), 20, 64 * 1024)
                .await?;
            Ok(format!("{} objects", before.len()))
        })
        .await;
    suite
        .run_text(
            if inodes {
                "the SSD runs out of inodes"
            } else {
                "the SSD fills up"
            },
            || async {
                let what = if inodes {
                    fill_inodes(&ssd).map(|n| format!("{n} empty files, no inode left"))?
                } else {
                    fill_space(&ssd).map(|b| format!("{} MiB of zeros, no space left", b / MIB))?
                };
                Ok(what)
            },
        )
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(15))).await;
    // Two designs are right: the node keeps serving reads and refuses writes with 503, or it
    // exits so that init starts it again once it can work (REVIEW27 R04). Wrong is a node that
    // runs on and answers 500 or nothing: Raft stopped behind a /health that says 200.
    let alive_while_full = node_alive(r).is_ok();
    suite
        .run_text(
            "reads go on while the SSD is full (or the node exited for init to restart)",
            || async {
                if node_alive(r).is_err() {
                    return Ok("the node exited".into());
                }
                r.reads_back(&before).await
            },
        )
        .await;
    suite
        .run_text(
            "writes are refused with 503 within a minute (or the node exited)",
            || async {
                // a write the log still had room for may be acknowledged, but one that never is
                // refused means the full SSD changed nothing: a single 200 passed (ARCH27 K13
                // meta-ssd-full)
                let deadline = Instant::now() + Duration::from_secs(60);
                let mut answers = Vec::new();
                let mut i = 0;
                while node_alive(r).is_ok() && Instant::now() < deadline {
                    let key = format!("chaos-store/{}/while-full/{i}", r.sc.name);
                    i += 1;
                    match put_answer(r, &key).await {
                        Ok(st) => answers.push(st),
                        Err(e) if node_alive(r).is_ok() => return Err(e),
                        Err(_) => {}
                    }
                    if answers.last() != Some(&200) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                full_ssd_writes(&answers, node_alive(r).is_err())
            },
        )
        .await;
    suite
        .run_text(
            "a snapshot asked for while the SSD is full breaks nothing",
            || async {
                if node_alive(r).is_err() {
                    return Ok("the node exited".into());
                }
                let asked = dh::admin_post(&r.node, "/admin/snapshot", json!({})).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                // nothing broken: the node runs and what it acknowledged reads back, or it
                // exited for init to restart (the answer itself was passed whatever it was)
                if node_alive(r).is_err() {
                    return Ok(format!("the snapshot: {}; the node exited", said(&asked)));
                }
                let read = r.reads_back(&before).await?;
                Ok(format!("the snapshot: {}; {read}", said(&asked)))
            },
        )
        .await;
    suite
        .run_text("the space comes back", || async { unfill(&ssd) })
        .await;
    suite
        .run_text(
            "a node that exited is started again, as init would",
            || async {
                if node_alive(r).is_ok() {
                    return Ok(if alive_while_full {
                        "it never stopped".to_string()
                    } else {
                        "it runs".to_string()
                    });
                }
                r.start().await?;
                r.routed(Duration::from_secs(90)).await
            },
        )
        .await;
    let after = format!("chaos-store/{}/after/", r.sc.name);
    suite
        .run_text("writes resume within 60 s, without an operator", || {
            writes_resume(r, &after, Duration::from_secs(60))
        })
        .await;
    suite
        .run_text("a snapshot succeeds again", || async {
            dh::admin_post(&r.node, "/admin/snapshot", json!({}))
                .await
                .map(|t| format!("ok {}", t.trim()))
        })
        .await;
    suite
        .run_text("what the node acknowledged before still reads back", || {
            r.reads_back(&before)
        })
        .await;
    // the node told Turso once, at its first refusal, that its metadata disk was full (an error
    // `disk_full`), and the watcher pages for it: `meta-disk-full`, critical, open 24 h. The page
    // is the design; waiting for it here keeps event latency out of I8's verdict
    if !inodes {
        suite
            .run_text("the watcher opens meta-disk-full", || {
                sv::expect_alert(r.dev(), "meta-disk-full", Duration::from_secs(120))
            })
            .await;
    }
    finish(r, suite, load, ssd_full_expect(inodes)).await;
    suite
        .run_text(
            "the SSD back on its own directory, the node restarted",
            || ssd_back(r, &fs),
        )
        .await;
}

/// The control database's file: the stand-in's `data.sqlite`, or sqld's `dbs/default/data`.
fn control_db_file() -> Result<PathBuf, String> {
    let dir = dev::state_dir().join("sqld");
    // `azctl local-db`'s DATA_FILE (that module is in dev builds only)
    let builtin = dir.join("data.sqlite");
    if builtin.is_file() {
        return Ok(builtin);
    }
    let sqld = dir.join("dbs").join("default").join("data");
    if sqld.is_file() {
        return Ok(sqld);
    }
    Err(format!(
        "no control database file under {} (an in-memory database cannot be locked from outside)",
        dir.display()
    ))
}

/// The node's last heartbeat in Turso (`node_status.reported_at`).
async fn reported_at(r: &Run<'_>) -> Result<i64, String> {
    let st = r
        .dev()
        .ctl()
        .statuses()
        .await
        .map_err(|e| format!("node_status: {e:#}"))?;
    st.iter()
        .find(|s| s.node_id == r.node.id)
        .and_then(|s| s.reported_at)
        .ok_or_else(|| format!("no heartbeat of {} in node_status", r.node.name))
}

/// Waits until the node's heartbeat in Turso is newer than `after`, at most `limit`.
async fn heartbeat_after(r: &Run<'_>, after: i64, limit: Duration) -> Result<String, String> {
    let started = Instant::now();
    loop {
        let last = reported_at(r).await;
        if let Ok(at) = last {
            if at > after {
                return Ok(format!(
                    "a heartbeat at {at}, {} s after the fault",
                    started.elapsed().as_secs()
                ));
            }
        }
        if started.elapsed() > limit {
            return Err(format!(
                "no heartbeat newer than {after} within {} s (last: {last:?})",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The processes of the control side (the database, the token server) still run.
fn control_side_alive() -> Result<String, String> {
    let dir = dev::state_dir();
    let mut down = Vec::new();
    for what in ["sqld", "token"] {
        let alive = dev::read_pid(&dir, what)
            .map(dev::pid_alive)
            .unwrap_or(false);
        if !alive {
            down.push(what);
        }
    }
    if down.is_empty() {
        Ok("the control database and the token server run".into())
    } else {
        Err(format!("not running: {}", down.join(", ")))
    }
}

/// Rows of `node_events` since `since` that a retried write put in twice: the same node, time,
/// kind and message.
async fn doubled_events(r: &Run<'_>, since: i64) -> Result<String, String> {
    let rows = r
        .dev()
        .ctl()
        .rows(
            "select kind, at, count(*) as n from node_events where at >= ? group by node_id, at, level, kind, message having count(*) > 1",
            azlin_proto::args![since],
        )
        .await
        .map_err(|e| format!("node_events: {e:#}"))?;
    if rows.is_empty() {
        Ok("no event twice".into())
    } else {
        Err(format!(
            "{} events written more than once: {:?}",
            rows.len(),
            rows.iter().take(5).collect::<Vec<_>>()
        ))
    }
}

/// `control-db-locked`: another connection holds the control database's write lock for 45 s
/// under load, as an operator's `sqlite3` left in a transaction or a stuck migration would.
pub(super) async fn control_locked(r: &Run<'_>, suite: &mut Suite) {
    let db = match control_db_file() {
        Ok(db) => db,
        Err(e) => {
            suite.add("the control database's file", Instant::now(), Err(e));
            return;
        }
    };
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let hold = r.cx.hold(azlin_proto::units::Secs::new(45)).as_secs();
    let (taken_tx, taken_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
    let file = db.clone();
    let holder = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let take = || -> Result<rusqlite::Connection, String> {
            let conn = rusqlite::Connection::open(&file).map_err(|e| e.to_string())?;
            conn.busy_timeout(Duration::from_secs(30))
                .map_err(|e| e.to_string())?;
            conn.execute_batch("begin immediate")
                .map_err(|e| e.to_string())?;
            Ok(conn)
        };
        let conn = match take() {
            Ok(c) => {
                let _ = taken_tx.send(Ok(()));
                c
            }
            Err(e) => {
                let _ = taken_tx.send(Err(e.clone()));
                return Err(e);
            }
        };
        std::thread::sleep(Duration::from_secs(hold));
        conn.execute_batch("rollback").map_err(|e| e.to_string())?;
        Ok(format!("held {hold} s"))
    });
    let mut taken_at = 0;
    suite
        .run_text(
            &format!(
                "another connection takes the write lock of {} for {hold} s",
                db.display()
            ),
            || async {
                taken_rx
                    .await
                    .map_err(|_| "the lock holder ended".to_string())??;
                taken_at = azinit::util::now();
                Ok("taken".into())
            },
        )
        .await;
    suite
        .run_text("the lock bites: a control write waits or fails", || async {
            let started = Instant::now();
            let ctl = r.dev().ctl();
            let wrote = tokio::time::timeout(
                Duration::from_secs(30),
                ctl.node_config_set("chaos_lock_probe", &azinit::util::now().to_string()),
            )
            .await;
            let waited = started.elapsed();
            match wrote {
                Ok(Ok(())) if waited < Duration::from_secs(4) => Err(format!(
                    "a write went through in {} ms: the lock did not hold",
                    waited.as_millis()
                )),
                Ok(Ok(())) => Ok(format!("waited {} s, then wrote", waited.as_secs())),
                Ok(Err(e)) => Ok(format!("refused after {} s: {e:#}", waited.as_secs())),
                Err(_) => Ok("no answer in 30 s".into()),
            }
        })
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    suite
        .run_text(
            "the node and the control side still run while it is locked",
            || async {
                node_alive(r)?;
                control_side_alive()
            },
        )
        .await;
    suite
        .run_text("the lock is let go", || async {
            holder.await.map_err(|e| e.to_string()).and_then(|r| r)
        })
        .await;
    let released = azinit::util::now();
    suite
        .run_text(
            "the node's heartbeat reaches Turso again within 60 s",
            || heartbeat_after(r, released, Duration::from_secs(60)),
        )
        .await;
    suite
        .run_text("a control write goes through again", || async {
            let ctl = r.dev().ctl();
            tokio::time::timeout(
                Duration::from_secs(30),
                ctl.node_config_set("chaos_lock_probe", "done"),
            )
            .await
            .map_err(|_| "no answer in 30 s".to_string())?
            .map_err(|e| format!("{e:#}"))?;
            Ok("written".into())
        })
        .await;
    suite
        .run_text("the node and the control side still run", || async {
            node_alive(r)?;
            control_side_alive()
        })
        .await;
    suite
        .run_text("no event is written twice", || {
            doubled_events(r, taken_at.max(r.since))
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The control database's address in the node's `node.toml` (`control_url`), as host:port.
fn control_addr(toml: &str) -> Result<String, String> {
    let line = toml
        .lines()
        .find(|l| l.trim_start().starts_with("control_url"))
        .ok_or("node.toml names no control_url")?;
    let url = line
        .split_once('=')
        .map(|(_, v)| v.trim().trim_matches('"'))
        .unwrap_or_default();
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let addr = rest.split(['/', '?']).next().unwrap_or_default();
    if addr.is_empty() {
        return Err(format!("control_url {url} names no address"));
    }
    Ok(addr.to_string())
}

/// `node.toml` with its `control_url` pointing at `addr` instead.
fn with_control_addr(toml: &str, addr: &str) -> String {
    toml.lines()
        .map(|l| {
            if l.trim_start().starts_with("control_url") {
                format!("control_url = \"libsql://{addr}?tls=0\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// A fault proxy (`azctl proxy`) with one route: `listen` to `target`.
struct LinkProxy {
    child: std::process::Child,
    admin: u16,
    listen: u16,
}

impl LinkProxy {
    async fn start(target: &str) -> Result<LinkProxy, String> {
        let listen = free_port()?;
        let admin = free_port()?;
        let child = crate::ctx::self_command()
            .args([
                "proxy",
                "--admin",
                &format!("127.0.0.1:{admin}"),
                "--route",
                &format!("{listen}={target}"),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("azctl proxy: {e}"))?;
        for _ in 0..50 {
            if tokio::net::TcpStream::connect(("127.0.0.1", admin))
                .await
                .is_ok()
            {
                return Ok(LinkProxy {
                    child,
                    admin,
                    listen,
                });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err("the proxy did not start".into())
    }

    /// Sets the rule of its route (`{"latency_ms": ..}`, `{}` for none). The proxy's rules are
    /// live: a connection it shapes follows a changed rule from its next bytes on.
    async fn rule(&self, rule: serde_json::Value) -> Result<(), String> {
        let r = crate::ctl::http::shared()
            .post(format!(
                "http://127.0.0.1:{}/rule/{}",
                self.admin, self.listen
            ))
            .timeout(Duration::from_secs(5))
            .json(&rule)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if r.status().is_success() {
            Ok(())
        } else {
            Err(format!("proxy rule: {}", r.status()))
        }
    }

    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `control-db-slow`: the node reaches the control database through a link that answers 2-3 s
/// late, then later than the node waits (25 s against its 20 s), under load.
pub(super) async fn control_slow(r: &Run<'_>, suite: &mut Suite) {
    let toml_path = Path::new(&r.node.dir).join("node.toml");
    let original = match std::fs::read_to_string(&toml_path) {
        Ok(t) => t,
        Err(e) => {
            suite.add("node.toml", Instant::now(), Err(e.to_string()));
            return;
        }
    };
    let mut link = None;
    suite
        .run_text(
            "the node reaches the control database through a slow link (2-3 s)",
            || async {
                let target = control_addr(&original)?;
                let proxy = LinkProxy::start(&target).await?;
                proxy
                    .rule(json!({"latency_ms": 2000, "jitter_ms": 1000}))
                    .await?;
                r.stop().await?;
                let moved = with_control_addr(&original, &format!("127.0.0.1:{}", proxy.listen));
                std::fs::write(&toml_path, moved).map_err(|e| e.to_string())?;
                r.start().await?;
                link = Some(proxy);
                r.routed(Duration::from_secs(120)).await
            },
        )
        .await;
    let Some(proxy) = link else {
        let _ = std::fs::write(&toml_path, &original);
        let _ = r.start().await;
        return;
    };
    let load = r.cx.load(r.sc.name);
    let slow_from = azinit::util::now();
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(30))).await;
    suite
        .run_text("heartbeats reach Turso through the slow link", || {
            heartbeat_after(r, slow_from, Duration::from_secs(60))
        })
        .await;
    suite
        .run_text(
            "the link answers later than the node waits (25 s against its 20 s)",
            || async {
                proxy
                    .rule(json!({"latency_ms": 25000}))
                    .await
                    .map(|()| "set".to_string())
            },
        )
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(40))).await;
    suite
        .run_text("the node still runs", || async { node_alive(r) })
        .await;
    suite
        .run_text("the link is fast again", || async {
            proxy.rule(json!({})).await.map(|()| "cleared".to_string())
        })
        .await;
    let fast_from = azinit::util::now();
    suite
        .run_text(
            "the node's heartbeat reaches Turso again within 60 s",
            || heartbeat_after(r, fast_from, Duration::from_secs(60)),
        )
        .await;
    suite
        .run_text("no event is written twice by a retried write", || {
            doubled_events(r, r.since)
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
    suite
        .run_text("the node back on its own control URL", || async {
            r.stop().await?;
            std::fs::write(&toml_path, &original).map_err(|e| e.to_string())?;
            r.start().await?;
            r.routed(Duration::from_secs(90)).await
        })
        .await;
    proxy.stop();
}

/// `store-cold-start`: the control plane is down while the node is killed and started: it comes
/// up from its control cache and serves.
pub(super) async fn cold_start(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let mut before = Vec::new();
    suite
        .run_text("objects acknowledged before", || async {
            before = r
                .seed(&format!("chaos-store/{}/before/", r.sc.name), 10, 32 * 1024)
                .await?;
            Ok(format!("{} objects", before.len()))
        })
        .await;
    suite
        .run_text(
            "the control database stops, the node is killed and started",
            || async {
                dh::stop_sqld()?;
                tokio::time::sleep(Duration::from_secs(2)).await;
                dh::kill_node(&r.node, true)?;
                r.start().await
            },
        )
        .await;
    suite
        .run_text(
            "it comes up from its control cache and serves reads",
            || async {
                r.routed(Duration::from_secs(90)).await?;
                // from its cache, not from Turso: its own fetches fail (a stop that left sqld
                // answering passed as a cold start; TESTREVIEW27 chaos_v1/ops.rs:891)
                let st = dh::node_status(&r.node).await?;
                if st.control_error.is_none() {
                    return Err(format!(
                        "{} fetched its control tables with sqld stopped: no cold start",
                        r.node.name
                    ));
                }
                r.reads_back(&before).await
            },
        )
        .await;
    let cold = format!("chaos-store/{}/cold/", r.sc.name);
    suite
        .run_text("it takes writes while its cache is fresh", || {
            writes_resume(r, &cold, Duration::from_secs(60))
        })
        .await;
    suite
        .run_text("the control database starts again", || async {
            dh::start_sqld().map_err(|e| format!("{e:#}"))?;
            let back = azinit::util::now();
            heartbeat_after(r, back, Duration::from_secs(60)).await
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

/// `store-freeze`: the node is frozen (SIGSTOP) for 20 s under load, as a VM stall or a swap storm
/// freezes it, then thawed.
pub(super) async fn freeze(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let mut before = Vec::new();
    suite
        .run_text("objects acknowledged before", || async {
            before = r
                .seed(&format!("chaos-store/{}/before/", r.sc.name), 10, 32 * 1024)
                .await?;
            Ok(format!("{} objects", before.len()))
        })
        .await;
    let frozen = r.cx.hold(azlin_proto::units::Secs::new(20));
    suite
        .run_text(
            &format!("SIGSTOP {} for {} s", r.node.name, frozen.as_secs()),
            || async {
                dh::signal_node(&r.node, "STOP")?;
                // the freeze is proved: a stopped node answers no /health (a STOP that did
                // nothing passed the scenario; TESTREVIEW27 chaos_v1/ops.rs:951)
                let answered =
                    crate::ctl::ops::dev_admin_wait(&r.node, Duration::from_secs(5), false).await;
                tokio::time::sleep(frozen.saturating_sub(Duration::from_secs(5))).await;
                let alive = control_side_alive();
                // thawed whatever was found: a node left frozen fails every later step
                dh::signal_node(&r.node, "CONT")?;
                if answered {
                    return Err(format!(
                        "{} answered /health while SIGSTOPped: nothing was frozen",
                        r.node.name
                    ));
                }
                alive?;
                Ok("no /health answer while frozen; thawed".into())
            },
        )
        .await;
    suite
        .run_text("it answers again within 30 s of the thaw", || async {
            let started = Instant::now();
            if !crate::ctl::ops::dev_admin_wait(&r.node, Duration::from_secs(30), true).await {
                return Err("no /health 200 within 30 s".into());
            }
            Ok(format!(
                "healthy after {} ms",
                started.elapsed().as_millis()
            ))
        })
        .await;
    suite
        .run_text("reads and writes go on", || async {
            r.reads_back(&before).await?;
            writes_resume(
                r,
                &format!("chaos-store/{}/thawed/", r.sc.name),
                Duration::from_secs(60),
            )
            .await
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

/// Sends a request head of `length` bytes without its body straight to the node's S3 port and
/// waits up to `wait` for the status line: whether it timed out, the status, the text.
async fn head_only(
    r: &Run<'_>,
    method: &str,
    path: String,
    query: Vec<(String, String)>,
    length: u64,
    wait: Duration,
) -> Result<(bool, Option<u16>, String), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let t = &r.cx.target;
    let client = t.for_node(&format!("http://127.0.0.1:{}", r.node.s3));
    let req = client.build(
        (t.now)(),
        method,
        path,
        query,
        vec![("content-length".to_string(), length.to_string())],
        vec![],
        "",
    );
    let target = req
        .url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| rest[i..].to_string()))
        .unwrap_or_else(|| "/".into());
    let mut head = format!(
        "{method} {target} HTTP/1.1\r\nhost: 127.0.0.1:{}\r\n",
        r.node.s3
    );
    for (k, v) in &req.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", r.node.s3))
        .await
        .map_err(|e| e.to_string())?;
    s.write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 4096];
    let mut got = Vec::new();
    let read = tokio::time::timeout(wait, async {
        loop {
            match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    got.extend_from_slice(&buf[..n]);
                    if got.windows(4).any(|w| w == b"\r\n\r\n") && got.len() > 200 {
                        break;
                    }
                }
            }
        }
    })
    .await;
    let text = String::from_utf8_lossy(&got).to_string();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok());
    Ok((read.is_err(), status, text))
}

/// A head past a limit is refused before any body byte is sent (within 10 s).
async fn refused_at_head(
    r: &Run<'_>,
    method: &str,
    path: String,
    query: Vec<(String, String)>,
    length: u64,
) -> Result<String, String> {
    let (timed_out, status, text) =
        head_only(r, method, path, query, length, Duration::from_secs(10)).await?;
    match (timed_out, status) {
        (_, Some(st)) if (400..500).contains(&st) => Ok(format!(
            "{st} {}",
            text.split("<Code>")
                .nth(1)
                .and_then(|c| c.split("</Code>").next())
                .unwrap_or("")
        )),
        (_, Some(st)) => Err(format!("{st}: the head of {length} bytes was not refused")),
        (true, None) => Err(format!(
            "no answer within 10 s: the node waits for a body of {length} bytes instead of refusing it"
        )),
        (false, None) => Err("the connection closed without an answer".into()),
    }
}

/// A head at a limit is taken: the node waits for the body (no answer within 3 s) instead of
/// refusing it (TESTREVIEW27 size_limits_accept_boundary: only the sizes past the limits were
/// tried, so a limit one byte too low passed).
async fn accepted_at_head(
    r: &Run<'_>,
    method: &str,
    path: String,
    query: Vec<(String, String)>,
    length: u64,
) -> Result<String, String> {
    let (timed_out, status, text) =
        head_only(r, method, path, query, length, Duration::from_secs(3)).await?;
    match (timed_out, status) {
        (true, None) => Ok(format!("{length} bytes: the node waits for the body")),
        (_, Some(100)) => Ok(format!("{length} bytes: 100 Continue")),
        (_, Some(st)) => Err(format!(
            "{st}: a head of {length} bytes was answered before its body: {}",
            text.lines().next().unwrap_or("")
        )),
        (false, None) => Err("the connection closed without an answer".into()),
    }
}

/// `oversized-put`: sizes past S3's limits are refused at the request's head, before a body byte
/// is stored: a PutObject over 5 GiB, a part over 5 GiB, a part number over 10,000.
pub(super) async fn oversized(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(3))).await;
    let t = &r.cx.target;
    let key = format!("chaos-store/{}/huge", r.sc.name);
    let gib5 = 5 * 1024 * MIB;
    let path = t.client.object_path(&key);
    suite
        .run_text("a PutObject of 5 GiB + 1 B is refused at its head", || {
            refused_at_head(r, "PUT", path.clone(), vec![], gib5 + 1)
        })
        .await;
    suite
        .run_text("a PutObject of 5 TB + 1 B is refused at its head", || {
            refused_at_head(r, "PUT", path.clone(), vec![], 5_000_000_000_000 + 1)
        })
        .await;
    // at the limits the head is taken (the body never follows: the connection drops)
    suite
        .run_text("a PutObject of exactly 5 GiB is taken at its head", || {
            accepted_at_head(r, "PUT", path.clone(), vec![], gib5)
        })
        .await;
    suite
        .run_text(
            "a PutObject between 5 GB and 5 GiB is taken at its head",
            || accepted_at_head(r, "PUT", path.clone(), vec![], 5_000_000_000 + 1),
        )
        .await;
    let mut upload = None;
    suite
        .run_text("a multipart upload is started", || async {
            let resp = send(&t.http, t.client.create_multipart((t.now)(), &key, ""))
                .await
                .map_err(|e| format!("{e:#}"))?;
            let body = String::from_utf8_lossy(&resp.2).to_string();
            let id = azlin_proto::s3req::xml_text(&body, "UploadId")
                .map(str::to_string)
                .ok_or_else(|| format!("{}: {body}", resp.0))?;
            upload = Some(id.clone());
            Ok(id)
        })
        .await;
    if let Some(id) = upload.clone() {
        let part = |n: u32| {
            vec![
                ("partNumber".to_string(), n.to_string()),
                ("uploadId".to_string(), id.clone()),
            ]
        };
        suite
            .run_text("a part of 5 GiB + 1 B is refused at its head", || {
                refused_at_head(r, "PUT", path.clone(), part(1), gib5 + 1)
            })
            .await;
        suite
            .run_text("part number 10,001 is refused at its head", || {
                refused_at_head(r, "PUT", path.clone(), part(10_001), 1024)
            })
            .await;
        suite
            .run_text("part number 10,000 is taken at its head", || {
                accepted_at_head(r, "PUT", path.clone(), part(10_000), 1024)
            })
            .await;
        let _ = send(&t.http, t.client.abort_multipart((t.now)(), &key, &id)).await;
    }
    suite
        .run_text("the node is unharmed: it runs and writes", || async {
            node_alive(r)?;
            writes_resume(
                r,
                &format!("chaos-store/{}/after/", r.sc.name),
                Duration::from_secs(30),
            )
            .await
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The resident memory of a process in bytes (`ps`, on Linux and macOS alike).
/// An error when `ps` does not say: a reading that failed was 0 bytes, under every cap.
fn rss_of(pid: u32) -> Result<u64, String> {
    let out = run_cmd("ps", &["-o", "rss=", "-p", &pid.to_string()])?;
    out.trim()
        .parse::<u64>()
        .map(|kib| kib * 1024)
        .map_err(|e| format!("ps said {out:?}: {e}"))
}

/// `slow-readers`: 16 clients each GET an object of 32 MiB of their own and read it at 32 KiB/s
/// for 30 s, the load after them: the node streams a few chunks ahead of each reader instead of
/// holding whole objects (16 x 32 MiB = 512 MiB if it did).
pub(super) async fn slow_readers(r: &Run<'_>, suite: &mut Suite) {
    let t = r.cx.target.clone();
    let readers = 16usize;
    let size = 32 * MIB as usize;
    let mut objects: Vec<(String, [u8; 32])> = Vec::new();
    suite
        .run_text(&format!("{readers} objects of 32 MiB"), || async {
            for i in 0..readers {
                let key = format!("chaos-store/{}/big-{i:02}", r.sc.name);
                let body = pattern(&key, ByteSize::of_len(size));
                let hash = *blake3::hash(&body).as_bytes();
                match r.put(&key, body).await? {
                    (200, _) => objects.push((key, hash)),
                    (st, _) => return Err(format!("PUT {key}: {st}")),
                }
            }
            Ok(format!("{} written", objects.len()))
        })
        .await;
    let Some(pid) = dh::node_pid(&r.node) else {
        suite.add("the node's pid", Instant::now(), Err("none".into()));
        return;
    };
    let base = match rss_of(pid) {
        Ok(b) => b,
        Err(e) => {
            suite.add(
                "the node's memory before the readers",
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    // the load starts once the readers are measured: alone it takes the node from about 200 to
    // 750-800 MiB (I9 of the other scenarios), and the readers were blamed for it (TESTROUND28:
    // 202 -> 764 MiB)
    let reading = r.cx.hold(azlin_proto::units::Secs::new(30));
    let mut tasks = Vec::new();
    for key in objects.iter().map(|(k, _)| k.clone()) {
        let t = t.clone();
        tasks.push(tokio::spawn(async move {
            let req = t.client.get_object((t.now)(), &key, None, vec![]);
            let mut b = t.http.request(
                reqwest::Method::from_bytes(req.method.as_bytes()).unwrap_or(reqwest::Method::GET),
                &req.url,
            );
            for (k, v) in &req.headers {
                b = b.header(k, v);
            }
            let Ok(mut resp) = b.send().await else {
                return 0u64;
            };
            let started = Instant::now();
            let mut got = 0u64;
            while started.elapsed() < reading {
                match tokio::time::timeout(Duration::from_secs(5), resp.chunk()).await {
                    Ok(Ok(Some(c))) => got += c.len() as u64,
                    _ => break,
                }
                // 32 KiB a second
                let due = Duration::from_millis(got * 1000 / (32 * 1024));
                if due > started.elapsed() {
                    tokio::time::sleep(due - started.elapsed()).await;
                }
            }
            got
        }));
    }
    let mut peak = base;
    let mut samples = 0usize;
    let watch_until = Instant::now() + reading;
    while Instant::now() < watch_until {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if let Ok(rss) = rss_of(pid) {
            peak = peak.max(rss);
            samples += 1;
        }
    }
    let mut read = 0u64;
    let mut idle = 0usize;
    for task in tasks {
        let got = task.await.unwrap_or(0);
        if got == 0 {
            idle += 1;
        }
        read += got;
    }
    let cap = 320 * MIB;
    // readers that read nothing cost nothing: the cap held over no load (ARCH27 K13)
    suite.add(
        &format!("{readers} slow readers cost the node less than 320 MiB"),
        Instant::now(),
        if samples == 0 {
            Err("no memory sample was taken while they read".into())
        } else if idle > 0 {
            Err(format!("{idle} of {readers} readers read nothing"))
        } else if peak.saturating_sub(base) < cap {
            Ok(format!(
                "RSS {} -> peak {} MiB; {} MiB read in all",
                base / MIB,
                peak / MIB,
                read / MIB
            ))
        } else {
            Err(format!(
                "RSS {} -> peak {} MiB with {readers} slow readers of 32 MiB objects: the node holds more than a few chunks per reader",
                base / MIB,
                peak / MIB
            ))
        },
    );
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    suite
        .run_text("the objects read back whole at full speed", || {
            r.reads_back(&objects)
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The cgroup (v2) a process is in: its path under /sys/fs/cgroup.
fn cgroup_of(pid: u32) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
        .map_err(|e| format!("/proc/{pid}/cgroup: {e}"))?;
    let rel = text
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .ok_or("no cgroup v2 line")?;
    Ok(Path::new("/sys/fs/cgroup").join(rel.trim_start_matches('/')))
}

/// Writes `value` into a cgroup file as root (`sudo -n tee`).
fn cg_write(file: &Path, value: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = crate::ctx::command("sudo")
        .args(["-n", "tee", &file.display().to_string()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("sudo tee: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(value.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} <- {value}: {}",
            file.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// `memory-pressure` (Linux): the node's cgroup gets a `memory.high` just above what it uses, so
/// the kernel reclaims from it all the time, while the load and 16 slow readers run.
pub(super) async fn memory_pressure(r: &Run<'_>, suite: &mut Suite) {
    if !cfg!(target_os = "linux") {
        suite.skip_for(
            "the node's memory cap",
            Unrun::NeedsLinux,
            "skipped: a memory cap on a running process needs Linux cgroups (CI's chaos round runs it)",
        );
        return;
    }
    let Some(pid) = dh::node_pid(&r.node) else {
        suite.add("the node's pid", Instant::now(), Err("none".into()));
        return;
    };
    let mut moved: Option<(PathBuf, PathBuf)> = None;
    suite
        .run_text(
            "the node in a cgroup of its own, memory.high just above its use",
            || async {
                let home = cgroup_of(pid)?;
                let group = Path::new("/sys/fs/cgroup").join(format!("azchaos-{pid}"));
                run_cmd("sudo", &["-n", "mkdir", "-p", &group.display().to_string()])?;
                let high = rss_of(pid)? + 96 * MIB;
                cg_write(&group.join("memory.high"), &high.to_string())?;
                cg_write(&group.join("memory.max"), &(high + 1024 * MIB).to_string())?;
                cg_write(&group.join("cgroup.procs"), &pid.to_string())?;
                moved = Some((home, group));
                Ok(format!("memory.high {} MiB", high / MIB))
            },
        )
        .await;
    let Some((home, group)) = moved else {
        return;
    };
    let load = r.cx.load(r.sc.name);
    let key = format!("chaos-store/{}/big", r.sc.name);
    let body = pattern(&key, ByteSize::of_len(16 * MIB as usize));
    let hash = *blake3::hash(&body).as_bytes();
    let _ = r.put(&key, body).await;
    let mut readers = Vec::new();
    for _ in 0..16 {
        let t = r.cx.target.clone();
        let key = key.clone();
        readers.push(tokio::spawn(async move {
            let _ = send(&t.http, t.client.get_object((t.now)(), &key, None, vec![])).await;
        }));
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(40))).await;
    for task in readers {
        let _ = task.await;
    }
    suite
        .run_text("the node still runs under the squeeze", || async {
            node_alive(r)
        })
        .await;
    let written = [(key.clone(), hash)];
    suite
        .run_text("the object reads back whole", || r.reads_back(&written))
        .await;
    suite
        .run_text("the node back in its own cgroup", || async {
            cg_write(&home.join("cgroup.procs"), &pid.to_string())?;
            run_cmd("sudo", &["-n", "rmdir", &group.display().to_string()])
                .map(|_| "removed".to_string())
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(0, 6)
    };
    finish(r, suite, load, exp).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ARCH27 K13 meta-ssd-full: one acknowledged write passed while the SSD was full; a
    /// minute of acknowledgements with none refused is a fill that changed nothing.
    #[test]
    fn k13_meta_ssd_full_needs_a_refusal_or_an_exit() {
        assert!(
            full_ssd_writes(&[200], false).is_err(),
            "the old check's pass"
        );
        assert!(full_ssd_writes(&[200, 200, 200], false).is_err());
        assert!(full_ssd_writes(&[], false).is_err(), "nothing sent");
        assert!(full_ssd_writes(&[200, 503], false).is_ok());
        assert!(full_ssd_writes(&[503], false).is_ok());
        assert!(full_ssd_writes(&[200], true).is_ok(), "it exited for init");
        assert!(full_ssd_writes(&[200, 500], false).is_err());
        assert!(
            full_ssd_writes(&[500], true).is_err(),
            "a 500 before the exit"
        );
    }

    #[test]
    fn the_control_address_is_read_and_moved_in_node_toml() {
        let toml =
            "node_id = 1\ncontrol_url = \"libsql://127.0.0.1:28080?tls=0\"\nbind = \"127.0.0.1\"\n";
        assert_eq!(control_addr(toml).as_deref(), Ok("127.0.0.1:28080"));
        let moved = with_control_addr(toml, "127.0.0.1:40000");
        assert_eq!(control_addr(&moved).as_deref(), Ok("127.0.0.1:40000"));
        assert!(moved.contains("node_id = 1\n") && moved.contains("bind = \"127.0.0.1\"\n"));
        assert!(control_addr("node_id = 1\n").is_err());
    }

    #[test]
    fn a_filled_directory_is_emptied_of_the_filler_only() {
        let dir = std::env::temp_dir().join(format!("azchaos-fill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("raft.db"), b"keep").unwrap();
        for i in 0..3 {
            std::fs::write(dir.join(format!("{FILLER}-{i}")), b"x").unwrap();
        }
        assert_eq!(unfill(&dir).unwrap(), "3 files deleted");
        assert_eq!(std::fs::read(dir.join("raft.db")).unwrap(), b"keep");
        let (bytes, entries) = tree_size(&dir);
        assert_eq!((bytes, entries), (4, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// TESTROUND29 meta-ssd-full: a full metadata disk refuses deletes as it refuses PUTs (all are
    /// Raft proposals) and pages `meta-disk-full` by design (critical, an event alert open 24 h);
    /// the finish judged `delete-503` and the open alert faults of a node that did right.
    #[test]
    fn testround29_a_full_metadata_disk_refuses_every_write_and_pages() {
        let e = ssd_full_expect(false);
        for class in ["put-503", "delete-503"] {
            assert!(
                e.allowed_errors.iter().any(|a| a == class),
                "{class} is allowed: {:?}",
                e.allowed_errors
            );
        }
        assert!(e.expect_page, "the node pages; the finish expects the page");
        assert!(!e.expect_serving);
        assert!(
            !ssd_full_expect(true).expect_page,
            "the inode variant keeps its expectation"
        );
        let page = azlin_proto::alerts::Class::from_id("meta-disk-full").expect("the alert exists");
        assert!(page.rule().severity == azlin_proto::alerts::Severity::Critical);
        assert!(page.rule().event, "it opens from the node's own event");
    }
}

//! One plain OS thread per disk (D15): it batches appends and calls `fdatasync` once per batch, a commit
//! window of up to 5 ms or 8 MiB, whichever comes first (§4.5). Volumes rotate at `max_volume_bytes`.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::raft::Locator;
use bytes::Bytes;
use tokio::sync::oneshot;

use super::faults::Faults;
use super::volume::{self, Volume, FLAG_COLD};

pub const COMMIT_WINDOW: Duration = Duration::from_millis(5);
pub const COMMIT_BYTES: usize = 8 * 1024 * 1024;

pub struct WriteReq {
    pub chunk_id: [u8; 16],
    pub data: Bytes,
    pub cold: bool,
    pub reply: oneshot::Sender<io::Result<Locator>>,
}

#[derive(Clone)]
pub struct DiskWriter {
    tx: mpsc::Sender<WriteReq>,
}

impl DiskWriter {
    pub fn spawn(
        label: String,
        dir: PathBuf,
        max_volume_bytes: u64,
        faults: Arc<Faults>,
    ) -> io::Result<DiskWriter> {
        let (tx, rx) = mpsc::channel::<WriteReq>();
        let mut hot = open_latest(&dir, false)?;
        let mut cold = open_latest(&dir, true)?;
        std::thread::Builder::new()
            .name(format!("writer-{label}"))
            .spawn(move || loop {
                let first = match rx.recv() {
                    Ok(r) => r,
                    Err(_) => return,
                };
                let started = Instant::now();
                let mut batch = vec![first];
                let mut bytes = batch[0].data.len();
                while bytes < COMMIT_BYTES {
                    let left = COMMIT_WINDOW.saturating_sub(started.elapsed());
                    match rx.recv_timeout(left) {
                        Ok(r) => {
                            bytes += r.data.len();
                            batch.push(r);
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                commit(
                    &label,
                    &dir,
                    &mut hot,
                    &mut cold,
                    max_volume_bytes,
                    &faults,
                    batch,
                );
            })?;
        Ok(DiskWriter { tx })
    }

    pub async fn write(&self, chunk_id: [u8; 16], data: Bytes, cold: bool) -> io::Result<Locator> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(WriteReq {
                chunk_id,
                data,
                cold,
                reply,
            })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "disk writer stopped"))?;
        rx.await.unwrap_or_else(|_| {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "disk writer dropped the request",
            ))
        })
    }
}

fn open_latest(dir: &std::path::Path, cold: bool) -> io::Result<Volume> {
    let sub = dir.join(if cold { "cold" } else { "volumes" });
    std::fs::create_dir_all(&sub)?;
    let mut latest = if cold { volume::COLD_BASE + 1 } else { 1u32 };
    for e in std::fs::read_dir(&sub)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(n) = name
            .strip_prefix('v')
            .and_then(|s| s.strip_suffix(".dat"))
            .and_then(|s| u32::from_str_radix(s, 16).ok())
        {
            latest = latest.max(n);
        }
    }
    Volume::open_or_create(dir, cold, latest)
}

fn commit(
    label: &str,
    dir: &std::path::Path,
    hot: &mut Volume,
    cold: &mut Volume,
    max_volume_bytes: u64,
    faults: &Faults,
    batch: Vec<WriteReq>,
) {
    if let Some(ms) = faults.slow_io_ms(label) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    let mut results: Vec<(oneshot::Sender<io::Result<Locator>>, io::Result<Locator>)> =
        Vec::with_capacity(batch.len());
    let mut touched_hot = false;
    let mut touched_cold = false;
    for req in batch {
        if let Some(err) = faults.write_error(label) {
            results.push((req.reply, Err(err)));
            continue;
        }
        let vol = if req.cold { &mut *cold } else { &mut *hot };
        if vol.len > 0 && vol.len + volume::needle_size(req.data.len() as u32) > max_volume_bytes {
            match Volume::open_or_create(dir, req.cold, vol.number + 1) {
                Ok(v) => *vol = v,
                Err(e) => {
                    results.push((req.reply, Err(e)));
                    continue;
                }
            }
        }
        let flags = if req.cold { FLAG_COLD } else { 0 };
        let r = vol
            .append(req.chunk_id, &req.data, flags)
            .map(|offset| Locator {
                disk: label.to_string(),
                volume: vol.number,
                offset,
                len: req.data.len() as u32,
                blake3: *blake3::hash(&req.data).as_bytes(),
            });
        if req.cold {
            touched_cold = true;
        } else {
            touched_hot = true;
        }
        results.push((req.reply, r));
    }
    let sync_err = [(touched_hot, &*hot), (touched_cold, &*cold)]
        .iter()
        .filter(|(t, _)| *t)
        .find_map(|(_, v)| v.sync().err().map(|e| e.to_string()));
    for (reply, r) in results {
        let r = match (&sync_err, r) {
            (Some(e), Ok(_)) => Err(io::Error::other(format!("fdatasync: {e}"))),
            (_, r) => r,
        };
        let _ = reply.send(r);
    }
}

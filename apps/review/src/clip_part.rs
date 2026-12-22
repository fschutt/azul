//! A voice clip is on the disk while it is spoken. The session archive holds the finished clips; a clip that is being recorded lives in
//! memory, and what was said since the last stroke would be gone with a crash or an empty battery. So every packet of sound goes to a
//! file of its own as it comes: `review/clips/<hash of the folder and the file>/<when it began>.part`, a line that says what it is and
//! the samples behind it (16 bit, as the archive keeps them).
//!
//! The file goes when an archive that holds the whole clip is on the disk. One that is still there when its file is opened again is the
//! clip of a run that ended badly: it is taken back, unless the archive has it.
//!
//! The writing is a thread's own; the window hands it packets and never waits. Everything read back is held to a cap, and a file that is
//! no clip is left alone.

use std::{
    io::{BufWriter, Write as _},
    path::Path,
    sync::mpsc::{sync_channel, SyncSender, TrySendError},
};

use azul_appkit::data::app_key;
use serde::{Deserialize, Serialize};

use crate::{model::VoiceClip, progress_store::root_hash, ABOUT};

/// The first word of the file: its format and version.
const MAGIC: &str = "azreview-clip/1";
/// The end of the file's name.
pub const SUFFIX: &str = ".part";
/// How many packets may wait for the disk; more means that the disk does not keep up, and the file ends there.
const MAX_WAITING: usize = 512;
/// How much sound is written between two calls that make the system put it on the disk, samples (about two seconds).
const SYNC_EVERY: usize = 96_000;
/// The most samples taken back from a file: three hours at 48 kHz.
pub const MAX_SAMPLES: usize = 48_000 * 60 * 180;
/// The longest first line, bytes.
const MAX_HEAD: usize = 16 * 1024;
/// How far two samples may be apart and still be the same sound: one step of 16 bits each way, and the rounding of each.
const SAME: f32 = 2.5 / 32_768.0;

/// The first line of the file.
#[derive(Debug, Serialize, Deserialize)]
struct Head {
    format: String,
    root: String,
    file: String,
    rate: u32,
}

/// The folder (as a key with a `/` at its end) of the clips of `file` of the folder `root`.
#[must_use]
pub fn folder_of(root: &Path, file: &str) -> String {
    format!("{}/", app_key(ABOUT.app_folder, &format!("clips/{}", root_hash(&format!("{}\n{file}", root.display())))))
}

/// The file of the clip that is being recorded.
pub struct ClipPart {
    key: String,
    to_disk: Option<SyncSender<Vec<f32>>>,
}

impl ClipPart {
    /// Begins the file of a clip on `file` of `root`, `now_ms` after 1970. `None`: there is no folder to keep it in, or it cannot be made (the
    /// clip is recorded all the same).
    #[must_use]
    pub fn begin(data_root: &Path, root: &Path, file: &str, rate: u32, now_ms: u64) -> Option<Self> {
        if data_root.as_os_str().is_empty() {
            return None;
        }
        let key = format!("{}{now_ms}{SUFFIX}", folder_of(root, file));
        let path = data_root.join(&key);
        let head = Head { format: MAGIC.to_string(), root: root.to_string_lossy().into_owned(), file: file.to_string(), rate };
        let mut line = serde_json::to_string(&head).ok()?;
        line.push('\n');
        let (to_disk, packets) = sync_channel::<Vec<f32>>(MAX_WAITING);
        let started = std::thread::Builder::new().name("voice clip".to_string()).spawn(move || {
            if let Err(why) = write_packets(&path, line.as_bytes(), &packets) {
                eprintln!("[AzReview] the voice clip is only in memory: {why}");
            }
        });
        started.ok().map(|_running| Self { key, to_disk: Some(to_disk) })
    }

    /// The key of the file in the data folder.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The samples of a packet go to the file.
    pub fn push(&mut self, samples: &[f32]) {
        let Some(to_disk) = &self.to_disk else {
            return;
        };
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = to_disk.try_send(samples.to_vec()) {
            // a gap would shift what comes after it: what is on the disk stays, the rest is in memory as before
            self.to_disk = None;
        }
    }
}

fn write_packets(path: &Path, head: &[u8], packets: &std::sync::mpsc::Receiver<Vec<f32>>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        azul_storage::durable::create_private_dirs(dir)?;
    }
    let mut out = BufWriter::new(open_new(path)?);
    out.write_all(head)?;
    let mut since = 0;
    while let Ok(packet) = packets.recv() {
        for sample in &packet {
            out.write_all(&to_i16(*sample).to_le_bytes())?;
        }
        out.flush()?;
        since += packet.len();
        if since >= SYNC_EVERY {
            since = 0;
            out.get_ref().sync_data()?;
        }
    }
    out.flush()?;
    out.get_ref().sync_data()
}

#[cfg(unix)]
fn open_new(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(not(unix))]
fn open_new(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)
}

#[allow(clippy::cast_possible_truncation)]
fn to_i16(sample: f32) -> i16 {
    // (a sample that is no number becomes silence: `as` makes a NaN 0)
    (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16
}

/// The clip in the bytes of a file, when they are the clip of `file` of `root`; `None` for anything else.
#[must_use]
pub fn read(bytes: &[u8], root: &Path, file: &str) -> Option<VoiceClip> {
    let end = bytes.iter().take(MAX_HEAD).position(|b| *b == b'\n')?;
    let head: Head = serde_json::from_slice(&bytes[..end]).ok()?;
    if head.format != MAGIC || head.file != file || Path::new(&head.root) != root || head.rate == 0 || head.rate > 384_000 {
        return None;
    }
    let samples = bytes[end + 1..].chunks_exact(2).take(MAX_SAMPLES).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_767.0).collect();
    Some(VoiceClip { samples, sample_rate: head.rate, stroke_ids: Vec::new() })
}

/// Whether `clip` holds everything `part` does: the same sound from the beginning on, as long or longer.
#[must_use]
pub fn holds(clip: &VoiceClip, part: &VoiceClip) -> bool {
    clip.sample_rate == part.sample_rate && clip.samples.len() >= part.samples.len() && clip.samples.iter().zip(&part.samples).all(|(a, b)| (a - b).abs() <= SAME)
}

/// What the files of an open file's folder come to: the clips an earlier run did not get into the archive (`clips` are the ones it has),
/// and the files that have nothing more to tell. `ours` are the files of this run, which are left alone.
#[must_use]
#[allow(clippy::type_complexity)]
pub fn left_over(files: Vec<(String, Vec<u8>)>, root: &Path, file: &str, clips: &[VoiceClip], ours: &[String]) -> (Vec<(String, VoiceClip)>, Vec<String>) {
    let (mut back, mut done) = (Vec::new(), Vec::new());
    for (key, bytes) in files {
        if ours.contains(&key) {
            continue;
        }
        let Some(part) = read(&bytes, root, file) else {
            continue; // no clip of ours: it stays
        };
        if part.samples.is_empty() || clips.iter().any(|clip| holds(clip, &part)) {
            done.push(key);
        } else {
            back.push((key, part));
        }
    }
    (back, done)
}

#[cfg(test)]
#[path = "clip_part_test.rs"]
mod clip_part_test;

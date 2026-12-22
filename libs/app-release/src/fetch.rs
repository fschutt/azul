//! The download: the list whole, a file in parts that go on where they stopped, each from the first source that has the right one.
//!
//! A source that cannot be reached, sends something else or lies is passed over for the next one. What a part of a file must look like
//! is known before the first byte, because the size is in the signed list: not a byte more is written. Whether it is the file is decided
//! by its SHA-384 at the end. A part file is named after that hash, so another version never goes on where this one stopped.
//!
//! Blocking. Call it from a worker thread.

use std::{
    fs::OpenOptions,
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use azul_storage::{ByteRange, CallLimits, HttpCall, HttpReply, Method, Transport};

use crate::{
    bundle,
    files::sha384_of_file,
    list::ReleaseFile,
    marks::knows_no_locks,
    refusal::{refuse, Refusal, Why},
    text,
};

/// The bytes of one request.
pub const PART: u64 = 4 * 1024 * 1024;

/// How often one part is tried at one source, and the pause before the second try. It doubles.
const TRIES: u32 = 3;
const PAUSE: Duration = Duration::from_secs(1);

/// A file from a server that does not know `Range` comes in one piece and is held in memory. Up to this size.
const WHOLE_MAX: u64 = 256 * 1024 * 1024;

/// What the download works with.
pub struct Fetcher<'a> {
    transport: &'a dyn Transport,
    pause: Duration,
}

/// What came for one part.
enum Answer {
    Part(Vec<u8>),
    /// The whole file, from a server that does not know `Range`.
    Whole(Vec<u8>),
    /// A bad moment: again.
    Again(String),
    /// This source does not have the file.
    No(String),
}

impl<'a> Fetcher<'a> {
    /// A fetcher over `transport`.
    #[must_use]
    pub fn new(transport: &'a dyn Transport) -> Fetcher<'a> {
        Fetcher {
            transport,
            pause: PAUSE,
        }
    }

    /// The same without pauses between tries.
    #[cfg(test)]
    pub(crate) fn without_pauses(mut self) -> Fetcher<'a> {
        self.pause = Duration::ZERO;
        self
    }

    /// The bytes at `url`: the list of a channel, at most [`bundle::FILE_MAX`].
    ///
    /// # Errors
    ///
    /// [`Why::Offline`].
    pub fn list(&self, url: &str) -> Result<Vec<u8>, Refusal> {
        let call = get(url, Vec::new(), CallLimits::object(bundle::FILE_MAX));
        match self.transport.send(&call) {
            Ok(reply) if reply.status == 200 && reply.body.len() as u64 <= bundle::FILE_MAX => {
                Ok(reply.body)
            }
            Ok(reply) if reply.status == 200 => refuse(
                Why::Unreadable,
                format!("{url} is larger than {} bytes", bundle::FILE_MAX),
            ),
            Ok(reply) => refuse(Why::Offline, format!("{url} answered {}", reply.status)),
            Err(why) => refuse(Why::Offline, format!("{url}: {why}")),
        }
    }

    /// Fetches `file` into `folder` from the first of `urls` that has it, and gives its path. A file of an earlier call is taken as it is
    /// when its hash is right.
    ///
    /// # Errors
    ///
    /// [`Why::Damaged`] when a source had another file, else [`Why::Offline`]; the errors of the disk.
    pub fn file(
        &self,
        file: &ReleaseFile,
        urls: &[String],
        folder: &Path,
    ) -> Result<PathBuf, Refusal> {
        azul_storage::durable::create_private_dirs(folder)
            .map_err(|e| Refusal::disk(folder, &e, Why::NotWritable))?;
        let digits = text::hex(&file.sha384);
        // The app and AzWorkspace both fetch: the second one waits, and then takes the file of the first.
        let _lock = waited_lock(&folder.join("download.lock"))?;
        let whole = folder.join(format!("{}.file", &digits[..32]));
        if whole.is_file() {
            if is_the_file(&whole, file) {
                return Ok(whole);
            }
            remove(&whole)?;
        }
        let part = folder.join(format!("{}.part", &digits[..32]));
        let mut refusal = Refusal::new(Why::Offline, format!("{} has no source", file.name));
        for url in urls {
            // What is there already may come from another source, which may have lied: then this one is asked for all of it.
            let begun = std::fs::metadata(&part).is_ok_and(|m| m.len() > 0);
            let came = match self.checked(file, url, &part) {
                Err(e) if begun && e.why == Why::Damaged => self.checked(file, url, &part),
                came => came,
            };
            match came {
                Ok(()) => {
                    std::fs::rename(&part, &whole)
                        .map_err(|e| Refusal::disk(&whole, &e, Why::NotWritable))?;
                    return Ok(whole);
                }
                // The disk has the same trouble with the next source.
                Err(e) if matches!(e.why, Why::DiskFull | Why::NotWritable | Why::InUse) => {
                    return Err(e)
                }
                // A wrong file says more than a source that is away.
                Err(e) if refusal.why == Why::Offline => refusal = e,
                Err(_) => {}
            }
        }
        Err(refusal)
    }

    /// [`Self::fetch_at`], and the hash of what came. A wrong file does not stay.
    fn checked(&self, file: &ReleaseFile, url: &str, part: &Path) -> Result<(), Refusal> {
        self.fetch_at(file, url, part)?;
        if is_the_file(part, file) {
            return Ok(());
        }
        remove(part)?;
        refuse(
            Why::Damaged,
            format!("{url} is not the file that the list names"),
        )
    }

    /// Writes the file at `url` to `part`, from where `part` ends.
    fn fetch_at(&self, file: &ReleaseFile, url: &str, part: &Path) -> Result<(), Refusal> {
        let disk = |e: std::io::Error| Refusal::disk(part, &e, Why::NotWritable);
        let mut have = std::fs::metadata(part).map_or(0, |m| m.len());
        if have > file.size {
            remove(part)?;
            have = 0;
        }
        let mut out = OpenOptions::new()
            .create(true)
            .append(true)
            .open(part)
            .map_err(disk)?;
        while have < file.size {
            let last = (have + PART).min(file.size) - 1;
            match self.part(file, url, have, last)? {
                Answer::Part(bytes) => {
                    out.write_all(&bytes).map_err(disk)?;
                    have += bytes.len() as u64;
                }
                Answer::Whole(bytes) => {
                    out.set_len(0).map_err(disk)?;
                    out.write_all(&bytes).map_err(disk)?;
                    have = file.size;
                }
                Answer::Again(why) | Answer::No(why) => return refuse(Why::Offline, why),
            }
        }
        out.sync_all().map_err(disk)
    }

    /// The bytes `have` to `last`, tried a few times.
    fn part(&self, file: &ReleaseFile, url: &str, have: u64, last: u64) -> Result<Answer, Refusal> {
        let range = ByteRange::new(have, Some(last));
        let mut pause = self.pause;
        let mut said = String::new();
        for attempt in 1..=TRIES {
            let call = get(
                url,
                vec![("Range".to_string(), range.header_value())],
                CallLimits::range(range),
            );
            match judge(self.transport.send(&call), url, have, last, file.size) {
                Answer::Again(why) => said = why,
                Answer::No(why) => {
                    said = why;
                    break;
                }
                answer => return Ok(answer),
            }
            if attempt < TRIES {
                std::thread::sleep(pause);
                pause *= 2;
            }
        }
        // A server that does not know `Range` sends more than the call lets in, which looks like any other failure. Asked once for the
        // whole file it says so.
        if have == 0 && file.size <= WHOLE_MAX {
            if let Ok(reply) =
                self.transport
                    .send(&get(url, Vec::new(), CallLimits::object(file.size)))
            {
                if reply.status == 200 && reply.body.len() as u64 == file.size {
                    return Ok(Answer::Whole(reply.body));
                }
            }
        }
        Ok(Answer::No(said))
    }
}

/// The lock `path`, once whoever has it is done. The system lets go of the one of a process that ended.
fn waited_lock(path: &Path) -> Result<std::fs::File, Refusal> {
    let disk = |e: std::io::Error| Refusal::disk(path, &e, Why::NotWritable);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(disk)?;
    match file.lock() {
        Err(e) if !knows_no_locks(&e) => Err(disk(e)),
        _ => Ok(file),
    }
}

fn get(url: &str, headers: Vec<(String, String)>, limits: CallLimits) -> HttpCall {
    HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers,
        body: Vec::new(),
        content_type: String::new(),
        limits,
    }
}

fn judge(reply: Result<HttpReply, String>, url: &str, have: u64, last: u64, size: u64) -> Answer {
    let reply = match reply {
        Ok(reply) => reply,
        Err(why) => return Answer::Again(format!("{url}: {why}")),
    };
    let length = reply.body.len() as u64;
    match reply.status {
        206 => {
            let named = reply.header("content-range").and_then(content_range);
            match named {
                Some((start, end, total))
                    if start == have
                        // a source that sends a byte at a time would keep the download busy for days
                        && end == last
                        && length == end - start + 1
                        && total.is_none_or(|t| t == size) =>
                {
                    Answer::Part(reply.body)
                }
                _ => Answer::No(format!(
                    "{url} sent another part than the one that was asked for"
                )),
            }
        }
        200 if length == size => Answer::Whole(reply.body),
        200 => Answer::No(format!("{url} has {length} bytes, the list says {size}")),
        429 | 500..=599 => Answer::Again(format!("{url} answered {}", reply.status)),
        status => Answer::No(format!("{url} answered {status}")),
    }
}

/// `bytes S-E/TOTAL`; the total is `None` for a `*`.
fn content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let (span, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = span.trim().split_once('-')?;
    let (start, end) = (text::number(start)?, text::number(end)?);
    let total = match total.trim() {
        "*" => None,
        total => Some(text::number(total)?),
    };
    (start <= end).then_some((start, end, total))
}

/// Whether the file `path` is the one that `file` names.
#[must_use]
pub fn is_the_file(path: &Path, file: &ReleaseFile) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == file.size)
        && sha384_of_file(path).is_ok_and(|(hash, _)| hash == file.sha384)
}

fn remove(path: &Path) -> Result<(), Refusal> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(Refusal::disk(path, &e, Why::NotWritable))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;

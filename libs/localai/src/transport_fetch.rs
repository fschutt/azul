//! The real download: a model file read in windows with `Range` requests, through azlin-storage's [`Transport`].
//!
//! In an app the transport is `AzulTransport::foreign(..)`, azul's HTTP client with its pool, its redirects (a Hugging Face file
//! is served from another host) and its trust roots. The windows are written to the partial file one after the other, so a
//! download that was stopped, or that died with the process, goes on from the length of the file.
//!
//! What is checked, window by window: a `206` must name the bytes that were asked for in its `Content-Range`, the whole size it
//! names must be the catalog's, and not a byte more than the catalog's size is ever written. A server that sends the whole file
//! for a range request is believed only when the file is small enough to be the answer; otherwise the download is refused.
//! What came is not trusted yet: the store checks the SHA-384 pin after the last window.
//!
//! Call it from a worker thread. `AzulTransport::send` refuses the UI thread.

use std::{
    fs::OpenOptions,
    io::Write,
    path::Path,
    time::Duration,
};

use azul_storage::{ByteRange, CallLimits, HttpCall, HttpReply, Method, Transport};

use crate::{
    catalog::FileSpec,
    fetch::{Fetch, FetchError},
};

/// The bytes one request asks for.
pub const WINDOW: u64 = 4 * 1024 * 1024;
/// Tries of one window before the download stops (the partial file stays).
pub const TRIES: u32 = 3;
/// The first pause between two tries; it doubles.
pub const FIRST_PAUSE_MS: u64 = 1_000;
/// A file the size of which a plain `200` answer may be taken for: the server ignored `Range` and sent the file.
pub const WHOLE_ANSWER_MAX: u64 = 4 * 1024 * 1024;

/// Reads a model file through `transport`.
pub struct TransportFetch<'a> {
    pub transport: &'a dyn Transport,
    /// The bytes of one request ([`WINDOW`]).
    pub window: u64,
    /// The first pause between tries in milliseconds ([`FIRST_PAUSE_MS`]); a test sets 0.
    pub first_pause_ms: u64,
}

impl<'a> TransportFetch<'a> {
    #[must_use]
    pub fn new(transport: &'a dyn Transport) -> Self {
        Self { transport, window: WINDOW, first_pause_ms: FIRST_PAUSE_MS }
    }
}

/// `bytes S-E/TOTAL` of a `Content-Range` header: `(S, E, TOTAL)`. `TOTAL` is `None` for a `*`.
fn content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (start, end) = span.trim().split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        n => Some(n.parse().ok()?),
    };
    Some((start.trim().parse().ok()?, end.trim().parse().ok()?, total))
}

/// What one window's answer means.
enum Window {
    /// These bytes go at the end of the file.
    Bytes(Vec<u8>),
    /// The whole file came (a server that does not know `Range`).
    Whole(Vec<u8>),
    /// Try again: the server or the wire had a bad moment.
    Retry(String),
    /// Stop for good: the server refuses, or what it says does not fit the catalog.
    Refuse(String),
}

fn judge(reply: Result<HttpReply, String>, have: u64, asked: u64, file: &FileSpec) -> Window {
    let reply = match reply {
        Ok(r) => r,
        Err(why) => return Window::Retry(why),
    };
    match reply.status {
        206 => {
            let Some((start, end, total)) = reply.header("content-range").and_then(content_range) else {
                return Window::Refuse("the answer to a range request has no usable Content-Range".to_string());
            };
            if start != have {
                return Window::Refuse(format!("the server sent the bytes from {start}, not from {have}"));
            }
            if total.is_some_and(|t| t != file.bytes) {
                return Window::Refuse(format!("the server says the file has {} bytes, the catalog says {}", total.unwrap_or(0), file.bytes));
            }
            let len = reply.body.len() as u64;
            if len == 0 || len != end - start + 1 || len > asked {
                return Window::Refuse(format!("the answer has {len} bytes, its Content-Range names {start}-{end} and {asked} were asked for"));
            }
            if have + len > file.bytes {
                return Window::Refuse("the server sent more than the file has".to_string());
            }
            Window::Bytes(reply.body)
        }
        200 => {
            if reply.body.len() as u64 == file.bytes && file.bytes <= WHOLE_ANSWER_MAX {
                Window::Whole(reply.body)
            } else {
                Window::Refuse("the server does not take range requests".to_string())
            }
        }
        429 | 500..=599 => Window::Retry(format!("the server answered {}", reply.status)),
        status => Window::Refuse(format!("the server answered {status}")),
    }
}

impl Fetch for TransportFetch<'_> {
    fn fetch(&self, file: &FileSpec, partial: &Path, progress: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), FetchError> {
        let disk = |e: std::io::Error| FetchError::Failed(format!("the disk: {e}"));
        if let Some(dir) = partial.parent() {
            std::fs::create_dir_all(dir).map_err(disk)?;
        }
        let mut have = std::fs::metadata(partial).map_or(0, |m| m.len());
        // A partial file longer than the file is not a start: begin again.
        let mut out = if have > file.bytes {
            have = 0;
            OpenOptions::new().create(true).write(true).truncate(true).open(partial).map_err(disk)?
        } else {
            OpenOptions::new().create(true).append(true).open(partial).map_err(disk)?
        };
        progress(have);
        let window = self.window.max(1);
        while have < file.bytes {
            let last = (have + window).min(file.bytes) - 1;
            let asked = last - have + 1;
            let mut pause = self.first_pause_ms;
            let mut tries = 0;
            let answer = loop {
                if cancel() {
                    return Err(FetchError::Cancelled);
                }
                let call = HttpCall {
                    method: Method::Get,
                    url: file.url.to_string(),
                    headers: vec![("Range".to_string(), ByteRange::new(have, Some(last)).header_value())],
                    body: Vec::new(),
                    content_type: String::new(),
                    limits: CallLimits::range(ByteRange::new(have, Some(last))),
                };
                match judge(self.transport.send(&call), have, asked, file) {
                    Window::Retry(why) => {
                        tries += 1;
                        if tries >= TRIES {
                            return Err(FetchError::Failed(why));
                        }
                        if pause > 0 {
                            std::thread::sleep(Duration::from_millis(pause));
                            pause = pause.saturating_mul(2);
                        }
                    }
                    other => break other,
                }
            };
            match answer {
                Window::Bytes(bytes) => {
                    out.write_all(&bytes).map_err(disk)?;
                    have += bytes.len() as u64;
                }
                Window::Whole(bytes) => {
                    // The file is the answer: replace what was there.
                    drop(out);
                    std::fs::write(partial, &bytes).map_err(disk)?;
                    progress(file.bytes);
                    return Ok(());
                }
                Window::Refuse(why) => {
                    drop(out);
                    // A refused download leaves no partial file.
                    drop(std::fs::remove_file(partial));
                    return Err(FetchError::Refused(why));
                }
                Window::Retry(_) => unreachable!("a retry is handled in the loop"),
            }
            progress(have);
        }
        out.flush().map_err(disk)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "transport_fetch_test.rs"]
mod transport_fetch_test;

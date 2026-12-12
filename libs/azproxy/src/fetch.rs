//! Asking a public link for its file. This is the endpoint the proxy relies on; the simulator in `link_sim.rs` is
//! written from the same lines, and `README.md` says where it differs from what the storage server will do.
//!
//! **The request.** `GET <origin>/l/<id>` with no credentials and no cookie. Headers: `Range: bytes=a-b` (4 MiB
//! at most), `Accept-Encoding: identity`, `User-Agent: azproxy/<version>`, and one of `If-None-Match: <etag>` (the
//! first request, when an ETag is known) or `If-Match: <etag>` (every later range of the same file).
//!
//! **The answers it takes.**
//!
//! | status | meaning |
//! |---|---|
//! | `304` | nothing changed since the ETag |
//! | `206` | a range; `Content-Range: bytes a-b/total` and a strong `ETag` |
//! | `200` | the whole file, when it is at most one range long (a server that ignores `Range`) |
//! | `412` | `If-Match` failed: the file changed while it was read, so nothing is taken and the next look starts again |
//! | `404`, `410` | the link is gone, revoked or paused: the live page keeps answering and the status says so |
//! | `401`, `403` | the link is not public, or not for this reader yet, or over a plan limit: a failure that says what the server said |
//! | `429`, `5xx` | try later (the wait doubles up to `backoff-seconds`) |
//! | `3xx` | refused: a redirect is never followed |
//!
//! The body of a 401, 403, 404 or 410 is read as words, at most [`SERVER_TEXT_MAX`] bytes, control characters made into
//! spaces, and shown in the failure and in `azproxy status`. It is only shown: the proxy never acts on what a server
//! writes there, because a 403 can mean a link that is not public, a link that is not for this reader yet, or a plan
//! limit, and the status code alone does not say which.
//!
//! The ETag must be strong (no `W/`) and at most 256 bytes of printable ASCII. A file of more than `container-bytes`
//! is refused after the first answer, with the setting that raises it. The body is never kept in memory beyond one
//! range; it is written to `incoming/download.part`.

use std::{fs, io::Write, path::Path};

use azdrive_cli::tools::exit::{self, Failure};
use azul_storage::{CallLimits, HttpCall, HttpReply, Method, Transport};

use crate::{limits::Limits, link::PublicLink};

/// The size of one ranged read.
pub const CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// The longest ETag the proxy keeps and sends back.
pub const ETAG_MAX: usize = 256;

/// The most bytes of the body of a refusing answer that are kept to be shown.
pub const SERVER_TEXT_MAX: usize = 200;

/// What a server wrote in the body of an answer, as one short line to show: at most [`SERVER_TEXT_MAX`] bytes, a control
/// character is a space, spaces in a row are one. Empty when the body holds no words.
#[must_use]
pub fn server_text(reply: &HttpReply) -> String {
    let text = String::from_utf8_lossy(&reply.body[..reply.body.len().min(4 * SERVER_TEXT_MAX)]).into_owned();
    let words: Vec<&str> = text.split(|c: char| c.is_control() || c.is_whitespace()).filter(|word| !word.is_empty()).collect();
    let mut line = String::new();
    for word in words {
        if line.len() + word.len() + 1 > SERVER_TEXT_MAX {
            break;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

fn said(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!(" The server says: \"{text}\".")
    }
}

/// What one fetch found.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    /// The server says the file is the one with the ETag that was sent.
    NotModified,
    /// The file is at `incoming/download.part`.
    Downloaded { etag: String, size: u64 },
    /// The file is bigger than `container-bytes`; nothing was written.
    TooBig { etag: String, size: u64 },
    /// The file changed while it was read.
    Changed,
    /// The link answered 404 or 410, with these words in the body (they may be empty).
    Gone(u16, String),
}

enum Condition<'a> {
    None,
    IfNoneMatch(&'a str),
    IfMatch(&'a str),
}

/// A link and the way to ask it.
pub struct LinkFetch<'a> {
    pub transport: &'a dyn Transport,
    pub link: &'a PublicLink,
    pub limits: &'a Limits,
}

fn fail(code: &str, exit_code: i32, message: String) -> Failure {
    Failure::new(exit_code, code, message)
}

/// `bytes a-b/total` as three numbers.
fn content_range(text: &str) -> Option<(u64, u64, u64)> {
    let rest = text.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.trim().parse().ok()?, last.trim().parse().ok()?, total.trim().parse().ok()?))
}

fn strong_etag(reply: &HttpReply) -> Result<String, Failure> {
    let etag = reply.header("etag").ok_or_else(|| fail("link-etag", exit::FAILED, "the link server sent no ETag: the proxy needs one to ask for changes cheaply".to_string()))?;
    let etag = etag.trim();
    if etag.starts_with("W/") {
        return Err(fail("link-etag", exit::FAILED, "the link server sent a weak ETag: the proxy needs a strong one to read a file in ranges".to_string()));
    }
    if etag.is_empty() || etag.len() > ETAG_MAX || !etag.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err(fail("link-etag", exit::FAILED, format!("the ETag of the link server is empty, over {ETAG_MAX} bytes or has a character that is not printable ASCII")));
    }
    Ok(etag.to_string())
}

impl LinkFetch<'_> {
    fn call(&self, first: u64, last: u64, condition: &Condition<'_>) -> Result<HttpReply, Failure> {
        let mut headers = vec![
            ("Range".to_string(), format!("bytes={first}-{last}")),
            ("Accept-Encoding".to_string(), "identity".to_string()),
            ("Accept".to_string(), "application/octet-stream".to_string()),
            ("User-Agent".to_string(), format!("azproxy/{}", env!("CARGO_PKG_VERSION"))),
        ];
        match condition {
            Condition::None => {}
            Condition::IfNoneMatch(etag) => headers.push(("If-None-Match".to_string(), (*etag).to_string())),
            Condition::IfMatch(etag) => headers.push(("If-Match".to_string(), (*etag).to_string())),
        }
        let call = HttpCall { method: Method::Get, url: self.link.endpoint(), headers, body: Vec::new(), content_type: String::new(), limits: CallLimits::object(CHUNK_BYTES) };
        self.transport.send(&call).map_err(|why| fail("link-unreachable", exit::TRY_LATER, format!("{} cannot be reached: {why}", self.link.host())))
    }

    /// The failure a status that ends the fetch stands for; `None` for the statuses the caller reads.
    fn refusal(&self, reply: &HttpReply) -> Option<Failure> {
        let host = self.link.host();
        let status = reply.status;
        match status {
            200 | 206 | 304 | 404 | 410 | 412 => None,
            401 | 403 => Some(fail("link-denied", exit::DENIED, format!("{host} answered {status}: the link is not public, or not for this reader. A link for azproxy is a link that anyone with the address may read.{}", said(&server_text(reply))))),
            300..=399 => Some(fail("link-redirect", exit::REFUSED, format!("{host} answered {status}, a redirect: redirects are never followed. Use the address the server redirects to"))),
            429 | 500..=599 => Some(fail("link-busy", exit::TRY_LATER, format!("{host} answered {status}: try later"))),
            other => Some(fail("link-status", exit::FAILED, format!("{host} answered {other}, which the proxy does not know what to do with"))),
        }
    }

    /// Asks the link; writes the file to `part` when there is a new one.
    ///
    /// # Errors
    ///
    /// A failure (75) when the link cannot be reached or says to try later, (77) when it is not public, (2) for a
    /// redirect, (1) for an answer that breaks the rules above, (74) when the disk fails.
    pub fn fetch(&self, known: Option<&str>, part: &Path) -> Result<Fetched, Failure> {
        let condition = known.map_or(Condition::None, Condition::IfNoneMatch);
        let first = self.call(0, CHUNK_BYTES - 1, &condition)?;
        if let Some(failure) = self.refusal(&first) {
            return Err(failure);
        }
        match first.status {
            304 if known.is_some() => return Ok(Fetched::NotModified),
            304 => return Err(fail("link-status", exit::FAILED, "the link server answered 304 to a request that had no ETag".to_string())),
            404 | 410 => return Ok(Fetched::Gone(first.status, server_text(&first))),
            412 => return Err(fail("link-status", exit::FAILED, "the link server answered 412 to a request that had no If-Match".to_string())),
            _ => {}
        }
        let etag = strong_etag(&first)?;
        let total = if first.status == 206 {
            let (start, last, total) = first.header("content-range").and_then(content_range).ok_or_else(|| fail("link-range", exit::FAILED, "the link server answered 206 with no usable Content-Range".to_string()))?;
            if start != 0 || last + 1 != first.body.len() as u64 || last >= total {
                return Err(fail("link-range", exit::FAILED, format!("the link server answered the range 0-{} with bytes {start}-{last} of {total} and {} bytes", CHUNK_BYTES - 1, first.body.len())));
            }
            total
        } else {
            first.body.len() as u64
        };
        if total > self.limits.sdt.container_bytes {
            return Ok(Fetched::TooBig { etag, size: total });
        }
        let write = |file: &mut fs::File, bytes: &[u8]| file.write_all(bytes).map_err(|error| Failure::io(&part.display().to_string(), &error));
        let mut file = fs::File::create(part).map_err(|error| Failure::io(&part.display().to_string(), &error))?;
        write(&mut file, &first.body)?;
        let mut have = first.body.len() as u64;
        while have < total {
            let last = (have + CHUNK_BYTES).min(total) - 1;
            let reply = self.call(have, last, &Condition::IfMatch(&etag))?;
            if let Some(failure) = self.refusal(&reply) {
                return Err(failure);
            }
            match reply.status {
                412 | 404 | 410 | 304 => return Ok(Fetched::Changed),
                206 => {}
                other => return Err(fail("link-range", exit::FAILED, format!("the link server answered {other} to a range of a file it had answered in ranges"))),
            }
            let wanted = last - have + 1;
            let range = reply.header("content-range").and_then(content_range);
            if range != Some((have, last, total)) || reply.body.len() as u64 != wanted {
                return Err(fail("link-range", exit::INTEGRITY, format!("the link server answered the range {have}-{last} of {total} with {range:?} and {} bytes", reply.body.len())));
            }
            if reply.header("etag").map(str::trim) != Some(etag.as_str()) {
                return Ok(Fetched::Changed);
            }
            write(&mut file, &reply.body)?;
            have = last + 1;
        }
        file.sync_all().map_err(|error| Failure::io(&part.display().to_string(), &error))?;
        Ok(Fetched::Downloaded { etag, size: total })
    }
}

#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;

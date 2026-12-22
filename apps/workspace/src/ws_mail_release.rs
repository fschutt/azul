//! The signed list of the approved version of the mail server (`azworkspace_core::stalwart_approved`): fetched together with the
//! question for new versions, checked with the release key of this build, and kept in the folder of the workspace.
//!
//! The list comes from the same place as the programs of azproxy, under its own name: `<source>/stalwart/manifest` and
//! `manifest.sig`. It counts only with a good signature, also when it is read from the disk again, and never when its serial is lower
//! than the one that was seen. Without a list (offline, a build without a release key, a list that is refused) the app goes on with
//! the version it was built with, and says nothing.

use std::{path::Path, time::Duration};

use azproxy::server_program::{check_signature, release_keys, DEFAULT_SOURCE, RELEASE_KEY, SIGNATURE_MAX};
use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
use azworkspace_core::stalwart_approved::{Approved, MAX_BYTES};

/// The files the list is kept in, in the folder of the workspace.
const LIST_FILE: &str = "mail-server.list";
const SIGNATURE_FILE: &str = "mail-server.list.sig";

/// The list `text` with the signature `signature`, when both are good.
fn checked(release_key: Option<&str>, text: &[u8], signature: &[u8], now: i64) -> Option<Approved> {
    let keys = release_keys(release_key).ok()?;
    check_signature(&keys, text, signature).ok()?;
    Approved::parse(std::str::from_utf8(text).ok()?, now).ok()
}

fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    if std::fs::metadata(path).ok()?.len() > max {
        return None;
    }
    std::fs::read(path).ok()
}

fn load_with(release_key: Option<&str>, dir: &Path, now: i64) -> Option<Approved> {
    let text = read_capped(&dir.join(LIST_FILE), MAX_BYTES as u64)?;
    let signature = read_capped(&dir.join(SIGNATURE_FILE), SIGNATURE_MAX)?;
    checked(release_key, &text, &signature, now)
}

/// The list an earlier run kept in `dir`.
pub(crate) fn load(dir: &Path, now: i64) -> Option<Approved> {
    load_with(RELEASE_KEY, dir, now)
}

fn get(http: &dyn Transport, url: String, max: u64) -> Option<Vec<u8>> {
    let call = HttpCall {
        method: Method::Get,
        url,
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(15)), answer: ExpectedBody::Stream { max } },
    };
    let reply = http.send(&call).ok()?;
    (reply.status == 200 && reply.body.len() as u64 <= max).then_some(reply.body)
}

/// The addresses of the list and of its signature. They are Azlin's own: the transport for other hosts refuses them.
fn addresses() -> [String; 2] {
    ["manifest", "manifest.sig"].map(|name| format!("{DEFAULT_SOURCE}/stalwart/{name}"))
}

fn fetch_with(release_key: Option<&str>, http: &dyn Transport, dir: &Path, seen: u64, now: i64) -> Option<Approved> {
    // a build without the key can check nothing: it asks for nothing
    release_keys(release_key).ok()?;
    let [list, sig] = addresses();
    let text = get(http, list, MAX_BYTES as u64)?;
    let signature = get(http, sig, SIGNATURE_MAX)?;
    let list = checked(release_key, &text, &signature, now).filter(|list| list.serial >= seen)?;
    if list.serial > seen {
        // a pair that is half written does not verify and is no list: the next run fetches it again
        let _kept = azul_appkit::update::write_bytes(&dir.join(LIST_FILE), &text).and_then(|()| azul_appkit::update::write_bytes(&dir.join(SIGNATURE_FILE), &signature));
    }
    Some(list)
}

/// Asks for the list and keeps a newer one in `dir`. `seen`: the serial of the list in use (0: none). Blocking.
pub(crate) fn fetch(http: &dyn Transport, dir: &Path, seen: u64, now: i64) -> Option<Approved> {
    fetch_with(RELEASE_KEY, http, dir, seen, now)
}

#[cfg(test)]
#[path = "ws_mail_release_test.rs"]
mod ws_mail_release_test;

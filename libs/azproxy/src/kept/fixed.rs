//! The files that are always in memory, ready to send: the PHP runtime for the browser, the service worker, the archive of the site's PHP, and
//! the small files that the pages of the site load. They are outside the limits of the pages, nothing throws them out while their version is
//! shown, and the ones of the version before stay for the pages that a visitor has open.
//!
//! A runtime that several sites use is one piece of memory: [`Pins`] knows the bodies of the whole proxy by the digest of their content.
//!
//! A site without an app gets its files here too, as far as the memory of the site holds them ([`crate::memory`]): then nothing is held twice
//! and nothing is held longer.

use std::{
    collections::{BTreeSet, HashMap},
    io::Read,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use azlin_sdt::hashed::is_page;
use azul_crypto::compat::sha256;

use super::{
    ask::Class,
    copy::{Copy, Kind, Made, Parts, Varies},
    marks::Reads,
    table::Files,
};
use crate::{
    edge::{IMMUTABLE, REVALIDATE},
    site::{Encoding, Route, Site, SiteFile},
    webclient::is_runtime,
};

/// The most bytes of one version that stay in memory whatever happens; past them the files are answered as every other file.
const MOST_BYTES: usize = 128 * 1024 * 1024;
/// A file that a page loads is held up to this size, and the ones of a version up to this many bytes and files.
const LOADED_FILE_BYTES: u64 = 256 * 1024;
const LOADED_BYTES: usize = 16 * 1024 * 1024;
pub const MOST_LOADED: usize = 1_024;
/// The most files of a site without an app that are made ready to send.
const MOST_FILES: usize = 20_000;

/// The bodies of the whole proxy that several sites may share, by the digest of their content.
#[derive(Debug, Default)]
pub struct Pins {
    bodies: Mutex<HashMap<[u8; 32], Weak<[u8]>>>,
}

impl Pins {
    /// The body with these bytes: the one that is in memory already, or this one.
    #[must_use]
    pub fn one(&self, bytes: Arc<[u8]>) -> Arc<[u8]> {
        let digest = sha256(&bytes);
        let mut bodies = self.bodies.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(there) = bodies.get(&digest).and_then(Weak::upgrade) {
            return there;
        }
        bodies.retain(|_, body| body.strong_count() > 0);
        bodies.insert(digest, Arc::downgrade(&bytes));
        bytes
    }

    /// How many bodies are held, and their bytes.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let bodies = self.bodies.lock().unwrap_or_else(PoisonError::into_inner);
        bodies.values().filter_map(Weak::upgrade).fold((0, 0), |(count, bytes), body| (count + 1, bytes + body.len()))
    }
}

/// Whether a file of the version before is still given: the name says what is in it (the digest of the content stands in it), and the live
/// version knows nothing of the path, or has only its page to say there (the page of an app that takes every address). A page that a visitor has
/// open asks for such files. Everything else is what the live version says.
#[must_use]
pub fn outlives(live: &Site, address: &str) -> bool {
    let named = address.starts_with("/_azl/rt/") || address.starts_with("/_azl/app/") || live.names_content(address);
    named
        && match live.route(address, None) {
            Route::Missing | Route::MissingFile(_) => true,
            Route::File { file, status } => status == 404 || is_page(&file.path),
            Route::Redirect { .. } | Route::Folder(_) | Route::Denied(_) => false,
        }
}

/// A path that is written in an address as it is.
fn plain(path: &str) -> bool {
    path.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~'))
}

/// The addresses at which `file` is answered with 200 as it is: its own, and its folder when it is the page of one.
fn addresses(site: &Site, file: &SiteFile) -> Vec<String> {
    let own = site.address(file);
    if is_runtime(&file.path) {
        return if plain(&own) { vec![own] } else { Vec::new() };
    }
    let folder = site.index.iter().find_map(|name| own.strip_suffix(name.as_str()).filter(|folder| folder.ends_with('/'))).map(str::to_string);
    [Some(own), folder].into_iter().flatten().filter(|address| plain(address) && matches!(site.route(address, None), Route::File { file: found, status: 200 } if found.number == file.number && site.gives(address, found))).collect()
}

/// The bytes of a form of a file: from the memory of the site, or from the disk.
fn body(site: &Site, file: &SiteFile, form: Option<Encoding>, from_disk: bool) -> Option<Arc<[u8]>> {
    let held = site.pinned(file);
    let (there, size) = match form {
        None => (&held.identity, file.size),
        Some(Encoding::Br) => (&held.br, file.br?),
        Some(Encoding::Gzip) => (&held.gzip, file.gzip?),
    };
    if there.is_some() || !from_disk {
        return there.clone();
    }
    let source = match form {
        None => site.open(file),
        Some(form) => site.open_copy(file, form),
    };
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    source.ok()?.take(size.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    // A file that is another one than when the version was loaded is answered by nobody from here.
    (bytes.len() as u64 == size).then(|| Arc::from(bytes))
}

/// The copy of a file for one address, with the other forms of a picture; `None` when one of them is not there.
fn copy_of(site: &Site, file: &SiteFile, address: &str, from_disk: bool, pins: Option<&Pins>) -> Option<Copy> {
    let mut copy = one_of(site, file, file, address, from_disk, pins)?;
    for form in site.forms_of(file) {
        copy.pictures.push((form.content_type.clone(), Arc::new(one_of(site, file, form, address, from_disk, pins)?)));
    }
    Some(copy)
}

/// The copy of `file`, which is `of` or another form of it, with the headers that every other way to it gives as well.
fn one_of(site: &Site, of: &SiteFile, file: &SiteFile, address: &str, from_disk: bool, pins: Option<&Pins>) -> Option<Copy> {
    let read = |form| body(site, file, form, from_disk).map(|bytes| if let Some(pins) = pins { pins.one(bytes) } else { bytes });
    let (plain, br, gzip) = (read(None), read(Some(Encoding::Br)), read(Some(Encoding::Gzip)));
    if br.is_none() != file.br.is_none() || gzip.is_none() != file.gzip.is_none() || (plain.is_none() && br.is_none() && gzip.is_none()) {
        return None;
    }
    // A large file that has packed copies is in memory as those only.
    let (no_plain, plain) = (plain.is_none(), plain.unwrap_or_default());
    let dress = site.dress(of, address);
    // The folder of a runtime and of an archive has the digest of its content in its name; the service worker has not.
    let cache_control = match is_runtime(&file.path) {
        true if file.path.starts_with("_azl/sw") => REVALIDATE.to_string(),
        true => IMMUTABLE.to_string(),
        false => dress.cache_control.clone(),
    };
    let headers = [("Server", "azproxy"), ("X-Content-Type-Options", "nosniff"), ("Accept-Ranges", "bytes")].into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    let mut added = dress.extra.clone();
    if file.content_type.starts_with("text/html") {
        added.extend(crate::webclient::head_lines(site).into_iter().map(|(name, value)| (name.to_string(), value)));
    }
    let parts = Parts { tag: file.etag.clone(), content_type: file.content_type.clone(), cache_control, headers, added, varies: Varies::default(), is_picture: site.has_forms(of), no_plain, plain, gzip, br, quality: 0 };
    let made = Made { at: 0, due: u64::MAX, gone: u64::MAX, tick: 0, reads: Reads::default(), on_write: false, says: super::rules::Says::Owner };
    Some(parts.copy(Class::default(), Kind::File, made))
}

/// The files of a version that are held ready to send. `loads` are the paths that its pages load.
#[must_use]
pub fn files_of(site: &Site, loads: &BTreeSet<String>, pins: &Pins) -> Files {
    let mut found = Files::new();
    let (mut bytes, mut loaded) = (0usize, 0usize);
    let mut add = |file: &SiteFile, from_disk: bool, shared: bool| -> usize {
        let mut size = 0;
        // What the version closes is never in memory: its files stay for a while when another version is live, and that one may close other paths.
        // The page of a folder has two addresses, and a rule may name the file only.
        if crate::visitor::front::closed_in(site, &site.address(file)) {
            return size;
        }
        for address in addresses(site, file).into_iter().filter(|address| !crate::visitor::front::closed_in(site, address)) {
            let Some(copy) = copy_of(site, file, &address, from_disk, shared.then_some(pins)) else { continue };
            size = copy.bytes();
            found.insert(Arc::from(address), Arc::new(copy));
        }
        size
    };
    let has_app = site.meta.as_ref().is_some_and(|meta| meta.run.is_some());
    for file in site.files().iter().filter(|file| is_runtime(&file.path)) {
        if bytes < MOST_BYTES {
            bytes += add(file, true, true);
        }
    }
    if has_app {
        for path in loads.iter().filter(|path| !path.trim_start_matches('/').starts_with("_azl/")) {
            let Some(file) = site.at(path.trim_start_matches('/')).filter(|file| !is_runtime(&file.path) && !file.path.starts_with("_azl/") && file.size <= LOADED_FILE_BYTES) else { continue };
            if loaded < LOADED_BYTES {
                loaded += add(file, true, true);
            }
        }
    } else {
        // What else a version has in the folder of the proxy never stands in front of what the proxy answers there.
        for file in site.files().iter().filter(|file| !is_runtime(&file.path) && !file.path.starts_with("_azl/")).take(MOST_FILES) {
            add(file, false, false);
        }
    }
    found
}

#[cfg(test)]
#[path = "fixed_test.rs"]
mod tests;

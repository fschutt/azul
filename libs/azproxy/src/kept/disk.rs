//! The copies of the pages on the disk, so that a proxy that starts again has its pages at once: `sites/HOST/kept/ROOT/NAME`, one file for each
//! copy. A file is a line of JSON that says what the page is, the bodies one after the other, and the digest of all of it, which is what makes
//! a file that was cut short one that is not there.
//!
//! What a restart brings back is given at once. A page that is made again when a table is written counts as out of date then: nobody saw
//! what was written while the proxy was down.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use azdrive_cli::tools::perm;
use azlin_sdt::text::hex;
use azul_crypto::compat::sha256;
use serde_json::{json, Value};

use super::{
    ask::{languages_text, Class, Door, Languages},
    copy::{Copy, Kind, Made, Parts, Varies},
    marks::Reads,
    pick::By,
    rules::Says,
    Id, Kept,
};

/// The first word of the line of a file.
static FORMAT: &str = "azproxy-page-1";
/// The most files that are read for a version, and the most bytes of the line.
const MOST_FILES: usize = 20_000;
const MOST_LINE: usize = 64 * 1024;
const DIGEST: usize = 32;

/// The folder of the pages of a version.
fn folder(site_root: &Path, root: &[u8; 32]) -> PathBuf {
    site_root.join("kept").join(&hex(root)[..32])
}

fn name(text: &str, class: Class) -> String {
    let what = format!("{text}\n{}\n{}\n{}\n{:?}", class.door.secure, class.door.port, class.phone, class.language);
    hex(&sha256(what.as_bytes())[..16])
}

/// The most bytes of a file, by the most of one body.
pub(super) fn most_bytes(most_entry: usize) -> usize {
    most_entry.saturating_mul(3).saturating_add(MOST_LINE + DIGEST)
}

/// The bytes of the file of a copy; a page goes to another server in the same form ([`super::near`]).
pub(super) fn encode(text: &str, varies: Varies, copy: &Copy) -> Vec<u8> {
    let parts = &copy.parts;
    let pairs = |list: &[(String, String)]| Value::from(list.iter().map(|(name, value)| json!([name, value])).collect::<Vec<_>>());
    let line = json!({
        "format": FORMAT, "program": env!("CARGO_PKG_VERSION"), "text": text,
        "secure": copy.class.door.secure, "port": copy.class.door.port, "phone": copy.class.phone, "language": languages_text(&copy.class.language),
        "varies_phone": varies.phone, "varies_language": varies.language,
        "at": copy.made.at, "due": copy.made.due, "gone": copy.made.gone, "on_write": copy.made.on_write, "says": copy.made.says.word(),
        "type": parts.content_type, "cache": parts.cache_control, "headers": pairs(&parts.headers), "added": pairs(&parts.added),
        "plain": parts.plain.len(), "br": parts.br.as_ref().map(|body| body.len()), "gzip": parts.gzip.as_ref().map(|body| body.len()), "quality": parts.quality,
    });
    let mut out = line.to_string().into_bytes();
    out.push(b'\n');
    for body in [Some(&parts.plain), parts.br.as_ref(), parts.gzip.as_ref()].into_iter().flatten() {
        out.extend_from_slice(body);
    }
    let digest = sha256(&out);
    out.extend_from_slice(&digest);
    out
}

/// A copy that was read back.
pub(super) struct Read {
    pub text: String,
    pub varies: Varies,
    pub class: Class,
    pub parts: Parts,
    /// Without what only the server knew that made it.
    pub made: Made,
    /// Whether this version of the program made it.
    pub is_ours: bool,
}

pub(super) fn decode(bytes: &[u8], now: u64) -> Option<Read> {
    let (all, digest) = bytes.split_at(bytes.len().checked_sub(DIGEST)?);
    if sha256(all) != digest {
        return None;
    }
    let end = all.iter().take(MOST_LINE).position(|byte| *byte == b'\n')?;
    let line: Value = serde_json::from_slice(&all[..end]).ok()?;
    if line["format"] != FORMAT {
        return None;
    }
    let mut rest = &all[end + 1..];
    let mut body = |size: &Value| -> Option<Arc<[u8]>> {
        let (body, after) = rest.split_at_checked(usize::try_from(size.as_u64()?).ok()?)?;
        rest = after;
        Some(Arc::from(body))
    };
    let plain = body(&line["plain"])?;
    let packed = |size: &Value, body: &mut dyn FnMut(&Value) -> Option<Arc<[u8]>>| if size.is_null() { Some(None) } else { body(size).map(Some) };
    let br = packed(&line["br"], &mut body)?;
    let gzip = packed(&line["gzip"], &mut body)?;
    let pairs = |list: &Value| -> Option<Vec<(String, String)>> { list.as_array()?.iter().map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string()))).collect() };
    let text = |key: &str| line[key].as_str().map(str::to_string);
    let flag = |key: &str| line[key].as_bool();
    let number = |key: &str| line[key].as_u64();
    let mut language: Languages = Default::default();
    language.get_mut(..line["language"].as_str()?.len())?.copy_from_slice(line["language"].as_str()?.as_bytes());
    let class = Class { door: Door { secure: flag("secure")?, port: u16::try_from(number("port")?).ok()? }, phone: flag("phone")?, language };
    let varies = Varies { phone: flag("varies_phone")?, language: flag("varies_language")? };
    let parts = Parts { tag: String::new(), content_type: text("type")?, cache_control: text("cache")?, headers: pairs(&line["headers"])?, added: pairs(&line["added"])?, varies, is_picture: false, no_plain: false, plain, gzip, br, quality: u32::try_from(number("quality")?).ok()? };
    // A clock that was ahead when the page was made: the page is as old as it can be at most.
    let made = Made { at: number("at")?.min(now), due: number("due")?, gone: number("gone")?, tick: 0, reads: Reads::default(), on_write: flag("on_write")?, says: Says::of_word(line["says"].as_str()?)? };
    Some(Read { text: text("text")?, varies, class, parts, made, is_ours: text("program")? == env!("CARGO_PKG_VERSION") })
}

/// Brings what changed since the last call to the disk, at most `most` copies. The first error is the answer; the pages in memory are not
/// touched by it.
///
/// # Errors
///
/// Why a file or folder cannot be written.
pub fn write(kept: &Kept, site_root: &Path, most: usize) -> Result<(), String> {
    if !site_root.is_dir() {
        // The site was taken away: a page would make its folder again, and the site would be there for ever, with nothing in it.
        return Ok(());
    }
    let mut left = kept.take_to_disk(most);
    while let Some((id, class, copy)) = left.first() {
        let folder = folder(site_root, &id.root);
        let file = folder.join(name(&id.text, *class));
        let done = match copy {
            Some(copy) => perm::make_private_dir(&site_root.join("kept"))
                .and_then(|()| perm::make_private_dir(&folder))
                .and_then(|()| perm::write_file(&file, &encode(&id.text, copy.parts.varies, copy), 0o600, true))
                .map_err(|failure| failure.message),
            None => match fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {error}", file.display())),
                _ => Ok(()),
            },
        };
        if let Err(why) = done {
            // The rest is tried again: a file whose deletion was lost would come back with the next start.
            kept.put_back(left);
            return Err(why);
        }
        left.remove(0);
    }
    Ok(())
}

/// Reads the pages of the version `root` back into the memory, the ones made last first. What cannot be read, is too old, or is no page by
/// the rules of today is deleted. Returns how many came back.
pub fn load(kept: &Kept, site_root: &Path, root: &[u8; 32], now: u64) -> usize {
    let folder = folder(site_root, root);
    let Some(rules) = kept.rules(root) else { return 0 };
    let Ok(entries) = fs::read_dir(&folder) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries.flatten().filter_map(|entry| Some((entry.metadata().ok().filter(fs::Metadata::is_file)?.modified().ok()?, entry.path()))).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let most = most_bytes(rules.most_entry) as u64;
    let (mut count, mut held) = (0, 0usize);
    for (at, (_, file)) in files.into_iter().enumerate() {
        let read = (at < MOST_FILES && held < rules.most_bytes).then(|| perm::read_capped(&file, most).ok()).flatten().and_then(|bytes| decode(&bytes, now));
        let taken = read.is_some_and(|read| {
            let (path, query) = read.text.split_once('?').unwrap_or((&read.text, ""));
            match read.made.says {
                // The page was kept with this query once, so its names make pages.
                Says::Owner | Says::Site => kept.learn_links(root, &[(By::Link, read.text.clone())]),
                // Its visitors spoke for this address alone. They have until the end of the window to come again.
                Says::Visitors => kept.vouch(root, &read.text, now),
            }
            if kept.keeps(root, path, query).is_err() || now >= read.made.gone {
                return false;
            }
            let id = Id { root: *root, text: Arc::from(read.text.as_str()), door: read.class.door };
            // What its links say is known by no other page yet.
            super::render::learn(kept, &id, &read.parts, read.made.says);
            let copy = read.parts.copy(read.class, Kind::Page, read.made);
            if read.made.on_write || !read.is_ours {
                copy.make_old();
            }
            held += copy.bytes();
            // A page that a visitor asked for meanwhile is newer.
            if kept.before(&id, copy.class).is_some() {
                return true;
            }
            kept.store_again(&id, read.varies, copy)
        });
        if taken {
            count += 1;
        } else {
            let _ = fs::remove_file(&file);
        }
    }
    count
}

/// Deletes the pages of every version but `shown`.
pub fn clean(site_root: &Path, shown: &[[u8; 32]]) {
    let Ok(entries) = fs::read_dir(site_root.join("kept")) else { return };
    let stays: Vec<String> = shown.iter().map(|root| hex(root)[..32].to_string()).collect();
    for entry in entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
        if !entry.file_name().to_str().is_some_and(|name| stays.iter().any(|stay| stay == name)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "disk_test.rs"]
mod tests;

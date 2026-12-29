use azlin_seams::{hash32, Hash32};
use azul_storage::{crypto::DriveKey, Drive as _};
use zeroize::Zeroizing;

use super::{line_key, place, Body, Entry, Log, OldBody, Reached, LINE_DOMAIN, LINE_HASH, LINE_LIMIT, LINE_VERSION};
use crate::{
    chain::ChainOp,
    older::KeyOf,
    space::{Moment, Ready},
    util::{b64, hex, now, seal},
    Service, Space,
};

/// The key that the lines of `epoch` are sealed with.
fn key_in(ready: &Ready, epoch: u32) -> Zeroizing<[u8; 32]> {
    match ready.key_of(epoch) {
        KeyOf::Is(key) => line_key(key),
        KeyOf::NotArrived { file } => panic!("the key of epoch {epoch} is in {file}, which is not there"),
        KeyOf::Unknown => panic!("the space has no epoch {epoch}"),
    }
}

/// The log `name` of a space that an older version made, in the folder that this version gave it: a hash of the name under the first key of the space.
/// [`Space::log`] says of such a space that an older version made it.
pub(crate) fn old_log<'a>(space: &'a Space, name: &str) -> Log<'a> {
    let tag = azul_crypto::kdf::blake3_keyed(&key_in(&space.ready().unwrap(), 1), name.as_bytes());
    space.log_in(&hex(&tag[..16]))
}

/// Puts a copy of the line `number` among the lines of this device that were lost, as a device does when another history of the log was the right one.
pub(crate) fn lose(log: &Log<'_>, number: u64) {
    let line = log.space.bucket.get(&log.key_of(number)).unwrap();
    log.space.kept().lose(&log.lost_as(), number, &line).unwrap();
}

/// How many lost lines this device has to write once more.
pub(crate) fn lost(log: &Log<'_>) -> usize {
    log.space.kept().lost(&log.lost_as()).len()
}

/// The last place and the running hash, as anybody works them out who can read the drive.
fn ending(log: &Log<'_>) -> Reached {
    let mut at = Reached::START;
    while let Some(bytes) = place(log.space.bucket.as_ref(), &log.key_of(at.lines + 1), LINE_LIMIT).unwrap() {
        at = at.after(&bytes);
    }
    at
}

/// Writes the next line of `log` as somebody past every check of the program does: signed by the device
/// of `by`, under the key of `epoch`.
pub(crate) fn forge(log: &Log<'_>, by: &Service, epoch: u32) -> u64 {
    let now = log.space.moment().unwrap();
    forge_as_of(log, by, epoch, &now)
}

/// The same, as of the state `as_of`.
pub(crate) fn forge_as_of(log: &Log<'_>, by: &Service, epoch: u32, as_of: &Moment) -> u64 {
    let end = ending(log);
    put_line(log, by, epoch, as_of, end.lines + 1, &hex(end.hash.as_bytes()), "hostile");
    end.lines + 1
}

/// The same, with a hash of the place before it that is not the one there.
pub(crate) fn forge_loose(log: &Log<'_>, by: &Service, epoch: u32) -> u64 {
    let (end, now) = (ending(log), log.space.moment().unwrap());
    put_line(log, by, epoch, &now, end.lines + 1, &hex(Hash32::from_bytes([7; 32]).as_bytes()), "hostile");
    end.lines + 1
}

/// Says as an owner that the lines from `from` to `to` are gone, as a changed program does: whether or not they lie there.
pub(crate) fn call_gone(log: &Log<'_>, (from, to): (u64, u64)) {
    let (mut at, end) = (Reached::START, ending(log).lines);
    while at.lines < end {
        let number = at.lines + 1;
        at = if number == from { at.after_hole(to) } else { at.after(&log.space.bucket.get(&log.key_of(number)).unwrap()) };
    }
    let what = ChainOp::Accept { log: log.folder.clone(), number: end, hash: hex(at.hash.as_bytes()), gone: vec![(from, to)] };
    log.space.sign_by_right(&what).unwrap();
}

/// Writes the next line of `log` as somebody did whose history of the space gave way: it names a state that this space does not have, and its text is under
/// `key`, which had the number 1 there.
pub(crate) fn put_line_of_another_history(log: &Log<'_>, by: &Service, key: &DriveKey, text: &str) -> u64 {
    let end = ending(log);
    let as_of = Moment { chain_head: Hash32::from_bytes([7; 32]), ..log.space.moment().unwrap() };
    put_line_under(log, by, (1, &line_key(key)), &as_of, end.lines + 1, &hex(end.hash.as_bytes()), text);
    end.lines + 1
}

pub(crate) fn put_line(log: &Log<'_>, by: &Service, epoch: u32, as_of: &Moment, number: u64, prev: &str, text: &str) {
    let key = key_in(&log.space.ready().unwrap(), epoch);
    put_line_under(log, by, (epoch, &key), as_of, number, prev, text);
}

fn put_line_under(log: &Log<'_>, by: &Service, (epoch, key): (u32, &[u8; 32]), as_of: &Moment, number: u64, prev: &str, text: &str) {
    let keys = &by.inner.me.keys;
    let sealed = seal("x", key, &log.context(number), text.as_bytes()).unwrap();
    let body = Body {
        v: LINE_VERSION,
        space: hex(log.space.id.as_bytes()),
        log: log.folder.clone(),
        number,
        prev: prev.to_string(),
        at: now(),
        by: hex(keys.id.as_bytes()),
        chain: as_of.chain,
        chain_head: hex(as_of.chain_head.as_bytes()),
        people: as_of.people,
        people_head: hex(as_of.people_head.as_bytes()),
        epoch: Some(epoch),
        text: Some(b64(&sealed)),
    };
    let raw = serde_json::to_vec(&body).unwrap();
    let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw).unwrap()) };
    log.space.bucket.put(&log.key_of(number), &serde_json::to_vec(&entry).unwrap()).unwrap();
}

/// The key of the line `number` on the drive of the space.
pub(crate) fn key(log: &Log<'_>, number: u64) -> String {
    log.key_of(number)
}

/// Writes the next line of `log` in the form of version 1, under the key of `epoch`, after whatever lies there.
pub(crate) fn put_old_line(log: &Log<'_>, by: &Service, epoch: u32) {
    let end = ending(log);
    let keys = &by.inner.me.keys;
    let last = place(log.space.bucket.as_ref(), &log.key_of(end.lines.max(1)), LINE_LIMIT).unwrap();
    let prev = last.map_or(Hash32::ZERO, |bytes| hash32(LINE_HASH, &[&super::parts(&bytes).unwrap().0]));
    let ready = log.space.ready().unwrap();
    let sealed = seal("x", &key_in(&ready, epoch), &log.context(end.lines + 1), b"hostile").unwrap();
    let body = OldBody {
        v: 1,
        space: hex(log.space.id.as_bytes()),
        log: log.folder.clone(),
        number: end.lines + 1,
        prev: hex(prev.as_bytes()),
        at: now(),
        by: hex(keys.id.as_bytes()),
        epoch,
        text: b64(&sealed),
    };
    let raw = serde_json::to_vec(&body).unwrap();
    let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw).unwrap()) };
    log.space.bucket.put(&log.key_of(end.lines + 1), &serde_json::to_vec(&entry).unwrap()).unwrap();
}

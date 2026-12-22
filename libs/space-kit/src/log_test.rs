use azlin_seams::hash32;
use azul_storage::Drive as _;

use super::{line_key, Body, Entry, Log, LINE_DOMAIN, LINE_HASH, LINE_VERSION};
use crate::{
    util::{b64, hex, now, seal},
    Service,
};

/// Writes the next line of `log` as somebody past every check of the program does: signed by the device
/// of `by`, under the key of `epoch`.
pub(crate) fn forge(log: &Log<'_>, by: &Service, epoch: u32, folder: &str) {
    assert_eq!(folder, log.folder);
    let now = log.space.moment().unwrap();
    forge_as_of(log, by, epoch, &now);
}

/// The same, as of the state `as_of`.
pub(crate) fn forge_as_of(log: &Log<'_>, by: &Service, epoch: u32, as_of: &crate::space::Moment) {
    let keys = &by.inner.me.keys;
    let number = log.last().unwrap() + 1;
    let before = log.space.bucket.get(&log.key_of(number - 1)).unwrap();
    let ready = log.space.ready().unwrap();
    let sealed = seal("x", &line_key(&ready, epoch).unwrap(), &log.context(number), b"hostile").unwrap();
    let body = Body {
        v: LINE_VERSION,
        space: hex(log.space.id.as_bytes()),
        log: log.folder.clone(),
        number,
        prev: hex(hash32(LINE_HASH, &[&before]).as_bytes()),
        at: now(),
        by: hex(keys.id.as_bytes()),
        epoch,
        chain: as_of.chain,
        chain_head: hex(as_of.chain_head.as_bytes()),
        people: as_of.people,
        people_head: hex(as_of.people_head.as_bytes()),
        text: b64(&sealed),
    };
    let raw = serde_json::to_vec(&body).unwrap();
    let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw).unwrap()) };
    log.space.bucket.put(&log.key_of(number), &serde_json::to_vec(&entry).unwrap()).unwrap();
}

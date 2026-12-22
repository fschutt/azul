use super::{leave, numbered, Sender, UPLOAD_DOMAIN};
use crate::{util::hex, Service, Space};

/// Leaves a file in the space as a program does that asks nobody whether it still may.
pub(crate) fn leave_as(space: &Space, by: &Service, path: &str, data: &[u8]) {
    let (epoch, to) = space.with_chain(|chain, _| Ok(chain.uploads_key().unwrap())).unwrap();
    let keys = &by.inner.me.keys;
    let from = Sender::Member { device: hex(keys.id.as_bytes()) };
    leave(space.bucket.as_ref(), &space.id, (epoch, &to), path, data, from, |raw| keys.sign(UPLOAD_DOMAIN, raw)).map(|_| ()).unwrap();
}

/// Leaves a file that says it is of `named` and that `signer` signed.
pub(crate) fn leave_forged(space: &Space, named: &Service, signer: &Service, path: &str) {
    let (epoch, to) = space.with_chain(|chain, _| Ok(chain.uploads_key().unwrap())).unwrap();
    let from = Sender::Member { device: hex(named.inner.me.keys.id.as_bytes()) };
    let sign = |raw: &[u8]| signer.inner.me.keys.sign(UPLOAD_DOMAIN, raw);
    leave(space.bucket.as_ref(), &space.id, (epoch, &to), path, b"forged", from, sign).map(|_| ()).unwrap();
}

/// Leaves a box whose name the program itself refuses to send.
pub(crate) fn leave_unchecked(space: &Space, by: &Service, path: &str) {
    let epoch = space.with_chain(|chain, _| Ok(chain.uploads_key().unwrap().0)).unwrap();
    put_box(space, by, &format!("d/{epoch:08}-{}.box", hex(&super::random::<16>().unwrap())), path, b"rubbish");
}

/// Puts a file into the box `at`, sealed and signed by the device of `by` as its program would, whether or not
/// something is there and whether or not it still may.
pub(crate) fn put_box(space: &Space, by: &Service, at: &str, path: &str, data: &[u8]) {
    let (_, to) = space.with_chain(|chain, _| Ok(chain.uploads_key().unwrap())).unwrap();
    let keys = &by.inner.me.keys;
    let from = Sender::Member { device: hex(keys.id.as_bytes()) };
    let note = super::Note {
        v: 1,
        space: hex(space.id.as_bytes()),
        path: path.to_string(),
        size: data.len() as u64,
        hash: hex(&super::blake3_256(data)),
        at: super::now(),
        from,
    };
    let raw = serde_json::to_vec(&note).unwrap();
    let proved = super::Proved { note: super::b64(&raw), proof: super::b64(&keys.sign(UPLOAD_DOMAIN, &raw).unwrap()) };
    let head = serde_json::to_vec(&proved).unwrap();
    let plain = [&(head.len() as u32).to_be_bytes()[..], &head, data].concat();
    let name = at.trim_start_matches("d/").trim_end_matches(".box");
    let sealed = to.seal("x", &super::context(&space.id, name), &plain).unwrap();
    space.bucket.put(at, &sealed).unwrap();
}

#[test]
fn a_taken_name_gets_a_number_before_its_ending() {
    assert_eq!(numbered("a/b/plan.txt", 1), "a/b/plan.txt");
    assert_eq!(numbered("a/b/plan.txt", 2), "a/b/plan (2).txt");
    assert_eq!(numbered("plan", 3), "plan (3)");
    assert_eq!(numbered("a.b/plan", 2), "a.b/plan (2)");
    assert_eq!(numbered(".profile", 2), ".profile (2)");
}

use super::{leave, numbered, Sender, UPLOAD_DOMAIN};
use crate::{util::hex, Service, Space};

/// Leaves a file in the space as a program does that asks nobody whether it still may.
pub(crate) fn leave_as(space: &Space, by: &Service, path: &str, data: &[u8]) {
    let (epoch, to) = space.with_chain(|chain, _| Ok(chain.uploads_key().unwrap())).unwrap();
    let keys = &by.inner.me.keys;
    let from = Sender::Member { device: hex(keys.id.as_bytes()) };
    leave(space.bucket.as_ref(), &space.id, (epoch, &to), path, data, from, |raw| keys.sign(UPLOAD_DOMAIN, raw)).unwrap();
}

#[test]
fn a_taken_name_gets_a_number_before_its_ending() {
    assert_eq!(numbered("a/b/plan.txt", 1), "a/b/plan.txt");
    assert_eq!(numbered("a/b/plan.txt", 2), "a/b/plan (2).txt");
    assert_eq!(numbered("plan", 3), "plan (3)");
    assert_eq!(numbered("a.b/plan", 2), "a.b/plan (2)");
    assert_eq!(numbered(".profile", 2), ".profile (2)");
}

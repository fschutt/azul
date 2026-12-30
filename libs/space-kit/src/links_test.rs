use crate::{
    tests::{folder, Computer},
    Audience, LinkSettings, Service, SharedLink, Space, Visitor,
};

/// Leaves an upload in the space of a link as a program does that does not ask the desk.
pub(crate) fn leave_past_the_desk(open: &SharedLink, data: &[u8]) {
    let space = super::SpaceId::from_bytes(super::id16("x", &open.made.space).unwrap());
    let to = open.desk.with_space(&open.made.space, |_, chain| Ok(chain.uploads_key().unwrap())).unwrap();
    let key = super::blake3_derive_key(super::UPLOAD_KEY, open.key.as_bytes());
    let bucket = open.desk.bucket(&open.made.space).unwrap();
    let from = super::Sender::Link { id: open.id.to_string() };
    super::leave(&bucket, &space, (to.0, &to.1), "file", data, from, |raw| Ok(super::link_proof(&key, raw))).map(|_| ()).unwrap();
}

/// The record of a link, signed again by a device of `by` for the space `into`, without its limits.
pub(crate) fn sign_again(record: &[u8], id: &str, by: &Service, into: &Space) -> Vec<u8> {
    let mut doc = super::parse_doc(&id.parse().unwrap(), record).unwrap();
    doc.made.space = super::hex(into.id.as_bytes());
    doc.made.by = super::hex(by.inner.me.member.as_bytes());
    doc.made.write = true;
    doc.made.expires_at = None;
    doc.made.chain = into.with_chain(|chain, _| Ok(chain.next)).unwrap();
    doc.terms = serde_json::to_vec(&doc.made).unwrap();
    doc.device = super::hex(by.inner.me.keys.id.as_bytes());
    doc.sig = by.inner.me.keys.sign(super::LINK_DOMAIN, &super::signed(&doc.terms, &doc.sealed)).unwrap();
    super::to_bytes(&doc).unwrap()
}

/// The record of a link as if it had never ended, and as if `boxes` had been there before.
pub(crate) fn bring_back(record: &[u8], id: &str, boxes: &[String]) -> Vec<u8> {
    let mut doc = super::parse_doc(&id.parse().unwrap(), record).unwrap();
    doc.marks.revoked = None;
    doc.marks.with_maker = None;
    doc.marks.arrived = boxes.to_vec();
    super::to_bytes(&doc).unwrap()
}

/// As if so many wrong passwords had been tried in this hour.
pub(crate) fn set_wrong_passwords(desk: &super::LinkDesk, id: &str, wrong: u32) {
    let id = id.parse().unwrap();
    super::update(desk.drive.as_ref(), &super::at_of(&id), super::LINK_LIMIT, |bytes| {
        let mut doc = super::parse_doc(&id, bytes)?;
        doc.marks.guesses.wrong = wrong;
        Ok((super::to_bytes(&doc)?, ()))
    })
    .unwrap();
}

/// The record of a link that somebody marked as ended, who can write there and may not end it.
pub(crate) fn mark_ended(record: &[u8], id: &str) -> Vec<u8> {
    let mut doc = super::parse_doc(&id.parse().unwrap(), record).unwrap();
    doc.marks.revoked = Some(1);
    super::to_bytes(&doc).unwrap()
}

/// Leaves an upload that names the link and has no proof of it.
pub(crate) fn leave_without_the_key(open: &SharedLink, data: &[u8]) {
    let space = super::SpaceId::from_bytes(super::id16("x", &open.made.space).unwrap());
    let to = open.desk.with_space(&open.made.space, |_, chain| Ok(chain.uploads_key().unwrap())).unwrap();
    let bucket = open.desk.bucket(&open.made.space).unwrap();
    let from = super::Sender::Link { id: open.id.to_string() };
    super::leave(&bucket, &space, (to.0, &to.1), "file", data, from, |_| Ok(vec![7; 32])).map(|_| ()).unwrap();
}

/// A visit that lasts longer than the proof of who visits.
#[test]
fn a_member_reads_on_after_its_first_proof_is_old() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("out/a.txt", b"a").unwrap();
    let settings = LinkSettings { audience: Audience::SignedIn, write: true, ..LinkSettings::default() };
    let link = space.create_link("out/", &settings).unwrap();
    let visitor = Visitor { service: Some(&owner), device: [1; 16], ..Visitor::default() };
    let desk = Computer::new(dir.path(), "x").desk();
    let mut open = SharedLink::open(desk, &link.url, &visitor).unwrap();

    let old = open.visit.caller.as_ref().unwrap().at - super::CALLER_SECS - 1;
    let sig = owner.inner.me.keys.sign(super::CALLER_DOMAIN, &super::caller_bytes(&open.id, old)).unwrap();
    let proof = super::CallerProof { at: old, sig, ..open.visit.caller.clone().unwrap() };
    open.visit.caller = Some(proof);
    // The desk refuses the old proof itself, and the visit goes on with a new one.
    let object = open.manifest.entries[0].object.to_hex();
    let refused = open.desk.object(&open.id, &open.visit, &object).unwrap_err();
    assert!(refused.to_string().contains("clock"), "{refused}");
    assert_eq!(open.read("out/a.txt").unwrap(), b"a");
    open.upload("b.txt", b"b").unwrap();

    // A proof for another link is none for this one.
    let other = space.create_link("out/a.txt", &settings).unwrap();
    let id = other.id.parse().unwrap();
    let mut visit = open.visit_now().unwrap();
    assert!(open.desk.open(&id, &visit).is_err());
    visit.caller = Some(super::caller_proof(&owner.inner, &id).unwrap());
    assert!(open.desk.open(&id, &visit).is_ok());
}

use crate::{
    tests::{folder, Computer},
    Audience, LinkSettings, SharedLink, Visitor,
};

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

use super::*;

#[test]
fn a_door_opens_until_it_is_taken_and_an_old_copy_opens_it_again() {
    let place = Place::Shell { server: "srv-1".into() };
    let world = FakeSystems::new();
    let key = Ref::new(RefKind::SshKey, "SHA256:a", "");
    world.door(&place, key.clone(), None, "key-a");
    let old = world.copy(&place);
    assert!(world.opens(&place, "key-a") && !world.opens(&place, "key-b"));
    world.take(&Take { place: place.clone(), person: crate::admin_model::Who { id: "person-1".into(), address: Some("x@y".into()) }, items: vec![key], whole: true }).unwrap();
    assert!(!world.opens(&place, "key-a"));
    world.bring_back(&place, old);
    assert!(world.opens(&place, "key-a"));
}

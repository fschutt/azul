use super::*;

#[test]
fn a_door_opens_until_it_is_taken_and_an_old_copy_opens_it_again() {
    let place = Place::Shell { server: "srv-1".into() };
    let world = FakeSystems::new();
    let key = Ref::new(RefKind::SshKey, "SHA256:a", "");
    world.door(&place, key.clone(), None, "key-a");
    let old = world.copy(&place);
    assert!(world.opens(&place, "key-a") && !world.opens(&place, "key-b"));
    world.take(&Take { place: place.clone(), person: crate::admin_model::Who { id: "person-1".into(), address: Some("x@y".into()) }, items: vec![key], accounts: Vec::new() }).unwrap();
    assert!(!world.opens(&place, "key-a"));
    world.bring_back(&place, old);
    assert!(world.opens(&place, "key-a"));
}

/// The tests of the removal lean on these: a key that a program writes back, and a session that stays open when the key is gone.
#[test]
fn a_key_that_a_program_writes_back_opens_until_the_programs_of_the_account_end() {
    let place = Place::Shell { server: "srv-1".into() };
    let world = FakeSystems::new();
    let key = Ref::new(RefKind::SshKey, "SHA256:a", "");
    world.door(&place, key.clone(), None, "key-a");
    world.program(&place, "deploy", "site.service");
    world.writes_back(&place, "deploy", key.clone(), "key-a");
    world.session(&place, "deploy", "session-1", SessionBy::Key("SHA256:a".into()), "sits there");
    let take = |accounts: &[&str]| {
        let person = crate::admin_model::Who { id: "person-1".into(), address: None };
        world.take(&Take { place: place.clone(), person, items: vec![key.clone()], accounts: accounts.iter().map(|name| (*name).to_string()).collect() }).unwrap()
    };
    let taken = take(&[]);
    assert_eq!((taken.gone, taken.left, taken.back.len()), (vec![], vec![key.clone()], 1));
    assert!(world.opens(&place, "key-a") && !world.opens(&place, "sits there"), "the sessions of the account ended with the key");
    let taken = take(&["deploy"]);
    assert_eq!((taken.gone, taken.back.len()), (vec![key.clone()], 0));
    assert!(!world.opens(&place, "key-a") && world.programs(&place, "deploy").is_empty());
    assert_eq!(world.look(&place).unwrap().accounts[0].had, ["SHA256:a", "SHA256:a"]);
    world.start_again("srv-1", "deploy").unwrap();
    assert_eq!(world.programs(&place, "deploy"), ["site.service"]);
}

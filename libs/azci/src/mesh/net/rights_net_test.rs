use serde_json::json;

use super::*;
use crate::mesh::net::scratch;

#[test]
fn a_machine_says_itself_what_it_follows() {
    let said = |part: Value| follows_of(&Ok(json!({"rights": part})));
    assert_eq!(said(json!({"epoch": 4, "since": 9, "fault": null})), Follows::Version { epoch: 4, since: 9 });
    assert_eq!(said(json!({"epoch": 0, "since": 0, "fault": Fault::Gone { seen: 4 }.to_json()})), Follows::Stopped(Fault::Gone { seen: 4 }));
    assert_eq!(said(Value::Null), Follows::Stopped(Fault::Unknown));
    assert_eq!(follows_of(&Err("timed out".to_string())), Follows::Silent("timed out".to_string()));
}

#[test]
fn only_the_machine_with_the_owner_key_saves_and_only_for_a_machine_of_the_network() {
    let keep = scratch("rights-net");
    let (home, store) = (Home::at(keep.to_path_buf()), Store { root: keep.join("store") });
    assert_eq!(look(&store, &home), Ok(None), "in no network");
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &identity, "pc", "home").unwrap();
    let me = identity.id_text();
    let first = look(&store, &home).unwrap().unwrap();
    assert_eq!((first.epoch, first.owner_here, first.rows.len()), (0, true, 1));
    assert_eq!(first.rows[0].follows, Follows::Version { epoch: 0, since: 0 });

    let defaults = Rule::default();
    let no_tests = Rule { tests: false, ..Rule::default() };
    let saved = save(&store, &home, &me, &defaults, no_tests.clone()).unwrap();
    assert_eq!((saved.epoch, &saved.rows[0].rule), (1, &no_tests));
    assert!(matches!(saved.rows[0].follows, Follows::Version { epoch: 1, since } if since > 0));
    assert!(save(&store, &home, &me, &defaults, defaults.clone()).unwrap_err().contains("meanwhile"), "made from a rule that holds no more");
    assert_eq!(look(&store, &home).unwrap().unwrap().epoch, 1);
    assert!(save(&store, &home, &"ab".repeat(48), &defaults, no_tests.clone()).unwrap_err().contains("no such machine"));
    assert!(set_agent(&store, &home, &me, true).is_err(), "the holder of the owner key is no agent");
    std::fs::remove_file(home.owner_key_file()).unwrap();
    assert!(save(&store, &home, &me, &no_tests, no_tests.clone()).unwrap_err().contains("owner key"));
    assert!(!look(&store, &home).unwrap().unwrap().owner_here);
}

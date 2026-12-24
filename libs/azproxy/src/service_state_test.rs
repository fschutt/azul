use azul_storage::testing::TempDir;

use super::*;

#[test]
fn a_state_is_read_back_as_it_was_written_and_a_damaged_file_is_none() {
    let dir = TempDir::new("service");
    let file = dir.path().join("app.txt");
    let state = ServiceState::new(100, Word::Failed, 4, "sdt.toml: Permission denied\n(os error 13)");
    assert_eq!(state.note, "sdt.toml: Permission denied (os error 13)");
    state.note_in(&file).unwrap();
    assert_eq!(ServiceState::load(&file), Some(state.clone()));
    assert_eq!(ServiceState::from_json(&state.to_json()), Some(state));
    std::fs::write(&file, "something else\n").unwrap();
    assert_eq!(ServiceState::load(&file), None);
    assert!(ServiceState::new(1, Word::Ready, 0, &"x".repeat(9000)).note.len() <= MOST_NOTE);
}

#[test]
fn since_stays_while_the_state_is_the_same_and_moves_when_it_changes() {
    let dir = TempDir::new("service");
    let file = dir.path().join("relay.txt");
    ServiceState::new(100, Word::Failed, 1, "one").note_in(&file).unwrap();
    ServiceState::new(200, Word::Failed, 1, "two").note_in(&file).unwrap();
    let have = ServiceState::load(&file).unwrap();
    assert_eq!((have.since, have.note.as_str()), (100, "two"));
    ServiceState::new(300, Word::Ready, 1, "").note_in(&file).unwrap();
    assert_eq!(ServiceState::load(&file).unwrap().since, 300);
}

#[test]
fn a_failed_service_is_a_problem_of_the_site_and_a_starting_one_is_not() {
    let failed = ServiceState::new(1, Word::Failed, 2, "no socket");
    let services = Services { app: Some(failed), relay: Some(ServiceState::new(1, Word::Starting, 0, "")), access: Some(ServiceState::new(1, Word::Ready, 4, "team")), functions: None, setup: None, jobs: Vec::new(), site: vec!["the certificate status is damaged".to_string()], database: crate::app_database::Need::Writes, databases: crate::app_database::Kinds::These(vec![azlin_sdt::sitemeta_web::DatabaseKind::MySql]) };
    assert_eq!(services.problems("a.test"), vec!["the app does not answer: no socket".to_string()]);
    // A site whose database is off is not called one that nobody has set up.
    let closed = |word: Word| Services { app: Some(ServiceState::new(1, word, 2, "no answer")), ..Services::default() }.problems("a.test");
    assert_eq!((closed(Word::Unset), closed(Word::NotSaid)), (vec!["not set up, and closed until it is: no answer".to_string()], vec!["closed, since its database does not say whether it is set up: no answer".to_string()]));
    assert!([Word::Ready, Word::Starting, Word::Unset, Word::NotSaid, Word::NoSecret, Word::Failed].iter().all(|word| Word::from_text(word.text()) == Some(*word)));
    let lacks = |names: &str| Services { app: Some(ServiceState::new(1, Word::NoSecret, 2, names)), ..Services::default() }.problems("a.test");
    assert_eq!(lacks("DB_PASSWORD"), ["the app is not started: DB_PASSWORD is not set (azproxy set --site a.test --secret DB_PASSWORD)"]);
    assert_eq!(lacks("DB_PASSWORD, DB_URL"), ["the app is not started: DB_PASSWORD, DB_URL are not set (azproxy set --site a.test --secret DB_PASSWORD; azproxy set --site a.test --secret DB_URL)"]);
    assert_eq!(Services::from_json(Some(&services.to_json())), services);
    assert_eq!(Services::from_json(None), Services::default());
}

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    admin_model::{NewServer, Workspace},
    limits::Limits,
    team::{lines, Change, Said},
};

/// The file of a workspace with a server, as an administrator reads it.
fn shared() -> TeamFile {
    let limits = Limits::default();
    let mut workspace = Workspace::default();
    workspace.add_domain("example.org", &limits).unwrap();
    for (name, role, member) in [("anna", Role::Owner, "a1"), ("ben", Role::Admin, "b2")] {
        workspace.add_person_with_mail(name, name, "example.org", role, &limits).unwrap();
        workspace.people.last_mut().unwrap().member = Some(member.to_string());
    }
    let new = NewServer { name: "build".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: Vec::new() };
    workspace.add_server(new, &limits).unwrap();
    let mut file = TeamFile::new(Place::Folder("/srv/team".to_string()), "b2", "ben-key");
    file.state = Team::new("a1");
    let changes: Vec<Change> = file.state.changes(&workspace);
    for (at, text) in lines(&changes).unwrap().iter().enumerate() {
        file.state.take(&Said { number: at as u64 + 1, member: "a1", at: 1_800_000_000, text });
    }
    assert!(file.state.refused.is_empty(), "{:?}", file.state.refused);
    file
}

#[test]
fn the_file_is_kept_and_one_that_cannot_be_read_is_an_error_and_stays() {
    let dir = TempDir::new("team-file");
    assert_eq!(load(dir.path()), Ok(None), "not shared");
    let file = shared();
    save(dir.path(), &file).unwrap();
    assert_eq!(load(dir.path()), Ok(Some(file.clone())));
    assert_eq!(file.me(), Some(("person-2".to_string(), Role::Admin)));
    for standing in [Standing::Closed, Standing::Out] {
        assert_eq!(TeamFile { standing, ..file.clone() }.me(), None);
    }
    for text in ["", "{}", "[1]"] {
        std::fs::write(dir.path().join(FILE), text).unwrap();
        assert_eq!(load(dir.path()).unwrap_err().key, "azworkspace-team-not-read", "{text}");
        assert!(dir.path().join(FILE).exists());
    }
}

#[test]
fn a_file_that_does_not_say_how_the_person_stands_is_not_read() {
    let dir = azul_storage::testing::TempDir::new("team-file-standing");
    let file = shared();
    save(dir.path(), &file).unwrap();
    assert_eq!(load(dir.path()).unwrap(), Some(file));
    let path = dir.path().join(FILE);
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(value.as_object_mut().unwrap().remove("standing").is_some());
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(load(dir.path()).unwrap_err().key, "azworkspace-team-not-read");
}

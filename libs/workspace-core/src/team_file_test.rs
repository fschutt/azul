use azul_storage::testing::TempDir;

use super::*;
use crate::{
    admin_model::NewServer,
    limits::Limits,
    team::{lines, Change, Said},
};

/// A workspace with a server, and its file as `role` of the space reads it.
fn shared_with(role: Role) -> (Workspace, TeamFile) {
    let limits = Limits::default();
    let mut workspace = Workspace::default();
    workspace.add_domain("example.org", &limits).unwrap();
    for (name, role, member) in [("anna", Role::Owner, "a1"), ("ben", role, "b2")] {
        workspace.add_person(name, name, "example.org", role, &limits).unwrap();
        workspace.people.last_mut().unwrap().member = Some(member.to_string());
    }
    let new = NewServer { name: "build".to_string(), host: "192.0.2.1".to_string(), port: 22, user: "root".to_string(), roles: Vec::new() };
    let server = workspace.add_server(new, &limits).unwrap().id;
    workspace.runners.settings.push(crate::runners::RunnerSetting::new(&server));
    let mut file = TeamFile::new(Place::Folder("/srv/team".to_string()), "b2", "ben-key");
    file.state = Team::new("a1");
    let changes: Vec<Change> = file.state.changes(&workspace);
    for (at, text) in lines(&changes).unwrap().iter().enumerate() {
        file.state.take(&Said { number: at as u64 + 1, member: "a1", at: 1_800_000_000, text });
    }
    assert!(file.state.refused.is_empty(), "{:?}", file.state.refused);
    (workspace, file)
}

#[test]
fn the_file_is_kept_and_one_that_cannot_be_read_is_an_error_and_stays() {
    let dir = TempDir::new("team-file");
    assert_eq!(load(dir.path()), Ok(None), "not shared");
    let (_, file) = shared_with(Role::Admin);
    save(dir.path(), &file).unwrap();
    assert_eq!(load(dir.path()), Ok(Some(file.clone())));
    assert_eq!(file.me(), Some(("ben@example.org".to_string(), Role::Admin)));
    assert_eq!(TeamFile { ended: true, ..file }.me(), None);
    for text in ["", "{}", "[1]"] {
        std::fs::write(dir.path().join(FILE), text).unwrap();
        assert_eq!(load(dir.path()).unwrap_err().key, "azworkspace-team-not-read", "{text}");
        assert!(dir.path().join(FILE).exists());
    }
}

/// `ci-secrets` asks this before a secret goes to another machine.
#[test]
fn a_secret_goes_only_where_the_signed_list_says_so() {
    let (workspace, file) = shared_with(Role::Admin);
    // somebody ticked it in the file of this computer alone, and gave the machine another address there
    let mut changed = workspace.clone();
    changed.runners.settings[0].secrets.push("sec-1".to_string());
    changed.servers[0].host = "203.0.113.66".to_string();
    let signed = file.signed(&changed).unwrap();
    assert!(signed.runners.settings[0].secrets.is_empty());
    assert_eq!(signed.servers[0].host, "192.0.2.1");
    assert_eq!(TeamFile { ended: true, ..file.clone() }.signed(&workspace), None, "whoever was taken out gives nothing");
    let (workspace, file) = shared_with(Role::Member);
    assert_eq!(file.signed(&workspace), None, "a member looks after no machine");
}

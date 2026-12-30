use super::*;

#[test]
fn a_job_belongs_to_the_owner_when_the_owner_part_of_its_repository_is_listed() {
    let owners = vec!["fschutt".to_string(), "acme".to_string()];
    assert_eq!(owner_of_repo(Some("fschutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("FSchutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("acme/widgets"), &owners), JobOwner::Own);
    assert_eq!(owner_of_repo(Some("mallory/azul"), &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("fschutt-evil/azul"), &owners), JobOwner::ThirdParty);
    // a job without a repository file, a repository without an owner part, and a node without owners
    assert_eq!(owner_of_repo(None, &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("azul"), &owners), JobOwner::ThirdParty);
    assert_eq!(owner_of_repo(Some("fschutt/azul"), &[]), JobOwner::ThirdParty);
}

#[test]
fn a_job_the_user_starts_here_is_the_owners_and_a_job_from_elsewhere_follows_its_verified_repository() {
    let owners = vec!["fschutt".to_string()];
    // local command line, in a folder without a git remote: no repository is known and the job is still the owner's
    assert_eq!(owner_of_job(Arrival::Local, None, &owners), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Local, None, &[]), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Local, Some("mallory/azul"), &owners), JobOwner::Own);
    // a job from the mesh or ssh without a repository file is a third party's
    assert_eq!(owner_of_job(Arrival::Remote, None, &owners), JobOwner::ThirdParty);
    // a job from elsewhere whose verified repository belongs to an owner of the node is the owner's
    assert_eq!(owner_of_job(Arrival::Remote, Some("fschutt/azul"), &owners), JobOwner::Own);
    assert_eq!(owner_of_job(Arrival::Remote, Some("mallory/azul"), &owners), JobOwner::ThirdParty);
}

#[test]
fn the_keys_of_the_mesh_are_found_beside_the_key_of_the_machine() {
    let base = std::env::temp_dir().join(format!("azci-landlock-keys-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    for name in ["node.key", "owner.key", "owner-home-ab12.key", "members.list", "ownership"] {
        std::fs::write(base.join(name), "x").unwrap();
    }
    let names: Vec<String> = machine_keys_beside(&base.join("node.key")).unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["node.key", "owner-home-ab12.key", "owner.key"]);
    assert!(machine_keys_beside(&base.join("missing/node.key")).unwrap().is_empty());
    // a file in the place of the folder: whether there are keys is not known
    assert!(machine_keys_beside(&base.join("members.list/node.key")).is_err());
    std::fs::remove_dir_all(&base).unwrap();
}

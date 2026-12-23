use super::*;
use crate::mesh::net::scratch;

#[test]
fn a_key_file_round_trips_and_is_closed_to_others() {
    let keep1 = scratch("keys-file");
    let home = Home::at(keep1.to_path_buf());
    let first = load_or_create(&home).unwrap();
    let again = load_or_create(&home).unwrap();
    assert_eq!((first.id(), first.dial()), (again.id(), again.dial()));
    assert_eq!(first.verify.to_bytes(), again.verify.to_bytes());
    assert_eq!(first.id_text().len(), 96, "the id is the digest of the public signing keys");
    assert_eq!(keys_of_id(&first.id(), &first.keys_hex()).unwrap().to_bytes(), first.verify.to_bytes());
    assert!(keys_of_id(&Identity::generate().unwrap().id(), &first.keys_hex()).is_err(), "nobody names other keys for an id");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(home.key_file()).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_signature_belongs_to_its_domain_and_its_message() {
    let identity = Identity::generate().unwrap();
    let signature = sign(&identity, DOMAIN_JOB, b"a job").unwrap();
    assert!(verify(&identity.verify, DOMAIN_JOB, b"a job", &signature).is_ok());
    assert!(verify(&identity.verify, DOMAIN_CONTROL, b"a job", &signature).is_err(), "another domain");
    assert!(verify(&identity.verify, DOMAIN_JOB, b"another job", &signature).is_err(), "another message");
    let other = Identity::generate().unwrap();
    assert!(verify(&other.verify, DOMAIN_JOB, b"a job", &signature).is_err(), "another key");
    assert!(verify(&identity.verify, DOMAIN_JOB, b"a job", b"not a signature").is_err());
}

#[test]
fn the_owner_key_is_a_file_of_its_own() {
    let keep2 = scratch("keys-owner");
    let home = Home::at(keep2.to_path_buf());
    assert!(load_owner(&home).unwrap().is_none());
    let owner = create_owner(&home).unwrap();
    let loaded = load_owner(&home).unwrap().unwrap();
    assert_eq!(owner.verify.to_bytes(), loaded.verify.to_bytes());
    let signature = loaded.sign(DOMAIN_RIGHTS, b"settings").unwrap();
    assert!(verify(&owner.verify, DOMAIN_RIGHTS, b"settings", &signature).is_ok());
    assert!(Owner::parse("azci-node-key 1\nsuite=3\n").is_err(), "a node key is not an owner key");
}

#[test]
fn the_key_files_of_the_mesh_name_themselves_in_an_error() {
    let identity = Identity::generate().unwrap();
    let owner = Owner::generate().unwrap();
    assert_eq!(Identity::parse(&identity.to_text()).unwrap().id_text(), identity.id_text());
    assert!(Owner::parse(&identity.to_text()).err().unwrap().starts_with("the owner key file is not of a version"));
    assert!(Identity::parse(&owner.to_text()).err().unwrap().starts_with("the key file is not of a version"));
    let bare: String = identity.to_text().lines().filter(|l| !l.starts_with("iroh=")).map(|l| format!("{l}\n")).collect();
    assert_eq!(Identity::parse(&bare).err().unwrap(), "the key file has no iroh key");
}

#[test]
fn a_damaged_key_file_is_an_error_not_a_crash() {
    assert!(Identity::parse("").is_err());
    assert!(Identity::parse("azci-node-key 1\nsuite=3\niroh=zz\nsign=00\n").is_err());
    assert!(Identity::parse("azci-node-key 2\n").is_err());
}

#[cfg(unix)]
#[test]
fn a_key_file_with_a_bit_of_the_group_or_the_others_is_refused_by_name_and_mode() {
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};
    let keep3 = scratch("keys-mode");
    let home = Home::at(keep3.to_path_buf());
    let first = load_or_create(&home).unwrap();
    create_owner(&home).unwrap();
    for mode in [0o644, 0o640, 0o604, 0o660] {
        std::fs::set_permissions(home.key_file(), Permissions::from_mode(mode)).unwrap();
        let why = load_or_create(&home).err().unwrap();
        assert!(why.contains(&home.key_file().display().to_string()) && why.contains(&format!("{mode:04o}")), "{why}");
    }
    std::fs::set_permissions(home.owner_key_file(), Permissions::from_mode(0o644)).unwrap();
    let why = load_owner(&home).err().unwrap();
    assert!(why.contains("0644") && why.contains("owner.key"), "{why}");
    std::fs::set_permissions(home.key_file(), Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(home.owner_key_file(), Permissions::from_mode(0o600)).unwrap();
    assert_eq!(load_or_create(&home).unwrap().id_text(), first.id_text());
    assert!(load_owner(&home).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn the_folder_of_the_keys_is_closed_to_other_users_at_every_open() {
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};
    let keep4 = scratch("keys-dir-mode");
    let home = Home::at(keep4.to_path_buf());
    load_or_create(&home).unwrap();
    std::fs::set_permissions(&home.dir, Permissions::from_mode(0o755)).unwrap();
    load_or_create(&home).unwrap();
    assert_eq!(std::fs::metadata(&home.dir).unwrap().permissions().mode() & 0o777, 0o700, "a folder that was opened up is closed again");
}

use super::*;
use crate::mesh::net::scratch;

#[test]
fn a_key_file_round_trips_and_is_closed_to_others() {
    let home = Home::at(scratch("keys-file"));
    let first = load_or_create(&home).unwrap();
    let again = load_or_create(&home).unwrap();
    assert_eq!(first.id_hex(), again.id_hex());
    assert_eq!(first.verify.to_bytes(), again.verify.to_bytes());
    assert_eq!(first.id_hex().len(), 64);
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
    assert!(verify(&identity.verify, DOMAIN_LIST, b"a job", &signature).is_err(), "another domain");
    assert!(verify(&identity.verify, DOMAIN_JOB, b"another job", &signature).is_err(), "another message");
    let other = Identity::generate().unwrap();
    assert!(verify(&other.verify, DOMAIN_JOB, b"a job", &signature).is_err(), "another key");
    assert!(verify(&identity.verify, DOMAIN_JOB, b"a job", b"not a signature").is_err());
}

#[test]
fn the_owner_key_is_a_file_of_its_own() {
    let home = Home::at(scratch("keys-owner"));
    assert!(load_owner(&home).unwrap().is_none());
    let owner = create_owner(&home).unwrap();
    let loaded = load_owner(&home).unwrap().unwrap();
    assert_eq!(owner.verify.to_bytes(), loaded.verify.to_bytes());
    let signature = loaded.sign(DOMAIN_LIST, b"a list").unwrap();
    assert!(verify(&owner.verify, DOMAIN_LIST, b"a list", &signature).is_ok());
    assert!(Owner::parse("azci-node-key 1\nsuite=3\n").is_err(), "a node key is not an owner key");
}

#[test]
fn a_damaged_key_file_is_an_error_not_a_crash() {
    assert!(Identity::parse("").is_err());
    assert!(Identity::parse("azci-node-key 1\nsuite=3\niroh=zz\nsign=00\n").is_err());
    assert!(Identity::parse("azci-node-key 2\n").is_err());
}

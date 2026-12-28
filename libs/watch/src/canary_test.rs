use super::*;
use crate::help::Folder;

#[test]
fn each_folder_gets_one_and_only_the_own_ones_go_again() {
    let (own, keys) = (Folder::new(), Folder::new());
    let (ssh, ours, gone) = (keys.0.join(".ssh"), keys.0.join("keys"), keys.0.join("not-there"));
    fs::create_dir_all(&ssh).unwrap();
    let foreign = keys.write("keys/signing-key-old.pem", "a key of somebody");
    let folders = [ssh.clone(), ours.clone(), gone];

    let mut canaries = Canaries::set(&own.0, &folders);
    assert_eq!((canaries.files(), canaries.missing()), ([ssh.join("id_ed25519_old")].as_slice(), [ours].as_slice()));
    let text = fs::read_to_string(&canaries.files()[0]).unwrap();
    assert!(text.starts_with("-----BEGIN PRIVATE KEY-----\n"), "{text}");

    // the watch was killed: the next one uses the same file
    let again = Canaries::set(&own.0, &folders);
    assert_eq!(again.files(), canaries.files());
    assert_eq!(fs::read_to_string(&again.files()[0]).unwrap(), text);

    canaries.take_away();
    assert!(!ssh.join("id_ed25519_old").exists());
    assert_eq!(fs::read_to_string(foreign).unwrap(), "a key of somebody");
}

#[test]
fn a_file_that_somebody_replaced_stays() {
    let (own, keys) = (Folder::new(), Folder::new());
    let mut canaries = Canaries::set(&own.0, &[keys.0.clone()]);
    let file = canaries.files()[0].clone();
    fs::remove_file(&file).unwrap();
    fs::write(&file, "another one").unwrap();
    canaries.take_away();
    assert_eq!(fs::read_to_string(file).unwrap(), "another one");
}

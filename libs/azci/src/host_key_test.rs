use super::*;
use crate::scratch::Scratch;

const SHA_A: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";
const SHA_B: &str = "SHA256:uNiVztksCsDhcc0u9e8BrrJXVGDt6mHZzc3ZFqKMgKQ";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-host-key-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn fingerprint_of(line: &str) -> Option<String> {
    Some(if line.contains("AAAAed25519") { SHA_A.to_string() } else { SHA_B.to_string() })
}

fn confirm_scan(root: &Path, login: &str, port: u16, wanted: &str, scan: &str) -> Result<(), String> {
    confirm_with(root, login, port, wanted, &Tools { scan: &|| Ok(scan.to_string()), fingerprint_of: &fingerprint_of })
}

#[test]
fn a_fingerprint_is_sha256_and_43_characters() {
    assert!(valid_fingerprint(SHA_A));
    for bad in ["", "SHA256:", "MD5:aa:bb", "SHA256:short", &format!("{SHA_A}="), &format!("sha256:{}", &SHA_A[7..]), &format!("SHA256:{}!", &SHA_A[7..49])] {
        assert!(!valid_fingerprint(bad), "{bad}");
    }
    assert_eq!(fingerprint_in(&format!("256 {SHA_A} 192.168.1.20 (ED25519)")), Some(SHA_A));
    assert_eq!(fingerprint_in("256 MD5:aa:bb host (ED25519)"), None);
}

#[test]
fn the_confirmed_key_is_the_one_ssh_takes_from_then_on() {
    let root = folder("pins");
    let scan = "# 192.168.1.20:22 SSH-2.0-OpenSSH_9.6\n192.168.1.20 ssh-rsa AAAArsa\n192.168.1.20 ssh-ed25519 AAAAed25519\n\n";
    assert_eq!(node::pins_for(&root, "me@192.168.1.20", 22), None);
    confirm_scan(&root, "me@192.168.1.20", 22, SHA_A, scan).unwrap();
    assert_eq!(fs::read_to_string(root.join("known_hosts")).unwrap(), "192.168.1.20 ssh-ed25519 AAAAed25519\n");
    assert_eq!(node::pins_for(&root, "me@192.168.1.20", 22), Some(root.join("known_hosts")), "node.rs finds the line by the name it was written with");
    // a second time writes nothing more
    confirm_scan(&root, "me@192.168.1.20", 22, SHA_A, scan).unwrap();
    assert_eq!(fs::read_to_string(root.join("known_hosts")).unwrap().lines().count(), 1);
    // the same address on another port is another machine
    confirm_scan(&root, "me@192.168.1.20", 2222, SHA_B, "[192.168.1.20]:2222 ssh-rsa AAAArsa\n").unwrap();
    assert!(fs::read_to_string(root.join("known_hosts")).unwrap().ends_with("\n[192.168.1.20]:2222 ssh-rsa AAAArsa\n"));
    assert!(node::pins_for(&root, "me@192.168.1.20", 2222).is_some());
}

#[test]
fn a_wrong_or_changed_key_pins_nothing_and_says_what_the_machine_shows() {
    let root = folder("wrong");
    let scan = "box ssh-ed25519 AAAAed25519\n";
    let other = format!("SHA256:{}", "A".repeat(43));
    let why = confirm_scan(&root, "me@box", 22, &other, scan).unwrap_err();
    assert!(why.contains("no key with that fingerprint") && why.contains(SHA_A) && why.contains("Nothing was sent"), "{why}");
    assert!(confirm_scan(&root, "me@box", 22, "SHA256:x", scan).unwrap_err().contains("is not SHA256:"));
    assert!(confirm_scan(&root, "me@box", 22, &other, "").unwrap_err().contains("it shows none"));
    assert!(!root.join("known_hosts").exists());
    // the machine was set up again: the person's new fingerprint is right, and the old key is still in the file
    fs::write(root.join("known_hosts"), "other ssh-ed25519 AAAAother\nbox ssh-ed25519 AAAAold").unwrap();
    let before = fs::read_to_string(root.join("known_hosts")).unwrap();
    let why = confirm_scan(&root, "me@box", 22, SHA_A, scan).unwrap_err();
    assert!(why.contains("another key was confirmed") && why.contains("ssh-keygen -f") && why.contains("-R 'box'"), "{why}");
    assert_eq!(fs::read_to_string(root.join("known_hosts")).unwrap(), before);
}

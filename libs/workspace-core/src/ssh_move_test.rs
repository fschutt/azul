use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use azul_crypto::pwhash::KdfCost;

use super::*;
use crate::{
    key_store::KeyStore,
    ssh_keys::{fingerprint_of_line, generate_as, strongest_for},
};

/// Files in memory.
#[derive(Default)]
struct MemFs {
    files: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
}

impl MoveFs for MemFs {
    fn read(&self, path: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
        let files = self.files.borrow();
        let bytes = files.get(path).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        if bytes.len() as u64 > cap {
            return Err(std::io::Error::other("too large"));
        }
        Ok(bytes.clone())
    }
    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut files = self.files.borrow_mut();
        if files.contains_key(path) {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }
    fn replace(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.files.borrow_mut().insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }
    fn wipe(&self, path: &Path) -> std::io::Result<()> {
        self.files.borrow_mut().remove(path).map(|_| ()).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    fn meant(&self, path: &Path) -> std::io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }
    fn exists(&self, path: &Path) -> bool {
        self.files.borrow().contains_key(path)
    }
}

/// The smallest cost the policy takes: the tests do not spend 512 MiB.
const TEST_COST: KdfCost = KdfCost { memory_kib: 64, passes: 1, lanes: 1 };

#[test]
fn the_backup_file_opens_with_its_passphrase_only() {
    let pair = generate_as("laptop", strongest_for("OpenSSH_10.6p1")).unwrap();
    let text = backup_seal(&pair.private_pem, &pair.fingerprint, "laptop", "correct horse battery", &TEST_COST).unwrap();
    assert!(text.starts_with(BACKUP_MAGIC));
    assert!(!text.contains("OPENSSH PRIVATE KEY"));
    let (pem, fp) = backup_open(&text, "correct horse battery").unwrap();
    assert_eq!((pem.as_str(), fp.as_str()), (pair.private_pem.as_str(), pair.fingerprint.as_str()));
    assert_eq!(backup_open(&text, "wrong horse battery").unwrap_err().key, "azworkspace-keymove-backup-wrong-passphrase");
    // the fingerprint is bound to the sealed bytes
    let other = text.replace(&pair.fingerprint, "SHA256:somebodyelse");
    assert_eq!(backup_open(&other, "correct horse battery").unwrap_err().key, "azworkspace-keymove-backup-wrong-passphrase");
    assert_eq!(backup_seal(&pair.private_pem, &pair.fingerprint, "l", "short", &TEST_COST).unwrap_err().key, "azworkspace-keymove-backup-passphrase-short");
    assert_eq!(backup_open("not a backup", "x").unwrap_err().key, "azworkspace-keymove-backup-unreadable");
}

#[test]
fn the_paper_code_makes_the_same_key_again() {
    for openssh in ["OpenSSH_9.6p1", "OpenSSH_10.6p1"] {
        let pair = generate_as("laptop", strongest_for(openssh)).unwrap();
        let code = paper_code(&pair.private_pem).unwrap();
        assert!(code.starts_with(PAPER_MAGIC));
        // written down by hand: lower case, other spaces
        let typed = code.to_lowercase().replace('-', " ").replace("azssh1", "AZSSH1");
        let again = from_paper(&typed, "laptop").unwrap();
        assert_eq!(again.fingerprint, pair.fingerprint, "{openssh}");
        assert_eq!(fingerprint_of_line(&again.public_line).unwrap(), pair.fingerprint);
    }
    assert_eq!(from_paper("AZSSH1 8007 ABCD", "x").unwrap_err().key, "azworkspace-keymove-paper-unreadable");
    assert_eq!(from_paper("hello", "x").unwrap_err().key, "azworkspace-keymove-paper-unreadable");
}

#[test]
fn the_config_gets_one_include_and_undo_takes_it_out() {
    let config = "Host build\n    HostName 203.0.113.5\n    IdentityFile ~/.ssh/id_ed25519\n";
    let with = with_include(config).unwrap();
    assert!(with.starts_with("# AzWorkspace"));
    assert!(with.contains(INCLUDE_LINE));
    assert!(with.ends_with(config));
    assert_eq!(with_include(&with), None);
    assert_eq!(without_include(&with), config);
    // hosts with spaces or quotes are left out of azlin.conf
    let conf = azlin_conf(Path::new("/home/a/.ssh/azlin-agent/s.sock"), &["build".into(), "bad host".into(), "q\"uote".into(), "*.example.com".into()]);
    assert!(conf.contains("Host build *.example.com\n    IdentityAgent \"/home/a/.ssh/azlin-agent/s.sock\"\n"), "{conf}");
    assert!(!conf.contains("bad"));

    let fs = MemFs::default();
    let dir = PathBuf::from("/home/a/.ssh");
    fs.replace(&dir.join("config"), config.as_bytes()).unwrap();
    let copy = write_config(&fs, &dir, Path::new("/s.sock"), &["build".into()], 1_700_000_000).unwrap().unwrap();
    assert_eq!(copy, dir.join("config.azlin-1700000000"));
    assert_eq!(fs.read(&copy, MAX_CONFIG).unwrap(), config.as_bytes());
    assert!(String::from_utf8(fs.read(&dir.join("config"), MAX_CONFIG).unwrap()).unwrap().contains(INCLUDE_LINE));
    assert!(fs.exists(&dir.join("azlin.conf")));
    assert_eq!(write_config(&fs, &dir, Path::new("/s.sock"), &["build".into()], 1_700_000_001).unwrap(), None);
    // no config yet: one is made, no copy
    let fresh = MemFs::default();
    assert!(write_config(&fresh, &dir, Path::new("/s.sock"), &[], 5).unwrap().is_some());
    assert!(!fresh.exists(&dir.join("config.azlin-5")));
}

/// Two keys are moved one after the other. The hosts of the first one still sign in through the agent.
#[test]
fn a_second_key_keeps_the_hosts_of_the_first_one() {
    let (fs, dir) = (MemFs::default(), PathBuf::from("/home/a/.ssh"));
    let write = |hosts: &[&str], now| write_config(&fs, &dir, Path::new("/s.sock"), &hosts.iter().map(|host| (*host).to_string()).collect::<Vec<_>>(), now).unwrap();
    write(&["build", "*.example.com"], 1);
    write(&["mail", "build"], 2);
    let conf = String::from_utf8(fs.read(&dir.join("azlin.conf"), MAX_CONFIG).unwrap()).unwrap();
    assert!(conf.contains("Host build *.example.com mail\n"), "{conf}");
}

#[test]
fn the_file_is_deleted_only_after_every_step() {
    let mut p = Progress::default();
    assert!(!p.may_delete());
    p.kept = true;
    assert!(!p.may_delete());
    p.backup = Some(Backup::Paper);
    assert!(!p.may_delete());
    p.passed = vec!["build".into()];
    assert!(!p.may_delete(), "the config is not written yet");
    p.config_written = true;
    assert!(p.may_delete());
    p.deleted = true;
    assert!(!p.may_delete());
    // a key no host uses: no test and no config needed, the backup still is
    let lone = Progress { kept: true, no_host: true, ..Progress::default() };
    assert!(!lone.may_delete());
    assert!(Progress { backup: Some(Backup::Own), ..lone }.may_delete());
}

#[test]
fn write_back_never_overwrites() {
    let fs = MemFs::default();
    let path = PathBuf::from("/home/a/.ssh/id_ed25519");
    write_back(&fs, &path, "KEY").unwrap();
    assert_eq!(write_back(&fs, &path, "OTHER").unwrap_err().key, "azworkspace-keymove-write-back-failed");
    assert_eq!(fs.read(&path, 100).unwrap(), b"KEY");
    fs.wipe(&path).unwrap();
    assert!(!fs.exists(&path));
}

#[cfg(feature = "russh")]
#[test]
fn key_files_are_read_and_kept_and_others_are_not_moved() {
    use azul_storage::testing::TempDir;

    use crate::key_store::MemoryKeyStore;

    let fs = MemFs::default();
    let store = MemoryKeyStore::new();
    for openssh in ["OpenSSH_9.6p1", "OpenSSH_10.6p1"] {
        let pair = generate_as("laptop", strongest_for(openssh)).unwrap();
        let path = PathBuf::from(format!("/k/{openssh}"));
        fs.replace(&path, pair.private_pem.as_bytes()).unwrap();
        let Readable::Ready { pem, public_line, algorithm } = read_private(&fs, &path, None).unwrap() else { panic!("not ready") };
        let kept = keep_in_store(&store, "laptop", &path, &pem, &public_line, &algorithm).unwrap();
        assert_eq!(kept.fingerprint.as_deref(), Some(pair.fingerprint.as_str()));
        assert!(kept.path.is_empty() && !kept.generated);
        assert!(store.get(&kept.store_name().unwrap()).unwrap().is_some());
    }
    fs.replace(Path::new("/k/rsa"), b"-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n").unwrap();
    assert!(matches!(read_private(&fs, Path::new("/k/rsa"), None).unwrap(), Readable::NotMoved(_)));

    // a key with a passphrase, made by ssh-keygen in a temporary folder (HOME too)
    let dir = TempDir::new("move-pass");
    let file = dir.path().join("id_ed25519");
    let made = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "a long passphrase", "-C", "test", "-f"])
        .arg(&file)
        .env("HOME", dir.path())
        .status()
        .unwrap();
    assert!(made.success());
    assert!(matches!(read_private(&RealFs, &file, None).unwrap(), Readable::NeedsPassphrase));
    assert_eq!(read_private(&RealFs, &file, Some("wrong")).err().unwrap().key, "azworkspace-keymove-passphrase-wrong");
    let Readable::Ready { pem, .. } = read_private(&RealFs, &file, Some("a long passphrase")).unwrap() else { panic!("not opened") };
    assert!(pem.contains("OPENSSH PRIVATE KEY"));
    assert!(paper_code(&pem).is_some());
    // the real wipe: gone
    RealFs.wipe(&file).unwrap();
    assert!(!file.exists());
}

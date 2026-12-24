//! The audit on folders the tests make in memory: keys made here (Ed25519 and the hybrid), and the
//! public halves of RSA and DSA keys with the private markers of their formats (no RSA key is
//! needed to judge its size).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use azul_crypto::registry::SUITE_COMPAT_SSH_MLDSA44_ED25519;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use zeroize::Zeroizing;

use crate::{
    ssh_audit::{audit, read_config, AuditFs, AuditInput, AuditLimits, AuditReport, ConfigIssue, FileMeta, KeyIssue},
    ssh_keys::{blob_of_line, generate, generate_as},
};

const NOW: u64 = 1_800_000_000;
const YEAR: u64 = 365 * 24 * 3600;

#[derive(Default)]
struct MemFs {
    files: Mutex<BTreeMap<PathBuf, (Vec<u8>, FileMeta)>>,
}

impl MemFs {
    fn dir(&self, path: &str, mode: u32) {
        self.files.lock().unwrap().insert(PathBuf::from(path), (Vec::new(), FileMeta { is_dir: true, mode: Some(mode), modified: NOW }));
    }

    fn file(&self, path: &str, text: &str, mode: u32, modified: u64) {
        self.files.lock().unwrap().insert(PathBuf::from(path), (text.as_bytes().to_vec(), FileMeta { is_dir: false, mode: Some(mode), modified }));
    }
}

impl AuditFs for MemFs {
    fn list(&self, dir: &Path) -> Vec<PathBuf> {
        self.files.lock().unwrap().keys().filter(|p| p.parent() == Some(dir)).cloned().collect()
    }

    fn meta(&self, path: &Path) -> Option<FileMeta> {
        self.files.lock().unwrap().get(path).map(|(_, meta)| *meta)
    }

    fn read(&self, path: &Path, cap: usize) -> Option<Zeroizing<Vec<u8>>> {
        let files = self.files.lock().unwrap();
        let (bytes, meta) = files.get(path)?;
        (!meta.is_dir).then(|| Zeroizing::new(bytes[..bytes.len().min(cap + 1)].to_vec()))
    }
}

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// The public line of an RSA key whose modulus has `bits` bits (only its length matters here).
fn rsa_line(bits: usize) -> String {
    let mut n = vec![0u8];
    n.push(0xc5);
    n.extend(std::iter::repeat(0x5a).take(bits / 8 - 1));
    let mut blob = Vec::new();
    string(&mut blob, b"ssh-rsa");
    string(&mut blob, &[1, 0, 1]);
    string(&mut blob, &n);
    format!("ssh-rsa {} rsa@test", STANDARD.encode(blob))
}

fn dsa_line() -> String {
    let mut blob = Vec::new();
    string(&mut blob, b"ssh-dss");
    let mut p = vec![0u8, 0x9f];
    p.extend(std::iter::repeat(1).take(127));
    for part in [p.as_slice(), &[7u8; 20], &[3u8; 128], &[5u8; 128]] {
        string(&mut blob, part);
    }
    format!("ssh-dss {} dsa@test", STANDARD.encode(blob))
}

/// An OpenSSH key text with a passphrase: the public half in front, the rest stands for the
/// encrypted part.
fn encrypted_openssh(public_line: &str) -> String {
    let blob = blob_of_line(public_line).unwrap();
    let mut body = b"openssh-key-v1\0".to_vec();
    string(&mut body, b"aes256-ctr");
    string(&mut body, b"bcrypt");
    string(&mut body, &[0u8; 24]);
    body.extend_from_slice(&1u32.to_be_bytes());
    string(&mut body, &blob);
    string(&mut body, &[9u8; 64]);
    format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(body))
}

fn input() -> AuditInput {
    AuditInput { home: PathBuf::from("/h"), ssh_dir: PathBuf::from("/h/.ssh"), agent_lines: Vec::new() }
}

fn issues(report: &AuditReport, path_end: &str) -> Vec<KeyIssue> {
    report.keys.iter().find(|k| k.path.ends_with(path_end)).map(|k| k.issues.clone()).unwrap_or_default()
}

#[test]
fn a_folder_with_every_kind_of_trouble() {
    let fs = MemFs::default();
    fs.dir("/h/.ssh", 0o755);
    let ed = generate("me@laptop").unwrap();
    fs.file("/h/.ssh/id_ed25519", &ed.private_pem, 0o600, NOW - 3 * YEAR);
    fs.file("/h/.ssh/id_ed25519.pub", &ed.public_line, 0o644, NOW);
    fs.file("/h/.ssh/backup_key", &ed.private_pem, 0o600, NOW);
    fs.file("/h/.ssh/work_rsa", "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\n", 0o644, NOW);
    fs.file("/h/.ssh/work_rsa.pub", &rsa_line(2048), 0o644, NOW);
    fs.file("/h/.ssh/tiny_rsa", "-----BEGIN RSA PRIVATE KEY-----\nMIIB\n", 0o600, NOW);
    fs.file("/h/.ssh/tiny_rsa.pub", &rsa_line(1024), 0o644, NOW);
    fs.file("/h/.ssh/old_dsa", "-----BEGIN DSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n", 0o600, NOW);
    fs.file("/h/.ssh/old_dsa.pub", &dsa_line(), 0o644, NOW);
    let pq = generate_as("pq", SUITE_COMPAT_SSH_MLDSA44_ED25519).unwrap();
    fs.file("/h/.ssh/box_pq", &pq.private_pem, 0o600, NOW);
    let locked = generate("locked").unwrap();
    fs.file("/h/.ssh/locked", &encrypted_openssh(&locked.public_line), 0o600, NOW);
    fs.file("/h/.ssh/known_hosts", "host ssh-ed25519 AAAA\n", 0o644, NOW);
    fs.file(
        "/h/.ssh/config",
        "Include config.d/*\nHost vps vps2\n  IdentityFile ~/.ssh/work_rsa\n  IdentityFile ~/.ssh/gone\nHost *\n  StrictHostKeyChecking=no\n  ForwardAgent yes\n",
        0o600,
        NOW,
    );
    fs.dir("/h/.ssh/config.d", 0o700);
    fs.file("/h/.ssh/config.d/box.conf", "Host box\n  identityfile %d/.ssh/box_pq\n", 0o600, NOW);
    let agent_only = generate("agent").unwrap();
    let report = audit(&fs, &AuditInput { agent_lines: vec![ed.public_line.clone(), agent_only.public_line.clone()], ..input() }, &AuditLimits::default());

    assert_eq!(report.configs, vec!["/h/.ssh/config".to_string(), "/h/.ssh/config.d/box.conf".to_string()]);
    let paths: Vec<&str> = report.keys.iter().map(|k| k.path.as_str()).collect();
    assert_eq!(paths, vec!["/h/.ssh/backup_key", "/h/.ssh/box_pq", "/h/.ssh/id_ed25519", "/h/.ssh/locked", "/h/.ssh/old_dsa", "/h/.ssh/tiny_rsa", "/h/.ssh/work_rsa", ""]);
    let work = &report.keys[6];
    assert_eq!((work.algorithm.as_str(), work.bits, work.hosts.clone()), ("ssh-rsa", Some(2048), vec!["vps".to_string(), "vps2".to_string()]));
    assert_eq!(report.keys[1].hosts, vec!["box".to_string()]);
    assert_eq!(report.keys[1].algorithm, "ssh-mldsa44-ed25519");
    assert_eq!(report.keys[2].hosts, vec!["*".to_string()]);
    assert!(report.keys[2].in_agent && report.keys[7].in_agent);
    assert_eq!(report.keys[3].algorithm, "ssh-ed25519");

    // at each key what is wrong with it, the worst first, and nothing at a key that is fine
    assert_eq!(issues(&report, "work_rsa"), vec![KeyIssue::Readable { mode: 0o644 }, KeyIssue::NoPassword, KeyIssue::Short { bits: 2048 }]);
    assert_eq!(issues(&report, "tiny_rsa"), vec![KeyIssue::TooShort { bits: 1024 }, KeyIssue::NoPassword]);
    assert_eq!(issues(&report, "old_dsa"), vec![KeyIssue::Broken]);
    assert_eq!(issues(&report, "id_ed25519"), vec![KeyIssue::NoPassword]);
    assert_eq!(issues(&report, "locked"), vec![]);
    assert_eq!(report.keys[7].issues, vec![]);
    // the folder and the config
    assert_eq!(
        report.config,
        vec![
            ConfigIssue::FolderReadable { folder: "/h/.ssh".to_string(), mode: 0o755 },
            ConfigIssue::KeyMissing { file: "~/.ssh/gone".to_string(), hosts: vec!["vps".to_string(), "vps2".to_string()] },
            ConfigIssue::HostsNotChecked { hosts: vec!["*".to_string()] },
            ConfigIssue::ForwardedToAll,
        ]
    );
    // the public line and its comment, from the file beside the key or from the key itself
    assert_eq!((report.keys[2].public_line.as_deref(), report.keys[2].comment.as_str()), (Some(ed.public_line.as_str()), "me@laptop"));
    assert_eq!(report.keys[3].comment, "");
    assert_eq!(report.keys[7].comment, "agent");
    assert!(!report.truncated);
    // nothing of a private key is in the report
    let shown = format!("{report:?}");
    let private_body = ed.private_pem.lines().nth(1).unwrap();
    assert!(!shown.contains("PRIVATE") && !shown.contains(private_body));
}

#[test]
fn the_caps_hold_and_an_include_loop_ends() {
    let fs = MemFs::default();
    fs.dir("/h/.ssh", 0o700);
    for i in 0..300 {
        fs.file(&format!("/h/.ssh/f{i:03}"), "x", 0o600, NOW);
    }
    fs.file("/h/.ssh/config", "Include ~/.ssh/config\nHost a\n  IdentityFile ~/.ssh/f001\n", 0o600, NOW);
    let report = audit(&fs, &input(), &AuditLimits::default());
    assert!(report.truncated);
    assert_eq!(report.configs.len(), 1);
    assert!(report.keys.is_empty());

    let big = format!("Host a\n  IdentityFile ~/.ssh/k\n{}", "# x\n".repeat(100_000));
    fs.file("/h/.ssh/config", &big, 0o600, NOW);
    let config = read_config(&fs, &input(), &AuditLimits::default());
    assert!(config.truncated);
    assert_eq!(config.blocks[0].identity_files, vec!["~/.ssh/k".to_string()]);
}

#[test]
fn the_config_reads_its_forms_and_lists_match_blocks() {
    let fs = MemFs::default();
    fs.file("/h/.ssh/config", "IdentityFile ~/.ssh/top\nHOST web\n\tIdentityFile=~/.ssh/web\nMatch host *.lan exec true\n  ForwardAgent yes\n", 0o600, NOW);
    let config = read_config(&fs, &input(), &AuditLimits::default());
    let blocks: Vec<(Vec<String>, Vec<String>)> = config.blocks.iter().map(|b| (b.patterns.clone(), b.identity_files.clone())).collect();
    assert_eq!(
        blocks,
        vec![
            (vec!["*".to_string()], vec!["~/.ssh/top".to_string()]),
            (vec!["web".to_string()], vec!["~/.ssh/web".to_string()]),
            (vec!["Match host *.lan exec true".to_string()], vec![]),
        ]
    );
    assert_eq!(config.blocks[2].options, vec![("forwardagent".to_string(), "yes".to_string())]);
}

#[test]
fn no_folder_is_an_empty_report() {
    let report = audit(&MemFs::default(), &input(), &AuditLimits::default());
    assert!(report.keys.is_empty() && report.config.is_empty() && !report.truncated);
}

#[test]
fn a_public_file_of_another_key_does_not_name_this_one() {
    let fs = MemFs::default();
    fs.dir("/h/.ssh", 0o700);
    let (mine, other) = (generate("mine").unwrap(), generate("other").unwrap());
    fs.file("/h/.ssh/mixed", &mine.private_pem, 0o600, NOW);
    fs.file("/h/.ssh/mixed.pub", &other.public_line, 0o644, NOW);
    let report = audit(&fs, &input(), &AuditLimits::default());
    assert_eq!(report.keys[0].fingerprint.as_deref(), Some(mine.fingerprint.as_str()));
    assert_eq!(report.keys[0].comment, "");
}

#[test]
fn the_file_of_a_security_key_needs_no_password() {
    let fs = MemFs::default();
    fs.dir("/h/.ssh", 0o700);
    let mut blob = Vec::new();
    string(&mut blob, b"sk-ssh-ed25519@openssh.com");
    string(&mut blob, &[4u8; 32]);
    string(&mut blob, b"ssh:");
    let mut body = b"openssh-key-v1\0".to_vec();
    string(&mut body, b"none");
    string(&mut body, b"none");
    string(&mut body, b"");
    body.extend_from_slice(&1u32.to_be_bytes());
    string(&mut body, &blob);
    string(&mut body, &[9u8; 64]);
    fs.file("/h/.ssh/id_ed25519_sk", &format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(body)), 0o600, NOW);
    let report = audit(&fs, &input(), &AuditLimits::default());
    assert_eq!(report.keys[0].algorithm, "sk-ssh-ed25519@openssh.com");
    assert_eq!(report.keys[0].issues, vec![]);
}

/// ssh tries the default names at every host. A config that names one of them for a single host does not change that.
#[test]
fn a_key_with_a_default_name_is_for_every_host_also_when_the_config_names_it() {
    let fs = MemFs::default();
    fs.dir("/h/.ssh", 0o700);
    let ed = generate("me@laptop").unwrap();
    fs.file("/h/.ssh/id_ed25519", &ed.private_pem, 0o600, NOW);
    fs.file("/h/.ssh/config", "Host vps\n  IdentityFile ~/.ssh/id_ed25519\n", 0o600, NOW);
    let report = audit(&fs, &input(), &AuditLimits::default());
    assert_eq!(report.keys[0].hosts, vec!["vps".to_string(), "*".to_string()]);
}

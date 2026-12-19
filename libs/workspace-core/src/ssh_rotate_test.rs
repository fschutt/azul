use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{ssh_keys::generate, ssh_move::RealFs};

/// Hosts as folders: a host lets a key in when the key's `.pub` line is in its
/// `.ssh/authorized_keys`, then runs the script in `sh` with HOME set to its folder.
struct Hosts {
    homes: BTreeMap<String, (PathBuf, &'static str, bool)>,
}

impl HostShell for Hosts {
    fn run(&self, host: &str, identity: &Path, script: &str) -> Result<Output, String> {
        let (home, version, takes_new) = self.homes.get(host).ok_or("no such host")?;
        let mut pub_file = identity.as_os_str().to_owned();
        pub_file.push(".pub");
        let line = std::fs::read_to_string(PathBuf::from(pub_file)).map_err(|e| e.to_string())?;
        let blob = line.split_whitespace().nth(1).unwrap_or_default().to_string();
        let authorized = std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap_or_default();
        if !authorized.contains(&blob) || (!takes_new && identity.to_string_lossy().ends_with(".azlin-new")) {
            return Err("Permission denied (publickey).".into());
        }
        if script == VERSION_SCRIPT {
            return Ok(Output { code: 0, stdout: format!("OPENSSH={version}\n"), ..Output::default() });
        }
        let mut child = Command::new("sh").arg("-s").env("HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), ..Output::default() })
    }
}

/// A folder with the old key and two hosts that let it in.
fn setup(dir: &Path, second: (&'static str, bool)) -> (Hosts, PathBuf, String) {
    let old = generate("me@laptop").unwrap();
    let file = dir.join("id_ed25519");
    std::fs::write(&file, &old.private_pem).unwrap();
    std::fs::write(dir.join("id_ed25519.pub"), format!("{}\n", old.public_line)).unwrap();
    let mut homes = BTreeMap::new();
    for (name, version, takes_new) in [("build", "OpenSSH_10.6p1", true), ("web", second.0, second.1)] {
        let home = dir.join(name);
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/authorized_keys"), format!("{}\n", old.public_line)).unwrap();
        homes.insert(name.to_string(), (home, version, takes_new));
    }
    (Hosts { homes }, file, old.public_line)
}

#[test]
fn the_key_is_replaced_on_every_host_with_the_type_all_take() {
    let dir = TempDir::new("rotate-ok");
    let (hosts, file, old_line) = setup(dir.path(), ("OpenSSH_9.6p1", true));
    let done = rotate(&hosts, &RealFs, &file, &old_line, &["build".into(), "web".into()]).unwrap();
    assert!(done.replaced, "{done:?}");
    assert!(done.hosts.iter().all(|h| h.problem.is_none()));
    // web runs 9.6: the new key is Ed25519, not the hybrid
    assert_eq!(done.algorithm, "ssh-ed25519");
    let new_line = done.public_line.unwrap();
    let new_blob = new_line.split_whitespace().nth(1).unwrap();
    let old_blob = old_line.split_whitespace().nth(1).unwrap();
    for name in ["build", "web"] {
        let authorized = std::fs::read_to_string(dir.path().join(name).join(".ssh/authorized_keys")).unwrap();
        assert!(authorized.contains(new_blob) && !authorized.contains(old_blob), "{name}: {authorized}");
    }
    assert_eq!(std::fs::read_to_string(dir.path().join("id_ed25519.pub")).unwrap().trim(), new_line);
    assert!(!dir.path().join("id_ed25519.azlin-new").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn all_hosts_on_10_6_get_the_hybrid() {
    let dir = TempDir::new("rotate-pq");
    let (hosts, file, old_line) = setup(dir.path(), ("OpenSSH_10.6p2", true));
    let done = rotate(&hosts, &RealFs, &file, &old_line, &["build".into(), "web".into()]).unwrap();
    assert!(done.replaced);
    assert_eq!(done.algorithm, "ssh-mldsa44-ed25519");
}

#[test]
fn one_host_that_refuses_leaves_everything_as_it_was() {
    let dir = TempDir::new("rotate-back");
    let (hosts, file, old_line) = setup(dir.path(), ("OpenSSH_9.6p1", false));
    let before = std::fs::read(&file).unwrap();
    let done = rotate(&hosts, &RealFs, &file, &old_line, &["build".into(), "web".into()]).unwrap();
    assert!(!done.replaced);
    assert!(done.hosts[0].problem.is_none());
    assert!(done.hosts[1].problem.as_deref().unwrap().contains("Permission denied"));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    for name in ["build", "web"] {
        let authorized = std::fs::read_to_string(dir.path().join(name).join(".ssh/authorized_keys")).unwrap();
        assert_eq!(authorized.lines().filter(|l| !l.trim().is_empty()).count(), 1, "{name}: {authorized}");
        assert!(authorized.contains(old_line.split_whitespace().nth(1).unwrap()));
    }
    assert!(!dir.path().join("id_ed25519.azlin-new").exists());
    assert_eq!(rotate(&hosts, &RealFs, &file, &old_line, &[]).unwrap_err().key, "azworkspace-rotate-no-hosts");
}

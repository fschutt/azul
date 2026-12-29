use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    ssh::LetIn,
    ssh_keys::{generate, generate_in_store},
    ssh_move::RealFs,
};

/// What a server of the test does with a key that is not the old one.
#[derive(Clone, Copy, PartialEq)]
enum New {
    LetIn,
    Refused,
    /// It is let in, and then the server does not answer when the old line is to go.
    LineStays,
    /// The server does not take it, and the config names the old key too: that one is let in.
    OldIsLetIn,
}

/// Servers as folders: one lets a key in when its line is in `.ssh/authorized_keys`, then runs the script in `sh` with HOME set to its
/// folder.
struct Servers {
    homes: BTreeMap<String, (PathBuf, &'static str, New)>,
    old_blob: String,
}

fn blob(line: &str) -> String {
    line.split_whitespace().nth(1).unwrap_or_default().to_string()
}

impl Reach for Servers {
    fn run(&self, spot: &Spot, with: SignIn<'_>, script: &str) -> Result<Output, String> {
        let (home, version, new) = self.homes.get(spot.name()).ok_or("no such host")?;
        let line = match with {
            SignIn::File(file) => std::fs::read_to_string(with_suffix(file, ".pub")).map_err(|e| e.to_string())?,
            SignIn::Kept(key) => key.public_line.clone().unwrap_or_default(),
        };
        let blob = blob(&line);
        let is_new = blob != self.old_blob;
        if !authorized(home).contains(&blob) || (is_new && *new == New::Refused) {
            return Err("Permission denied (publickey).".to_string());
        }
        if is_new && *new == New::LineStays && script != SIGNED_IN_SCRIPT {
            return Err("Connection reset".to_string());
        }
        let fingerprint = if is_new && *new == New::OldIsLetIn { "SHA256:the old key".to_string() } else { crate::ssh_keys::fingerprint_of_line(line.trim()).unwrap() };
        if script == VERSION_SCRIPT {
            return Ok(Output { code: 0, stdout: format!("OPENSSH={version}\n"), ..Output::default() });
        }
        let mut child = Command::new("sh").arg("-s").env("HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), let_in: LetIn::Key(fingerprint), ..Output::default() })
    }
}

fn authorized(home: &Path) -> String {
    std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap_or_default()
}

/// "build" with OpenSSH 10.6, and "web" as the test wants it; both let the old key in.
fn servers(dir: &Path, old_line: &str, web: (&'static str, New)) -> Servers {
    let mut homes = BTreeMap::new();
    for (name, version, new) in [("build", "OpenSSH_10.6p1", New::LetIn), ("web", web.0, web.1)] {
        let home = dir.join(name);
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/authorized_keys"), format!("{old_line}\n")).unwrap();
        homes.insert(name.to_string(), (home, version, new));
    }
    Servers { homes, old_blob: blob(old_line) }
}

fn spots() -> Vec<Spot> {
    vec![Spot::Host("build".to_string()), Spot::Server { id: "srv-1".to_string(), name: "web".to_string() }]
}

/// The file with the old key, and its line.
fn old_file(dir: &Path) -> (PathBuf, String) {
    let old = generate("me@laptop").unwrap();
    let file = dir.join("id_ed25519");
    std::fs::write(&file, &old.private_pem).unwrap();
    std::fs::write(dir.join("id_ed25519.pub"), format!("{}\n", old.public_line)).unwrap();
    (file, old.public_line)
}

#[test]
fn the_key_is_replaced_everywhere_with_the_type_that_all_take_and_the_old_file_stays() {
    let dir = TempDir::new("rotate-ok");
    let (file, old_line) = old_file(dir.path());
    let before = std::fs::read(&file).unwrap();
    let reach = servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::LetIn));
    let done = replace_file(&reach, &RealFs, &file, &old_line, &spots()).unwrap();
    assert!(done.spots.iter().all(|one| one.state == SpotState::Done), "{done:?}");
    let End::File { public_line, old, .. } = done.end else { panic!("not replaced") };
    // web runs 9.6: the new key is Ed25519, not the hybrid
    assert!(public_line.starts_with("ssh-ed25519 ") && blob(&public_line) != blob(&old_line));
    for name in ["build", "web"] {
        let lines = authorized(&dir.path().join(name));
        assert!(lines.contains(&blob(&public_line)) && !lines.contains(&blob(&old_line)), "{name}: {lines}");
    }
    assert_eq!(std::fs::read_to_string(dir.path().join("id_ed25519.pub")).unwrap().trim(), public_line);
    assert_eq!((old.as_path(), std::fs::read(&old).unwrap()), (dir.path().join("id_ed25519.old").as_path(), before));
    assert!(std::fs::read(&file).unwrap() != std::fs::read(&old).unwrap() && !dir.path().join("id_ed25519.azlin-new").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&file, &old] {
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}

#[test]
fn servers_that_all_have_10_6_get_the_hybrid() {
    let dir = TempDir::new("rotate-pq");
    let (file, old_line) = old_file(dir.path());
    let reach = servers(dir.path(), &old_line, ("OpenSSH_10.6p2", New::LetIn));
    let done = replace_file(&reach, &RealFs, &file, &old_line, &spots()).unwrap();
    assert!(matches!(done.end, End::File { public_line, .. } if public_line.starts_with("ssh-mldsa44-ed25519 ")));
}

/// Also when somebody was signed in, but with the old key: the config of ssh names it for the same host.
#[test]
fn one_server_that_refuses_leaves_everything_as_it_was() {
    for (new, said) in [(New::Refused, "Permission denied"), (New::OldIsLetIn, "another key")] {
        let dir = TempDir::new("rotate-back");
        let (file, old_line) = old_file(dir.path());
        let before = std::fs::read(&file).unwrap();
        let reach = servers(dir.path(), &old_line, ("OpenSSH_9.6p1", new));
        let done = replace_file(&reach, &RealFs, &file, &old_line, &spots()).unwrap();
        assert_eq!((done.refused(), &done.end), (vec!["web"], &End::AsBefore));
        assert!(matches!(&done.spots[1].state, SpotState::Refused(why) if why.contains(said)), "{done:?}");
        assert_eq!(std::fs::read(&file).unwrap(), before);
        for name in ["build", "web"] {
            assert_eq!(authorized(&dir.path().join(name)).trim(), old_line, "{name}");
        }
        assert!(!dir.path().join("id_ed25519.azlin-new").exists() && !dir.path().join("id_ed25519.old").exists());
    }
}

#[test]
fn a_server_that_keeps_the_old_line_is_named() {
    let dir = TempDir::new("rotate-line-stays");
    let (file, old_line) = old_file(dir.path());
    let reach = servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::LineStays));
    let done = replace_file(&reach, &RealFs, &file, &old_line, &spots()).unwrap();
    assert!(matches!(&done.end, End::File { .. }) && done.refused().is_empty());
    assert_eq!((&done.spots[0].state, &done.spots[1].state), (&SpotState::Done, &SpotState::OldLineKept("Connection reset".to_string())));
}

#[test]
fn a_key_of_the_key_store_stays_beside_the_new_one() {
    let dir = TempDir::new("rotate-kept");
    let store = MemoryKeyStore::new();
    let old = generate_in_store(&store, "web").unwrap();
    let old_line = old.public_line.clone().unwrap();
    let refused = put_new_kept(&servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::Refused)), &store, &old, &spots()).unwrap();
    assert_eq!((refused.end, store.names()), (End::AsBefore, vec![old.store_name().unwrap()]), "the new key is gone again");

    let reach = servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::LetIn));
    let done = put_new_kept(&reach, &store, &old, &spots()).unwrap();
    let End::Kept(new) = done.end else { panic!("not replaced") };
    let new_blob = blob(new.public_line.as_deref().unwrap());
    // whatever happens now, the app gets in: with the key that its list names, and with the new one
    for name in ["build", "web"] {
        let lines = authorized(&dir.path().join(name));
        assert!(lines.contains(&new_blob) && lines.contains(&blob(&old_line)), "{name}: {lines}");
    }
    let off = take_old_off(&reach, &old, &new, &spots()).unwrap();
    assert!(off.len() == 2 && off.iter().all(|one| one.state == SpotState::Done), "{off:?}");
    let names = store.names();
    assert!(names.len() == 2 && names.contains(&old.store_name().unwrap()) && names.contains(&new.store_name().unwrap()), "{names:?}");
    let lines = authorized(&dir.path().join("web"));
    assert!(lines.contains(&new_blob) && !lines.contains(&blob(&old_line)));
}

/// A key store that takes keys and gives none back, as after a sign-out.
struct Closed(MemoryKeyStore);

impl KeyStore for Closed {
    fn put(&self, name: &str, key: &crate::stalwart_plan::Secret) -> Outcome<()> {
        self.0.put(name, key)
    }

    fn get(&self, name: &str) -> Outcome<Option<crate::stalwart_plan::Secret>> {
        self.0.get(name)
    }

    fn remove(&self, _name: &str) -> Outcome<()> {
        Err(Words::new("azworkspace-key-store-failed"))
    }
}

#[test]
fn a_new_key_that_the_key_store_does_not_let_go_is_handed_over() {
    let dir = TempDir::new("rotate-left");
    let store = Closed(MemoryKeyStore::new());
    let old = generate_in_store(&store, "web").unwrap();
    let old_line = old.public_line.clone().unwrap();
    let done = put_new_kept(&servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::Refused)), &store, &old, &spots()).unwrap();
    let End::Left { new, on } = done.end else { panic!("the new key is in no list") };
    assert!(on.is_empty() && store.0.names().contains(&new.store_name().unwrap()));
    assert_eq!(authorized(&dir.path().join("build")).trim(), old_line);
}

#[test]
fn no_server_and_too_many_are_refused_before_anything_is_made() {
    let dir = TempDir::new("rotate-none");
    let (file, old_line) = old_file(dir.path());
    let reach = servers(dir.path(), &old_line, ("OpenSSH_9.6p1", New::LetIn));
    assert_eq!(replace_file(&reach, &RealFs, &file, &old_line, &[]).unwrap_err().key, "azworkspace-rotate-no-hosts");
    let many = vec![Spot::Host("build".to_string()); MAX_SPOTS + 1];
    assert_eq!(replace_file(&reach, &RealFs, &file, &old_line, &many).unwrap_err().key, "azworkspace-rotate-too-many");
    assert_eq!(own_ssh("-oProxyCommand=x", &file, "true").unwrap_err(), "host");
}

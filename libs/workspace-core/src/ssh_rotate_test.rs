use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    ssh_keys::{generate, generate_in_store},
    ssh_move::RealFs,
    ssh_upgrade::ssh_upgrade_test::in_home,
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

/// Servers as folders: one lets a key in when its line is in `.ssh/authorized_keys`, then changes the file in its
/// folder.
struct Servers {
    homes: BTreeMap<String, (PathBuf, &'static str, New)>,
    old_blob: String,
    /// The version of the `ssh` of this computer.
    here: &'static str,
}

fn blob(line: &str) -> String {
    line.split_whitespace().nth(1).unwrap_or_default().to_string()
}

impl Servers {
    /// The home folder and the version of a server that lets the key in, and whether it is this key that it let in.
    fn sign_in(&self, spot: &Spot, with: SignIn<'_>, is_test: bool) -> Result<(&Path, &'static str, bool), String> {
        let (home, version, new) = self.homes.get(spot.name()).ok_or("no such host")?;
        if let SignIn::File { path, line } = with {
            assert_eq!(std::fs::read_to_string(with_suffix(path, ".pub")).map_err(|e| e.to_string())?.trim(), line);
        }
        let blob = blob(with.line());
        let is_new = blob != self.old_blob;
        if !authorized(home).contains(&blob) || (is_new && *new == New::Refused) {
            return Err("Permission denied (publickey).".to_string());
        }
        if is_new && *new == New::LineStays && !is_test {
            return Err("Connection reset".to_string());
        }
        Ok((home, version, !(is_new && *new == New::OldIsLetIn)))
    }

    fn change(&self, spot: &Spot, with: SignIn<'_>, change: &KeyChange) -> Result<(), String> {
        let (home, _, _) = self.sign_in(spot, with, false)?;
        let (code, printed) = in_home(home, &change.command().text(), change.input().as_bytes());
        came(change.came(code, &printed))
    }
}

impl Reach for Servers {
    fn openssh(&self, spot: &Spot, with: SignIn<'_>) -> String {
        self.sign_in(spot, with, false).map(|(_, version, _)| version.to_string()).unwrap_or_default()
    }

    fn here(&self) -> String {
        self.here.to_string()
    }

    fn let_in(&self, spot: &Spot, with: SignIn<'_>, line: &str) -> Result<(), String> {
        self.change(spot, with, &KeyChange::let_in(Account::Own, line, Like::Line(with.line())).unwrap())
    }

    fn signs_in(&self, spot: &Spot, with: SignIn<'_>) -> Result<(), String> {
        match self.sign_in(spot, with, true)? {
            (_, _, true) => Ok(()),
            (_, _, false) => Err("another key was let in".to_string()),
        }
    }

    fn take_out(&self, spot: &Spot, with: SignIn<'_>, old: &str) -> Result<(), String> {
        self.change(spot, with, &KeyChange::take_out(old, with.line()).unwrap())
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
    Servers { homes, old_blob: blob(old_line), here: "OpenSSH_10.6p1" }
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

#[test]
fn a_file_gets_no_key_that_the_ssh_of_this_computer_cannot_read() {
    for here in ["OpenSSH_9.9p2, LibreSSL 3.3.6", ""] {
        let dir = TempDir::new("rotate-old-ssh-here");
        let (file, old_line) = old_file(dir.path());
        let reach = Servers { here, ..servers(dir.path(), &old_line, ("OpenSSH_10.6p2", New::LetIn)) };
        let done = replace_file(&reach, &RealFs, &file, &old_line, &spots()).unwrap();
        assert!(matches!(done.end, End::File { public_line, .. } if public_line.starts_with("ssh-ed25519 ")), "{here}");
    }
    // a key of the key store is read by the app itself
    let (dir, store) = (TempDir::new("rotate-old-ssh-kept"), MemoryKeyStore::new());
    let old = generate_in_store(&store, "web").unwrap();
    let reach = Servers { here: "", ..servers(dir.path(), old.public_line.as_deref().unwrap(), ("OpenSSH_10.6p2", New::LetIn)) };
    assert!(matches!(put_new_kept(&reach, &store, &old, &spots()).unwrap().end, End::Kept(new) if new.algorithm == "ssh-mldsa44-ed25519"));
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
    assert_eq!(own_ssh("-oProxyCommand=x", &file, Sent::Script(SIGNED_IN_SCRIPT)).unwrap_err(), "host");
}

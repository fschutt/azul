//! The two files of a backup host (`drive.json`, `credentials.json`, as AzDrive and `azctl key create
//! --backup-host` write them) from the login to the backups, against a stand-in that holds the key to
//! its folder as the storage nodes do: it takes a new object there and refuses everything else.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azul_storage::{
    ByteRange, Credentials, Drive, DriveError, ListPage, ListRequest, LocalDrive, ObjectInfo, Precondition,
};

use crate::{
    link::DriveLink,
    tools::login::place_lines,
    tools_harness::{mode_of, LocalOpener, Program, World},
    upload::{Handle, Opener},
};

const LINK: &str = r#"{
  "version": 1,
  "drive": "d_abc123",
  "endpoint": "https://s1.example.net",
  "region": "us-east-1",
  "bucket": "d-abc123",
  "path_style": true,
  "prefix": "backups/web1/",
  "rights": "wo"
}
"#;
const CREDENTIALS: &str = r#"{
  "access_key_id": "AZKTESTTESTTESTTEST",
  "secret_access_key": "not-a-real-secret",
  "expire": 9800000000
}
"#;

/// A drive behind a key that only adds below `folder`; what it refused is written down.
struct OnlyAdds {
    inner: LocalDrive,
    folder: String,
    refused: Arc<Mutex<Vec<String>>>,
}

impl OnlyAdds {
    fn no<T>(&self, what: &str, key: &str) -> Result<T, DriveError> {
        self.refused.lock().unwrap().push(format!("{what} {key}"));
        Err(DriveError::Denied { message: "AccessDenied".to_string() })
    }
}

impl Drive for OnlyAdds {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.no("list", &request.prefix)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.no("get", key)
    }
    fn get_range(&self, key: &str, _range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.no("get", key)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        if !key.starts_with(&self.folder) || self.inner.head(key).is_ok() {
            return self.no("put", key);
        }
        self.inner.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.no("delete", key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.no("head", key)
    }
    fn conditional_writes(&self) -> bool {
        true
    }
    fn put_if(&self, key: &str, bytes: &[u8], _condition: &Precondition) -> Result<Option<String>, DriveError> {
        self.put(key, bytes).map(|()| None)
    }
}

struct Open(OnlyAdds);

impl Handle for Open {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }
}

struct HostOpener {
    bucket: PathBuf,
    refused: Arc<Mutex<Vec<String>>>,
}

impl Opener for HostOpener {
    fn open(&self, link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(Open(OnlyAdds {
            inner: LocalDrive::new(self.bucket.clone()),
            folder: link.prefix.clone(),
            refused: Arc::clone(&self.refused),
        })))
    }
}

/// A server that got the two files and the public key.
fn host(name: &str, link: &str) -> (World, Arc<Mutex<Vec<String>>>, crate::tools_harness::Out) {
    let mut w = World::bare(name);
    let (_, public) = w.keygen("backups");
    w.parts.vars.remove("AZDRIVE_RECIPIENT");
    let refused: Arc<Mutex<Vec<String>>> = Arc::default();
    w.parts.opener = Box::new(HostOpener { bucket: w.bucket.clone(), refused: Arc::clone(&refused) });
    let creds = w.path("credentials.json");
    crate::tools::perm::write_file(&creds, CREDENTIALS.as_bytes(), 0o600, true).unwrap();
    let from = w.path("drive.json");
    crate::tools::perm::write_file(&from, link.as_bytes(), 0o600, true).unwrap();
    let words = [&from, &creds, &public].map(|p| p.display().to_string());
    let out = w.run(
        &["login", "--from-link", &words[0], "--credentials", &words[1], "--recipient", &words[2]],
        b"",
    );
    (w, refused, out)
}

fn stored(w: &World) -> Vec<String> {
    fn walk(root: &Path, at: &Path, into: &mut Vec<String>) {
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, into);
            } else {
                into.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(&w.bucket, &w.bucket, &mut found);
    // the note of the folder that plays the drive, no object of it
    found.retain(|name| name != ".azlin/cache");
    found.sort();
    found
}

#[test]
fn a_server_with_the_two_files_makes_backups_and_asks_for_nothing_else() {
    let (mut w, refused, out) = host("host-key", LINK);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("only adds backups"), "{}", out.stderr);
    assert!(refused.lock().unwrap().is_empty(), "the login asks a drive nothing it may not");
    let config = w.path("home/.config/azdrive/config");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("AZDRIVE_FOLDER=backups/web1\n") && !text.contains("PREFIX"), "{text}");
    assert_eq!(mode_of(&w.path("home/.config/azdrive/link.json")), 0o600);

    w.program("printer", Program { stdout: b"a dump".to_vec(), ..Program::default() });
    for _ in 0..2 {
        let out = w.run(&["backup", "command", "--set", "shop", "--", "printer"], b"");
        assert_eq!(out.code, 0, "{}", out.stderr);
        w.clock.advance(86_400);
    }
    let there = stored(&w);
    assert!(there.iter().filter(|n| n.ends_with(".azb")).count() >= 2, "{there:?}");
    assert!(there.iter().all(|n| n.starts_with("backups/web1/shop/")), "{there:?}");
    // it may ask how large an object is and hear no; a write or a delete that was refused is a fault
    let told: Vec<String> = refused.lock().unwrap().clone();
    assert!(told.iter().all(|r| r.starts_with("head ") || r.starts_with("list ")), "{told:?}");

    // the owner reads them from another computer, in the folder of that server
    w.parts.opener = Box::new(LocalOpener(w.bucket.clone()));
    let list = w.run(&["backup", "list", "shop", "--folder", "backups/web1"], b"");
    assert_eq!(list.code, 0, "{}", list.stderr);
}

#[test]
fn a_new_login_leaves_nothing_of_the_place_of_the_one_before() {
    let (mut w, _, out) = host("host-key-again", LINK);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let config = w.path("home/.config/azdrive/config");
    let creds = w.path("credentials.json").display().to_string();
    let from = w.path("next.json");
    let arg = from.display().to_string();
    let login = ["login", "--from-link", arg.as_str(), "--credentials", creds.as_str()];
    let write = |prefix: &str| {
        let text = LINK.replace("backups/web1/", prefix);
        crate::tools::perm::write_file(&from, text.as_bytes(), 0o600, true).unwrap();
    };
    write("servers/a/");
    assert_eq!(w.run(&login, b"").code, 0);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("AZDRIVE_PREFIX=servers/a/\n") && !text.contains("FOLDER"), "{text}");
    // what the user wrote below it is still there after the next key
    let ping = "AZDRIVE_PING_URL=https://ping.example/web1";
    let edited = format!("{text}{ping}\n");
    crate::tools::perm::write_file(&config, edited.as_bytes(), 0o600, true).unwrap();
    write("servers/b/");
    assert_eq!(w.run(&login, b"").code, 0);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("AZDRIVE_PREFIX=servers/b/\n") && text.contains(ping), "{text}");
    assert!(!text.contains("servers/a/"), "{text}");
    assert_eq!(mode_of(&config), 0o600, "the address is a secret");
    std::fs::write(&config, text.replace(ping, "")).unwrap();
    write("backups/");
    assert_eq!(w.run(&login, b"").code, 0);
    assert!(!config.exists(), "backups/ is where backups go anyway");
}

#[test]
fn the_place_of_the_backups_follows_the_folder_of_the_key() {
    let ok = |held: &str, asked: &str| place_lines(held, asked).map_err(|f| f.message);
    let one = |name: &'static str, value: &str| Ok(vec![(name, value.to_string())]);
    assert_eq!(ok("", ""), Ok(vec![]));
    assert_eq!(ok("", "team/"), one("AZDRIVE_PREFIX", "team/"));
    assert_eq!(ok("backups/", ""), Ok(vec![]));
    assert_eq!(ok("backups/web1/", ""), one("AZDRIVE_FOLDER", "backups/web1"));
    assert_eq!(ok("backups/web1", ""), one("AZDRIVE_FOLDER", "backups/web1"));
    assert_eq!(ok("backups2/", ""), one("AZDRIVE_PREFIX", "backups2/"));
    assert_eq!(ok("backups/web1/", "backups/web1/db/"), one("AZDRIVE_PREFIX", "backups/web1/db/"));
    for asked in ["backups/", "backups/web2/", "team/", "backups/web1x/"] {
        assert!(ok("backups/web1/", asked).is_err(), "{asked}");
    }
}

use super::*;

/// Cheap to open: the tests are about the file, not about how long a guess takes.
const CHEAP: Cost = Cost {
    memory_kib: 8,
    passes: 1,
};

#[test]
fn the_root_key_comes_back_with_its_passphrase_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eu1-root.key");
    let made = make(&path, "correct horse", CHEAP).unwrap();
    assert_eq!(open_with(&path, "correct horse").unwrap().id(), made.id());

    let e = open_with(&path, "correct house").unwrap_err().to_string();
    assert!(e.contains("wrong passphrase"), "{e}");
    let sealed = std::fs::read(&path).unwrap();
    let secret = hex::encode(made.seed());
    assert!(!sealed.windows(32).any(|w| w == made.seed().as_slice()));
    assert!(!String::from_utf8_lossy(&sealed).contains(&secret));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "others can read it: {mode:o}");
    }
}

/// The name beside the secret catches a file whose secret was put together by hand.
#[test]
fn a_secret_under_the_name_of_another_root_key_is_refused() {
    let (one, other) = (RootKey::generate().unwrap(), RootKey::generate().unwrap());
    let text = text_of(&one);
    assert_eq!(read(&text).unwrap().id(), one.id());
    let mixed = text.replace(&one.id().to_string(), &other.id().to_string());
    assert!(read(&mixed).is_err());
    assert!(read("azlin-release-seed-1 a b").is_err());
}

#[test]
fn only_the_local_cluster_keeps_its_root_key_on_this_computer() {
    for env in ["live", "trial", "customer"] {
        assert!(of_local_cluster(env).is_err(), "{env}");
    }
    let dir = tempfile::tempdir().unwrap();
    let first = of_local_cluster_in(dir.path()).unwrap();
    let again = of_local_cluster_in(dir.path()).unwrap();
    assert_eq!(first.id(), again.id());
    // a file that does not read is no missing one: nothing is made in its place
    std::fs::write(local_path(dir.path()), "x").unwrap();
    assert!(of_local_cluster_in(dir.path()).is_err());
    assert_eq!(std::fs::read(local_path(dir.path())).unwrap(), b"x");
}

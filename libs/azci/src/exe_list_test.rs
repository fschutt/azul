use super::*;
use crate::scratch::Scratch;

fn store(name: &str) -> Scratch {
    let path = std::env::temp_dir().join(format!("azci-exe-list-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn one(id: &str, name: &str) -> Allowed {
    Allowed { id: id.to_string(), name: name.to_string() }
}

#[test]
fn nobody_is_allowed_until_somebody_is_and_the_id_counts() {
    let root = store("ids");
    assert_eq!(admit(&root, "aa"), Err(No::Off));
    add(&root, one("aa", "mac")).unwrap();
    assert_eq!(admit(&root, "aa"), Ok(()));
    assert_eq!(admit(&root, "bb"), Err(No::Sender));
    assert_eq!(admit(&root, "mac"), Err(No::Sender));
    assert_eq!(admit(&root, ""), Err(No::Sender));
    // once more under a new name: one line
    add(&root, one("aa", "macbook")).unwrap();
    assert_eq!(read(&root).unwrap(), [one("aa", "macbook")]);
    assert!(text(&root).contains("macbook"));
    assert_eq!(remove(&root, "mac").unwrap(), []);
    assert_eq!(remove(&root, "macbook").unwrap(), [one("aa", "macbook")]);
    assert_eq!(admit(&root, "aa"), Err(No::Off));
}

#[cfg(unix)]
#[test]
fn a_list_that_others_can_change_allows_nobody() {
    use std::os::unix::fs::PermissionsExt;
    let root = store("mode");
    add(&root, one("aa", "mac")).unwrap();
    let file = path(&root);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(matches!(admit(&root, "aa"), Err(No::List(_))));
    assert!(add(&root, one("bb", "x")).is_err());
    let real = root.join("real");
    std::fs::rename(&file, &real).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    assert!(matches!(admit(&root, "aa"), Err(No::List(_))));
}

use azlin_node_setup::server::testing::BootPartition;

use super::*;

const SECRET: &str = "a-secret-of-this-server";

fn node() -> NodeJson {
    let text = format!(
        r#"{{"v":1,"join_code":"azlin-join-v1:{SECRET}","net":[{{"card":"96:00:03:a1:b2:c3","dhcp":true,"fixed":[{{"addr":"2001:db8:7::1/64","gw":"fe80::1"}}]}}],"dns":["9.9.9.9"]}}"#
    );
    serde_json::from_str(&text).unwrap()
}

/// A volume with this text as its file.
fn volume(file: &[u8]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let at = root.path().join(FILE);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, file).unwrap();
    root
}

#[test]
fn what_the_set_up_writes_the_node_reads() {
    let node = node();
    // the name and the length as the image has them, written out: both programs could change together, and the image would stay
    let file = BootPartition::with(&node).file("azlin/node.json", 4096);
    let root = volume(&file.expect("the set-up keeps the name and the length of the file"));
    assert_eq!(on(root.path()), Invitation::Here(Box::new(node)));
}

#[test]
fn an_image_without_settings_is_no_invitation() {
    assert_eq!(on(volume(&[b' '; MOST]).path()), Invitation::NotYet);
    assert_eq!(on(volume(b"").path()), Invitation::NotYet);
    assert_eq!(on(tempfile::tempdir().unwrap().path()), Invitation::NotYet);
}

/// The answer goes to the screen of the server.
#[test]
fn a_refused_file_is_not_shown() {
    let unknown = format!(r#"{{"v":1,"join_code":"azlin-join-v1:{SECRET}","{SECRET}":1}}"#);
    let long = vec![b' '; MOST + 1];
    for file in [unknown.as_bytes(), &unknown.as_bytes()[..40], &long] {
        match on(volume(file).path()) {
            Invitation::Refused(why) => assert!(why.contains(FILE) && !why.contains(SECRET), "{why}"),
            found => panic!("{found:?}"),
        }
    }
}

/// A link could show the node a file of its own system.
#[cfg(unix)]
#[test]
fn a_link_is_no_invitation() {
    let root = volume(b"");
    let at = root.path().join(FILE);
    let other = root.path().join("other");
    std::fs::write(&other, serde_json::to_vec(&node()).unwrap()).unwrap();
    std::fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink(&other, &at).unwrap();
    assert!(matches!(on(root.path()), Invitation::Refused(_)));
}

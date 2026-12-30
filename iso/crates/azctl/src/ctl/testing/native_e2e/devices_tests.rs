//! The judgements of the test about a signed-in device.

use super::*;

#[test]
fn only_a_refusal_with_the_right_reason_is_one() {
    let came = |why| Came::NotDone {
        why,
        text: String::new(),
    };
    let out = [Why::SignedOut];
    assert_eq!(refused("ls", &came(Why::SignedOut), &out), Ok(()));
    // a line that is broken refuses everybody, and says nothing about the device
    assert!(refused("ls", &came(Why::Other), &out).is_err());
    assert!(refused("ls", &came(Why::Unfinished), &out).is_err());
    assert!(refused("ls", &Came::Done(serde_json::json!({"ok": true})), &out).is_err());
    assert!(refused("ls", &Came::Killed, &out).is_err());
}

#[test]
fn a_file_that_did_not_go_over_the_line_is_noticed() {
    let place = std::env::temp_dir().join(format!("azctl-went-{}", std::process::id()));
    tree::write(&place, "a.bin", ByteSize::kb(70), "a").unwrap();
    let tree = Tree::of(&place).unwrap();
    std::fs::remove_dir_all(&place).unwrap();
    assert!(went_over("up", tree.bytes(), &tree).is_ok());
    assert!(went_over("up", tree.bytes() - 1, &tree).is_err());
}

#[tokio::test]
async fn whoever_comes_to_the_old_door_is_counted() {
    let old = OldDoor::open().await.unwrap();
    assert_eq!(old.nobody_came(), Ok(()));
    let mut visitor = tokio::net::TcpStream::connect(old.address()).await.unwrap();
    // the door closes the line, so the visitor hears the end of it
    let mut none = [0; 1];
    let heard = tokio::io::AsyncReadExt::read(&mut visitor, &mut none).await;
    assert!(!matches!(heard, Ok(1..)));
    assert!(old.nobody_came().is_err());
}

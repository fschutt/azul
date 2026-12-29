use super::*;
use crate::help::Folder;

fn left(part: &str, condition: Condition) -> Left {
    Left { kind: PartKind::Site, part: part.to_string(), condition, from: "1.0".to_string(), to: "1.1".to_string(), why: "both ways failed".to_string() }
}

#[test]
fn the_same_part_left_twice_is_one_file_and_open_again_takes_it_away() {
    let root = Folder::new();
    let folder = root.0.join("left");
    leave(&folder, &left("shop", Condition::Closed)).unwrap();
    leave(&folder, &left("shop", Condition::NeedsLook)).unwrap();
    leave(&folder, &left("blog/../../etc", Condition::Closed)).unwrap();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2, "a name is never a path");
    open_again(&folder, PartKind::Site, "shop").unwrap();
    open_again(&folder, PartKind::Site, "shop").unwrap();
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn a_sentence_of_another_minute_is_no_news_and_another_condition_is() {
    let closed = left("shop", Condition::Closed);
    assert!(Left { why: "at 12:01".to_string(), ..closed.clone() }.is_known_from(&closed));
    assert!(!left("shop", Condition::NeedsLook).is_known_from(&closed));
    assert_eq!(closed.sentence(), "site shop is closed after an update from 1.0 to 1.1: both ways failed");
}

#[cfg(target_os = "linux")]
#[test]
fn only_a_small_plain_file_of_the_right_account_in_the_known_form_is_taken() {
    use std::os::unix::fs::{symlink, MetadataExt};

    let root = Folder::new();
    let folder = root.0.join("left");
    let owner = fs::metadata(&root.0).unwrap().uid();
    let places = |owner| [Place { folder: folder.clone(), owner }];
    assert_eq!(look(&places(owner)), Found::default());

    let long = Left { why: "é".repeat(1_000), ..left("shop", Condition::Closed) };
    leave(&folder, &long).unwrap();
    let found = look(&places(owner));
    assert_eq!((found.left.len(), found.not_read), (1, 0), "a long text is cut when it is written");
    assert_eq!(look(&places(owner + 1)), Found { left: vec![], not_read: 1 }, "the file of another account");

    let file = file_of(&folder, PartKind::Site, "shop");
    let elsewhere = root.0.join("elsewhere.json");
    fs::rename(&file, &elsewhere).unwrap();
    symlink(&elsewhere, &file).unwrap();
    assert_eq!(look(&places(owner)).not_read, 1, "a link");
    fs::remove_file(&file).unwrap();
    fs::hard_link(&elsewhere, &file).unwrap();
    assert_eq!(look(&places(owner)).not_read, 1, "a second name of a file");
    fs::remove_file(&file).unwrap();

    let text = serde_json::to_string(&left("shop", Condition::Closed)).unwrap();
    for (odd, what) in [
        (text.replace("closed", "exploded"), "a condition that nobody knows"),
        (text.replacen('{', r#"{"more":1,"#, 1), "a field that nobody knows"),
        (text.replace("shop", "blog"), "a file with the name of another part"),
        (text.replace("both ways failed", &"x".repeat(MOST_WHY + 1)), "a text that is too long"),
        (format!("{text}{}", " ".repeat(5_000)), "a file that is too large"),
    ] {
        fs::write(&file, odd).unwrap();
        assert_eq!(look(&places(owner)), Found { left: vec![], not_read: 1 }, "{what}");
    }
    fs::write(&file, text).unwrap();
    assert_eq!(look(&places(owner)).left, [left("shop", Condition::Closed)]);
}

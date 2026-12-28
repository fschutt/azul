//! A try counts for the azci, the start of the machine, the system and the settings it was made with, and an act that got through counts for all.

use super::*;
use crate::scratch::Scratch;

fn key() -> Key {
    Key { azci: "a".to_string(), boot: "b".to_string(), system: "s".to_string(), settings: "x".to_string(), machine: None }
}

fn tried(first: Tried, second: Tried) -> Trial {
    Trial::new(key(), 7, BTreeMap::from([(Act::ReadKeyFile, first), (Act::Ping, second)]))
}

static WANTED: [Act; 2] = [Act::ReadKeyFile, Act::Ping];

#[test]
fn a_lock_stands_only_for_the_key_it_was_tried_with() {
    let result = tried(Tried::Refused, Tried::Refused);
    assert_eq!(result.up(&key(), &WANTED), Up::Stands);
    let parts = MachineParts { firecracker: "f".to_string(), guest_kernel: "k".to_string() };
    for other in [
        Key { azci: "2".to_string(), ..key() },
        Key { boot: "2".to_string(), ..key() },
        Key { system: "2".to_string(), ..key() },
        Key { settings: "2".to_string(), ..key() },
        Key { machine: Some(parts), ..key() },
    ] {
        assert_eq!(result.up(&other, &WANTED), Up::Untried, "{other:?}");
        assert_eq!(tried(Tried::Refused, Tried::GotOut).up(&other, &WANTED), Up::Fault, "a new start of the machine mends no lock");
    }
    assert_eq!(tried(Tried::Refused, Tried::NotTried).up(&key(), &WANTED), Up::Untried);
    assert_eq!(result.up(&key(), &[Act::ReadKeyFile, Act::OpenDisk]), Up::Untried, "an act of which nothing is known");
    assert_eq!(result.up(&key(), &[]), Up::Untried);
}

#[test]
fn a_result_is_read_as_it_was_written_and_a_broken_one_is_untried() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/lock-tries-{}", std::process::id())));
    fs::create_dir_all(&*root).unwrap();
    assert_eq!((read(&root, Wall::Box), up(&root, Wall::Box, &key(), &WANTED)), (Ok(None), Up::Untried));
    let result = tried(Tried::Refused, Tried::Refused);
    write(&root, Wall::Box, &result).unwrap();
    assert_eq!((read(&root, Wall::Box), up(&root, Wall::Box, &key(), &WANTED)), (Ok(Some(result)), Up::Stands));
    assert_eq!(read(&root, Wall::Account), Ok(None), "each lock has a file of its own");
    let file = root.join("lock-tries/box.json");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"ReadKeyFile\": \"refused\""), "{text}");
    for broken in [text.replace("\"version\": 1", "\"version\": 2"), text.replace("refused", "maybe"), "{".to_string()] {
        fs::write(&file, broken).unwrap();
        assert!(read(&root, Wall::Box).is_err());
        assert_eq!(up(&root, Wall::Box, &key(), &WANTED), Up::Untried);
    }
}

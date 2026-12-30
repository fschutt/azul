//! What a computer remembers.

use azul_storage::testing::TempDir;

use super::*;
use crate::testkit::{root, Keys};

fn seen(key: u64, issued: u64, version: &str) -> Marks {
    Marks {
        root: Some(RootPin::of(1, &root().public())),
        key,
        issued,
        document_level: 0,
        version: version.into(),
    }
}

/// The marks of `app` below `dir`.
fn place(dir: &Path, app: &str, channel: &str) -> Place {
    Place::new(&dir.join(".updates"), &dir.join(app).join("state"), channel)
}

#[test]
fn the_marks_only_go_up_and_the_channels_have_their_own() {
    let dir = TempDir::new("marks");
    let (stable, beta) = (
        place(dir.path(), "azwriter", "stable"),
        place(dir.path(), "azwriter", "beta"),
    );
    assert_eq!(Marks::read(&stable), Ok(Marks::default()), "a first run");
    seen(2, 500, "0.3.0").raise(&stable).unwrap();
    assert_eq!(Marks::read(&stable), Ok(seen(2, 500, "0.3.0")));
    let kept = seen(1, 400, "0.2.9").raise(&stable).unwrap();
    assert_eq!(kept, seen(2, 500, "0.3.0"));
    assert_eq!(Marks::read(&stable), Ok(kept));
    seen(3, 450, "").raise(&stable).unwrap();
    assert_eq!(Marks::read(&stable), Ok(seen(3, 500, "0.3.0")));
    // the beta: the keys are the same, the date and the version are its own
    assert_eq!(
        Marks::read(&beta),
        Ok(Marks {
            issued: 0,
            version: String::new(),
            ..seen(3, 0, "")
        })
    );
    seen(3, 900, "0.4.0-beta.1").raise(&beta).unwrap();
    assert_eq!(
        Marks::read(&stable).unwrap().version,
        "0.3.0",
        "leaving the beta is no step back"
    );
    // a new root is taken, an old one is not
    let second = RootPin::of(2, &Keys::new(2).public());
    Marks {
        root: Some(second.clone()),
        ..Marks::default()
    }
    .raise(&stable)
    .unwrap();
    seen(1, 1, "").raise(&stable).unwrap();
    assert_eq!(Marks::read(&beta).unwrap().root, Some(second));
}

/// A list named the level 2. The next one, of an older day or without a level, takes it back from nobody.
#[test]
fn the_level_of_documents_only_goes_up_and_is_no_field_before_there_is_one() {
    let dir = TempDir::new("marks-level");
    let (writer, notes) = (
        place(dir.path(), "azwriter", "stable"),
        place(dir.path(), "aznotes", "stable"),
    );
    seen(2, 500, "0.3.0").raise(&writer).unwrap();
    let file = std::fs::read_to_string(writer.list_file()).unwrap();
    assert!(!file.contains("document_level"), "there is no level yet: {file}");

    let named = |level: u16| Marks {
        document_level: level,
        ..seen(2, 500, "")
    };
    named(2).raise(&writer).unwrap();
    assert_eq!(Marks::read(&notes), Ok(named(2)), "the same day, and for the other apps too");
    named(0).raise(&notes).unwrap();
    assert_eq!(Marks::read(&notes), Ok(named(2)));
    let beta = place(dir.path(), "azwriter", "beta");
    assert_eq!(Marks::read(&beta).unwrap().document_level, 0, "a channel has its own lists");
}

/// One list stands for all apps: a key that one of them saw replaced is replaced for the next one, and so is an old list.
#[test]
fn what_one_app_saw_of_the_list_counts_for_the_others() {
    let dir = TempDir::new("marks-shared");
    let (writer, sheets) = (
        place(dir.path(), "azwriter", "stable"),
        place(dir.path(), "azsheets", "stable"),
    );
    seen(2, 500, "0.3.0").raise(&writer).unwrap();
    assert_eq!(Marks::read(&sheets), Ok(seen(2, 500, "")));
    // the uninstall of one app takes nothing of it along
    std::fs::remove_dir_all(dir.path().join("azwriter")).unwrap();
    assert_eq!(Marks::read(&sheets), Ok(seen(2, 500, "")));
    assert_eq!(Marks::read(&writer), Ok(seen(2, 500, "")));
}

#[test]
fn marks_that_cannot_be_read_are_no_fresh_start_and_are_not_written_over() {
    let dir = TempDir::new("marks-damaged");
    let state = place(dir.path(), "azwriter", "stable");
    seen(2, 500, "0.3.0").raise(&state).unwrap();
    for (file, texts) in [
        (
            state.version_file(),
            vec![
                "",
                "{",
                "[]",
                r#"{"version": 3}"#,
                r#"{"version": "../x"}"#,
                r#"{"highest_seen": "9"}"#,
                "{}",
            ],
        ),
        (
            state.list_file(),
            vec![
                "",
                "[]",
                r#"{"issued": "500"}"#,
                r#"{"issued": -1}"#,
                r#"{"document_height": 2}"#,
            ],
        ),
        (
            state.keys_file(),
            vec![
                "",
                r#"{"key": -1}"#,
                r#"{"key": 2, "root": "junk"}"#,
                r#"{"root": null}"#,
            ],
        ),
    ] {
        let good = std::fs::read(&file).unwrap();
        for text in texts {
            std::fs::write(&file, text).unwrap();
            assert_eq!(
                Marks::read(&state).unwrap_err().why,
                Why::Record,
                "{text:?}"
            );
            assert_eq!(
                seen(9, 9, "9.0").raise(&state).unwrap_err().why,
                Why::Record,
                "{text:?}"
            );
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                text,
                "the damaged file stays"
            );
        }
        std::fs::write(&file, vec![b' '; 100_000]).unwrap();
        assert_eq!(
            Marks::read(&state).unwrap_err().why,
            Why::Record,
            "a huge file"
        );
        std::fs::write(&file, good).unwrap();
    }
    assert_eq!(Marks::read(&state), Ok(seen(2, 500, "0.3.0")));
}

/// A newer version kept more in each of the three files, and the person went back to this one. It goes on with its updates, and the newer one finds
/// its fields again.
#[test]
fn what_a_newer_version_keeps_in_the_files_stops_nothing_and_stays() {
    let dir = TempDir::new("marks-newer");
    let state = place(dir.path(), "azwriter", "stable");
    seen(2, 500, "0.3.0").raise(&state).unwrap();
    let files = [state.keys_file(), state.list_file(), state.version_file()];
    let read = |path: &PathBuf| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let newer = serde_json::json!({"level": 3, "of": ["a", "b"]});
    for path in &files {
        let mut value = read(path);
        value["from_a_newer_version"] = newer.clone();
        std::fs::write(path, value.to_string()).unwrap();
    }
    assert_eq!(Marks::read(&state), Ok(seen(2, 500, "0.3.0")));
    seen(3, 600, "0.3.1").raise(&state).unwrap();
    assert_eq!(Marks::read(&state), Ok(seen(3, 600, "0.3.1")));
    for path in &files {
        assert_eq!(read(path)["from_a_newer_version"], newer, "{path:?}");
    }
}

/// The app and AzWorkspace write at once: no mark is lost.
#[test]
fn two_that_write_at_once_lose_no_mark() {
    let dir = TempDir::new("marks-race");
    let state = place(dir.path(), "azwriter", "stable");
    std::thread::scope(|threads| {
        for worker in 0..4u64 {
            let state = &state;
            threads.spawn(move || {
                for i in 0..25u64 {
                    let n = i * 4 + worker;
                    seen(n, 1000 + n, &format!("1.0.{n}")).raise(state).unwrap();
                }
            });
        }
    });
    assert_eq!(Marks::read(&state), Ok(seen(99, 1099, "1.0.99")));
}

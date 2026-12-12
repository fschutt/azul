//! The git configuration file: read, written beside and renamed, capped.

use std::path::PathBuf;

use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azforge-gitconfig-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    dir
}

#[test]
fn a_missing_file_is_an_empty_text() {
    let dir = folder("missing");
    assert_eq!(ConfigFile::in_home(&dir).read(), Ok(String::new()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_written_reads_back_and_leaves_no_second_file() {
    let dir = folder("write");
    let file = ConfigFile::in_home(&dir);
    file.write("[user]\n\tname = Mia\n").expect("written");
    assert_eq!(file.read().as_deref(), Ok("[user]\n\tname = Mia\n"));
    let block = proposal(&["https://github.com"], false);
    let next = apply(&file.read().expect("read"), &block);
    file.write(&next).expect("written again");
    let text = file.read().expect("read");
    assert!(text.starts_with("[user]"));
    assert!(detect(&text).azlin_for("https://github.com"));
    let names: Vec<String> = std::fs::read_dir(&dir)
        .expect("listing")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec![String::from(".gitconfig")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_over_the_cap_is_left_alone_with_a_diagnostic() {
    let dir = folder("cap");
    let file = ConfigFile::in_home(&dir);
    let big = "#".repeat(usize::try_from(MAX_CONFIG_BYTES).unwrap_or(0) + 1);
    std::fs::write(dir.join(".gitconfig"), big).expect("written");
    assert!(matches!(file.read(), Err(ForgeError::Limit(_))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_is_not_there_is_a_store_error_on_write() {
    let dir = folder("nowhere");
    let file = ConfigFile::at(dir.join("no-such-folder").join(".gitconfig"));
    assert!(matches!(file.write("x"), Err(ForgeError::Store(_))));
    let _ = std::fs::remove_dir_all(&dir);
}

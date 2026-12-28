//! What a request becomes before a system's dialog gets it, and what its answer becomes.

use super::*;

/// A name that `osascript` would run as a command when it stands in the text of a script.
const HOSTILE: &str = r#"alias (do shell script (character id {111, 112, 101, 110}))"#;

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_name_that_looks_like_a_script_stays_a_name() {
    let start = start_of(Some(HOSTILE));
    assert_eq!(start.name.as_deref(), Some(HOSTILE));
    assert_eq!(start.folder, None);
}

/// Up to December 2026 the crate `tfd` put the name of an attachment into the text of an `osascript` call. No code of the dialogs may
/// start a script interpreter, and no crate may do it for them.
#[test]
fn no_dialog_is_made_with_a_script() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the repository");
    for manifest in ["layout/Cargo.toml", "dll/Cargo.toml"] {
        let text = std::fs::read_to_string(root.join(manifest)).expect(manifest);
        for crate_name in ["tfd", "rfd", "native-dialog", "tinyfiledialogs"] {
            let named = text.lines().any(|l| l.starts_with(&format!("{crate_name} =")));
            assert!(!named, "{manifest} brings {crate_name}");
        }
    }
    let mut looked_at = 0;
    for folder in ["layout/src/desktop", "dll/src/desktop/extra/file_picker"] {
        for file in std::fs::read_dir(root.join(folder)).expect(folder) {
            let path = file.expect("a file").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !name.ends_with(".rs") || name.ends_with("_test.rs") {
                continue;
            }
            looked_at += 1;
            let code = std::fs::read_to_string(&path).expect("text");
            for interpreter in ["osascript", "osacompile", "powershell", "cmd.exe", "\"sh\"", "/bin/sh"] {
                let started = code
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .any(|l| l.to_ascii_lowercase().contains(interpreter));
                assert!(!started, "{} starts {interpreter}", path.display());
            }
        }
    }
    assert!(looked_at >= 8, "only {looked_at} files");
}

#[test]
fn a_location_is_a_folder_or_a_folder_and_a_name_or_a_name() {
    let folder = std::env::temp_dir().canonicalize().expect("the temp folder");
    let text = folder.to_string_lossy().into_owned();
    assert_eq!(start_of(Some(&text)), Start { folder: Some(folder.clone()), name: None });
    let file = folder.join("a.pdf");
    assert_eq!(start_of(file.to_str()), Start { folder: Some(folder), name: Some("a.pdf".to_string()) });
    assert_eq!(start_of(Some("a.pdf")), Start { folder: None, name: Some("a.pdf".to_string()) });
    assert_eq!(start_of(Some("")), Start::default());
    assert_eq!(start_of(None), Start::default());
}

#[test]
fn a_type_is_written_in_three_ways_and_means_the_same() {
    assert_eq!(endings(&strings(&["png", ".jpg", "*.gif", "*.tar.gz"])), strings(&["png", "jpg", "gif", "tar.gz"]));
}

#[test]
fn a_star_and_a_type_without_an_ending_show_every_file() {
    assert!(type_filters(&strings(&["*.png", "*.*"])).is_empty());
    assert!(type_filters(&strings(&["*"])).is_empty());
    assert!(type_filters(&[]).is_empty());
    let mixed = strings(&["image/png", "*.jpg"]);
    assert_eq!(
        type_filters(&mixed),
        [TypeFilter::Mime("image/png".to_string()), TypeFilter::Ending("jpg".to_string())]
    );
    assert!(endings(&mixed).is_empty(), "a Mac and Windows cannot show image/png, so they hide no file");
}

#[test]
fn the_address_of_a_file_becomes_its_path() {
    assert_eq!(path_of_file_uri("file:///home/me/a%20b%25.txt").as_deref(), Ok("/home/me/a b%.txt"));
    assert_eq!(path_of_file_uri("file://localhost/tmp/x").as_deref(), Ok("/tmp/x"));
    assert_eq!(path_of_file_uri("file:///tmp/%C3%BC").as_deref(), Ok("/tmp/\u{fc}"));
    assert_eq!(path_of_file_uri("file:///tmp/100%").as_deref(), Ok("/tmp/100%"));
    assert_eq!(path_of_file_uri("file:///tmp/%+1").as_deref(), Ok("/tmp/%+1"));
}

#[test]
fn an_address_that_is_no_file_here_is_a_failure_with_a_sentence() {
    assert!(path_of_file_uri("file://server/share/x").is_err());
    assert!(path_of_file_uri("https://example.com/x").is_err());
    assert!(path_of_file_uri("file:///tmp/%FF").unwrap_err().contains("UTF-8"));
}

#[test]
fn a_dialog_that_ends_without_an_answer_has_failed() {
    let (reply, dialog) = pending::<u8>();
    assert_eq!(dialog.poll(), None);
    drop(reply);
    assert!(matches!(dialog.poll(), Some(DialogAnswer::Failed(_))));
}

#[test]
fn a_missing_dialog_is_not_a_cancel() {
    assert_eq!(DialogAnswer::<u8>::Cancelled.into_result(), Ok(None));
    assert_eq!(DialogAnswer::<u8>::NoDialog("none here".to_string()).into_result(), Err("none here".to_string()));
    assert_eq!(DialogAnswer::<u8>::Failed("broken".to_string()).into_result(), Err("broken".to_string()));
    assert_eq!(DialogAnswer::Chosen(1).map(|n| n + 1), DialogAnswer::Chosen(2));
}

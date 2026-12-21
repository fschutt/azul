use super::*;

const MEET: [&str; 5] =
    ["com.azul.azmeet", "com.azul.azmeet-macos", "com.azul.azmeet-macos-intel", "com.azul.azmeet-linux", "com.azul.azmeet-windows"];

#[test]
fn a_program_that_got_its_id_knows_the_ones_it_ran_under() {
    let packaged = AppIdentity::declared("io.azlin.meet", "/Applications/Azlin Meet.app/Contents/MacOS/AzMeet");
    assert_eq!(earlier_ids_of(&packaged), MEET);
    // the download of a system asks for its own old name first
    let bare = AppIdentity::declared("io.azlin.meet", "/home/a/Downloads/AzMeet-linux");
    assert_eq!(earlier_ids_of(&bare)[..2], ["com.azul.azmeet-linux", "com.azul.azmeet"]);
    let intel = AppIdentity::declared("io.azlin.meet", "AzMeet-macos-intel");
    assert_eq!(earlier_ids_of(&intel)[..2], ["com.azul.azmeet-macos-intel", "com.azul.azmeet"]);
    assert_eq!(earlier_ids_of(&intel).len(), 5, "each once");
    let windows = AppIdentity::declared("io.azlin.meet", "C:\\Users\\a\\AzMeet-windows.exe");
    assert_eq!(earlier_ids_of(&windows)[0], "com.azul.azmeet-windows");
}

/// A second download, or a person who renamed the file: the ids of the release are asked whatever the file is called now.
#[test]
fn the_name_of_the_file_does_not_decide_what_is_asked() {
    for file in ["AzMeet-linux (1)", "/home/a/bin/meet", "C:\\Tools\\Meet.exe", ""] {
        let ids = earlier_ids_of(&AppIdentity::declared("io.azlin.meet", file));
        for id in MEET {
            assert!(ids.iter().any(|known| known == id), "{file:?}: {id} is not in {ids:?}");
        }
    }
}

#[test]
fn an_app_that_had_another_name_of_its_own_knows_that_one_too() {
    let notes = AppIdentity::declared("io.azlin.notes", "AzNotes");
    assert!(earlier_ids_of(&notes).contains(&"org.azul.AzNotes".to_string()));
    let passwords = AppIdentity::declared("io.azlin.passwords", "Passwords");
    assert!(earlier_ids_of(&passwords).contains(&"org.azul.AzPasswordManager".to_string()));
}

#[test]
fn a_program_that_is_not_ours_asks_for_the_id_of_its_own_file_only() {
    assert!(earlier_ids_of(&AppIdentity::from_executable("AzMeet")).is_empty());
    assert_eq!(earlier_ids_of(&AppIdentity::declared("org.example.Editor", "editor")), ["com.azul.editor"]);
    assert!(earlier_ids_of(&AppIdentity::declared("com.azul.editor", "editor")).is_empty(), "the id of today is no earlier one");
}

/// The table against the `app.toml` of each app: an id or a program that changes there must change here.
#[test]
fn the_table_names_the_apps_as_their_app_toml_does() {
    let apps = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps");
    let files: Vec<String> = std::fs::read_dir(apps)
        .expect("apps/")
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("app.toml")).ok())
        .collect();
    for (id, program, _) in RELEASED_AS {
        let (id, program) = (format!("bundle_id = \"{id}\""), format!("package = \"{program}\""));
        assert!(files.iter().any(|text| text.contains(&id) && text.contains(&program)), "{id}, {program}");
    }
}

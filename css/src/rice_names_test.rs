use super::*;

fn file(theme: &str, version: &str, path: &str, state: RiceFileState) -> RiceFileStatus {
    RiceFileStatus {
        path: AzString::from(path.to_string()),
        theme: AzString::from(theme.to_string()),
        version: AzString::from(version.to_string()),
        app: AzString::default(),
        requires: AzString::default(),
        requires_check: AzString::default(),
        note: AzString::default(),
        first_rule: 0,
        rule_count: 1,
        live_rules: 1,
        inert_rules: 0,
        state,
        priority: RicePriority::App,
        rule_priority: 0,
        per_app: false,
        requires_ok: true,
    }
}

#[test]
fn a_crash_dump_names_each_theme_once_and_no_folder_of_the_person() {
    let files = [
        file("nord", "1.2", "/home/ada/.azul/css/nord/a.css", RiceFileState::Applied),
        file("nord", "1.2", "/home/ada/.azul/css/nord/b.css", RiceFileState::Applied),
        file("dark", "", "/home/ada/.azul/css/dark/a.css", RiceFileState::Applied),
        file("", "", "/home/ada/.azul/css/mine.css", RiceFileState::Applied),
        file("", "", "C:\\Users\\ada\\.azul\\css\\hers.css", RiceFileState::Applied),
        file("other", "", "/home/ada/.azul/css/other/a.css", RiceFileState::OtherApp),
    ];
    assert_eq!(names_of_applied(&files), ["nord 1.2", "dark", "mine.css", "hers.css"]);
}

/// The crash can be in the loader itself, on the thread that holds the lock.
#[test]
fn it_does_not_wait_for_the_loader() {
    let _held = PROCESS.lock();
    assert_eq!(loaded_file_names(), Vec::<String>::new());
}

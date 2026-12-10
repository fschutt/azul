use super::*;
use crate::actions::Action;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azcode-repo-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

fn repository(dir: &Path, remote: Option<&str>) {
    std::fs::create_dir_all(dir.join(".git")).expect("git dir");
    let config = match remote {
        Some(url) => format!("[remote \"origin\"]\n\turl = {url}\n"),
        None => String::from("[core]\n\tbare = false\n"),
    };
    std::fs::write(dir.join(".git/config"), config).expect("config");
}

#[test]
fn no_folder_is_why_the_page_has_nothing_to_show() {
    assert_eq!(open_place(None).err(), Some(Why::NoFolder));
}

#[test]
fn a_repository_without_a_remote_or_with_one_that_is_no_forge_says_so() {
    let dir = scratch("remote");
    repository(&dir, None);
    assert_eq!(open_place(Some(&dir)).err(), Some(Why::NoRemote));
    repository(&dir, Some("https://example.org/only-one-segment"));
    assert_eq!(open_place(Some(&dir)).err(), Some(Why::NotAForge));
    repository(&dir, Some("ftp://example.org/a/b"));
    assert_eq!(open_place(Some(&dir)).err(), Some(Why::NotAForge));
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_below_a_repository_gets_the_place_of_its_remote_and_the_top_of_the_tree() {
    let dir = scratch("place");
    repository(&dir, Some("git@github.com:Acme/Widgets.git"));
    std::fs::create_dir_all(dir.join("src/deep")).expect("folders");
    let (root, place) = open_place(Some(&dir.join("src/deep"))).expect("a place");
    assert_eq!(root, dir);
    assert_eq!(place.remote.key(), "github.com/acme/widgets", "lower case, as the forges compare");
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_place_knows_its_folder_and_offers_the_copy_but_no_check_out() {
    let dir = scratch("copy");
    repository(&dir, Some("git@github.com:Acme/Widgets.git"));
    let (root, place) = open_place(Some(&dir)).expect("a place");
    assert_eq!(place.folder.as_deref(), Some(root.display().to_string().as_str()));
    assert_eq!(place.copy_offered, can_run_programs(), "a device that runs git can read the copy");
    assert!(!place.checkout, "AzCode has no Check out of its own");
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_page_stays_while_its_tab_is_in_front_and_goes_when_another_is() {
    let mut state = RepoState { shown: true, over: Some(String::from("a")), ..RepoState::default() };
    state.settle(Some("a"));
    assert!(state.shown, "the tab it was opened over is still in front");
    state.settle(Some("b"));
    assert!(!state.shown, "another tab is in front");
    let mut none = RepoState { shown: true, over: None, ..RepoState::default() };
    none.settle(None);
    assert!(none.shown, "no file was open and none is");
    none.settle(Some("x"));
    assert!(!none.shown, "a file opened brings the editor back");
}

#[test]
fn the_page_is_in_front_only_over_the_tab_it_was_asked_over() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    assert!(!visible(&st));
    st.repo.shown = true;
    assert!(visible(&st), "no file open, none open when it was asked");
    st.repo.over = Some(String::from("elsewhere"));
    assert!(!visible(&st), "a page asked over a file that is not in front");
}

#[test]
fn the_status_names_what_a_scenario_asserts() {
    let mut state = RepoState::default();
    assert_eq!(state.status(None), "none");
    state.shown = true;
    state.why = Some(Why::NoRemote);
    assert_eq!(state.status(None), "why:no-remote");
    assert_eq!(state.status(Some("a")), "none", "another tab is in front");
    state.on_accounts = true;
    assert_eq!(state.status(None), "accounts", "the accounts pages are in the place of the views");
    state.on_accounts = false;
    state.why = None;
    assert_eq!(state.status(None), "none", "no place yet");
    let dir = scratch("status");
    repository(&dir, Some("https://github.com/acme/widgets"));
    let (_, place) = open_place(Some(&dir)).expect("a place");
    state.place = Some(place);
    assert_eq!(state.status(None), "loaded", "no job under way");
    state.jobs = 1;
    assert_eq!(state.status(None), "loading");
    assert_eq!(state.remote(), "github.com/acme/widgets");
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_page_command_is_a_command_of_the_window_with_its_own_name_and_words() {
    for command in ALL {
        let action = Action::Repo(command);
        assert_eq!(Action::from_name(command.name()), Some(action), "{command:?}");
        assert!(!command.label().is_empty() && !command.icon().is_empty());
    }
    let mut names: Vec<&str> = ALL.iter().map(|c| c.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ALL.len());
}

#[test]
fn the_palette_lists_hide_and_reload_only_while_the_page_is_in_front() {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    let listed = |st: &AppState, command| crate::actions::available(st).contains(&Action::Repo(command));
    assert!(listed(&st, RepoCommand::Show));
    assert!(!listed(&st, RepoCommand::Hide));
    assert!(!listed(&st, RepoCommand::Reload));
    st.repo.shown = true;
    assert!(listed(&st, RepoCommand::Hide));
    assert!(listed(&st, RepoCommand::Reload));
}

#[test]
fn the_account_index_is_the_shared_one_or_a_file_of_the_data_folder_when_the_shared_config_is_off() {
    let data = Path::new("/data/azcode");
    let own = data.join("forge").join("accounts.json");
    assert_eq!(index_location(Some("off"), Some(Path::new("/home/me")), data), own);
    assert_eq!(index_location(Some(""), Some(Path::new("/home/me")), data), own);
    assert_eq!(index_location(None, None, data), own, "no home folder, no shared config");
    let shared = index_location(None, Some(Path::new("/home/me")), data);
    assert!(shared.starts_with("/home/me"), "the shared index lives in the home folder: {shared:?}");
}

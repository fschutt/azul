use azlin_sdt::starters::{MadeWith, STARTERS};
use azul_storage::testing::TempDir;

use super::*;
use crate::{browse::Place, HOME_ID};

/// Writes `files` (path, text) under `at`.
fn put(at: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = at.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

fn of_files(files: &[(&str, &str)]) -> Look {
    let dir = TempDir::new("azdrive-site-look");
    put(dir.path(), files);
    look(dir.path())
}

#[test]
fn every_website_that_the_window_makes_is_one_with_its_framework() {
    for starter in &STARTERS {
        let dir = TempDir::new("azdrive-site-starter");
        let files = starter.render("My site", "en_US");
        put(dir.path(), &files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect::<Vec<_>>());
        match starter.with {
            MadeWith::Framework(framework) => assert_eq!(look(dir.path()), Look::Site(framework), "{}", starter.name),
            MadeWith::AzulApp | MadeWith::Laravel | MadeWith::Php | MadeWith::WordPress => assert_eq!(look(dir.path()), Look::Unnamed, "{}", starter.name),
        }
    }
}

#[test]
fn a_folder_of_projects_and_a_folder_of_letters_are_no_websites() {
    assert_eq!(of_files(&[("blog/hugo.toml", "title = \"a\""), ("blog/content/a.md", "a")]), Look::NoWebsite);
    assert_eq!(of_files(&[("a/index.html", "a"), ("b/index.html", "b")]), Look::NoWebsite);
    assert_eq!(of_files(&[("letter.pdf", "x")]), Look::NoWebsite);
    assert_eq!(of_files(&[]), Look::NoWebsite);
    assert_eq!(look(Path::new("/nowhere/at/all")), Look::Unreadable);
}

#[test]
fn finished_pages_and_a_folder_with_its_site_file_are_websites() {
    assert_eq!(of_files(&[("index.html", "<h1>Hello</h1>"), ("style.css", "")]), Look::Site(Framework::StaticHtml));
    assert_eq!(of_files(&[("azproxy.json", "{}"), ("app/index.php", "<?php")]), Look::Unnamed);
    // the pages in a folder of an app are not the app
    assert_eq!(of_files(&[("azproxy.json", "{}"), ("index.php", "<?php"), ("docs/index.html", "<h1>Help</h1>")]), Look::Unnamed);
}

/// A finished site of many pages: the names at the top say what it is.
#[test]
fn a_website_with_more_files_than_one_look_takes_is_one() {
    let dir = TempDir::new("azdrive-site-large");
    put(dir.path(), &[("index.html", "<h1>Hello</h1>")]);
    std::fs::create_dir(dir.path().join("news")).unwrap();
    for nr in 0..=CAPS.max_files {
        std::fs::write(dir.path().join(format!("news/{nr}.html")), "").unwrap();
    }
    assert_eq!(look(dir.path()), Look::Site(Framework::StaticHtml));
}

const LONG: Duration = Duration::from_secs(60);

/// The look without the CI jobs and the pages.
fn at(folder: &Path) -> Found {
    Found::only(look(folder))
}

/// A look at a disk that sleeps.
fn slow(folder: &Path) -> Found {
    std::thread::sleep(Duration::from_millis(50));
    at(folder)
}

#[test]
fn ci_jobs_are_the_workflow_files_of_a_repository() {
    let of = |files: &[(&str, &str)]| {
        let dir = TempDir::new("azdrive-jobs-look");
        put(dir.path(), files);
        jobs(dir.path())
    };
    assert_eq!(of(&[(".github/workflows/ci.yml", "jobs: {}")]), Jobs::Some);
    assert_eq!(of(&[(".forgejo/workflows/build.yaml", ""), ("src/main.rs", "")]), Jobs::Some);
    assert_eq!(of(&[(".github/workflows/README.md", ""), (".github/dependabot.yml", "")]), Jobs::None);
    // settings alone run nothing, and a project deeper in the folder is another one
    assert_eq!(of(&[("azci.json", "{}"), ("app/.github/workflows/ci.yml", "")]), Jobs::None);
    assert_eq!(jobs(Path::new("/nowhere/at/all")), Jobs::None);
}

#[test]
fn a_look_that_takes_too_long_holds_nothing_up_and_its_answer_is_taken_in() {
    let dir = TempDir::new("azdrive-site-late");
    put(dir.path(), &[("site/index.html", "a"), ("letters/a.txt", "a")]);
    let (site, letters) = (dir.path().join("site"), dir.path().join("letters"));
    let html = Found::only(Look::Site(Framework::StaticHtml));
    let nothing = Found::only(Look::NoWebsite);
    let mut looks = Looks::default();
    let (known, late) = look_within(&mut looks, &site, Duration::ZERO, slow);
    looks.open = Some((site.clone(), known));
    assert_eq!(known, Known::Looking);
    // the same folder again: one look is enough. Another folder has its own look meanwhile.
    assert!(matches!(look_within(&mut looks, &site, LONG, at), (Known::Looking, None)));
    assert!(matches!(look_within(&mut looks, &letters, LONG, at), (Known::Seen(found), None) if found == nothing));
    let (folder, found) = late.expect("a look runs on").wait();
    assert_eq!((&folder, found), (&site, html));
    looks.selected = Some((letters.clone(), Known::Seen(nothing)));
    assert_eq!(take_in(&mut looks, &folder, found), []);
    assert_eq!(looks.open, Some((site.clone(), Known::Seen(html))));
    assert_eq!(looks.selected, Some((letters, Known::Seen(nothing))), "the answer is about the other folder");
    assert!(looks.late.is_empty());
}

#[test]
fn a_disk_that_is_gone_holds_four_looks_and_the_next_folder_has_its_turn_after_them() {
    let mut looks = Looks::default();
    let folder = |nr: usize| PathBuf::from(format!("/nowhere/{nr}"));
    let late: Vec<_> = (0..MOST_LATE).map(|nr| look_within(&mut looks, &folder(nr), Duration::ZERO, slow).1.expect("a look runs on")).collect();
    let (known, more) = look_within(&mut looks, &folder(9), LONG, at);
    assert!(known == Known::NotLooked && more.is_none());
    looks.selected = Some((folder(9), known));
    for look in late {
        let (folder, found) = look.wait();
        assert_eq!((found, take_in(&mut looks, &folder, found)), (Found::only(Look::Unreadable), vec![Which::Selected]));
    }
    assert!(looks.late.is_empty());
}

#[test]
fn the_open_folder_and_the_selected_one_are_told_apart() {
    let _words = crate::l10n::in_english();
    let tmp = TempDir::new("azdrive-site-state");
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let mut s = crate::scene::DriveScene { sandbox, ..Default::default() }.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    let home = s.local_root(s.slot_index(HOME_ID).unwrap()).unwrap();
    put(&home, &[("site/index.html", "<h1>Hello</h1>"), ("site/news/hugo.toml", "title = \"a\""), ("site/news/content/a.md", "a"), ("site/letters/a.txt", "a")]);
    let see = |s: &mut DriveState, which: Which| assert!(super::see(s, which, LONG, at).is_none());
    // finished pages beside the project of a tool: the person says which one is meant
    let site = Known::Seen(Found::only(Look::Unnamed));
    s.place = Place::folder(HOME_ID, "site/");
    assert_eq!((of(&s), offer(&s)), (Known::NotLooked, Offer::Package));
    see(&mut s, Which::Open);
    assert_eq!(of(&s), site);
    assert_ne!(offer(&s), Offer::Package);
    // a folder in it is selected: the entries are about that one
    let row = |name: &str| crate::browse::Entry { key: format!("site/{name}/"), name: name.to_string(), is_folder: true, size: None, modified: None, etag: None, known: true };
    s.entries = vec![row("letters"), row("news")];
    s.selection.set(vec!["site/news/".to_string()]);
    assert_eq!(of(&s), Known::NotLooked, "what was seen of the open folder says nothing of the selected one");
    see(&mut s, Which::Selected);
    assert_eq!(of(&s), Known::Seen(Found::only(Look::Site(Framework::Hugo))));
    assert!(deploy_label(&s).contains(Framework::Hugo.name()));
    s.selection.set(vec!["site/letters/".to_string()]);
    see(&mut s, Which::Selected);
    assert_eq!((of(&s), offer(&s)), (Known::Seen(Found::only(Look::NoWebsite)), Offer::Package));
    // two rows are no folder to deploy: the open one is taken
    s.selection.set(vec!["site/letters/".to_string(), "site/news/".to_string()]);
    see(&mut s, Which::Selected);
    assert_eq!(of(&s), site);
    // a whole drive is no website
    s.selection = crate::model::Selection::default();
    s.place = Place::folder(HOME_ID, "");
    see(&mut s, Which::Open);
    assert_eq!((of(&s), offer(&s)), (Known::NotLooked, Offer::Package));
}

/// Another device renamed the folder while its menu was open. The open folder was deployed in its place.
#[test]
fn a_menu_keeps_to_the_folder_that_it_was_opened_for() {
    let tmp = TempDir::new("azdrive-site-menu");
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let mut s = crate::scene::DriveScene { sandbox, ..Default::default() }.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    let home = s.local_root(s.slot_index(HOME_ID).unwrap()).unwrap();
    put(&home, &[("site/index.html", "<h1>Hello</h1>"), ("site/news/index.html", "<h1>News</h1>")]);
    s.place = Place::folder(HOME_ID, "site/");
    s.entries = vec![crate::browse::Entry { key: "site/news/".to_string(), name: "news".to_string(), is_folder: true, size: None, modified: None, etag: None, known: true }];
    s.selection.set(vec!["site/news/".to_string()]);
    let news = page_folder(&s, &PageOf::Shown).unwrap();
    let menu = crate::actions::page_of_selection(&s);

    s.entries.clear();
    s.selection = crate::model::Selection::default();
    assert_ne!(page_folder(&s, &PageOf::Shown).unwrap(), news, "the open folder");
    assert_eq!(page_folder(&s, &menu).unwrap(), news, "it can also be unselected and still be there");
    std::fs::rename(home.join("site/news"), home.join("site/letters")).unwrap();
    assert_eq!(page_folder(&s, &menu), Err("azdrive-why-page-gone"));
}

#[cfg(unix)]
#[test]
fn an_azworkspace_that_ends_at_once_without_the_folder_is_said() {
    let dir = TempDir::new("azdrive-site-asked");
    let started = |words: &[&str], folder: &Path| {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        Started::of(Program::file(azul_testroom::child()), &words, folder.to_path_buf()).unwrap()
    };
    let ends = |words: &[&str], folder: &Path| started(words, folder).wait();
    let gone = dir.path().join("gone");
    assert_eq!(ends(&["code", "0"], dir.path()), End::Took);
    assert_eq!(ends(&["code", "1"], dir.path()), End::NoAnswer);
    assert_eq!(ends(&["code", "2"], &gone), End::FolderGone);
    assert_eq!(ends(&["code", "2"], dir.path()), End::Failed(Some(2)));
    assert_eq!(ends(&["signal", "9"], dir.path()), End::Failed(None));
    // its window was open for a while: how that one ends is no matter of the folder
    let since = Instant::now().checked_sub(AT_ONCE + Duration::from_secs(1)).unwrap();
    assert_eq!(Started { since, ..started(&["code", "3"], &gone) }.wait(), End::Closed);
    for end in [End::NoAnswer, End::FolderGone, End::Failed(Some(2)), End::Failed(None)] {
        assert!(trouble(end).is_some(), "{end:?}");
    }
    assert!([End::Took, End::Closed].into_iter().all(|end| trouble(end).is_none()));
}

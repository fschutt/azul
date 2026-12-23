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
            MadeWith::Laravel | MadeWith::Php | MadeWith::WordPress => assert_ne!(look(dir.path()), Look::Other, "{}", starter.name),
        }
    }
}

#[test]
fn a_folder_of_projects_and_a_folder_of_letters_are_no_websites() {
    assert_eq!(of_files(&[("blog/hugo.toml", "title = \"a\""), ("blog/content/a.md", "a")]), Look::Other);
    assert_eq!(of_files(&[("a/index.html", "a"), ("b/index.html", "b")]), Look::Other);
    assert_eq!(of_files(&[("letter.pdf", "x")]), Look::Other);
    assert_eq!(of_files(&[]), Look::Other);
    assert_eq!(look(Path::new("/nowhere/at/all")), Look::Other);
}

#[test]
fn finished_pages_and_a_folder_with_its_site_file_are_websites() {
    assert_eq!(of_files(&[("index.html", "<h1>Hello</h1>"), ("style.css", "")]), Look::Site(Framework::StaticHtml));
    assert_eq!(of_files(&[("azproxy.json", "{}"), ("app/index.php", "<?php")]), Look::Unnamed);
}

#[test]
fn a_look_that_takes_too_long_holds_nothing_up_and_no_second_one_starts_beside_it() {
    let dir = TempDir::new("azdrive-site-late");
    put(dir.path(), &[("index.html", "a")]);
    let folder = || dir.path().to_path_buf();
    let mut looks = Looks::default();
    // a look that never ends
    let (say, heard) = channel::<Seen>();
    looks.late = Some(heard);
    assert_eq!(look_within(&mut looks, folder(), Duration::from_secs(60)), None);
    // its thread ended: the next one looks again
    drop(say);
    assert_eq!(look_within(&mut looks, folder(), Duration::from_secs(60)), Some((folder(), Look::Site(Framework::StaticHtml))));
    assert!(looks.late.is_none());
}

#[test]
fn the_open_folder_and_the_selected_one_are_told_apart() {
    let tmp = TempDir::new("azdrive-site-state");
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let mut s = crate::scene::DriveScene { sandbox, ..Default::default() }.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    let home = s.local_root(s.slot_index(HOME_ID).unwrap()).unwrap();
    put(&home, &[("site/index.html", "<h1>Hello</h1>"), ("letters/a.txt", "a")]);
    s.place = Place::folder(HOME_ID, "site/");
    assert_eq!(of(&s), Look::Other, "nobody looked");
    see_open(&mut s);
    assert_eq!(of(&s), Look::Site(Framework::StaticHtml));
    assert!(entries(&s).contains(&Action::DeployToAzPages));
    assert!(deploy_label(&s).contains(Framework::StaticHtml.name()));
    s.place = Place::folder(HOME_ID, "letters/");
    assert_eq!((of(&s), entries(&s)), (Look::Other, vec![Action::PackageAsPage]), "what was seen of another folder says nothing here");
    see_open(&mut s);
    assert_eq!(of(&s), Look::Other);
    // a whole drive is no website
    s.place = Place::folder(HOME_ID, "");
    see_open(&mut s);
    assert_eq!(entries(&s), vec![Action::PackageAsPage]);
}

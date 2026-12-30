use azul_storage::testing::TempDir;

use super::*;
use crate::{
    ids::{Dice, ProjectId},
    numbers::Desk,
};

struct Count(u64);

impl Dice for Count {
    fn roll(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

fn write(shelf: &Folder, name: &str, text: &str) {
    shelf.change(name, &mut |_| Ok((text.as_bytes().to_vec(), Care::OnlyCopy))).unwrap();
}

#[test]
fn a_folder_keeps_what_is_written() {
    let dir = TempDir::new("tasks-core-folder");
    let shelf = Folder::new(dir.path());
    assert_eq!(shelf.load("p/n/1.json"), Ok(None));
    assert_eq!(shelf.names("p/n/"), Ok(Vec::new()));
    write(&shelf, "p/n/1.json", "one");
    write(&shelf, "p/n/2.json", "two");
    shelf
        .change("p/n/1.json", &mut |old| {
            assert_eq!(old.as_deref(), Some(b"one".as_slice()));
            Ok((b"one more".to_vec(), Care::OnTheDrive))
        })
        .unwrap();
    assert_eq!(shelf.load("p/n/1.json"), Ok(Some(b"one more".to_vec())));
    assert_eq!(shelf.names("p/n/"), Ok(vec!["p/n/1.json".to_owned(), "p/n/2.json".to_owned()]));
    assert_eq!(shelf.forget("p/n/1.json", &mut |_| false), Ok(()));
    assert!(shelf.load("p/n/1.json").unwrap().is_some());
    assert_eq!(shelf.forget("p/n/1.json", &mut |_| true), Ok(()));
    assert_eq!(shelf.forget("p/n/1.json", &mut |_| true), Ok(()));
    assert_eq!(shelf.names("p/n/"), Ok(vec!["p/n/2.json".to_owned()]));
}

/// The real file system tells a file from its copy, also when the copy has the same bytes, the same name and the same times.
#[test]
#[cfg(unix)]
fn the_numbers_of_a_folder_that_came_back_are_noticed() {
    let dir = TempDir::new("tasks-core-seal");
    let shelf = Folder::new(dir.path());
    let device = || Desk::new(ProjectId(1), &shelf).device(&mut Count(std::process::id().into())).unwrap();
    let first = Desk::new(ProjectId(1), &shelf).device(&mut Count(7)).unwrap();
    assert_eq!(device(), first);
    let path = dir.path().join(format!("{}/numbers.json", ProjectId(1)));
    let (bytes, times) = (std::fs::read(&path).unwrap(), std::fs::metadata(&path).unwrap().modified().unwrap());
    // Longer than the grain of the clock that the file system takes its times from.
    std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(&path, bytes).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(times).unwrap();
    assert_ne!(device(), first);
}

/// A line that cannot be read yet stops everything behind it: it may be the one that takes the next twenty numbers.
#[test]
#[cfg(feature = "azlin")]
fn a_line_that_cannot_be_read_yet_is_no_end_of_the_log() {
    use azlin_space_kit::azlin::{By, Epoch, Said, Wait};

    let line = Said { number: 4, mark: "m".to_owned(), taken: 1, at: 1, by: By::Servers, text: "take".to_owned() };
    let part = |then| Part { lines: vec![line.clone()], then };
    let there = crate::ground::Line { number: 4, text: "take".to_owned(), mark: "m".to_owned() };
    assert_eq!(page(part(Then::End)), Ok(Page { lines: vec![there.clone()], next: None }));
    assert_eq!(page(part(Then::From(5))), Ok(Page { lines: vec![there], next: Some(5) }));
    let epoch = Epoch::FIRST;
    for why in [HeldUp::KeyOnItsWay { epoch }, HeldUp::NotYet(Wait::Lists)] {
        assert!(matches!(page(part(Then::HeldUp { number: 5, why })), Err(Trouble::NotYet(text)) if text.starts_with("line 5: ")), "{why:?}");
    }
    let never = Then::HeldUp { number: 5, why: HeldUp::KeyNeverHere { epoch } };
    assert!(matches!(page(part(never)), Err(Trouble::NoRight(_))), "this device will never know which numbers are free");
}

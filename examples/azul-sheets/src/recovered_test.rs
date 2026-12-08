//! A workbook whose end is missing opens with the parts that are whole, says so, and is not written back to where it came from.

use azoffice::open::Origin;
use azul_appkit::job::Token;

use super::*;
use crate::{engine::SheetEngine, run_job, JobDone};

/// A workbook of `rows` rows the engine made and saved.
fn workbook_of(rows: i32) -> Vec<u8> {
    let mut engine = IronCalcEngine::new_empty();
    for row in 1..=rows {
        engine.set_cell_input(CellAddr::new(0, row, 1), &row.to_string()).unwrap();
    }
    engine.save_xlsx().unwrap()
}

fn file_in_a_folder(tag: &str, name: &str, bytes: &[u8]) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azsheets-recovered-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let file = dir.join(name);
    std::fs::write(&file, bytes).expect("the file");
    file
}

#[test]
fn a_workbook_whose_end_is_missing_opens_says_so_and_is_not_written_back() {
    let _words = crate::l10n::in_english();
    let whole = workbook_of(20);
    // the list of the parts at the end of the zip is cut: every part itself is whole
    let cut = &whole[..whole.len() - 30];
    let path = file_in_a_folder("cut", "budget.xlsx", cut);
    let JobDone::Loaded(Ok(book)) = run_job(Job::Import { path, in_place: true }, &Token::free()) else {
        panic!("a workbook with its end missing opens");
    };
    assert_eq!(book.origin, Origin::Recovered);
    assert!(book.left_alone, "the file is not written back: what a save would write is not the file");
    assert!(book.sidecar.origin.is_none());
    assert_eq!(azul_appkit::office::origin_note(book.origin), Some(azul_appkit::office::recovered_note()));
    // a whole workbook is a package as it came, written back to where it came from, and says nothing
    let path = file_in_a_folder("whole", "budget.xlsx", &whole);
    let JobDone::Loaded(Ok(book)) = run_job(Job::Import { path, in_place: true }, &Token::free()) else {
        panic!("a whole workbook opens");
    };
    assert_eq!(book.origin, Origin::Package);
    assert!(!book.left_alone);
    assert!(book.sidecar.origin.is_some());
    assert_eq!(azul_appkit::office::origin_note(book.origin), None);
}

//! An OpenDocument spreadsheet opens as a workbook of its own, read through a conversion, and is never written back over the file it came from.

use azoffice::open::Origin;
use azul_appkit::job::Token;

use super::*;
use crate::{engine::SheetEngine, run_job, JobDone};

const QUARTER: &[u8] = include_bytes!("../e2e_files/quarter.ods");

fn file_in_a_folder(tag: &str, name: &str, bytes: &[u8]) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azsheets-odf-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let file = dir.join(name);
    std::fs::write(&file, bytes).expect("the file");
    file
}

#[test]
fn an_opendocument_spreadsheet_opens_with_its_values_and_formulas_and_says_it_was_converted() {
    let _words = crate::l10n::in_english();
    let path = file_in_a_folder("ods", "quarter.ods", QUARTER);
    let JobDone::Loaded(Ok(book)) = run_job(Job::Import { path, in_place: true }, &Token::free()) else {
        panic!("an OpenDocument spreadsheet opens");
    };
    assert_eq!(book.origin, Origin::Legacy);
    assert!(book.left_alone, "a save would write a package into a file that is no package");
    assert!(book.sidecar.origin.is_none());
    assert_eq!(azul_appkit::office::origin_note(book.origin), Some(azul_appkit::office::legacy_note()));
    let mut engine = IronCalcEngine::new_empty();
    engine.load_xlsx(&book.bytes, "quarter").expect("the converted workbook loads");
    assert_eq!(engine.cell_formatted(CellAddr::new(0, 2, 1)), "Rope");
    assert_eq!(engine.cell_formatted(CellAddr::new(0, 3, 2)), "30");
    assert!(engine.cell_input(CellAddr::new(0, 4, 2)).starts_with("=SUM"), "the formula is kept, not only its value");
    assert_eq!(engine.cell_formatted(CellAddr::new(0, 4, 2)), "42");
}

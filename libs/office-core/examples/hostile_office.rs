//! A Word file whose parser panics, in a program as it is shipped (`cargo test` always unwinds, and the parser catches a panic itself there).
//! CI runs it: `scripts/ci/contain_abort.sh`.
//!
//! ```text
//! cargo run --release -p azlin-office-core --features docx --example hostile_office
//! ```

use std::{
    io::{Cursor, Read, Seek, SeekFrom},
    process::ExitCode,
};

use azoffice::docx::{write, Block, Document};

/// A file that panics at the read number `at`: no real file is known that makes the parser do it.
struct Stops {
    file: Cursor<Vec<u8>>,
    at: usize,
}

impl Read for Stops {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        assert_ne!(self.at, 0, "the panic this program asked for");
        self.at -= 1;
        self.file.read(buf)
    }
}

impl Seek for Stops {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

fn main() -> ExitCode {
    if cfg!(panic = "unwind") {
        eprintln!("this build unwinds: run it with --release");
        return ExitCode::from(2);
    }
    let document = Document { blocks: vec![Block::paragraph("still readable")], ..Document::default() };
    let bytes = write(&document).unwrap_or_default();
    for at in [0, 1] {
        let file = bytes.clone();
        match azoffice::word_text_from(move || Stops { file: Cursor::new(file.clone()), at }) {
            Err(why) => println!("refused: {why}"),
            Ok(read) => {
                eprintln!("the read number {at} did not panic: {read:?}");
                return ExitCode::FAILURE;
            }
        }
    }
    match azoffice::word_text_from(move || Cursor::new(bytes.clone())) {
        Ok(Ok(text)) if text.contains("still readable") => println!("still here"),
        other => {
            eprintln!("the next file was not read: {other:?}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

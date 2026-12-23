//! What this device keeps of a document beside its steps: the texts that went into the program's own file last, and the links
//! that are to end.
//!
//! The steps are kept with every letter, the program's file a little later. After a crash the file is older than the steps, and
//! that is no change somebody made. Only a text that this program never wrote is one, and then it is known what it was made from.

use std::path::Path;

use azlin_together::{Files as _, Folder, Right};
use azul::widgets::RichTextDoc;

/// So many texts are kept: a program is killed while the file is written, and the one before may still be there.
const TEXTS: usize = 4;
const FILE: &str = "file";
const STOPS: &str = "stops";
/// Between two texts in the file.
const NEXT: &str = "\u{0}\n";

/// What a program's file is, for the document that others write.
#[derive(Debug)]
pub(crate) enum FileIs {
    /// This program wrote it.
    Ours,
    /// Somebody changed it since: the text that it was.
    ChangedFrom(RichTextDoc),
    /// Nobody knows.
    Unknown,
}

#[derive(Debug)]
pub(crate) struct Kept {
    at: Folder,
    /// The last one is the newest.
    texts: Vec<String>,
    pub stops: Vec<Right>,
    pub stops_are: OnDisk,
}

/// Whether what is known here lies on the disk, too.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnDisk {
    Yes,
    /// It could not be written: a program that starts again does not know it.
    No,
}

fn doc_of(markdown: &str) -> RichTextDoc {
    RichTextDoc::create_from_markdown(markdown.into())
}

/// The text as it is after it was written and read once.
fn as_read(markdown: &str) -> String {
    doc_of(markdown).to_markdown().as_str().to_string()
}

impl Kept {
    /// # Errors
    ///
    /// The folder cannot be made or read.
    pub fn open(at: &Path) -> std::io::Result<Kept> {
        let mut at = Folder::new(at)?;
        // (A damaged place in it makes the text another one: then the program's file is one that nobody knows.)
        let mut load = |name: &str| at.load(name).map(|b| b.map_or_else(String::new, |b| String::from_utf8_lossy(&b).into_owned()));
        let (texts, stops) = (load(FILE)?, load(STOPS)?);
        let texts = texts.split(NEXT).filter(|t| !t.is_empty()).map(str::to_string).collect();
        // A word that cannot be read was some link that is to end: so all of them do.
        let stops = stops.lines().flat_map(|word| match word {
            "read" => vec![Right::Read],
            "comment" => vec![Right::Comment],
            "edit" => vec![Right::Edit],
            _ => vec![Right::Read, Right::Comment, Right::Edit],
        });
        Ok(Kept { at, texts, stops: stops.collect(), stops_are: OnDisk::Yes })
    }

    /// The program's file is about to be written with this text.
    pub fn saving(&mut self, markdown: &str) {
        let text = as_read(markdown);
        if self.texts.last() == Some(&text) {
            return;
        }
        self.texts.retain(|t| *t != text);
        self.texts.push(text);
        let old = self.texts.len().saturating_sub(TEXTS);
        self.texts.drain(..old);
        // drop: the file is one that nobody knows the next time, and then nothing of either text is removed
        let _ = self.at.save(FILE, self.texts.join(NEXT).as_bytes());
    }

    pub fn file_is(&self, file: &RichTextDoc) -> FileIs {
        let text = as_read(file.to_markdown().as_str());
        match self.texts.last() {
            _ if self.texts.contains(&text) => FileIs::Ours,
            Some(last) => FileIs::ChangedFrom(doc_of(last)),
            None => FileIs::Unknown,
        }
    }

    /// The links that allow these rights are to end, also when the program is closed before that is done.
    pub fn set_stops(&mut self, stops: Vec<Right>) {
        self.stops = stops;
        let word = |r: &Right| match r {
            Right::Read => "read",
            Right::Comment => "comment",
            _ => "edit",
        };
        let words = self.stops.iter().map(word).collect::<Vec<_>>().join("\n");
        self.stops_are = if self.at.save(STOPS, words.as_bytes()).is_ok() { OnDisk::Yes } else { OnDisk::No };
    }
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn a_file_this_program_wrote_is_ours_and_another_one_was_changed_from_the_last() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert!(matches!(kept.file_is(&doc_of("one")), FileIs::Unknown));
        kept.saving("one\n");
        kept.saving("one two\n");
        let mut kept = Kept::open(dir.path()).unwrap();
        // The program was killed before the last one was written.
        assert!(matches!(kept.file_is(&doc_of("one")), FileIs::Ours) && matches!(kept.file_is(&doc_of("one two")), FileIs::Ours));
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of("one two three")) else { panic!() };
        assert_eq!(was, doc_of("one two"));
        (0..9).for_each(|n| kept.saving(&format!("{n}")));
        assert!(matches!(kept.file_is(&doc_of("one")), FileIs::ChangedFrom(_)));
        kept.set_stops(vec![Right::Read, Right::Edit]);
        assert_eq!((Kept::open(dir.path()).unwrap().stops, kept.stops_are), (vec![Right::Read, Right::Edit], OnDisk::Yes));
        std::fs::write(dir.path().join(STOPS), b"re\xffd").unwrap();
        assert_eq!(Kept::open(dir.path()).unwrap().stops.len(), 3, "a link that was to end does not go on because of a damaged file");
    }
}

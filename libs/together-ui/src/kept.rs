//! What this device keeps of a document beside its steps: the texts that the steps had when the program wrote its own file, and the
//! links that are to end.
//!
//! The steps are kept with every letter, the program's file a little later, and another device may write that file, too. Whoever finds a
//! text in it has to know what it was made from: what the steps had then is no change somebody made, and what is missing in it was
//! only removed when it was there. So a text is noted before the program writes its file, and it is the text of the steps, never that of
//! the program: what the program's file has beside it did not reach the others yet.

use std::{
    collections::HashMap,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azlin_together::{Files as _, Folder, Right};
use azul::widgets::RichTextDoc;

/// So many of the newest texts are all kept; of older ones one a minute, then one every ten minutes, then one a day.
const NEWEST: usize = 16;
const MOST: usize = 160;
const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const TEXT: &str = "text-";
const STOPS: &str = "stops";
/// A file is made from a text when no more than this is different (bytes of words), or a quarter of it.
const NEAR: usize = 400;

/// What a program's file is, for the document that others write.
#[derive(Debug)]
pub(crate) enum FileIs {
    /// All of it was in the steps.
    Ours,
    /// Somebody changed it since: the text that it was.
    ChangedFrom(RichTextDoc),
    /// Nobody knows.
    Unknown,
}

#[derive(Debug)]
struct Text {
    /// When it was noted (ms).
    at: u64,
    text: String,
}

#[derive(Debug)]
pub(crate) struct Kept {
    folder: PathBuf,
    at: Folder,
    /// The last one is the newest.
    texts: Vec<Text>,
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

/// How many bytes of words only one of the two has.
fn distance(a: &str, b: &str) -> usize {
    let mut count: HashMap<&str, isize> = HashMap::new();
    a.split_whitespace().for_each(|word| *count.entry(word).or_default() += 1);
    b.split_whitespace().for_each(|word| *count.entry(word).or_default() -= 1);
    count.iter().map(|(word, n)| n.unsigned_abs() * (word.len() + 1)).sum()
}

impl Kept {
    /// # Errors
    ///
    /// The folder cannot be made or read.
    pub fn open(folder: &Path) -> std::io::Result<Kept> {
        let mut at = Folder::new(folder)?;
        let mut texts = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let Some(noted) = name.strip_prefix(TEXT).and_then(|n| n.parse().ok()) else { continue };
            // (A damaged one is none: a file that was made from it is one that nobody knows.)
            if let Some(text) = at.load(&name).ok().flatten().and_then(|bytes| String::from_utf8(bytes).ok()) {
                texts.push(Text { at: noted, text });
            }
        }
        texts.sort_by_key(|t| t.at);
        let all = || vec![Right::Read, Right::Comment, Right::Edit];
        let stops = match at.load(STOPS) {
            // A word that cannot be read was some link that is to end: so all of them do.
            Ok(words) => String::from_utf8_lossy(&words.unwrap_or_default())
                .lines()
                .flat_map(|word| match word {
                    "read" => vec![Right::Read],
                    "comment" => vec![Right::Comment],
                    "edit" => vec![Right::Edit],
                    _ => all(),
                })
                .collect(),
            Err(e) if e.kind() == ErrorKind::InvalidData => all(),
            Err(e) => return Err(e),
        };
        Ok(Kept { folder: folder.to_path_buf(), at, texts, stops, stops_are: OnDisk::Yes })
    }

    /// The steps have this text now, and they are on the disk.
    pub fn note(&mut self, markdown: &str, now: u64) -> OnDisk {
        let text = as_read(markdown);
        if self.texts.last().is_some_and(|last| last.text == text) {
            return OnDisk::Yes;
        }
        let at = self.texts.last().map_or(now, |last| now.max(last.at + 1));
        if self.at.save(&format!("{TEXT}{at}"), text.as_bytes()).is_err() {
            return OnDisk::No;
        }
        self.texts.push(Text { at, text });
        self.thin(at);
        OnDisk::Yes
    }

    fn thin(&mut self, now: u64) {
        let (mut place, mut last) = (self.texts.len(), None);
        let folder = &self.folder;
        // (From the newest to the oldest.)
        let mut stays: Vec<bool> = Vec::new();
        for text in self.texts.iter().rev() {
            let width = match now.saturating_sub(text.at) {
                0..3_600_000 => MINUTE,
                3_600_000..DAY => 10 * MINUTE,
                _ => DAY,
            };
            let part = Some((width, text.at / width));
            stays.push(stays.len() < NEWEST || (stays.len() < MOST && part != last));
            last = part;
        }
        self.texts.retain(|text| {
            place -= 1;
            let is_kept = stays.get(place).copied().unwrap_or(true);
            if !is_kept {
                // drop: one text too many is read the next time, and goes then
                let _ = std::fs::remove_file(folder.join(format!("{TEXT}{}", text.at)));
            }
            is_kept
        });
    }

    /// The steps were lost: what the texts had may be in no step any more, and then a file with it is the only place it is in.
    ///
    /// # Errors
    ///
    /// One of them is still there.
    pub fn forget_texts(&mut self) -> std::io::Result<()> {
        for text in std::mem::take(&mut self.texts) {
            std::fs::remove_file(self.folder.join(format!("{TEXT}{}", text.at)))?;
        }
        Ok(())
    }

    pub fn file_is(&self, file: &RichTextDoc) -> FileIs {
        let text = as_read(file.to_markdown().as_str());
        if self.texts.iter().any(|t| t.text == text) {
            return FileIs::Ours;
        }
        // (Of two that are as near the older one: what it does not have is not taken for removed.)
        let nearest = self.texts.iter().map(|t| (distance(&t.text, &text), t)).min_by_key(|(far, _)| *far);
        match nearest {
            Some((far, base)) if far <= NEAR.max(text.len() / 4) => FileIs::ChangedFrom(doc_of(&base.text)),
            _ => FileIs::Unknown,
        }
    }

    /// The links that allow these rights are to end, also when the program is closed before that is done.
    pub fn set_stops(&mut self, stops: Vec<Right>) {
        self.stops = stops;
        let word = |r: &Right| match r {
            Right::Read => "read",
            Right::Comment => "comment",
            Right::Edit | Right::Manage => "edit",
        };
        let words = self.stops.iter().map(word).collect::<Vec<_>>().join("\n");
        let is_kept = self.at.save(STOPS, words.as_bytes()).and_then(|()| self.at.sync()).is_ok();
        self.stops_are = if is_kept { OnDisk::Yes } else { OnDisk::No };
    }
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    #[test]
    fn a_file_the_steps_had_is_ours_and_another_one_was_changed_from_the_nearest() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert!(matches!(kept.file_is(&doc_of("one")), FileIs::Unknown));
        assert_eq!((kept.note("one\n", 1_000), kept.note("one two\n", 2_000)), (OnDisk::Yes, OnDisk::Yes));
        let others = "words that others wrote in the ten minutes after it ".repeat(3);
        assert_eq!(kept.note(&format!("one two {others}\n"), 3_000), OnDisk::Yes);
        let kept = Kept::open(dir.path()).unwrap();
        // The program was killed before the last one was written.
        assert!(matches!(kept.file_is(&doc_of("one two")), FileIs::Ours) && matches!(kept.file_is(&doc_of("one")), FileIs::Ours));
        // Another device wrote in a text that was ten minutes old: what came since was not removed there.
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of("one two three")) else { panic!() };
        assert_eq!(was, doc_of("one two"));
        // A file with nothing of it was made from none of them.
        assert!(matches!(kept.file_is(&doc_of(&"another text ".repeat(60))), FileIs::Unknown));
    }

    #[test]
    fn of_older_texts_fewer_are_kept_and_the_newest_all() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        // Four hours, a text every twenty seconds.
        for n in 0..720u64 {
            assert_eq!(kept.note(&format!("text {n}"), n * 20_000), OnDisk::Yes);
        }
        let of = |kept: &Kept| kept.texts.iter().map(|t| t.at).collect::<Vec<u64>>();
        let there = of(&kept);
        assert!(there.len() <= NEWEST + 60 + 20 && there.len() > 60, "{}", there.len());
        assert_eq!(there.last(), Some(&(719 * 20_000)));
        assert!(there.windows(2).all(|w| w[1] - w[0] <= 20 * MINUTE), "no long time without one");
        assert_eq!(of(&Kept::open(dir.path()).unwrap()), there, "the same ones are on the disk");
        kept.forget_texts().unwrap();
        assert!(Kept::open(dir.path()).unwrap().texts.is_empty());
    }

    #[test]
    fn a_link_that_was_to_end_does_not_go_on_because_of_a_damaged_file() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        kept.set_stops(vec![Right::Read, Right::Edit]);
        assert_eq!((Kept::open(dir.path()).unwrap().stops, kept.stops_are), (vec![Right::Read, Right::Edit], OnDisk::Yes));
        std::fs::write(dir.path().join(STOPS), b"re\xffd").unwrap();
        assert_eq!(Kept::open(dir.path()).unwrap().stops.len(), 3);
    }
}

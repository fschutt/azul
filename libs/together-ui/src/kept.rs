//! What this device keeps of a document beside its steps: the texts that the steps had when the program wrote its own file, and the
//! links that are to end.
//!
//! The steps are kept with every letter, the program's file a little later, and another device may write that file, too. Whoever finds a
//! text in it has to know what it was made from: what the steps had then is no change somebody made, and what is missing in it was
//! only removed when it was there. So a text is noted before the program writes its file, and it is the text of the steps, never that of
//! the program: what the program's file has beside it did not reach the others yet. The file says which of the texts it was written from
//! ([`TextMark`]), and goes on saying so when somebody changes it who does not take part.

use std::{
    fmt,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azlin_together::{Files as _, Folder, Right};
use azul::widgets::RichTextDoc;
use azul_storage::sigv4::sha256_hex;

/// So many of the newest texts are all kept; of older ones one a minute, then one every ten minutes, then one a day.
const NEWEST: usize = 16;
const MOST: usize = 160;
const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const TEXT: &str = "text-";
const STOPS: &str = "stops";
const LOST: &str = "lost";

/// Which text of the steps a program's file was written from. It stands in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextMark(u128);

impl TextMark {
    /// Of a text as [`as_read`] gives it.
    fn of(text: &str) -> TextMark {
        let hash = sha256_hex(text.as_bytes());
        // (A hash is 64 such letters.)
        TextMark(hash.get(..32).and_then(|half| u128::from_str_radix(half, 16).ok()).unwrap_or_default())
    }

    /// The mark that a file has as `text`; `None`: it is none.
    #[must_use]
    pub fn read(text: &str) -> Option<TextMark> {
        let is_mark = text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit());
        is_mark.then(|| u128::from_str_radix(text, 16).ok().map(TextMark)).flatten()
    }
}

impl fmt::Display for TextMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// What a program's file is, for the document that others write.
#[derive(Debug)]
pub(crate) enum FileIs {
    /// All of it was in the steps.
    Ours,
    /// Another device that takes part wrote it from its steps: they come to the others by themselves.
    FromSteps,
    /// Somebody changed it since: the text that it was.
    ChangedFrom(RichTextDoc),
    /// Nobody knows what it was made from.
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
    /// The steps of this device were lost, and no text was noted since.
    are_lost: bool,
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

/// The text as it is however often it is written and read.
fn as_read(markdown: &str) -> String {
    let mut text = markdown.to_string();
    for _ in 0..4 {
        let again = doc_of(&text).to_markdown().as_str().to_string();
        if again == text {
            break;
        }
        text = again;
    }
    text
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
        // (A damaged word is one that was said.)
        let are_lost = !matches!(at.load(LOST), Ok(None)) && texts.is_empty();
        Ok(Kept { folder: folder.to_path_buf(), at, texts, are_lost, stops, stops_are: OnDisk::Yes })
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
        self.are_lost = false;
        self.thin(at);
        OnDisk::Yes
    }

    /// The mark of the text that was noted last, for the file that is written now.
    pub fn mark(&self) -> Option<TextMark> {
        self.texts.last().map(|t| TextMark::of(&t.text))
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
        self.at.save(LOST, b"")?;
        self.at.sync()?;
        self.are_lost = true;
        for text in std::mem::take(&mut self.texts) {
            std::fs::remove_file(self.folder.join(format!("{TEXT}{}", text.at)))?;
        }
        Ok(())
    }

    /// What `file` is, which says that it was written from `mark`.
    pub fn file_is(&self, file: &RichTextDoc, mark: Option<TextMark>) -> FileIs {
        let text = as_read(file.to_markdown().as_str());
        if self.texts.iter().any(|t| t.text == text) {
            return FileIs::Ours;
        }
        let Some(mark) = mark else { return FileIs::Unknown };
        if mark == TextMark::of(&text) {
            return if self.are_lost { FileIs::Unknown } else { FileIs::FromSteps };
        }
        // (Only the very text it was made from says what was removed in it: one that is newer has words that were never there.)
        self.texts.iter().rev().find(|t| TextMark::of(&t.text) == mark).map_or(FileIs::Unknown, |t| FileIs::ChangedFrom(doc_of(&t.text)))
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
    fn a_file_the_steps_had_is_ours_and_another_one_was_changed_from_the_text_it_names() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert!(matches!(kept.file_is(&doc_of("one"), None), FileIs::Unknown) && kept.mark().is_none());
        assert_eq!((kept.note("one\n", 1_000), kept.note("one two\n", 2_000)), (OnDisk::Yes, OnDisk::Yes));
        let mark = kept.mark();
        assert_eq!(mark.and_then(|m| TextMark::read(&m.to_string())), mark);
        assert_eq!(kept.note("one two and what others wrote after it\n", 3_000), OnDisk::Yes);
        let kept = Kept::open(dir.path()).unwrap();
        // The program was killed before the last one was written.
        assert!(matches!(kept.file_is(&doc_of("one two"), mark), FileIs::Ours) && matches!(kept.file_is(&doc_of("one"), None), FileIs::Ours));
        // Somebody wrote in a text that was a while old: what came since was not removed there.
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of("one two three"), mark) else { panic!() };
        assert_eq!(was, doc_of("one two"));
        // Nobody knows what this one was made from, and this one a device wrote that takes part.
        let other = Some(TextMark::of("one two other\n"));
        assert!(matches!(kept.file_is(&doc_of("one two three"), None), FileIs::Unknown));
        assert!(matches!(kept.file_is(&doc_of("one two three"), other), FileIs::Unknown));
        assert!(matches!(kept.file_is(&doc_of("one two other"), other), FileIs::FromSteps));
    }

    #[test]
    fn when_the_steps_are_lost_no_file_is_taken_for_known() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("one\n", 1_000), OnDisk::Yes);
        let mark = kept.mark();
        kept.forget_texts().unwrap();
        let mut kept = Kept::open(dir.path()).unwrap();
        assert!(matches!(kept.file_is(&doc_of("one"), mark), FileIs::Unknown));
        assert_eq!(kept.note("one two\n", 2_000), OnDisk::Yes);
        assert!(matches!(Kept::open(dir.path()).unwrap().file_is(&doc_of("one"), mark), FileIs::FromSteps));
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

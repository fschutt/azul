//! What this device keeps of a document beside its steps: the texts that the steps had when the program wrote its own file, and the
//! links that are to end.
//!
//! The steps are kept with every letter, the program's file a little later, and another device may write that file, too. Whoever finds a
//! text in it has to know what it was made from: what the steps had then is no change somebody made, and what is missing in it was
//! only removed when it was there. So a text is noted before the program writes its file, and it is the text of the steps, never that of
//! the program: what the program's file has beside it did not reach the others yet. The file says which of the texts it was written from
//! ([`TextMark`]), and goes on saying so when somebody changes it who does not take part.
//!
//! What was changed there goes into the steps, and the file may lie there for long after that, or be changed once more by the same program: it
//! says the same mark then. So a file that was taken in is noted, too, with its mark ([`Kept::take`]).

use std::{
    fmt,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azlin_together::{Files as _, Folder, Right};
use azul::{
    vec::RichBlockVec,
    widgets::{RichBlock, RichTextDoc},
};
use azul_storage::sigv4::sha256_hex;

use crate::{doc::merged, rich::is_without_text};

/// So many of the newest texts are all kept; of older ones one a minute, then one every ten minutes, then one a day.
const NEWEST: usize = 16;
const MOST: usize = 160;
const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const TEXT: &str = "text-";
/// So many of the newest files that were taken in are kept.
const FILES: usize = 32;
/// So many of those that the window itself wrote are kept while they are in no step: each save makes one.
const OWN_FILES: usize = 8;
const FILE: &str = "file-";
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

/// How far the text of a file that was taken in has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    /// The window has it.
    Shown,
    InTheSteps,
    /// It is noted: a program that starts again knows it, too.
    Noted,
}

/// Who wrote a file that was taken in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// A program that does not take part.
    Another,
    /// This one, before the steps had all of it.
    Us,
}

/// A file that was made from a text of the steps.
#[derive(Debug)]
struct Taken {
    at: u64,
    mark: Option<TextMark>,
    text: String,
    is: Is,
    by: By,
    /// The one before it with the same mark was let go.
    is_after_gap: bool,
}

#[derive(Debug)]
pub(crate) struct Kept {
    folder: PathBuf,
    at: Folder,
    /// The last one is the newest.
    texts: Vec<Text>,
    /// The last one is the newest.
    files: Vec<Taken>,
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
    RichTextDoc::create_from_markdown(markdown)
}

/// How much is in a text: its letters, and one for each picture, line and table.
fn size(doc: &RichTextDoc) -> usize {
    let blocks = doc.blocks.as_ref().iter();
    blocks.map(|b| b.runs.as_ref().iter().map(|run| run.text.as_str().chars().count()).sum::<usize>() + usize::from(is_without_text(&b.kind))).sum()
}

/// What a file has to do with one that was taken in, when both were made from the same text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    /// It was made from that one: everything new in that one is in it.
    MadeFrom,
    /// It has nothing that that one has not.
    NothingNew,
    /// Most of what was new in that one is in it, and something else stands in the place of the rest: somebody corrected it.
    Corrected,
    /// It has little of what was new in that one: another device wrote it, which never had that.
    Apart,
}

/// The blocks of the three without those that all have at the beginning and at the end: these say nothing, and may be a whole book.
fn middles(docs: [&RichTextDoc; 3]) -> [RichTextDoc; 3] {
    let all: [&[RichBlock]; 3] = docs.map(|doc| doc.blocks.as_ref());
    let [a, b, c] = all;
    let shortest = a.len().min(b.len()).min(c.len());
    let head = (0..shortest).take_while(|at| a.get(*at) == b.get(*at) && a.get(*at) == c.get(*at)).count();
    let ends = a.iter().rev().zip(b.iter().rev()).zip(c.iter().rev());
    let tail = ends.take(shortest - head).take_while(|((a, b), c)| a == b && a == c).count();
    all.map(|blocks| {
        let mut doc = RichTextDoc::create();
        let middle = blocks.get(head..blocks.len() - tail).unwrap_or_default();
        if !middle.is_empty() {
            doc.blocks = RichBlockVec::from_vec(middle.to_vec());
        }
        doc
    })
}

/// `file` and `taken`, both made from `base`.
fn after(base: &RichTextDoc, taken: &RichTextDoc, file: &RichTextDoc) -> After {
    let [base, taken, file] = &middles([base, taken, file]);
    let both = |one: &RichTextDoc, other: &RichTextDoc| merged(taken, one, other).map(|doc| size(&doc));
    let (Some(bases), Some(files), Some(together)) = (both(base, base), both(file, file), both(base, file)) else { return After::Apart };
    let (base, taken, file) = (size(base), size(taken), size(file));
    // (Two equal changes of `taken` put in twice what they put in, and take out once what they take out. So the sizes say how much `base`
    // has not of `taken`, how much `file` has besides it, and how much both have not: that was new in `taken` and is gone in `file`.)
    let new = (taken + bases).saturating_sub(2 * base);
    let more = files.saturating_sub(file);
    let gone = (together + taken).saturating_sub(base + file);
    match (gone, more) {
        // (Nothing was new in it: what it took out is taken out, however often that is done.)
        _ if new == 0 => After::Apart,
        (0, _) => After::MadeFrom,
        (_, 0) => After::NothingNew,
        _ if 2 * gone < new => After::Corrected,
        _ => After::Apart,
    }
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
        let (mut texts, mut files) = (Vec::new(), Vec::new());
        for entry in std::fs::read_dir(folder)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            // (A damaged one is none: a file that was made from it is one that nobody knows.)
            let mut read = || at.load(&name).ok().flatten().and_then(|bytes| String::from_utf8(bytes).ok());
            if let Some(noted) = name.strip_prefix(TEXT).and_then(|n| n.parse().ok()) {
                texts.extend(read().map(|text| Text { at: noted, text }));
            } else if let Some(noted) = name.strip_prefix(FILE).and_then(|n| n.parse().ok()) {
                let file = read().and_then(|all| all.split_once('\n').map(|(mark, text)| (TextMark::read(mark), text.to_string())));
                // (Those of this program were in the steps when they were noted, like the others.)
                files.extend(file.map(|(mark, text)| Taken { at: noted, mark, text, is: Is::Noted, by: By::Another, is_after_gap: false }));
            }
        }
        texts.sort_by_key(|t| t.at);
        files.sort_by_key(|t| t.at);
        if files.len() >= FILES {
            // (Perhaps there was an older one with that mark.)
            files.iter_mut().take(1).for_each(|t| t.is_after_gap = true);
        }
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
        Ok(Kept { folder: folder.to_path_buf(), at, texts, files, are_lost, stops, stops_are: OnDisk::Yes })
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

    /// The mark of a text that the steps have, for the file that is written now. Also when it could not be noted: a file with a mark that nobody
    /// knows takes nothing away, and one with an older mark would bring twice what came since.
    pub fn mark_of(doc: &RichTextDoc) -> TextMark {
        TextMark::of(&as_read(doc.to_markdown().as_str()))
    }

    /// The window has the text of `file` now, or `file` is written with it, and the steps have not got it yet.
    pub fn take(&mut self, file: &RichTextDoc, mark: Option<TextMark>, by: By) {
        let text = as_read(file.to_markdown().as_str());
        if self.is_known(&text) {
            return;
        }
        self.files.push(Taken { at: 0, mark, text, is: Is::Shown, by, is_after_gap: false });
        self.thin_files();
    }

    /// The steps have what the window had.
    pub fn are_in_the_steps(&mut self) {
        self.files.iter_mut().filter(|t| t.is == Is::Shown).for_each(|t| t.is = Is::InTheSteps);
    }

    /// Whether files are to be noted once the steps are on the disk.
    pub fn has_files_to_note(&self) -> bool {
        self.files.iter().any(|t| t.is == Is::InTheSteps)
    }

    /// The steps that have them are on the disk.
    pub fn note_files(&mut self, now: u64) -> OnDisk {
        let mut newest = self.files.iter().map(|t| t.at).max().unwrap_or(0);
        for file in self.files.iter_mut().filter(|t| t.is == Is::InTheSteps) {
            newest = now.max(newest + 1);
            let mark = file.mark.map_or(String::from("-"), |mark| mark.to_string());
            if self.at.save(&format!("{FILE}{newest}"), format!("{mark}\n{}", file.text).as_bytes()).is_err() {
                return OnDisk::No;
            }
            (file.at, file.is) = (newest, Is::Noted);
        }
        OnDisk::Yes
    }

    fn thin_files(&mut self) {
        let is_own = |t: &Taken| t.by == By::Us && t.is == Is::Shown;
        if self.files.iter().filter(|t| is_own(t)).count() > OWN_FILES {
            self.let_go(self.files.iter().position(is_own).unwrap_or(0));
        }
        while self.files.len() > FILES {
            // (Those that are in no step go first, but for the newest.)
            let newest = self.files.len() - 1;
            self.let_go(self.files.iter().position(|t| t.is == Is::Shown).filter(|at| *at < newest).unwrap_or(0));
        }
    }

    fn let_go(&mut self, at: usize) {
        let file = self.files.remove(at);
        self.files.iter_mut().skip(at).filter(|t| t.mark == file.mark).take(1).for_each(|t| t.is_after_gap = true);
        if file.is == Is::Noted {
            // drop: one too many is read the next time, and goes with the next one that is taken in
            let _ = std::fs::remove_file(self.folder.join(format!("{FILE}{}", file.at)));
        }
    }

    fn is_known(&self, text: &str) -> bool {
        self.texts.iter().any(|t| t.text == text) || self.files.iter().any(|t| t.text == text)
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
        let texts = std::mem::take(&mut self.texts).into_iter().map(|t| format!("{TEXT}{}", t.at));
        let files = std::mem::take(&mut self.files).into_iter().filter(|t| t.is == Is::Noted).map(|t| format!("{FILE}{}", t.at));
        texts.chain(files).try_for_each(|name| std::fs::remove_file(self.folder.join(name)))
    }

    /// What `file` is, which says that it was written from `mark`.
    pub fn file_is(&self, file: &RichTextDoc, mark: Option<TextMark>) -> FileIs {
        let text = as_read(file.to_markdown().as_str());
        if self.is_known(&text) {
            return FileIs::Ours;
        }
        if mark == Some(TextMark::of(&text)) {
            return if self.are_lost { FileIs::Unknown } else { FileIs::FromSteps };
        }
        // (Only the very text it was made from says what was removed in it: one that is newer has words that were never there.)
        let mut was = mark.and_then(|mark| self.texts.iter().rev().find(|t| TextMark::of(&t.text) == mark)).map(|t| doc_of(&t.text));
        // The program that changed it may have gone on in it: then what was taken in is no change any more. From the oldest to the newest, each
        // beside the last one that the file has: a device that is behind has the first ones, and never had what came after them.
        let (file, blank) = (doc_of(&text), RichTextDoc::create());
        // There was a text before the next one that nobody knows here. What the file has not of the next one may be new in that one, and then a
        // device that is behind never had it.
        let mut is_after_gap = was.is_none();
        let mut is_in_doubt = false;
        for taken in self.files.iter().filter(|t| t.mark == mark) {
            let text = doc_of(&taken.text);
            is_after_gap |= taken.is_after_gap;
            match after(was.as_ref().unwrap_or(&blank), &text, &file) {
                // (It has all that was new in this one: so it had the ones before, too.)
                After::MadeFrom => (was, is_after_gap, is_in_doubt) = (Some(text), false, false),
                After::Corrected => (was, is_after_gap, is_in_doubt) = (Some(text), false, is_in_doubt || is_after_gap),
                // (Whether it was removed in it, or another device never had it, nobody can say: so it stays.)
                After::NothingNew => return FileIs::Ours,
                After::Apart => {}
            }
        }
        was.filter(|_| !is_in_doubt).map_or(FileIs::Unknown, FileIs::ChangedFrom)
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
        assert!(matches!(kept.file_is(&doc_of("one"), None), FileIs::Unknown));
        assert_eq!((kept.note("one\n", 1_000), kept.note("one two\n", 2_000)), (OnDisk::Yes, OnDisk::Yes));
        let mark = Some(Kept::mark_of(&doc_of("one two")));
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
    fn a_file_that_was_taken_in_is_no_change_any_more_and_what_was_made_from_it_is_one() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("one\n\ntwo\n", 1_000), OnDisk::Yes);
        let mark = Some(Kept::mark_of(&doc_of("one\n\ntwo")));
        let phone = "one\n\ntwo\n\nthree and four";
        kept.take(&doc_of(phone), mark, By::Another);
        // It is in no step yet: a program that starts again takes it in once more.
        assert_eq!((kept.has_files_to_note(), kept.note_files(2_000)), (false, OnDisk::Yes));
        assert!(matches!(kept.file_is(&doc_of(phone), mark), FileIs::Ours));
        assert!(matches!(Kept::open(dir.path()).unwrap().file_is(&doc_of(phone), mark), FileIs::ChangedFrom(_)));
        kept.are_in_the_steps();
        assert_eq!((kept.has_files_to_note(), kept.note_files(2_000)), (true, OnDisk::Yes));
        let mut kept = Kept::open(dir.path()).unwrap();
        assert!(matches!(kept.file_is(&doc_of(phone), mark), FileIs::Ours));
        // The phone went on: in its paragraph, behind it, and it took one out that all had.
        for next in [
            "one\n\ntwo\n\nthree and four and five",
            "one\n\ntwo\n\nthree and four\n\nfive",
            "two\n\nthree and four",
            "one\n\ntwo\n\nthree and 4567",
        ] {
            let FileIs::ChangedFrom(was) = kept.file_is(&doc_of(next), mark) else { panic!("{next}") };
            assert_eq!(was, doc_of(phone), "{next}");
        }
        // Another one never had what the phone wrote: that was not removed there.
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of("one\n\ntwo\n\n5678"), mark) else { panic!() };
        assert_eq!(was, doc_of("one\n\ntwo"));
        // Some of its words are not there any more, and nothing else is: they stay.
        assert!(matches!(kept.file_is(&doc_of("one\n\ntwo\n\nthree and"), mark), FileIs::Ours));
        for n in 0..2 * FILES {
            kept.take(&doc_of(&format!("number {n}")), None, By::Another);
        }
        kept.are_in_the_steps();
        assert_eq!(kept.note_files(3_000), OnDisk::Yes);
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.files.len(), FILES);
        assert!(matches!(kept.file_is(&doc_of(phone), mark), FileIs::Ours));
        kept.forget_texts().unwrap();
        assert!(Kept::open(dir.path()).unwrap().files.is_empty());
    }

    #[test]
    fn a_device_that_is_behind_removes_nothing_of_what_it_never_had() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("Bring the tent\n", 1_000), OnDisk::Yes);
        let mark = Some(Kept::mark_of(&doc_of("Bring the tent")));
        let phone = ["Bring the tent and the stove", "Bring the tent and the stove and two lamps"];
        for text in phone {
            kept.take(&doc_of(text), mark, By::Another);
        }
        let was = |next: &str| match kept.file_is(&doc_of(next), mark) {
            FileIs::ChangedFrom(was) => was.to_markdown().as_str().trim_end().to_string(),
            other => panic!("{next}: {other:?}"),
        };
        // The tablet has the first one of the phone, or none of them; the phone goes on in its last one and corrects a word in it.
        assert_eq!(was("Bring the tent and the stove and salt"), phone[0]);
        assert_eq!(was("Bring the tent. 12345"), "Bring the tent");
        assert_eq!(was("Bring the tent and the stove and two lamps, please"), phone[1]);
        assert_eq!(was("Bring the tent and the stove and two maps"), phone[1]);
        assert!(matches!(kept.file_is(&doc_of(phone[0]), mark), FileIs::Ours));
    }

    #[test]
    fn of_a_text_that_nobody_knows_nothing_was_removed_until_a_file_shows_what_it_was_made_from() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        // The page as it was when it was shared: its file has no mark, and the phone has an older one.
        let page = "Packing list for the lake house\n\nAsk Jon for the key";
        kept.take(&doc_of(page), None, By::Another);
        assert!(matches!(kept.file_is(&doc_of("Packing list for the lake house\n\nBuy bread"), None), FileIs::Unknown));
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of(&format!("{page}\n\nBuy bread")), None) else { panic!() };
        assert_eq!(was, doc_of(page));
    }

    #[test]
    fn a_device_that_writes_on_for_long_under_one_mark_brings_each_word_once() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("one\n", 1_000), OnDisk::Yes);
        let mark = Some(Kept::mark_of(&doc_of("one")));
        let words = |first: &str, many: usize| (2..=many).fold(format!("one {first}"), |text, n| format!("{text} w{n}"));
        for many in 1..FILES + 3 {
            kept.take(&doc_of(&words("w1", many)), mark, By::Another);
        }
        // In the last one the first word was corrected.
        let last = words("v1", FILES + 3);
        kept.take(&doc_of(&last), mark, By::Another);
        kept.are_in_the_steps();
        assert_eq!(kept.note_files(2_000), OnDisk::Yes);
        for kept in [Kept::open(dir.path()).unwrap(), kept] {
            assert_eq!(kept.files.len(), FILES);
            let FileIs::ChangedFrom(was) = kept.file_is(&doc_of(&format!("{last} new")), mark) else { panic!() };
            assert_eq!(was, doc_of(&last));
        }
    }

    #[test]
    fn many_saves_that_are_in_no_step_push_out_no_file_of_another_device() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("one\n", 1_000), OnDisk::Yes);
        let mark = Some(Kept::mark_of(&doc_of("one")));
        let words = |many: usize| (1..=many).fold(String::from("one"), |text, n| format!("{text} w{n}"));
        kept.take(&doc_of("one out"), mark, By::Another);
        for many in 1..=20 {
            kept.take(&doc_of(&words(many)), mark, By::Us);
        }
        assert_eq!(kept.files.len(), OWN_FILES + 1);
        for known in ["one out", words(20).as_str(), words(20 - OWN_FILES + 1).as_str()] {
            assert!(matches!(kept.file_is(&doc_of(known), mark), FileIs::Ours), "{known}");
        }
        let FileIs::ChangedFrom(was) = kept.file_is(&doc_of(&format!("{} new", words(18))), mark) else { panic!() };
        assert_eq!(was, doc_of(&words(18)));
        // That one was let go: nobody says that the words after it were removed.
        assert!(matches!(kept.file_is(&doc_of(&format!("{} new", words(10))), mark), FileIs::Unknown));
    }

    #[test]
    fn when_the_steps_are_lost_no_file_is_taken_for_known() {
        let dir = TempDir::new("together-kept");
        let mut kept = Kept::open(dir.path()).unwrap();
        assert_eq!(kept.note("one\n", 1_000), OnDisk::Yes);
        let mark = Some(Kept::mark_of(&doc_of("one")));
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

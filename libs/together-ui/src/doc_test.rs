//! One document on two devices of one person, over the folder it lies in and without a network: what becomes of the texts that stand in
//! the programs' files, and of the steps that never came to the others.

use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use azlin_together::doc_sync::Person;
use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

use super::*;
use crate::{
    home::Home,
    live::Relay,
    start::{How, Starting, Wish},
};

/// The file of a program: its text, and what it says it was written from.
#[derive(Clone)]
pub(crate) struct File {
    pub doc: RichTextDoc,
    pub mark: Option<TextMark>,
}

pub(crate) fn doc_of(markdown: &str) -> RichTextDoc {
    RichTextDoc::create_from_markdown(markdown)
}

fn text_of(doc: &RichTextDoc) -> String {
    doc.to_markdown().as_str().trim_end().to_string()
}

fn text(live: &LiveDoc) -> String {
    live.shown_doc().as_ref().map(text_of).unwrap_or_default()
}

/// The paragraphs of a text, whatever their order.
fn paragraphs(text: &str) -> Vec<&str> {
    let mut all: Vec<&str> = text.split("\n\n").collect();
    all.sort_unstable();
    all
}

pub(crate) fn file(markdown: &str, mark: Option<TextMark>) -> File {
    File { doc: doc_of(markdown), mark }
}

pub(crate) struct World {
    dir: TempDir,
    keyring: Arc<MemoryKeyring>,
    clock: Cell<u64>,
}

impl World {
    pub fn new() -> World {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis();
        World { dir: TempDir::new("together-doc"), keyring: Arc::new(MemoryKeyring::new()), clock: Cell::new(u64::try_from(now).unwrap()) }
    }

    /// Half a second later each time: nobody waits here for the next look into the folder.
    pub fn now(&self) -> u64 {
        self.clock.set(self.clock.get() + 500);
        self.clock.get()
    }

    fn own(&self, device: &str) -> PathBuf {
        self.dir.path().join(device)
    }

    /// The program of `device` starts with its file, and the document is not open yet.
    fn begin(&self, device: &str, file: Option<&File>) -> LiveDoc {
        self.begin_from(device, file.map(|file| file.doc.clone()), None, file.and_then(|file| file.mark))
    }

    /// The same with the text of the window, that of its file when it is an older one, and what the text or the file was made from.
    pub fn begin_from(&self, device: &str, doc: Option<RichTextDoc>, older: Option<RichTextDoc>, mark: Option<TextMark>) -> LiveDoc {
        let own = self.own(device);
        let home = Home { folder: self.dir.path().join("space"), state: own.join("state"), keyring: self.keyring.clone(), name: String::from("Anna") };
        let wish = Wish {
            how: How::Home(home),
            own,
            id: String::from("letter"),
            name: String::from("Anna"),
            relay: Relay::Default,
            doc,
            file: older,
            mark,
        };
        let mut starting = Starting::new(wish, self.keyring.clone());
        let end = Instant::now() + Duration::from_secs(60);
        let mut live = loop {
            if let Some(live) = starting.look() {
                break live.unwrap();
            }
            assert!(Instant::now() < end, "no keys");
            std::thread::sleep(Duration::from_millis(5));
        };
        live.live.set_off(true);
        live
    }

    pub fn open(&self, device: &str, file: Option<&File>) -> LiveDoc {
        let mut live = self.begin(device, file);
        self.until(&mut live, "it is open", LiveDoc::is_open);
        live
    }

    /// The program finds `file` in the place of its own, and the window has the text that comes out of it.
    fn take(&self, live: &mut LiveDoc, file: &File) -> String {
        match live.with_file(&file.doc, file.mark, None) {
            Found::New(doc) => {
                assert_eq!(live.mine(&doc, self.now()), Taken::Yes);
                text_of(&doc)
            }
            Found::Known(doc) => text_of(&doc),
            Found::Alone => panic!("it is open"),
        }
    }

    fn until(&self, live: &mut LiveDoc, what: &str, done: impl Fn(&LiveDoc) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done(live) {
            assert!(Instant::now() < end, "not in a minute: {what}: {:?} {live:?}", text(live));
            live.live.together.hurry();
            live.pump(self.now());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// It has this text, and all of it is in the log.
    pub fn all_have(&self, live: &mut LiveDoc, wanted: &str) {
        self.until(live, wanted, |live| text(live) == wanted && live.live.together.document().is_some_and(Replica::is_saved));
    }

    /// The program writes `markdown` into its file, and nobody told the document of it before.
    fn save(&self, live: &mut LiveDoc, markdown: &str) -> File {
        let doc = doc_of(markdown);
        let mark = live.saving(&doc, self.now());
        assert!(mark.is_some());
        File { doc, mark }
    }

    /// A document that was opened to others with `markdown`, which is in the log and in the file.
    pub fn begun(&self, device: &str, markdown: &str) -> (LiveDoc, File) {
        let mut live = self.open(device, Some(&file(markdown, None)));
        self.all_have(&mut live, markdown);
        let file = self.save(&mut live, markdown);
        (live, file)
    }
}

#[test]
fn a_program_that_was_killed_while_it_saved_opens_with_every_word_once() {
    let w = World::new();
    let (mut a, before) = w.begun("a", "one");
    let after = w.save(&mut a, "one two");
    drop(a);
    // The new file was written, and the old one is there still.
    for file in [after, before] {
        let mut a = w.open("a", Some(&file));
        w.all_have(&mut a, "one two");
        assert_eq!(a.take_troubles(), []);
    }
}

#[test]
fn what_was_changed_in_the_file_of_a_closed_document_goes_in_beside_what_the_others_wrote_since() {
    let w = World::new();
    let (a, first) = w.begun("a", "one\n\ntwo\n\nthree");
    drop(a);
    let mut b = w.open("b", None);
    w.all_have(&mut b, "one\n\ntwo\n\nthree");
    assert_eq!(b.mine(&doc_of("zero\n\none\n\ntwo\n\nthree"), w.now()), Taken::Yes);
    w.all_have(&mut b, "zero\n\none\n\ntwo\n\nthree");
    let mut a = w.open("a", Some(&file("one\n\nthree new", first.mark)));
    w.all_have(&mut a, "zero\n\none\n\nthree new");
    w.all_have(&mut b, "zero\n\none\n\nthree new");
    assert_eq!((a.take_troubles(), b.take_troubles()), (vec![], vec![]));
}

#[test]
fn a_file_nobody_knows_removes_nothing_and_its_words_go_in_once() {
    let w = World::new();
    let (a, _) = w.begun("a", "one\n\ntwo");
    drop(a);
    let strange = file("one\n\nthree", None);
    // The second time the program was killed before it wrote its file.
    for _ in 0..2 {
        let mut a = w.open("a", Some(&strange));
        w.until(&mut a, "in the log", |a| a.live.together.document().is_some_and(Replica::is_saved));
        assert_eq!(paragraphs(&text(&a)), ["one", "three", "two"]);
        assert_eq!(a.take_troubles(), []);
    }
}

#[test]
fn a_file_of_another_device_doubles_nothing_and_lies_beside_while_its_steps_have_not_come() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    // Its last steps are on this device alone, and the file came to the others.
    let newer = w.save(&mut a, "one\n\ntwo");
    drop(a);
    let mut b = w.open("b", Some(&newer));
    w.all_have(&mut b, "one");
    let troubles = b.take_troubles();
    let [Trouble::LeftBehind(beside)] = troubles.as_slice() else { panic!("{troubles:?}") };
    assert_eq!(std::fs::read_to_string(beside).unwrap().trim_end(), "one\n\ntwo");
    // Here they come.
    let mut a = w.open("a", Some(&newer));
    w.all_have(&mut a, "one\n\ntwo");
    w.all_have(&mut b, "one\n\ntwo");
    let mut c = w.open("c", Some(&newer));
    w.all_have(&mut c, "one\n\ntwo");
    assert_eq!((a.take_troubles(), b.take_troubles(), c.take_troubles()), (vec![], vec![], vec![]));
}

#[test]
fn when_the_copy_on_the_device_is_damaged_the_words_in_the_file_go_in_and_it_is_said_once() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    let newer = w.save(&mut a, "one\n\ntwo");
    drop(a);
    let own = w.own("a").join("own");
    for place in ["steps", "steps.live"].map(|name| own.join(name)).iter().filter(|place| place.exists()) {
        let whole = std::fs::read(place).unwrap();
        std::fs::write(place, &whole[..whole.len() / 2]).unwrap();
    }
    let mut a = w.open("a", Some(&newer));
    w.all_have(&mut a, "one\n\ntwo");
    let troubles = a.take_troubles();
    let [Trouble::LeftBehind(beside)] = troubles.as_slice() else { panic!("{troubles:?}") };
    assert!(beside.is_dir() && beside.to_string_lossy().contains("own-damaged-"), "{beside:?}");
    let file = w.save(&mut a, "one\n\ntwo");
    drop(a);
    let mut a = w.open("a", Some(&file));
    w.all_have(&mut a, "one\n\ntwo");
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn what_was_written_under_an_earlier_link_goes_in_and_its_folder_goes_then() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    w.save(&mut a, "one\n\ntwo");
    drop(a);
    let (own, earlier) = (w.own("a").join("own"), w.own("a").join("own-0123456789abcdef"));
    std::fs::rename(own, &earlier).unwrap();
    let mut a = w.open("a", None);
    w.all_have(&mut a, "one\n\ntwo");
    w.until(&mut a, "the folder is gone", |_| !earlier.exists());
    assert_eq!(a.take_troubles(), []);
    drop(a);
    let mut b = w.open("b", None);
    w.all_have(&mut b, "one\n\ntwo");
}

#[test]
fn a_file_that_another_program_put_in_the_place_of_ones_own() {
    let w = World::new();
    let (mut a, first) = w.begun("a", "one\n\ntwo");
    assert_eq!(a.mine(&doc_of("zero\n\none\n\ntwo"), w.now()), Taken::Yes);
    let mut found = |markdown: &str, mark, mine: Option<&str>| {
        let mine = mine.map(doc_of);
        match a.with_file(&doc_of(markdown), mark, mine.as_ref()) {
            Found::New(doc) => (true, text_of(&doc)),
            Found::Known(doc) => (false, text_of(&doc)),
            Found::Alone => panic!("it is open"),
        }
    };
    let said = |is_new: bool, text: &str| (is_new, text.to_string());
    assert_eq!(found("one\n\ntwo", first.mark, None), said(false, "zero\n\none\n\ntwo"), "an older one of ours");
    assert_eq!(found("one", first.mark, None), said(true, "zero\n\none"), "what was removed there goes");
    // The letter that the window has and the steps have not stays.
    assert_eq!(found("two", first.mark, Some("zero!\n\none\n\ntwo")), said(true, "zero!\n\ntwo"));
    let (is_new, both) = found("one\n\nthree", None, None);
    assert!(is_new);
    assert_eq!(paragraphs(&both), ["one", "three", "two", "zero"]);
}

#[test]
fn what_a_device_that_does_not_take_part_writes_goes_in_once_however_often_its_file_is_read() {
    let w = World::new();
    let (mut a, first) = w.begun("a", "one\n\ntwo");
    let phone = |text: &str| file(text, first.mark);
    assert_eq!(w.take(&mut a, &phone("one\n\ntwo\n\nthree")), "one\n\ntwo\n\nthree");
    w.all_have(&mut a, "one\n\ntwo\n\nthree");
    drop(a);
    // The document is the text of the file, so that was not written again: it says what it said.
    let mut a = w.open("a", Some(&phone("one\n\ntwo\n\nthree")));
    w.all_have(&mut a, "one\n\ntwo\n\nthree");
    // The phone goes on in its text, and its file still says what that was made from.
    for _ in 0..2 {
        assert_eq!(w.take(&mut a, &phone("one\n\ntwo\n\nthree and four")), "one\n\ntwo\n\nthree and four");
    }
    // A word that was corrected there stands here once, beside what somebody else changed since.
    assert_eq!(a.mine(&doc_of("one!\n\ntwo\n\nthree and four"), w.now()), Taken::Yes);
    assert_eq!(w.take(&mut a, &phone("one\n\ntwo\n\nthree and bread")), "one!\n\ntwo\n\nthree and bread");
    // A tablet never had the words of the phone: they are not removed by it.
    let all = ["5678", "one!", "three and bread", "two"];
    let tablet = phone("one\n\ntwo\n\n5678");
    assert_eq!(paragraphs(&w.take(&mut a, &tablet)), all);
    w.until(&mut a, "in the log", |a| a.live.together.document().is_some_and(Replica::is_saved));
    drop(a);
    let mut a = w.open("a", Some(&tablet));
    w.until(&mut a, "in the log", |a| a.live.together.document().is_some_and(Replica::is_saved));
    assert_eq!(paragraphs(&text(&a)), all);
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn what_two_devices_that_do_not_take_part_wrote_stays_also_when_one_of_them_is_behind() {
    let w = World::new();
    let (mut a, first) = w.begun("a", "Bring the tent");
    let there = |text: &str| file(text, first.mark);
    let phone = ["Bring the tent and the stove", "Bring the tent and the stove and two lamps"];
    for text in phone {
        assert_eq!(w.take(&mut a, &there(text)), text);
    }
    // The tablet had the first text of the phone.
    let both = w.take(&mut a, &there("Bring the tent and the stove and salt"));
    assert!(both.starts_with(phone[0]) && both.contains(" and two lamps") && both.contains(" and salt"), "{both}");
    assert_eq!(both.len(), phone[1].len() + " and salt".len());
}

#[test]
fn a_device_with_a_page_from_before_it_was_shared_removes_nothing_in_it() {
    let w = World::new();
    let mut a = w.open("a", Some(&file("Packing list for the lake house\n\nAsk Jon for the key", None)));
    assert!(a.mark_at.is_some() && a.mark().is_some());
    let phone = file("Packing list for the lake house\n\nBuy bread", None);
    assert_eq!(paragraphs(&w.take(&mut a, &phone)), ["Ask Jon for the key", "Buy bread", "Packing list for the lake house"]);
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn what_is_written_and_what_comes_while_the_document_is_opened_goes_in_once() {
    let w = World::new();
    let (a, first) = w.begun("a", "one\n\ntwo");
    drop(a);
    let mut a = w.begin("a", Some(&first));
    a.not_open_yet(&doc_of("one and\n\ntwo"));
    // The phone's file comes, and this program writes its own: neither is made from another text than the file says.
    let phone = file("one\n\ntwo\n\nthree", first.mark);
    let Found::New(both) = a.with_file(&phone.doc, phone.mark, Some(&doc_of("zero\n\none and\n\ntwo"))) else { panic!() };
    assert_eq!(text_of(&both), "zero\n\none and\n\ntwo\n\nthree");
    assert_eq!(a.saving(&both, w.now()), None);
    w.all_have(&mut a, "zero\n\none and\n\ntwo\n\nthree");
    drop(a);
    // Its own file was not written, and a letter is typed before the document is open.
    let mut a = w.begin("a", Some(&phone));
    a.not_open_yet(&doc_of("one\n\ntwo\n\nthree!"));
    w.all_have(&mut a, "zero\n\none and\n\ntwo\n\nthree!");
    // With another device's file and nothing typed that file counts.
    let mut b = w.begin("b", Some(&first));
    assert!(matches!(b.with_file(&phone.doc, phone.mark, Some(&first.doc)), Found::Alone));
    // And somebody who has no text of it yet writes something.
    let mut c = w.begin("c", None);
    c.not_open_yet(&RichTextDoc::create());
    c.not_open_yet(&doc_of("five"));
    w.until(&mut c, "it is open, and in the log", |c| c.is_open() && c.live.together.document().is_some_and(Replica::is_saved));
    assert_eq!(paragraphs(&text(&c)), ["five", "one and", "three!", "two", "zero"]);
}

#[test]
fn a_file_written_when_nothing_can_be_noted_does_not_say_that_it_was_made_from_an_older_text() {
    let w = World::new();
    let (mut a, first) = w.begun("a", "one");
    let notes = w.own("a").join("file");
    std::fs::remove_dir_all(&notes).unwrap();
    std::fs::write(&notes, b"no folder").unwrap();
    let newer = w.save(&mut a, "one\n\ntwo");
    assert_ne!(newer.mark, first.mark);
    assert_eq!(a.says(), Says::NotKept);
    drop(a);
    std::fs::remove_file(&notes).unwrap();
    let mut a = w.open("a", Some(&newer));
    w.all_have(&mut a, "one\n\ntwo");
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn what_is_gone_when_the_log_was_read_once_more_lies_beside() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    assert!(lacks(&doc_of("one"), &doc_of("one\n\ngone")) && !lacks(&doc_of("zero\n\none"), &doc_of("one")));
    // The disk does not take it at first: something else has its place.
    let gone = doc_of("one\n\ngone");
    let (_, place) = a.place_beside(gone.to_markdown().as_str());
    std::fs::create_dir(&place).unwrap();
    a.beside_soon(&gone);
    assert_eq!((a.take_troubles(), a.says()), (vec![], Says::NotKept));
    std::fs::remove_dir(&place).unwrap();
    a.pump(w.now());
    assert_ne!(a.says(), Says::NotKept);
    let troubles = a.take_troubles();
    let [Trouble::LeftBehind(beside)] = troubles.as_slice() else { panic!("{troubles:?}") };
    assert_eq!(std::fs::read_to_string(beside).unwrap().trim_end(), "one\n\ngone");
}

#[test]
fn what_only_the_copy_of_somebody_had_lies_beside_and_the_person_hears_whose_it_was() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    let node = |markdown: &str| to_node(&doc_of(markdown));
    let basis = Basis::Copy { by: Person([9; 16]), read: 3, lines: 3 };
    a.was_read_again(&Reread { was: node("one\n\nforged"), basis, is: node("one") });
    let troubles = a.take_troubles();
    let [Trouble::CopyLeftBehind { from: Maker::Unknown, at }] = troubles.as_slice() else { panic!("{troubles:?}") };
    assert_eq!(std::fs::read_to_string(at).unwrap().trim_end(), "one\n\nforged");
    // The copy left a sentence out. The document has it now, and nothing lies beside.
    a.was_read_again(&Reread { was: node("one"), basis, is: node("one\n\ntwo") });
    assert_eq!(a.take_troubles(), [Trouble::CopyDiffers(Maker::Unknown)]);
    a.was_read_again(&Reread { was: node("one"), basis, is: node("one") });
    assert_eq!(a.take_troubles(), []);
}

#[test]
fn a_link_that_lets_people_comment_has_its_end_and_can_be_turned_off() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    assert!(a.tells_news(0) && !a.tells_news(0));
    let end = w.now() / 1_000 + 86_400;
    // Another program of this person makes it.
    a.live.together.change_rights(move |doc| doc.make_link(Right::Comment, end).map(|_| ()));
    w.until(&mut a, "the link is in the list", |a| a.links(Right::Comment, 0) == Links::Until(end));
    assert!(a.tells_news(0), "the window is built again");
    assert_eq!([Right::Read, Right::Edit].map(|right| a.links(right, 0)), [Links::Missing, Links::Missing]);
    assert_eq!(a.links(Right::Comment, end * 1_000), Links::Missing, "it has come to its end");
    a.stop_links(Right::Comment);
    assert_eq!(a.links(Right::Comment, 0), Links::Ending, "it opens the document until the folder has it");
    w.until(&mut a, "it is off", |a| a.links(Right::Comment, 0) == Links::Missing);
}

#[test]
fn the_last_link_to_end_counts_and_one_without_an_end_counts_most() {
    let link = |right, until| DocumentLinkInfo { id: String::from("00"), right, until };
    let all = [link(Right::Read, 20), link(Right::Read, 30), link(Right::Read, 10), link(Right::Edit, 40), link(Right::Edit, 0), link(Right::Edit, 50)];
    assert_eq!(links_to(&all, Right::Read, 5_000), Links::Until(30));
    assert_eq!(links_to(&all, Right::Read, 30_000), Links::Missing);
    assert_eq!(links_to(&all, Right::Edit, 60_000), Links::UntilTurnedOff);
    assert_eq!(links_to(&all, Right::Comment, 0), Links::Missing);
}

#[test]
fn what_is_written_when_the_document_is_not_open_to_the_person_any_more_goes_in_when_it_is_again() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one\n\ntwo");
    let mut b = w.open("b", None);
    a.part(w.now());
    assert_eq!(b.mine(&doc_of("zero\n\none\n\ntwo"), w.now()), Taken::Yes);
    w.all_have(&mut b, "zero\n\none\n\ntwo");
    w.all_have(&mut a, "zero\n\none\n\ntwo");
    // What the person writes for themselves is in the file, and no step has it.
    let file = w.save(&mut a, "one\n\ntwo\n\nthree");
    assert_eq!(text(&a), "zero\n\none\n\ntwo");
    let both = a.meet(&file.doc).map(|doc| text_of(&doc));
    assert_eq!((both.as_deref(), a.is_apart()), (Some("zero\n\none\n\ntwo\n\nthree"), false));
    // The same when the program was closed in between.
    drop(a);
    let mut a = w.open("a", Some(&file));
    w.all_have(&mut a, "zero\n\none\n\ntwo\n\nthree");
    w.all_have(&mut b, "zero\n\none\n\ntwo\n\nthree");
    // It is open to them again, and they may only read now: what they wrote lies beside.
    a.part(w.now());
    a.report.as_mut().unwrap().right = Some(Right::Read);
    let mine = doc_of("zero\n\none\n\ntwo\n\nthree\n\nfour");
    assert_eq!(a.meet(&mine).map(|doc| text_of(&doc)).as_deref(), Some("zero\n\none\n\ntwo\n\nthree"));
    // And so does a letter that they typed before they heard of it.
    let late = doc_of("zero\n\none\n\ntwo\n\nthree!");
    assert_eq!([a.mine(&late, w.now()), a.mine(&a.shown_doc().unwrap(), w.now())], [Taken::No, Taken::No]);
    let beside = |trouble: &Trouble| match trouble {
        Trouble::LeftBehind(at) => std::fs::read_to_string(at).unwrap().trim_end().to_string(),
        Trouble::NoLink => panic!("nobody asked for a link"),
        Trouble::CopyDiffers(_) | Trouble::CopyLeftBehind { .. } => panic!("nobody made a copy"),
    };
    let troubles = a.take_troubles();
    assert_eq!(troubles.iter().map(beside).collect::<Vec<_>>(), [text_of(&mine), text_of(&late)]);
}

#[test]
fn a_document_with_an_address_too_long_for_the_others_is_kept_beside_when_it_is_opened_to_them() {
    let w = World::new();
    let long = format!("one [two](https://example.org/{})", "x".repeat(40_000));
    let mut a = w.open("a", Some(&file(&long, None)));
    w.all_have(&mut a, "one two");
    let troubles = a.take_troubles();
    let [Trouble::LeftBehind(beside)] = troubles.as_slice() else { panic!("{troubles:?}") };
    assert_eq!(std::fs::read_to_string(beside).unwrap().trim_end(), long);
}

#[test]
fn each_address_too_long_for_the_others_is_kept_beside_and_said_once() {
    let w = World::new();
    let (mut a, _) = w.begun("a", "one");
    let long = |letter: &str| format!("one [two](https://example.org/{})", letter.repeat(40_000));
    for letter in ["x", "y"] {
        for _ in 0..2 {
            assert_eq!(a.mine(&doc_of(&long(letter)), w.now()), Taken::Yes);
        }
        w.all_have(&mut a, "one two");
        let troubles = a.take_troubles();
        let [Trouble::LeftBehind(beside)] = troubles.as_slice() else { panic!("{troubles:?}") };
        assert_eq!(std::fs::read_to_string(beside).unwrap().trim_end(), long(letter));
    }
}

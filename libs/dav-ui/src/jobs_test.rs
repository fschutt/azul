//! The changes of a person on their way to the disk: with a folder, without a window and without a server.

use azlin_dav::{
    account::{accounts_dir, Accounts},
    client::Kind,
    shelf::{id_of, Item, Saved, Shelf},
    url::Url,
};
use azul_storage::testing::TempDir;

use super::{do_step, waiting_in, Change, DavUi, FileJob, NetJob, NotSaved, Step, AGAIN_SECS};

const ACCOUNT: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
const BOOK: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const OTHER: &str = "1e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
const UNTICKED: &str = "2e4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";

struct Desk {
    dir: TempDir,
    accounts: Accounts,
}

impl Desk {
    fn new() -> Desk {
        let dir = TempDir::new("dav-ui");
        let folder = accounts_dir(Some(dir.path().to_path_buf()), &dir.path().join("Azlin"));
        let book = |id: &str, name: &str, chosen: bool| format!(r#"{{"id":"{id}","kind":"contacts","url":"https://dav.example.org/{name}/","name":"{name}","writable":true,"chosen":{chosen}}}"#);
        let books = [book(BOOK, "book", true), book(OTHER, "other", true), book(UNTICKED, "unticked", false)].join(",");
        let json = format!(r#"{{"format":"azlin.dav.account","version":1,"id":"{ACCOUNT}","name":"ann","user":"ann","hosts":["dav.example.org"],"collections":[{books}]}}"#);
        std::fs::create_dir_all(folder.join(ACCOUNT)).unwrap();
        std::fs::write(folder.join(ACCOUNT).join("account.json"), json).unwrap();
        Desk { accounts: Accounts::new(folder), dir }
    }

    fn shelf(&self, book: &str) -> Shelf {
        let account = self.accounts.load().0.remove(0);
        self.accounts.shelf(ACCOUNT, account.collections.iter().find(|c| c.id == book).unwrap()).unwrap()
    }

    fn texts(&self, book: &str) -> Vec<String> {
        let mut all: Vec<String> = self.shelf(book).load().unwrap().items.values().filter_map(|i| i.text().map(str::to_string)).collect();
        all.sort();
        all
    }

    /// The entry `name` as the server has it.
    fn there(&self, name: &str, text: &str) -> String {
        let url = url("book", name);
        self.shelf(BOOK).update(&id_of(&url), |_| Ok(Some(Item::from_server(&url, "\"1\"", text)))).unwrap();
        id_of(&url)
    }

    fn page(&self) -> DavUi {
        let mut page = DavUi::new(Kind::Contacts, Some(self.dir.path().to_path_buf()), &self.dir.path().join("Azlin"));
        page.model.read(self.accounts.load().0);
        page
    }

    fn run(&self, step: &mut Step) -> Result<Saved, NotSaved> {
        do_step(&self.accounts, "{title}", step)
    }
}

fn url(book: &str, name: &str) -> Url {
    Url::parse(&format!("https://dav.example.org/{book}/{name}")).unwrap()
}

fn card(name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:{name}\r\nEND:VCARD\r\n")
}

fn step(changes: Vec<(&str, Change)>) -> Step {
    Step::new(1, changes.into_iter().map(|(book, change)| (ACCOUNT.to_string(), book.to_string(), change)).collect(), Vec::new())
}

fn no(key: &str) -> Result<Saved, NotSaved> {
    Err(NotSaved::No(key.to_string()))
}

#[test]
fn a_move_is_in_one_of_the_two_books_in_the_end() {
    let desk = Desk::new();
    let id = desk.there("1.vcf", &card("Ann"));
    let still = |seen: &str| (BOOK, Change::Still { id: id.clone(), seen: card(seen) });
    let add = (OTHER, Change::Add { url: url("other", "new.vcf"), text: card("Ann") });
    let out = |seen: &str| (BOOK, Change::Delete { id: id.clone(), seen: card(seen) });
    // somebody changed it meanwhile: nothing is made, nothing goes
    assert_eq!(desk.run(&mut step(vec![still("Old"), add.clone(), out("Old")])), no("azdav-not-moved"));
    assert_eq!((desk.texts(BOOK), desk.texts(OTHER)), (vec![card("Ann")], vec![]));
    // it is changed after the new one was made: that one is taken back
    assert_eq!(desk.run(&mut step(vec![add.clone(), out("Old")])), no("azdav-changed-meanwhile"));
    assert_eq!((desk.texts(BOOK), desk.texts(OTHER)), (vec![card("Ann")], vec![]));
    assert_eq!(desk.run(&mut step(vec![still("Ann"), add, out("Ann")])), Ok(Saved::Done));
    assert_eq!((desk.texts(BOOK), desk.texts(OTHER)), (vec![], vec![card("Ann")]));
}

#[test]
fn a_step_goes_on_where_it_ended() {
    let desk = Desk::new();
    let file = desk.dir.path().join("event.json");
    let id = desk.there("1.vcf", &card("Ann"));
    let mut one = step(vec![(BOOK, Change::Save { id, seen: card("Ann"), text: card("Bea") })]);
    one.done = 1;
    assert_eq!(desk.run(&mut one), Ok(Saved::Done));
    assert_eq!(desk.texts(BOOK), [card("Ann")], "what is done is not done again");
    std::fs::write(&file, "{}").unwrap();
    one.done = 0;
    one.after = vec![file];
    assert_eq!(desk.run(&mut one), Ok(Saved::Done));
    assert_eq!(desk.texts(BOOK), [card("Bea")]);
}

/// Undo of one date: what somebody else changed in the series since then stays.
#[test]
fn undo_brings_back_what_was_deleted_and_nothing_older() {
    let desk = Desk::new();
    let two = |name: &str, note: &str| card(name).replace("END:VCARD", &format!("NOTE:{note}\r\nEND:VCARD"));
    let id = desk.there("1.vcf", &two("Without", "newer"));
    let back = Change::Restore { id: id.clone(), text: two("With", "old"), left: Some(two("Without", "old")) };
    assert_eq!(desk.run(&mut step(vec![(BOOK, back)])), Ok(Saved::Done));
    assert_eq!(desk.texts(BOOK), [two("With", "newer")]);
    // a whole entry
    desk.shelf(BOOK).delete(&id).unwrap();
    assert!(desk.texts(BOOK).is_empty());
    let back = Change::Restore { id, text: two("Older", "older"), left: None };
    assert_eq!(desk.run(&mut step(vec![(BOOK, back.clone())])), Ok(Saved::Done));
    assert_eq!(desk.texts(BOOK), [two("With", "newer")]);
    // the server heard of the deletion already
    let gone = Change::Restore { id: id_of(&url("book", "gone.vcf")), text: card("Gone"), left: None };
    assert_eq!(desk.run(&mut step(vec![(BOOK, gone)])), Ok(Saved::Done));
    assert_eq!(desk.texts(BOOK).len(), 2);
}

#[test]
fn nothing_is_written_into_a_book_that_is_not_wanted() {
    let desk = Desk::new();
    let add = Change::Add { url: url("unticked", "1.vcf"), text: card("Ann") };
    assert_eq!(desk.run(&mut step(vec![(UNTICKED, add)])), no("azdav-not-chosen"));
}

/// The disk is full: the change stays the first in line, the later ones wait behind it, and the window keeps what it shows.
#[test]
fn a_change_that_cannot_be_written_is_tried_again_in_its_order() {
    let desk = Desk::new();
    let mut page = desk.page();
    for tag in [1, 2] {
        page.change(Step::new(tag, Vec::new(), Vec::new()));
    }
    let tag = |job: Option<FileJob>| match job {
        Some(FileJob::Step(step)) => step.tag,
        _ => 0,
    };
    let one = Step::new(1, Vec::new(), Vec::new());
    for now in [1_000, 1_000 + AGAIN_SECS] {
        assert_eq!(tag(page.next_file_job(now)), 1);
        assert!(page.next_file_job(now).is_none(), "one at a time");
        page.files_busy = false;
        page.step_ended(&one, &Err(NotSaved::Later("full".into())), now);
        assert!(page.next_file_job(now + AGAIN_SECS - 1).is_none());
        assert!(!page.is_current(false, page.landings) && !page.is_current(true, page.landings));
    }
    // the window wants to close: it is tried at once, then the person is told, then it closes
    assert!(page.holds_close());
    assert_eq!(tag(page.next_file_job(1_011)), 1);
    page.files_busy = false;
    page.step_ended(&one, &Err(NotSaved::Later("full".into())), 1_011);
    assert_eq!(page.close_ended(), Some(false));
    assert!(!page.holds_close());
    // there is room again
    assert_eq!(tag(page.next_file_job(2_000)), 1);
    page.files_busy = false;
    page.step_ended(&one, &Ok(Saved::Done), 2_000);
    assert!(page.holds_close(), "the second one waits");
    assert_eq!(tag(page.next_file_job(2_000)), 2);
    page.files_busy = false;
    page.step_ended(&Step::new(2, Vec::new(), Vec::new()), &Ok(Saved::Done), 2_000);
    assert_eq!(page.close_ended(), Some(true));
}

/// A sync read the entries, then the person changed one: its reading is not shown, and what is there is read again.
#[test]
fn an_older_reading_is_not_shown() {
    let desk = Desk::new();
    let mut page = desk.page();
    let began = page.landings;
    assert!(page.is_current(true, began));
    page.step_ended(&Step::new(1, Vec::new(), Vec::new()), &Ok(Saved::Done), 1_000);
    assert!(!page.is_current(true, began));
    assert!(matches!(page.next_file_job(1_000), Some(FileJob::Read)));
    page.files_busy = false;
    assert!(page.is_current(false, began), "the reading of the file lane is the newest");
}

/// Taking the tick away from a book gives up what waits in it: only when the person says so.
#[test]
fn a_book_with_changes_that_wait_does_not_go_without_a_word() {
    let desk = Desk::new();
    assert_eq!(waiting_in(&desk.accounts, ACCOUNT, BOOK).unwrap(), 0);
    desk.shelf(BOOK).add(&url("book", ""), &card("Ann")).unwrap();
    assert_eq!(waiting_in(&desk.accounts, ACCOUNT, BOOK).unwrap(), 1);

    let mut page = desk.page();
    let add = |tag| Step::new(tag, vec![(ACCOUNT.into(), BOOK.into(), Change::Add { url: url("book", "2.vcf"), text: card("Bea") })], Vec::new());
    page.change(add(1));
    page.choose(ACCOUNT, BOOK, false, false);
    assert!(page.next_network_job().is_none(), "first the change is written, so that it counts");
    assert!(page.next_file_job(1_000).is_some());
    page.files_busy = false;
    // it cannot be written: the person is asked at once
    page.step_ended(&add(1), &Err(NotSaved::Later("full".into())), 1_000);
    page.choose(ACCOUNT, BOOK, false, false);
    assert_eq!(page.model.unticking, Some((ACCOUNT.into(), BOOK.into(), 1)));
    page.choose(ACCOUNT, BOOK, false, true);
    assert!(page.model.unticking.is_none() && !page.writes());
    assert!(matches!(page.next_network_job(), Some(NetJob::Choose { chosen: false, .. })));
}

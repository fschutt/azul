//! The whole way with two people and one drive, and what a third one can try on it.

use azlin_sdt::{
    asks::{Ask, Group},
    text::{hex, unhex},
};
use azul_crypto::rng::OsRng;
use azul_storage::ctl::Quiet;

use crate::{
    admin::{Card, Verdict},
    code_of,
    fixtures::{control, owner, page, small, world, World, CLOSED, DAY, NOW, PROGRAM, WIDER},
    ledger::{Approved, Ledger, Standing, Who},
    place::{self, Part},
    request::{Request, SignedRequest},
    review::{self, Package, Review, Row},
    sent::{self, SentList, State},
};

const CAP: u64 = 1024 * 1024;

fn copy(world: &World, signed: &SignedRequest) -> std::path::PathBuf {
    world.dir.path().join("private").join(format!("{}.sdt", hex(&signed.request.build)))
}

fn read(world: &World, signed: &SignedRequest) -> Package {
    let to = copy(world, signed);
    place::fetch(&world.drive, &signed.request, &to, CAP).unwrap();
    review::open_package(&to, signed, PROGRAM).unwrap()
}

fn approved(signed: &SignedRequest, later: bool) -> Approved {
    Approved { host: signed.request.host.clone(), key: hex(&signed.publisher), version: signed.request.version, build: hex(&signed.request.build), later, at: NOW, statements: Vec::new(), by_rule: false, placed: true }
}

#[test]
fn a_page_is_sent_read_approved_and_the_sender_sees_it() {
    let world = world();
    let admins = place::admins(&world.drive, NOW).unwrap();
    assert_eq!(admins, [world.card.clone()]);
    let mut sent = world.send(1, CLOSED);
    let mut ledger = Ledger::default();
    let inbox = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap();
    let signed = inbox.open().next().unwrap().clone();
    assert_eq!((signed.request.name.as_str(), signed.request.note.as_str(), signed.request.version), ("Sam Sender", "The winter sale", 1));
    assert_eq!(ledger.sender(&signed.publisher, &signed.request.name), Who::New);
    assert_eq!(code_of(&signed.publisher), code_of(&world.sender.publisher()), "both sides show one code");
    let package = read(&world, &signed);
    let review = Review::of(&signed, &package, None);
    assert_eq!((review.site.as_str(), review.files, review.hosts()), ("Shop", 2, vec!["shop.example.org"]));
    assert!(!review.nothing_new(), "a first version always asks");
    assert!(!sent.refresh(&world.drive, NOW + 20).unwrap(), "nothing is said yet");
    world.answer(&sent, &world.admin, Verdict::Approved { later: true });
    assert!(sent.refresh(&world.drive, NOW + 70).unwrap());
    assert_eq!(sent.state, State::Approved { by: "Ada Admin".to_string(), at: NOW + 60, later: true });
    ledger.trust(&signed.publisher, &signed.request.name, NOW).unwrap();
    ledger.close(&signed.request, Some("the answer".to_string()), NOW);
    assert_eq!(ledger.deliver(&world.drive), 0);
    let after = ledger.inbox(&world.drive, &world.card.id, NOW + 80).unwrap();
    assert_eq!((after.open().count(), after.items[0].standing), (0, Standing::Answered), "an answered request is not asked again");
}

#[test]
fn a_refusal_says_why_and_a_decision_of_another_key_is_none() {
    let world = world();
    let mut sent = world.send(1, CLOSED);
    world.answer(&sent, &control(), Verdict::Approved { later: true });
    assert!(!sent.refresh(&world.drive, NOW + 70).unwrap(), "a forged approval changes nothing");
    world.answer(&sent, &world.admin, Verdict::Refused { reason: "The price list is old".to_string() });
    sent.refresh(&world.drive, NOW + 70).unwrap();
    assert_eq!(sent.state, State::Refused { by: "Ada Admin".to_string(), at: NOW + 60, reason: "The price list is old".to_string() });
    // the answer to one request is no answer to another
    let mut second = world.send(2, CLOSED);
    std::fs::copy(world.on_drive(&place::key(&unhex(&sent.id).unwrap(), Part::Decision)), world.on_drive(&place::key(&unhex(&second.id).unwrap(), Part::Decision))).unwrap();
    assert!(!second.refresh(&world.drive, NOW + 80).unwrap());
}

#[test]
fn a_page_that_is_swapped_after_it_was_sent_is_refused() {
    let world = world();
    let sent = world.send(1, CLOSED);
    let ledger = Ledger::default();
    let signed = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    let on_drive = world.on_drive(&place::key(&unhex(&sent.id).unwrap(), Part::Page));
    let to = copy(&world, &signed);
    // another page of the same sender, of the same size or not
    std::fs::write(&on_drive, page(&world.sender, 1, WIDER, &small())).unwrap();
    assert_eq!(place::fetch(&world.drive, &signed.request, &to, CAP).unwrap_err().code, "other-file");
    let mut flipped = std::fs::read(world.dir.path().join("page-1.sdt")).unwrap();
    let last = flipped.len() / 2;
    flipped[last] ^= 1;
    std::fs::write(&on_drive, &flipped).unwrap();
    assert_eq!(place::fetch(&world.drive, &signed.request, &to, CAP).unwrap_err().code, "other-file");
    assert!(!to.exists(), "nothing of it is kept");
    // the private copy is held against the digest again when it is opened
    std::fs::write(&on_drive, std::fs::read(world.dir.path().join("page-1.sdt")).unwrap()).unwrap();
    place::fetch(&world.drive, &signed.request, &to, CAP).unwrap();
    std::fs::write(&to, page(&world.sender, 1, WIDER, &small())).unwrap();
    assert_eq!(review::open_package(&to, &signed, PROGRAM).err().unwrap().code, "other-file");
}

#[test]
fn a_request_that_another_key_signed_for_the_page_does_not_open_it() {
    let world = world();
    let sent = world.send(1, CLOSED);
    let mallory = owner();
    // Mallory signs a request of their own around Sam's page and calls themself Sam
    let mut forged = Request::open(&std::fs::read_to_string(world.on_drive(&place::key(&unhex(&sent.id).unwrap(), Part::Request))).unwrap()).unwrap().request;
    forged.id = [9; 16];
    let text = forged.sign(&mallory, &mut OsRng).unwrap();
    place::put_request(&world.drive, &forged.id, &text, &world.dir.path().join("page-1.sdt"), None, &Quiet).unwrap();
    let mut ledger = Ledger::default();
    ledger.trust(&world.sender.publisher(), "Sam Sender", NOW).unwrap();
    let inbox = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap();
    let theirs = inbox.open().find(|signed| signed.request.id == [9; 16]).unwrap();
    assert_eq!(ledger.sender(&theirs.publisher, &theirs.request.name), Who::TakenName, "the name is Sam's, the key is not");
    let to = copy(&world, theirs);
    place::fetch(&world.drive, &theirs.request, &to, CAP).unwrap();
    let refused = review::open_package(&to, theirs, PROGRAM).err().unwrap();
    assert!(refused.code == "package" && refused.detail.contains("sdt-reject-signer"), "{refused}");
    // Mallory cannot send Sam's page from their own computer either
    let page = world.dir.path().join("page-1.sdt");
    assert_eq!(sent::send(&world.drive, "shared", &mallory, &world.ask(&page, NOW), PROGRAM, &mut OsRng, &Quiet).unwrap_err().code, "other-key");
}

#[test]
fn a_copied_an_expired_a_withdrawn_and_an_older_request_do_not_wait() {
    let world = world();
    let mut first = world.send(1, CLOSED);
    let id = unhex::<16>(&first.id).unwrap();
    // a copy under another number
    let other = world.on_drive(&place::key(&[5; 16], Part::Request));
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::copy(world.on_drive(&place::key(&id, Part::Request)), &other).unwrap();
    let ledger = Ledger::default();
    let inbox = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap();
    assert_eq!((inbox.items.len(), inbox.unreadable), (1, 1));
    assert_eq!(ledger.inbox(&world.drive, &world.card.id, NOW + 8 * DAY).unwrap().items[0].standing, Standing::Expired);
    first.refresh(&world.drive, NOW + 8 * DAY).unwrap();
    assert_eq!(first.state, State::Expired);
    // the newer one of the same person for the same site stands in for it
    let mut second = world.send(2, CLOSED);
    let inbox = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap();
    assert_eq!(inbox.items.iter().map(|item| (item.signed.request.version, item.standing)).collect::<Vec<_>>(), [(2, Standing::Open), (1, Standing::Replaced)]);
    // a note that another key signed takes nothing back, the sender's does and the page is gone
    let second_id = unhex::<16>(&second.id).unwrap();
    place::put_text(&world.drive, &second_id, Part::Withdrawn, &crate::request::withdrawal(&second_id, &owner(), &mut OsRng).unwrap()).unwrap();
    assert_eq!(ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().items[0].standing, Standing::Open);
    second.withdraw(&world.drive, &world.sender, &mut OsRng).unwrap();
    assert_eq!(second.state, State::Withdrawn);
    let inbox = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap();
    assert_eq!(inbox.items[0].standing, Standing::Withdrawn);
    assert_eq!(place::fetch(&world.drive, &inbox.items[0].signed.request, &copy(&world, &inbox.items[0].signed), CAP).unwrap_err().code, "gone");
    // a request for another admin is not shown
    assert!(ledger.inbox(&world.drive, &"0".repeat(32), NOW).unwrap().items.is_empty());
}

#[test]
fn an_oversized_page_is_not_fetched_and_a_hostile_one_is_not_opened() {
    let world = world();
    world.send(1, CLOSED);
    let signed = Ledger::default().inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    assert_eq!(place::fetch(&world.drive, &signed.request, &copy(&world, &signed), 100).unwrap_err().code, "too-large");
    // a request can name any bytes: a file that is no page is refused by the reader of the page
    let bad = world.file("bad.sdt", b"PK\x03\x04 and nothing that a zip has");
    assert_eq!(sent::send(&world.drive, "shared", &world.sender, &world.ask(&bad, NOW), PROGRAM, &mut OsRng, &Quiet).unwrap_err().code, "package");
    let (file, size) = place::digest_of(&bad).unwrap();
    let request = Request { id: [3; 16], file, size, ..signed.request.clone() };
    let hostile = SignedRequest { request, publisher: signed.publisher };
    assert_eq!(review::open_package(&bad, &hostile, PROGRAM).err().unwrap().code, "package");
}

#[test]
fn a_later_version_follows_by_the_rule_only_when_it_asks_for_nothing_new() {
    let world = world();
    let mut ledger = Ledger::default();
    world.send(1, CLOSED);
    let one = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    let base = read(&world, &one);
    ledger.close(&one.request, None, NOW);
    ledger.approve(approved(&one, true));
    world.send(2, CLOSED);
    let two = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    let same = Review::of(&two, &read(&world, &two), Some((&base, NOW)));
    assert!(same.nothing_new());
    assert!(!ledger.follows(&same, &[]), "a sender whose code was not compared never follows");
    ledger.trust(&one.publisher, "Sam Sender", NOW).unwrap();
    assert!(ledger.follows(&same, &[]));
    assert!(!ledger.follows(&same, &["a statement whose text is new".to_string()]));
    world.send(3, WIDER);
    let three = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    let wider = Review::of(&three, &read(&world, &three), Some((&base, NOW)));
    assert_eq!(wider.rows.iter().filter(|row| row.new).map(|row| row.ask.to_string()).collect::<Vec<_>>(), ["outgoing load api.example.net"]);
    assert!(!ledger.follows(&wider, &[]));
    // a page for two addresses follows only while the version before is the page that was approved on both
    let blog = "blog.example.org";
    let mut both = same.clone();
    both.rows.push(Row { ask: Ask { group: Group::Host, words: vec![blog.to_string()], amount: None }, new: false });
    assert!(!ledger.follows(&both, &[]), "nothing was approved there");
    ledger.approve(Approved { host: blog.to_string(), ..approved(&one, true) });
    assert!(ledger.follows(&both, &[]));
    ledger.mark_hosts(&mut both, |_| None);
    assert!(both.nothing_new());
    ledger.approve(Approved { host: blog.to_string(), key: "somebody else".to_string(), version: 9, build: "theirs".to_string(), ..approved(&one, true) });
    assert!(!ledger.follows(&both, &[]), "it would take the place of a page that was approved since");
    ledger.mark_hosts(&mut both, |_| None);
    assert_eq!(both.rows.iter().filter(|row| row.new).map(|row| row.ask.to_string()).collect::<Vec<_>>(), ["host blog.example.org"]);
    // without the rule nothing follows
    ledger.approve(approved(&one, false));
    assert!(!ledger.follows(&same, &[]));
}

#[test]
fn a_forged_card_is_not_shown_and_the_name_on_a_card_is_plain_words() {
    let world = world();
    let (card, text) = Card::sign("Eve\u{202e}\n Admin", &control(), NOW, &mut OsRng).unwrap();
    assert_eq!(card.name, "Eve Admin");
    // under the name of another key
    std::fs::write(world.on_drive(&format!("{}admins/{}.txt", place::FOLDER, world.card.id)), &text).unwrap();
    assert!(place::admins(&world.drive, NOW).unwrap().is_empty());
    place::put_admin(&world.drive, &card, &text.replace("Eve", "Ada")).unwrap();
    assert!(place::admins(&world.drive, NOW).unwrap().is_empty());
    place::put_admin(&world.drive, &card, &text).unwrap();
    assert_eq!(place::admins(&world.drive, NOW).unwrap().len(), 1);
    place::remove_admin(&world.drive, &card.id).unwrap();
    assert!(place::admins(&world.drive, NOW).unwrap().is_empty());
}

#[test]
fn the_list_of_the_sender_and_the_ledger_read_back_and_a_damaged_one_is_an_error() {
    let world = world();
    let path = world.dir.path().join("a").join("sent.json");
    let mut list = SentList::load(&path).unwrap();
    list.name = "Sam Sender".to_string();
    list.add(world.send(1, CLOSED));
    list.save(&path).unwrap();
    assert_eq!(SentList::load(&path).unwrap(), list);
    let ledger_path = world.dir.path().join("a").join("ledger.json");
    let mut ledger = Ledger::load(&ledger_path).unwrap();
    ledger.trust(&[1; 32], "Sam", NOW).unwrap();
    ledger.save(&ledger_path).unwrap();
    assert_eq!(Ledger::load(&ledger_path).unwrap(), ledger);
    std::fs::write(&ledger_path, "{}").unwrap();
    assert_eq!(Ledger::load(&ledger_path).unwrap_err().code, "ledger");
    std::fs::write(&path, "[]").unwrap();
    assert_eq!(SentList::load(&path).unwrap_err().code, "ledger");
}

#[test]
fn an_answer_and_a_withdrawal_hold_when_their_files_are_taken_away() {
    let world = world();
    let look = |ledger: &Ledger| ledger.inbox(&world.drive, &world.card.id, NOW + 100).unwrap();
    let standing = |ledger: &Ledger, id: &str| look(ledger).items.iter().find(|item| hex(&item.signed.request.id) == id).unwrap().standing;
    let mut ledger = Ledger::default();
    let mut back = world.send(1, CLOSED);
    back.withdraw(&world.drive, &world.sender, &mut OsRng).unwrap();
    assert_eq!(standing(&ledger, &back.id), Standing::Withdrawn);
    // another computer of the same admin answered: its decision counts here, one of another key does not
    let refused = world.send(2, CLOSED);
    world.answer(&refused, &control(), Verdict::Refused { reason: "Not mine to say".to_string() });
    assert_eq!(standing(&ledger, &refused.id), Standing::Open);
    world.answer(&refused, &world.admin, Verdict::Refused { reason: "Old prices".to_string() });
    assert_eq!(standing(&ledger, &refused.id), Standing::Answered);
    let inbox = look(&ledger);
    ledger.settle(&inbox, NOW + 100);
    // whoever may write to the drive takes both files away, and the page is put back
    for (sent, part) in [(&back, Part::Withdrawn), (&refused, Part::Decision)] {
        std::fs::remove_file(world.on_drive(&place::key(&unhex::<16>(&sent.id).unwrap(), part))).unwrap();
    }
    assert_eq!((standing(&ledger, &back.id), standing(&ledger, &refused.id)), (Standing::Answered, Standing::Answered));
    assert_eq!(standing(&Ledger::default(), &back.id), Standing::Replaced, "without the note it would wait again, behind a newer one");
}

#[test]
fn one_computer_of_an_admin_takes_the_requests() {
    let world = world();
    let mut first = Ledger::default();
    let card = |ledger: &Ledger| ledger.is_seated(place::admin(&world.drive, &world.card.id, NOW + 100).unwrap().as_ref());
    assert!(!card(&first), "an empty file takes nothing");
    first.take(&world.card, "/team", false);
    let signed = SignedRequest { request: Request { id: [1; 16], to: String::new(), host: "shop.example.org".to_string(), version: 1, build: [2; 32], file: [0; 32], size: 1, statements: None, name: String::new(), note: String::new(), issued: NOW, until: NOW }, publisher: [1; 32] };
    first.approve(approved(&signed, true));
    assert!(card(&first));
    // the same key on another computer, a minute later
    let (later, text) = Card::sign("Ada Admin", &world.admin, NOW + 60, &mut OsRng).unwrap();
    place::put_admin(&world.drive, &later, &text).unwrap();
    assert!(!card(&first));
    // the first one takes them back: what was said there since is not known here, so nothing follows by itself
    first.take(&later, "/team", true);
    assert!(card(&first) && first.newest().iter().all(|have| !have.later && have.placed));
    place::remove_admin(&world.drive, &world.card.id).unwrap();
    assert!(!card(&first));
}

#[test]
fn the_texts_of_statements_go_along_only_when_they_are_the_ones_of_the_page() {
    let world = world();
    let list = "format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"0a1b\"\nname = \"order\"\nkind = \"read\"\nparams = 0\n";
    let send = |files: &[(&str, &[u8])], version: u64, texts: &str| {
        let page = world.file("page.sdt", &page(&world.sender, version, CLOSED, files));
        let texts = world.file("statements.text.toml", texts.as_bytes());
        let ask = sent::Ask { statements: Some(&texts), ..world.ask(&page, NOW) };
        sent::send(&world.drive, "shared", &world.sender, &ask, PROGRAM, &mut OsRng, &Quiet).map(|sent| world.on_drive(&place::key(&unhex::<16>(&sent.id).unwrap(), Part::Statements)).is_file())
    };
    let own = "[[stmt]]\nhandle = \"0a1b\"\ntemplate = \"SELECT 1\"\n";
    let mut with = small();
    with.push(("_azl/statements.toml", list.as_bytes()));
    assert_eq!(send(&with, 1, own), Ok(true));
    assert_eq!(send(&small(), 2, own), Ok(false), "the page lists no statement, and the texts beside it stay here");
    for other in ["[[stmt]]\nhandle = \"ffff\"\ntemplate = \"SELECT 2\"\n", "x", "a = 1\n"] {
        assert_eq!(send(&with, 3, other).unwrap_err().code, "statements", "{other:?}");
    }
}

#[test]
fn a_page_whose_compressed_copy_is_something_else_is_not_shown() {
    let world = world();
    let open = |copy: &[u8]| {
        let packed = azlin_sdt::pack::gzip_bytes(copy).unwrap();
        let mut files = small();
        files.push(("variants/gzip/index.html", packed.as_slice()));
        let path = world.file("page.sdt", &page(&world.sender, 1, CLOSED, &files));
        review::open_file(&path, None, PROGRAM).map(|_| ()).map_err(|refused| refused.detail)
    };
    assert_eq!(open(b"<h1>Shop</h1>"), Ok(()));
    let why = open(b"<h1>another shop</h1>").unwrap_err();
    assert!(why.contains("sdt-variant-differs"), "{why}");
}

#[test]
fn a_version_that_opens_a_closed_path_does_not_follow_and_the_review_names_it() {
    let world = world();
    let guarded = format!("\n[[limit]]\nmatch = \"/login\"\nper_address = \"5/min\"\n{CLOSED}");
    let mut ledger = Ledger::default();
    world.send(1, &guarded);
    let one = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
    let base = read(&world, &one);
    ledger.close(&one.request, None, NOW);
    ledger.approve(approved(&one, true));
    ledger.trust(&one.publisher, "Sam Sender", NOW).unwrap();
    for (version, more, follows) in [(2, guarded.as_str(), true), (3, CLOSED, false)] {
        world.send(version, more);
        let next = ledger.inbox(&world.drive, &world.card.id, NOW + 10).unwrap().open().next().unwrap().clone();
        let review = Review::of(&next, &read(&world, &next), Some((&base, NOW)));
        assert_eq!((ledger.follows(&review, &[]), review.nothing_new(), review.opened.is_empty()), (follows, follows, follows), "{version}");
        assert!(review.dropped.is_empty(), "a path that is open now is not called something it asks for no longer");
    }
}

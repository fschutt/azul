use azlin_page_approval::{
    admin::{Decision, Verdict},
    ledger::Ledger,
    place::Part,
    testing::control_keys,
};
use azlin_sdt::text::unhex;
use azul_storage::{keyring::MemoryKeyring, testing::TempDir, LocalDrive};

use super::*;

const NOW: u64 = 1_800_000_000;

struct World {
    dir: TempDir,
    owner: MemoryKeyring,
    shared: Shared,
}

fn world() -> World {
    let dir = TempDir::new("azdrive-page-send");
    let root = dir.path().join("team");
    std::fs::create_dir_all(&root).unwrap();
    let site = dir.path().join("home").join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("sdt.toml"), "format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"shop.example.org\"]\nkind = \"static\"\n").unwrap();
    std::fs::write(site.join("index.html"), "<h1>Shop</h1>").unwrap();
    World { shared: Shared { id: "team".to_string(), name: "Team".to_string(), drive: Arc::new(LocalDrive::new(root)) }, owner: MemoryKeyring::new(), dir }
}

impl World {
    fn list(&self) -> PathBuf {
        self.dir.path().join("data").join("drive").join("sent-pages.json")
    }

    fn letter(&self, card: &Card) -> Letter {
        Letter { to: self.shared.clone(), card: card.clone(), source: Source::Folder(self.dir.path().join("home").join("site")), home: self.dir.path().join("azproxy"), name: "Sam Sender".to_string(), note: "New prices".to_string(), days: 7 }
    }

    fn step(&self, work: Work) -> Done {
        run(work, &self.owner)
    }
}

#[test]
fn a_folder_is_packaged_and_sent_and_the_answer_comes_back() {
    let world = world();
    let admin = control_keys();
    let (card, text) = Card::sign("Ada Admin", &admin, NOW, &mut OsRng).unwrap();
    place::put_admin(world.shared.drive.as_ref(), &card, &text).unwrap();
    let Done::Admins { admins, .. } = world.step(Work::Admins { drives: vec![world.shared.clone()], file: world.list(), now: NOW }) else { panic!() };
    assert_eq!(admins, [AdminAt { drive: "team".to_string(), drive_name: "Team".to_string(), card: card.clone(), met: Met::Never }]);
    let Done::Sent(result) = world.step(Work::Send { letter: Box::new(world.letter(&card)), file: world.list(), now: NOW }) else { panic!() };
    let (sent, list) = result.unwrap();
    assert_eq!((sent.host.as_str(), sent.version, list.name.as_str(), list.code.len()), ("shop.example.org", 1, "Sam Sender", 23));
    assert!(world.dir.path().join("home").join("site.sdt").is_file(), "the page lies next to the folder");
    let inbox = Ledger::default().inbox(world.shared.drive.as_ref(), &card.id, NOW + 1).unwrap();
    let signed = inbox.open().next().unwrap();
    assert_eq!(code_of(&signed.publisher), list.code);
    // the admin answers, and the next look says so
    let id = unhex::<16>(&sent.id).unwrap();
    let decision = Decision { id, build: signed.request.build, verdict: Verdict::Refused { reason: "Old logo".to_string() }, by: "Ada Admin".to_string(), at: NOW + 5 };
    place::put_text(world.shared.drive.as_ref(), &id, Part::Decision, &decision.sign(&admin, &mut OsRng).unwrap()).unwrap();
    let Done::Looked(result) = world.step(Work::Look { drives: vec![world.shared.clone()], file: world.list(), now: NOW + 10 }) else { panic!() };
    assert_eq!(result.unwrap().list[0].state, State::Refused { by: "Ada Admin".to_string(), at: NOW + 5, reason: "Old logo".to_string() });
}

/// A member put a card "Ada Admin" of a key of their own beside the real one, and the form took the first of the two.
#[test]
fn a_page_goes_to_a_new_key_only_when_its_code_was_compared() {
    let world = world();
    let (card, text) = Card::sign("Ada Admin", &control_keys(), NOW, &mut OsRng).unwrap();
    place::put_admin(world.shared.drive.as_ref(), &card, &text).unwrap();
    let admins = || {
        let Done::Admins { admins, .. } = world.step(Work::Admins { drives: vec![world.shared.clone()], file: world.list(), now: NOW }) else { panic!() };
        admins
    };
    let mut form = Form { name: "Sam Sender".to_string(), ..Form::default() };
    assert_eq!(form.lacks(&admins()[0]), Some("azdrive-send-err-code"));
    form.compared = true;
    assert_eq!(form.lacks(&admins()[0]), None);

    let Done::Sent(result) = world.step(Work::Send { letter: Box::new(world.letter(&card)), file: world.list(), now: NOW }) else { panic!() };
    result.unwrap();
    let member = control_keys();
    let (other, text) = Card::sign("Ada Admin", &member, NOW, &mut OsRng).unwrap();
    place::put_admin(world.shared.drive.as_ref(), &other, &text).unwrap();
    let there = admins();
    assert_eq!(there.iter().map(|at| (at.card.id.as_str(), at.met)).collect::<Vec<_>>(), [(card.id.as_str(), Met::Before), (other.id.as_str(), Met::Never)]);
    form.compared = false;
    assert_eq!((form.lacks(&there[0]), form.lacks(&there[1])), (None, Some("azdrive-send-err-code")));
}

#[test]
fn a_page_is_taken_back_and_one_of_another_key_is_not_sent() {
    let world = world();
    let (card, _) = Card::sign("Ada Admin", &control_keys(), NOW, &mut OsRng).unwrap();
    let Done::Sent(result) = world.step(Work::Send { letter: Box::new(world.letter(&card)), file: world.list(), now: NOW }) else { panic!() };
    let (sent, _) = result.unwrap();
    let Done::Withdrawn(result) = world.step(Work::Withdraw { id: sent.id, drives: vec![world.shared.clone()], home: world.dir.path().join("azproxy"), file: world.list() }) else { panic!() };
    assert_eq!(result.unwrap().list[0].state, State::Withdrawn);
    // another computer has another key
    let other = MemoryKeyring::new();
    let letter = Letter { source: Source::File(world.dir.path().join("home").join("site.sdt")), ..world.letter(&card) };
    let Done::Sent(result) = run(Work::Send { letter: Box::new(letter), file: world.list(), now: NOW }, &other) else { panic!() };
    assert!(format!("{:?}", result.unwrap_err()).contains("azdrive-send-err-other-key"));
}

#[test]
fn a_page_is_known_by_its_name_and_the_statements_lie_beside_it() {
    assert!(is_page("Shop.sdt") && is_page("a.SDT") && !is_page(".sdt") && !is_page("shop.zip"));
    let dir = TempDir::new("azdrive-page-send");
    let build = dir.path().join("build");
    std::fs::create_dir_all(&build).unwrap();
    assert_eq!(Source::Folder(build.clone()).statements(), None);
    std::fs::create_dir_all(dir.path().join("relay")).unwrap();
    std::fs::write(dir.path().join("relay").join(STATEMENTS_FILE), "x").unwrap();
    assert_eq!(Source::Folder(build.clone()).statements(), Some(dir.path().join("relay").join(STATEMENTS_FILE)));
    // the ones beside the file of the site come first
    std::fs::write(build.join(STATEMENTS_FILE), "x").unwrap();
    assert_eq!(Source::Folder(build.clone()).statements(), Some(build.join(STATEMENTS_FILE)));
}

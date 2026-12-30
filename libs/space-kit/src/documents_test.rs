//! Members, links and strangers at one document. What a changed program would do is done with the parts of this module.

use azul_storage::testing::TempDir;

use super::*;
use crate::{desk::PIECE_MAX, tests::Computer, Answer, Desk, FarFolder, Question, Role, Service, WhichKey};

struct World {
    root: TempDir,
    anna: Service,
    ben: Service,
    computers: Vec<Computer>,
}

fn world(ben: Role) -> World {
    let root = TempDir::new("space-kit-documents");
    let (a, b) = (Computer::new(root.path(), "Anna"), Computer::new(root.path(), "Ben"));
    let anna = a.connect().unwrap();
    let space = anna.space("team", true).unwrap();
    let code = anna.invite_member("Ben").unwrap();
    let ben_service = b.join(&code).unwrap();
    space.grant("Ben", ben).unwrap();
    World { root, anna, ben: ben_service, computers: vec![a, b] }
}

impl World {
    fn doc(&self, who: &Service) -> Document {
        who.space("team", false).unwrap().document("letter").unwrap()
    }

    fn drive(&self) -> Arc<dyn Drive> {
        Arc::new(crate::ServiceFolder::new(self.root.path()))
    }

    fn guest(&self, link: &DocumentLink, n: u8) -> Document {
        Document::open_link(self.drive(), &link.secret, [n; 16]).unwrap()
    }
}

fn texts(doc: &mut Document) -> Vec<Option<String>> {
    doc.refresh().unwrap();
    let lines = doc.read(1, 100).unwrap();
    lines.into_iter().map(|l| l.said.map(|s| String::from_utf8(s.text).unwrap())).collect()
}

/// A line as somebody writes it whose program asks nobody.
fn force(doc: &mut Document, text: &str) -> u64 {
    let mut number = 1;
    while doc.hash_of_line(number).unwrap().is_some() {
        number += 1;
    }
    let prev = doc.hash_of_line(number - 1).unwrap().unwrap();
    let bytes = doc.line_file(number, prev, text.as_bytes()).unwrap();
    assert!(create(doc.drive.as_ref(), &doc.line_at(number), &bytes).unwrap());
    number
}

#[test]
fn members_and_a_guest_with_an_edit_link_write_one_log() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    assert_eq!(anna.id(), ben.id());
    assert_eq!(anna.add(0, b"one").unwrap(), 1);
    assert_eq!(ben.add(0, b"two").unwrap(), 2);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let mut guest = w.guest(&link, 7);
    assert_eq!(guest.add(0, b"three").unwrap(), 3);
    let all = vec![Some("one".to_string()), Some("two".into()), Some("three".into())];
    for doc in [&mut anna, &mut ben, &mut guest] {
        assert_eq!(texts(doc), all);
    }
    let said: Vec<Said> = anna.read(1, 9).unwrap().into_iter().filter_map(|l| l.said).collect();
    assert!(matches!(said[2].by, Writer::Link { guest, .. } if guest == [7; 16]), "a guest is a guest");
    assert_eq!((said[2].right, said[0].right), (Right::Edit, Right::Manage));
    assert_ne!(said[0].person, said[1].person);
    assert_eq!(anna.name_of(&said[1].by).as_deref(), Some("Ben"));
    assert_eq!(anna.name_of(&said[2].by), None);
    // Reading from the middle comes to the same answer as reading from the start.
    assert_eq!(w.guest(&link, 8).read(3, 5).unwrap(), anna.read(3, 5).unwrap());
}

#[test]
fn a_reader_and_a_read_link_write_nothing_whatever_their_program_does() {
    let w = world(Role::Viewer);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Read, 0).unwrap();
    let mut guest = w.guest(&link, 1);
    assert!(ben.add(0, b"no").is_err() && guest.add(0, b"no").is_err());
    ben.refresh().unwrap();
    force(&mut ben, "forced by a viewer");
    force(&mut guest, "forced by a read link");
    let want = vec![Some("one".to_string()), None, None];
    assert_eq!((texts(&mut anna), texts(&mut ben), texts(&mut guest)), (want.clone(), want.clone(), want));
    assert_eq!(anna.add(0, b"two").unwrap(), 4, "the log goes on behind them");
    assert!(anna.make_link(Right::Manage, 0).is_err());
    assert!(guest.make_link(Right::Read, 0).is_err() && guest.stop_link(&link.id).is_err(), "a guest gives nobody a right");
}

#[test]
fn a_comment_link_is_said_to_be_one() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Comment, 0).unwrap();
    let mut guest = w.guest(&link, 1);
    guest.add(0, b"a comment").unwrap();
    let said = anna.read(1, 9).unwrap().remove(0).said.unwrap();
    assert_eq!(said.right, Right::Comment, "whoever merges the lines lets comments in and nothing else");
}

#[test]
fn a_stopped_link_writes_nothing_reads_nothing_new_and_a_replayed_state_does_not_help() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let mut guest = w.guest(&link, 1);
    guest.add(0, b"one").unwrap();
    let before = anna.frame_keys().newest();
    anna.stop_link(&link.id).unwrap();
    assert_ne!(anna.frame_keys().newest(), before, "a new key for all that comes after");
    // The guest's program knows the entry that ended the link, and works out what it can from the key of before.
    guest.names = guest.chain.keys_of_document(&hex(&guest.folder));
    assert_eq!(guest.newest_key(), before, "it has read nothing since");
    unless_waiting(guest.refresh().map(drop)).unwrap();
    assert_eq!(guest.newest_key(), None, "and what it reads leads to no key");
    anna.add(0, b"two").unwrap();
    assert!(guest.add(0, b"no").is_err());
    assert!(Document::open_link(w.drive(), &link.secret, [1; 16]).is_err());
    // A program that goes on with what it knew: it opens nothing of the new line, and names the state of before.
    let mut old = w.doc(&w.ben);
    let lines = old.read(1, 9).unwrap();
    assert_eq!(lines.iter().filter(|l| l.said.is_some()).count(), 2);
    let state = guest.state();
    assert!(guest.right_of(&guest.writer(), state).is_none(), "the list says it is over");
    assert!(anna.links().is_empty());
}

/// Anna's phone, with a link of each right that was made on it, and a guest at each.
fn links_made_on_a_phone(w: &World) -> (Service, Vec<DocumentLink>, Vec<Document>) {
    let phone = Computer::new(w.root.path(), "Annas phone").join(&w.anna.invite_device().unwrap()).unwrap();
    let mut there = w.doc(&phone);
    there.add(0, b"one").unwrap();
    let links: Vec<DocumentLink> = [Right::Read, Right::Comment, Right::Edit].map(|right| there.make_link(right, 0).unwrap()).into();
    let guests = links.iter().zip(1..).map(|(link, n)| w.guest(link, n)).collect();
    (phone, links, guests)
}

/// Whoever has a stolen phone made links on it before it was removed. No list shows on which device a link was made.
#[test]
fn the_links_that_were_made_on_a_stolen_phone_open_nothing_when_it_is_removed() {
    let w = world(Role::Editor);
    let (phone, links, mut guests) = links_made_on_a_phone(&w);
    guests[2].add(0, b"two").unwrap();
    w.anna.remove_device(&hex(phone.inner.device_id().as_bytes()), true).unwrap();
    let mut anna = w.doc(&w.anna);
    assert!(anna.links().is_empty());
    anna.add(0, b"three").unwrap();
    for (link, guest) in links.iter().zip(&mut guests) {
        assert!(matches!(Document::open_link(w.drive(), &link.secret, [9; 16]), Err(DriveError::Denied { .. })));
        assert!(guest.add(0, b"no").is_err());
        let newest = anna.newest_key().unwrap();
        assert!(!guest.keys.contains_key(&newest), "no key for it from now on");
    }
    // What was written while the phone was one of Anna's stays.
    assert_eq!(texts(&mut anna), [Some("one".to_string()), Some("two".into()), Some("three".into())]);
}

#[test]
fn the_links_to_a_document_go_on_when_the_phone_is_replaced() {
    let w = world(Role::Editor);
    let (phone, links, mut guests) = links_made_on_a_phone(&w);
    guests[2].add(0, b"two").unwrap();
    w.anna.remove_device(&hex(phone.inner.device_id().as_bytes()), false).unwrap();
    let mut anna = w.doc(&w.anna);
    assert_eq!(anna.links().len(), 3);
    anna.add(0, b"three").unwrap();
    assert_eq!(guests[2].add(0, b"four").unwrap(), 4);
    let all = ["one", "two", "three", "four"].map(|text| Some(text.to_string()));
    assert_eq!(texts(&mut anna), all);
    for (link, n) in links.iter().zip(5..) {
        assert_eq!(texts(&mut w.guest(link, n)), all);
    }
    // Another member does not answer for a link of hers, and nobody does for one that has ended.
    let (ben, mine) = (w.ben.space("team", false).unwrap(), w.anna.inner.device_id());
    assert!(ben.with_chain(|chain, people| Ok(chain.links_to_take_over(people, &mine, &w.ben.inner.device_id()))).unwrap().is_empty());
    let again = anna.chain.doors.get(&links[0].id).map(|door| ChainOp::Link {
        link: links[0].id.clone(),
        doc: door.doc.clone(),
        keys: door.keys.clone(),
        right: door.right.clone(),
        until: door.until,
    });
    assert!(w.doc(&w.ben).append(&again.unwrap()).is_err());
}

#[test]
fn a_state_that_never_was_and_bytes_that_are_no_line_are_passed_over() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    ben.refresh().unwrap();
    let real = ben.line_at(2);
    w.drive().put(&real, b"rubbish").unwrap();
    w.drive().put(&ben.line_at(3), &vec![0; LINE_FILE_MAX as usize + 1]).unwrap();
    // The state of tomorrow, with a hash somebody made up.
    let prev = ben.hash_of_line(3).unwrap().unwrap();
    let state = State { people: ben.people.next, chain: ben.chain.next + 5 };
    let body = LineBody {
        v: FORMAT,
        space: hex(ben.space.as_bytes()),
        doc: hex(&ben.folder),
        number: 4,
        prev: hex(prev.as_bytes()),
        at: 0,
        by: ben.writer(),
        state,
        ends: hex(&[7; 32]),
        key: ben.name_at(ben.chain.next).unwrap(),
        text: String::new(),
    };
    w.drive().put(&ben.line_at(4), &signed(ben.me.keys(), LINE_DOMAIN, &body).unwrap()).unwrap();
    assert_eq!(texts(&mut anna), vec![Some("one".to_string()), None, None, None]);
    assert_eq!(ben.add(1, b"two").unwrap(), 5);
    assert_eq!(texts(&mut anna)[4], Some("two".to_string()));
    let _ = &w.computers;
}

#[test]
fn a_proof_is_for_one_connection_and_one_document() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let (me, you, third) = ([1; 32], [2; 32], [3; 32]);
    let proof = Document::prove_link(&link.secret, [5; 16], &me, &you).unwrap();
    let (by, person, right) = anna.check_proof(&proof, &me, &you).unwrap();
    assert_eq!((by, right), (Writer::Link { link: id16("", &link.id).unwrap(), guest: [5; 16] }, Right::Edit));
    assert_eq!(w.guest(&link, 5).person(), person);
    assert!(anna.check_proof(&proof, &third, &you).is_none(), "said by another device");
    assert!(anna.check_proof(&proof, &me, &third).is_none(), "said to another device");
    let mut wrong = link.secret.to_string();
    wrong.replace_range(191.., if wrong.ends_with('0') { "1" } else { "0" });
    let forged = Document::prove_link(&wrong, [5; 16], &me, &you).unwrap();
    assert!(anna.check_proof(&forged, &me, &you).is_none(), "another secret");
    anna.stop_link(&link.id).unwrap();
    assert!(anna.check_proof(&proof, &me, &you).is_none(), "a link that is over");
}

#[test]
fn a_word_is_read_by_those_who_have_the_key_and_ends_by_itself() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    ben.refresh().unwrap();
    ben.say_here(&[2; 32], "ben's place", 60).unwrap();
    anna.say_here(&[1; 32], "anna's place", 60).unwrap();
    let here = anna.here(&[1; 32]).unwrap();
    assert_eq!(here.iter().map(|h| h.word.as_str()).collect::<Vec<_>>(), ["ben's place"]);
    ben.say_gone(&[2; 32]).unwrap();
    assert!(anna.here(&[1; 32]).unwrap().is_empty());
}

fn far(desk: Desk, link: &DocumentLink, device: [u8; 32], guest: [u8; 16]) -> (Arc<std::sync::Mutex<Desk>>, Arc<FarFolder>) {
    let desk = Arc::new(std::sync::Mutex::new(desk));
    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest };
    let there = Arc::clone(&desk);
    let ask = move |q: &Question, from: u64| {
        let (q, from) = Question::decode(&q.encode(from)).expect("a question comes back as it was");
        let answer = there.lock().unwrap().answer(&by, &device, &q, from, now() * 1000);
        Ok(Answer::decode(&answer.encode()).expect("an answer, too"))
    };
    (desk, Arc::new(FarFolder::of_link(&link.secret, Arc::new(ask)).unwrap()))
}

#[test]
fn a_guest_opens_reads_and_writes_through_the_desk_and_gets_nothing_else() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let name = format!("{:012}-3-{}", 1, "ab".repeat(32));
    let snapshot: Vec<u8> = (0..PIECE_MAX * 2 + 5).map(|i| i as u8).collect();
    anna.put_snapshot(&name, &snapshot).unwrap();
    let secret = w.root.path().join("secret");
    std::fs::write(&secret, "nothing for guests").unwrap();
    let (desk, drive) = far(Desk::new(w.doc(&w.anna)), &link, [9; 32], [3; 16]);
    let mut guest = Document::open_far(Arc::clone(&drive), &link.secret, [3; 16]).unwrap();
    assert_eq!(guest.add(0, b"two").unwrap(), 2);
    assert_eq!(texts(&mut guest), texts(&mut anna));
    assert_eq!(guest.snapshots().unwrap(), [name.clone()]);
    assert_eq!(guest.snapshot(&name).unwrap(), Some(snapshot));
    guest.say_here(&[9; 32], "guest's place", 60).unwrap();
    assert_eq!(anna.here(&[1; 32]).unwrap().len(), 1);

    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [3; 16] };
    let ask = |q: &Question| desk.lock().unwrap().answer(&by, &[9; 32], q, 0, now() * 1000);
    assert_eq!(ask(&Question::Snapshot("../../../people/000000000000.json".into())), Answer::Refused);
    let mut bad = Question::Snapshots.encode(0);
    bad[0] = 7;
    bad.extend_from_slice(b"../../secret");
    assert_eq!(Question::decode(&bad), None, "a name that is none is no question");
    assert!(drive.get("secret").is_err() && drive.get("s/x/../secret").is_err());
    assert!(drive.put("people/000000000009.json", b"x").is_err() && drive.delete("people/000000000000.json").is_err());
    #[cfg(unix)]
    {
        // Somebody put links into the folder: to a file outside, and to a folder.
        let at = |name: &str| w.root.path().join(anna.at(name));
        std::os::unix::fs::symlink(&secret, at("l/000000000009.rec")).unwrap();
        std::os::unix::fs::symlink(&secret, at(&format!("h/{}", "ab".repeat(16)))).unwrap();
        assert_eq!(ask(&Question::Line(9)), Answer::Nothing);
        assert_eq!(ask(&Question::Note([0xab; 16])), Answer::Nothing);
    }
    // The key by its number, as the document asks for it, and the newest one, as the program asks before it knows the number.
    let by_number = |id| ask(&Question::Key(WhichKey::Number(id)));
    assert_eq!(by_number(guest.newest_key().unwrap()), ask(&Question::Key(WhichKey::Newest)));
    assert!(matches!(by_number(guest.newest_key().unwrap()), Answer::Piece { total, .. } if total > 0));
    assert_eq!(by_number([9; 16]), Answer::Nothing);
    // Only the next line, only a whole one, only one's own.
    let line = std::fs::read(w.root.path().join(anna.line_at(2))).unwrap();
    assert_eq!(ask(&Question::AddLine(2, line.clone())), Answer::Done, "the answer to it was lost");
    assert_eq!(ask(&Question::AddLine(1, line.clone())), Answer::Taken);
    assert_eq!(ask(&Question::AddLine(3, line)), Answer::Refused);
    assert_eq!(ask(&Question::AddLine(5, b"rubbish".to_vec())), Answer::Refused);
    let prev = anna.hash_of_line(2).unwrap().unwrap();
    let annas = anna.line_file(3, prev, b"in anna's name").unwrap();
    assert_eq!(ask(&Question::AddLine(3, annas)), Answer::Refused, "somebody else's");
    // A flood is told to wait, and the desk goes on for others.
    let floods = (0..3_000).filter(|_| ask(&Question::People(0)) == Answer::Later).count();
    assert!(floods > 500, "{floods}");
    let other = desk.lock().unwrap().answer(&by, &[8; 32], &Question::People(0), 0, now() * 1000);
    assert!(matches!(other, Answer::Piece { .. }));
    // The link is stopped: not one more answer.
    anna.stop_link(&link.id).unwrap();
    desk.lock().unwrap().document().refresh().unwrap();
    let after = desk.lock().unwrap().answer(&by, &[7; 32], &Question::People(0), 0, now() * 1000);
    assert_eq!(after, Answer::Refused);
}

/// Somebody has a link and makes a new device key for each question, so no device ever asks too much. All of them together do.
#[test]
fn new_device_keys_give_a_guest_no_more_than_the_link_has() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let links = [anna.make_link(Right::Edit, 0).unwrap(), anna.make_link(Right::Edit, 0).unwrap()];
    let mut desk = Desk::new(w.doc(&w.anna));
    let at = now() * 1000;
    let mut say = |link: &DocumentLink, device: u8| {
        let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [device; 16] };
        desk.answer(&by, &[device; 32], &Question::SayHere(b"here".to_vec()), 0, at)
    };
    // One device may say it five times at once, and one link as often as sixteen devices.
    let answers: Vec<Answer> = (0..90).map(|device| say(&links[0], device)).collect();
    assert_eq!(answers.iter().filter(|a| **a == Answer::Done).count(), 80);
    assert_eq!(answers.last(), Some(&Answer::Later));
    assert_eq!(say(&links[1], 200), Answer::Done, "another link has its own");
}

/// The space "team" gets a new key: a code for a second device of Anna ends unused.
fn new_space_key(w: &World) {
    w.anna.invite_device().unwrap();
    w.anna.withdraw(&w.anna.invitations().unwrap()[0].id).unwrap();
}

/// The files of the spaces with `part` in their names.
fn below(w: &World, part: &str) -> Vec<String> {
    let all = azul_storage::ops::list_all(w.drive().as_ref(), "s/").unwrap();
    all.into_iter().map(|object| object.key).filter(|key| key.contains(part)).collect()
}

/// Takes the file with the older keys from the drive. Answers its name and what is in it.
fn take_older_keys(w: &World) -> (String, Vec<u8>) {
    let boxes = below(w, "/o/");
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    let bytes = w.drive().get(&boxes[0]).unwrap();
    w.drive().delete(&boxes[0]).unwrap();
    (boxes[0].clone(), bytes)
}

#[test]
fn a_new_key_after_somebody_went_opens_for_those_who_were_there_all_the_time() {
    let w = world(Role::Editor);
    let space = w.anna.space("team", false).unwrap();
    let third = Computer::new(w.root.path(), "Cleo");
    let cleo = third.join(&w.anna.invite_member("Cleo").unwrap()).unwrap();
    space.grant("Cleo", Role::Editor).unwrap();
    let (mut anna, mut ben, mut cleos) = (w.doc(&w.anna), w.doc(&w.ben), w.doc(&cleo));
    for (n, doc) in [&mut anna, &mut ben, &mut cleos].into_iter().enumerate() {
        doc.add(0, format!("{n}").as_bytes()).unwrap();
    }
    let before = anna.newest_key();
    space.revoke("Cleo").unwrap();
    ben.refresh().unwrap();
    assert!(ben.newest_key().is_some() && ben.newest_key() != before);
    anna.refresh().unwrap();
    assert_eq!(anna.newest_key(), ben.newest_key(), "each computer works it out by itself");
    assert_eq!(anna.add(0, b"after").unwrap(), 4);
    assert!(cleos.add(0, b"no").is_err() && cleos.my_right().is_none());
    assert_eq!(texts(&mut ben)[3].as_deref(), Some("after"));
}

/// Anna has typed "one" into "letter", and the space has got a new key. The file with the older keys is not there yet when she opens "letter" on her
/// other computer. She finds the same "letter", because the entry of the key change says where it lies. "one" is under the first key, which is in the file that is
/// on its way. She is told so, and nothing is written before it. When the file is there she reads "one" and types "two" behind it.
#[test]
fn a_document_waits_for_the_older_keys_and_goes_on_when_they_are_there() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    new_space_key(&w);
    let (at, late) = take_older_keys(&w);
    let space = w.computers[0].connect().unwrap().space("team", false).unwrap();
    let mut again = space.document("letter").unwrap();
    assert_eq!(again.id(), anna.id());
    for why in [again.read(1, 9).map(drop).unwrap_err(), again.add(0, b"two").map(drop).unwrap_err()] {
        assert!(matches!(&why, DriveError::NotArrived { key, .. } if at.ends_with(&format!("/{key}"))), "{why}");
    }
    assert!(!w.drive().head(&anna.line_at(2)).is_ok());
    w.drive().put(&at, &late).unwrap();
    assert_eq!(texts(&mut again), [Some("one".to_string())]);
    assert_eq!(again.add(1, b"two").unwrap(), 2);
    let folder = anna.at("");
    assert!(below(&w, "/d/").iter().all(|key| key.starts_with(&folder)), "there is one folder, {folder}");
    assert_eq!(texts(&mut w.doc(&w.ben)), [Some("one".to_string()), Some("two".to_string())]);
}

/// A drive where the connection breaks once, at a file whose name ends with `at`.
struct Breaks {
    below: Arc<dyn Drive>,
    at: std::sync::Mutex<Option<&'static str>>,
}

impl azul_storage::DriveDelegate for Breaks {
    fn below(&self) -> &dyn Drive {
        self.below.as_ref()
    }
    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>> {
        if self.at.lock().unwrap().take_if(|at| key.ends_with(*at)).is_some() {
            return Err(DriveError::Transport("the line dropped".into()));
        }
        self.below().get_limited(key, limit)
    }
}

azul_storage::delegate_drive!(Breaks);

/// "letter" has two keys, since Anna stopped a link. A guest with another link opens it, and the connection breaks at the file with the keys. With the next
/// look the guest has both keys, and reads the line of each.
#[test]
fn a_guest_has_every_key_after_the_connection_broke() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    anna.stop_link(&link.id).unwrap();
    anna.add(1, b"two").unwrap();
    let link = anna.make_link(Right::Read, 0).unwrap();
    let mut guest = w.guest(&link, 1);
    guest.keys.clear();
    guest.drive = Arc::new(Breaks { below: Arc::clone(&guest.drive), at: std::sync::Mutex::new(Some(".json")) });
    assert!(matches!(guest.read_guests_file(), Err(DriveError::Transport(_))));
    assert_eq!(texts(&mut guest), [Some("one".to_string()), Some("two".to_string())]);
    assert_eq!(guest.keys.len(), 2);
}

/// The files of "letter" with a key for guests.
fn files_for_guests(w: &World) -> Vec<String> {
    below(w, "/d/").into_iter().filter(|key| key.contains("/k/") && key.ends_with(".json")).collect()
}

/// Anna and Ben both see that the last link was stopped, and that another one stands. Each computer makes the file with the new key for the guest, without
/// asking the other one. It is one file with one key.
#[test]
fn two_devices_make_the_same_file_for_guests() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    let (stopped, link) = (anna.make_link(Right::Edit, 0).unwrap(), anna.make_link(Right::Read, 0).unwrap());
    ben.refresh().unwrap();
    let before = files_for_guests(&w);
    // Ben has read that it is over, and has made his file before he saw the one of Anna.
    anna.append(&ChainOp::LinkEnd { link: stopped.id.clone(), boxes: BTreeMap::new() }).unwrap();
    for doc in [&mut ben, &mut anna] {
        doc.read_lists().unwrap();
        doc.read_keys().unwrap();
    }
    assert!(anna.newest_key().is_some() && anna.newest_key() == ben.newest_key());
    let (name, key) = ben.newest().map(|(name, key)| (name, key.clone())).unwrap();
    ben.put_guests_file((name, &key), &BTreeMap::new(), &BTreeSet::from([link.id.clone()])).unwrap();
    // Anna's computer finds a file that lacks the older key, and completes it.
    anna.hand_out().unwrap();
    assert_eq!(files_for_guests(&w).len(), before.len() + 1);
    let guest = w.guest(&link, 1);
    assert_eq!((guest.newest_key(), guest.keys.len()), (anna.newest_key(), 2));
}

/// Ben's program puts a false key into the file for guests, and so does somebody who may only read. The guest then reads nothing, or is told to wait. Anna's
/// computer puts the right file there, and the guest reads all lines, also in the document that was open all the time.
#[test]
fn a_false_file_for_guests_is_replaced_by_the_right_one() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    let name = ben.name_at(ben.chain.next).unwrap();
    let false_key = DocKey { bytes: Zeroizing::new([7; 32]) };
    ben.put_guests_file((name, &false_key), &BTreeMap::new(), &BTreeSet::from([link.id.clone()])).unwrap();
    let mut guest = w.guest(&link, 1);
    assert_eq!((texts(&mut guest), guest.histories()), (vec![None], 0));
    assert_eq!(texts(&mut w.doc(&w.anna)), [Some("one".to_string())], "opening it fixes the file");
    // The next look for the key is due after a minute.
    guest.searched = None;
    guest.refresh().unwrap();
    assert_eq!(guest.histories(), 1, "the lines are to be read again");
    assert_eq!(texts(&mut guest), [Some("one".to_string())]);
    assert_eq!(guest.add(1, b"two").unwrap(), 2);
    assert_eq!(texts(&mut anna), [Some("one".to_string()), Some("two".to_string())]);
    // A file that nobody signed who may write here is none.
    w.anna.space("team", false).unwrap().grant("Ben", Role::Viewer).unwrap();
    ben.refresh().unwrap();
    ben.put_guests_file((name, &false_key), &BTreeMap::new(), &BTreeSet::from([link.id.clone()])).unwrap();
    assert!(matches!(Document::open_link(w.drive(), &link.secret, [2; 16]), Err(DriveError::NotArrived { .. })));
    let _ = w.doc(&w.anna);
    assert_eq!(texts(&mut w.guest(&link, 2)).len(), 2);
}

#[test]
fn a_link_that_was_made_while_the_key_changed_gets_the_new_one() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    let stopped = anna.make_link(Right::Edit, 0).unwrap();
    let link = anna.make_link(Right::Read, 0).unwrap();
    ben.refresh().unwrap();
    anna.stop_link(&stopped.id).unwrap();
    // Nobody has sealed the new key for the other link.
    for key in below(&w, "/d/").into_iter().filter(|key| key.contains(&format!("/k/{}", hex(&anna.newest_key().unwrap())))) {
        w.drive().delete(&key).unwrap();
    }
    assert!(matches!(Document::open_link(w.drive(), &link.secret, [1; 16]), Err(DriveError::NotArrived { .. })));
    ben.refresh().unwrap();
    assert!(Document::open_link(w.drive(), &link.secret, [1; 16]).is_ok());
}

/// Cleo was put out. She still has the key of the space of before, and reads every list. The key of what is written after that does not follow from it.
#[test]
fn whoever_was_put_out_cannot_work_the_new_key_out() {
    let w = world(Role::Editor);
    let space = w.anna.space("team", false).unwrap();
    let pc = Computer::new(w.root.path(), "Cleo");
    let cleo = pc.join(&w.anna.invite_member("Cleo").unwrap()).unwrap();
    space.grant("Cleo", Role::Editor).unwrap();
    let (mut anna, mut cleos) = (w.doc(&w.anna), w.doc(&cleo));
    anna.add(0, b"one").unwrap();
    assert_eq!(texts(&mut cleos), [Some("one".to_string())]);
    space.revoke("Cleo").unwrap();
    // (An open document asks for the lists again after a few seconds. Here it does so now.)
    anna.refresh().unwrap();
    anna.add(1, b"two").unwrap();
    // Her program goes on with everything it has: the lists as they are now, and each key that follows from the one she had.
    assert!(cleos.refresh().is_err());
    let name = cleos.name_at(cleos.chain.next).unwrap();
    assert_eq!(anna.name_at(anna.chain.next), Some(name), "she knows what it is called");
    assert!(!cleos.work_out(&name));
    let real = anna.newest().unwrap().1.bytes.clone();
    let Me::Member(_, SpaceKeys { all, .. }) = &cleos.me else { panic!("she is a member") };
    assert!(all.values().all(|under| DocKey::work_out(under, &cleos.space, &cleos.folder, &name).bytes != real));
    let read = cleos.read(1, 9).unwrap();
    assert_eq!(read.iter().filter(|line| line.said.is_some()).count(), 1, "what she had read stays read");
}

/// Dora joins after two changes of the key, and reads what was written before each of them, as every member does.
#[test]
fn whoever_joins_later_reads_the_lines_of_before() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    new_space_key(&w);
    anna.add(1, b"two").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    anna.stop_link(&link.id).unwrap();
    anna.add(2, b"three").unwrap();
    let pc = Computer::new(w.root.path(), "Dora");
    let dora = pc.join(&w.anna.invite_member("Dora").unwrap()).unwrap();
    w.anna.space("team", false).unwrap().grant("Dora", Role::Viewer).unwrap();
    let want = ["one", "two", "three"].map(|text| Some(text.to_string()));
    assert_eq!(texts(&mut w.doc(&dora)), want);
    let link = anna.make_link(Right::Read, 0).unwrap();
    assert_eq!(texts(&mut w.guest(&link, 1)), want, "a guest, too");
}

#[test]
fn a_line_that_names_what_will_be_there_tomorrow_says_nothing_to_anybody() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    // Ben's program prepares the next entry of the list on a copy, and signs a line that names it.
    let copy = TempDir::new("space-kit-copy");
    crate::tests::copy_tree(w.root.path(), copy.path());
    let mut tomorrow = w.doc(&w.ben);
    tomorrow.drive = Arc::new(crate::ServiceFolder::new(copy.path()));
    tomorrow.append(&ChainOp::LinkEnd { link: link.id.clone(), boxes: BTreeMap::new() }).unwrap();
    // The end of the link gives the document another key, and he works it out.
    tomorrow.read_keys().unwrap();
    let prev = ben.hash_of_line(1).unwrap().unwrap();
    let line = tomorrow.line_file(2, prev, b"from tomorrow").unwrap();
    w.drive().put(&ben.line_at(2), &line).unwrap();
    // A guest cannot say what it is, so the log ends before it; and nobody passes it over by themselves.
    let mut guest = w.guest(&link, 1);
    assert_eq!(guest.read(1, 9).unwrap().len(), 1);
    assert!(guest.is_cut_short() && guest.read(2, 9).is_err() && guest.add(1, b"no").is_err());
    // A member's device takes the place of the entry: from now on it never was.
    assert_eq!(texts(&mut anna), vec![Some("one".to_string()), None]);
    assert_eq!(anna.add(0, b"two").unwrap(), 3);
    let want = vec![Some("one".to_string()), None, Some("two".into())];
    assert_eq!((texts(&mut guest), texts(&mut w.doc(&w.ben))), (want.clone(), want.clone()));
    // A line under another key than the list says for its state: whoever was put out could have that key.
    let prev = ben.hash_of_line(3).unwrap().unwrap();
    ben.refresh().unwrap();
    let (listed, other) = (ben.name_at(ben.chain.next).unwrap(), KeyName { space_key: ben.names[0].1.space_key, ended: [9; 48] });
    assert!(ben.work_out(&other));
    ben.names.push((ben.chain.next, other));
    let line = ben.line_file(4, prev, b"under another key").unwrap();
    w.drive().put(&ben.line_at(4), &line).unwrap();
    assert_eq!((texts(&mut anna)[3].clone(), texts(&mut w.doc(&w.ben))[3].clone()), (None, None));
    assert_eq!(anna.name_at(anna.chain.next), Some(listed));
    assert!(anna.lacks.is_empty(), "nobody looks for it");
}

/// Ben may write, and his program signs a line under a key that it made up. If the others went on under that key, the document would be shut for everybody.
/// They pass his line over and write under the key that follows from the one of the space.
#[test]
fn a_key_that_opens_for_nobody_shuts_nobody_out() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    let real = ben.newest_key();
    let made_up = KeyName { space_key: [7; 32], ended: [0; 48] };
    let id = ben.id_of(&made_up);
    ben.keys.insert(id, (made_up, DocKey { bytes: Zeroizing::new([7; 32]) }));
    ben.names.push((ben.chain.next, made_up));
    assert_eq!(force(&mut ben, "under a key of nobody"), 2);
    assert_eq!(anna.add(1, b"two").unwrap(), 3);
    assert_eq!(w.guest(&link, 1).add(3, b"three").unwrap(), 4);
    let want = [Some("one"), None, Some("two"), Some("three")].map(|text| text.map(str::to_string));
    for doc in [&mut anna, &mut w.doc(&w.ben), &mut w.guest(&link, 2)] {
        assert_eq!(texts(doc), want);
        assert_eq!(doc.newest_key(), real);
    }
}

/// Anna has typed "one", and everybody has the key of this line. Ben's program signs the word "never" about the line, and about its key. Whoever opens the
/// document after that reads "one" all the same.
#[test]
fn nobody_takes_the_line_of_somebody_else_away_with_a_word() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let line = w.drive().get(&anna.line_at(1)).unwrap();
    for file in [line.clone(), [&line[..], b"\0its key"].concat()] {
        // drop: the list can refuse the word, and then it is not said
        let _ = ben.append(&ChainOp::Never { files: vec![crate::places::file_hash(&file)] });
    }
    assert_eq!(texts(&mut w.doc(&w.ben)), [Some("one".to_string())]);
}

#[test]
fn a_line_stays_when_the_list_it_names_is_exchanged_for_another_one() {
    let w = world(Role::Editor);
    let code = w.anna.invite_member("Carl").unwrap();
    let carl = Computer::new(w.root.path(), "Carl").join(&code).unwrap();
    let space = w.anna.space("team", false).unwrap();
    space.grant("Carl", Role::Editor).unwrap();
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    // On a copy of the folder Carl gets less. Here he gets more, and Ben writes a line after that.
    let copy = TempDir::new("space-kit-copy");
    crate::tests::copy_tree(w.root.path(), copy.path());
    let on_copy = w.computers[0].at_copy(copy.path()).connect().unwrap();
    let mut other = on_copy.space("team", false).unwrap().document("letter").unwrap();
    let (first, member) = (other.chain.next, hex(carl.inner.me.member.as_bytes()));
    other.append(&ChainOp::Grant { member: member.clone(), role: "viewer".into() }).unwrap();
    anna.append(&ChainOp::Grant { member, role: "manager".into() }).unwrap();
    ben.refresh().unwrap();
    assert_eq!(ben.add(1, b"two").unwrap(), 2);
    let want = vec![Some("one".to_string()), Some("two".into())];
    assert_eq!(texts(&mut anna), want);
    // The entry of the copy comes to lie where the other one was. It takes something: so it is the one that holds.
    let at = format!("s/{}/c/{first:012}.json", hex(other.space.as_bytes()));
    w.drive().put(&at, &other.drive.get(&at).unwrap()).unwrap();
    let services: Vec<Service> = w.computers.iter().map(|pc| pc.connect().unwrap()).collect();
    for service in &services {
        let mut doc = w.doc(service);
        assert_eq!(doc.chain.role(&carl.inner.me.member), Some(azlin_spaces::SpaceRole::Viewer));
        assert_eq!(texts(&mut doc), want);
    }
    // Whoever had it open all the time comes to the same.
    assert_eq!((texts(&mut anna), texts(&mut ben)), (want.clone(), want));
    assert_eq!(ben.add(2, b"three").unwrap(), 3);
    assert_eq!((texts(&mut anna).len(), texts(&mut w.doc(&services[0]))[2].clone()), (3, Some("three".into())));
}

/// Two computers, each with a folder of its own that begins as the same one.
struct Apart {
    w: World,
    /// Ben's computer, and the folder that it works in.
    bens: Computer,
    copy: TempDir,
    /// Cleo and Dora.
    out: Vec<Service>,
}

/// Anna and Ben are managers, and neither has a network. Anna puts Cleo out and writes in "letter". Ben puts Dora out and writes in "plan". Each of the two
/// computers has made a new key, and each key was sealed for somebody who is out by the list of the other computer.
fn two_apart() -> Apart {
    let w = world(Role::Manager);
    let space = w.anna.space("team", false).unwrap();
    let out: Vec<Service> = ["Cleo", "Dora"].map(|name| {
        let service = Computer::new(w.root.path(), name).join(&w.anna.invite_member(name).unwrap()).unwrap();
        space.grant(name, Role::Editor).unwrap();
        service
    }).into();
    crate::tests::apart::put_files_of_before(&space);
    for name in ["letter", "plan"] {
        doc(&w.anna, name).add(0, b"one").unwrap();
        assert_eq!(texts(&mut doc(&w.computers[1].connect().unwrap(), name)), [Some("one".to_string())]);
    }
    let copy = TempDir::new("space-kit-copy");
    crate::tests::copy_tree(w.root.path(), copy.path());
    let bens = w.computers[1].at_copy(copy.path());
    let ben = bens.connect().unwrap();
    ben.space("team", false).unwrap().revoke("Dora").unwrap();
    doc(&ben, "plan").add(1, b"by Ben").unwrap();
    space.revoke("Cleo").unwrap();
    doc(&w.anna, "letter").add(1, b"by Anna").unwrap();
    Apart { w, bens, copy, out }
}

fn doc(service: &Service, name: &str) -> Document {
    service.space("team", false).unwrap().document(name).unwrap()
}

/// The folder of Ben comes to lie in that of Anna. Then each of the two computers looks some times, as programs do that are open.
fn together(Apart { w, bens, copy, .. }: &Apart, is_ben_first: bool) -> [Service; 2] {
    crate::tests::come_together(copy.path(), w.root.path(), is_ben_first);
    let pcs = [w.computers[0].at_copy(w.root.path()), bens.at_copy(w.root.path())];
    for _ in 0..3 {
        for (name, pc) in ["Anna", "Ben"].iter().zip(&pcs) {
            let space = pc.connect().unwrap().space("team", false).unwrap();
            space.ready().map(drop).unwrap_or_else(|why| panic!("{name}, Ben first: {is_ben_first}: {why}"));
            for name in ["letter", "plan"] {
                // drop: a line can wait for the other computer
                let _ = space.document(name).and_then(|mut doc| doc.read(1, 9));
            }
        }
    }
    pcs.map(|pc| pc.connect().unwrap())
}

fn two_are_put_out_at_the_same_time(is_ben_first: bool) {
    let apart = two_apart();
    let [anna, ben] = together(&apart, is_ben_first);
    let Apart { w, out, .. } = &apart;
    doc(&anna, "letter").add(2, b"after").unwrap();
    doc(&ben, "plan").add(2, b"after").unwrap();
    let want = |by: &str| ["one", by, "after"].map(|text| Some(text.to_string()));
    for service in [&anna, &ben] {
        assert_eq!((texts(&mut doc(service, "letter")), texts(&mut doc(service, "plan"))), (want("by Anna").to_vec(), want("by Ben").to_vec()), "Ben first: {is_ben_first}");
    }
    // Neither Cleo nor Dora has a box with the key that the last lines are under.
    let newest = doc(&anna, "letter").names.last().unwrap().1.space_key;
    let boxes = below(w, &format!("-{}/", hex(&newest[..16])));
    assert!(boxes.iter().any(|at| at.contains(&hex(anna.inner.me.keys.id.as_bytes()))), "{boxes:?}");
    for service in out {
        assert!(!boxes.iter().any(|at| at.contains(&hex(service.inner.me.keys.id.as_bytes()))), "Ben first: {is_ben_first}: {boxes:?}");
        assert!(service.space("team", false).and_then(|space| space.document("letter")).is_err());
    }
    // Whoever joins now reads the lines of both, and so does a guest.
    let erin = Computer::new(w.root.path(), "Erin").join(&anna.invite_member("Erin").unwrap()).unwrap();
    anna.space("team", false).unwrap().grant("Erin", Role::Viewer).unwrap();
    let mut plan = doc(&anna, "plan");
    texts(&mut plan);
    let link = plan.make_link(Right::Read, 0).unwrap();
    assert_eq!((texts(&mut doc(&erin, "letter")), texts(&mut doc(&erin, "plan"))), (want("by Anna").to_vec(), want("by Ben").to_vec()));
    assert_eq!(texts(&mut w.guest(&link, 1)), want("by Ben"));
}

#[test]
fn two_are_put_out_at_the_same_time_and_neither_reads_on() {
    two_are_put_out_at_the_same_time(false);
}

#[test]
fn the_same_when_the_other_list_arrives_first() {
    two_are_put_out_at_the_same_time(true);
}

/// The list of one of the two computers holds, and the index that lies there afterwards is that of the first folder. Where the two do not belong together,
/// the next computer takes the index over with a new key. The computer whose index does not lie there brings in what it has added, renamed and deleted. Then
/// everybody reads the files of both, and an index from before is refused from then on.
///
/// Which list holds is decided by the hashes of its entries. So this goes on until both have happened: the list of the first folder, and the other one.
fn the_index_goes_with_the_list(is_ben_first: bool) {
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..24 {
        let apart = two_apart();
        let ben = apart.bens.connect().unwrap();
        for (service, by) in [(&ben, "ben"), (&apart.w.anna, "anna"), (&apart.w.anna, "anna again")] {
            service.space("team", false).unwrap().drive().unwrap().put(&format!("{by}.txt"), by.as_bytes()).unwrap();
        }
        crate::tests::apart::work_alone(&ben, "ben", "anna");
        crate::tests::apart::work_alone(&apart.w.anna, "anna", "ben");
        let old = TempDir::new("space-kit-copy");
        crate::tests::copy_tree(if is_ben_first { apart.copy.path() } else { apart.w.root.path() }, old.path());
        let [anna, ben] = together(&apart, is_ben_first);
        let epoch = anna.space("team", false).unwrap().ready().unwrap().epoch;
        let case = format!("Ben first: {is_ben_first}, key {epoch}");
        // Each of the two made the second key. The third one is for the member whom the other list has put out, and one more is made with the index.
        assert!((3..=4).contains(&epoch), "{case}");
        let erin = Computer::new(apart.w.root.path(), "Erin").join(&anna.invite_member("Erin").unwrap()).unwrap();
        anna.space("team", false).unwrap().grant("Erin", Role::Editor).unwrap();
        let everybody = [(&anna, "Anna"), (&ben, "Ben"), (&erin, "Erin")];
        let mut want = crate::tests::apart::files_of_both(is_ben_first);
        want.extend(["ben", "anna", "anna again"].map(|by| (format!("{by}.txt"), by.to_string())));
        for (service, name) in everybody {
            assert_eq!(crate::tests::apart::files(service), want, "{case}: {name}: {:?}", service.unfinished());
        }
        for (service, name) in everybody {
            service.space("team", false).unwrap().drive().unwrap().put(&format!("then {name}.txt"), b"x").unwrap();
        }
        for service in &apart.out {
            assert!(service.space("team", false).and_then(|space| space.ready().map(drop)).is_err(), "{case}");
        }
        // Somebody who is out and had the key of before puts the index of before there.
        let index = format!("s/{}/.azlin", hex(anna.space("team", false).unwrap().id.as_bytes()));
        crate::tests::come_together(&old.path().join(&index), &apart.w.root.path().join(&index), true);
        let pc = apart.w.computers[0].at_copy(apart.w.root.path());
        assert!(pc.connect().unwrap().space("team", false).and_then(|space| space.ready().map(drop)).is_err(), "{case}: an index of before");
        seen.insert(epoch);
        if seen.len() == 2 {
            return;
        }
    }
    panic!("Ben first: {is_ben_first}: only this happened: {seen:?}");
}

#[test]
fn the_index_of_the_first_folder_goes_with_the_list_that_holds() {
    the_index_goes_with_the_list(false);
}

#[test]
fn the_index_of_the_other_folder_goes_with_the_list_that_holds() {
    the_index_goes_with_the_list(true);
}

#[test]
fn a_file_behind_the_end_that_nobody_signed_stops_nobody() {
    let w = world(Role::Viewer);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    // Ben may read, and his program writes into the folder all the same: rubbish, and a line that he signed.
    let mut ben = w.doc(&w.ben);
    w.drive().put(&anna.line_at(3), b"rubbish").unwrap();
    let signed = ben.line_file(4, Hash48::ZERO, b"ben").unwrap();
    w.drive().put(&anna.line_at(4), &signed).unwrap();
    assert_eq!(anna.read(1, 9).unwrap().len(), 1);
    assert_eq!((anna.add(0, b"two").unwrap(), anna.add(0, b"three").unwrap()), (2, 5));
    let want: Vec<Option<String>> = vec![Some("one".into()), Some("two".into()), None, None, Some("three".into())];
    assert_eq!((texts(&mut anna), texts(&mut w.doc(&w.ben))), (want.clone(), want));
}

#[test]
fn a_hole_in_the_log_is_said_and_not_written_into() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    for n in 0..4 {
        anna.add(0, format!("{n}").as_bytes()).unwrap();
    }
    w.drive().delete(&anna.line_at(3)).unwrap();
    let mut ben = w.doc(&w.ben);
    assert!(ben.read(1, 9).is_err());
    assert!(ben.add(0, b"into the hole").is_err());
}

#[test]
fn every_editor_ends_a_link_and_who_shares_no_more_takes_their_links_along() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    let hers = anna.make_link(Right::Read, 0).unwrap();
    ben.refresh().unwrap();
    ben.stop_link(&hers.id).unwrap();
    anna.refresh().unwrap();
    assert!(anna.links().is_empty() && ben.links().is_empty());
    let his = ben.make_link(Right::Edit, 0).unwrap();
    anna.refresh().unwrap();
    let key = anna.newest_key();
    w.anna.space("team", false).unwrap().grant("Ben", Role::Viewer).unwrap();
    anna.refresh().unwrap();
    assert!(anna.newest_key().is_some() && anna.newest_key() != key, "whoever came by his link reads nothing new");
    assert!(Document::open_link(w.drive(), &his.secret, [1; 16]).is_err());
}

/// A drive whose answer to a new line is lost; the line itself arrives with the second look after that.
struct Late {
    below: Arc<dyn Drive>,
    on_its_way: std::sync::Mutex<(bool, u32, Option<(String, Vec<u8>)>)>,
}

impl Late {
    fn time_goes_on(&self) {
        let mut way = self.on_its_way.lock().unwrap();
        way.1 = way.1.saturating_sub(1);
        if way.1 == 0 {
            if let Some((key, bytes)) = way.2.take() {
                let _ = self.below.put_if(&key, &bytes, &azul_storage::Precondition::Absent);
            }
        }
    }
}

impl Drive for Late {
    fn list(&self, request: &azul_storage::ListRequest) -> Result<azul_storage::ListPage> {
        self.below.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        let answer = self.below.get(key);
        self.time_goes_on();
        answer
    }
    fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>> {
        self.below.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        self.below.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.below.delete(key)
    }
    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo> {
        self.below.head(key)
    }
    fn put_if(&self, key: &str, bytes: &[u8], when: &azul_storage::Precondition) -> Result<Option<String>> {
        let mut way = self.on_its_way.lock().unwrap();
        if key.contains("/l/") && std::mem::take(&mut way.0) {
            (way.1, way.2) = (2, Some((key.to_string(), bytes.to_vec())));
            return Err(DriveError::Transport("no answer".into()));
        }
        drop(way);
        self.below.put_if(key, bytes, when)
    }
    fn conditional_writes(&self) -> bool {
        true
    }
}

/// Whoever wrote a line and got no answer reads the log only when the line can come no more, or is there: else its steps
/// are done again, and then they are in the document twice.
#[test]
fn a_line_whose_answer_was_lost_does_not_turn_up_later() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"first").unwrap();
    ben.read(1, 9).unwrap();
    let late = Late { below: Arc::clone(&ben.drive), on_its_way: std::sync::Mutex::new((true, 0, None)) };
    ben.drive = Arc::new(late);
    assert!(ben.add(1, b"second").is_err());
    let read = |doc: &mut Document| texts(doc).into_iter().flatten().collect::<Vec<_>>();
    assert_eq!(read(&mut ben), ["first", "second"]);
    assert_eq!(ben.add(2, b"third").unwrap(), 3);
    assert_eq!(read(&mut anna), ["first", "second", "third"]);
    // Somebody else was quicker: then it can come no more, and is written behind theirs.
    let late = Late { below: Arc::clone(&anna.drive), on_its_way: std::sync::Mutex::new((true, 0, None)) };
    let below = std::mem::replace(&mut anna.drive, Arc::new(late));
    assert!(anna.add(3, b"fifth").is_err());
    ben.add(3, b"fourth").unwrap();
    assert_eq!(read(&mut anna), ["first", "second", "third", "fourth"]);
    anna.drive = below;
    anna.add(4, b"fifth").unwrap();
    assert_eq!(read(&mut ben).len(), 5);
}

/// The way to the device a document lies on: each question takes 60 ms there and back. The second value counts how often the first question went out while
/// no other one was on its way.
fn far_desk(desk: Desk, by: Writer) -> (crate::desk::Ask, Arc<std::sync::Mutex<(u32, u32)>>) {
    use std::sync::Mutex;
    let desk = Mutex::new(desk);
    let ways = Arc::new(Mutex::new((0u32, 0u32)));
    let count = Arc::clone(&ways);
    let ask: crate::desk::Ask = Arc::new(move |q: &Question, from| {
        {
            let mut ways = count.lock().unwrap();
            ways.1 += u32::from(ways.0 == 0);
            ways.0 += 1;
        }
        std::thread::sleep(Duration::from_millis(60));
        let answer = desk.lock().unwrap().answer(&by, &[9; 32], q, from, now() * 1000);
        count.lock().unwrap().0 -= 1;
        Ok(answer)
    });
    (ask, ways)
}

/// A list with many entries (each link is one) is read many at a time.
#[test]
fn a_document_in_a_space_with_a_long_list_opens_with_few_ways() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    for _ in 0..15 {
        let more = anna.make_link(Right::Read, 0).unwrap();
        anna.stop_link(&more.id).unwrap();
    }
    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [3; 16] };
    let (ask, ways) = far_desk(Desk::new(w.doc(&w.anna)), by);
    let far = FarFolder::of_link(&link.secret, ask).unwrap();
    let guest = Document::open_far(Arc::new(far), &link.secret, [3; 16]).unwrap();
    assert!(guest.state().chain > 30, "{:?}", guest.state());
    let ways = ways.lock().unwrap().1;
    assert!(ways <= 6, "{ways} ways");
}

/// Each question goes to the other device and back: one after the other they are what a person waits for who opens a link.
#[test]
fn a_document_opens_with_few_ways_to_the_device_it_lies_on() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    anna.refresh().unwrap();
    anna.add(0, b"one").unwrap();
    anna.add(1, b"two").unwrap();
    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [3; 16] };
    let (ask, ways) = far_desk(Desk::new(w.doc(&w.anna)), by);
    let far = FarFolder::of_link(&link.secret, ask).unwrap();
    let mut guest = Document::open_far(Arc::new(far), &link.secret, [3; 16]).unwrap();
    assert_eq!(guest.read(1, 100).unwrap().len(), 2);
    let ways = ways.lock().unwrap().1;
    assert!(ways <= 4, "{ways} ways");
    // A line that is added after the first look is seen all the same.
    anna.add(2, b"three").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(guest.read(1, 100).unwrap().len(), 3);
    // One of its own at once.
    guest.add(3, b"four").unwrap();
    assert_eq!(guest.read(1, 100).unwrap().len(), 4);
}

/// Time goes on until this device looks again whether the files of the lines are the same.
fn a_minute_later(doc: &mut Document) {
    (doc.looked_over, doc.refreshed) = (None, None);
}

/// Anna has written "one". Then Ben writes "by Ben" as the line 2, on a copy of the folder that has no way to the other one. Answers what puts his file into
/// the folder of Anna.
fn ben_writes_the_line_two_elsewhere(w: &World) -> impl FnOnce() {
    let copy = TempDir::new("space-kit-copy");
    crate::tests::copy_tree(w.root.path(), copy.path());
    let service = w.computers[1].at_copy(copy.path()).connect().unwrap();
    let mut ben = service.space("team", false).unwrap().document("letter").unwrap();
    assert_eq!(ben.add(1, b"by Ben").unwrap(), 2);
    let (at, file, drive) = (ben.line_at(2), ben.drive.get(&ben.line_at(2)).unwrap(), w.drive());
    move || drive.put(&at, &file).unwrap()
}

fn some(texts: &[&str]) -> Vec<Option<String>> {
    texts.iter().map(|text| Some(text.to_string())).collect()
}

#[test]
fn a_line_that_another_one_took_the_place_of_is_noticed_also_behind_later_ones() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let folders_come_together = ben_writes_the_line_two_elsewhere(&w);
    for (n, text) in ["by Anna", "more by Anna", "and more"].into_iter().enumerate() {
        assert_eq!(anna.add(0, text.as_bytes()).unwrap(), n as u64 + 2);
    }
    assert_eq!(texts(&mut anna), some(&["one", "by Anna", "more by Anna", "and more"]));
    let kept = anna.lists().unwrap();
    assert_eq!(Lists::decode(&kept.encode()), Some((kept.clone(), &[][..])), "a copy on the disk says the same");
    folders_come_together();
    let before = (anna.histories(), anna.exchanges());
    a_minute_later(&mut anna);
    assert!(anna.refresh().unwrap(), "something is another one");
    assert_eq!((anna.histories(), anna.exchanges()), (before.0 + 1, before.1 + 1));
    let want = vec![Some("one".to_string()), Some("by Ben".into()), None, Some("and more".into())];
    assert_eq!((texts(&mut anna), texts(&mut w.doc(&w.ben))), (want.clone(), want));
    // The program was closed while the folders came together: the next time it finds out as well.
    let mut later = w.doc(&w.anna);
    assert!(later.goes_on_from(&kept), "the lists are the same");
    later.refresh().unwrap();
    assert_eq!(later.exchanges(), 1);
    // And when nothing was exchanged, nothing is read again.
    let mut same = w.doc(&w.anna);
    assert!(same.goes_on_from(&anna.lists().unwrap()));
    same.refresh().unwrap();
    assert_eq!((same.exchanges(), same.histories()), (0, 0));
}

#[test]
fn nobody_goes_on_behind_a_last_line_that_is_another_one_now() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let folders_come_together = ben_writes_the_line_two_elsewhere(&w);
    assert_eq!(anna.add(1, b"by Anna").unwrap(), 2);
    let (mut window, mut guest) = (w.doc(&w.anna), w.guest(&link, 1));
    for doc in [&mut window, &mut guest] {
        assert_eq!(doc.read(1, 9).unwrap().len(), 2);
    }
    folders_come_together();
    // A line that is written behind the one of Anna would be passed over by all who read the one of Ben.
    assert!(matches!(window.add(2, b"behind my own line"), Err(DriveError::Conflict { .. })));
    assert_eq!(w.doc(&w.ben).add(0, b"after").unwrap(), 3);
    for doc in [&mut anna, &mut guest] {
        assert!(doc.read(3, 9).unwrap().is_empty() && doc.is_cut_short());
    }
    for doc in [&mut anna, &mut window, &mut guest] {
        assert_eq!(doc.exchanges(), 1);
        assert_eq!(texts(doc), some(&["one", "by Ben", "after"]));
    }
    assert_eq!(anna.add(3, b"by Anna").unwrap(), 4);
    assert_eq!(texts(&mut guest), some(&["one", "by Ben", "after", "by Anna"]));
}

#[test]
fn a_line_that_is_gone_is_said_and_nothing_is_written_behind_it() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    anna.add(1, b"two").unwrap();
    let (at, file) = (anna.line_at(2), w.drive().get(&anna.line_at(2)).unwrap());
    w.drive().delete(&at).unwrap();
    assert!(anna.read(3, 9).is_err() && anna.add(2, b"three").is_err());
    a_minute_later(&mut anna);
    assert!(anna.refresh().is_err());
    assert!(w.drive().head(&anna.line_at(3)).is_err(), "no line behind a hole");
    assert_eq!(anna.exchanges(), 0, "what she has read is not given up for less");
    w.drive().put(&at, &file).unwrap();
    assert_eq!(anna.add(2, b"three").unwrap(), 3);
    assert_eq!(texts(&mut anna), some(&["one", "two", "three"]));
}

/// Cleo comes into the team. (The computer has to stay: its folder goes with it.)
fn cleo(w: &World, role: Role) -> (Computer, Service) {
    let computer = Computer::new(w.root.path(), "Cleo");
    let service = computer.join(&w.anna.invite_member("Cleo").unwrap()).unwrap();
    w.anna.space("team", false).unwrap().grant("Cleo", role).unwrap();
    (computer, service)
}

/// The members that the lists of `doc` know, and those whose devices they are.
fn known_members(doc: &Document) -> BTreeSet<MemberId> {
    let of_devices = doc.people.devices.values().map(|device| device.member);
    doc.people.members.keys().copied().chain(of_devices).collect()
}

fn members(docs: &[&Document]) -> BTreeSet<MemberId> {
    docs.iter().map(|doc| doc.member_of(&doc.writer()).unwrap()).collect()
}

/// S0445. The lists of the account say who else is a member, which spaces there are and which documents have links. Nothing of that is for a guest.
#[test]
fn a_guest_of_one_document_sees_only_its_writers() {
    let w = world(Role::Editor);
    let (_computer, cleo) = cleo(&w, Role::Editor);
    w.anna.space("secrets", true).unwrap();
    let mut other = w.anna.space("team", false).unwrap().document("other").unwrap();
    other.make_link(Right::Read, 0).unwrap();
    let (mut anna, mut bens, cleos) = (w.doc(&w.anna), w.doc(&w.ben), w.doc(&cleo));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let (_desk, drive) = far(Desk::new(w.doc(&w.anna)), &link, [9; 32], [3; 16]);
    let mut guest = Document::open_far(Arc::clone(&drive), &link.secret, [3; 16]).unwrap();
    anna.refresh().unwrap();
    assert_eq!(texts(&mut guest), some(&["one"]));
    assert_eq!((guest.state(), guest.lists().map(|lists| lists.people)), (anna.state(), anna.lists().map(|lists| lists.people)), "it is the same list");
    assert_eq!(known_members(&guest), members(&[&anna]));
    assert_eq!(guest.people.spaces.keys().copied().collect::<Vec<_>>(), [*anna.space_id()]);
    assert_eq!((guest.chain.doors.len(), guest.chain.logs()), (1, vec![hex(&anna.id())]));
    assert_eq!(guest.chain.roles().len(), 1, "who else has a role");

    // Ben writes a line: now the guest needs his key, and is shown the entries about him.
    bens.refresh().unwrap();
    assert_eq!(bens.add(1, b"two").unwrap(), 2);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(texts(&mut guest), some(&["one", "two"]));
    assert_eq!(known_members(&guest), members(&[&anna, &bens]));
    assert_eq!(guest.right_now(&bens.writer()), Some(Right::Edit));
    assert_eq!((guest.loads(), guest.histories()), (1, 0), "the lists are the same ones, so no line is read again");
    // One of the guest's own names the same state as the lines of the others.
    assert_eq!(guest.add(2, b"three").unwrap(), 3);
    assert_eq!(texts(&mut anna), some(&["one", "two", "three"]));

    // Ben may not write any more. The guest hears that, too.
    w.anna.space("team", false).unwrap().revoke("Ben").unwrap();
    assert!(guest.refresh().unwrap());
    assert_eq!((guest.right_now(&bens.writer()), guest.right_now(&anna.writer())), (None, Some(Right::Manage)));
    assert_eq!(texts(&mut guest), some(&["one", "two", "three"]), "what he wrote before stays");
    assert!(known_members(&guest).is_disjoint(&members(&[&cleos])));
}

/// Cleo has the document open, and her device calls the guest's. The guest is shown who she is before she has written anything.
#[test]
fn a_guest_hears_who_a_member_is_who_calls() {
    let w = world(Role::Editor);
    let (_computer, cleo) = cleo(&w, Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let (_desk, drive) = far(Desk::new(w.doc(&w.anna)), &link, [9; 32], [3; 16]);
    let mut guest = Document::open_far(drive, &link.secret, [3; 16]).unwrap();
    let cleos = w.doc(&cleo);
    cleos.say_here(&[4; 32], "cleo's place", 60).unwrap();
    let proof = cleos.prove(&[4; 32], &[9; 32]).unwrap();
    assert!(guest.check_proof(&proof, &[4; 32], &[9; 32]).is_none());
    assert!(guest.refresh().unwrap(), "more devices are known now");
    assert_eq!(guest.check_proof(&proof, &[4; 32], &[9; 32]).map(|(by, _, right)| (by, right)), Some((cleos.writer(), Right::Edit)));
    assert_eq!(guest.here(&[9; 32]).unwrap().iter().map(|here| here.word.as_str()).collect::<Vec<_>>(), ["cleo's place"]);
}

/// The program that serves the document was started again. It does not know what the one before has told the guest, and the guest's program finds that out.
#[test]
fn a_guest_goes_on_when_the_program_that_serves_the_document_starts_again() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let (desk, drive) = far(Desk::new(w.doc(&w.anna)), &link, [9; 32], [3; 16]);
    let mut guest = Document::open_far(drive, &link.secret, [3; 16]).unwrap();
    assert_eq!(texts(&mut guest), some(&["one"]));
    *desk.lock().unwrap() = Desk::new(w.doc(&w.anna));
    assert_eq!(w.doc(&w.ben).add(1, b"two").unwrap(), 2);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(texts(&mut guest), some(&["one", "two"]));
}

/// Only the device that serves a document hides entries. In the folder of the account such a file is none, for guests and members alike.
#[test]
fn a_hidden_entry_in_the_folder_of_the_account_is_passed_over() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let state = anna.state();
    let hidden = crate::guest_lists::Hidden { hash: Hash48::ZERO, people: 0 }.encode();
    w.drive().put(&format!("people/{:012}.json", state.people), &hidden).unwrap();
    w.drive().put(&format!("s/{}/c/{:012}.json", hex(anna.space_id().as_bytes()), state.chain), &hidden).unwrap();
    assert_eq!((w.guest(&link, 1).state(), w.doc(&w.ben).state()), (state, state));
}

/// With a hidden entry comes the hash that the list has there. When the device that serves the document says another one, the next entry does not follow.
#[test]
fn a_device_that_lies_about_a_hidden_entry_opens_nothing() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    // Right behind the last entry about Ben comes one about Anna, which the guest is shown.
    let ben = *members(&[&w.doc(&w.ben)]).first().unwrap();
    let about_ben = |about: &&crate::guest_lists::About| about.whom == crate::guest_lists::Whom::Member(ben);
    let bens = anna.people.abouts.iter().rev().find(about_ben).unwrap().seq;
    assert_eq!(bens + 1, anna.people.next);
    w.anna.invite_device().unwrap();
    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [3; 16] };
    let open = |lies: bool| {
        let desk = std::sync::Mutex::new(Desk::new(w.doc(&w.anna)));
        let ask = move |q: &Question, from: u64| {
            let answer = desk.lock().unwrap().answer(&by, &[9; 32], q, from, now() * 1000);
            if *q != Question::People(bens) || from > 0 {
                return Ok(answer);
            }
            let Answer::Piece { bytes, .. } = &answer else { panic!("{answer:?}") };
            let hidden = crate::guest_lists::Hidden::decode(bytes).expect("nobody needs Ben");
            let other = crate::guest_lists::Hidden { hash: Hash48::ZERO, ..hidden }.encode();
            Ok(if lies { Answer::Piece { total: other.len() as u64, bytes: other } } else { answer })
        };
        let far = FarFolder::of_link(&link.secret, Arc::new(ask)).unwrap();
        Document::open_far(Arc::new(far), &link.secret, [3; 16])
    };
    assert!(open(false).is_ok());
    assert!(matches!(open(true), Err(DriveError::NotArrived { .. })));
}

/// Cleo is out of the account and still has the key. A guest is not shown that, so the device that serves the document takes no line before there is a new key.
#[test]
fn a_desk_takes_no_line_while_somebody_who_is_out_has_the_key() {
    let w = world(Role::Editor);
    let (_computer, cleo) = cleo(&w, Role::Viewer);
    let mut bens = w.doc(&w.ben);
    bens.add(0, b"one").unwrap();
    let link = bens.make_link(Right::Edit, 0).unwrap();
    let (_desk, drive) = far(Desk::new(w.doc(&w.ben)), &link, [9; 32], [3; 16]);
    let mut guest = Document::open_far(drive, &link.secret, [3; 16]).unwrap();
    assert_eq!(guest.add(1, b"two").unwrap(), 2);
    let cleos = hex(members(&[&w.doc(&cleo)]).first().unwrap().as_bytes());
    w.anna.inner.append(&PeopleOp::RemoveMember { member: cleos }, None).unwrap();
    assert!(matches!(guest.add(2, b"three"), Err(DriveError::Denied { .. })));
    // Anna manages the space: her computer makes the new key.
    w.doc(&w.anna);
    guest.refresh().unwrap();
    assert_eq!(guest.add(2, b"three").unwrap(), 3);
    assert_eq!(texts(&mut bens), some(&["one", "two", "three"]));
}

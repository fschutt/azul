//! Members, links and strangers at one document. What a changed program would do is done with the parts of this module.

use azul_storage::testing::TempDir;

use super::*;
use crate::{desk::PIECE_MAX, tests::Computer, Answer, Desk, FarFolder, Question, Role, Service};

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
    assert_eq!(anna.frame_keys().newest(), before + 1, "a new key for all that comes after");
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
        v: 1,
        space: hex(ben.space.as_bytes()),
        doc: hex(&ben.folder),
        number: 4,
        prev: hex(prev.as_bytes()),
        at: 0,
        by: ben.writer(),
        state,
        ends: hex(&[7; 32]),
        epoch: 1,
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

fn far(desk: Desk, link: &DocumentLink, device: [u8; 32], guest: [u8; 16]) -> (Arc<std::sync::Mutex<Desk>>, Arc<dyn Drive>) {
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
    let mut guest = Document::open_link(Arc::clone(&drive), &link.secret, [3; 16]).unwrap();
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
    space.revoke("Cleo").unwrap();
    // Ben's device is the first to see it, and makes the new key.
    ben.refresh().unwrap();
    assert_eq!(ben.newest_key(), 2);
    anna.refresh().unwrap();
    assert_eq!(anna.newest_key(), 2, "she was there before the space had its new key");
    assert_eq!(anna.add(0, b"after").unwrap(), 4);
    assert!(cleos.add(0, b"no").is_err() && cleos.my_right().is_none());
    assert_eq!(texts(&mut ben)[3].as_deref(), Some("after"));
}

/// Anna has typed "one" into "letter", and the space has got a new key. The file with the older keys is not there yet when she opens "letter" on her
/// other computer. She finds "one" and types "two" behind it: the entry of the key change says where "letter" lies.
#[test]
fn a_document_is_found_while_the_older_keys_are_missing() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    new_space_key(&w);
    assert_eq!(texts(&mut w.doc(&w.anna)), [Some("one".to_string())]);
    let (at, late) = take_older_keys(&w);
    let space = w.computers[0].connect().unwrap().space("team", false).unwrap();
    let mut again = space.document("letter").unwrap();
    assert_eq!((again.id(), texts(&mut again)), (anna.id(), vec![Some("one".to_string())]));
    assert_eq!(again.add(1, b"two").unwrap(), 2);
    let folder = anna.at("");
    assert!(below(&w, "/d/").iter().all(|key| key.starts_with(&folder)), "there is one folder, {folder}");
    w.drive().put(&at, &late).unwrap();
    assert_eq!(texts(&mut w.doc(&w.ben)), [Some("one".to_string()), Some("two".to_string())]);
}

/// The same, and "letter" was not open since the space got its new key. So the key of "letter" is still sealed under the first key of the space, which is in
/// the file that is on its way. Anna is told so, and reads "one" when the file is there.
#[test]
fn a_document_whose_key_is_on_its_way_opens_when_it_is_there() {
    let w = world(Role::Editor);
    w.doc(&w.anna).add(0, b"one").unwrap();
    new_space_key(&w);
    let (at, late) = take_older_keys(&w);
    let space = w.computers[0].connect().unwrap().space("team", false).unwrap();
    let why = space.document("letter").map(drop).unwrap_err();
    assert!(matches!(&why, DriveError::NotArrived { key, .. } if *key == at), "{why}");
    w.drive().put(&at, &late).unwrap();
    assert_eq!(texts(&mut space.document("letter").unwrap()), [Some("one".to_string())]);
}

/// A drive where the connection breaks once, at a file with `at` in its name.
struct Breaks {
    below: Arc<dyn Drive>,
    at: std::sync::Mutex<Option<&'static str>>,
}

impl azul_storage::DriveDelegate for Breaks {
    fn below(&self) -> &dyn Drive {
        self.below.as_ref()
    }
    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>> {
        if self.at.lock().unwrap().take_if(|at| key.contains(*at)).is_some() {
            return Err(DriveError::Transport("the line dropped".into()));
        }
        self.below().get_limited(key, limit)
    }
}

azul_storage::delegate_drive!(Breaks);

/// "letter" has two keys, since Anna stopped a link. Ben's computer reads the file of the second key, and the connection breaks at the first one. With the next
/// look he has both keys, and reads the line of each.
#[test]
fn both_keys_are_there_after_the_connection_broke_between_them() {
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    anna.stop_link(&link.id).unwrap();
    anna.add(1, b"two").unwrap();
    assert_eq!(anna.newest_key(), 2);
    let mut ben = w.doc(&w.ben);
    ben.keys.clear();
    ben.drive = Arc::new(Breaks { below: Arc::clone(&ben.drive), at: std::sync::Mutex::new(Some("k/00000001-")) });
    assert!(matches!(ben.read_keys(), Err(DriveError::Transport(_))));
    ben.read_keys().unwrap();
    assert_eq!(ben.keys.keys().copied().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(texts(&mut ben), [Some("one".to_string()), Some("two".to_string())]);
}

#[test]
fn one_key_is_made_and_a_link_made_at_the_same_moment_gets_it() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    let stopped = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    anna.stop_link(&stopped.id).unwrap();
    // Ben saw that a key is due, and before he makes it Anna's is there.
    ben.people.refresh(ben.drive.as_ref()).unwrap();
    let mut people = ben.people.clone();
    ben.chain.refresh(w.drive().as_ref(), &mut people).unwrap();
    assert!(ben.key_due());
    ben.make_key().unwrap();
    assert_eq!((ben.newest_key(), anna.newest_key()), (2, 2));
    // A link whose key was sealed for the key before the newest one.
    let link = anna.make_link(Right::Read, 0).unwrap();
    w.drive().delete(&anna.at(&format!("k/00000002-{}.box", link.id))).unwrap();
    assert!(Document::open_link(w.drive(), &link.secret, [1; 16]).is_err());
    ben.refresh().unwrap();
    assert!(Document::open_link(w.drive(), &link.secret, [1; 16]).is_ok());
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
    // The same with a key that is not there yet, and is made afterwards.
    let prev = ben.hash_of_line(3).unwrap().unwrap();
    ben.refresh().unwrap();
    let key = ben.keys[&1].clone();
    let mut early = w.doc(&w.ben);
    early.keys.insert(2, key);
    let line = early.line_file(4, prev, b"under the key of tomorrow").unwrap();
    w.drive().put(&ben.line_at(4), &line).unwrap();
    assert_eq!(texts(&mut anna).len(), 4);
    anna.stop_link(&link.id).unwrap();
    assert_eq!(anna.newest_key(), 2);
    assert_eq!((texts(&mut anna)[3].clone(), texts(&mut w.doc(&w.ben))[3].clone()), (None, None));
}

/// Anna has typed "one", and everybody has the key of this line. Ben's program signs the word "never" about the line and about its key. Whoever opens the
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

/// The file of a key counts when the chain names it with the hash of its key. Ben's program puts files for a second key beside it: one with a hash of its own, and
/// one with rubbish. Nobody looks at them, and the next key has the number 2.
#[test]
fn a_file_of_a_key_that_the_chain_does_not_name_is_no_key() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    let first = w.drive().get(&anna.at(&anna.key_file(1).unwrap().unwrap())).unwrap();
    for (hash, bytes) in [("11".repeat(32), first), ("22".repeat(32), b"rubbish".to_vec())] {
        w.drive().put(&anna.at(&key_name(2, &hash)), &bytes).unwrap();
    }
    let mut guest = w.guest(&link, 1);
    assert_eq!((guest.newest_key(), guest.read(1, 9).unwrap().len()), (1, 1));
    anna.stop_link(&link.id).unwrap();
    assert_eq!(anna.add(0, b"two").unwrap(), 2);
    let want = vec![Some("one".to_string()), Some("two".into())];
    assert_eq!((texts(&mut ben), texts(&mut w.doc(&w.ben))), (want.clone(), want));
    assert_eq!((anna.newest_key(), ben.newest_key(), w.doc(&w.ben).newest_key()), (2, 2, 2));
}

/// Two devices make the second key at the same moment. The first entry in the chain says which one it is, and the other device takes that one.
#[test]
fn of_two_keys_that_are_made_at_once_the_first_in_the_chain_counts() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    let link = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    // Anna's key comes between the file of Ben's key and his entry.
    let doc = hex(&ben.folder);
    let before = ben.chain.document_keys(&doc).len();
    anna.stop_link(&link.id).unwrap();
    let hash = "33".repeat(32);
    let entry = ChainOp::DocumentKey { doc: doc.clone(), number: 2, key: hash.clone(), knew: 1 };
    ben.append_if(|chain| chain.is_next_document_key(&doc, 2).then(|| entry.clone())).unwrap();
    assert_eq!((before, ben.chain.document_keys(&doc).len()), (1, 2));
    assert_ne!(ben.chain.document_keys(&doc)[1].key, hash);
    // A program that asks nobody signs the entry all the same: it is refused, and the key stays.
    let _ = ben.append(&entry);
    assert_eq!(ben.add(0, b"one").unwrap(), 1);
    assert_eq!((texts(&mut anna), anna.newest_key(), ben.newest_key()), (vec![Some("one".to_string())], 2, 2));
}

/// Ben stops a link, makes the second key, and writes "two" under it. The file of this key is late. Anna needs a key, too, and makes the third one. When the
/// second one is there, every member opens all lines, and so does a guest whose link is made after that.
#[test]
fn a_key_that_comes_late_opens_for_links_that_were_made_since() {
    let w = world(Role::Editor);
    let (mut anna, mut ben) = (w.doc(&w.anna), w.doc(&w.ben));
    anna.add(0, b"one").unwrap();
    let link = anna.make_link(Right::Edit, 0).unwrap();
    ben.refresh().unwrap();
    ben.stop_link(&link.id).unwrap();
    let at = ben.at(&ben.key_file(2).unwrap().unwrap());
    let late = w.drive().get(&at).unwrap();
    w.drive().delete(&at).unwrap();
    anna.refresh().unwrap();
    assert_eq!((anna.keys.keys().copied().collect::<Vec<_>>(), anna.missing_keys.first().copied()), (vec![1, 3], Some(2)));
    let link = anna.make_link(Right::Read, 0).unwrap();
    w.drive().put(&at, &late).unwrap();
    anna.refresh().unwrap();
    assert_eq!((anna.keys.len(), anna.missing_keys.len(), anna.unopened_keys()), (3, 0, vec![2, 3]));
    assert_eq!(w.guest(&link, 1).keys.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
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

#[test]
fn a_file_behind_the_end_that_nobody_signed_stops_nobody() {
    let w = world(Role::Viewer);
    let mut anna = w.doc(&w.anna);
    anna.add(0, b"one").unwrap();
    // Ben may read, and his program writes into the folder all the same: rubbish, and a line that he signed.
    let mut ben = w.doc(&w.ben);
    w.drive().put(&anna.line_at(3), b"rubbish").unwrap();
    let signed = ben.line_file(4, Hash32::ZERO, b"ben").unwrap();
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
    assert_eq!(anna.newest_key(), key + 1, "whoever came by his link reads nothing new");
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

/// Each question goes to the other device and back: one after the other they are what a person waits for who opens a link.
#[test]
fn a_document_opens_with_few_ways_to_the_device_it_lies_on() {
    use std::sync::Mutex;
    let w = world(Role::Editor);
    let mut anna = w.doc(&w.anna);
    let link = anna.make_link(Right::Edit, 0).unwrap();
    anna.refresh().unwrap();
    anna.add(0, b"one").unwrap();
    anna.add(1, b"two").unwrap();
    let by = Writer::Link { link: id16("", &link.id).unwrap(), guest: [3; 16] };
    let desk = Mutex::new(Desk::new(w.doc(&w.anna)));
    // Those on their way now, and how often the first one went.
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
    let far = FarFolder::of_link(&link.secret, ask).unwrap();
    let mut guest = Document::open_link(Arc::new(far), &link.secret, [3; 16]).unwrap();
    assert_eq!(guest.read(1, 100).unwrap().len(), 2);
    let ways = ways.lock().unwrap().1;
    assert!(ways <= 4, "{ways} ways");
    // A line that is added after the first look is seen all the same.
    anna.add(2, b"three").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(guest.read(1, 100).unwrap().len(), 3);
}

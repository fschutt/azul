use super::*;
use crate::help::Folder;

fn bytes(size: usize) -> Vec<u8> {
    (0..size).map(|at| (at % 251 + at / PIECE) as u8).collect()
}

/// A shelf from which every member has everything.
fn for_all() -> Shelf {
    Shelf::new(Box::new(|_, _, _| May::Have))
}

/// A file on a shelf of the network "main".
fn there(folder: &Folder, content: &[u8]) -> (Shelf, Digest) {
    let (shelf, path) = (for_all(), folder.path().join("there"));
    fs::write(&path, content).unwrap();
    let id = shelf.put("main", &path).unwrap();
    (shelf, id)
}

fn ask(shelf: &Shelf, words: &[u8]) -> Reply {
    let (first, body) = shelf.answer("main", &crate::help::id(9), words).unwrap();
    Reply { first: first.as_bytes().to_vec(), body, end: Vec::new() }
}

fn getting(shelf: &Shelf, id: &Digest, to: &Path, own: u8) -> Arc<Getting> {
    let sheet = sheet_in(id, &ask(shelf, &ask_sheet(id))).unwrap();
    Arc::new(Getting::new(sheet, to, &crate::help::id(own)).unwrap())
}

#[test]
fn a_sheet_reads_back_and_a_changed_one_is_none() {
    for size in [0, 1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE] {
        let sheet = Sheet::of(&mut bytes(size).as_slice()).unwrap();
        assert_eq!((sheet.size(), sheet.pieces.len()), (size as u64, size.div_ceil(PIECE)));
        assert_eq!(Sheet::read(&sheet.id(), &sheet.bytes()), Some(sheet.clone()));
        let mut changed = sheet.bytes();
        changed[7] ^= 1;
        assert_eq!(Sheet::read(&sheet.id(), &changed), None);
        // One whose size does not fit its pieces is none, also with the right id.
        let whole = sheet.bytes();
        let more = [&whole[..], &[0; 48]].concat();
        assert_eq!(Sheet::read(&digest("azlin-mesh-file-1", &more), &more), None);
        if let Some(less) = whole.len().checked_sub(48).filter(|less| *less >= 8) {
            assert_eq!(Sheet::read(&digest("azlin-mesh-file-1", &whole[..less]), &whole[..less]), None);
        }
    }
}

#[test]
fn a_file_comes_from_several_servers_and_each_piece_once() {
    let folder = Folder::new("several");
    let content = bytes(9 * PIECE + 17);
    let (shelf, id) = there(&folder, &content);
    let getting = getting(&shelf, &id, &folder.path().join("here"), 1);
    let mut sources = [Source::new(Arc::clone(&getting)), Source::new(Arc::clone(&getting)), Source::new(Arc::clone(&getting))];
    let mut answers: [Came; 3] = Default::default();
    let (mut pieces, mut done) = (0, 0);
    while done < 3 {
        done = 0;
        for (source, answer) in sources.iter_mut().zip(&mut answers) {
            match source.next(std::mem::take(answer)).unwrap() {
                Step::Ask(words) => {
                    pieces += usize::from(words.starts_with(b"mesh-file piece"));
                    *answer = Came::Reply(ask(&shelf, &words));
                }
                Step::Wait(_) => {}
                Step::Whole => done += 1,
                Step::Leave(why) => panic!("{why}"),
            }
        }
    }
    assert_eq!(pieces, 10);
    assert!(matches!(getting.finish().unwrap(), Finished::Safe));
    assert!(fs::read(folder.path().join("here")).unwrap() == content);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2, "the part has become the file");
}

#[test]
fn a_file_goes_on_from_where_it_was_and_does_not_trust_the_disk() {
    let folder = Folder::new("goes-on");
    let content = bytes(6 * PIECE);
    let (shelf, id) = there(&folder, &content);
    let to = folder.path().join("here");
    let first = getting(&shelf, &id, &to, 1);
    let mut source = Source::new(Arc::clone(&first));
    let mut answer = Came::Nothing;
    // The question what it has, four pieces, and a fifth one that never comes.
    for _ in 0..6 {
        let Step::Ask(words) = source.next(answer).unwrap() else { panic!() };
        answer = Came::Reply(ask(&shelf, &words));
    }
    assert_eq!(first.bytes_here(), 4 * PIECE as u64);
    assert!(matches!(first.finish(), Err(Unfinished::Missing { pieces: 2 })));
    let part = first.part.clone();
    drop((source, first));
    // One of them went bad on the disk.
    let mut file = OpenOptions::new().read(true).write(true).open(&part).unwrap();
    let here = (0..6).find(|number| fs::read(&part).unwrap()[number * PIECE..][..PIECE] == content[number * PIECE..][..PIECE]).unwrap();
    file.seek(SeekFrom::Start((here * PIECE + 5) as u64)).unwrap();
    file.write_all(b"bad").unwrap();
    assert_eq!(getting(&shelf, &id, &to, 1).bytes_here(), 3 * PIECE as u64);
    assert!(!to.exists());
}

#[test]
fn a_server_that_lies_or_fails_is_left_and_its_piece_comes_from_another() {
    let folder = Folder::new("liar");
    let content = bytes(3 * PIECE);
    let (shelf, id) = there(&folder, &content);
    let getting = getting(&shelf, &id, &folder.path().join("here"), 1);
    let mut liar = Source::new(Arc::clone(&getting));
    let Step::Ask(words) = liar.next(Came::Nothing).unwrap() else { panic!() };
    let Step::Ask(words) = liar.next(Came::Reply(ask(&shelf, &words))).unwrap() else { panic!() };
    let mut answer = ask(&shelf, &words);
    answer.body[PIECE - 1] ^= 1;
    assert!(matches!(liar.next(Came::Reply(answer)).unwrap(), Step::Leave(NoSource::Wrong)));

    let mut broken = Source::new(Arc::clone(&getting));
    let mut answer = Came::Nothing;
    let mut waits = 0;
    loop {
        answer = match broken.next(answer).unwrap() {
            Step::Ask(_) => Came::Failed(Failed::Busy),
            Step::Wait(_) => {
                waits += 1;
                Came::Nothing
            }
            Step::Leave(why) => break assert!(matches!(why, NoSource::Failed(Failed::Busy))),
            Step::Whole => panic!(),
        }
    }
    assert_eq!(waits, MOST_FAILURES - 1);

    // What a server says that has it not, cannot read it, or speaks another version.
    let says = |word: &str| {
        let mut source = Source::new(Arc::clone(&getting));
        assert!(matches!(source.next(Came::Nothing).unwrap(), Step::Ask(_)));
        source.next(Came::Reply(Reply { first: word.as_bytes().to_vec(), body: Vec::new(), end: Vec::new() })).unwrap()
    };
    assert!(matches!(says("none"), Step::Leave(NoSource::HasNot)));
    assert!(matches!(says("later"), Step::Leave(NoSource::Odd)));
    assert!(matches!(says("unread"), Step::Wait(_)), "it is asked once more");

    // The answer was late, and that link carries no other question.
    let mut late = Source::new(Arc::clone(&getting));
    assert!(matches!(late.next(Came::Nothing).unwrap(), Step::Ask(_)));
    assert!(matches!(late.next(Came::Failed(Failed::NoAnswer(Fault::Late))).unwrap(), Step::Wait(_)));
    assert!(matches!(late.next(Came::Nothing).unwrap(), Step::Ask(_)));
    assert!(matches!(late.next(Came::Failed(Failed::NoAnswer(Fault::Broken))).unwrap(), Step::Leave(NoSource::Failed(Failed::NoAnswer(Fault::Late)))));

    // One that hangs with a piece, and is given up.
    let mut hangs = Source::new(Arc::clone(&getting));
    let Step::Ask(words) = hangs.next(Came::Nothing).unwrap() else { panic!() };
    assert!(matches!(hangs.next(Came::Reply(ask(&shelf, &words))).unwrap(), Step::Ask(_)));
    drop(hangs);

    let mut good = Source::new(Arc::clone(&getting));
    let mut answer = Came::Nothing;
    while let Step::Ask(words) = good.next(answer).unwrap() {
        answer = Came::Reply(ask(&shelf, &words));
    }
    assert!(matches!(getting.finish().unwrap(), Finished::Safe));
    assert!(fs::read(folder.path().join("here")).unwrap() == content);
}

/// Three servers want the same file. The one that has it gives each piece once, and the rest comes from each other.
#[test]
fn servers_that_fetch_the_same_file_give_each_other_what_they_have() {
    let folder = Folder::new("swarm");
    let content = bytes(12 * PIECE);
    let (origin, id) = there(&folder, &content);
    let own = [1u8, 2, 3];
    let gettings: Vec<_> = own.iter().map(|own| getting(&origin, &id, &folder.path().join(format!("here{own}")), *own)).collect();
    let shelves: Vec<_> = gettings
        .iter()
        .map(|getting| {
            let shelf = for_all();
            shelf.put_coming("main", getting);
            shelf
        })
        .collect();
    // Each asks the origin and the two others, one question each in a turn.
    let mut asks: Vec<(usize, usize, Source, Came)> = Vec::new();
    for me in 0..3 {
        for from in (0..4).filter(|from| *from != me) {
            asks.push((me, from, Source::new(Arc::clone(&gettings[me])), Came::Nothing));
        }
    }
    let mut from_origin = 0;
    for _ in 0..200 {
        for (_, from, source, answer) in &mut asks {
            if let Step::Ask(words) = source.next(std::mem::take(answer)).unwrap() {
                let shelf = if *from == 3 { &origin } else { &shelves[*from] };
                from_origin += usize::from(*from == 3 && words.starts_with(b"mesh-file piece"));
                *answer = Came::Reply(ask(shelf, &words));
            }
        }
    }
    for (getting, own) in gettings.iter().zip(own) {
        assert!(matches!(getting.finish().unwrap(), Finished::Safe));
        assert!(fs::read(folder.path().join(format!("here{own}"))).unwrap() == content);
    }
    assert!(from_origin < 30, "the origin gave {from_origin} of 36 pieces");
}

#[test]
fn a_file_is_given_to_its_network_alone_and_odd_questions_get_none() {
    let folder = Folder::new("odd");
    let (shelf, id) = there(&folder, &bytes(PIECE + 1));
    let hexed = hex(&id);
    assert!(shelf.answer("main", &crate::help::id(9), b"health").is_none(), "that is a question of the program");
    assert!(shelf.answer("main", &crate::help::id(9), b"mesh-files x").is_none());
    assert_eq!(shelf.answer("other", &crate::help::id(9), &ask_sheet(&id)).unwrap().0, "none");
    for words in ["sheet".to_string(), "sheet zz".to_string(), "piece".to_string(), "has".to_string(), String::new(), "piece 00 0".to_string(), format!("give {hexed}")] {
        assert_eq!(shelf.answer("main", &crate::help::id(9), format!("{WORD} {words}").as_bytes()).unwrap().0, "odd", "{words}");
    }
    for number in ["2", "-1", "x", "18446744073709551616"] {
        assert_eq!(shelf.answer("main", &crate::help::id(9), format!("{WORD} piece {hexed} {number}").as_bytes()).unwrap().0, "odd", "{number}");
    }
    assert_eq!(shelf.answer("main", &crate::help::id(9), format!("{WORD} piece {hexed} 1").as_bytes()).unwrap().1.len(), 1);
    // The file is another one than it was, or shorter: no piece, and not a wrong one.
    let long = fs::metadata(folder.path().join("there")).unwrap().len();
    for content in [vec![7u8; usize::try_from(long).unwrap()], b"x".to_vec()] {
        fs::write(folder.path().join("there"), content).unwrap();
        assert_eq!(shelf.answer("main", &crate::help::id(9), format!("{WORD} piece {hexed} 0").as_bytes()).unwrap(), ("unread", Vec::new()));
    }
    shelf.take_off("main", &id);
    assert_eq!(shelf.answer("main", &crate::help::id(9), &ask_sheet(&id)).unwrap().0, "none");
}

/// Whoever knows the id of a file does not have it by that. The rule is asked at each piece, so what it says now counts.
#[test]
fn a_server_that_may_not_have_a_file_hears_the_same_as_for_one_that_is_not_here() {
    let folder = Folder::new("rule");
    let (friend, stranger) = (crate::help::id(1), crate::help::id(2));
    let is_open = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (open, path) = (Arc::clone(&is_open), folder.path().join("there"));
    let shelf = Shelf::new(Box::new(move |network, from, _| if network == "main" && *from == friend && open.load(std::sync::atomic::Ordering::SeqCst) { May::Have } else { May::Not }));
    fs::write(&path, bytes(5)).unwrap();
    let id = shelf.put("main", &path).unwrap();
    let piece = format!("{WORD} piece {} 0", hex(&id)).into_bytes();
    for words in [ask_sheet(&id), format!("{WORD} has {}", hex(&id)).into_bytes(), piece.clone()] {
        assert_eq!(shelf.answer("main", &stranger, &words).unwrap(), ("none", Vec::new()));
        assert_ne!(shelf.answer("main", &friend, &words).unwrap().0, "none");
    }
    is_open.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(shelf.answer("main", &friend, &piece).unwrap(), ("none", Vec::new()), "in the middle of the file");
}

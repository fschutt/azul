use super::*;
use crate::help::Folder;

fn bytes(size: usize) -> Vec<u8> {
    (0..size).map(|at| (at % 251 + at / PIECE) as u8).collect()
}

/// A file on a shelf of the network "main".
fn there(folder: &Folder, content: &[u8]) -> (Shelf, Digest) {
    let (shelf, path) = (Shelf::default(), folder.path().join("there"));
    fs::write(&path, content).unwrap();
    let id = shelf.put("main", &path).unwrap();
    (shelf, id)
}

fn ask(shelf: &Shelf, words: &[u8]) -> Answer {
    let (first, body) = shelf.answer("main", words).unwrap();
    Answer { first: first.as_bytes().to_vec(), body, end: Vec::new() }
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
        // A sheet whose size does not fit its pieces, with the right id.
        assert_eq!(Sheet::read(&digest("azlin-mesh-file-1", &[&changed[..], &[0; 48]].concat()), &[&changed[..], &[0; 48]].concat()).is_some(), size == PIECE - 1, "{size}");
    }
}

#[test]
fn a_file_comes_from_several_servers_and_each_piece_once() {
    let folder = Folder::new("several");
    let content = bytes(9 * PIECE + 17);
    let (shelf, id) = there(&folder, &content);
    let getting = getting(&shelf, &id, &folder.path().join("here"), 1);
    let mut sources = [Source::new(Arc::clone(&getting)), Source::new(Arc::clone(&getting)), Source::new(Arc::clone(&getting))];
    let mut answers: [Option<Result<Answer, String>>; 3] = [None, None, None];
    let (mut pieces, mut done) = (0, 0);
    while done < 3 {
        done = 0;
        for (source, answer) in sources.iter_mut().zip(&mut answers) {
            match source.next(answer.take()).unwrap() {
                Step::Ask(words) => {
                    pieces += usize::from(words.starts_with(b"mesh-file piece"));
                    *answer = Some(Ok(ask(&shelf, &words)));
                }
                Step::Wait(_) => {}
                Step::Whole => done += 1,
                Step::Leave(why) => panic!("{why}"),
            }
        }
    }
    assert_eq!(pieces, 10);
    getting.finish().unwrap();
    assert!(fs::read(folder.path().join("here")).unwrap() == content);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2, "the part has become the file");
}

#[test]
fn a_file_goes_on_from_where_it_was_and_does_not_trust_the_disk() {
    let folder = Folder::new("again");
    let content = bytes(6 * PIECE);
    let (shelf, id) = there(&folder, &content);
    let to = folder.path().join("here");
    let first = getting(&shelf, &id, &to, 1);
    let mut source = Source::new(Arc::clone(&first));
    let mut answer = None;
    // The question what it has, four pieces, and a fifth one that never comes.
    for _ in 0..6 {
        let Step::Ask(words) = source.next(answer.take()).unwrap() else { panic!() };
        answer = Some(Ok(ask(&shelf, &words)));
    }
    assert_eq!(first.bytes_here(), 4 * PIECE as u64);
    assert_eq!(first.finish().unwrap_err().kind(), io::ErrorKind::NotFound);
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
    let Step::Ask(words) = liar.next(None).unwrap() else { panic!() };
    let Step::Ask(words) = liar.next(Some(Ok(ask(&shelf, &words)))).unwrap() else { panic!() };
    let mut answer = ask(&shelf, &words);
    answer.body[PIECE - 1] ^= 1;
    assert!(matches!(liar.next(Some(Ok(answer))).unwrap(), Step::Leave(_)));

    let mut broken = Source::new(Arc::clone(&getting));
    let mut answer = None;
    let mut waits = 0;
    loop {
        match broken.next(answer.take()).unwrap() {
            Step::Ask(_) => answer = Some(Err("no link".to_string())),
            Step::Wait(_) => waits += 1,
            Step::Leave(why) => break assert_eq!(why, "no link"),
            Step::Whole => panic!(),
        }
    }
    assert_eq!(waits, MOST_FAILURES - 1);

    // One that hangs with a piece, and is given up.
    let mut hangs = Source::new(Arc::clone(&getting));
    let Step::Ask(words) = hangs.next(None).unwrap() else { panic!() };
    assert!(matches!(hangs.next(Some(Ok(ask(&shelf, &words)))).unwrap(), Step::Ask(_)));
    drop(hangs);

    let mut good = Source::new(Arc::clone(&getting));
    let mut answer = None;
    while let Step::Ask(words) = good.next(answer.take()).unwrap() {
        answer = Some(Ok(ask(&shelf, &words)));
    }
    getting.finish().unwrap();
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
            let shelf = Shelf::default();
            shelf.put_coming("main", getting);
            shelf
        })
        .collect();
    // Each asks the origin and the two others, one question each in a turn.
    let mut asks: Vec<(usize, usize, Source, Option<Result<Answer, String>>)> = Vec::new();
    for me in 0..3 {
        for from in (0..4).filter(|from| *from != me) {
            asks.push((me, from, Source::new(Arc::clone(&gettings[me])), None));
        }
    }
    let mut from_origin = 0;
    for _ in 0..200 {
        for (_, from, source, answer) in &mut asks {
            if let Step::Ask(words) = source.next(answer.take()).unwrap() {
                let shelf = if *from == 3 { &origin } else { &shelves[*from] };
                from_origin += usize::from(*from == 3 && words.starts_with(b"mesh-file piece"));
                *answer = Some(Ok(ask(shelf, &words)));
            }
        }
    }
    for (getting, own) in gettings.iter().zip(own) {
        getting.finish().unwrap();
        assert!(fs::read(folder.path().join(format!("here{own}"))).unwrap() == content);
    }
    assert!(from_origin < 30, "the origin gave {from_origin} of 36 pieces");
}

#[test]
fn a_file_is_given_to_its_network_alone_and_odd_questions_get_none() {
    let folder = Folder::new("odd");
    let (shelf, id) = there(&folder, &bytes(PIECE + 1));
    let hexed = hex(&id);
    assert!(shelf.answer("main", b"health").is_none(), "that is a question of the program");
    assert!(shelf.answer("main", b"mesh-files x").is_none());
    assert_eq!(shelf.answer("other", &ask_sheet(&id)).unwrap().0, "none");
    for words in ["sheet", "sheet zz", "piece", "has", "", "piece 00 0"] {
        assert_eq!(shelf.answer("main", format!("{WORD} {words}").as_bytes()).unwrap().0, "none", "{words}");
    }
    for number in ["2", "-1", "x", "18446744073709551616"] {
        assert_eq!(shelf.answer("main", format!("{WORD} piece {hexed} {number}").as_bytes()).unwrap().0, "none", "{number}");
    }
    assert_eq!(shelf.answer("main", format!("{WORD} piece {hexed} 1").as_bytes()).unwrap().1.len(), 1);
    // The file is shorter than it was: no piece, and not a wrong one.
    fs::write(folder.path().join("there"), b"x").unwrap();
    assert_eq!(shelf.answer("main", format!("{WORD} piece {hexed} 0").as_bytes()).unwrap().0, "none");
    shelf.take_off("main", &id);
    assert_eq!(shelf.answer("main", &ask_sheet(&id)).unwrap().0, "none");
}

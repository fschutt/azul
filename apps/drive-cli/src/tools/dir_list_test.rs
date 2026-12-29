use super::*;

fn name(text: &str) -> Name {
    Name(text.as_bytes().to_vec())
}

fn file(path: &str, pieces: &[(u32, u64, u64)]) -> Entry {
    let mut entry = Entry::new(name(path), Kind::File);
    entry.sha256 = "0".repeat(64);
    entry.pieces = pieces.to_vec();
    entry.size = pieces.iter().map(|p| p.2).sum();
    entry
}

fn link(path: &str, to: &str, kind: Kind) -> Entry {
    let mut entry = Entry::new(name(path), kind);
    entry.link = Some(name(to));
    entry
}

fn list(entries: Vec<Entry>) -> Listing {
    let mut all = vec![Entry::new(Name::default(), Kind::Folder)];
    all.extend(entries);
    Listing {
        head: Head {
            v: LIST_VERSION,
            root: name("/srv/www"),
            ..Head::default()
        },
        packs: vec![
            Pack {
                name: "a-1".to_string(),
                bytes: 100,
            },
            Pack {
                name: "a-2".to_string(),
                bytes: 100,
            },
        ],
        entries: all,
    }
}

fn read_back(text: &[u8], step: usize) -> Result<Listing, String> {
    let mut parser = ListParser::default();
    for part in text.chunks(step) {
        parser.write_all(part).unwrap();
    }
    parser.finish()
}

#[test]
fn a_list_reads_back_as_it_was_written() {
    let mut odd = Entry::new(Name(vec![b'a', 0xff, b'\n']), Kind::Folder);
    odd.mtime = -5;
    let whole = list(vec![odd, file("x", &[(0, 0, 10), (1, 0, 5)]), link("l", "../up", Kind::Link)]);
    let mut text = Vec::new();
    ListText::new(&whole).read_to_end(&mut text).unwrap();
    for step in [1, 7, 1 << 20] {
        assert_eq!(read_back(&text, step).unwrap(), whole);
    }
    assert!(check(&whole).is_ok());
    for cut in [0, 1, text.len() / 2, text.len() - 1] {
        assert!(read_back(&text[..cut], 64).is_err(), "cut at {cut}");
    }
    let twice = [text.clone(), text].concat();
    assert!(read_back(&twice, 64).is_err());
}

#[test]
fn the_index_holds_only_what_a_later_run_can_take_over() {
    let mut good = file("good", &[(0, 0, 10)]);
    good.settled = true;
    (good.disk, good.inode) = (3, 7);
    let mut half = file("half", &[(0, 10, 10), (2, 0, 10)]);
    half.settled = true;
    let whole = list(vec![good, half, file("fresh", &[])]);
    let mut text = Vec::new();
    ListText::index(&whole).read_to_end(&mut text).unwrap();
    let back = read_back(&text, 64).unwrap();
    assert_eq!(back.entries.len(), 1);
    assert_eq!((back.entries[0].path.shown(), back.entries[0].identity()), ("good".to_string(), (3, 7)));
    let mut text = Vec::new();
    ListText::new(&whole).read_to_end(&mut text).unwrap();
    let back = read_back(&text, 64).unwrap();
    assert!(back.entries.iter().all(|e| e.identity() == (0, 0)), "the list on the drive names no disk of this computer");
}

#[test]
fn a_hostile_list_is_refused() {
    let folder = |path: &str| Entry::new(name(path), Kind::Folder);
    let cases: Vec<(&str, Vec<Entry>)> = vec![
        ("up", vec![folder("..")]),
        ("up in the middle", vec![folder("a"), file("a/../../x", &[])]),
        ("absolute", vec![file("/etc/passwd", &[])]),
        ("empty part", vec![folder("a"), file("a//b", &[])]),
        ("a zero byte", vec![file("a\0b", &[])]),
        ("twice", vec![file("a", &[]), file("a", &[])]),
        ("below a link", vec![link("a", "/etc", Kind::Link), file("a/passwd", &[])]),
        ("below a file", vec![file("a", &[]), file("a/b", &[])]),
        ("before its folder", vec![file("a/b", &[]), folder("a")]),
        ("a pack that is not there", vec![file("a", &[(2, 0, 1)])]),
        ("past the end of a pack", vec![file("a", &[(0, 99, 2)])]),
        ("an overflow", vec![file("a", &[(0, u64::MAX, 1)])]),
        ("the packs backwards", vec![file("a", &[(1, 0, 1), (0, 0, 1)])]),
        ("a second name of a file outside", vec![link("a", "/etc/passwd", Kind::Same)]),
        ("a second name of a link", vec![link("a", "/etc", Kind::Link), link("b", "a", Kind::Same)]),
        ("a link to nothing", vec![link("a", "", Kind::Link)]),
    ];
    for (what, entries) in cases {
        assert!(check(&list(entries)).is_err(), "{what}");
    }
    let mut wrong_size = file("a", &[(0, 0, 5)]);
    wrong_size.size = 6;
    assert!(check(&list(vec![wrong_size])).is_err());
    let mut pack = list(Vec::new());
    pack.packs[0].name = "../../other".to_string();
    assert!(check(&pack).is_err());
    let mut no_root = list(Vec::new());
    no_root.entries.clear();
    assert!(check(&no_root).is_err());
}

#[test]
fn a_list_that_a_restore_would_not_read_is_not_written() {
    let pieces: Vec<(u32, u64, u64)> = (0..400_000).map(|n| (n, 0, 1)).collect();
    let mut text = Vec::new();
    assert!(ListText::new(&list(vec![file("x", &pieces)])).read_to_end(&mut text).is_err());
}

#[test]
fn a_damaged_line_steers_no_terminal() {
    let why = read_back(b"{\"\x1b[2Jhead\":{}}\n{\"end\":0}\n", 64).unwrap_err();
    assert!(why.starts_with("line 1 is not one of a list") && !why.chars().any(char::is_control), "{why:?}");
}

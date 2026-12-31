//! The file into which a computer puts what exists only there. Everything lies in a folder of the test.

use std::path::PathBuf;

use azlin_keys::strong::KeyBundle;
use azlin_seams::OsEntropy;

use super::*;

const OF: Of = Of {
    account: AccountNumber::from_bytes([3; 16]),
    device: DeviceId::from_bytes([9; 16]),
};

/// The keys of a person.
fn person() -> StrongKeys {
    StrongKeys::from_bundle(&KeyBundle::generate(&mut OsEntropy).unwrap()).unwrap()
}

fn folder(test: &str) -> PathBuf {
    let name = format!("azlin-closed-file-{test}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn named(key: &str) -> Named {
    Named {
        place: "Anna's drive".to_string(),
        key: key.to_string(),
    }
}

fn opens(path: &Path, anna: &StrongKeys) -> ClosedFile {
    ClosedFile::open(path, anna.public().unwrap().kem, OF).unwrap()
}

/// Every file that comes out, with its bytes.
fn all(sealed: &mut Sealed) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    loop {
        match sealed.next().unwrap() {
            Next::File(name) => {
                let mut bytes = Vec::new();
                sealed.body().unwrap().read_to_end(&mut bytes).unwrap();
                all.push((name.key, bytes));
            }
            Next::Months(_) | Next::NotOpened => panic!("only files"),
            Next::End => return all,
        }
    }
}

/// Anna opens the file with her key, and with the one that she had before. RED when a file comes back changed, and when somebody else opens it.
#[test]
fn only_the_person_reads_what_is_in_it() {
    let folder = folder("reads");
    let path = folder.join("closed");
    let (anna, newer, bob) = (person(), person(), person());
    // Longer than a piece, so it lies in two of them.
    let long: Vec<u8> = (0..PIECE + 7)
        .map(|n| u8::try_from(n % 251).unwrap())
        .collect();
    let mut closed = opens(&path, &anna);
    assert!(closed.is_empty());
    let synced = closed.takes(&named("film.mov"), Counts::Yes, &mut long.as_slice());
    synced.unwrap();
    let beside = closed.takes(&named(".DS_Store"), Counts::No, &mut &b"x"[..]);
    beside.unwrap();
    let empty = closed.takes(&named("empty.txt"), Counts::Yes, &mut &b""[..]);
    empty.unwrap();
    closed.takes_months(b"a month").unwrap();
    assert_eq!(closed.files(), 2, "nobody made .DS_Store");
    drop(closed);

    let on_disk = std::fs::read(&path).unwrap();
    for word in [&b"film.mov"[..], b"Anna's drive", b"a month"] {
        assert!(!on_disk.windows(word.len()).any(|part| part == word));
    }

    let mut sealed = Sealed::open(&path, OF, vec![newer, anna]).unwrap();
    assert_eq!(sealed.next().unwrap(), Next::File(named("film.mov")));
    assert_eq!(sealed.hash().unwrap(), blake3_256(&long));
    // It can be read a second time: first it is looked at, and then it is written.
    let mut bytes = Vec::new();
    sealed.body().unwrap().read_to_end(&mut bytes).unwrap();
    assert!(bytes == long, "the film is another one");
    // Nobody reads this one, and the next part comes all the same.
    assert_eq!(sealed.next().unwrap(), Next::File(named(".DS_Store")));
    assert_eq!(sealed.next().unwrap(), Next::File(named("empty.txt")));
    assert_eq!(sealed.hash().unwrap(), blake3_256(b""));
    let months = Zeroizing::new(b"a month".to_vec());
    assert_eq!(sealed.next().unwrap(), Next::Months(months));
    assert_eq!(sealed.next().unwrap(), Next::End);

    let mut sealed = Sealed::open(&path, OF, vec![bob]).unwrap();
    for _ in 0..4 {
        assert_eq!(sealed.next().unwrap(), Next::NotOpened);
    }
    assert_eq!(sealed.next().unwrap(), Next::End);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The battery is empty while the second file is sealed: at any byte. RED when the first file is lost, when half of the second one counts as a file,
/// and when the laptop cannot go on.
#[test]
fn after_a_power_cut_it_goes_on_behind_the_last_whole_file() {
    let folder = folder("power");
    let path = folder.join("closed");
    let bundle = KeyBundle::generate(&mut OsEntropy).unwrap();
    let anna = StrongKeys::from_bundle(&bundle).unwrap();
    let mut closed = opens(&path, &anna);
    let first = closed.takes(&named("a.txt"), Counts::Yes, &mut &b"first"[..]);
    first.unwrap();
    let whole = std::fs::read(&path).unwrap().len();
    let second = closed.takes(&named("b.txt"), Counts::Yes, &mut &b"second"[..]);
    second.unwrap();
    drop(closed);
    let both = std::fs::read(&path).unwrap();

    let a = ("a.txt".to_string(), b"first".to_vec());
    let b = ("b.txt".to_string(), b"second".to_vec());
    for cut in [whole + 1, whole + HEAD, whole + 2000, both.len() - 8] {
        // A disk can also leave zeros where the bytes should be.
        let mut zeros = both.clone();
        zeros[cut..].fill(0);
        for left in [both[..cut].to_vec(), zeros] {
            std::fs::write(&path, left).unwrap();
            let mut closed = opens(&path, &anna);
            assert_eq!(closed.files(), 1, "cut at {cut}");
            let again = closed.takes(&named("b.txt"), Counts::Yes, &mut &b"second"[..]);
            again.unwrap();
            drop(closed);
            let anna = StrongKeys::from_bundle(&bundle).unwrap();
            let mut sealed = Sealed::open(&path, OF, vec![anna]).unwrap();
            assert_eq!(all(&mut sealed), [a.clone(), b.clone()], "cut at {cut}");
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

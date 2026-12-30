use std::collections::BTreeMap;

use azlin_keys::SeededEntropy;
use azlin_linkkit::{
    list::Source,
    page::NewKeys,
    testing::{form_of_a_later_version, shared, Packs, PIECE},
};
use azul_crypto::rng::testing::SeqRng;

use super::*;

/// A link to a bucket with packs, its sealed list, and the packs.
struct Bucket {
    link: PageLink,
    sealed: Vec<u8>,
    packs: Packs,
}

fn address(pack: &str) -> String {
    format!("https://bucket.example.org/{pack}?signature=f00d")
}

fn bucket(files: &[(&str, &[u8])], password: Option<&str>) -> Bucket {
    changed_bucket(files, password, |_| {})
}

/// `change` is what another program would have written into the list.
fn changed_bucket(files: &[(&str, &[u8])], password: Option<&str>, change: impl FnOnce(&mut SharedList)) -> Bucket {
    let mut entropy = SeededEntropy::from_u64(1);
    let keys = NewKeys::new(password, &mut SeqRng::counting(1, 4096)).unwrap();
    let (mut list, packs) = shared(files, &mut entropy);
    let addresses: BTreeMap<_, _> = packs.keys().map(|pack| (*pack, address(&pack.to_string()))).collect();
    list.source = Source::Bucket(addresses);
    change(&mut list);
    let sealed = list.seal(&keys.list_key, &mut entropy).unwrap().into_bytes();
    Bucket { link: keys.link("https://bucket.example.org/list", false), sealed, packs }
}

impl Bucket {
    fn open(&self, password: Option<&str>) -> Result<List, Why> {
        List::open(&self.link, password, &self.sealed)
    }

    fn pack(&self, at: &str) -> &[u8] {
        self.packs.iter().find(|(pack, _)| address(&pack.to_string()) == at).map(|(_, bytes)| bytes.as_slice()).unwrap()
    }
}

/// Reads a file as the page does. `fetch` answers from which byte on it has something, and the bytes.
fn read(file: &mut File, fetch: impl Fn(&str, u64, u64) -> (u64, Vec<u8>)) -> Result<Vec<u8>, Why> {
    let mut out = Vec::new();
    for _ in 0..1000 {
        match file.step()? {
            Step::Fetch { address, from, len, object } => {
                let (from, bytes) = fetch(&address, from, len);
                assert!(bytes.len() as u64 <= object);
                file.feed(from, bytes);
            }
            Step::Ask(need) => panic!("a bucket is not asked: {need:?}"),
            Step::Bytes(bytes) => out.extend(bytes),
            Step::Whole => return Ok(out),
        }
    }
    panic!("it never ends")
}

#[test]
fn the_files_of_a_bucket_with_packs_come_out_as_they_went_in() {
    let long: Vec<u8> = (0..3 * PIECE + 7).map(|n| (n % 251) as u8).collect();
    let bucket = bucket(&[("in/long.bin", &long), ("in/empty", b""), ("in/a.txt", b"hello")], None);
    let list = bucket.open(None).unwrap();
    let json = list.to_json();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap(),
        json!({ "ends": null, "files": [
            { "name": "in/long.bin", "size": long.len() }, { "name": "in/empty", "size": 0 }, { "name": "in/a.txt", "size": 5 },
        ] })
    );
    assert!(!json.contains("bucket.example.org"), "the page shows no address: {json}");
    for (index, bytes) in [long.as_slice(), b"", b"hello"].into_iter().enumerate() {
        let part = |at: &str, from: u64, len: u64| (from, bucket.pack(at)[from as usize..(from + len) as usize].to_vec());
        assert!(read(&mut list.read(index).unwrap(), part).unwrap() == bytes);
        // A server that knows no ranges.
        let whole = |at: &str, _: u64, _: u64| (0, bucket.pack(at).to_vec());
        assert!(read(&mut list.read(index).unwrap(), whole).unwrap() == bytes);
    }
    assert!(list.read(3).is_none());
}

#[test]
fn a_changed_piece_is_never_shown() {
    let bucket = bucket(&[("a.txt", b"hello"), ("b.txt", b"other")], None);
    let list = bucket.open(None).unwrap();
    let mut file = list.read(0).unwrap();
    let changed = |at: &str, from: u64, len: u64| {
        let mut bytes = bucket.pack(at)[from as usize..(from + len) as usize].to_vec();
        bytes[30] ^= 1;
        (from, bytes)
    };
    assert_eq!(read(&mut file, changed), Err(Why::Changed));
    assert_eq!(file.step(), Err(Why::Changed), "and it stays so");
    let short = |at: &str, from: u64, len: u64| (from, bucket.pack(at)[from as usize..(from + len / 2) as usize].to_vec());
    assert_eq!(read(&mut list.read(0).unwrap(), short), Err(Why::Changed));
    let elsewhere = |at: &str, from: u64, len: u64| (from + len, bucket.pack(at)[from as usize..].to_vec());
    assert_eq!(read(&mut list.read(0).unwrap(), elsewhere), Err(Why::Changed));
}

/// The file is not damaged: the person may open it with another program, or with this page once it is loaded anew.
#[test]
fn a_file_of_a_later_version_is_not_called_damaged() {
    let bucket = changed_bucket(&[("photo.jpg", b"a photo in another form")], None, |list| {
        list.files[0].transform = Some(form_of_a_later_version(23));
    });
    let list = bucket.open(None).unwrap();
    let mut file = list.read(0).unwrap();
    let part = |at: &str, from: u64, len: u64| (from, bucket.pack(at)[from as usize..(from + len) as usize].to_vec());
    assert_eq!(read(&mut file, part), Err(Why::Newer));
    assert_eq!(file.step(), Err(Why::Newer), "and it stays so");
}

#[test]
fn a_list_with_packs_opens_with_its_password_only() {
    let bucket = bucket(&[("a.txt", b"hello")], Some("apfel baum"));
    assert!(bucket.open(Some("apfel baum")).is_ok());
    for wrong in [None, Some("birne baum")] {
        assert_eq!(bucket.open(wrong).err(), Some(Why::Closed));
    }
    let cut = List::open(&bucket.link, Some("apfel baum"), &bucket.sealed[..100]);
    assert_eq!(cut.err(), Some(Why::Closed));
}

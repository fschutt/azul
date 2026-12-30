use std::sync::Arc;

use azcloud_kit::page_links::{make, Signs, Wish};
use azlin_linkkit::page::PageLink;
use azul_storage::{
    crypto::{share::manifest_key, DriveKey},
    encrypted::{EncryptedDrive, MemoryIndex},
    meta::MemoryBucket,
    sharing::Presigner,
    time::now_unix,
    Drive, DriveError,
};

use super::*;
use crate::files::List;

/// The address of an object is its key: the test fetches it from the bucket.
struct Keys;

impl Presigner for Keys {
    fn presigned_get(&self, key: &str, _secs: u64) -> Result<String, DriveError> {
        Ok(key.to_string())
    }
}

pub(crate) struct Lab {
    pub(crate) bucket: Arc<dyn Drive>,
    drive: EncryptedDrive<Arc<dyn Drive>>,
}

impl Lab {
    pub(crate) fn new(files: &[(&str, &[u8])]) -> Lab {
        let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
        let drive = EncryptedDrive::new(Arc::clone(&bucket), DriveKey::generate().unwrap(), Arc::new(MemoryIndex::new()));
        for (path, bytes) in files {
            drive.put(path, bytes).unwrap();
        }
        Lab { bucket, drive }
    }

    /// The part of a new link behind the `#`.
    pub(crate) fn link(&self, path: &str, password: Option<&str>) -> String {
        let wish = Wish { paths: &[path], ends: now_unix() + 3600, password, signer: None };
        let made = make(&self.drive, Signs::Storage(&Keys), "https://drive.example.test/open/", &wish).unwrap();
        made.url.split_once('#').unwrap().1.to_string()
    }

    fn open(&self, link: &str, password: Option<&str>) -> Result<Opened, Why> {
        let link = PageLink::parse(link).unwrap();
        open(&link, password, &self.bucket.get(&link.list).unwrap())
    }
}

fn open(link: &PageLink, password: Option<&str>, list: &[u8]) -> Result<Opened, Why> {
    match List::open(link, password, list)? {
        List::Objects(opened) => Ok(opened),
        List::Packs(_) => panic!("this drive has an object for each file"),
    }
}

/// Bytes that no compression makes smaller.
pub(crate) fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Reads a file as the page does. `fetch` answers the bytes from..from + len of the sealed object.
fn read(opened: &Opened, index: usize, fetch: impl Fn(u64, u64) -> Vec<u8>) -> Result<(Vec<u8>, usize), Why> {
    let mut reading = opened.read(index).unwrap();
    let (mut out, mut fetched) = (Vec::new(), 0);
    for _ in 0..1000 {
        match reading.step()? {
            Step::Needs { from, len, .. } => {
                fetched += 1;
                reading.feed(from, fetch(from, len));
            }
            Step::Bytes(bytes) => out.extend(bytes),
            Step::Whole => return Ok((out, fetched)),
        }
    }
    panic!("it never ends")
}

fn sealed(lab: &Lab, opened: &Opened, index: usize) -> Vec<u8> {
    lab.bucket.get(opened.manifest.entries[index].url.as_deref().unwrap()).unwrap()
}

fn part(bytes: &[u8], from: u64, len: u64) -> Vec<u8> {
    bytes[from as usize..(from + len) as usize].to_vec()
}

#[test]
fn a_file_of_any_size_comes_out_as_it_went_in() {
    let text: Vec<u8> = "a line that is there many times\n".repeat(400_000).into_bytes();
    let big = noise(3 * PIECE as usize + 12_345);
    let exact = noise(2 * PIECE as usize);
    let files: [(&str, &[u8]); 5] = [("in/big.bin", &big), ("in/empty", b""), ("in/exact.bin", &exact), ("in/small.txt", b"small"), ("in/text.txt", &text)];
    let lab = Lab::new(&files);
    let opened = lab.open(&lab.link("in/", None), None).unwrap();
    let list: serde_json::Value = serde_json::from_str(&opened.to_json()).unwrap();
    let names: Vec<&str> = list["files"].as_array().unwrap().iter().map(|file| file["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 5);
    assert!(list["ends"].as_u64().unwrap() > now_unix());
    for (path, bytes) in files {
        let index = names.iter().position(|name| *name == path).unwrap();
        assert_eq!(list["files"][index]["size"], bytes.len());
        let object = sealed(&lab, &opened, index);
        let (out, fetched) = read(&opened, index, |from, len| part(&object, from, len)).unwrap();
        assert!(out == bytes, "{path}");
        assert_eq!(fetched == 1, (object.len() as u64) <= WHOLE, "{path}: {fetched} requests for {}", object.len());
        // A server that knows no ranges sends the whole object, once.
        let mut reading = opened.read(index).unwrap();
        let (mut out, mut sent) = (Vec::new(), 0);
        loop {
            match reading.step().unwrap() {
                Step::Needs { object: len, .. } => {
                    assert_eq!(len, object.len() as u64);
                    sent += 1;
                    reading.feed(0, object.clone());
                }
                Step::Bytes(bytes) => out.extend(bytes),
                Step::Whole => break,
            }
        }
        assert!(out == bytes && sent == 1, "{path}: sent {sent} times");
    }
}

#[test]
fn a_changed_file_is_never_whole() {
    let big = noise(2 * PIECE as usize + 9);
    let lab = Lab::new(&[("in/a.bin", &big), ("in/b.txt", b"b"), ("in/c.txt", b"c")]);
    let opened = lab.open(&lab.link("in/", None), None).unwrap();
    let place = |name: &str| opened.names.iter().position(|n| n == name).unwrap();
    for name in ["in/a.bin", "in/b.txt"] {
        let index = place(name);
        let object = sealed(&lab, &opened, index);
        // A byte in the head, in the middle, at the end; and one that nothing uses may change unseen.
        for at in [0, 60, 200, 4096 + 5, object.len() / 2, object.len() - 1] {
            let mut changed = object.clone();
            changed[at] ^= 1;
            assert_eq!(read(&opened, index, |from, len| part(&changed, from, len)).unwrap_err(), Why::Changed, "{name}: byte {at}");
        }
        assert_eq!(read(&opened, index, |from, len| part(&object, from, len / 2)).map(|_| ()).unwrap_err(), Why::Changed);
    }
    // Another file of the same link in its place.
    let other = sealed(&lab, &opened, place("in/c.txt"));
    assert!(read(&opened, place("in/b.txt"), |_, _| other.clone()).is_err());
    assert!(opened.read(3).is_none());
}

#[test]
fn a_list_opens_only_with_its_link_and_its_password() {
    let lab = Lab::new(&[("a.txt", b"a"), ("b.txt", b"b")]);
    let (one, two) = (lab.link("a.txt", None), lab.link("b.txt", Some("apfel baum")));
    assert!(lab.open(&one, None).is_ok());
    assert!(lab.open(&two, Some("apfel baum")).is_ok());
    for (link, password) in [(&two, None), (&two, Some("birne baum")), (&two, Some(""))] {
        assert_eq!(lab.open(link, password).err(), Some(Why::Closed));
    }
    // The key of one link and the list of another, a changed list, no list.
    let (a, b) = (PageLink::parse(&one).unwrap(), PageLink::parse(&two).unwrap());
    let list = lab.bucket.get(&a.list).unwrap();
    let mut changed = list.clone();
    changed[100] ^= 1;
    for bytes in [lab.bucket.get(&b.list).unwrap(), changed, list[..40].to_vec(), Vec::new(), b"<Error>".to_vec()] {
        assert_eq!(open(&a, None, &bytes).err(), Some(Why::Closed));
    }
    let id = azul_storage::crypto::ShareKey::from_bytes(*a.list_key(None).unwrap()).id();
    assert_eq!(a.list, manifest_key(&id));
}

#[test]
fn a_list_has_as_many_files_as_a_link_may_have() {
    assert_eq!(FILES_MAX, azcloud_kit::page_links::FILES_MAX);
}

#[test]
fn a_zip_gets_the_sum_that_zip_programs_expect() {
    assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
    assert_eq!(crc32(0, b""), 0);
}

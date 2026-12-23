use std::sync::{Arc, Mutex};

use azul_storage::{
    crypto::{share::manifest_key, DriveKey},
    encrypted::MemoryIndex,
    meta::MemoryBucket,
    sharing::{open_share, open_shared_entry},
};

use super::*;

const PAGE: &str = "https://drive.example.test/open/";

/// Signs addresses and knows which.
#[derive(Default)]
struct Notes(Mutex<Vec<(String, u64)>>);

impl Presigner for Notes {
    fn presigned_get(&self, key: &str, secs: u64) -> Result<String, DriveError> {
        self.0.lock().unwrap().push((key.to_string(), secs));
        Ok(format!("https://s3.example.test/{key}?X-Amz-Signature=f00"))
    }
}

struct Lab {
    bucket: Arc<dyn Drive>,
    drive: EncryptedDrive<Arc<dyn Drive>>,
    signs: Notes,
}

impl Lab {
    fn new() -> Lab {
        let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
        let drive = EncryptedDrive::new(Arc::clone(&bucket), DriveKey::generate().unwrap(), Arc::new(MemoryIndex::new()));
        for (path, text) in [("in/a.txt", "a"), ("in/deep/b.txt", "bb"), ("c.txt", "ccc")] {
            drive.put(path, text.as_bytes()).unwrap();
        }
        Lab { bucket, drive, signs: Notes::default() }
    }
    fn make(&self, paths: &[&str], password: Option<&str>) -> Result<MyLink, DriveError> {
        make(&self.drive, Signs::Storage(&self.signs), PAGE, &Wish { paths, ends: now_unix() + 3600, password, signer: Some("AZ7KEY") })
    }
}

#[test]
fn a_link_opens_its_files_with_nothing_but_the_link() {
    let lab = Lab::new();
    let made = lab.make(&["in/", "c.txt"], None).unwrap();
    assert_eq!((made.files, made.bytes, made.password, made.since), (3, 6, false, Since::Same));
    assert!(made.url.starts_with("https://drive.example.test/open/#m="));
    let (list, key) = open_key(&made.url, None).unwrap();
    assert_eq!(list, format!("https://s3.example.test/{}?X-Amz-Signature=f00", manifest_key(&key.id())));
    let manifest = open_share(lab.bucket.as_ref(), &key).unwrap();
    let mut found: Vec<_> = manifest
        .entries
        .iter()
        .map(|entry| {
            assert!(entry.url.as_deref().unwrap().contains(&entry.object.bucket_key()));
            let bytes = lab.bucket.get(&entry.object.bucket_key()).unwrap();
            (entry.name.clone(), String::from_utf8(open_shared_entry(&bytes, entry, &key).unwrap()).unwrap())
        })
        .collect();
    found.sort();
    assert_eq!(found, [("c.txt", "ccc"), ("in/a.txt", "a"), ("in/deep/b.txt", "bb")].map(|(a, b)| (a.to_string(), b.to_string())));
    assert!(lab.signs.0.lock().unwrap().iter().all(|(_, secs)| *secs <= 3600));
    // The bucket holds no name, no path and nothing of the link.
    for object in azul_storage::ops::list_all(lab.bucket.as_ref(), "").unwrap() {
        let bytes = lab.bucket.get(&object.key).unwrap();
        for secret in ["deep", "example.test", made.url.rsplit_once("&k=").unwrap().1] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} in {}", object.key);
        }
    }
}

#[test]
fn without_its_password_a_link_opens_nothing() {
    let lab = Lab::new();
    let made = lab.make(&["c.txt"], Some("apfel baum")).unwrap();
    assert!(made.password && !made.url.contains("apfel"));
    assert!(open_key(&made.url, None).is_err());
    let (_, wrong) = open_key(&made.url, Some("birne baum")).unwrap();
    assert!(open_share(lab.bucket.as_ref(), &wrong).is_err());
    let (_, right) = open_key(&made.url, Some("apfel baum")).unwrap();
    assert_eq!(open_share(lab.bucket.as_ref(), &right).unwrap().entries.len(), 1);
    let said = lab.make(&["c.txt"], Some("short")).unwrap_err().to_string();
    assert!(said.contains("at least 8"), "{said}");
    let wish = Wish { paths: &["c.txt"], ends: 1, password: Some("apfel baum"), signer: None };
    assert!(!format!("{wish:?}").contains("apfel"));
    assert_eq!(count(lab.bucket.as_ref()).unwrap(), 1, "a refused link leaves nothing behind");
}

#[test]
fn the_owner_sees_the_links_and_what_became_of_the_files() {
    let lab = Lab::new();
    assert!(mine(&lab.drive).unwrap().is_empty());
    let file = lab.make(&["c.txt"], None).unwrap();
    let folder = lab.make(&["in/deep/"], Some("apfel baum")).unwrap();
    assert!(mine(&lab.drive).unwrap().iter().all(|link| link.signer.as_deref() == Some("AZ7KEY")));
    let see = || {
        let mut all = mine(&lab.drive).unwrap();
        all.sort_by_key(|link| link.files + u64::from(link.password) * 10);
        all.into_iter().map(|link| (link.id, link.since)).collect::<Vec<_>>()
    };
    assert_eq!(see(), [(file.id.clone(), Since::Same), (folder.id.clone(), Since::Same)]);
    assert_eq!(*mine(&lab.drive).unwrap().iter().find(|link| link.id == file.id).unwrap().url, *file.url);
    lab.drive.put("c.txt", b"another one").unwrap();
    lab.drive.delete("in/deep/b.txt").unwrap();
    assert_eq!(see(), [(file.id.clone(), Since::Changed), (folder.id.clone(), Since::Gone)]);
    lab.drive.delete("c.txt").unwrap();
    assert_eq!(see()[0].1, Since::Gone);
}

#[test]
fn a_link_that_is_stopped_or_over_opens_nothing_and_is_in_no_list() {
    let lab = Lab::new();
    let made = lab.make(&["c.txt"], None).unwrap();
    let (_, key) = open_key(&made.url, None).unwrap();
    stop(lab.bucket.as_ref(), &made.id).unwrap();
    stop(lab.bucket.as_ref(), &made.id).unwrap();
    assert!(open_share(lab.bucket.as_ref(), &key).is_err());
    assert!(mine(&lab.drive).unwrap().is_empty());
    assert!(stop(lab.bucket.as_ref(), "../../x").is_err());

    for path in ["c.txt", "in/"] {
        lab.make(&[path], None).unwrap();
    }
    assert_eq!(stop_all(lab.bucket.as_ref()).unwrap(), 2);
    assert_eq!((mine(&lab.drive).unwrap().len(), count(lab.bucket.as_ref()).unwrap()), (0, 0));

    // One that is over: out of the list as soon as it is over on every clock, and its list goes after a while.
    let made = lab.make(&["c.txt"], None).unwrap();
    let id = KeyId::from_hex(&made.id).unwrap();
    for (ago, left) in [(CLOCKS_SECS + 10, 1), (2 * SWEEP_SECS, 0)] {
        let kept = Kept {
            v: 1,
            url: made.url.to_string(),
            paths: made.paths.clone(),
            files: 1,
            bytes: 3,
            made: 1,
            ends: now_unix() - ago,
            password: false,
            hash: None,
            signer: None,
            key_ends: None,
            served: false,
        };
        share_records::keep(&lab.drive, &id, &serde_json::to_vec(&kept).unwrap()).unwrap();
        assert!(mine(&lab.drive).unwrap().is_empty());
        assert_eq!(count(lab.bucket.as_ref()).unwrap(), left, "{ago} s ago");
    }
}

/// Between the two halves of an end the owner still sees the link, and nobody else opens it.
#[test]
fn a_link_that_is_closed_stays_until_its_key_is_ended() {
    let lab = Lab::new();
    let made = lab.make(&["c.txt"], None).unwrap();
    let (_, key) = open_key(&made.url, None).unwrap();
    close(lab.bucket.as_ref(), &made.id).unwrap();
    close(lab.bucket.as_ref(), &made.id).unwrap();
    assert!(open_share(lab.bucket.as_ref(), &key).is_err());
    let seen = mine(&lab.drive).unwrap();
    assert_eq!((seen.len(), seen[0].closing, seen[0].signer.as_deref()), (1, true, Some("AZ7KEY")));
    stop(lab.bucket.as_ref(), &made.id).unwrap();
    assert!(mine(&lab.drive).unwrap().is_empty());
    // One without a key of its own has nothing left to end.
    let wish = Wish { paths: &["c.txt"], ends: now_unix() + 60, password: None, signer: None };
    let made = make(&lab.drive, Signs::Storage(&lab.signs), PAGE, &wish).unwrap();
    close_all(lab.bucket.as_ref()).unwrap();
    assert!(mine(&lab.drive).unwrap().is_empty());
    assert!(!lab.bucket.head(&share_records::record_key(&KeyId::from_hex(&made.id).unwrap())).is_ok());
}

/// A link of an hour has a key that works for a day: whoever looks can end it, and later it is swept.
#[test]
fn a_link_that_is_over_names_its_key_until_the_key_is_over_too() {
    let lab = Lab::new();
    let made = lab.make(&["c.txt"], None).unwrap();
    assert!(over(&lab.drive).unwrap().is_empty());
    let id = KeyId::from_hex(&made.id).unwrap();
    // The first: the clock of this device may be ahead, and the link may still work.
    for (ago, shown, named) in [(10, true, false), (CLOCKS_SECS + 10, false, true), (2 * SWEEP_SECS, false, true), (KEY_SWEEP_SECS + 10, false, false)] {
        let record = share_records::all(&lab.drive).unwrap().pop().unwrap().1;
        let mut kept: Kept = serde_json::from_slice(&record).unwrap();
        kept.ends = now_unix() - ago;
        keep(&lab.drive, &id, &kept).unwrap();
        assert_eq!(mine(&lab.drive).unwrap().len(), usize::from(shown), "{ago} s ago");
        let wanted: Vec<_> = named.then(|| (String::from("AZ7KEY"), made.id.clone())).into_iter().collect();
        assert_eq!(over(&lab.drive).unwrap(), wanted, "{ago} s ago");
    }
    assert_eq!(count(lab.bucket.as_ref()).unwrap(), 0);
}

#[test]
fn what_is_no_link_is_refused_and_leaves_nothing_behind() {
    let lab = Lab::new();
    lab.drive.create_folder("empty/").unwrap();
    assert!(matches!(lab.make(&["none.txt"], None), Err(DriveError::NotFound { .. })));
    assert!(matches!(lab.make(&["empty/"], None), Err(DriveError::NotFound { .. })));
    for ends in [0, now_unix() - 5, now_unix() + MAX_PRESIGNED_SECS + 100] {
        let wish = Wish { paths: &["c.txt"], ends, password: None, signer: None };
        assert!(matches!(make(&lab.drive, Signs::Storage(&lab.signs), PAGE, &wish), Err(DriveError::InvalidConfig(_))));
    }
    let wish = Wish { paths: &["c.txt"], ends: now_unix() + 60, password: None, signer: None };
    assert!(make(&lab.drive, Signs::Storage(&lab.signs), "https://x/#a", &wish).is_err());
    assert_eq!(count(lab.bucket.as_ref()).unwrap(), 0);
}

/// The app can be killed between the key and the link: a day later the key is given back, and never one that a link
/// still needs.
#[test]
fn a_key_whose_link_never_came_is_named_a_day_later() {
    let lab = Lab::new();
    let year = now_unix() + 366 * 86_400;
    let note = promise(&lab.drive, "AZ7LOST", year).unwrap();
    let kept = promise(&lab.drive, "AZ7KEY", year).unwrap();
    let made = lab.make(&["c.txt"], None).unwrap();
    let shown = || mine(&lab.drive).unwrap().into_iter().map(|link| link.id).collect::<Vec<_>>();
    assert_eq!((shown(), over(&lab.drive).unwrap()), (vec![made.id.clone()], vec![]));
    for id in [&note, &kept] {
        let id = KeyId::from_hex(id).unwrap();
        let mut old: Kept = serde_json::from_slice(&share_records::one(&lab.drive, &id).unwrap().unwrap()).unwrap();
        old.ends = now_unix() - CLOCKS_SECS - 1;
        keep(&lab.drive, &id, &old).unwrap();
    }
    assert_eq!(over(&lab.drive).unwrap(), [(String::from("AZ7LOST"), note.clone())]);
    assert_eq!(shown(), [made.id.clone()]);
    let all = ids(lab.bucket.as_ref()).unwrap();
    assert!(all.len() == 3 && [&note, &kept, &made.id].iter().all(|id| all.contains(id)));
    assert_eq!(signer(&lab.drive, &note).unwrap().as_deref(), Some("AZ7LOST"));
    // The key could not be taken back for a week: the note stays as long as the key works, and goes after it.
    let id = KeyId::from_hex(&note).unwrap();
    let mut old: Kept = serde_json::from_slice(&share_records::one(&lab.drive, &id).unwrap().unwrap()).unwrap();
    old.ends = now_unix() - 7 * 86_400;
    keep(&lab.drive, &id, &old).unwrap();
    assert_eq!(shown(), [made.id.clone()]);
    assert_eq!(over(&lab.drive).unwrap(), [(String::from("AZ7LOST"), note.clone())]);
    old.key_ends = Some(now_unix() - CLOCKS_SECS - 1);
    keep(&lab.drive, &id, &old).unwrap();
    assert_eq!(shown(), [made.id.clone()]);
    assert_eq!(over(&lab.drive).unwrap(), []);
}

/// It is counted before anything is done: each small file of a link gets an object of its own.
#[test]
fn more_than_a_browser_takes_is_refused_before_any_work() {
    let lab = Lab::new();
    for n in 0..=FILES_MAX {
        lab.drive.put(&format!("many/{n}"), b"").unwrap();
    }
    let before = azul_storage::ops::list_all(lab.bucket.as_ref(), "").unwrap().len();
    assert!(!fits(&lab.drive, &["many/"]).unwrap() && fits(&lab.drive, &["in/", "c.txt"]).unwrap());
    assert!(matches!(lab.make(&["many/"], None), Err(DriveError::InvalidConfig(_))));
    assert_eq!(azul_storage::ops::list_all(lab.bucket.as_ref(), "").unwrap().len(), before);
}

/// A link that a server signs: no address stands in it, only passes that open its own files.
#[test]
fn a_link_of_a_server_has_passes_and_no_addresses() {
    let lab = Lab::new();
    let asked = Mutex::new(String::new());
    let ask = |list: &str| {
        *asked.lock().unwrap() = list.to_string();
        Ok(LinkTicket::new(format!("https://token.example.test/l/{list}"), [7; 32]))
    };
    let wish = Wish { paths: &["in/", "c.txt"], ends: now_unix() + 300 * 86_400, password: None, signer: Some("AZ7KEY") };
    let made = make(&lab.drive, Signs::Server(&ask), PAGE, &wish).unwrap();
    assert!(made.served && made.url.contains("#l=https%3A%2F%2Ftoken.example.test%2Fl%2F"), "{}", made.url.as_str());
    let (server, key) = open_key(&made.url, None).unwrap();
    let list = asked.lock().unwrap().clone();
    assert_eq!((server, key.id().to_hex(), made.id.clone()), (format!("https://token.example.test/l/{list}"), list.clone(), list));
    for entry in open_share(lab.bucket.as_ref(), &key).unwrap().entries {
        let object = entry.object.bucket_key();
        let mac = azul_crypto::kdf::mac_sha256(&[7; 32], object.as_bytes()).unwrap();
        // The token server computes the same (iso/crates/azlin-token, links.rs).
        assert_eq!(entry.url.unwrap(), format!("pass:{}:{object}", crate::account::b64url(&mac[..16])));
    }
    assert!(mine(&lab.drive).unwrap()[0].served);
    // Longer than its key can last, and what the storage signs only for days.
    let wish = Wish { ends: now_unix() + 367 * 86_400, ..wish };
    assert!(make(&lab.drive, Signs::Server(&ask), PAGE, &wish).is_err());
    let wish = Wish { ends: now_unix() + 8 * 86_400, ..wish };
    assert!(make(&lab.drive, Signs::Storage(&lab.signs), PAGE, &wish).is_err());
    let refused = |_: &str| Err(DriveError::Denied { message: "no".into() });
    assert!(make(&lab.drive, Signs::Server(&refused), PAGE, &wish).is_err());
    assert_eq!(count(lab.bucket.as_ref()).unwrap(), 1, "what fails leaves nothing");
}

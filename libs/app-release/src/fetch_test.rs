//! The download from sources that fail in every way.

use std::{collections::BTreeMap, sync::Mutex};

use azul_storage::testing::TempDir;

use super::*;
use crate::{list::Form, testkit::file};

/// How a server answers for one address.
#[derive(Clone)]
enum Server {
    /// Knows `Range`.
    Good(Vec<u8>),
    /// Sends the whole file whatever was asked, and nothing to a call that takes less.
    NoRange(Vec<u8>),
    Status(u16),
    Down,
    /// Breaks off after this many answers, then is away.
    Breaks(Vec<u8>, usize),
    /// Fails this many times, then is good.
    Shaky(Vec<u8>, usize),
    /// Says it sent another part than it did.
    WrongPart(Vec<u8>),
}

#[derive(Default)]
struct Web {
    servers: BTreeMap<String, Server>,
    calls: Mutex<Vec<(String, String)>>,
}

impl Web {
    fn with(servers: &[(&str, Server)]) -> Web {
        Web {
            servers: servers
                .iter()
                .map(|(url, s)| ((*url).to_string(), s.clone()))
                .collect(),
            calls: Mutex::default(),
        }
    }

    fn asked(&self, url: &str) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(u, _)| u == url)
            .map(|(_, range)| range.clone())
            .collect()
    }
}

fn part(bytes: &[u8], range: &str, shift: u64) -> HttpReply {
    let (start, end) = range
        .strip_prefix("bytes=")
        .unwrap()
        .split_once('-')
        .unwrap();
    let (start, end): (usize, usize) = (
        start.parse().unwrap(),
        end.parse::<usize>().unwrap().min(bytes.len() - 1),
    );
    HttpReply {
        status: 206,
        headers: vec![(
            "Content-Range".into(),
            format!(
                "bytes {}-{}/{}",
                start as u64 + shift,
                end as u64 + shift,
                bytes.len()
            ),
        )],
        body: bytes[start..=end].to_vec(),
    }
}

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let range = call
            .headers
            .iter()
            .find(|(k, _)| k == "Range")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let before = self.asked(&call.url).len();
        self.calls
            .lock()
            .unwrap()
            .push((call.url.clone(), range.clone()));
        let whole = |bytes: &[u8]| HttpReply {
            status: 200,
            body: bytes.to_vec(),
            ..HttpReply::default()
        };
        let reply = match self.servers.get(&call.url) {
            None | Some(Server::Down) => return Err("the connection was refused".into()),
            Some(Server::Status(status)) => HttpReply {
                status: *status,
                ..HttpReply::default()
            },
            Some(Server::NoRange(bytes)) => whole(bytes),
            Some(Server::Breaks(_, after)) if before >= *after => {
                return Err("the connection was lost".into())
            }
            Some(Server::Shaky(_, times)) if before < *times => HttpReply {
                status: 503,
                ..HttpReply::default()
            },
            Some(Server::WrongPart(_)) if range.is_empty() => HttpReply {
                status: 400,
                ..HttpReply::default()
            },
            Some(Server::WrongPart(bytes)) => part(bytes, &range, 1),
            Some(Server::Good(bytes) | Server::Breaks(bytes, _) | Server::Shaky(bytes, _))
                if range.is_empty() =>
            {
                whole(bytes)
            }
            Some(Server::Good(bytes) | Server::Breaks(bytes, _) | Server::Shaky(bytes, _)) => {
                part(bytes, &range, 0)
            }
        };
        if reply.body.len() as u64 > call.budget().max_answer {
            return Err("the answer is larger than allowed".into());
        }
        Ok(reply)
    }
}

/// Two and a half parts.
fn bytes() -> Vec<u8> {
    (0..PART * 5 / 2).map(|i| (i * 31 % 251) as u8).collect()
}

fn wanted(bytes: &[u8]) -> ReleaseFile {
    file("linux-x86_64", Form::Package, bytes, "AzWriter")
}

fn fetch(web: &Web, file: &ReleaseFile, urls: &[&str], folder: &Path) -> Result<PathBuf, Refusal> {
    let urls: Vec<String> = urls.iter().map(ToString::to_string).collect();
    Fetcher::new(web).without_pauses().file(file, &urls, folder)
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "download.lock")
        .collect();
    names.sort();
    names
}

#[test]
fn a_file_comes_in_parts_and_is_not_fetched_twice() {
    let (dir, bytes) = (TempDir::new("fetch"), bytes());
    let web = Web::with(&[("a", Server::Good(bytes.clone()))]);
    let path = fetch(&web, &wanted(&bytes), &["a", "b"], dir.path()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(web.asked("a").len(), 3);
    assert_eq!(
        web.asked("a")[2],
        format!("bytes={}-{}", 2 * PART, bytes.len() - 1)
    );
    fetch(&web, &wanted(&bytes), &["a", "b"], dir.path()).unwrap();
    assert_eq!(web.asked("a").len(), 3, "it was there");
    // a kept file that was changed is not used
    std::fs::write(&path, b"other").unwrap();
    fetch(&web, &wanted(&bytes), &["a"], dir.path()).unwrap();
    assert_eq!(
        (std::fs::read(&path).unwrap() == bytes, web.asked("a").len()),
        (true, 6)
    );
    assert!(web.asked("b").is_empty());
}

#[test]
fn a_download_goes_on_where_it_stopped_at_the_next_source_too() {
    let (dir, bytes) = (TempDir::new("fetch-resume"), bytes());
    let web = Web::with(&[
        ("a", Server::Breaks(bytes.clone(), 2)),
        ("b", Server::Good(bytes.clone())),
    ]);
    let refused = fetch(&web, &wanted(&bytes), &["a"], dir.path()).unwrap_err();
    assert_eq!(refused.why, Why::Offline);
    assert_eq!(
        std::fs::metadata(dir.path().join(&names(dir.path())[0]))
            .unwrap()
            .len(),
        2 * PART
    );
    let path = fetch(&web, &wanted(&bytes), &["a", "b"], dir.path()).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(
        web.asked("b"),
        [format!("bytes={}-{}", 2 * PART, bytes.len() - 1)]
    );
}

/// The app and AzWorkspace fetch the same version at the same time.
#[test]
fn two_downloads_at_once_do_not_spoil_each_other() {
    let bytes = bytes();
    for _ in 0..4 {
        let (dir, web) = (
            TempDir::new("fetch-two"),
            Web::with(&[("a", Server::Good(bytes.clone()))]),
        );
        std::thread::scope(|threads| {
            for _ in 0..3 {
                threads.spawn(|| {
                    let path = fetch(&web, &wanted(&bytes), &["a"], dir.path()).unwrap();
                    assert!(std::fs::read(path).unwrap() == bytes);
                });
            }
        });
        assert_eq!(web.asked("a").len(), 3, "it was fetched once");
    }
}

#[test]
fn every_source_that_fails_is_passed_over() {
    let bytes = bytes();
    let mut lie = bytes.clone();
    lie[5] ^= 1;
    let mut lies_later = bytes.clone();
    lies_later[PART as usize + 5] ^= 1;
    for (what, server, alone) in [
        ("away", Server::Down, Why::Offline),
        ("not found", Server::Status(404), Why::Offline),
        ("broken", Server::Status(500), Why::Offline),
        ("no longer there", Server::Status(410), Why::Offline),
        ("another file", Server::Good(lie), Why::Damaged),
        (
            "another second part",
            Server::Good(lies_later),
            Why::Damaged,
        ),
        (
            "a file that was cut off",
            Server::Good(bytes[..bytes.len() - 7].to_vec()),
            Why::Offline,
        ),
        (
            "an older, longer file",
            Server::Good([&bytes[..], b"more"].concat()),
            Why::Offline,
        ),
        (
            "another part than it says",
            Server::WrongPart(bytes.clone()),
            Why::Offline,
        ),
        (
            "a page of a hotel",
            Server::NoRange(b"<html>".to_vec()),
            Why::Offline,
        ),
    ] {
        let dir = TempDir::new("fetch-fails");
        let web = Web::with(&[("a", server), ("b", Server::Good(bytes.clone()))]);
        assert_eq!(
            fetch(&web, &wanted(&bytes), &["a"], dir.path())
                .unwrap_err()
                .why,
            alone,
            "{what}"
        );
        let path = fetch(&web, &wanted(&bytes), &["a", "b"], dir.path())
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(std::fs::read(path).unwrap() == bytes, "{what}");
        assert_eq!(
            names(dir.path()).len(),
            1,
            "{what}: one file and nothing beside it"
        );
    }
}

#[test]
fn what_a_lying_source_left_does_not_spoil_the_next_one() {
    let (dir, bytes) = (TempDir::new("fetch-spoiled"), bytes());
    let mut lie = bytes.clone();
    lie[5] ^= 1;
    // The first source lies and breaks off, the second one is good: it is asked for the rest, and then for everything.
    let web = Web::with(&[
        ("a", Server::Breaks(lie, 1)),
        ("b", Server::Good(bytes.clone())),
    ]);
    let path = fetch(&web, &wanted(&bytes), &["a", "b"], dir.path()).unwrap();
    assert!(std::fs::read(path).unwrap() == bytes);
    assert_eq!(web.asked("b").len(), 2 + 3);
}

#[test]
fn a_shaky_server_and_one_without_ranges_are_good_enough() {
    let bytes = bytes();
    for server in [
        Server::Shaky(bytes.clone(), 2),
        Server::NoRange(bytes.clone()),
    ] {
        let dir = TempDir::new("fetch-shaky");
        let web = Web::with(&[("a", server)]);
        let path = fetch(&web, &wanted(&bytes), &["a"], dir.path()).unwrap();
        assert!(std::fs::read(path).unwrap() == bytes);
    }
}

#[test]
fn a_full_disk_or_a_folder_that_is_not_ours_ends_the_download() {
    let (dir, bytes) = (TempDir::new("fetch-disk"), bytes());
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, b"").unwrap();
    let web = Web::with(&[
        ("a", Server::Good(bytes.clone())),
        ("b", Server::Good(bytes.clone())),
    ]);
    fetch(&web, &wanted(&bytes), &["a", "b"], &blocked.join("staging")).unwrap_err();
    assert!(
        web.asked("a").is_empty() && web.asked("b").is_empty(),
        "nothing is asked for when it cannot be kept"
    );
}

#[test]
fn the_list_is_read_whole_or_not_at_all() {
    let web = Web::with(&[
        ("a", Server::Good(b"{}".to_vec())),
        ("b", Server::Status(404)),
        ("c", Server::Good(vec![0; bundle::FILE_MAX as usize + 1])),
    ]);
    let fetcher = Fetcher::new(&web);
    assert_eq!(fetcher.list("a").unwrap(), b"{}");
    for url in ["b", "c", "d"] {
        assert_eq!(fetcher.list(url).unwrap_err().why, Why::Offline, "{url}");
    }
}

#[test]
fn a_content_range_is_read_strictly() {
    assert_eq!(content_range("bytes 0-4/10"), Some((0, 4, Some(10))));
    assert_eq!(content_range("bytes 5-9/*"), Some((5, 9, None)));
    for wrong in [
        "",
        "bytes */10",
        "bytes 9-5/10",
        "items 0-4/10",
        "bytes 0-4",
        "bytes a-4/10",
        "bytes 0--4/10",
    ] {
        assert_eq!(content_range(wrong), None, "{wrong:?}");
    }
}

//! A server that is a folder, and releases signed with throwaway keys, for the tests of the engine and
//! the installer.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use azul_app_release::{
    bundle::{Bundle, Signed},
    keys::{KeyStatement, DOMAIN},
    list::Rollout,
    pins::RootPin,
    safe_from::SafeFrom,
    sign::{list_of, Asset, Plan},
    text::hex,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys, VerifyKeys},
    Policy,
};
use azul_storage::{HttpCall, HttpReply, Transport};

use crate::anchors::RootKeys;

/// The time in the tests, and a day.
pub(crate) const NOW: u64 = 1_800_000_000;
pub(crate) const DAY: u64 = 86_400;

/// The address of the list in the tests.
pub(crate) const LIST: &str = "https://mirror.example/{channel}.json";

type Pair = (VerifyKeys, SigningKeys);

/// The key pair `number`, made once in a run of the tests.
fn pair(number: usize) -> &'static Pair {
    static MADE: [OnceLock<Pair>; 4] = [const { OnceLock::new() }; 4];
    MADE[number].get_or_init(|| sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap())
}

fn signed(key: usize, text: String) -> Signed {
    let set = sign(
        &Policy::strongest(),
        &pair(key).1,
        DOMAIN,
        text.as_bytes(),
        &mut OsRng,
    );
    Signed {
        signature: hex(&set.unwrap().to_bytes()),
        text,
    }
}

/// The root keys of a build that believes the first throwaway root.
pub(crate) fn roots() -> RootKeys {
    RootKeys::parse(&RootPin::of(1, &pair(0).0).to_string()).unwrap()
}

/// What is published.
pub(crate) struct Publish<'a> {
    pub version: &'a str,
    pub channel: &'a str,
    pub issued: u64,
    pub rollout: Rollout,
    /// The first version without a known hole, for every app; `None`: no hole is known.
    pub safe_from: Option<SafeFrom>,
    /// The level of documents that the list names; 1: none.
    pub document_level: u16,
    /// The key that signs the list: 1 is the release key, any other a stranger's.
    pub key: usize,
}

impl Publish<'_> {
    pub(crate) fn stable(version: &str) -> Publish<'_> {
        Publish {
            version,
            channel: "stable",
            issued: NOW - DAY,
            rollout: Rollout::Everyone,
            safe_from: None,
            document_level: 1,
            key: 1,
        }
    }
}

/// A server for `https://mirror.example/`: a folder. It knows `Range` and counts what it is asked.
pub(crate) struct Web {
    pub folder: PathBuf,
    pub asked: Mutex<Vec<String>>,
    pub away: Mutex<bool>,
}

impl Web {
    pub(crate) fn at(folder: &Path) -> Web {
        std::fs::create_dir_all(folder).unwrap();
        Web {
            folder: folder.to_path_buf(),
            asked: Mutex::default(),
            away: Mutex::new(false),
        }
    }

    /// Publishes the apps `apps` (`AzWriter`): a package each, whose program says the version, and the
    /// signed list beside them.
    pub(crate) fn publish(&self, p: &Publish<'_>, apps: &[&str]) {
        let column = match azul_app_release::platform().as_str() {
            "linux-x86_64" => "linux",
            "linux-aarch64" => "linux-arm64",
            "macos-aarch64" => "macos-arm64",
            "macos-x86_64" => "macos-intel",
            "windows-aarch64" => "windows-arm64",
            _ => "windows",
        };
        let mut assets = Vec::new();
        for app in apps {
            let name = format!("{app}-{}.tar.gz", p.version);
            let program = format!("#!/bin/sh\necho {app} {}\n", p.version);
            let files = [
                (format!("{app}-program"), 0o755, program),
                (
                    "share/words.txt".to_string(),
                    0o644,
                    format!("words of {}", p.version),
                ),
            ];
            std::fs::write(self.folder.join(&name), package(&files)).unwrap();
            assets.push(Asset {
                name,
                app: (*app).to_string(),
                column: column.to_string(),
            });
        }
        let folders = apps
            .iter()
            .map(|app| (app.to_ascii_lowercase(), "x".to_string()));
        let plan = Plan {
            channel: p.channel.to_string(),
            version: p.version.to_string(),
            tag: p.version.to_string(),
            issued: p.issued,
            days: 400,
            rollout: p.rollout.clone(),
            safe_from: p
                .safe_from
                .iter()
                .map(|v| ("*".to_string(), v.clone()))
                .collect(),
            notes: BTreeMap::from([(
                "*".to_string(),
                vec![("en".to_string(), format!("This is {}.", p.version))],
            )]),
            folders: folders.collect(),
        };
        let mut list = list_of(&self.folder, &assets, &plan, None, &[]).unwrap();
        list.document_level = p.document_level;
        let statement = KeyStatement {
            number: 1,
            issued: NOW - 30 * DAY,
            until: NOW + 700 * DAY,
            root: pair(0).0.clone(),
            key: pair(1).0.clone(),
        };
        let bundle = Bundle::new(
            Vec::new(),
            signed(0, statement.text()),
            signed(p.key, list.text()),
        );
        std::fs::write(
            self.folder.join(format!("{}.json", p.channel)),
            bundle.to_bytes(),
        )
        .unwrap();
    }

    pub(crate) fn count(&self, end: &str) -> usize {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|url| url.ends_with(end))
            .count()
    }
}

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        if *self.away.lock().unwrap() {
            return Err("the connection was refused".to_string());
        }
        let path = call
            .url
            .strip_prefix("https://mirror.example/")
            .ok_or_else(|| format!("{} is no address of the tests", call.url))?;
        let Ok(bytes) = std::fs::read(self.folder.join(path)) else {
            return Ok(HttpReply {
                status: 404,
                ..HttpReply::default()
            });
        };
        let range = call.headers.iter().find(|(name, _)| name == "Range");
        let Some((start, end)) = range
            .and_then(|(_, r)| r.strip_prefix("bytes="))
            .and_then(|r| r.split_once('-'))
        else {
            return Ok(HttpReply {
                status: 200,
                body: bytes,
                ..HttpReply::default()
            });
        };
        let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
        let end = end.min(bytes.len() - 1);
        Ok(HttpReply {
            status: 206,
            headers: vec![(
                "Content-Range".to_string(),
                format!("bytes {start}-{end}/{}", bytes.len()),
            )],
            body: bytes[start..=end].to_vec(),
        })
    }
}

/// A `.tar.gz` of `files`: name, bits, text.
pub(crate) fn package(files: &[(String, u32, String)]) -> Vec<u8> {
    let zipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(zipped);
    for (name, mode, text) in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(*mode);
        header.set_size(text.len() as u64);
        tar.append_data(&mut header, name, text.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

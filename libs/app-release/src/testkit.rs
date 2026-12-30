//! Keys, lists and packages for the tests. The keys are thrown away with the process.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, OnceLock},
};

use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys, VerifyKeys},
    Policy,
};

use crate::{
    bundle::{Bundle, Signed, SignedRoot},
    files::sha384_of,
    keys::{KeyStatement, RootStatement, DOMAIN},
    list::{AppRelease, Form, List, ReleaseFile, Rollout},
    pins::{RootPin, Trust},
    safe_from::SafeFrom,
    text::hex,
};

/// The time in the tests.
pub(crate) const NOW: u64 = 1_800_000_000;
pub(crate) const DAY: u64 = 86_400;

/// A key pair. The same number is the same pair within one run of the tests.
#[derive(Clone)]
pub(crate) struct Keys(std::sync::Arc<(VerifyKeys, SigningKeys)>);

impl Keys {
    pub(crate) fn new(number: u32) -> Keys {
        static MADE: OnceLock<Mutex<BTreeMap<u32, Keys>>> = OnceLock::new();
        let mut made = MADE.get_or_init(Mutex::default).lock().unwrap();
        made.entry(number)
            .or_insert_with(|| {
                Keys(std::sync::Arc::new(
                    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap(),
                ))
            })
            .clone()
    }

    pub(crate) fn public(&self) -> VerifyKeys {
        self.0 .0.clone()
    }

    /// The hex of the signature set over `text`, as `azlin_sign` makes it.
    pub(crate) fn sign(&self, text: &str) -> String {
        self.sign_as(DOMAIN, text)
    }

    pub(crate) fn sign_as(&self, domain: &str, text: &str) -> String {
        hex(&sign(
            &Policy::strongest(),
            &self.0 .1,
            domain,
            text.as_bytes(),
            &mut OsRng,
        )
        .unwrap()
        .to_bytes())
    }

    pub(crate) fn signed(&self, text: String) -> Signed {
        Signed {
            signature: self.sign(&text),
            text,
        }
    }
}

/// The first root, and the release key it names.
pub(crate) fn root() -> Keys {
    Keys::new(1)
}

pub(crate) fn release_key() -> Keys {
    Keys::new(100)
}

/// A build that believes the first root.
pub(crate) fn trust() -> Trust {
    trust_in(&[RootPin::of(1, &root().public())])
}

pub(crate) fn trust_in(pins: &[RootPin]) -> Trust {
    Trust::parse(
        &pins
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","),
        1,
    )
    .unwrap()
}

pub(crate) fn statement(number: u64, root: &Keys, key: &Keys) -> KeyStatement {
    KeyStatement {
        number,
        issued: NOW - 30 * DAY,
        until: NOW + 700 * DAY,
        root: root.public(),
        key: key.public(),
    }
}

/// The step from `before` to `next`, signed by both.
pub(crate) fn step(number: u64, before: &Keys, next: &Keys) -> SignedRoot {
    let text = RootStatement {
        number,
        issued: NOW - 40 * DAY,
        before: before.public(),
        root: next.public(),
    }
    .text();
    SignedRoot {
        before: before.sign(&text),
        root: next.sign(&text),
        text,
    }
}

/// A file with these bytes for `platform`.
pub(crate) fn file(platform: &str, form: Form, bytes: &[u8], program: &str) -> ReleaseFile {
    let (sha384, size) = sha384_of(bytes).unwrap();
    ReleaseFile {
        platform: platform.to_string(),
        form,
        name: format!("AzWriter-{platform}.tar.gz"),
        size,
        sha384,
        program: program.to_string(),
    }
}

pub(crate) fn release(app: &str, version: &str) -> AppRelease {
    AppRelease {
        app: app.to_string(),
        version: version.to_string(),
        folder: "docs".to_string(),
        tag: version.to_string(),
        rollout: Rollout::Everyone,
        safe_from: SafeFrom::NoHoleKnown,
        notes: vec![
            (
                "en".to_string(),
                "Tables keep their column widths.".to_string(),
            ),
            (
                "de".to_string(),
                "Tabellen behalten ihre Spaltenbreiten.".to_string(),
            ),
        ],
        files: vec![file(
            "linux-x86_64",
            Form::Program,
            b"the program",
            "AzWriter",
        )],
    }
}

pub(crate) fn list(releases: Vec<AppRelease>) -> List {
    List {
        channel: "stable".to_string(),
        issued: NOW - DAY,
        until: NOW + 399 * DAY,
        document_level: 1,
        releases,
    }
}

/// A good file for `list`: the first root, release key 1.
pub(crate) fn bundle(list: &List) -> Bundle {
    Bundle::new(
        Vec::new(),
        root().signed(statement(1, &root(), &release_key()).text()),
        release_key().signed(list.text()),
    )
}

/// One entry of a package made by hand: its name, its bits, its bytes.
pub(crate) type Packed<'a> = (&'a str, u32, &'a [u8]);

/// A `.tar.gz` with these files, whatever their names are.
pub(crate) fn package(files: &[Packed<'_>]) -> Vec<u8> {
    package_of(
        files
            .iter()
            .map(|(name, mode, bytes)| (tar::EntryType::Regular, *name, *mode, *bytes)),
    )
}

pub(crate) fn package_of<'a>(
    entries: impl Iterator<Item = (tar::EntryType, &'a str, u32, &'a [u8])>,
) -> Vec<u8> {
    let zipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(zipped);
    for (kind, name, mode, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(mode);
        header.set_size(bytes.len() as u64);
        if matches!(kind, tar::EntryType::Symlink | tar::EntryType::Link) {
            header.set_size(0);
            header.set_link_name("/etc/passwd").unwrap();
        }
        // The name is written into the header as it is: `set_path` refuses the names that the tests are about.
        let field = &mut header.as_old_mut().name;
        assert!(name.len() <= field.len(), "a longer name needs append_data");
        field[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        tar.append(
            &header,
            if header.size().unwrap() == 0 {
                &[][..]
            } else {
                bytes
            },
        )
        .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// Every file below `folder` with its text, for comparing.
pub(crate) fn texts(folder: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(at) = open.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                open.push(entry.path());
            } else {
                let name = entry
                    .path()
                    .strip_prefix(folder)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.insert(
                    name,
                    String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap()).into_owned(),
                );
            }
        }
    }
    found
}

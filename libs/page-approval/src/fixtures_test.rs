//! Two people and one drive: a sender with an owner key, an admin with a control key, a folder that both open.

use std::path::{Path, PathBuf};

use azlin_sdt::{
    sdtfile::{self, Build, FileInput},
    zip::Compress,
    Content, Limits, OwnerKeys, Suite,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};
use azul_storage::{ctl::Quiet, testing::TempDir, LocalDrive};

use crate::{
    admin::{Card, Decision, Verdict},
    place::{self, Part},
    sent::{self, Sent},
};

pub const NOW: u64 = 1_800_000_000;
pub const DAY: u64 = 86_400;
pub const PROGRAM: &str = "0.2.0";
pub const HOST: &str = "shop.example.org";
/// A page that reaches nothing but itself.
pub const CLOSED: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'\" }\n";
/// The same with one host more.
pub const WIDER: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'; connect-src 'self' https://api.example.net\" }\n";

pub struct World {
    pub dir: TempDir,
    pub drive: LocalDrive,
    pub sender: OwnerKeys,
    pub admin: SigningKeys,
    pub card: Card,
}

pub fn owner() -> OwnerKeys {
    OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap()
}

pub fn control() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

/// The bytes of a signed page.
pub fn page(owner: &OwnerKeys, version: u64, more: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let authored = format!("format = 2\n\n[site]\nname = \"Shop\"\nhosts = [\"{HOST}\"]\nkind = \"static\"\n{more}");
    let contents: Vec<(String, Vec<u8>)> = files.iter().map(|(name, bytes)| (if name.starts_with("variants/") { (*name).to_string() } else { format!("files/{name}") }, bytes.to_vec())).collect();
    let items: Vec<FileInput<'_>> = contents.iter().map(|(name, bytes)| FileInput { name: name.clone(), content: bytes as &dyn Content, compress: if name.starts_with("variants/") { Compress::Stored } else { Compress::Smallest } }).collect();
    let build = Build { authored: &authored, version, built_at: NOW, until: None, generator: "test", site_id: [7; 16], program_version: PROGRAM };
    sdtfile::write(Vec::new(), &build, &items, owner, &Limits::default(), &mut OsRng).unwrap().0
}

pub fn small() -> Vec<(&'static str, &'static [u8])> {
    vec![("index.html", b"<h1>Shop</h1>"), ("style.css", b"body{margin:0}")]
}

pub fn world() -> World {
    let dir = TempDir::new("page-approval");
    let shared = dir.path().join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    let drive = LocalDrive::new(&shared);
    let admin = control();
    let (card, text) = Card::sign("Ada Admin", &admin, NOW, &mut OsRng).unwrap();
    place::put_admin(&drive, &card, &text).unwrap();
    World { sender: owner(), admin, card, drive, dir }
}

impl World {
    pub fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn ask<'a>(&'a self, page: &'a Path, now: u64) -> sent::Ask<'a> {
        sent::Ask { page, statements: None, admin: &self.card, name: "Sam Sender", note: "The winter sale", days: 7, now }
    }

    pub fn send_at(&self, version: u64, more: &str, now: u64) -> Sent {
        let path = self.file(&format!("page-{version}.sdt"), &page(&self.sender, version, more, &small()));
        sent::send(&self.drive, "shared", &self.sender, &self.ask(&path, now), PROGRAM, &mut OsRng, &Quiet).unwrap()
    }

    pub fn send(&self, version: u64, more: &str) -> Sent {
        self.send_at(version, more, NOW + version)
    }

    pub fn answer(&self, sent: &Sent, keys: &SigningKeys, verdict: Verdict) {
        let id = azlin_sdt::text::unhex::<16>(&sent.id).unwrap();
        let decision = Decision { id, build: azlin_sdt::text::unhex::<32>(&sent.build).unwrap(), verdict, by: "Ada Admin".to_string(), at: NOW + 60 };
        place::put_text(&self.drive, &id, Part::Decision, &decision.sign(keys, &mut OsRng).unwrap()).unwrap();
    }

    /// The file of the drive with this key.
    pub fn on_drive(&self, key: &str) -> PathBuf {
        self.dir.path().join("shared").join(key)
    }
}

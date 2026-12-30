//! What the tests of the deploy keys share: a proxy with a site whose first version is the owner's, keys on its list, and packages that a key
//! signed.

use std::path::PathBuf;

use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::{
    list::{May, Yes},
    owner::{self, Change, Wish},
    take,
    ticket::{self, Do, Link, Signed, Ticket},
    Secret,
};
use crate::{
    commands,
    control::trust,
    fixtures::{authored, container_with, keyset, Keyset, HOST, SITE},
    limits::Limits,
    plan,
    records::{generate_control_key, public_text},
    store::Store,
};

pub const NOW: u64 = 1_800_000_000;
/// A page that may reach nothing but itself.
pub const CLOSED: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'\" }\n";
/// The same page with one host more.
pub const WIDER: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'; connect-src 'self' https://api.example.net\" }\n";

/// The limits of a proxy whose disk has room: how much the disk of the computer has that runs the tests is no matter of theirs.
pub fn roomy() -> Limits {
    Limits { free_disk_mb: 0, ..Limits::default() }
}

pub struct Bed {
    pub dir: TempDir,
    pub proxy: Store,
    pub site: Store,
    pub owner: SigningKeys,
    pub publisher: Keyset,
}

/// A proxy that trusts `owner`, without a site.
pub fn proxy_of(dir: &TempDir, name: &str, owner: &SigningKeys) -> Store {
    let proxy = Store::new(dir.path().join(name));
    commands::keygen(proxy.root(), commands::Keys::Missing, &mut Vec::new()).unwrap();
    trust(&proxy, &public_text(&owner.verify_keys()), false).unwrap();
    proxy
}

impl Bed {
    /// A proxy with the site, and version 1 of the owner live on it.
    pub fn new() -> Bed {
        let bed = Bed::empty();
        bed.owner_puts(1, CLOSED);
        bed
    }

    /// The same, before the first version.
    pub fn empty() -> Bed {
        let (_, owner) = generate_control_key(&mut OsRng).unwrap();
        let dir = TempDir::new("azproxy-deploykey");
        let proxy = proxy_of(&dir, "a", &owner);
        let site = proxy.ensure_site(HOST).unwrap();
        Bed { dir, proxy, site, owner, publisher: keyset() }
    }

    pub fn owner_puts(&self, version: u64, more: &str) {
        self.owner_puts_on(&self.site, version, more);
    }

    pub fn owner_puts_on(&self, site: &Store, version: u64, more: &str) {
        self.owner_puts_files(site, version, &authored(more), &[("index.html", format!("<h1>owner {version}</h1>").as_bytes())]);
    }

    /// A version of the owner of another kind, from the text that is signed.
    pub fn owner_puts_files(&self, site: &Store, version: u64, authored: &str, files: &[(&str, &[u8])]) {
        let (bytes, _) = container_with(&self.publisher, authored, SITE, version, files);
        let path = self.dir.path().join(format!("owner-{version}.sdt"));
        std::fs::write(&path, bytes).unwrap();
        crate::push::accept(site, &roomy(), NOW, &path, crate::push::Put::AsSet).unwrap();
    }

    /// A new key on the list of the proxy.
    pub fn key(&self, name: &str, may: May) -> Secret {
        self.key_with(Wish::new(name, may))
    }

    pub fn key_with(&self, wish: Wish) -> Secret {
        let (secret, add) = owner::new_key(HOST, wish, &mut OsRng).unwrap();
        self.change(&add, NOW).unwrap();
        secret
    }

    pub fn change(&self, change: &Change, now: u64) -> Result<super::list::Keys, azdrive_cli::tools::exit::Failure> {
        owner::change_here(&self.proxy, HOST, change, &self.owner, &roomy(), now, &mut OsRng)
    }

    /// The yes of the owner to a version that waits, with what it asks for.
    pub fn yes(&self, signed: &Signed) -> Change {
        yes_on(&self.site, signed)
    }

    /// A package of `secret` and its ticket.
    pub fn package(&self, secret: &Secret, what: Do, version: u64, more: &str) -> (PathBuf, Signed) {
        self.package_at(secret, what, version, &authored(more), NOW)
    }

    pub fn package_at(&self, secret: &Secret, what: Do, version: u64, authored: &str, now: u64) -> (PathBuf, Signed) {
        let keys = Keyset { owner: secret.keys().unwrap(), bridge: keyset().bridge };
        let (bytes, written) = container_with(&keys, authored, SITE, version, &[("index.html", format!("<h1>key {version}</h1>").as_bytes())]);
        let path = self.dir.path().join(format!("key-{version}-{}.sdt", super::short(&written.root)));
        std::fs::write(&path, &bytes).unwrap();
        let mut nonce = [0u8; 16];
        azul_crypto::Rng::fill(&mut OsRng, &mut nonce).unwrap();
        let link = (what == Do::Preview).then(|| Link { token: plan::token_hash(HOST, "secret"), until: now + 3_600 });
        let ticket = Ticket { site: HOST.to_string(), what, build: written.root, version, bytes: bytes.len() as u64, issued: now, nonce, link, commit: "1f2e3d".to_string() };
        (path, ticket::read(&ticket::sign(&ticket, secret, &mut OsRng).unwrap()).unwrap())
    }

    /// Takes a package of `secret` as the door does.
    pub fn upload(&self, secret: &Secret, what: Do, version: u64, more: &str) -> Result<take::Done, String> {
        let (path, signed) = self.package(secret, what, version, more);
        take::take_in(&self.site, &roomy(), NOW, &path, &signed).map_err(|failure| failure.message)
    }

    pub fn live(&self) -> u64 {
        live_on(&self.site)
    }
}

pub fn yes_on(site: &Store, signed: &Signed) -> Change {
    Change::Yes(Yes { build: signed.ticket.build, asks: take::asks_digest(&take::asks_of(site, signed).unwrap()) })
}

pub fn live_on(site: &Store) -> u64 {
    crate::store::live_of(site).map_or(0, |(version, _)| version)
}

//! The groups as a signed file in the folder of the drive: written by one computer of the
//! workspace, read by another, or by the same one after the saved file was lost.
//!
//! The file is a signed document (`signed_doc`): a plain header, the
//! document as base64, and the signature sets over exactly those bytes, under a domain of its own
//! so that a signature of another document can never stand for it. The key is the workspace's
//! signing key (`signed_doc`), and its public half sits next to the file.
//!
//! What the file holds is the saved model of the groups: names, addresses, roles and days. No
//! secret. Reading it never changes anything. The signature is checked first, then the person sees
//! what the file holds and which key signed it, and only then [`Workspace::import_groups`]
//! replaces the groups of this workspace by the ones of the file. Replace, not merge: two computers
//! that changed the groups apart have two different histories, and a merge of them would invent a
//! third. The file must be newer than what is here (the revision of the groups goes up with every
//! change), so an old file never undoes newer work.
//!
//! The key is the person's to check. A key of this computer's own key store is the workspace's key
//! ([`GroupsFile::own_key`]). A key that is only in the folder was put there by whoever can write
//! the folder, so the sheet shows its id and says so.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azul_crypto::{
    policy::Policy,
    rng::{OsRng, Rng},
    sig::{KeyDirectory, SigningKeys},
};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Person, Workspace},
    groups::{GroupAction, GroupCtx, Groups},
    key_store::KeyStore,
    limits::cap_text,
    signed_doc::{open_document, sign_document, signing_keys, stored_signing_keys, write_whole, PublicKeyFile, SignedSettings, KEY_FILE, MAX_SETTINGS_BYTES},
    signing_change::keys_before,
    words::{Outcome, Words},
};

/// The layout version of the groups document.
pub const GROUPS_FMT: u8 = 1;

/// The domain the signature is made under: it keeps a signature of this document from being used
/// for anything else.
pub const GROUPS_DOMAIN: &str = "azlin-groups-settings-v1";

/// The signed groups, in the folder of the drive.
pub const GROUPS_FILE: &str = "groups-settings.json";

/// The most bytes of the file that are read from the folder: the document is at most
/// [`MAX_SETTINGS_BYTES`] and base64 makes it a third larger, with the signature and the header.
const MAX_FILE_BYTES: u64 = (MAX_SETTINGS_BYTES as u64) * 2;

/// The whole document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsDoc {
    /// The layout version ([`GROUPS_FMT`]).
    pub fmt_ver: u8,
    /// The groups, the memberships, the counter, the revision and the rules, as the workspace saves them.
    pub groups: Groups,
    /// Whom the memberships name.
    pub people: Vec<GroupsPerson>,
}

/// A person as the document says who it is. Another workspace gives the same id to somebody else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupsPerson {
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl GroupsPerson {
    /// Who this is in `workspace`: whoever has the mail address, else whoever has both the id and the name.
    fn is_in<'a>(&self, workspace: &'a Workspace) -> Option<&'a Person> {
        let by_address = self.address.as_deref().and_then(|address| workspace.person(address));
        by_address.or_else(|| workspace.people.iter().find(|person| person.id == self.id && person.name == self.name))
    }
}

/// The document of the workspace as it stands.
#[must_use]
pub fn groups_doc(ws: &Workspace) -> GroupsDoc {
    GroupsDoc {
        fmt_ver: GROUPS_FMT,
        groups: ws.groups.clone(),
        people: ws
            .people
            .iter()
            .filter(|person| ws.groups.memberships.iter().any(|one| one.person == person.id || one.added_by == person.id))
            .map(|person| GroupsPerson { id: person.id.clone(), name: person.name.clone(), address: person.address() })
            .collect(),
    }
}

/// The bytes that are signed: the document as JSON, its members in the order of the structs, its
/// lists in the order the workspace keeps them (the order of the tree is the order a person chose).
///
/// # Errors
///
/// `azworkspace-runners-settings-bad`: the document cannot be written as JSON (it holds no value
/// that cannot, so this does not happen).
pub fn groups_bytes(doc: &GroupsDoc) -> Outcome<Vec<u8>> {
    serde_json::to_vec(doc).map_err(|_| Words::new("azworkspace-runners-settings-bad"))
}

/// The groups of the workspace, signed.
///
/// # Errors
///
/// The document is over its cap (`azworkspace-runners-settings-too-big`), the policy refuses to
/// write under the suite of the keys, or the random source failed (`azworkspace-runners-sign-failed`).
pub fn sign_groups(
    ws: &Workspace,
    policy: &Policy,
    keys: &SigningKeys,
    rng: &mut dyn Rng,
) -> Outcome<SignedSettings> {
    sign_document(
        &groups_bytes(&groups_doc(ws))?,
        GROUPS_FMT,
        GROUPS_DOMAIN,
        policy,
        keys,
        rng,
    )
}

/// Reads a signed groups file: the signature is checked first, and only a document with a
/// verified signature is returned.
///
/// # Errors
///
/// The file is not what it says (`azworkspace-runners-settings-bad`), too big, of a newer layout
/// (`-settings-too-new`), or no signature set verifies (`-settings-unverified`, with the reason).
pub fn open_groups(
    signed: &SignedSettings,
    policy: &Policy,
    directory: &dyn KeyDirectory,
) -> Outcome<GroupsDoc> {
    let bytes = open_document(signed, GROUPS_DOMAIN, policy, directory)?;
    let doc: GroupsDoc = serde_json::from_slice(&bytes)
        .map_err(|_| Words::new("azworkspace-runners-settings-bad"))?;
    if doc.fmt_ver == 0 || doc.fmt_ver > GROUPS_FMT {
        return Err(Words::new("azworkspace-runners-settings-too-new")
            .arg("version", doc.fmt_ver)
            .arg("newest", GROUPS_FMT));
    }
    Ok(doc)
}

/// What a write of the groups file did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedGroups {
    /// The signed file.
    pub file: PathBuf,
    /// The revision of the groups in it.
    pub rev: u64,
    /// How many groups it holds, "everyone" included.
    pub groups: usize,
    /// How many memberships it holds.
    pub memberships: usize,
    /// The id of the public key bundle that signed it.
    pub key_id: String,
    /// The key was made by this write (the first one of the workspace).
    pub made_key: bool,
}

/// Signs the groups of `ws` and writes the signed file and the public key into `folder`.
///
/// # Errors
///
/// `azworkspace-runners-publish-folder-missing` when `folder` is no folder (nothing is made then,
/// not even the key); the refusals of [`signing_keys`] and of [`sign_groups`]; and
/// `azworkspace-runners-publish-failed` when a file cannot be written.
pub fn publish_groups(
    ws: &Workspace,
    folder: &Path,
    store: &dyn KeyStore,
    policy: &Policy,
    rng: &mut dyn Rng,
) -> Outcome<PublishedGroups> {
    if !folder.is_dir() {
        return Err(Words::new("azworkspace-runners-publish-folder-missing")
            .arg("folder", folder.display()));
    }
    let (keys, made_key) = signing_keys(store, rng)?;
    let signed = sign_groups(ws, policy, &keys, rng)?;
    let public = PublicKeyFile::of(&keys.verify_keys());
    let encode = |bytes: Result<Vec<u8>, serde_json::Error>| {
        bytes.map_err(|_| Words::new("azworkspace-runners-settings-bad"))
    };
    // the key goes first: a reader that finds the signed file can already check it
    write_whole(
        &folder.join(KEY_FILE),
        &encode(serde_json::to_vec_pretty(&public))?,
    )?;
    let file = folder.join(GROUPS_FILE);
    write_whole(&file, &encode(serde_json::to_vec_pretty(&signed))?)?;
    Ok(PublishedGroups {
        file,
        rev: ws.groups.rev,
        groups: ws.groups.groups.len(),
        memberships: ws.groups.memberships.len(),
        key_id: public.key_id,
        made_key,
    })
}

/// [`publish_groups`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`publish_groups`].
pub fn publish_groups_now(
    ws: &Workspace,
    folder: &Path,
    store: &dyn KeyStore,
) -> Outcome<PublishedGroups> {
    publish_groups(ws, folder, store, &Policy::default(), &mut OsRng)
}

/// What became of the file after this computer got a new signing key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignedAgain {
    Yes(PublishedGroups),
    /// There is no file that this computer signed before, or it says something else than the workspace does.
    Not,
}

/// Signs the file in `folder` with the key of today when it has the signature of a key that this computer had before. Without that, the file reads as one
/// of somebody else.
///
/// Who has the old key can write such a file too. So it has to say what `ws` says; another one is left as it is, for a person to look at.
///
/// # Errors
///
/// As [`publish_groups`], and the words of the store.
pub fn sign_again(ws: &Workspace, folder: &Path, store: &dyn KeyStore, policy: &Policy, rng: &mut dyn Rng) -> Outcome<SignedAgain> {
    let Some(signed) = signed_file(folder)? else { return Ok(SignedAgain::Not) };
    let ours = groups_doc(ws);
    for old in keys_before(store)? {
        // the public key beside the file is not asked: it is the new one already when the last try broke off between the two files
        match open_groups(&signed, policy, &old.verify_keys()) {
            Ok(doc) if doc == ours => return publish_groups(ws, folder, store, policy, rng).map(SignedAgain::Yes),
            Ok(_) => return Ok(SignedAgain::Not),
            // not the signature of this key
            Err(_) => {}
        }
    }
    Ok(SignedAgain::Not)
}

/// [`sign_again`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`sign_again`].
pub fn sign_again_now(ws: &Workspace, folder: &Path, store: &dyn KeyStore) -> Outcome<SignedAgain> {
    sign_again(ws, folder, store, &Policy::default(), &mut OsRng)
}

/// A file of the folder, at most [`MAX_FILE_BYTES`].
fn part(folder: &Path, name: &str) -> Outcome<Option<Vec<u8>>> {
    let bad = || Words::new("azworkspace-runners-settings-bad");
    let path = folder.join(name);
    match fs::metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE_BYTES => fs::read(&path).map(Some).map_err(|_| bad()),
        Ok(_) => Err(bad()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(bad()),
    }
}

/// The signed file, not checked yet.
fn signed_file(folder: &Path) -> Outcome<Option<SignedSettings>> {
    let Some(bytes) = part(folder, GROUPS_FILE)? else { return Ok(None) };
    serde_json::from_slice(&bytes).map(Some).map_err(|_| Words::new("azworkspace-runners-settings-bad"))
}

/// A groups file that was read and whose signature holds, not yet imported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupsFile {
    /// What the file says.
    pub doc: GroupsDoc,
    /// The id of the key bundle that signed it, as the public key file of the folder names it.
    pub key_id: String,
    /// The key is the signing key of this computer's key store, so the workspace's own. When it is
    /// not, the key came from the folder, and the person is shown its id to compare.
    pub own_key: bool,
}

/// Reads the groups file of `folder` and checks its signature against the public key file beside
/// it. Nothing is changed.
///
/// # Errors
///
/// `azworkspace-runners-publish-folder-missing` when `folder` is no folder;
/// `azworkspace-groups-file-missing` when it has no groups file; `azworkspace-runners-settings-bad`
/// when a file is not one of this layout or is over its cap; the refusals of [`open_groups`];
/// `azworkspace-key-store-failed` when the key store cannot be asked.
pub fn read_groups_file(
    folder: &Path,
    store: &dyn KeyStore,
    policy: &Policy,
) -> Outcome<GroupsFile> {
    if !folder.is_dir() {
        return Err(Words::new("azworkspace-runners-publish-folder-missing")
            .arg("folder", folder.display()));
    }
    let signed = signed_file(folder)?.ok_or_else(|| {
        Words::new("azworkspace-groups-file-missing").arg("folder", folder.display())
    })?;
    let key_bytes = part(folder, KEY_FILE)?.ok_or_else(|| {
        Words::new("azworkspace-groups-key-missing").arg("folder", folder.display())
    })?;
    let public: PublicKeyFile = serde_json::from_slice(&key_bytes)
        .map_err(|_| Words::new("azworkspace-runners-settings-bad"))?;
    let keys = public.keys()?;
    let doc = open_groups(&signed, policy, &keys)?;
    let own_key = stored_signing_keys(store)?
        .is_some_and(|own| own.verify_keys().bundle_id().to_hex() == public.key_id);
    Ok(GroupsFile {
        doc,
        key_id: public.key_id,
        own_key,
    })
}

/// [`read_groups_file`] under the default policy: what the window calls.
///
/// # Errors
///
/// As [`read_groups_file`].
pub fn read_groups_file_now(folder: &Path, store: &dyn KeyStore) -> Outcome<GroupsFile> {
    read_groups_file(folder, store, &Policy::default())
}

/// What an import did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupsImported {
    /// How many groups the workspace has now, "everyone" included.
    pub groups: usize,
    /// How many memberships it has now.
    pub memberships: usize,
    /// What was cut or repaired on the way, in words.
    pub notes: Vec<Words>,
}

impl Workspace {
    /// Replaces the groups of this workspace by the ones of a file that was read. What the file
    /// holds is repaired as a saved file is on load: people who are not in this workspace are
    /// dropped from the memberships, a loop in the tree is cut, the caps hold, a name over its
    /// cap is cut. What was changed is in `notes`.
    ///
    /// Nothing changes when it is refused.
    ///
    /// # Errors
    ///
    /// The actor is not an admin or owner of the workspace (`azworkspace-groups-not-allowed`), or
    /// the file is not newer than the groups here (`azworkspace-groups-import-not-newer`, with the
    /// revision of the file and the one here).
    pub fn import_groups(
        &mut self,
        c: &GroupCtx<'_>,
        file: &GroupsFile,
    ) -> Outcome<GroupsImported> {
        self.can(c, GroupAction::SetMemberRole, None)?;
        if file.doc.groups.rev <= self.groups.rev {
            return Err(Words::new("azworkspace-groups-import-not-newer")
                .arg("file", file.doc.groups.rev)
                .arg("here", self.groups.rev));
        }
        let mut incoming = file.doc.groups.clone();
        let mut notes: Vec<Words> = Vec::new();
        let mut cut_names = 0usize;
        for group in &mut incoming.groups {
            let (name, cut) = cap_text(&group.name, c.limits.name_chars, "azworkspace-limit-name");
            if cut.is_some() {
                group.name = name;
                cut_names += 1;
            }
        }
        let here = |named: &str| file.doc.people.iter().find(|one| one.id == named).and_then(|one| one.is_in(self)).map(|person| person.id.clone());
        for one in &mut incoming.memberships {
            // nobody is called so: the repair below drops the membership, and says it
            one.person = here(&one.person).unwrap_or_default();
            one.added_by = here(&one.added_by).unwrap_or_default();
        }
        if cut_names > 0 {
            notes.push(Words::new("azworkspace-limit-name").arg("max", c.limits.name_chars));
        }
        self.groups = incoming;
        notes.extend(self.heal_groups(c.limits));
        Ok(GroupsImported {
            groups: self.groups.groups.len(),
            memberships: self.groups.memberships.len(),
            notes,
        })
    }
}

#[cfg(test)]
#[path = "groups_settings_test.rs"]
mod groups_settings_test;

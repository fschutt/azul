//! The key files of the accounts: where they are, what is in them, and taking keys out.
//!
//! sshd says where they are (`sshd -T`), for each account by itself. A path can lead into a folder of the account, and its owner can replace anything in
//! there by a link at any time. So such a file is opened and written with the rights of the account ([`as_account`]), as sshd itself does. Only a file in
//! folders that nobody but root can change is touched as root.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::{self, File, OpenOptions, Permissions},
    io::{self, Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

use azul_crypto::compat::sha256;
use azlin_known::{Read, Why};
use azlin_orders::server::{as_account, Account, Content, Place};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use zeroize::Zeroizing;

use super::{Person, Server};
use crate::{
    accounts::{Key, KeyLine, KeyPrint, Opens, OtherWay},
    server::sshd,
    Shown, SshdNo,
};

/// A key file with this much in it is not read, and the look says so.
const FILE_MOST: u64 = 4 << 20;

/// A path at which sshd looks for the keys of an account. The file need not be there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct KeyFile {
    /// Which of the people.
    pub(super) of: usize,
    pub(super) path: PathBuf,
}

/// What sshd says about signing in with a key.
#[derive(Debug, Default)]
pub(super) struct Settings {
    pub(super) files: BTreeSet<KeyFile>,
    pub(super) ways: BTreeSet<OtherWay>,
}

/// Fills in the signs that sshd knows: `%h` is the home folder, `%u` the name, `%U` the number of the user.
fn path(pattern: &str, person: &Person) -> Result<PathBuf, SshdNo> {
    let mut path = String::new();
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        match (letter, if letter == '%' { letters.next() } else { None }) {
            ('%', Some('%')) => path.push('%'),
            ('%', Some('h')) => path.push_str(&person.home),
            ('%', Some('u')) => path.push_str(person.login.as_str()),
            ('%', Some('U')) => path.push_str(&person.account.user.to_string()),
            // sshd does not start with another one
            ('%', Some(_) | None) => return Err(SshdNo::Broken),
            (letter, _) => path.push(letter),
        }
    }
    // a path without `/` in front is one in the home folder
    Ok(Path::new("/").join(&person.home).join(path))
}

/// Asks sshd about each account, at each of its ports.
pub(super) fn settings(server: Server<'_>, people: &[Person]) -> Result<Settings, SshdNo> {
    let mut all = Settings::default();
    for port in sshd::ports(server.system)? {
        for (of, person) in people.iter().enumerate() {
            // the name becomes a part of `user=NAME,host=...`, so a comma in it would begin another part
            if person.login.as_str().contains(',') {
                return Err(SshdNo::Accounts);
            }
            let text = sshd::settings_for(server.system, person.login.as_str(), port)?;
            let mut files = None;
            for line in text.lines() {
                let (name, value) = line.split_once(' ').unwrap_or((line, ""));
                match (name, value.trim()) {
                    ("authorizedkeysfile", value) => files = Some(value.to_string()),
                    ("authorizedkeyscommand", value) if value != "none" => _ = all.ways.insert(OtherWay::Command(value.into())),
                    ("trustedusercakeys", value) if value != "none" => _ = all.ways.insert(OtherWay::Authority(value.into())),
                    (_, _) => {}
                }
            }
            // sshd always says where, or `none`
            for pattern in files.ok_or(SshdNo::Broken)?.split_whitespace().filter(|pattern| *pattern != "none") {
                all.files.insert(KeyFile { of, path: path(pattern, person)? });
            }
        }
    }
    Ok(all)
}

/// A key file as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Text {
    pub(super) bytes: Vec<u8>,
    mode: u32,
    owner: Account,
    hand: Hand,
}

/// Who opened it, and so who writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hand {
    /// Root: nobody else can change what the path leads to.
    Root,
    /// The account itself.
    Account,
}

impl Text {
    /// The same file with this text, for root to write. `None`: the account can change where the path leads to.
    pub(super) fn for_root(&self, bytes: Vec<u8>) -> Option<Content> {
        match self.hand {
            Hand::Root => Some(Content { bytes: Zeroizing::new(bytes), mode: self.mode }),
            Hand::Account => None,
        }
    }
}

fn text(file: &File, hand: Hand) -> io::Result<Text> {
    let about = file.metadata()?;
    let mut bytes = Vec::new();
    // one byte more than allowed, to see whether there is more
    file.take(FILE_MOST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > FILE_MOST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(Text { bytes, mode: about.mode() & 0o7777, owner: Account { user: about.uid(), group: about.gid() }, hand })
}

fn failed<T>(error: &io::Error) -> Read<T> {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Read::NotKnown(Why::Refused),
        kind => Read::NotKnown(Why::Failed(kind)),
    }
}

/// Opens it as whoever this thread is, through links too.
fn open(at: &Path) -> Read<Text> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(at) {
        Ok(file) => file,
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return missing(at),
        Err(error) => return failed(&error),
    };
    match file.metadata() {
        Ok(about) if about.is_file() => text(&file, Hand::Account).map_or_else(|error| failed(&error), Read::Known),
        // sshd takes no keys from a folder or a device, for example `/dev/null`
        Ok(_) => Read::NotThere,
        Err(error) => failed(&error),
    }
}

/// A file that is not there. A link on the way that leads nowhere is another thing: what it leads to can appear later.
fn missing(at: &Path) -> Read<Text> {
    for part in at.ancestors() {
        match (fs::symlink_metadata(part), fs::metadata(part)) {
            (Ok(_), Ok(_)) => return Read::NotThere,
            (Ok(_), Err(_)) => return Read::NotKnown(Why::Refused),
            (Err(error), _) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {}
            (Err(error), _) => return failed(&error),
        }
    }
    Read::NotThere
}

/// Reads a key file. [`Read::NotThere`] when the account has none there.
pub(super) fn read(place: &Place, person: &Person, path: &Path) -> Read<Text> {
    match place.open(path) {
        Read::Known(file) => text(&file, Hand::Root).map_or_else(|error| failed(&error), Read::Known),
        Read::NotThere => Read::NotThere,
        // somebody else than root can change a part of the path, or it is a link
        Read::NotKnown(Why::Refused) => {
            let at = place.at(path);
            as_account(person.account, move || open(&at)).and_then(|read| read)
        }
        Read::NotKnown(why) => Read::NotKnown(why),
    }
}

/// Puts `new` in the place of what [`read`] found, in one step.
pub(super) fn write(place: &Place, person: &Person, path: &Path, old: &Text, new: &[u8]) -> Result<(), Why> {
    let known = |written: Read<()>| match written {
        Read::Known(()) => Ok(()),
        Read::NotThere => Err(Why::Failed(io::ErrorKind::NotFound)),
        Read::NotKnown(why) => Err(why),
    };
    match old.hand {
        Hand::Root => place.put_for(path, &Content { bytes: Zeroizing::new(new.to_vec()), mode: old.mode }, old.owner),
        Hand::Account => {
            let at = place.at(path);
            known(as_account(person.account, move || replace(&at, old.mode, new).map_or_else(|error| failed(&error), Read::Known)).and_then(|written| written))
        }
    }
}

/// Writes a new file beside the old one, and gives it the name of the old one. Whoever reads it sees the one or the other, and never a half.
fn replace(at: &Path, mode: u32, new: &[u8]) -> io::Result<()> {
    let real = fs::canonicalize(at)?;
    let mut name = OsString::from(".");
    name.push(real.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    name.push(".azlin-new");
    let beside = real.with_file_name(name);
    match fs::remove_file(&beside) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&beside)?;
    let written = file
        .write_all(new)
        .and_then(|()| file.set_permissions(Permissions::from_mode(mode)))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&beside, &real));
    if written.is_err() {
        // drop: the first error counts, and the next try takes the rest away
        let _ = fs::remove_file(&beside);
    }
    written
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

/// The words of a line, as sshd parts them.
fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(|byte| is_blank(*byte)).filter(|word| !word.is_empty())
}

fn is_type(name: &[u8]) -> bool {
    [&b"ssh-"[..], b"ecdsa-", b"sk-", b"webauthn-"].iter().any(|begin| name.starts_with(begin))
}

/// Takes the next part of a public key: four bytes with its length, then the part.
fn part<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, behind) = rest.split_first_chunk::<4>()?;
    let (part, behind) = behind.split_at_checked(usize::try_from(u32::from_be_bytes(*length)).ok()?)?;
    *rest = behind;
    Some(part)
}

/// Whether these bytes are a whole public key: the name of its type, then its numbers. sshd takes no key that was cut off.
fn is_whole(blob: &[u8]) -> bool {
    let mut rest = blob;
    let Some(name) = part(&mut rest).filter(|name| is_type(name)) else { return false };
    if part(&mut rest).is_none_or(<[u8]>::is_empty) {
        return false;
    }
    // behind its first number a certificate has fields of other forms, for example the time when it ends
    if name.windows(6).any(|part| part == b"-cert-") {
        return true;
    }
    while !rest.is_empty() {
        if part(&mut rest).is_none() {
            return false;
        }
    }
    true
}

/// The fingerprint, when the word is a whole public key.
pub(super) fn print(word: &[u8]) -> Option<KeyPrint> {
    // sshd passes over the white space that does not part words
    let letters: Vec<u8> = word.iter().copied().filter(|byte| !matches!(byte, b'\r' | b'\n' | 0x0b | 0x0c)).collect();
    let blob = STANDARD.decode(letters).ok()?;
    if !is_whole(&blob) {
        return None;
    }
    // SSH prints the SHA-256 of a public key everywhere, also in the journal
    KeyPrint::try_from(format!("SHA256:{}", STANDARD_NO_PAD.encode(sha256(&blob)))).ok()
}

/// The fingerprint of a key that is to be let in. `None`: it is not whole, it is another type than it says, or it is a certificate, which opens nothing
/// from a key file.
pub(super) fn print_of(line: &KeyLine) -> Option<KeyPrint> {
    let (kind, key) = line.as_str().split_once(' ')?;
    let blob = STANDARD.decode(key).ok()?;
    let is_of_its_kind = part(&mut &blob[..]) == Some(kind.as_bytes()) && !kind.contains("-cert-");
    if is_of_its_kind { print(key.as_bytes()) } else { None }
}

/// What stands behind the options of a line. An option can hold blanks between quotes: `command="date -u" ssh-ed25519 AAAA...`.
fn behind_options(line: &[u8]) -> &[u8] {
    let (mut at, mut quoted) = (0, false);
    while let Some(byte) = line.get(at) {
        match byte {
            b'\\' if line.get(at + 1) == Some(&b'"') => at += 1,
            b'"' => quoted = !quoted,
            byte if is_blank(*byte) && !quoted => break,
            _ => {}
        }
        at += 1;
    }
    line.get(at..).unwrap_or_default()
}

/// A line without the end of the line, and without what sshd does not read: it stops at a zero.
fn trimmed(line: &[u8]) -> &[u8] {
    let line = line.split(|byte| *byte == 0).next().unwrap_or_default();
    line.trim_ascii()
}

fn is_empty(line: &[u8]) -> bool {
    line.is_empty() || line.starts_with(b"#")
}

/// The key at the beginning of `text`.
fn key_at(text: &[u8]) -> Option<Key> {
    let mut words = words(text);
    let kind = words.next().filter(|kind| is_type(kind))?;
    let print = print(words.next()?)?;
    let about: Vec<_> = [kind].into_iter().chain(words).map(String::from_utf8_lossy).collect();
    Some(Key::Is { print, about: about.join(" ").into() })
}

/// The key of a line: at its beginning, or behind its options.
fn key(line: &[u8]) -> Option<Key> {
    key_at(line).or_else(|| key_at(behind_options(line)))
}

/// The options of a line with a key, with the blank behind them.
fn options(line: &[u8]) -> Vec<u8> {
    if key_at(line).is_some() {
        return Vec::new();
    }
    let mut options = line[..line.len() - behind_options(line).len()].to_vec();
    options.push(b' ');
    options
}

/// The lines of a key file that count. A line that this program cannot read is among them: a hidden key would be the one that stays.
pub(super) fn listed(text: &Text) -> impl Iterator<Item = Key> + '_ {
    let lines = text.bytes.split(|byte| *byte == b'\n').map(trimmed).filter(|line| !is_empty(line));
    lines.map(|line| key(line).unwrap_or_else(|| Key::Unreadable { line: Shown::from(&*String::from_utf8_lossy(line)) }))
}

/// Whether this key lets somebody in with this file.
pub(super) fn has(text: &Text, wanted: &KeyPrint) -> bool {
    listed(text).any(|key| matches!(key, Key::Is { print, .. } if print == *wanted))
}

/// A key file with one more key.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum With {
    /// It has not the key that the new one is to be like.
    NotLike,
    /// The new key is in it already.
    Same,
    Now(Vec<u8>),
}

/// Puts a line for the key `line`, whose fingerprint is `new`, behind the first line with the key `like`, with the same options. Every other line stays byte
/// for byte.
pub(super) fn with(text: &Text, line: &KeyLine, new: &KeyPrint, like: &KeyPrint) -> With {
    if !has(text, like) {
        return With::NotLike;
    }
    if has(text, new) {
        return With::Same;
    }
    let mut now = Vec::with_capacity(text.bytes.len() + line.as_str().len() + 64);
    let mut is_in = false;
    for old in text.bytes.split_inclusive(|byte| *byte == b'\n') {
        now.extend_from_slice(old);
        let read = trimmed(old);
        if is_in || is_empty(read) || !matches!(key(read), Some(Key::Is { print, .. }) if print == *like) {
            continue;
        }
        is_in = true;
        if !old.ends_with(b"\n") {
            now.push(b'\n');
        }
        now.extend_from_slice(&options(read));
        now.extend_from_slice(line.as_str().as_bytes());
        now.extend_from_slice(b" azlin-workspace\n");
    }
    With::Now(now)
}

/// A key file in which a key opens something else.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Opening {
    /// The key is not in it.
    NotThere,
    /// It opens this already.
    Same,
    Now(Vec<u8>),
    OtherOptions,
}

/// Puts `only` in front of the lines with this key, or takes it away there. `only` are the options for [`Opens::OnlyOrders`]. Every other line stays byte
/// for byte.
pub(super) fn opening(text: &Text, wanted: &KeyPrint, opens: Opens, only: &str) -> Opening {
    let mut now = Vec::with_capacity(text.bytes.len() + 128);
    let (mut is_there, mut is_changed) = (false, false);
    for line in text.bytes.split_inclusive(|byte| *byte == b'\n') {
        let read = trimmed(line);
        if is_empty(read) || !matches!(key(read), Some(Key::Is { print, .. }) if print == *wanted) {
            now.extend_from_slice(line);
            continue;
        }
        is_there = true;
        let options = options(read);
        let is_only = match options.trim_ascii_end() {
            b"" => false,
            other if other == only.as_bytes() => true,
            _ => return Opening::OtherOptions,
        };
        let before = match (opens, is_only) {
            (Opens::OnlyOrders, true) | (Opens::Shell, false) => {
                now.extend_from_slice(line);
                continue;
            }
            (Opens::OnlyOrders, false) => format!("{only} "),
            (Opens::Shell, true) => String::new(),
        };
        is_changed = true;
        now.extend_from_slice(before.as_bytes());
        now.extend_from_slice(if is_only { behind_options(read).trim_ascii_start() } else { read });
        now.push(b'\n');
    }
    match (is_there, is_changed) {
        (false, _) => Opening::NotThere,
        (true, false) => Opening::Same,
        (true, true) => Opening::Now(now),
    }
}

/// A key file without some keys.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Without {
    /// None of them is in it.
    Same,
    Now(Vec<u8>),
    /// A line has one of them and the key of the app too.
    TakesOwn,
}

/// Leaves out each line in which one of these keys stands, wherever it stands. Every other line stays byte for byte.
pub(super) fn without(text: &Text, keys: &BTreeSet<KeyPrint>, keep: &KeyPrint) -> Without {
    let mut now = Vec::with_capacity(text.bytes.len());
    for line in text.bytes.split_inclusive(|byte| *byte == b'\n') {
        let read = trimmed(line);
        let stand: BTreeSet<KeyPrint> = if is_empty(read) { BTreeSet::new() } else { words(read).filter_map(print).collect() };
        if stand.is_disjoint(keys) {
            now.extend_from_slice(line);
        } else if stand.contains(keep) {
            return Without::TakesOwn;
        }
    }
    if now.len() == text.bytes.len() { Without::Same } else { Without::Now(now) }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;

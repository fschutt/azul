//! The work behind the orders about the copy of the mail in the drive.
//!
//! `azdrive` is one program with two services. Its contract (`libs/deliver/CONTRACT.md`) names these files:
//!
//! ```text
//! azlin-deliver.service   reads the mail and seals it          /etc/azlin/rules.json, /etc/azlin/drop.json
//! azlin-sync.service      brings the sealed mail to the storage    /etc/azlin/drive.json, and the key for the storage
//! ```
//!
//! The key for the storage lies in `/etc/azlin/drive.credentials.json`, locked with a key of this server (`systemd-creds`). A copy of the disk without that
//! one shows nothing. systemd opens it in memory for the second service alone.
//!
//! `azdrive` is started by systemd (`systemd-run`) with the account of its service, and never by root itself: what it reads was written by strangers, for
//! example an address in a mail.

use std::{
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azlin_known::Read;
use azlin_metrics::units;
use azlin_orders::{
    server::{account, Account, Carried, Content, FileOf, Place, Right},
    Digest, Left,
};
use azlin_run_program::Input;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    mail::program::upgrade::{works, Works},
    programs::{self, Coming, NotIn, Says},
    system::{as_nobody, as_service, Answered, Said, System},
};
use crate::{
    drive::{Again, Back, Base64, Brought, Copying, Done, Drive, Key, Looked, MailboxSays, No, OldMail, Order, Rules, Runs, Service, Services, StorageSays, Then, Version, FILE_MOST},
    mail::{ways::Sender, Address},
    Seen,
};

pub(super) const PROGRAM: &str = "/usr/local/bin/azdrive";
/// The word with which it is asked for its version. It answers `azdrive 0.5.0` in the first line.
const VERSION: &str = "version";
const FOLDER: &str = "/etc/azlin";
/// The group of all accounts of `azdrive`.
const GROUP: &str = "azlin";

/// The files of both services.
static UNITS: [(&str, &str); 2] = [("/etc/systemd/system/azlin-deliver.service", units::DELIVER), ("/etc/systemd/system/azlin-sync.service", units::SYNC)];
/// The folders of root. The first service reads its passwords in the last one, and nobody but root can list them.
static FOLDERS: [(&str, u32); 3] = [(FOLDER, 0o755), ("/etc/azlin/mailboxes", 0o711), ("/var/lib/azlin", 0o755)];
/// Where the first service puts the sealed mail for the second one. New files in it belong to the group.
const SPOOL: &str = "/var/lib/azlin/spool";

pub const RULES: &str = "/etc/azlin/rules.json";
/// The public key that the mail is sealed to.
pub const SEAL_TO: &str = "/etc/azlin/drop.json";
pub const DRIVE: &str = "/etc/azlin/drive.json";

/// The key for the storage, locked with the one of this server.
pub const KEY: &str = "/etc/azlin/drive.credentials.json";
/// One that is tried and not in use.
const KEY_NEW: &str = "/etc/azlin/drive.credentials.json.new";
const KEY_MOST: u64 = 64 << 10;
/// How long the files of the services can be. `azdrive` reads no more either.
const SAID_MOST: u64 = 1 << 20;
/// What systemd calls it. It locks the name in with the key, so that no other file can take its place.
const KEY_NAME: &str = "drive-key";
/// Where the second service reads the open key while it runs.
pub const OPEN_KEY: &str = "/run/credentials/azlin-sync.service/drive-key";

/// The lines that have systemd open the key for the second service.
const KEY_LINES_FOLDER: &str = "/etc/systemd/system/azlin-sync.service.d";
pub const KEY_LINES: &str = "/etc/systemd/system/azlin-sync.service.d/azlin-key.conf";

/// A new key is tried in a service of its own, while the copying goes on with the old one.
const TRY_SERVICE: &str = "azlin-key-try.service";
const TRY_OPEN_KEY: &str = "/run/credentials/azlin-key-try.service/drive-key";

/// How many lines of the record go into an answer.
const RECORD_LINES: &str = "50";

const TO_ANSWER: Duration = Duration::from_secs(30);
/// The storage is asked whether it lets this server in. One server after the other may not answer.
const TO_TRY: Duration = Duration::from_secs(90);
const TO_BRING_BACK: Duration = Duration::from_secs(15 * 60);

/// One of the services of `azdrive`: the two of this file, and the look once a minute.
pub(super) struct Side {
    pub(super) service: &'static str,
    pub(super) account: &'static str,
    /// The first word for `azdrive`.
    pub(super) word: &'static str,
}

static READS: Side = Side { service: "azlin-deliver.service", account: "azlin-deliver", word: "deliver" };
static SENDS: Side = Side { service: "azlin-sync.service", account: "azlin-sync", word: "sync" };

impl Side {
    /// Runs `azdrive` as a service with the account of this side. It can write in its own folders and nowhere else.
    pub(super) fn azdrive(&self, system: &dyn System, more: &[&str], words: &[&str], input: Input, time: Duration) -> Said {
        let (user, group, limit) = (format!("--property=User={}", self.account), format!("--property=Group={}", self.account), format!("--property=RuntimeMaxSec={}", time.as_secs()));
        let as_service = [
            "--wait",
            "--collect",
            "--quiet",
            "--pipe",
            &user,
            &group,
            "--property=SupplementaryGroups=azlin",
            &limit,
            "--property=NoNewPrivileges=yes",
            "--property=CapabilityBoundingSet=",
            "--property=ProtectSystem=strict",
            "--property=ProtectHome=yes",
            "--property=PrivateTmp=yes",
            // without the `-` a server that does not have the folder yet would not start it
            "--property=ReadWritePaths=-/var/lib/azlin",
        ];
        // systemd ends it when its time is over. The rest is for systemd itself
        system.said("systemd-run", &[&as_service[..], more, &["--", PROGRAM, self.word], words].concat(), input, time + Duration::from_secs(30))
    }

    /// What it prints about something, when it can say it.
    fn says(&self, system: &dyn System, words: &[&str]) -> Seen<String> {
        match self.azdrive(system, &[], words, Input::Closed, TO_ANSWER) {
            Said::Code { code: 0, printed } => Seen::Known(printed),
            Said::Code { .. } | Said::NotThere | Said::NoAnswer => Seen::NotKnown,
        }
    }

    pub(super) fn runs(&self, system: &dyn System) -> Seen<Runs> {
        match system.ask("systemctl", &["is-active", "--quiet", self.service]) {
            Answered::Well(_) => Seen::Known(Runs::Yes),
            Answered::Badly => Seen::Known(Runs::No),
            Answered::NotThere | Answered::NoAnswer => Seen::NotKnown,
        }
    }

    fn look(&self, system: &dyn System) -> Service {
        Service { runs: self.runs(system), status: self.says(system, &["status", "--json"]) }
    }

    fn account(&self, place: &Place) -> Result<Account, No> {
        match account(place, self.account) {
            Read::Known(account) => Ok(account),
            Read::NotThere => Err(No::NoProgram),
            Read::NotKnown(_) => Err(No::NotRead),
        }
    }
}

fn well(answered: Answered) -> Result<(), No> {
    match answered {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(No::NotStarted),
    }
}

/// systemd counts the starts of a service, and does not start one that was started five times in ten seconds. The count begins anew here.
fn count_anew(system: &dyn System) {
    let _counts: Answered = system.ask("systemctl", &["reset-failed", READS.service, SENDS.service]);
}

/// Starts both services with what their files say now, and at every start of the server from now on.
fn start(system: &dyn System) -> Result<(), No> {
    well(system.ask("systemctl", &["daemon-reload"]))?;
    well(system.ask("systemctl", &["enable", "--quiet", READS.service, SENDS.service]))?;
    count_anew(system);
    well(system.ask("systemctl", &["restart", READS.service, SENDS.service]))
}

/// `azdrive` is on this server, as far as this program can see. systemd says it for certain when it starts it.
pub(super) fn program_is_there(place: &Place) -> Result<(), No> {
    match place.open(Path::new(PROGRAM)) {
        // on an older Debian the group `staff` may write in the folder, so the file is there and does not count as one of root
        Read::Known(_) | Read::NotKnown(_) => Ok(()),
        Read::NotThere => Err(No::NoProgram),
    }
}

// ---- the files ----

/// The form of both files that `azdrive` reads today.
const FORM: u32 = 2;

/// `drive.json`
#[derive(Serialize)]
struct DriveFile<'a> {
    version: u32,
    storage: &'a str,
    cluster: &'a str,
    space: &'a str,
    /// Where the key lies.
    key: &'static str,
}

/// `drop.json`. It names the storage too, because `azdrive` deletes only mail for which enough servers of this storage have signed. The first service
/// reads it and cannot read the other file, so the second one cannot tell it of another storage.
#[derive(Serialize)]
struct DropFile<'a> {
    version: u32,
    storage: StorageName<'a>,
    space: &'a str,
    request: &'a str,
    /// The public key of the request.
    key: &'a str,
}

#[derive(Serialize)]
struct StorageName<'a> {
    root: &'a str,
    cluster: &'a str,
}

/// `drive.json`, read again.
#[derive(Deserialize)]
struct DriveSaid {
    storage: String,
    cluster: String,
    space: String,
}

/// `drop.json`, read again.
#[derive(Deserialize)]
struct DropSaid {
    space: String,
    key: String,
}

/// `rules.json`. What is not in it has the value that `azdrive` gives it.
#[derive(Serialize)]
struct RulesFile {
    version: u32,
    mailboxes: Vec<MailboxRule>,
}

#[derive(Serialize)]
struct MailboxRule {
    address: String,
    login: String,
    password_file: String,
    delete_after_sync: bool,
    delay_seconds: u64,
    /// What happens to the mail from before.
    backlog: &'static str,
}

/// The key as `azdrive` reads it.
#[derive(Serialize)]
struct KeyFile<'a> {
    version: u32,
    account: &'a str,
    member: &'a str,
    key: &'a str,
}

fn json(value: &impl Serialize) -> Result<Content, No> {
    let mut bytes = Zeroizing::new(serde_json::to_vec_pretty(value).map_err(|_| No::NotWritten)?);
    bytes.push(b'\n');
    Ok(Content { bytes, mode: 0o600 })
}

/// The files of both services: `drive.json` and `drop.json`.
///
/// # Errors
///
/// None that a value of an order can cause.
pub fn drive_files(drive: &Drive) -> Result<[Content; 2], No> {
    let Drive { storage, cluster, root, space, request, seal_to } = drive;
    let link = DriveFile { version: FORM, storage: storage.as_str(), cluster: cluster.as_str(), space: space.as_str(), key: OPEN_KEY };
    let name = StorageName { root: root.as_str(), cluster: cluster.as_str() };
    Ok([json(&link)?, json(&DropFile { version: FORM, storage: name, space: space.as_str(), request: request.as_str(), key: seal_to.as_str() })?])
}

/// What a file of the services says, when it is there.
fn of_service<T: DeserializeOwned>(place: &Place, path: &str, side: &Side) -> Result<Option<T>, No> {
    let owner = match account(place, side.account) {
        Read::Known(owner) => owner,
        // the service was never on this server, and a file without it does nothing
        Read::NotThere => return Ok(None),
        Read::NotKnown(_) => return Err(No::NotRead),
    };
    match place.read_for(Path::new(path), SAID_MOST, owner) {
        Read::Known(content) => serde_json::from_slice(&content.bytes).map(Some).map_err(|_| No::NotRead),
        Read::NotThere => Ok(None),
        Read::NotKnown(_) => Err(No::NotRead),
    }
}

/// Where the copies of the mail go, and who can open them, each behind the number of the space:
///
/// ```text
/// 2222... -> eu1 azlin://203.0.113.7:12611
/// 2222... -> key 0123456789abcdef0123456789abcdef
/// ```
///
/// It goes on after the one who set it has left, so it is listed with everything else that sends mail elsewhere. Only the devices of the team have the other
/// half of the key, unless somebody gave the server a key of his own. The digits are the first ones of the SHA-384 of the key as it stands in the file.
pub(super) fn copies(place: &Place) -> Result<Vec<Sender>, No> {
    let storage = of_service(place, DRIVE, &SENDS)?.map(|DriveSaid { storage, cluster, space }| {
        // behind the address are the keys of the storage, 200 digits of them
        let address = storage.split_once("://").map_or(storage.as_str(), |(_, rest)| rest).split('/').next().unwrap_or_default();
        (space, format!("{cluster} azlin://{address}"))
    });
    let seal_to = of_service(place, SEAL_TO, &READS)?.map(|DropSaid { space, key }| {
        let digits = Digest::of(key.as_bytes()).to_string();
        (space, format!("key {}", digits.get(..32).unwrap_or(&digits)))
    });
    Ok([storage, seal_to].into_iter().flatten().map(|(space, to)| Sender { name: space.into(), to: vec![to.into()] }).collect())
}

/// `rules.json`
///
/// # Errors
///
/// None that a value of an order can cause.
pub fn rules_file(rules: &Rules) -> Result<Content, No> {
    let mailboxes = rules.iter().map(|(address, then)| {
        let (delete_after_sync, delay_seconds, backlog) = match *then {
            Then::Stays => (false, 0, "copy"),
            Then::Goes { after, old: OldMail::Stays } => (true, after.into(), "copy"),
            Then::Goes { after, old: OldMail::Goes } => (true, after.into(), "copy_delete"),
        };
        let password_file = super::mail::copy_file(address).display().to_string();
        MailboxRule { address: address.to_string(), login: address.to_string(), password_file, delete_after_sync, delay_seconds, backlog }
    });
    json(&RulesFile { version: 1, mailboxes: mailboxes.collect() })
}

/// The key as one line. Its place in the memory is large enough from the start, because a text that grows leaves its old bytes behind.
///
/// # Errors
///
/// [`No::KeyUnfit`].
pub fn key_text(key: &Key) -> Result<Zeroizing<Vec<u8>>, No> {
    key.check().map_err(|_| No::KeyUnfit)?;
    let mut text = Zeroizing::new(Vec::with_capacity(Key::MOST + 256));
    let file = KeyFile { version: FORM, account: key.account.as_str(), member: key.member.as_str(), key: key.key.expose() };
    serde_json::to_writer(&mut *text, &file).map_err(|_| No::KeyUnfit)?;
    Ok(text)
}

// ---- the program ----

/// Why there is no such account.
pub(super) enum NotMade {
    /// It could not be read whether it is there.
    NotRead,
    Refused,
}

/// The number of [`GROUP`], which is made when it is missing.
fn make_group(system: &dyn System, did: &mut Brought) -> Result<u32, NotMade> {
    let ask = || match system.ask("getent", &["group", GROUP]) {
        // azlin:x:990:azlin-deliver
        Answered::Well(line) => line.trim().split(':').nth(2).and_then(|number| number.parse().ok()).map(Some).ok_or(NotMade::NotRead),
        Answered::Badly => Ok(None),
        Answered::NotThere | Answered::NoAnswer => Err(NotMade::NotRead),
    };
    if let Some(number) = ask()? {
        return Ok(number);
    }
    as_service(system, &["groupadd", "--system", GROUP], NotMade::Refused)?;
    *did = Brought::New;
    ask()?.ok_or(NotMade::Refused)
}

/// The number of [`GROUP`] and the account `name`, which nobody can sign in with. Each is made when it is missing.
///
/// systemd gives a service the group, so an account that is there already does not have to be in it.
pub(super) fn make_account(name: &str, system: &dyn System, place: &Place, did: &mut Brought) -> Result<(u32, Account), NotMade> {
    let group = make_group(system, did)?;
    let find = || match account(place, name) {
        Read::Known(account) => Ok(Some(account)),
        Read::NotThere => Ok(None),
        Read::NotKnown(_) => Err(NotMade::NotRead),
    };
    if let Some(account) = find()? {
        return Ok((group, account));
    }
    let words = ["useradd", "--system", "--user-group", "--no-create-home", "--home-dir", "/var/lib/azlin", "--shell", "/usr/sbin/nologin", "--groups", GROUP, name];
    as_service(system, &words, NotMade::Refused)?;
    *did = Brought::New;
    Ok((group, find()?.ok_or(NotMade::Refused)?))
}

/// A folder that belongs to an account.
struct Belongs<'a> {
    path: &'a str,
    mode: u32,
    account: (&'a str, u32),
    group: (&'a str, u32),
}

impl Belongs<'_> {
    fn make(&self, system: &dyn System, place: &Place, did: &mut Brought) -> Result<(), No> {
        let Belongs { path, mode, account: (account, user), group: (group, number) } = *self;
        let as_it_should_be = match fs::symlink_metadata(place.at(Path::new(path))) {
            Ok(about) => about.is_dir() && (about.mode() & 0o7777, about.uid(), about.gid()) == (mode, user, number),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(_) => return Err(No::NotRead),
        };
        if as_it_should_be {
            return Ok(());
        }
        *did = Brought::New;
        as_service(system, &["install", "-d", "-m", &format!("{mode:04o}"), "-o", account, "-g", group, path], No::NoAccount)
    }
}

/// The accounts, the folders and the files of both services. Each step leaves alone what is as it should be.
fn make_services(system: &dyn System, place: &Place, did: &mut Brought) -> Result<(), No> {
    for (path, mode) in FOLDERS {
        place.make_folder(Path::new(path), mode).map_err(|_| No::NotWritten)?;
    }
    for (side, folder) in [(&READS, "/var/lib/azlin/state"), (&SENDS, "/var/lib/azlin/sync")] {
        let (group, Account { user, group: own, .. }) = make_account(side.account, system, place, did).map_err(|no| match no {
            NotMade::NotRead => No::NotRead,
            NotMade::Refused => No::NoAccount,
        })?;
        let account = (side.account, user);
        Belongs { path: folder, mode: 0o700, account, group: (side.account, own) }.make(system, place, did)?;
        if side.service == READS.service {
            Belongs { path: SPOOL, mode: 0o2770, account, group: (GROUP, group) }.make(system, place, did)?;
        }
    }
    for (path, text) in UNITS {
        let wanted = Content { bytes: Zeroizing::new(text.as_bytes().to_vec()), mode: 0o644 };
        match place.read(Path::new(path), 64 << 10) {
            Read::Known(is) if is == wanted => continue,
            Read::Known(_) | Read::NotThere => {}
            Read::NotKnown(_) => return Err(No::NotRead),
        }
        place.put(Path::new(path), &wanted).map_err(|_| No::NotWritten)?;
        *did = Brought::New;
    }
    Ok(())
}

/// Puts the program into its place, when the one there is another and no newer one.
fn put_program(version: Version, sha384: Digest, file: &FileOf, system: &dyn System, place: &Place, did: &mut Brought) -> Result<(), No> {
    let FileOf::Here(file) = file else { return Err(No::NotRead) };
    match place.read(Path::new(PROGRAM), FILE_MOST) {
        Read::Known(is) if is.mode == 0o755 && Digest::of(&is.bytes) == sha384 => return Ok(()),
        Read::Known(_) => match programs::version_of(system, PROGRAM, VERSION) {
            Says::Version(is) if is > version => return Err(No::Newer(is)),
            Says::Version(_) | Says::None | Says::Nothing => {}
        },
        Read::NotThere => {}
        Read::NotKnown(_) => return Err(No::NotRead),
    }
    let mut from = file.from_the_start().map_err(|_| No::NotRead)?;
    let coming = Coming { to: Path::new(PROGRAM), asked: VERSION, version };
    programs::bring(system, place, coming, |to| io::copy(&mut from, to).map(drop::<u64>).map_err(|error| NotIn::of(&error))).map_err(|no| match no {
        NotIn::File => No::NotRead,
        NotIn::NoRoom => No::NoRoom,
        NotIn::NotWritten => No::NotWritten,
        NotIn::OtherVersion => No::OtherVersion,
        NotIn::DoesNotStart => No::DoesNotStart,
    })?;
    *did = Brought::New;
    Ok(())
}

fn bring(version: Version, sha384: Digest, file: &FileOf, system: &dyn System, place: &Place) -> Carried<Done, No> {
    let mut did = Brought::AsItWas;
    let all = put_program(version, sha384, file, system, place, &mut did).and_then(|()| make_services(system, place, &mut did)).and_then(|()| {
        well(system.ask("systemctl", &["daemon-reload"]))?;
        count_anew(system);
        // one that runs goes on with the new program, also when an order before ended just here. One that does not run stays as it is
        well(system.ask("systemctl", &["try-restart", READS.service, SENDS.service]))
    });
    match (all, did) {
        (Ok(()), did) => Carried::Done(Done::Brought(did)),
        (Err(why), Brought::New) => half(why),
        (Err(why), Brought::AsItWas) => Carried::No(why),
    }
}

// ---- the orders ----

fn look(system: &dyn System, place: &Place) -> Looked {
    match program_is_there(place) {
        Ok(()) => {}
        Err(_) => return Looked::NoProgram,
    }
    Looked::There(Box::new(Services {
        reads: READS.look(system),
        sends: SENDS.look(system),
        record: READS.says(system, &["journal", "--tail", RECORD_LINES]),
        now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(Seen::NotKnown, |since| Seen::Known(since.as_secs())),
        version: match as_nobody(system, &[PROGRAM, VERSION], Input::Closed, TO_ANSWER) {
            // the lines below the first one are about its files
            Said::Code { code: 0, printed } => printed.lines().next().map_or(Seen::NotKnown, |line| Seen::Known(line.into())),
            Said::Code { .. } | Said::NotThere | Said::NoAnswer => Seen::NotKnown,
        },
    }))
}

/// Something that was begun and stays half done.
fn half(why: No) -> Carried<Done, No> {
    Carried::Stopped { why, left: Left::Changed }
}

/// What `azdrive deliver key` prints. It makes the key when there is none, in the folder of the first service.
fn show_sender(system: &dyn System, place: &Place) -> Carried<Done, No> {
    if let Err(no) = program_is_there(place).and_then(|()| READS.account(place).map(drop)) {
        return Carried::No(no);
    }
    let printed = match READS.azdrive(system, &[], &["key"], Input::Closed, TO_ANSWER) {
        Said::Code { code: 0, printed } => printed,
        Said::Code { .. } | Said::NotThere => return Carried::No(No::Refused),
        Said::NoAnswer => return Carried::NotSeen,
    };
    let key = printed.lines().find_map(|line| line.trim().strip_prefix("SENDER="));
    match key.map(|key| Base64::try_from(key.to_string())) {
        Some(Ok(key)) => Carried::Done(Done::Sender(key)),
        // one from before it signed
        Some(Err(_)) | None => Carried::No(No::OldProgram),
    }
}

fn set_drive(drive: &Drive, system: &dyn System, place: &Place) -> Carried<Done, No> {
    let ready = || -> Result<_, No> {
        program_is_there(place)?;
        let (files, reads, sends) = (drive_files(drive)?, READS.account(place)?, SENDS.account(place)?);
        place.make_folder(Path::new(FOLDER), 0o755).map_err(|_| No::NotWritten)?;
        Ok((files, reads, sends))
    };
    let ([link, seal_to], reads, sends) = match ready() {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    if place.put_for(Path::new(DRIVE), &link, sends).is_err() {
        return Carried::No(No::NotWritten);
    }
    if place.put_for(Path::new(SEAL_TO), &seal_to, reads).is_err() {
        return half(No::NotWritten);
    }
    match place.open(Path::new(KEY)) {
        // the first service would not come up without it, and the copies would have nowhere to go
        Read::NotThere => Carried::Done(Done::DriveSet(Copying::WaitsForKey)),
        Read::NotKnown(_) => half(No::NotRead),
        Read::Known(_) => match start(system) {
            Ok(()) => Carried::Done(Done::DriveSet(Copying::Started)),
            Err(why) => half(why),
        },
    }
}

fn set_rules(rules: &Rules, system: &dyn System, place: &Place) -> Carried<Done, No> {
    let write = || -> Result<(), No> {
        let (file, account) = (rules_file(rules)?, READS.account(place)?);
        place.make_folder(Path::new(FOLDER), 0o755).and_then(|()| place.put_for(Path::new(RULES), &file, account)).map_err(|_| No::NotWritten)
    };
    if let Err(no) = write() {
        return Carried::No(no);
    }
    count_anew(system);
    // one that does not run stays as it is
    match well(system.ask("systemctl", &["try-restart", READS.service])) {
        Ok(()) => Carried::Done(Done::RulesSet),
        Err(why) => half(why),
    }
}

/// What `azdrive` says about a key, in the words of its contract.
fn about_key(code: i32, printed: &str) -> Result<(), No> {
    // 200 and more are from systemd: it could not start the program at all
    if code >= 200 || (code == 1 && printed.trim().is_empty()) {
        return Err(No::KeyNotOpened);
    }
    let value = |name: &str| printed.lines().find_map(|line| line.trim().strip_prefix(name));
    if let Some(problem) = value("AZ-DRIFT=") {
        return Err(match problem {
            // this program has written the file, so the one that reads it knows only an older form
            "link-bad:version" | "program-too-old" => No::OldProgram,
            "storage-down" => No::Storage(StorageSays::Down),
            "storage-denied" => No::Storage(StorageSays::Denied),
            "storage-full" | "storage-readonly" => No::Storage(StorageSays::Full),
            "storage-other" => No::Storage(StorageSays::OtherStorage),
            "key-missing" | "key-unreadable" => No::KeyNotOpened,
            "key-bad" => No::KeyUnfit,
            // where the client of the storage keeps the list of its servers
            "state-unusable" => No::NotWritten,
            problem if problem.starts_with("link-bad") => No::NoDrive,
            _ => No::Storage(StorageSays::Other),
        });
    }
    match (value("AZ-MISSING="), value("SIGNED_IN=")) {
        (Some(_), _) => Err(No::NoDrive),
        (None, Some("yes")) => Ok(()),
        (None, Some(_) | None) => Err(No::OldProgram),
    }
}

/// Asks the storage about the key in [`KEY_NEW`].
fn try_key(system: &dyn System) -> Result<(), No> {
    // one of an earlier order that was cut off
    for word in ["stop", "reset-failed"] {
        let _gone: Answered = system.ask("systemctl", &[word, TRY_SERVICE]);
    }
    let (service, key) = (format!("--unit={TRY_SERVICE}"), format!("--property=LoadCredentialEncrypted={KEY_NAME}:{KEY_NEW}"));
    match SENDS.azdrive(system, &[&service, &key], &["check", "--online", "--key", TRY_OPEN_KEY], Input::Closed, TO_TRY) {
        Said::Code { code, printed } => about_key(code, &printed),
        Said::NotThere => Err(No::NotStarted),
        Said::NoAnswer => Err(No::KeyNotOpened),
    }
}

/// Whether the second service has the open key. systemd says that a service is started before that.
fn key_is_open(system: &dyn System, place: &Place) -> Result<(), No> {
    for _ in 0..30 {
        if fs::metadata(place.at(Path::new(OPEN_KEY))).is_ok_and(|file| file.len() > 0) {
            return Ok(());
        }
        system.wait(Duration::from_millis(500));
    }
    Err(No::KeyNotOpened)
}

/// Whether both services still run after some seconds. One that cannot work ends at once, and systemd starts it again every ten seconds.
fn both_stay(system: &dyn System) -> Result<(), No> {
    for _ in 0..5 {
        system.wait(Duration::from_secs(1));
        if [&READS, &SENDS].iter().any(|side| side.runs(system) != Seen::Known(Runs::Yes)) {
            return Err(No::DidNotStay);
        }
    }
    Ok(())
}

/// Starts the copying with the key in [`KEY`].
fn go_on_with_key(system: &dyn System, place: &Place) -> Result<(), No> {
    let lines = Content { bytes: Zeroizing::new(format!("[Service]\nLoadCredentialEncrypted={KEY_NAME}:{KEY}\n").into_bytes()), mode: 0o644 };
    place.make_folder(Path::new(KEY_LINES_FOLDER), 0o755).and_then(|()| place.put(Path::new(KEY_LINES), &lines)).map_err(|_| No::NotWritten)?;
    start(system)?;
    key_is_open(system, place)
}

fn give_key(key: &Key, system: &dyn System, place: &Place) -> Carried<Done, No> {
    let ready = || -> Result<_, No> {
        program_is_there(place)?;
        let open = key_text(key)?;
        // the locked key comes back as a text. No program writes the open one anywhere
        let locked = match system.said("systemd-creds", &["encrypt", &format!("--name={KEY_NAME}"), "-", "-"], Input::Bytes(open), TO_ANSWER) {
            Said::Code { code: 0, printed } if !printed.trim().is_empty() => printed,
            Said::Code { .. } | Said::NotThere | Said::NoAnswer => return Err(No::NoSeal),
        };
        let old = match place.read(Path::new(KEY), KEY_MOST) {
            Read::Known(old) => Some(old),
            Read::NotThere => None,
            Read::NotKnown(_) => return Err(No::NotRead),
        };
        let locked = Content { bytes: Zeroizing::new(locked.into_bytes()), mode: 0o600 };
        // on a server that got no other order about the drive yet, the folder is missing
        place.make_folder(Path::new(FOLDER), 0o755).and_then(|()| place.put(Path::new(KEY_NEW), &locked)).map_err(|_| No::NotWritten)?;
        Ok(old)
    };
    let old = match ready() {
        Ok(old) => old,
        Err(no) => return Carried::No(no),
    };
    if let Err(no) = try_key(system) {
        // drop: it is locked, nobody uses it, and the next key takes its name
        let _ = place.remove(Path::new(KEY_NEW));
        return Carried::No(no);
    }
    let taken = place.rename(Path::new(KEY_NEW), Path::new(KEY)).map_err(|_| No::NotWritten).and_then(|()| go_on_with_key(system, place)).and_then(|()| both_stay(system));
    let Err(why) = taken else { return Carried::Done(Done::KeyKept) };
    let back = match old {
        Some(old) => place.put(Path::new(KEY), &old).map_err(|_| No::NotWritten).and_then(|()| go_on_with_key(system, place)),
        None => take_off(system, place),
    };
    Carried::Stopped {
        why,
        left: match back {
            Ok(()) => Left::AsBefore,
            Err(_) => Left::NotKnown,
        },
    }
}

/// Stops both services and takes the key away.
fn take_off(system: &dyn System, place: &Place) -> Result<(), No> {
    // whether they ended is looked at below: a service that is not on this server answers with an error here
    let _ended: Answered = system.ask("systemctl", &["stop", TRY_SERVICE]);
    for side in [&SENDS, &READS] {
        let _ended: Answered = system.ask("systemctl", &["disable", "--now", "--quiet", side.service]);
    }
    for path in [KEY, KEY_NEW, KEY_LINES] {
        place.remove(Path::new(path)).map_err(|_| No::NotWritten)?;
    }
    well(system.ask("systemctl", &["daemon-reload"]))?;
    if [&READS, &SENDS].iter().any(|side| side.runs(system) != Seen::Known(Runs::No)) || fs::metadata(place.at(Path::new(OPEN_KEY))).is_ok() {
        return Err(No::StillRuns);
    }
    Ok(())
}

/// `hold` and `release`, in the words of `azdrive`.
fn deleting(word: &str, address: &Address, system: &dyn System, place: &Place, done: Done) -> Carried<Done, No> {
    if let Err(no) = program_is_there(place) {
        return Carried::No(no);
    }
    match READS.azdrive(system, &[], &[word, "--mailbox", &address.to_string()], Input::Closed, TO_ANSWER) {
        Said::Code { code: 0, .. } => Carried::Done(done),
        Said::Code { .. } | Said::NotThere => Carried::No(No::Refused),
        Said::NoAnswer => Carried::NotSeen,
    }
}

/// What `azdrive` says about the mail that it put back.
fn about_mail(printed: &str, copying: Again) -> Carried<Done, No> {
    let value = |name: &str| printed.lines().find_map(|line| line.trim().strip_prefix(name));
    let count = |name: &str| value(name).and_then(|count| count.parse::<u64>().ok());
    if let (Some(restored), Some(present), Some(failed)) = (count("RESTORED="), count("PRESENT="), count("FAILED=")) {
        return Carried::Done(Done::Back(Back { restored, present, failed, copying }));
    }
    let problem = value("AZ-ERROR=").unwrap_or_default();
    // it stops at the first message that does not go, and the ones before it are back
    half(No::Mailbox(match problem.split(':').next().unwrap_or(problem) {
        "mailbox-unknown" | "rules-missing" => MailboxSays::NoRule,
        "password-missing" | "password-bad" | "jmap-denied" => MailboxSays::Password,
        "jmap-down" => MailboxSays::Down,
        "jmap-quota" => MailboxSays::TooMuch,
        _ => MailboxSays::Other,
    }))
}

fn bring_back(address: &Address, file: &FileOf, system: &dyn System, place: &Place) -> Carried<Done, No> {
    let ready = || -> Result<_, No> {
        match works(place) {
            Works::No => {}
            // the old version may come back with the mailboxes as they were before, and the app would count these messages as back
            Works::Yes => return Err(No::Mailbox(MailboxSays::Upgrading)),
            Works::NotKnown => return Err(No::NotRead),
        }
        program_is_there(place)?;
        let FileOf::Here(file) = file else { return Err(No::NotRead) };
        let copies = file.from_the_start().and_then(fs::File::try_clone).map_err(|_| No::NotRead)?;
        // a server without a key has the service switched off, and it stays off
        let was_on = match system.ask("systemctl", &["is-enabled", "--quiet", READS.service]) {
            Answered::Well(_) => Runs::Yes,
            Answered::Badly => Runs::No,
            Answered::NotThere | Answered::NoAnswer => return Err(No::NotRead),
        };
        // two at a time cannot write the record of the messages
        match system.ask("systemctl", &["stop", READS.service]) {
            Answered::Well(_) => Ok((copies, was_on)),
            Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(No::StillRuns),
        }
    };
    let (copies, was_on) = match ready() {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    let said = READS.azdrive(system, &[], &["restore", "--mailbox", &address.to_string()], Input::File(copies), TO_BRING_BACK);
    let copying = match was_on {
        Runs::No => Again::AsBefore,
        Runs::Yes => {
            count_anew(system);
            match system.ask("systemctl", &["start", READS.service]) {
                Answered::Well(_) => Again::AsBefore,
                Answered::Badly | Answered::NotThere | Answered::NoAnswer => Again::Stands,
            }
        }
    };
    match said {
        Said::Code { printed, .. } => about_mail(&printed, copying),
        Said::NotThere => Carried::No(No::NotStarted),
        Said::NoAnswer => Carried::NotSeen,
    }
}

/// What an order needs beyond the files of root.
#[must_use]
pub fn rights(order: &Order) -> &'static [Right] {
    match order {
        Order::Look | Order::StopDeleting { .. } | Order::GoOnDeleting { .. } | Order::BringBack { .. } => &[],
        // systemd-run makes the accounts and their folders. The rest belongs to root
        Order::Bring { .. } => &[],
        // `azdrive` makes the key in a folder of its own account
        Order::ShowSender => &[],
        // the files belong to the accounts of the services
        Order::SetDrive { .. } | Order::SetRules { .. } => &[Right::Files],
        // systemd gives the open key to the account of its service, and the chip that locks it belongs to an account of its own
        Order::GiveKey { .. } | Order::TakeKey => &[Right::Files],
    }
}

/// Carries the order out.
pub fn carry_out(order: Order, system: &dyn System, place: &Place, file: &FileOf) -> Carried<Done, No> {
    match order {
        Order::Look => Carried::Done(Done::Looked(look(system, place))),
        Order::Bring { version, sha384, bytes: _ } => bring(version, sha384, file, system, place),
        Order::ShowSender => show_sender(system, place),
        Order::SetDrive { drive } => set_drive(&drive, system, place),
        Order::SetRules { rules } => set_rules(&rules, system, place),
        Order::GiveKey { key } => give_key(&key, system, place),
        Order::TakeKey => match take_off(system, place) {
            Ok(()) => Carried::Done(Done::KeyTaken),
            Err(why) => half(why),
        },
        Order::StopDeleting { address } => deleting("hold", &address, system, place, Done::DeletingStopped),
        Order::GoOnDeleting { address } => deleting("release", &address, system, place, Done::DeletingGoesOn),
        Order::BringBack { address, sha384: _, bytes: _ } => bring_back(&address, file, system, place),
    }
}

#[cfg(test)]
#[path = "drive_test.rs"]
mod drive_test;

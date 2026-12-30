//! `azworkspace-vmupgrade`: the upgrade of the mail server on a real computer you own.
//!
//! It sets up the OLD version (`--from`) as the app does, makes a mailbox, and sends one mail to it. Then:
//!
//! 1. an upgrade to a version that nobody brought is refused before anything stops;
//! 2. a newer version that ends as soon as it is started: the server goes back by itself, and the mail is there as before;
//! 3. the upgrade to `--to`. The service that does the work is killed in the middle, as when the power goes, and the app that began it asks no more: the
//!    server goes on by itself, refuses other changes meanwhile, and a second app sees how it ends;
//! 4. the mail count is as before, a new mail arrives, and the data from before are in a folder of root.
//!
//! The computer is changed for real. `--fresh` first takes an earlier mail server away, with its mail, and is allowed only for `127.0.0.1` and
//! `localhost`: a CI runner, never a server that holds mail. Without it the trial refuses a computer that has a mail server. `--firewall ufw` says that
//! ufw is on there, and the look at the server has to say so too.

use std::{collections::BTreeSet, io::Write as _, process::ExitCode};

use azlin_orders::Digest;
use azul_storage::transport::Transport;
use azworkspace_core::{
    mail_setup::{version_of, MailOrders as _, MailServer},
    mail_upgrade::{Finish, Mark, UpStep},
    server_orders::{
        program::{Data, Done, Order, Program, Trouble, Upgrade, Version},
        OtherFirewall, Seen,
    },
    ssh::Command,
    stalwart_files::ReleaseFile,
    stalwart_plan::{Spec, StepState},
    timing::SystemPace,
};
use azworkspace_testbeds::{
    curl::Curl,
    hand_in::{hand_in, Handed},
    trial::{finish, Flag, Login, Place, Trial, Verdict, Way},
};
use flate2::{write::GzEncoder, Compression};

const HELP: &str = "usage: azworkspace-vmupgrade USER@HOST [--from v1.3.2] [--to VERSION] [--firewall none|ufw] [--fresh]";

/// The version before the one that the app installs. The hashes are the ones that the app had when it installed it.
const OLD_VERSION: &str = "v1.3.2";
static OLD_FILES: [(&str, &str, u64); 2] = [
    ("x86_64-unknown-linux-musl", "4013516dedf155dc5ca5d2e6e8c07fbd751211eea4d7ad0724417eacd5b04dd0", 72_787_782),
    ("aarch64-unknown-linux-musl", "9f8ee51605dcea55e3bd881f462ef8a2d72bc67b74c7968bb8ef4eec288b127b", 65_916_305),
];

/// Takes a mail server away, with its mail and everything that this trial left.
static RESET: Command = Command::fixed(
    r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; if [ -f /etc/systemd/system/stalwart.service ]; then $SUDO systemctl disable --now --quiet stalwart.service || exit 1; fi; $SUDO rm -rf /etc/systemd/system/stalwart.service /opt/stalwart /var/lib/stalwart /etc/stalwart /var/log/stalwart /var/lib/azlin-root/mail && $SUDO systemctl daemon-reload"#,
);
/// The upgrade's own service ends in the middle, without a word. systemd starts it again after a minute.
static KILL: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO systemctl kill --signal=KILL azlin-mail-upgrade.service"#);
/// Whether the folder in the first line of the input is there, and who can enter it.
static FOLDER: Command = Command::fixed(r#"IFS= read -r folder; SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO stat -c "%F" -- "$folder/data" && $SUDO stat -c "%a %U" /var/lib/azlin-root/mail"#);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    /// A mail server that is there goes away first.
    Reset,
    Nothing,
}

/// A mail server that ends as soon as it is started. Asked for its version, it prints its own last line, and that one is written behind this text.
static BROKEN: &str = "#!/bin/sh\nif [ \"$1\" = --version ]; then tail -n 1 \"$0\"; exit 0; fi\nexit 1\n";

/// An archive as the releases have it, with a program that says it is `version` and ends as soon as it is started.
fn broken(version: Version) -> Result<Vec<u8>, String> {
    let program = [BROKEN.as_bytes(), version.to_string().as_bytes(), b"\n"].concat();
    let mut header = [0_u8; 512];
    let mut put = |at: usize, text: &str| header[at..at + text.len()].copy_from_slice(text.as_bytes());
    put(0, "stalwart");
    put(100, "0000755");
    put(108, "0000000");
    put(116, "0000000");
    put(124, &format!("{:011o}", program.len()));
    put(136, "00000000000");
    // the field of the checksum counts as spaces
    put(148, "        ");
    put(156, "0");
    put(257, "ustar");
    put(263, "00");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    let mut archive = header.to_vec();
    archive.extend_from_slice(&program);
    archive.resize(archive.len().next_multiple_of(512) + 1024, 0);
    let mut packed = GzEncoder::new(Vec::new(), Compression::default());
    packed.write_all(&archive).and_then(|()| packed.finish()).map_err(|error| format!("the archive: {error}"))
}

/// The mail server of the trial and its mailbox, before and after each upgrade.
struct Bed<'a> {
    trial: &'a Trial,
    http: &'a dyn Transport,
    host: &'a str,
    login: Login,
}

impl<'a> Bed<'a> {
    fn server(&'a self, spec: &'a Spec) -> MailServer<'a> {
        MailServer { orders: self.trial, http: self.http, spec }
    }

    fn send(&self, subject: &str) -> Result<Handed, String> {
        let to = &self.login.user;
        hand_in(self.host, "probe@example.net", to, &format!("From: probe@example.net\nTo: {to}\nSubject: {subject}\n\nthe mail of the trial\n"))
    }

    fn runs(&self, spec: &Spec) -> Result<Program, String> {
        Ok(self.server(spec).look().map_err(|words| format!("look: {words}"))?.program)
    }

    /// Watches the upgrade that works on the server, as an app does that did not begin it.
    fn watch(&self, spec: &Spec) -> Result<Finish, String> {
        let mut on_step = |step: UpStep, mark: Mark| println!("step {} {mark:?}", step.name());
        let finish = self.server(spec).watch_upgrade(&SystemPace, &mut on_step).map_err(|words| format!("watch: {words}"))?;
        for line in finish.lines().iter().chain(&finish.why()).chain(&finish.worse()) {
            println!("  {line}");
        }
        Ok(finish)
    }

    fn begin(&self, to: Version) -> Result<(), String> {
        match self.trial.mail(Order::Upgrade { to }, &[]) {
            Ok(Done::UpgradeBegun) => Ok(()),
            Ok(other) => Err(format!("the answer of another order: {other:?}")),
            Err(words) => Err(words.to_string()),
        }
    }
}

fn run(args: &[String]) -> Result<Verdict, String> {
    let (mut from, mut to, mut others, mut before) = (OLD_VERSION.to_string(), None, BTreeSet::new(), Before::Nothing);
    let place = Place::read(args, "vmupgrade", &mut |_, flag, value| {
        match flag {
            "--from" => from = value()?,
            "--to" => to = Some(value()?),
            "--firewall" => {
                others = match value()?.as_str() {
                    "none" => BTreeSet::new(),
                    "ufw" => BTreeSet::from([OtherFirewall::Ufw]),
                    other => return Err(format!("--firewall {other}: none or ufw")),
                }
            }
            "--fresh" => before = Before::Reset,
            _ => return Ok(Flag::Other),
        }
        Ok(Flag::Known)
    })?;
    if before == Before::Reset && !["127.0.0.1", "localhost"].contains(&place.host.as_str()) {
        return Err("--fresh takes the mail server away: it is allowed only for 127.0.0.1 and localhost".to_string());
    }
    let mut v = Verdict::default();
    let trial = place.sign_in(Way::KeyFile)?;
    let http: &dyn Transport = &Curl;
    let mut old = place.spec(Some(&from))?;
    old.files.extend(OLD_FILES.iter().map(|(triple, sha256, size)| ReleaseFile::published(OLD_VERSION, triple, sha256, *size)));
    let new = place.spec(to.as_deref())?;
    let number = |spec: &Spec| version_of(&spec.release.stalwart).map_err(|words| words.to_string());
    let (from, to) = (number(&old)?, number(&new)?);

    let locked = trial.lock_down()?;
    v.say(true, format!("the server is locked down, and this trial still gets in. Open: {:?}", locked.open));
    match before {
        Before::Reset => {
            trial.text(RESET, &[]).map_err(|why| format!("the mail server from before does not go: {why}"))?;
        }
        Before::Nothing => {}
    }
    let look = |spec: &Spec| MailServer { orders: &trial, http, spec }.look().map_err(|words| format!("look: {words}"));
    match look(&old)?.program {
        Program::None => {}
        there => return Err(format!("there is a mail server on this computer already ({there:?}). Run again with --fresh on a computer that is meant for it.")),
    }
    let around = trial.around().map_err(|words| format!("look around: {words}"))?;
    v.say(around.others == Seen::Known(others.clone()), format!("the other firewalls that are on: {:?}, expected {others:?}", around.others));

    trial.set_up(http, &old, &format!("set up {from}"))?;
    let bed = Bed { trial: &trial, http, host: &place.host, login: trial.mailbox(&place.address())? };
    let handed = bed.send("the first mail")?;
    v.say(handed == Handed::Taken, format!("the old version takes a mail: {handed:?}"));
    let mails = trial.count_up_to(&bed.login, 1)?;
    v.say(mails == 1 && bed.runs(&new)? == Program::Is(from), format!("{from} runs, and {mails} mail is in the mailbox"));

    println!("--- 1. a version that nobody brought");
    let refused = bed.begin(to);
    let stand = look(&new)?;
    v.say(refused.is_err() && stand.program == Program::Is(from) && stand.upgrade == Upgrade::None, format!("the server refuses it: {refused:?}, and nothing has begun: {:?}", stand.upgrade));
    v.say(trial.count(&bed.login)? == mails, "the mail server did not stop for it");

    println!("--- 2. a newer version that ends as soon as it is started");
    let bad = Version { patch: to.patch.saturating_add(100), ..to };
    let archive = broken(bad)?;
    let brought = trial.mail(Order::Bring { version: bad, sha384: Digest::of(&archive), bytes: archive.len() as u64 }, &archive);
    v.say(brought == Ok(Done::Brought), format!("the archive of {bad} is brought: {}", brought.map_or_else(|words| words.to_string(), |_| "yes".to_string())));
    bed.begin(bad)?;
    let finish = bed.watch(&new)?;
    let Finish::WentBack { from: back, why, now, data } = &finish else { return Err(format!("the broken version stayed: {finish:?}")) };
    v.say(*back == from && why.contains(&Trouble::DoesNotStart), format!("the server went back to {back} because of {why:?}"));
    v.say(now.is_empty() && bed.runs(&new)? == Program::Is(from), format!("nothing is worse than before: {now:?}"));
    v.say(matches!(data, Data::FromTheCopy { .. }), format!("the copy took the place of the data: {data:?}"));
    let after = trial.count_up_to(&bed.login, mails)?;
    v.say(after == mails, format!("{mails} mail before and {after} after"));
    let handed = bed.send("the mail in between")?;
    v.say(handed == Handed::Taken, format!("the old version takes mail again: {handed:?}"));
    let mails = trial.count_up_to(&bed.login, mails + 1)?;
    v.say(mails == 2, format!("{mails} mails are in the mailbox"));

    println!("--- 3. the upgrade to {to}, with a service that is killed in the middle");
    trial.bring(http, &new, to)?;
    bed.begin(to)?;
    let killed = trial.text(KILL, &[]);
    v.say(killed.is_ok(), format!("the service that does the work is killed: {killed:?}"));
    let stand = look(&new)?;
    v.say(matches!(stand.upgrade, Upgrade::Works { .. }), format!("the upgrade is not over: {:?}", stand.upgrade));
    let refused = trial.mail(Order::Restart, &[]).err().map(|words| words.key);
    v.say(refused.as_deref() == Some("azworkspace-mail-program-upgrading"), format!("nothing else changes the mail server meanwhile: {refused:?}"));
    let finish = bed.watch(&new)?;
    let Finish::Upgraded { to: runs, copy } = &finish else { return Err(format!("the upgrade did not work: {finish:?}")) };
    v.say(*runs == to && bed.runs(&new)? == Program::Is(to), format!("{runs} runs"));

    println!("--- 4. what is left");
    let after = trial.count_up_to(&bed.login, mails)?;
    v.say(after == mails, format!("{mails} mails before and {after} after"));
    let handed = bed.send("the last mail")?;
    v.say(handed == Handed::Taken, format!("the new version takes mail: {handed:?}"));
    let last = trial.count_up_to(&bed.login, mails + 1)?;
    v.say(last == mails + 1, format!("it arrives: {last} mails"));
    let folder = trial.text(FOLDER, format!("{copy}\n").as_bytes())?;
    v.say(folder == "directory\n700 root\n", format!("the data from before are in {copy}, and only root enters: {folder:?}"));
    let (steps, set_up) = trial.set_up(http, &new, "the set-up of the app over the new version")?;
    v.say(set_up.drift.is_empty() && steps.iter().all(|(_, did)| *did == StepState::Unchanged), format!("finds all as it should be: {steps:?}, {:?}", set_up.drift));
    Ok(v)
}

fn main() -> ExitCode {
    finish("vmupgrade", HELP, run)
}

//! The work behind the orders for the graphs.
//!
//! The numbers of a look come from `azlin_metrics::host`, which `azdrive monitor sample` uses too. This file reads the files and starts the programs that
//! it names.
//!
//! What an outsider can have a hand in is read by a program without the rights of root: `azdrive monitor` runs with the account of the timer, and
//! `openssl` with one that systemd makes for that moment.

use std::{
    fs::File,
    io::{ErrorKind, Read as _},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azlin_known::Read;
use azlin_metrics::{
    host::{self, Got, Machine, Paper, Question, UnitName, MAIL_UNITS},
    units, Limits,
};
use azlin_orders::{
    server::{account, Carried, Content, Place, Right},
    Left,
};
use azlin_run_program::Input;
use zeroize::Zeroizing;

use super::{
    drive::{Side, PROGRAM},
    mail::{self, MailServer},
    outside,
    system::{as_nobody, Answered, Said, System},
};
use crate::{
    drive::Runs,
    names::DnsName,
    watch::{
        reputation::{Reputation, HOSTS_MOST, NAMES_MOST},
        Done, History, Mail, No, Order, Server, Timer,
    },
    Seen,
};

static MONITOR: Side = Side { service: "azlin-monitor.timer", account: "azlin-monitor", word: "monitor" };
/// The group of all programs that have to do with the drive.
const GROUP: &str = "azlin";
const HOME: &str = "/var/lib/azlin/monitor";
const SERVICE_FILE: &str = "/etc/systemd/system/azlin-monitor.service";
const TIMER_FILE: &str = "/etc/systemd/system/azlin-monitor.timer";

/// How much of a file of `/proc` is read.
const PAPER_MOST: u64 = 1 << 20;
/// How long one page of the history is. The app reads 1 MiB, and the quotes in these lines get a stroke each on the way.
const PAGE_BYTES: &str = "700000";

const TO_ANSWER: Duration = Duration::from_secs(30);
/// For a program that needs nothing of this server but its loopback address.
const SHORT: Duration = Duration::from_secs(20);

/// Where a mail server takes mail from others.
const MAIL_PORT: u16 = 25;

/// How `azdrive` ends when it does not know a word that it was given.
const WRONG_WORDS: i32 = 64;
/// How `azdrive monitor` ends when a newer version wrote the file, and `check` also when the timer is not alive.
const NOT_WELL: i32 = 2;

/// The server, for [`host::look`].
struct Here<'a> {
    system: &'a dyn System,
    place: &'a Place,
}

impl Machine for Here<'_> {
    fn read(&mut self, paper: Paper) -> Got {
        let mut text = Vec::new();
        match File::open(self.place.at(Path::new(paper.path()))).and_then(|file| file.take(PAPER_MOST).read_to_end(&mut text)) {
            Ok(_) => Got::Text(String::from_utf8_lossy(&text).into_owned()),
            Err(why) if why.kind() == ErrorKind::NotFound => Got::NotThere,
            Err(_) => Got::NotKnown,
        }
    }

    fn ask(&mut self, question: &Question) -> Got {
        let (program, words) = question.command();
        match self.system.said(program, &words, Input::Closed, TO_ANSWER) {
            Said::Code { code: 0, printed } => Got::printed(printed, host::Ended::Well),
            Said::Code { printed, .. } => Got::printed(printed, host::Ended::WithError),
            Said::NotThere => Got::NotThere,
            Said::NoAnswer => Got::NotKnown,
        }
    }

    fn wait(&mut self) {
        self.system.wait(Duration::from_secs(1));
    }
}

fn look(server: Server, system: &dyn System, place: &Place) -> Done {
    let (role, units) = match server {
        Server::Mail => (host::Role::Mail, MAIL_UNITS.iter().filter_map(|name| UnitName::new(name).ok()).collect()),
        Server::Other => (host::Role::Other, Vec::new()),
    };
    Done::Looked(host::look(&mut Here { system, place }, role, &units, &Limits::default()).into_iter().map(Into::into).collect())
}

/// When the certificate ends that the mail server shows for `host`, as `openssl` prints it.
fn certificate_ends(host: &DnsName, system: &dyn System) -> Option<String> {
    // the input is closed, so it ends after it has the certificate. It says with an error that the certificate is not valid, which is no matter here
    let Said::Code { printed, .. } = as_nobody(system, &["openssl", "s_client", "-connect", "127.0.0.1:443", "-servername", host.as_str()], Input::Closed, SHORT) else { return None };
    let (begin, end) = ("-----BEGIN CERTIFICATE-----", "-----END CERTIFICATE-----");
    let from = printed.find(begin)?;
    let to = from + printed[from..].find(end)? + end.len();
    let certificate = Input::Bytes(Zeroizing::new(format!("{}\n", &printed[from..to]).into_bytes()));
    match as_nobody(system, &["openssl", "x509", "-noout", "-enddate"], certificate, SHORT) {
        Said::Code { code: 0, printed } => printed.trim().strip_prefix("notAfter=").map(str::to_string),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => None,
    }
}

fn look_mail(host: &DnsName, server: &dyn MailServer, system: &dyn System, place: &Place) -> Done {
    Done::Mail(Mail {
        waiting: mail::waiting(server, place).map_or(Seen::NotKnown, Seen::Known),
        certificate_ends: certificate_ends(host, system).map_or(Seen::NotKnown, |text| Seen::Known(text.into())),
        now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(Seen::NotKnown, |since| Seen::Known(since.as_secs())),
    })
}

fn look_reputation(names: &[DnsName], domain: &DnsName, server: &dyn MailServer, system: &dyn System, place: &Place) -> Result<Done, No> {
    if names.len() > NAMES_MOST {
        return Err(No::TooMany);
    }
    Ok(Done::Reputation(Reputation {
        names: if names.is_empty() { Vec::new() } else { outside::addresses(system, names) },
        deliveries: mail::deliveries(place),
        reports: mail::reports(server, place, domain).map_or(Seen::NotKnown, Seen::Known),
    }))
}

fn knock(hosts: &[DnsName], system: &dyn System) -> Result<Done, No> {
    if hosts.len() > HOSTS_MOST {
        return Err(No::TooMany);
    }
    outside::knock(system, hosts, MAIL_PORT).map(Done::Knocked).ok_or(No::NoAnswer)
}

/// What stands between a question and the numbers that the timer wrote down.
enum Before {
    NoProgram,
    NoTimer,
    Nothing,
}

fn before(place: &Place) -> Result<Before, No> {
    match (program_is_there(place), account(place, MONITOR.account)) {
        (Err(_), _) => Ok(Before::NoProgram),
        (Ok(()), Read::Known(_)) => Ok(Before::Nothing),
        (Ok(()), Read::NotThere) => Ok(Before::NoTimer),
        (Ok(()), Read::NotKnown(_)) => Err(No::NotRead),
    }
}

fn program_is_there(place: &Place) -> Result<(), No> {
    super::drive::program_is_there(place).map_err(|_| No::NoProgram)
}

fn history(since: u64, system: &dyn System, place: &Place) -> Result<History, No> {
    match before(place)? {
        Before::NoProgram => return Ok(History::NoProgram),
        Before::NoTimer => return Ok(History::NoTimer),
        Before::Nothing => {}
    }
    match MONITOR.azdrive(system, &[], &["dump", "--since", &since.to_string(), "--bytes", PAGE_BYTES], Input::Closed, TO_ANSWER) {
        Said::Code { code: 0, printed } => Ok(History::Page(printed)),
        Said::Code { code: WRONG_WORDS | NOT_WELL, .. } => Ok(History::OldProgram),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => Err(No::NotRead),
    }
}

fn timer(system: &dyn System, place: &Place) -> Result<Timer, No> {
    match before(place)? {
        Before::NoProgram => return Ok(Timer::NoProgram),
        Before::NoTimer => return Ok(Timer::NoTimer),
        Before::Nothing => {}
    }
    let printed = match MONITOR.azdrive(system, &[], &["check"], Input::Closed, TO_ANSWER) {
        Said::Code { code: 0 | NOT_WELL, printed } => printed,
        Said::Code { code: WRONG_WORDS, .. } => return Ok(Timer::OldProgram),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => return Err(No::NotRead),
    };
    let value = |name: &str| printed.lines().find_map(|line| line.trim().strip_prefix(name));
    match (value("STATE="), value("NEWEST=").and_then(|newest| newest.parse().ok())) {
        (Some("none"), _) => Ok(Timer::Empty),
        (Some("stale"), Some(newest)) => Ok(Timer::Stale { newest }),
        (Some("ok"), Some(newest)) => Ok(Timer::Alive { newest }),
        // the file is from a newer version than the program
        (None, _) if value("AZ-ERROR=").is_some() => Ok(Timer::OldProgram),
        (Some(_) | None, _) => Err(No::NotRead),
    }
}

/// Runs a program that writes the list of the accounts, or gives a folder away. It runs as a service of its own, because this process has given up the
/// rights for that.
fn as_service(system: &dyn System, words: &[&str], or: No) -> Result<(), No> {
    match system.ask("systemd-run", &[&["--wait", "--collect", "--quiet", "--pipe", "--"][..], words].concat()) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(or),
    }
}

/// The account of the timer, with the folder that it writes in. Each step leaves alone what is there.
///
/// The unit gives it the group that reads the journal, so the account itself is in no more than [`GROUP`].
fn make_account(system: &dyn System, place: &Place) -> Result<(), No> {
    match system.ask("getent", &["group", GROUP]) {
        Answered::Well(_) => {}
        Answered::Badly => as_service(system, &["groupadd", "--system", GROUP], No::NoAccount)?,
        Answered::NotThere | Answered::NoAnswer => return Err(No::NotRead),
    }
    let name = MONITOR.account;
    match account(place, name) {
        Read::Known(_) => {}
        Read::NotThere => {
            as_service(system, &["useradd", "--system", "--user-group", "--no-create-home", "--shell", "/usr/sbin/nologin", "--groups", GROUP, name], No::NoAccount)?;
        }
        Read::NotKnown(_) => return Err(No::NotRead),
    }
    as_service(system, &["install", "-d", "-m", "0755", "-o", "root", "-g", "root", "/var/lib/azlin"], No::NoAccount)?;
    as_service(system, &["install", "-d", "-m", "0750", "-o", name, "-g", name, HOME], No::NoAccount)
}

fn write_units(place: &Place) -> Result<(), No> {
    let file = |text: &str| Content { bytes: Zeroizing::new(text.as_bytes().to_vec()), mode: 0o644 };
    place
        .put(Path::new(SERVICE_FILE), &file(units::SERVICE))
        .and_then(|()| place.put(Path::new(TIMER_FILE), &file(units::TIMER)))
        .map_err(|_| No::NotWritten)
}

fn start(system: &dyn System) -> Result<(), No> {
    for words in [&["daemon-reload"][..], &["enable", "--now", "--quiet", MONITOR.service]] {
        match system.ask("systemctl", words) {
            Answered::Well(_) => {}
            Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(No::NotStarted),
        }
    }
    match MONITOR.runs(system) {
        Seen::Known(Runs::Yes) => Ok(()),
        Seen::Known(Runs::No) | Seen::NotKnown => Err(No::NotStarted),
    }
}

/// Whether the `azdrive` of this server can write the numbers down. The account of the timer is not there yet, so nobody asks it.
fn program_can(system: &dyn System, place: &Place) -> Result<(), No> {
    program_is_there(place)?;
    match as_nobody(system, &[PROGRAM, "monitor", "print-timer"], Input::Closed, SHORT) {
        Said::Code { code: 0, .. } => Ok(()),
        Said::Code { code: WRONG_WORDS, .. } => Err(No::OldProgram),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => Err(No::NotStarted),
    }
}

fn set_timer(system: &dyn System, place: &Place) -> Carried<Done, No> {
    if let Err(no) = program_can(system, place) {
        return Carried::No(no);
    }
    match make_account(system, place).and_then(|()| write_units(place)).and_then(|()| start(system)) {
        Ok(()) => Carried::Done(Done::TimerSet),
        Err(why) => Carried::Stopped { why, left: Left::Changed },
    }
}

/// What an order needs beyond the files of root.
#[must_use]
pub fn rights(order: &Order) -> &'static [Right] {
    match order {
        Order::Look { .. } | Order::Knock { .. } | Order::History { .. } | Order::Timer | Order::SetTimer => &[],
        // the password of the administrator is in a file of the mail server
        Order::LookMail { .. } => &[Right::Files],
        // the log is read with the rights of the mail server
        Order::LookReputation { .. } => &[Right::Files, Right::ChangeUser],
    }
}

/// Carries the order out.
pub fn carry_out(order: &Order, server: &dyn MailServer, system: &dyn System, place: &Place) -> Carried<Done, No> {
    match order {
        Order::Look { server } => Carried::Done(look(*server, system, place)),
        Order::LookMail { host } => Carried::Done(look_mail(host, server, system, place)),
        Order::LookReputation { names, domain } => look_reputation(names, domain, server, system, place).map_or_else(Carried::No, Carried::Done),
        Order::Knock { hosts } => knock(hosts, system).map_or_else(Carried::No, Carried::Done),
        Order::History { since } => history(*since, system, place).map_or_else(Carried::No, |history| Carried::Done(Done::History(history))),
        Order::Timer => timer(system, place).map_or_else(Carried::No, |timer| Carried::Done(Done::Timer(timer))),
        Order::SetTimer => set_timer(system, place),
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod watch_test;

//! `azworkspace-vmtest`: the set-up of a server by Azlin Workspace on a real computer you own, done twice.
//!
//! It signs in with the app's own SSH code, locks the server down, sets the mail server up, makes a mailbox, sends one mail to it, and reads what the
//! server has: the hashes of every file under `/etc/stalwart` and `/etc/azlin` and of the service files, and the number of messages in the mailbox. Then
//! it sets everything up a second time from a model that knows nothing. The second run must say `Unchanged` for every step, and what the server has must
//! be the same. Any difference is printed and the program ends with code 1.
//!
//! Then it puts the program of the mail drive, `azdrive`, on the server: from its published address, again after somebody took it away, from a file on
//! this computer, with a file that is not the one of its entry, and with a version that the program itself does not confirm. `--skip-deliver` leaves this
//! part out, for a computer without a way to the addresses of the list.
//!
//! In between it asks the server for what a stranger must not get: to send mail on to somebody else, at the ports 25, 465 and 587, and the pages of the
//! administration at 80 and 443, also with the password of a mailbox and of the administrator.
//!
//! The computer is changed for real: its firewall closes, nobody signs in with a password any more, and the mail server runs on it. Use a computer that is
//! meant for it (a new virtual machine, a container with systemd, a CI runner). Everything for the server comes from here, so the server itself needs no
//! way to the internet. The one mail goes from this computer to port 25 of the server.

use std::{collections::BTreeMap, fs, path::Path, process::ExitCode, time::Duration};

use azlin_orders::OsRng;
use azul_storage::transport::Transport;
use azworkspace_core::{
    checks::Level,
    dns::Kind,
    dns_records::{mail_records, DkimKey, DmarcPolicy, MailSpec, Role},
    mail_setup::{triple_of, MailServer},
    policy::is_strong,
    server_files::{chosen_binary, program, ServerBinary},
    server_orders::{drive::Brought, program::Version},
    ssh::Command,
    stalwart_plan::{StepId, StepState},
    stalwart_ssh::TcpReach,
    test_mail::Tried,
    timing::{Pace as _, SystemPace},
};
use azworkspace_testbeds::{
    curl::{self, Curl},
    hand_in::{hand_in, Handed},
    trial::{finish, Flag, Login, Place, Steps, Trial, Verdict, Way, OWN_ADDRESS},
};
use serde_json::{json, Value};

const HELP: &str = "usage: azworkspace-vmtest USER@HOST [--skip-deliver] [--key-in-memory] [--russh] [--sign-in-only]";

/// The files that the set-up makes, with their hashes.
static FILES: Command = Command::fixed(
    r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; for d in /etc/stalwart /etc/azlin; do if $SUDO test -d $d; then $SUDO find $d -type f -exec sha256sum {} + || exit 1; fi; done; for u in /etc/systemd/system/stalwart*.service /etc/systemd/system/azlin*.service; do if [ -f $u ]; then sha256sum $u || exit 1; fi; done"#,
);
static TAKE_AWAY: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO rm -f /usr/local/bin/azdrive"#);
/// What is there of `azdrive`, a line for each thing.
static LOOK: Command = Command::fixed(
    r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; if [ -f /usr/local/bin/azdrive ]; then echo "program $(sha256sum /usr/local/bin/azdrive | cut -d " " -f 1)"; fi; for u in azlin-deliver azlin-sync; do if [ -f /etc/systemd/system/$u.service ]; then echo "service $u"; fi; echo "member $u $(id -nG $u)"; done; for d in /etc/azlin /var/lib/azlin /etc/azlin/mailboxes /var/lib/azlin/state /var/lib/azlin/spool /var/lib/azlin/sync; do if $SUDO test -d $d; then echo "folder $($SUDO stat -c "%n %a %U:%G" $d)"; fi; done"#,
);
static LISTENS: Command = Command::fixed("ss -H -l -t -n");
static VERIFY: Command = Command::fixed("systemd-analyze verify /etc/systemd/system/azlin-deliver.service /etc/systemd/system/azlin-sync.service 2>&1");

/// The folders of the contract with their mode and their owner (section 1).
static FOLDERS: [&str; 6] = [
    "folder /etc/azlin 755 root:root",
    "folder /var/lib/azlin 755 root:root",
    "folder /etc/azlin/mailboxes 711 root:root",
    "folder /var/lib/azlin/state 700 azlin-deliver:azlin-deliver",
    "folder /var/lib/azlin/spool 2770 azlin-deliver:azlin",
    "folder /var/lib/azlin/sync 700 azlin-sync:azlin-sync",
];

/// The list that belongs to the programs, as it is checked in: the trial installs what the app would install.
const PUBLISHED_LIST: &str = include_str!("../../../deliver/server-binaries.json");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drive {
    Tried,
    LeftOut,
}

/// How much of the trial is done.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    All(Drive),
    SignIn,
}

fn published_list() -> Result<Vec<ServerBinary>, String> {
    let file: Value = serde_json::from_str(PUBLISHED_LIST).map_err(|error| format!("the list of server programs: {error}"))?;
    if file["published"] != true {
        return Err("the list of server programs says it is not published, its addresses are empty (run again with --skip-deliver)".to_string());
    }
    serde_json::from_value(file["binaries"].clone()).map_err(|error| format!("the list of server programs: {error}"))
}

/// One record of a zone file: the whole name, the type and the value (a TXT value is the quoted
/// pieces put together).
type ZoneRecord = (String, String, String);

fn zone_records(zone: &str, domain: &str) -> Vec<ZoneRecord> {
    const TYPES: [&str; 10] = ["A", "AAAA", "MX", "TXT", "SRV", "CNAME", "TLSA", "CAA", "NS", "SOA"];
    let mut records = Vec::new();
    let mut last = domain.to_string();
    let mut lines = zone.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('$') {
            continue;
        }
        let mut text = trimmed.to_string();
        // a record in parentheses goes on over several lines, up to the closing one
        if text.ends_with('(') {
            for more in lines.by_ref() {
                text.push(' ');
                text.push_str(more.trim());
                if more.trim_end().ends_with(')') {
                    break;
                }
            }
            text = text.replace(['(', ')'], " ");
        }
        let tokens: Vec<&str> = text.split_whitespace().collect();
        if !line.starts_with(char::is_whitespace) {
            let name = tokens[0].trim_end_matches('.').to_ascii_lowercase();
            last = if name == "@" {
                domain.to_string()
            } else if name == domain || name.ends_with(&format!(".{domain}")) {
                name
            } else {
                format!("{name}.{domain}")
            };
        }
        let Some(at) = tokens.iter().position(|t| TYPES.contains(t)) else { continue };
        let rest = tokens[at + 1..].join(" ");
        let value = if rest.contains('"') { rest.split('"').skip(1).step_by(2).collect::<String>() } else { rest };
        records.push((last.clone(), tokens[at].to_string(), value));
    }
    records
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::A => "A",
        Kind::Aaaa => "AAAA",
        Kind::Ns => "NS",
        Kind::Cname => "CNAME",
        Kind::Ptr => "PTR",
        Kind::Mx => "MX",
        Kind::Txt => "TXT",
        Kind::Srv => "SRV",
    }
}

/// The records Stalwart says the domain needs (its own text, `dnsZoneFile`) against the records the app lists. The mail exchanger and the DKIM keys must
/// agree. A difference in any other record is printed as a note: it is what the trial teaches about the real server.
fn zone_comparison(trial: &Trial, admin: &Login, place: &Place, keys: &[DkimKey], v: &mut Verdict) -> Result<(), String> {
    println!("--- the records of the server's own list (dnsZoneFile) against the list of the app");
    let domain = place.domain.to_ascii_lowercase();
    let found = trial.call(admin, "x:Domain/get", json!({ "ids": null, "properties": ["name", "dnsZoneFile"] }))?;
    let own = found["list"].as_array().and_then(|all| all.iter().find(|one| one["name"] == domain.as_str()));
    let Some(zone) = own.and_then(|own| own["dnsZoneFile"].as_str()) else {
        v.say(false, format!("the server gave no dnsZoneFile: {found}"));
        return Ok(());
    };
    println!("the zone file of the server:\n{zone}");
    let theirs = zone_records(zone, &domain);
    v.say(!theirs.is_empty(), format!("the zone file holds {} records", theirs.len()));
    let spec = MailSpec { domain: domain.clone(), server_ip: place.host.parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string()), dkim: keys.to_vec(), dmarc: DmarcPolicy::None };
    let ours = mail_records(&spec);
    let squash = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    for row in &ours {
        let kind = kind_name(row.kind);
        let same_name: Vec<&ZoneRecord> = theirs.iter().filter(|(name, t, _)| *name == row.fqdn && t == kind).collect();
        let equal = same_name.iter().any(|(_, _, value)| squash(value.trim_end_matches('.')) == squash(row.value.trim_end_matches('.')));
        // the names a mail program asks must be the ones Stalwart itself lists
        if matches!(row.role, Role::Alias | Role::Service) {
            v.say(equal, format!("the server lists {kind} {} = {} as the app does", row.fqdn, row.value));
        }
        if equal {
            println!("NOTE both lists have {kind} {}", row.fqdn);
        } else if same_name.is_empty() {
            println!("NOTE only the app lists {kind} {} = {}", row.fqdn, row.value);
        } else {
            println!("NOTE {kind} {} differs: the app says {:?}, the server says {:?}", row.fqdn, row.value, same_name.iter().map(|r| r.2.as_str()).collect::<Vec<_>>());
        }
    }
    for (name, kind, value) in &theirs {
        if kind != "SOA" && kind != "NS" && !ours.iter().any(|row| row.fqdn == *name && kind_name(row.kind) == kind) {
            println!("NOTE only the server lists {kind} {name} = {value}");
        }
    }
    let mx_ok = theirs.iter().any(|(name, t, value)| *name == domain && t == "MX" && value.trim_end_matches('.').ends_with(&format!("mail.{domain}")));
    v.say(mx_ok, format!("the server lists the mail exchanger mail.{domain}"));
    let squashed: String = zone.chars().filter(|c| !c.is_whitespace() && *c != '"').collect();
    for key in keys {
        v.say(squashed.contains(&key.public_key), format!("the key {} that the app reads from the server is in the server's own list", key.selector));
    }
    Ok(())
}

/// Gives the program of `binary` to the server, as the app does.
fn bring(trial: &Trial, binary: &ServerBinary, folder: &Path) -> Result<Brought, String> {
    let bytes = program(binary, folder, &Curl).map_err(|words| words.to_string())?;
    bring_as(trial, binary.number().map_err(|words| words.to_string())?, &bytes)
}

fn bring_as(trial: &Trial, version: Version, bytes: &[u8]) -> Result<Brought, String> {
    trial.order(|server, known| server.bring_drive(known, version, bytes, &mut OsRng)).map_err(|words| words.to_string())
}

/// `azdrive` on a real server: from its address, taken away and brought again, from a file on this computer, and what is refused.
fn drive(trial: &Trial, work: &Path, v: &mut Verdict) -> Result<(), String> {
    let list = published_list()?;
    let triple = triple_of(trial).map_err(|words| format!("the processor: {words}"))?;
    let binary = chosen_binary(&list, triple).map_err(|words| words.to_string())?;
    let wanted = format!("program {}", binary.sha256.to_ascii_lowercase());
    let look = || trial.text(LOOK, &[]).map(|text| text.lines().map(str::to_string).collect::<Vec<String>>());
    let has = |found: &[String], line: &str| found.iter().any(|one| one == line);

    println!("--- azdrive from the address of the list ({triple})");
    trial.text(TAKE_AWAY, &[])?;
    let came = bring(trial, binary, work);
    v.say(came == Ok(Brought::New), format!("the server takes it: {came:?}"));
    let found = look()?;
    let services = ["azlin-deliver", "azlin-sync"];
    v.say(has(&found, &wanted) && services.iter().all(|service| has(&found, &format!("service {service}"))), "the program has the hash of the list, and both services are there");
    let is_member = |service: &&str| found.iter().any(|line| line.strip_prefix(&format!("member {service} ")).is_some_and(|groups| groups.split(' ').any(|group| group == "azlin")));
    v.say(services.iter().all(is_member) && FOLDERS.iter().all(|folder| has(&found, folder)), format!("the accounts, the group and the folders are as in the contract ({found:?})"));
    let verified = trial.run(VERIFY, &[])?;
    v.say(verified.code == 0, format!("systemd takes both service files: {}", String::from_utf8_lossy(&verified.printed).trim()));
    let again = bring(trial, binary, work);
    v.say(again == Ok(Brought::AsItWas) && look()? == found, format!("the same order again changes nothing: {again:?}"));

    println!("--- somebody took it away");
    trial.text(TAKE_AWAY, &[])?;
    let came = bring(trial, binary, work);
    v.say(came == Ok(Brought::New) && look()? == found, format!("it is back: {came:?}"));

    println!("--- azdrive from a file on this computer");
    let bytes = program(binary, work, &Curl).map_err(|words| words.to_string())?;
    let file = "azdrive-of-the-trial";
    fs::write(work.join(file), &bytes).map_err(|error| format!("{file}: {error}"))?;
    // an address that nobody answers at: the file wins
    let local = ServerBinary { url: "https://127.0.0.1:9/never-fetched".to_string(), local_path: Some(file.to_string()), ..binary.clone() };
    trial.text(TAKE_AWAY, &[])?;
    let came = bring(trial, &local, work);
    v.say(came == Ok(Brought::New) && look()? == found, format!("the server takes it: {came:?}"));

    println!("--- a file that is not the one of its entry");
    let mut changed = bytes.clone();
    changed[0] ^= 0xff;
    fs::write(work.join(file), &changed).map_err(|error| format!("{file}: {error}"))?;
    let refused = program(&local, work, &Curl).err();
    v.say(refused.as_ref().is_some_and(|words| words.key == "azworkspace-deliver-binary-bad" && words.get("field") == Some("local_path")), format!("the app does not send it: {refused:?}"));

    println!("--- what the server refuses by itself");
    let next = Version { major: 99, ..binary.number().map_err(|words| words.to_string())? };
    for (what, version, file) in [("a program that is another version than the order says", next, &bytes), ("a file that does not start", next, &changed)] {
        let refused = bring_as(trial, next, file);
        v.say(refused.is_err() && look()? == found, format!("{what} ({version}): {refused:?}, and the one from before is still there"));
    }
    Ok(())
}

/// What the server has: its files with their hashes, and how many messages the mailbox holds.
type State = (BTreeMap<String, String>, u64);

fn state(trial: &Trial, login: &Login, mails: u64) -> Result<State, String> {
    let files = trial.text(FILES, &[])?.lines().filter_map(|line| line.split_once("  ")).map(|(hash, path)| (path.to_string(), hash.to_string())).collect();
    Ok((files, trial.count_up_to(login, mails)?))
}

fn changed(steps: &Steps, state: StepState) -> usize {
    // the last step only looks
    steps.iter().filter(|(step, did)| *step != StepId::Verify && *did == state).count()
}

/// The pages of the administration, of the sign-in for programs, and of the interface that both use.
static CLOSED: [&str; 6] = ["/admin", "/login", "/api/", "/jmap", "/auth/device", "/metrics"];

/// The address at which this program is a stranger. On the server itself it is none at the loopback: the mail server lets that one in.
fn address_for_strangers<'a>(trial: &Trial, place: &'a Place, v: &mut Verdict) -> Result<&'a str, String> {
    match place.host.as_str() {
        "localhost" | "127.0.0.1" | "::1" => {
            v.say(trial.text(OWN_ADDRESS, &[])?.contains("10.99.0.1"), "the server has an address that is not the loopback");
            Ok("10.99.0.1")
        }
        host => Ok(host),
    }
}

/// The address as it stands in a link.
fn in_link(address: &str) -> String {
    if address.contains(':') {
        format!("[{address}]")
    } else {
        address.to_string()
    }
}

/// A server that sends the mail of strangers on is on every list of senders of spam within hours.
fn nothing_is_sent_on(place: &Place, address: &str, login: &Login, v: &mut Verdict) -> Result<(), String> {
    println!("--- mail of a stranger");
    let host = in_link(address);
    let elsewhere = "somebody@example.com";
    for from in ["stranger@example.net", &login.user] {
        let letter = format!("From: {from}\nTo: {elsewhere}\nSubject: azworkspace vmtest\n\nnobody may send this on\n");
        let handed = hand_in(address, from, elsewhere, &letter)?;
        v.say(matches!(&handed, Handed::Refused(why) if why.starts_with('5')), format!("port 25 sends no mail of {from} on: {handed:?}"));

        let file = place.work.join("stranger.eml");
        fs::write(&file, letter).map_err(|error| format!("{}: {error}", file.display()))?;
        for door in ["smtp://HOST:587", "smtps://HOST:465"] {
            let said = curl::send_on(&door.replace("HOST", &host), from, elsewhere, file.to_str().ok_or("a folder that is no text")?)?;
            v.say((500..600).contains(&said), format!("{door} sends no mail of {from} on without a sign-in: {said}"));
        }
    }
    Ok(())
}

/// The pages of the administration answer nobody from outside, also not somebody who knows a password.
fn administration_is_closed(trial: &Trial, address: &str, login: &Login, v: &mut Verdict) -> Result<(), String> {
    println!("--- the administration from outside");
    let host = in_link(address);
    let administrator = trial.administrator()?;
    let user = |login: &Login| curl::kept(format!("{}:{}", login.user, login.password.expose()).as_bytes());
    let (mailbox, administrator) = (user(login), user(&administrator));
    for (who, signed) in [("nobody", None), ("the mailbox", Some(&mailbox)), ("the administrator", Some(&administrator))] {
        let signed = signed.map(|user| std::str::from_utf8(user)).transpose().map_err(|_| "a password that is no text")?.map(|user| ("user", user));
        let mut open = Vec::new();
        for path in CLOSED {
            for scheme in ["https", "http"] {
                match curl::page(&format!("{scheme}://{host}{path}"), signed.as_slice())? {
                    404 => {}
                    said => open.push(format!("{scheme} {path}: {said}")),
                }
            }
        }
        v.say(open.is_empty(), format!("the administration is closed at the public ports for {who}: {open:?}"));
    }
    let listens = trial.text(LISTENS, &[])?;
    let admin: Vec<&str> = listens.lines().filter_map(|line| line.split_whitespace().nth(3)).filter(|address| address.ends_with(":8080")).collect();
    v.say(admin == ["127.0.0.1:8080"], format!("the administration listens on the server alone: {admin:?}"));
    Ok(())
}

/// The way in alone: a command runs, and with the client of the phones the key exchange is one of the strong ones.
fn sign_in(trial: &Trial, way: Way, v: &mut Verdict) -> Result<(), String> {
    v.say(true, "the computer lets the key in and runs a command");
    match way {
        Way::Phone => {
            let ran = trial.ssh.run(&trial.target, "true", Duration::from_secs(30)).map_err(|words| words.to_string())?;
            println!("key exchange used: {}", ran.kex.as_deref().unwrap_or("not known"));
            v.say(ran.kex.as_deref().is_some_and(is_strong), "the key exchange is post-quantum");
        }
        Way::KeyFile | Way::KeyInMemory => {}
    }
    Ok(())
}

fn run(args: &[String]) -> Result<Verdict, String> {
    let (mut way, mut part) = (Way::KeyFile, Part::All(Drive::Tried));
    let place = Place::read(args, "vmtest", &mut |_, flag, _| {
        match flag {
            "--skip-deliver" => part = Part::All(Drive::LeftOut),
            "--sign-in-only" => part = Part::SignIn,
            "--key-in-memory" => way = Way::KeyInMemory,
            "--russh" => way = Way::Phone,
            _ => return Ok(Flag::Other),
        }
        Ok(Flag::Known)
    })?;
    let mut v = Verdict::default();
    let trial = place.sign_in(way)?;
    let with_drive = match part {
        Part::All(drive) => drive,
        Part::SignIn => {
            sign_in(&trial, way, &mut v)?;
            return Ok(v);
        }
    };
    let (http, spec): (&dyn Transport, _) = (&Curl, place.spec(None)?);

    let locked = trial.lock_down()?;
    v.say(true, format!("the server is locked down, and this trial still gets in. Open: {:?}", locked.open));
    let (first, _) = trial.set_up(http, &spec, "first run")?;
    v.say(changed(&first, StepState::Changed) > 0, "the first run changed the server");
    let login = trial.mailbox(&place.address())?;
    let handed = hand_in(&place.host, "probe@example.net", &login.user, &format!("From: probe@example.net\nTo: {}\nSubject: azworkspace vmtest\n\nthe one mail of the trial\n", login.user))?;
    v.say(handed == Handed::Taken, format!("the mail server takes a mail from outside: {handed:?}"));
    let before = state(&trial, &login, 1)?;
    v.say(before.1 >= 1, format!("the mail is in the mailbox ({} there)", before.1));

    let relocked = trial.lock_down()?;
    let (second, set_up) = trial.set_up(http, &spec, "second run")?;
    let after = state(&trial, &login, before.1)?;
    for (step, state) in second.iter().filter(|(step, _)| *step != StepId::Verify) {
        v.say(*state == StepState::Unchanged, format!("second run, step {}: {state:?}", step.name()));
    }
    v.say(set_up.drift.is_empty(), format!("nothing on the server differs from what the app makes: {:?}", set_up.drift));
    v.say(relocked.shut_out.is_empty(), format!("a second lock down shuts no program out: {:?}", relocked.shut_out));
    v.say(!before.0.is_empty() && before.0 == after.0, format!("the hashes of the {} files are the same", before.0.len()));
    for (what, one, other) in [("before", &before.0, &after.0), ("after", &after.0, &before.0)] {
        for (path, hash) in one.iter().filter(|(path, hash)| other.get(*path) != Some(*hash)) {
            println!("  only {what}: {hash} {path}");
        }
    }
    v.say(before.1 == after.1, format!("the mailbox has {} messages before and {} after", before.1, after.1));

    let health = MailServer { orders: &trial, http, spec: &spec }.health(&place.host, &TcpReach::default(), SystemPace.now()).map_err(|words| format!("health: {words}"))?;
    for check in &health {
        println!("health {} {:?}", check.id, check.level);
    }
    v.say(health.iter().all(|check| check.level != Level::Fail), "no check of the health is a failure");
    let tried = trial.order(|server, known| server.try_mailbox(known, &login.user, &login.password, &mut OsRng)).map_err(|words| format!("test mail: {words}"))?;
    v.say(matches!(tried.tried, Tried::Arrived { .. }), format!("the test mail of the app arrives: {:?}", tried.tried));
    let address = address_for_strangers(&trial, &place, &mut v)?;
    nothing_is_sent_on(&place, address, &login, &mut v)?;
    administration_is_closed(&trial, address, &login, &mut v)?;
    zone_comparison(&trial, &trial.administrator()?, &place, &set_up.installed.keys, &mut v)?;
    match with_drive {
        Drive::Tried => drive(&trial, &place.work, &mut v)?,
        Drive::LeftOut => println!("the program of the mail drive was left out (--skip-deliver)"),
    }
    Ok(v)
}

fn main() -> ExitCode {
    finish("vmtest", HELP, run)
}

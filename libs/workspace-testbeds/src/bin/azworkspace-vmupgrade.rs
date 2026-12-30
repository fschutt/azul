//! `azworkspace-vmupgrade`: the upgrade of the mail server against a real computer you own.
//!
//! ```text
//! azworkspace-vmupgrade USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
//!                                 [--mailbox test] [--from v1.1.1] [--to VERSION] [--firewall none|ufw]
//!                                 [--fresh] [--accept-host-key]
//! ```
//!
//! Without `--to` it is the version the app installs.
//!
//! It installs the OLD release (`--from`) with the app's own install code, makes a mailbox, sends
//! one mail to it, and then runs the upgrade of the app four times:
//!
//! 1. to `--to`, but the new server is broken after it started (the test stops it and takes its
//!    program away): the app must go back by itself, put the old data back, keep the data of the
//!    failed try, and leave the mail count as it was;
//! 2. to a release that does not exist (`v9.9.9`): without a checked file the app must refuse it before it stops anything; with the
//!    entry of a file that is not there it must go back by itself and touch no data;
//! 3. to `--to`, but the connection breaks after the copy, the old server is started again and takes a mail, and the user goes on; the
//!    new server breaks: the app must go back, and the mail that came in between must be there;
//! 4. to `--to`: the new version must run, the mail count must be as before, a second mail must
//!    arrive, the copy from before must be on the server (and the copy of the first try moved
//!    aside, not deleted), no marker is left, and port 25 answers.
//!
//! The computer is changed for real. `--fresh` first takes an earlier install of the mail server
//! away (the program, its data, its unit, the copies of earlier upgrades) and is allowed only
//! for `127.0.0.1` and `localhost`: a CI runner, never a server that holds mail. Without it the
//! test refuses a computer that already has the mail server.

use std::{
    fs,
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use azworkspace_core::{
    admin_model::Install,
    limits::Limits,
    ssh::{check_host_key, pin, HostKey, HostTrust, OpenSsh, Output, SshTransport, Target},
    ssh_keys::generate_and_store,
    stalwart_files::{Program, ReleaseFile},
    stalwart_plan::{triple_for, Release, Secret, Spec, StepId, StepState, DEFAULT_CLI, DEFAULT_STALWART},
    stalwart_ssh::{apply_step, check_host, check_step, create_mailbox, install, Event, TcpReach},
    upgrade_run::{dir_of, Finish, Upgrade, UpStep, BACKUP_ROOT, MARKER_FILE},
    words::{Outcome, Words},
};

const HELP: &str = "usage:
  azworkspace-vmupgrade USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
                                  [--mailbox test] [--from v1.1.1] [--to VERSION] [--firewall none|ufw]
                                  [--fresh] [--accept-host-key]";

struct Options {
    user: String,
    host: String,
    port: u16,
    work: PathBuf,
    key: Option<PathBuf>,
    domain: String,
    mailbox: String,
    from: String,
    to: String,
    firewall: String,
    fresh: bool,
    accept_host_key: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut iter = args.iter();
    let target = iter.next().ok_or_else(|| HELP.to_string())?;
    let (user, host) = target.split_once('@').filter(|(u, h)| !u.is_empty() && !h.is_empty()).ok_or_else(|| format!("{target:?} is not USER@HOST\n{HELP}"))?;
    let mut options = Options {
        user: user.to_string(),
        host: host.to_string(),
        port: 22,
        work: PathBuf::from("azworkspace-vmupgrade-work"),
        key: None,
        domain: "example.test".to_string(),
        mailbox: "test".to_string(),
        from: OLD_RELEASE.to_string(),
        to: DEFAULT_STALWART.to_string(),
        firewall: "none".to_string(),
        fresh: false,
        accept_host_key: false,
    };
    while let Some(flag) = iter.next() {
        let mut value = |name: &str| iter.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--port" => options.port = value("--port")?.parse().map_err(|_| "--port needs a number".to_string())?,
            "--work" => options.work = PathBuf::from(value("--work")?),
            "--key" => options.key = Some(PathBuf::from(value("--key")?)),
            "--domain" => options.domain = value("--domain")?,
            "--mailbox" => options.mailbox = value("--mailbox")?,
            "--from" => options.from = value("--from")?,
            "--to" => options.to = value("--to")?,
            "--firewall" => options.firewall = value("--firewall")?,
            "--fresh" => options.fresh = true,
            "--accept-host-key" => options.accept_host_key = true,
            other => return Err(format!("unknown option {other}\n{HELP}")),
        }
    }
    Ok(options)
}

/// The old release the upgrade begins at: the newest one before 1.3.2 whose files the project still has (it took the files of 1.2.0
/// to 1.3.1 away on 2026-12-21).
const OLD_RELEASE: &str = "v1.1.1";
static OLD_FILES: [(&str, &str, u64); 2] = [
    ("x86_64-unknown-linux-musl", "204cb0e473a4fd8226b9cbdb35665ba963d569403135164d0868fdbaf6259fc5", 53_671_879),
    ("aarch64-unknown-linux-musl", "376cb9aa9d6526690028ebabf7731a20fd622b1aafb12d1730aa1ae4cf9f70cc", 50_153_524),
];
/// A release that does not exist.
const NO_RELEASE: &str = "v9.9.9";

/// `spec` with the files of the old release (`--from`), and of a release that does not exist, so that its download is tried.
fn with_test_files(mut spec: Spec) -> Spec {
    for (triple, sha256, size) in &OLD_FILES {
        spec.files.push(ReleaseFile::published(Program::Server, OLD_RELEASE, triple, sha256, *size));
        spec.files.push(ReleaseFile::published(Program::Server, NO_RELEASE, triple, sha256, *size));
    }
    spec
}

/// A password of 32 hexadecimal digits from the system's random numbers.
fn random_password() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// What one test does to the server before the new program starts: the new server is stopped and its
/// program is replaced by one that fails, after it ran long enough to change its data.
const BREAK_AFTER_START: &str = r#"
for _ in $(seq 1 90); do
  [ "$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null || true)" = 200 ] && break
  sleep 1
done
$SUDO systemctl stop stalwart.service
printf '#!/bin/sh\nexit 1\n' | $SUDO tee "$(readlink -f /opt/stalwart/bin)/stalwart" >/dev/null
"#;

/// The real connection, and a way to break the new server once.
struct Breaker<'a> {
    inner: &'a OpenSsh,
    armed: AtomicBool,
    /// Lose the connection once, before the replace step.
    lose: AtomicBool,
}

impl SshTransport for Breaker<'_> {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.inner.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        if script.starts_with("# azlin-upgrade:start") && self.armed.swap(false, Ordering::SeqCst) {
            return self.inner.run(target, &format!("{script}{BREAK_AFTER_START}"), timeout + Duration::from_secs(120));
        }
        if script.contains("\nREPLACE=1\n") && self.lose.swap(false, Ordering::SeqCst) {
            return Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host));
        }
        self.inner.run(target, script, timeout)
    }
}

/// The verdict of the test: every line is printed, one failure fails the test.
struct Verdict {
    ok: bool,
}

impl Verdict {
    fn say(&mut self, good: bool, text: impl AsRef<str>) {
        println!("{} {}", if good { "PASS" } else { "FAIL" }, text.as_ref());
        self.ok &= good;
    }
}

/// What the server looks like from outside the mail server.
#[derive(Debug, PartialEq, Eq)]
struct Facts {
    mails: String,
    /// The folder the link `/opt/stalwart/bin` points to.
    link: String,
    marker: bool,
    port_25: bool,
    /// The folders in the backup folder.
    backups: Vec<String>,
}

fn facts_script(address: &str, password: &str) -> String {
    format!(
        r#"SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo -n"
USERPASS='{address}:{password}'
SESSION=$(curl -s -u "$USERPASS" http://127.0.0.1:8080/jmap/session)
ACCOUNT=$(printf '%s' "$SESSION" | grep -o '"urn:ietf:params:jmap:mail":"[^"]*"' | head -1 | sed 's/.*:"\([^"]*\)"$/\1/')
COUNT=$(curl -s -u "$USERPASS" -H 'Content-Type: application/json' -d '{{"using":["urn:ietf:params:jmap:core","urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{{"accountId":"'"$ACCOUNT"'","calculateTotal":true}},"c"]]}}' http://127.0.0.1:8080/jmap/ | grep -o '"total":[0-9]*' | head -1 | cut -d: -f2)
echo "MAIL-COUNT=${{COUNT:-unknown}}"
echo "LINK=$(readlink /opt/stalwart/bin | sed 's#.*/##')"
if $SUDO test -f {MARKER_FILE}; then echo MARKER=1; else echo MARKER=0; fi
if ss -ltnH 2>/dev/null | awk '{{ print $4 }}' | grep -Eq ':25$'; then echo PORT25=1; else echo PORT25=0; fi
if $SUDO test -d {BACKUP_ROOT}; then $SUDO ls -1 {BACKUP_ROOT} | sed 's/^/BACKUP=/'; fi
true
"#
    )
}

fn facts(ssh: &dyn SshTransport, target: &Target, address: &str, password: &str) -> Result<Facts, String> {
    let output = ssh.run(target, &facts_script(address, password), Duration::from_secs(120)).map_err(|w| format!("facts: {w}"))?;
    let value = |key: &str| output.stdout.lines().find_map(|l| l.strip_prefix(key)).unwrap_or("").trim().to_string();
    let mut backups: Vec<String> = output.stdout.lines().filter_map(|l| l.strip_prefix("BACKUP=")).map(|b| b.trim().to_string()).collect();
    backups.sort();
    Ok(Facts { mails: value("MAIL-COUNT="), link: value("LINK="), marker: value("MARKER=") == "1", port_25: value("PORT25=") == "1", backups })
}

/// The mails of the mailbox, once the server has stored `want` of them.
fn wait_for_mails(ssh: &dyn SshTransport, target: &Target, address: &str, password: &str, want: u32) -> Result<Facts, String> {
    let mut found = facts(ssh, target, address, password)?;
    for _ in 0..15 {
        if found.mails.parse::<u32>().is_ok_and(|n| n >= want) {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
        found = facts(ssh, target, address, password)?;
    }
    Ok(found)
}

fn send_mail(ssh: &dyn SshTransport, target: &Target, address: &str, subject: &str) -> Result<(), String> {
    let script = format!(
        r#"printf 'From: probe@example.net\r\nTo: {address}\r\nSubject: {subject}\r\n\r\nthe mail of the test\r\n' > /tmp/azworkspace-vmupgrade.eml
curl -s --url smtp://127.0.0.1:25 --mail-from probe@example.net --mail-rcpt '{address}' -T /tmp/azworkspace-vmupgrade.eml && echo SENT
rm -f /tmp/azworkspace-vmupgrade.eml
"#
    );
    let output = ssh.run(target, &script, Duration::from_secs(60)).map_err(|w| format!("send: {w}"))?;
    if output.stdout.contains("SENT") {
        Ok(())
    } else {
        Err(format!("the mail was not accepted: {}", output.stderr.trim()))
    }
}

/// Takes an earlier install of the mail server away, on a throwaway computer.
fn reset(ssh: &dyn SshTransport, target: &Target) -> Result<(), String> {
    let script = format!(
        r#"SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo -n"
$SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true
$SUDO systemctl disable stalwart.service >/dev/null 2>&1 || true
$SUDO rm -f /etc/systemd/system/stalwart.service
$SUDO systemctl daemon-reload >/dev/null 2>&1 || true
$SUDO rm -rf /opt/stalwart /var/lib/stalwart /etc/stalwart {BACKUP_ROOT}
if command -v ufw >/dev/null 2>&1; then $SUDO ufw --force delete deny 25/tcp >/dev/null 2>&1 || true; fi
true
"#
    );
    let output = ssh.run(target, &script, Duration::from_secs(120)).map_err(|w| format!("reset: {w}"))?;
    if output.code == 0 {
        Ok(())
    } else {
        Err(format!("reset failed: {}", output.stderr.trim()))
    }
}

fn already_installed(ssh: &dyn SshTransport, target: &Target) -> Result<bool, String> {
    let output = ssh.run(target, "test -e /opt/stalwart/bin && echo YES || echo NO", Duration::from_secs(30)).map_err(|w| format!("look: {w}"))?;
    Ok(output.stdout.contains("YES"))
}

/// One run of the upgrade, with every event printed.
fn upgrade(ssh: &dyn SshTransport, target: &Target, spec: &Spec, limits: &Limits, label: &str) -> Result<Finish, String> {
    println!("--- {label}");
    let reach = TcpReach::default();
    let mut on_event = |step: UpStep, event: &Event| match event {
        Event::Started => println!("step {} ...", step.name()),
        Event::Done(state) => println!("step {} {state:?}", step.name()),
        Event::Failed(words) => println!("step {} FAILED {words}", step.name()),
    };
    let finish = Upgrade::new(ssh, target, &reach, limits).run(spec, &mut on_event).map_err(|w| format!("upgrade: {w}"))?;
    for line in finish.lines() {
        println!("  {line}");
    }
    Ok(finish)
}

fn run(options: &Options) -> Result<bool, String> {
    let limits = Limits::default();
    fs::create_dir_all(&options.work).map_err(|e| format!("cannot make {}: {e}", options.work.display()))?;
    let known_hosts = options.work.join("known_hosts");
    let real = OpenSsh::default();

    let key_path: PathBuf = match &options.key {
        Some(path) => path.clone(),
        None => {
            let existing = options.work.join("vmupgrade.key");
            if existing.exists() {
                existing
            } else {
                let key = generate_and_store(&options.work, "vmupgrade").map_err(|w| format!("key: {w}"))?;
                println!("made a key: {}", key.path);
                PathBuf::from(key.path)
            }
        }
    };
    let target = Target { host: options.host.clone(), port: options.port, user: options.user.clone(), key_path: key_path.clone(), known_hosts: known_hosts.clone() };
    match check_host_key(&real, &known_hosts, &options.host, options.port).map_err(|w| format!("host key: {w}"))? {
        HostTrust::Pinned { fingerprint } => println!("host key {fingerprint} is the pinned one"),
        HostTrust::New(key) => {
            println!("the host shows the key {} ({})", key.fingerprint, key.algorithm);
            if !options.accept_host_key {
                return Err("compare this fingerprint with the one the host shows (ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub), then run again with --accept-host-key".to_string());
            }
            pin(&known_hosts, &key).map_err(|w| format!("pin: {w}"))?;
        }
        HostTrust::Changed { pinned, seen } => return Err(format!("the host key changed: pinned {pinned:?}, now {}", seen.fingerprint)),
    }
    let probe = real.run(&target, "echo ok", Duration::from_secs(30));
    if probe.as_ref().map_or(true, |o| o.code != 0 || !o.stdout.contains("ok")) {
        return Err(format!("cannot sign in as {}@{}", options.user, options.host));
    }

    let ssh = Breaker { inner: &real, armed: AtomicBool::new(false), lose: AtomicBool::new(false) };
    if options.fresh {
        if !matches!(options.host.as_str(), "127.0.0.1" | "localhost") {
            return Err("--fresh takes the mail server away: it is allowed only for 127.0.0.1 and localhost".to_string());
        }
        reset(&ssh, &target)?;
    } else if already_installed(&ssh, &target)? {
        return Err("the mail server is already installed on this computer. Run again with --fresh on a throwaway computer.".to_string());
    }

    let old = with_test_files(Spec::new(&options.domain, Release { stalwart: options.from.clone(), cli: DEFAULT_CLI.to_string() }, &limits).map_err(|w| format!("spec: {w}"))?);
    let new = Spec::new(&options.domain, Release { stalwart: options.to.clone(), cli: DEFAULT_CLI.to_string() }, &limits).map_err(|w| format!("spec: {w}"))?;
    let missing = with_test_files(Spec::new(&options.domain, Release { stalwart: NO_RELEASE.to_string(), cli: DEFAULT_CLI.to_string() }, &limits).map_err(|w| format!("spec: {w}"))?);
    let unchecked = Spec::new(&options.domain, Release { stalwart: NO_RELEASE.to_string(), cli: DEFAULT_CLI.to_string() }, &limits).map_err(|w| format!("spec: {w}"))?;
    let (old_dir, new_dir) = (dir_of(&old.release), dir_of(&new.release));
    let address = format!("{}@{}", options.mailbox, options.domain);
    let password = random_password()?;
    let mut v = Verdict { ok: true };

    // the old install, a mailbox and one mail
    println!("--- install {}", options.from);
    let host = check_host(&ssh, &target, &limits).map_err(|w| format!("host check: {w}"))?;
    let mut model = Install::default();
    let installed = install(&ssh, &target, &old, &host, &mut model, &limits, &mut |step, event| {
        if let Event::Failed(words) = event {
            println!("step {} FAILED {words}", step.name());
        }
    })
    .map_err(|w| format!("install: {w}"))?;
    println!("installed {}, {} DKIM keys", installed.version, installed.keys.len());
    create_mailbox(&ssh, &target, &options.domain, &options.mailbox, Some(&Secret::new(&password)), &limits).map_err(|w| format!("mailbox: {w}"))?;
    send_mail(&ssh, &target, &address, "the first mail")?;
    let before = wait_for_mails(&ssh, &target, &address, &password, 1)?;
    v.say(before.mails == "1", format!("one mail arrived on the old version ({:?})", before.mails));
    v.say(before.link == old_dir && !before.marker && before.port_25, format!("the old version runs from {old_dir}, port 25 answers, no marker ({before:?})"));
    let looked = Upgrade::new(&ssh, &target, &TcpReach::default(), &limits).preflight().map_err(|w| format!("preflight: {w}"))?;
    v.say(looked.firewall == options.firewall, format!("the firewall is {:?}, expected {:?}", looked.firewall, options.firewall));
    v.say(looked.marker.is_none() && looked.current == old_dir, format!("the look before the upgrade finds {} and no marker", looked.current));
    let after_look = facts(&ssh, &target, &address, &password)?;
    v.say(after_look == before, "the look before the upgrade changed nothing");

    // the Download step of the set-up is no upgrade: on a server that has another release it says done and changes nothing
    let triple = triple_for(&host.report.arch).map_err(|w| format!("cpu: {w}"))?;
    let look = check_step(&ssh, &target, &new, StepId::Download, triple, &limits).map_err(|w| format!("look at the download step: {w}"))?;
    v.say(look.is_unchanged(), format!("the look at the download step with {} says {look:?}", options.to));
    let step = apply_step(&ssh, &target, &new, StepId::Download, triple, &limits).map_err(|w| format!("the download step: {w}"))?;
    let after_step = facts(&ssh, &target, &address, &password)?;
    v.say(step == StepState::Unchanged && after_step == before, format!("the download step with {} left the server on {old_dir} ({step:?})", options.to));

    // 1. the new server is broken after it started: the way back with the data
    ssh.armed.store(true, Ordering::SeqCst);
    let first = upgrade(&ssh, &target, &new, &limits, &format!("upgrade to {} with a new server that breaks after it started", options.to))?;
    let Finish::RolledBack { why, back_at, kept, .. } = &first else {
        v.say(false, format!("expected the app to go back by itself, it said {first:?}"));
        return Ok(false);
    };
    v.say(true, format!("the app went back by itself: {why}"));
    let rolled = facts(&ssh, &target, &address, &password)?;
    v.say(back_at.contains(options.from.trim_start_matches('v')), format!("the old version runs again ({back_at:?})"));
    v.say(rolled.link == old_dir && !rolled.marker && rolled.port_25, format!("the link is the old one, no marker, port 25 answers ({rolled:?})"));
    v.say(rolled.mails == before.mails, format!("the mail count is {} before and {} after the way back", before.mails, rolled.mails));
    v.say(kept.contains(&format!("failed-{new_dir}-")), format!("the data of the failed try is kept: {kept}"));
    v.say(rolled.backups.iter().any(|b| b == &old_dir) && rolled.backups.iter().any(|b| b.starts_with("failed-")), format!("the copy and the failed data are in {BACKUP_ROOT}: {:?}", rolled.backups));
    let log = ssh.run(&target, &format!("SUDO=\"\"; [ \"$(id -u)\" -ne 0 ] && SUDO=\"sudo -n\"\n$SUDO cat {BACKUP_ROOT}/upgrades.log 2>&1\n"), Duration::from_secs(30)).map_err(|w| format!("log: {w}"))?;
    v.say(log.stdout.contains("rolled back"), "the log of upgrades says it was rolled back");

    // a release without a checked file is refused before anything is stopped
    match upgrade(&ssh, &target, &unchecked, &limits, "upgrade to a release that was not checked") {
        Err(why) => {
            let now = facts(&ssh, &target, &address, &password)?;
            v.say(why.contains("azworkspace-install-not-checked"), format!("a release without a checked file is refused: {why}"));
            v.say(now == rolled, format!("the refusal changed nothing ({now:?})"));
        }
        Ok(finish) => v.say(false, format!("a release without a checked file was not refused: {finish:?}")),
    }

    // 2. a release that does not exist: the way back without touching the data
    let second = upgrade(&ssh, &target, &missing, &limits, "upgrade to a release that does not exist")?;
    let Finish::RolledBack { kept, .. } = &second else {
        v.say(false, format!("expected the app to go back by itself, it said {second:?}"));
        return Ok(false);
    };
    let again = facts(&ssh, &target, &address, &password)?;
    v.say(kept.is_empty(), format!("no data was moved (kept {kept:?})"));
    v.say(again.link == old_dir && !again.marker && again.port_25 && again.mails == before.mails, format!("nothing changed for the user ({again:?})"));

    // 3. the connection breaks after the copy, the old server is started again and takes a mail, and the user goes on; the new server
    // breaks, so the copy is put back: the mail that came in between must be in it
    ssh.lose.store(true, Ordering::SeqCst);
    let lost = upgrade(&ssh, &target, &new, &limits, "the connection breaks before the new program is there");
    v.say(lost.is_err(), format!("the app says the connection broke: {:?}", lost.as_ref().err()));
    let started = ssh.run(&target, "SUDO=\"\"; [ \"$(id -u)\" -ne 0 ] && SUDO=\"sudo -n\"\n$SUDO systemctl start stalwart.service\nfor _ in $(seq 1 60); do [ \"$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null || true)\" = 200 ] && break; sleep 1; done\necho UP\n", Duration::from_secs(90));
    v.say(started.is_ok_and(|o| o.stdout.contains("UP")), "the old server runs again, as after a restart of the computer");
    send_mail(&ssh, &target, &address, "the mail in between")?;
    let between = wait_for_mails(&ssh, &target, &address, &password, 2)?;
    v.say(between.mails == "2" && between.marker, format!("it takes a mail, and the marker is still there ({between:?})"));
    ssh.armed.store(true, Ordering::SeqCst);
    let reach = TcpReach::default();
    let went_on = Upgrade::new(&ssh, &target, &reach, &limits)
        .resume(&new, &mut |step: UpStep, event: &Event| println!("step {} {event:?}", step.name()))
        .map_err(|w| format!("continue: {w}"))?;
    v.say(matches!(went_on, Finish::RolledBack { .. }), format!("the new server breaks and the app goes back: {went_on:?}"));
    let kept = facts(&ssh, &target, &address, &password)?;
    v.say(kept.mails == "2" && kept.link == old_dir && !kept.marker && kept.port_25, format!("no mail is lost ({kept:?})"));

    // 4. the real upgrade
    let third = upgrade(&ssh, &target, &new, &limits, &format!("upgrade to {}", options.to))?;
    let Finish::Upgraded { from, to, health, backup, .. } = &third else {
        v.say(false, format!("expected the upgrade to work, it said {third:?}"));
        return Ok(false);
    };
    v.say((from.as_str(), to.as_str()) == (old_dir.as_str(), new_dir.as_str()), format!("upgraded {from} -> {to}"));
    v.say(health.report.version.contains(options.to.trim_start_matches('v')), format!("the server says it is {:?}", health.report.version));
    let upgraded = facts(&ssh, &target, &address, &password)?;
    v.say(upgraded.link == new_dir && !upgraded.marker && upgraded.port_25, format!("the link is the new one, no marker, port 25 answers ({upgraded:?})"));
    v.say(upgraded.mails == kept.mails, format!("the mail count is {} before and {} after the upgrade", kept.mails, upgraded.mails));
    v.say(backup.ends_with(&old_dir) && upgraded.backups.iter().any(|b| b == &old_dir), format!("the copy from before is in {backup}"));
    v.say(
        upgraded.backups.iter().any(|b| b.starts_with(&format!("{old_dir}-"))),
        format!("the copy of the first try was moved aside, not deleted: {:?}", upgraded.backups),
    );
    let marker = Upgrade::new(&ssh, &target, &TcpReach::default(), &limits).marker().map_err(|w| format!("marker: {w}"))?;
    v.say(marker.is_none(), "the app finds no unfinished upgrade");
    send_mail(&ssh, &target, &address, "the second mail")?;
    let last = wait_for_mails(&ssh, &target, &address, &password, 3)?;
    v.say(last.mails == "3", format!("another mail arrives on the new version ({:?})", last.mails));
    Ok(v.ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| matches!(a.as_str(), "--help" | "-h" | "help")) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    // the last line of every run: a CI step that reads the log needs to find it, and its absence is a failure
    match parse(&args).and_then(|options| run(&options)) {
        Ok(true) => {
            println!("VMUPGRADE-RESULT PASS");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("VMUPGRADE-RESULT FAIL");
            ExitCode::from(1)
        }
        Err(message) => {
            eprintln!("azworkspace-vmupgrade: {message}");
            println!("VMUPGRADE-RESULT ERROR");
            ExitCode::from(2)
        }
    }
}

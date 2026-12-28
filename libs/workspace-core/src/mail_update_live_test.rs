//! The update of the mail server from 1.3.2 to 1.4.0 with the real programs: set up, filled, broken in three ways, and done. Ignored: it needs
//! the bed of `scripts/ci/mail_update_bed.sh`, which runs it.

use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use azmail_core::vouch::{NoAnswer, Txt};

use crate::{
    admin_model::Install,
    limits::Limits,
    mail_check::{Account, Found, MailCheck, BETWEEN_LOOKS},
    mail_names::GivenNames,
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_approved::Approved,
    stalwart_files::{pinned, Program, ReleaseFile},
    stalwart_plan::{parse_health, Release, Secret, Spec, CLI_FUNCTION, PRELUDE},
    stalwart_ssh::{check_host, create_mailbox, Event, Resume, TcpReach},
    test_mail::test_mail,
    upgrade::{parse_version, security_line},
    upgrade_run::{Finish, UpStep, Upgrade},
    words::{Outcome, Words},
};

/// What is planted in the new version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plant {
    Nothing,
    /// The certificate is one for another name.
    Certificate,
    /// The listener for IMAP is gone.
    Port,
    /// One of the test mailboxes is gone.
    Account,
}

/// Runs the scripts here, as root of the bed, and plants a fault in the new version.
struct Bed {
    dir: PathBuf,
    plant: Mutex<Plant>,
}

impl Bed {
    fn sh(&self, script: &str) -> Output {
        let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() }
    }

    fn ok(&self, script: &str) -> String {
        let out = self.sh(&format!("{PRELUDE}{CLI_FUNCTION}{script}"));
        assert_eq!(out.code, 0, "{script}\n{}\n{}", out.stdout, out.stderr);
        out.stdout
    }

    fn plant(&self, plant: Plant) {
        *self.plant.lock().unwrap() = plant;
    }

    /// The first question of the mail check to the new version, and the start of it, find the fault.
    fn spoil(&self, script: &str) {
        let plant = *self.plant.lock().unwrap();
        let starts = script.starts_with("# azlin-upgrade:start");
        let asks_new = script.starts_with("# azlin-mail-check:ask") && std::path::Path::new("/var/backups/azlin/upgrade.state").exists();
        match plant {
            Plant::Nothing => return,
            Plant::Certificate if starts => {
                for (from, to) in [("other.example.pem", "cert.pem"), ("other.example.key", "key.pem")] {
                    std::fs::copy(self.dir.join("ca").join(from), std::path::Path::new("/etc/stalwart/tls").join(to)).unwrap();
                }
            }
            Plant::Port if asks_new => {
                self.ok("id=$(cli query NetworkListener --json --fields name | grep '\"imaps\"' | sed 's/.*\"id\":\"\\([^\"]*\\)\".*/\\1/')\n[ -n \"$id\" ]\ncli delete NetworkListener --ids \"$id\"\nsystemctl restart stalwart.service\nfor _ in $(seq 60); do [ \"$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8080/healthz/ready)\" = 200 ] && break; sleep 0.5; done\n");
            }
            Plant::Account if asks_new => {
                self.ok("id=$(cli query Account --json --fields name | grep '\"azlin-check-[0-9a-f-]*-b\"' | sed 's/.*\"id\":\"\\([^\"]*\\)\".*/\\1/')\n[ -n \"$id\" ]\ncli delete Account --ids \"$id\"\n");
            }
            Plant::Certificate | Plant::Port | Plant::Account => return,
        }
        self.plant(Plant::Nothing);
    }
}

impl SshTransport for Bed {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.spoil(script);
        Ok(self.sh(script))
    }
}

/// The DNS of the bed: the keys the server made, and the records the app would write.
struct Zone(Arc<Mutex<Vec<(String, String)>>>);

impl Txt for Zone {
    fn txt(&mut self, name: &str) -> Result<Vec<String>, NoAnswer> {
        Ok(self.0.lock().unwrap().iter().filter(|(known, _)| known == name).map(|(_, text)| text.clone()).collect())
    }
}

/// Another mail server, which brings a mail every second as long as `on`, and counts those the server said yes to.
#[derive(Default)]
struct Postman {
    on: AtomicBool,
    /// It is in the middle of one.
    busy: AtomicBool,
    accepted: AtomicUsize,
    refused: AtomicUsize,
}

impl Postman {
    /// The subject of every mail of it.
    const SUBJECT: &'static str = "Azlin drill post";

    fn walk(self: Arc<Self>) {
        std::thread::spawn(move || loop {
            self.busy.store(true, Ordering::SeqCst);
            if self.on.load(Ordering::SeqCst) {
                let mail = format!("From: ben@elsewhere.example\r\nTo: anna@example.org\r\nSubject: {}\r\n\r\nin between\r\n", Self::SUBJECT);
                let mut child = Command::new("curl")
                    .args(["-s", "--connect-timeout", "1", "--max-time", "20", "smtp://192.0.2.1:25/elsewhere.example", "--mail-from", "ben@elsewhere.example", "--mail-rcpt", "anna@example.org", "-T", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap();
                // drop: a curl that got no connection has ended and reads nothing; its exit code below is what counts
                let _ = child.stdin.take().unwrap().write_all(mail.as_bytes());
                let count = if child.wait().unwrap().success() { &self.accepted } else { &self.refused };
                count.fetch_add(1, Ordering::SeqCst);
            }
            self.busy.store(false, Ordering::SeqCst);
            std::thread::sleep(Duration::from_secs(1));
        });
    }

    fn rest(&self) {
        self.on.store(false, Ordering::SeqCst);
        while self.busy.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Every mail the server said yes to is in the mailbox, in whichever folder it sorted it.
    fn nothing_lost(&self, bed: &Bed, password: &Secret, when: &str) {
        self.rest();
        let accepted = self.accepted.load(Ordering::SeqCst);
        let mut there = 0;
        for _ in 0..60 {
            there = ["INBOX", "Junk%20Mail"].iter().map(|folder| mails_in(bed, password, folder, Self::SUBJECT)).sum();
            if there >= accepted {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        println!("    {when}: {accepted} mails accepted so far, {} not taken, {there} in the mailbox", self.refused.load(Ordering::SeqCst));
        assert!(accepted > 0, "{when}: the other server never got through, so this says nothing");
        assert_eq!(there, accepted, "{when}: a mail the server said yes to is lost, or there twice");
    }
}

/// The two versions: the files of 1.3.2 as the app before knew them.
fn old_files() -> Vec<ReleaseFile> {
    let mut files = pinned();
    files.push(ReleaseFile::published(Program::Server, "v1.3.2", "x86_64-unknown-linux-musl", "4013516dedf155dc5ca5d2e6e8c07fbd751211eea4d7ad0724417eacd5b04dd0", 72_787_782));
    files.push(ReleaseFile::published(Program::Server, "v1.3.2", "aarch64-unknown-linux-musl", "9f8ee51605dcea55e3bd881f462ef8a2d72bc67b74c7968bb8ef4eec288b127b", 65_916_305));
    files
}

/// How many mails `subject` finds in the mailbox of anna.
fn mails(bed: &Bed, password: &Secret, subject: &str) -> usize {
    mails_in(bed, password, "INBOX", subject)
}

fn mails_in(bed: &Bed, password: &Secret, folder: &str, subject: &str) -> usize {
    let out = bed.sh(&format!("curl -s --max-time 20 --resolve mail.example.org:993:127.0.0.1 -u 'anna@example.org:{}' 'imaps://mail.example.org/{folder}' -X 'UID SEARCH SUBJECT \"{subject}\"'\n", password.expose()));
    out.stdout.split_whitespace().skip(2).count()
}

#[test]
#[cfg_attr(not(feature = "real-stalwart-tests"), ignore = "needs a real Stalwart: scripts/ci/mail_update_bed.sh")]
fn mail_update_live() {
    // the other live tests of this feature have beds of their own
    let Ok(dir) = std::env::var("AZ_MAIL_UPDATE_BED") else { return };
    let clock = || String::from_utf8_lossy(&Command::new("date").arg("-u").arg("+%H:%M:%S").output().unwrap().stdout).trim().to_string();
    let say = |text: &str| println!("{} {text}", clock());
    let limits = Limits::default();
    let target = Target { host: "192.0.2.1".into(), port: 22, user: "root".into(), key_path: PathBuf::new(), known_hosts: PathBuf::new() };
    let bed = Bed { dir: dir.into(), plant: Mutex::new(Plant::Nothing) };
    // the app as it was before 1.4.0: it installs 1.3.2 and knows of no hole in it
    let old = Approved { release: Release { stalwart: "v1.3.2".into(), cli: "v2.0.1".into() }, files: old_files(), holes: Approved::default().holes.into_iter().filter(|hole| Some(hole.fixed_in) != parse_version("1.4.0")).collect(), ..Approved::default() };

    // ---- set up as the app does it: 1.3.2, a mailbox with a mail, a second domain
    let spec = Spec::approved("example.org", &old, &limits).unwrap();
    let host = check_host(&bed, &target, &limits).unwrap();
    let mut install = Install::default();
    let resumed = Resume { ssh: &bed, target: &target, spec: &spec, host: &host, put_back: false, limits: &limits }
        .run(&mut install, &mut |step, event| if let Event::Failed(words) = event { println!("{step:?} {words}") })
        .unwrap();
    assert!(resumed.installed.version.contains("1.3.2"), "{}", resumed.installed.version);
    say(&format!("set up: {} on {}", resumed.installed.version, host.report.arch));
    bed.ok("T=$(mktemp)\nprintf '%s\\n' '{\"@type\":\"upsert\",\"object\":\"Domain\",\"matchOn\":[\"name\"],\"value\":{\"second\":{\"name\":\"second.example\"}}}' > $T\ncli apply --file $T\n");
    let anna = create_mailbox(&bed, &target, "example.org", "anna", None, &limits).unwrap().unwrap();
    let marked = "Azlin drill 1";
    bed.ok(&format!("printf 'From: ben@elsewhere.example\\r\\nTo: anna@example.org\\r\\nSubject: {marked}\\r\\n\\r\\nkeep me\\r\\n' > /run/mail\ncurl -s smtp://127.0.0.1:25/elsewhere.example --mail-from ben@elsewhere.example --mail-rcpt anna@example.org -T /run/mail\n"));
    for _ in 0..30 {
        if mails(&bed, &anna, marked) == 1 {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    assert_eq!(mails(&bed, &anna, marked), 1);

    // the records the app would write
    let report = parse_health(&bed.run(&target, &crate::stalwart_plan::health_script(&spec, true), Duration::from_secs(60)).unwrap().stdout, &limits);
    let mut zone: Vec<(String, String)> = resumed.installed.keys.iter().map(|key| (format!("{}._domainkey.example.org", key.selector), format!("v=DKIM1; k={}; h=sha256; p={}", key.algorithm.tag(), key.public_key))).collect();
    zone.extend([("example.org".to_string(), "v=spf1 mx -all".to_string()), ("_dmarc.example.org".to_string(), "v=DMARC1; p=quarantine".to_string())]);
    let names = GivenNames(Mutex::new(Zone(Arc::new(Mutex::new(zone)))));
    assert_eq!(report.domains.len(), 2);

    // ---- the app is told: the installed version has a hole that the approved one closes
    assert!(security_line(&old, parse_version(&report.version).unwrap()).is_none());
    let new = match std::env::var("AZ_MAIL_LIST") {
        Ok(list) => {
            let now = i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap();
            old.clone().with_list(Some(Approved::parse(&std::fs::read_to_string(list).unwrap(), now).unwrap()))
        }
        Err(_) => Approved { files: old_files(), ..Approved::default() },
    };
    assert_eq!(new.release.stalwart, "v1.4.0");
    let line = security_line(&new, parse_version(&report.version).unwrap()).expect("1.3.2 has a known hole");
    say(&format!("known hole: {}", line.words));

    let reach = TcpReach::default();
    let accounts = [Account { address: "anna@example.org".into(), password: anna.clone() }];
    let to = Spec::approved("example.org", &new, &limits).unwrap();
    let check = MailCheck { ssh: &bed, target: &target, reach: &reach, names: &names, domain: "example.org", mail_host: "mail.example.org", accounts: &accounts, mailboxes: 2, between: BETWEEN_LOOKS, limits: &limits };
    let postman = Arc::new(Postman::default());
    Arc::clone(&postman).walk();
    let press = |plant: Plant| {
        bed.plant(plant);
        postman.on.store(true, Ordering::SeqCst);
        let began = Instant::now();
        let mut at: Vec<(UpStep, Instant)> = Vec::new();
        let finish = Upgrade::new(&bed, &target, &reach, &limits)
            .with_mail(check)
            .run(&to, &mut |step, event| match event {
                Event::Started => at.push((step, Instant::now())),
                Event::Failed(words) => println!("    {} failed: {words}", step.name()),
                Event::Done(_) => {}
            })
            .unwrap();
        let took = began.elapsed().as_secs_f32();
        let mut steps: Vec<String> = at.windows(2).map(|pair| format!("{} {:.1}", pair[0].0.name(), (pair[1].1 - pair[0].1).as_secs_f32())).collect();
        steps.extend(at.last().map(|(step, since)| format!("{} {:.1}", step.name(), since.elapsed().as_secs_f32())));
        postman.nothing_lost(&bed, &anna, &format!("{plant:?}"));
        say(&format!("{plant:?}: {:.1} s in all, no mail taken for {:?}; {}", took, finish.mail().and_then(|m| m.silent), steps.join(", ")));
        finish
    };
    let version = || bed.ok("/opt/stalwart/bin/stalwart --version");
    let nothing_left = || !bed.ok("cli query Account --json --fields name").contains("azlin-check");

    // ---- three updates that break mail go back by themselves
    for (plant, key) in [(Plant::Certificate, "azworkspace-mailcheck-sign-certificate"), (Plant::Port, "azworkspace-mailcheck-"), (Plant::Account, "azworkspace-mailcheck-sign-refused")] {
        let finish = press(plant);
        let Finish::RolledBack { why, back_at, backup, mail, .. } = &finish else { panic!("{plant:?}: {finish:#?}") };
        assert!(mail.before.as_ref().unwrap().works(), "{:#?}", mail.before);
        assert!(why.key.starts_with(key) && back_at.contains("1.3.2") && !backup.is_empty(), "{plant:?}: {why} {back_at}");
        assert!(version().contains("1.3.2") && nothing_left());
        assert_eq!(mails(&bed, &anna, marked), 1, "{plant:?}: the mail is where it was");
        let again = check.run().unwrap();
        assert!(again.works(), "{plant:?}: mail works again: {again:#?}");
    }

    // ---- the update
    let finish = press(Plant::Nothing);
    let Finish::Upgraded { mail, differences, .. } = &finish else { panic!("{finish:#?}") };
    for line in &mail.after.as_ref().unwrap().lines {
        println!("    {:?} {}", line.found, line.words);
    }
    assert!(mail.after.as_ref().unwrap().lines.iter().all(|line| line.found != Found::Bad) && mail.left.is_none(), "{mail:#?}");
    assert!(differences.is_empty(), "{differences:?}");
    assert!(version().contains("1.4.0") && nothing_left());
    assert_eq!(mails(&bed, &anna, marked), 1, "the mail is still there");
    assert!(bed.ok("cli query Domain --json --fields name").contains("second.example"), "and the second domain");
    let again = test_mail(&bed, &target, "anna@example.org", &anna, &limits).unwrap();
    assert!(again.arrived, "{again:?}");
    say("mail goes in and out again");
    let whole = check.run().unwrap();
    assert!(whole.works(), "{whole:#?}");
    assert_eq!(mails(&bed, &anna, "Azlin test mail"), 0, "no test mail stays");
    assert!(security_line(&new, parse_version(&version()).unwrap()).is_none(), "no known hole any more");
    say("done");
}

//! `azworkspace-vmrelay`: the outgoing-mail relay of Azlin Workspace against a REAL Stalwart on a
//! computer you own, and the numbers of the reputation panel against its real log.
//!
//! ```text
//! azworkspace-vmrelay USER@HOST --program FILE [--port 22] [--work DIR] [--key FILE]
//!                               [--domain example.test] [--mailbox relay] [--accept-host-key]
//! ```
//!
//! `--program` is `azlin-root` for the processor of the computer. The relays are set with the order of the
//! app (`server_orders::relays`), and the work folder is their owner.
//!
//! It signs in with the app's own SSH code, installs the mail server (the install does nothing on a
//! computer that has it), and makes a mailbox. Then it asks the real server these things, one
//! after the other. Every check is a line that starts with `PASS` or `FAIL`. The raw answers of the
//! server follow as `  | text`. The last line is `VMRELAY-RESULT PASS`, `FAIL` or `ERROR`.
//!
//! 1. The order of the app is carried out. The route, the strategy and the TLS strategy are read back with
//!    the host, the port and the rules of the order. A second order leaves no route of the first one.
//! 2. The mail goes through the relay and not past it. The relay is a simulator on the loopback
//!    (a real SMTP dialogue). Six relays are asked for: one that offers no STARTTLS, one that offers it
//!    and refuses it, one with a certificate nobody trusts, one that refuses the login, one that
//!    says 451 and 554 at the recipient, and one that takes the message. The relay must see EHLO and
//!    nothing more where TLS is not good: no MAIL FROM, no DATA, no login. The queue and the report
//!    that comes back to the mailbox say why, and the program prints both as the server writes them.
//! 3. The relay is switched off: the strategy has no rule for the domain, and no relay sees a
//!    connection from the next mail. That mail leaves directly, and the log says so.
//! 4. The order for the reputation (`Order::LookReputation`) counts the real log of the server,
//!    which has all of the above in it, and the lines that are counted are printed.
//! 5. The look at a relay (`mail_relay_probe`, the script with `openssl s_client`) is run through the
//!    same SSH against the TLS relays of the testbeds: a trusted certificate and a right login
//!    say Ready, a wrong login WrongPassword, a certificate nobody trusts TlsFailed, a relay without
//!    STARTTLS NoTls, a port where nothing listens PortBlocked.
//!
//! 6. The DMARC reports: one aggregate report is mailed to `postmaster@<domain>` (the address the DNS
//!    line of the app names, which the server watches by default), and the order for the reputation
//!    adds it up. What the tool of the server says of it is printed as the server writes it.
//! 7. A server that was set up before the plan made the group `postmaster`: the group is taken
//!    away, a report is refused with 550, the look of the Configure step says `account:postmaster`,
//!    its apply makes the group, the look says done, a report is taken again, and a second apply
//!    changes nothing.
//! 8. A server that was set up before its administration was closed to the outside: the
//!    rule is taken away, a program registers, the look says `doors:open`, the apply closes the address,
//!    a second apply changes nothing, and a rule of the owner stays.
//!
//! What this program does on purpose that the app does not:
//!
//! - The entry of the relay is made by hand, because `RelayEntry::new` refuses a loopback host and a
//!   port that is not 587, 465 or 2525. The relays of the testbeds are on the loopback at a port of
//!   the system's choosing.
//! - The app cannot order a relay without a valid certificate. For the answers of the relay (a wrong
//!   login, 451, 554) this program sets a relay by hand that does not check the certificate
//!   (`allowInvalidCerts` is true), so that the dialogue after the handshake is what is seen.
//! - Case 2f sets one by hand that asks for STARTTLS without requiring it (`startTls` is `optional`), so that a relay
//!   without STARTTLS gets the message in the clear. Case 2g sets the level of the server's log to
//!   debug for one message, because that is the only level at which the server writes a line about a
//!   delivery without TLS, and sets it back.
//!
//! What it found on the real server (Stalwart 1.2.4), and what the app does about it:
//!
//! - A stored plan is not used until the settings are reloaded. `apply_script` now ends with
//!   `cli create Action/ReloadSettings --json '{}'`.
//! - The server wrote no log at all: its log is a file in `/var/log/stalwart`, and the service user could not
//!   make that directory. The unit has `LogsDirectory=stalwart` now, and `azlin-root` reads the files.
//! - The server refused every mail to `postmaster@` with 550 while no such address existed. The plan
//!   makes the group `postmaster` now (without a password), and the Configure step of an older server
//!   makes it on the look and apply (`stalwart_postmaster`).
//! - `cli query DmarcExternalReport` does not take a filter on the domain, prints the rows of a report
//!   as an object with the places as keys, and lists the newest report first. `azlin-root`
//!   asks for the newest reports and keeps those of the domain.
//! - A certificate authority that is added to the system's store is read when the server starts,
//!   not when the settings are reloaded: the server has to be started again once.
//!
//! The computer is changed for real: Stalwart is installed on it, a queue is filled and emptied, the
//! authority of the test relay is added to the system's store of trusted authorities, and the log level
//! is changed for a moment. Use a computer that is meant for it (a new virtual machine, a CI runner).

use std::{
    fs,
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use azlin_orders::OsRng;
use azworkspace_core::{
    admin_model::Install,
    limits::Limits,
    mail_relay::RelayEntry,
    mail_relay_probe::{look_at_relay, RelayVerdict},
    mail_settings::Security,
    server_orders::{
        relays::{Active, OldRelays},
        watch::{DnsName, Done, Order, Reports, Reputation},
        Seen as Look,
    },
    ssh::{check_host_key, pin, HostTrust, OpenSsh, SshTransport, Target},
    ssh_keys::generate_and_store,
    stalwart_plan::{apply_script, triple_for, CheckState, Release, Secret, Spec, StepId, StepState, CLI_FUNCTION},
    stalwart_ssh::{apply_step, check_host, check_step, create_mailbox, install, Event},
};
use azworkspace_testbeds::{
    owner::Owner,
    smtp_relay_sim::{Event as Seen, Rcpt, SmtpRelaySim},
    test_cert::TestPki,
};

use serde_json::json;

const HELP: &str = "usage:
  azworkspace-vmrelay USER@HOST --program FILE [--port 22] [--work DIR] [--key FILE]
                                [--domain example.test] [--mailbox relay] [--accept-host-key]";

/// The login of every relay of the test, and the password the relay wants.
const RELAY_USER: &str = "relay-user";
const RELAY_PASSWORD: &str = "relay-password-of-the-test";

/// An address of the computer itself that is not the loopback (RFC 1918), put on `lo` for case 8.
const OWN_ADDRESS: &str = "10.99.0.1";

/// Where the mail of the test goes: nothing answers for this domain, so a mail that leaves the
/// relay has nowhere to go.
const OUTSIDE: &str = "friend@outside.invalid";

struct Options {
    user: String,
    host: String,
    port: u16,
    work: PathBuf,
    /// `azlin-root` for the processor of the computer.
    program: PathBuf,
    key: Option<PathBuf>,
    domain: String,
    mailbox: String,
    accept_host_key: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut iter = args.iter();
    let target = iter.next().ok_or_else(|| HELP.to_string())?;
    let (user, host) = target.split_once('@').filter(|(u, h)| !u.is_empty() && !h.is_empty()).ok_or_else(|| format!("{target:?} is not USER@HOST\n{HELP}"))?;
    let mut program = None;
    let mut options = Options {
        user: user.to_string(),
        host: host.to_string(),
        port: 22,
        work: PathBuf::from("azworkspace-vmrelay-work"),
        program: PathBuf::new(),
        key: None,
        domain: "example.test".to_string(),
        mailbox: "relay".to_string(),
        accept_host_key: false,
    };
    while let Some(flag) = iter.next() {
        let mut value = |name: &str| iter.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--port" => options.port = value("--port")?.parse().map_err(|_| "--port needs a number".to_string())?,
            "--work" => options.work = PathBuf::from(value("--work")?),
            "--program" => program = Some(PathBuf::from(value("--program")?)),
            "--key" => options.key = Some(PathBuf::from(value("--key")?)),
            "--domain" => options.domain = value("--domain")?,
            "--mailbox" => options.mailbox = value("--mailbox")?,
            "--accept-host-key" => options.accept_host_key = true,
            other => return Err(format!("unknown option {other}\n{HELP}")),
        }
    }
    options.program = program.ok_or_else(|| format!("--program is missing\n{HELP}"))?;
    Ok(options)
}

/// A password of 32 hexadecimal digits from the system's random numbers.
fn random_password() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| format!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// What a script printed between two marker lines.
fn between<'a>(text: &'a str, begin: &str, end: &str) -> &'a str {
    let after = text.split_once(begin).map_or("", |(_, rest)| rest);
    after.split_once(end).map_or(after, |(inside, _)| inside).trim()
}

/// The verdict of the program: every check is a line, and one that fails fails the program.
struct Verdict {
    ok: bool,
}

impl Verdict {
    fn say(&mut self, good: bool, text: impl AsRef<str>) {
        println!("{} {}", if good { "PASS" } else { "FAIL" }, text.as_ref());
        self.ok &= good;
    }

    /// What the server said, as lines under the last check.
    fn show(&self, what: &str, text: &str) {
        let text = text.trim();
        let cut: String = text.chars().take(3000).collect();
        println!("  | {what}:");
        for line in cut.lines() {
            println!("  |   {line}");
        }
        if text.chars().count() > 3000 {
            println!("  |   ... (cut)");
        }
    }
}

/// What the server was asked and what it answered, for a script that is run as the user of the SSH
/// session (with `sudo -n` when it is not root).
struct Server<'a> {
    ssh: &'a dyn SshTransport,
    target: &'a Target,
}

/// The ids of the queued messages, from the tool's own JSON (`RAW` holds the whole answer).
const QUEUE_IDS: &str = "RAW=$(cli query QueuedMessage --json 2>&1 | head -c 200000)\nIDS=$(printf '%s' \"$RAW\" | grep -o '\"id\" *: *\"[^\"]*\"' | sed 's/^\"id\" *: *\"//; s/\"$//' | tr '\\n' ' ')\n";

const PRELUDE: &str = "SUDO=''; [ \"$(id -u)\" -ne 0 ] && SUDO='sudo -n'\n";

impl Server<'_> {
    /// The exit code and both texts of a script.
    fn run(&self, script: &str, seconds: u64) -> (i32, String) {
        match self.ssh.run(self.target, script, Duration::from_secs(seconds)) {
            Ok(output) => (output.code, format!("{}{}", output.stdout, output.stderr)),
            Err(words) => (-1, format!("the call failed: {words}")),
        }
    }

    /// A script with the tool of the server (`cli`) at hand.
    fn cli(&self, body: &str, seconds: u64) -> (i32, String) {
        self.run(&format!("{PRELUDE}{CLI_FUNCTION}{body}"), seconds)
    }

    /// The routes, the strategy and the TLS strategies as the server prints them.
    fn plan_back(&self) -> String {
        let body = "echo ROUTES-BEGIN; cli query MtaRoute --json --fields name,host,port,implicitTls,allowInvalidCerts 2>&1; echo ROUTES-END\n\
                    echo STRATEGY-BEGIN; cli get MtaOutboundStrategy --json 2>&1; echo STRATEGY-END\n\
                    echo TLS-BEGIN; cli query MtaTlsStrategy --json --fields name,startTls,allowInvalidCerts 2>&1; echo TLS-END\n";
        self.cli(body, 60).1
    }

    /// Every message in the queue with what the server keeps of it.
    fn queue(&self) -> String {
        let body = format!(
            "{QUEUE_IDS}echo QUEUE-BEGIN\n\
             echo \"QUERY-RAW=$(printf '%s' \"$RAW\" | head -c 1500)\"\n\
             echo \"QUEUED-IDS=$(echo $IDS | wc -w)\"\n\
             for ID in $IDS; do echo \"MESSAGE $ID\"; cli get QueuedMessage \"$ID\" --json 2>&1 | head -c 6000; echo; done\n\
             echo QUEUE-END\n"
        );
        self.cli(&body, 90).1
    }

    /// Takes every message out of the queue.
    fn clear_queue(&self) {
        let body = format!("{QUEUE_IDS}if [ -n \"$IDS\" ]; then cli delete QueuedMessage --ids $(echo $IDS | tr ' ' ',') 2>&1 | head -c 400; fi\n");
        let (_, said) = self.cli(&body, 60);
        if !said.trim().is_empty() {
            println!("  | clear queue: {}", said.trim());
        }
    }

    /// The mailbox sends one mail to an outside address through the submission port.
    fn send_outside(&self, address: &str, password: &str) -> String {
        let script = format!(
            "F=$(mktemp); C=$(mktemp); chmod 600 \"$C\"\n\
             printf 'user = \"%s\"\\n' '{address}:{password}' > \"$C\"\n\
             printf 'From: {address}\\r\\nTo: {OUTSIDE}\\r\\nSubject: azworkspace vmrelay\\r\\n\\r\\nthe mail of the relay test\\r\\n' > \"$F\"\n\
             curl -sS --ssl-reqd -k --url smtp://127.0.0.1:587 -K \"$C\" --mail-from '{address}' --mail-rcpt '{OUTSIDE}' -T \"$F\" 2>&1 && echo SENT=yes || echo SENT=no\n\
             rm -f \"$F\" \"$C\"\n"
        );
        self.run(&script, 90).1
    }

    /// The newest messages of the mailbox, as the reports of the server that come back are read: the
    /// subject and the start of the text. The login goes in a curl config file, never into the arguments.
    fn mailbox(&self, address: &str, password: &str) -> String {
        let script = format!(
            "C=$(mktemp); chmod 600 \"$C\"\n\
             printf 'user = \"%s\"\\n' '{address}:{password}' > \"$C\"\n\
             SESSION=$(curl -s -K \"$C\" http://127.0.0.1:8080/jmap/session)\n\
             ACCOUNT=$(printf '%s' \"$SESSION\" | grep -o '\"urn:ietf:params:jmap:mail\":\"[^\"]*\"' | head -1 | sed 's/.*:\"\\([^\"]*\\)\"$/\\1/')\n\
             curl -s -K \"$C\" -H 'Content-Type: application/json' -d '{{\"using\":[\"urn:ietf:params:jmap:core\",\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/query\",{{\"accountId\":\"'\"$ACCOUNT\"'\",\"sort\":[{{\"property\":\"receivedAt\",\"isAscending\":false}}],\"limit\":6}},\"q\"],[\"Email/get\",{{\"accountId\":\"'\"$ACCOUNT\"'\",\"#ids\":{{\"resultOf\":\"q\",\"name\":\"Email/query\",\"path\":\"/ids\"}},\"properties\":[\"subject\",\"preview\",\"receivedAt\"]}},\"g\"]]}}' http://127.0.0.1:8080/jmap/ | head -c 4000\n\
             rm -f \"$C\"\n"
        );
        self.run(&script, 60).1
    }

    /// One DMARC aggregate report of `reporter.example` about `domain`, mailed to `postmaster@domain`
    /// through the port of the other servers, as a gzip file in the mail (the usual form). It says that
    /// `ip` sent `count` mails that failed both checks.
    fn send_dmarc_report(&self, domain: &str, ip: &str, count: u32) -> String {
        let script = format!(
            "X=$(mktemp); Z=$(mktemp); M=$(mktemp)\n\
             NOW=$(date +%s); BEGIN=$((NOW-86400)); END=$((NOW-1))\n\
             cat > \"$X\" <<EOF\n\
             <?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n\
             <feedback><report_metadata><org_name>reporter.example</org_name><email>noreply-dmarc@reporter.example</email><report_id>azvmrelay-$NOW</report_id><date_range><begin>$BEGIN</begin><end>$END</end></date_range></report_metadata>\n\
             <policy_published><domain>{domain}</domain><adkim>r</adkim><aspf>r</aspf><p>none</p><sp>none</sp><pct>100</pct></policy_published>\n\
             <record><row><source_ip>{ip}</source_ip><count>{count}</count><policy_evaluated><disposition>none</disposition><dkim>fail</dkim><spf>fail</spf></policy_evaluated></row><identifiers><header_from>{domain}</header_from></identifiers><auth_results><spf><domain>{domain}</domain><result>fail</result></spf></auth_results></record></feedback>\n\
             EOF\n\
             gzip -c \"$X\" | base64 > \"$Z\"\n\
             {{\n\
             printf 'From: noreply-dmarc@reporter.example\\r\\nTo: postmaster@{domain}\\r\\nSubject: Report Domain: {domain} Submitter: reporter.example Report-ID: azvmrelay-%s\\r\\nMessage-ID: <azvmrelay-dmarc-%s@reporter.example>\\r\\nDate: %s\\r\\nMIME-Version: 1.0\\r\\nContent-Type: multipart/mixed; boundary=\"AZB\"\\r\\n\\r\\n' \"$NOW\" \"$NOW\" \"$(date -R)\"\n\
             printf -- '--AZB\\r\\nContent-Type: text/plain\\r\\n\\r\\nThis is a DMARC aggregate report.\\r\\n'\n\
             printf -- '--AZB\\r\\nContent-Type: application/gzip; name=\"reporter.example!{domain}!%s!%s.xml.gz\"\\r\\nContent-Disposition: attachment; filename=\"reporter.example!{domain}!%s!%s.xml.gz\"\\r\\nContent-Transfer-Encoding: base64\\r\\n\\r\\n' \"$BEGIN\" \"$END\" \"$BEGIN\" \"$END\"\n\
             cat \"$Z\"\n\
             printf -- '\\r\\n--AZB--\\r\\n'\n\
             }} > \"$M\"\n\
             curl -sS --url smtp://127.0.0.1:25 --mail-from noreply-dmarc@reporter.example --mail-rcpt 'postmaster@{domain}' -T \"$M\" 2>&1 && echo SENT=yes || echo SENT=no\n\
             rm -f \"$X\" \"$Z\" \"$M\"\n"
        );
        self.run(&script, 60).1
    }

    /// The status the server gives a program that registers itself, asked from an address that is not the loopback.
    fn register(&self) -> String {
        let script = format!(
            "curl -s -k --noproxy '*' -o /dev/null -w 'STATUS=%{{http_code}}' -H 'Content-Type: application/json' -d '{{\"redirect_uris\":[\"http://127.0.0.1/cb\"],\"client_name\":\"vmrelay\",\"token_endpoint_auth_method\":\"none\"}}' https://{OWN_ADDRESS}/auth/register\n"
        );
        self.run(&script, 30).1.split("STATUS=").nth(1).unwrap_or("no answer").trim().to_string()
    }

    /// The ids of the DMARC reports the server keeps, as the tool prints them.
    fn dmarc_ids(&self) -> Vec<String> {
        let (_, said) = self.cli("cli query DmarcExternalReport --json 2>&1 | head -c 200000\n", 60);
        said.split("\"id\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').nth(1).map(str::to_string))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
            .collect()
    }

    /// A mail to the mailbox itself through the port of the other servers (delivered locally).
    fn send_local(&self, address: &str) -> String {
        let script = format!(
            "F=$(mktemp)\n\
             printf 'From: probe@example.net\\r\\nTo: {address}\\r\\nSubject: azworkspace vmrelay local\\r\\n\\r\\nthe local mail of the test\\r\\n' > \"$F\"\n\
             curl -sS --url smtp://127.0.0.1:25 --mail-from probe@example.net --mail-rcpt '{address}' -T \"$F\" 2>&1 && echo SENT=yes || echo SENT=no\n\
             rm -f \"$F\"\n"
        );
        self.run(&script, 60).1
    }
}

/// Waits until `done` is true or the seconds are over.
fn wait_until(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    done()
}

/// The events of `sim` after the first `mark`.
fn after(sim: &SmtpRelaySim, mark: usize) -> Vec<Seen> {
    sim.events().into_iter().skip(mark).collect()
}

fn has_mail(events: &[Seen]) -> bool {
    events.iter().any(|e| matches!(e, Seen::MailFrom(_) | Seen::RcptTo(..) | Seen::Data(_)))
}

fn has_login(events: &[Seen]) -> bool {
    events.iter().any(|e| matches!(e, Seen::Auth { .. }))
}

/// A relay entry made by hand for the relay of the testbeds on the loopback.
fn entry_for(domain: &str, port: u16, security: Security) -> RelayEntry {
    RelayEntry { domain: domain.to_string(), preset: None, host: "127.0.0.1".to_string(), port, security, username: RELAY_USER.to_string() }
}

/// How a relay that is set by hand is less strict than one of the app.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lax {
    /// The certificate is not checked.
    Certificate,
    /// The mail goes also without TLS.
    Tls,
}

/// The settings for a relay on the loopback that the app would refuse, as the tool of the mail server reads them.
fn plan_by_hand(domain: &str, port: u16, password: &str, lax: Lax) -> String {
    let any_certificate = lax == Lax::Certificate;
    let start_tls = match lax {
        Lax::Certificate => "require",
        Lax::Tls => "optional",
    };
    let lines = [
        json!({ "@type": "upsert", "object": "MtaTlsStrategy", "matchOn": ["name"], "value": { "by-hand": { "name": "by-hand", "startTls": start_tls, "allowInvalidCerts": any_certificate } } }),
        json!({ "@type": "upsert", "object": "MtaRoute", "matchOn": ["name"], "value": { "by-hand": {
            "@type": "Relay", "name": "by-hand", "host": "127.0.0.1", "port": port, "protocol": "smtp", "implicitTls": false, "allowInvalidCerts": any_certificate,
            "auth": { "@type": "Basic", "username": RELAY_USER, "secret": { "@type": "Value", "secret": password } },
        } } }),
        json!({ "@type": "update", "object": "MtaOutboundStrategy", "value": {
            "route": { "match": { "0": { "if": "is_local_domain(rcpt_domain)", "then": "'local'" }, "1": { "if": format!("sender_domain == '{domain}'"), "then": "'by-hand'" } }, "else": "'mx'" },
            "tls": { "match": { "0": { "if": format!("sender_domain == '{domain}'"), "then": "'by-hand'" } }, "else": "'default'" },
        } }),
    ];
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// Puts a plan on the server with the tool of the mail server (the plan, then the reload).
fn apply_text(server: &Server<'_>, text: &str) -> (bool, String) {
    let Some(script) = apply_script(text) else { return (false, "the plan cannot go into a script".to_string()) };
    let (code, output) = server.run(&script, 120);
    (code == 0, output)
}

struct Run {
    domain_id: String,
}

fn pass(ssh: &dyn SshTransport, target: &Target, spec: &Spec, limits: &Limits) -> Result<Run, String> {
    let host = check_host(ssh, target, limits).map_err(|w| format!("host check: {w}"))?;
    let mut model = Install::default();
    let mut on_event = |step: StepId, event: &Event| match event {
        Event::Started => println!("step {} ...", step.name()),
        Event::Done(state) => println!("step {} {}", step.name(), if *state == StepState::Changed { "changed" } else { "unchanged" }),
        Event::Failed(words) => println!("step {} FAILED {words}", step.name()),
    };
    let installed = install(ssh, target, spec, &host, &mut model, limits, &mut on_event).map_err(|w| format!("install: {w}"))?;
    println!("version {}, domain id {}", installed.version, installed.domain_id);
    Ok(Run { domain_id: installed.domain_id.clone() })
}

/// A relay that offers no STARTTLS, a plan that asks for STARTTLS but does not require it, and one mail
/// through it. Returns the relay (it must stay up), what it saw, and what the tool said when it did not
/// take the plan.
fn send_in_the_clear(server: &Server<'_>, domain: &str, address: &str, password: &str) -> (SmtpRelaySim, Vec<Seen>, Option<String>) {
    let sim = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim.offer_starttls(false);
    let (taken, said) = apply_text(server, &plan_by_hand(domain, sim.port(), RELAY_PASSWORD, Lax::Tls));
    server.clear_queue();
    server.send_outside(address, password);
    wait_until(45, || sim.events().iter().any(|e| matches!(e, Seen::Data(_))));
    std::thread::sleep(Duration::from_secs(4));
    let events = sim.events();
    (sim, events, if taken { None } else { Some(said) })
}

fn run(options: &Options) -> Result<bool, String> {
    let limits = Limits::default();
    fs::create_dir_all(&options.work).map_err(|e| format!("cannot make {}: {e}", options.work.display()))?;
    let known_hosts = options.work.join("known_hosts");
    let key_path: PathBuf = match &options.key {
        Some(path) => path.clone(),
        None => {
            let key = generate_and_store(&options.work, "vmrelay").map_err(|w| format!("key: {w}"))?;
            println!("made a key: {}", key.path);
            PathBuf::from(key.path)
        }
    };
    let target = Target { host: options.host.clone(), port: options.port, user: options.user.clone(), key_path, known_hosts: known_hosts.clone() };
    let ssh = OpenSsh::default();
    match check_host_key(&ssh, &known_hosts, &options.host, options.port).map_err(|w| format!("host key: {w}"))? {
        HostTrust::Pinned { fingerprint } => println!("host key {fingerprint} is the pinned one"),
        HostTrust::New(key) => {
            println!("the host shows the key {} ({})", key.fingerprint, key.algorithm);
            if !options.accept_host_key {
                return Err("compare this fingerprint with the one the host shows, then run again with --accept-host-key".to_string());
            }
            pin(&known_hosts, &key).map_err(|w| format!("pin: {w}"))?;
        }
        HostTrust::Changed { pinned, seen } => return Err(format!("the host key changed: pinned {pinned:?}, now {}", seen.fingerprint)),
    }
    let signed = ssh.run(&target, "echo ok", Duration::from_secs(30));
    if signed.as_ref().map_or(true, |o| o.code != 0 || !o.stdout.contains("ok")) {
        return Err(format!("cannot sign in as {}@{}", options.user, options.host));
    }

    let spec = Spec::new(&options.domain, Release::default(), &limits).map_err(|w| format!("spec: {w}"))?;
    let address = format!("{}@{}", options.mailbox, options.domain);
    let password = random_password()?;
    let installed = pass(&ssh, &target, &spec, &limits)?;
    create_mailbox(&ssh, &target, &options.domain, &options.mailbox, Some(&Secret::new(&password)), &limits).map_err(|w| format!("mailbox: {w}"))?;
    println!("domain id {}", installed.domain_id);
    let server = Server { ssh: &ssh, target: &target };
    let mut v = Verdict { ok: true };

    // the mail of a local delivery, for the log
    let sent = server.send_local(&address);
    v.say(sent.contains("SENT=yes"), "a mail to the mailbox itself is accepted by the real server");
    std::thread::sleep(Duration::from_secs(5));

    let owner = Owner::of(&options.work, &options.program)?;
    let secret = Secret::new(RELAY_PASSWORD);
    let set = |entries: &[&RelayEntry]| {
        let relays: Vec<Active<'_>> = entries.iter().copied().map(|entry| Active { entry, secret: &secret }).collect();
        owner.give(&ssh, &target, |server, known| server.set_relays(known, &relays, &mut OsRng))
    };

    // ---- 1. the order of the app ----
    println!("--- 1. the order on the real server");
    let sim_plain = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_plain.offer_starttls(false);
    let entry_plain = entry_for(&options.domain, sim_plain.port(), Security::Starttls);
    let taken = set(&[&entry_plain]);
    v.say(taken == Ok(OldRelays::Gone), format!("the server carries the order out ({taken:?})"));
    let back = server.plan_back();
    v.show("the settings read back", &back);
    let routes = between(&back, "ROUTES-BEGIN", "ROUTES-END");
    let strategy = between(&back, "STRATEGY-BEGIN", "STRATEGY-END");
    let tls = between(&back, "TLS-BEGIN", "TLS-END");
    let route_line = routes.lines().find(|line| line.contains("\"name\":\"relay-")).unwrap_or_default();
    let route_name = between(route_line, "\"name\":\"", "\"");
    v.say(
        route_line.contains("\"host\":\"127.0.0.1\"") && route_line.contains(&format!("\"port\":{}", entry_plain.port)) && route_line.contains("\"implicitTls\":false") && route_line.contains("\"allowInvalidCerts\":false"),
        format!("the route {route_name} holds the host, the port and the check of the certificate: {route_line}"),
    );
    v.say(!route_name.is_empty() && strategy.contains(&format!("sender_domain == '{}'", options.domain)) && strategy.contains(&format!("'{route_name}'")), "the strategy holds the rule that sends the sender domain to the route");
    let tls_line = tls.lines().find(|line| line.contains("\"name\":\"relay-")).unwrap_or_default();
    let tls_name = between(tls_line, "\"name\":\"", "\"");
    v.say(!tls_name.is_empty() && strategy.contains(&format!("'{tls_name}'")), "the strategy holds the rule for the TLS strategy of the relay");
    v.say(tls_line.contains("\"startTls\":\"require\"") && tls_line.contains("\"allowInvalidCerts\":false"), format!("the TLS strategy of the relay requires STARTTLS and checks the certificate: {tls_line}"));
    let again = set(&[&entry_plain]);
    let back_again = server.plan_back();
    let ours = |back: &str| back.matches("\"name\":\"relay-").count();
    v.say(
        again == Ok(OldRelays::Gone) && !back_again.contains(route_name) && ours(&back_again) == ours(&back),
        format!("a second order takes the route of the first one out ({again:?})"),
    );
    v.show("the settings read back", &back_again);

    // ---- 2. the mail goes through the relay and not past it ----
    println!("--- 2a. a relay that offers no STARTTLS");
    server.clear_queue();
    let mark = sim_plain.events().len();
    let sent = server.send_outside(&address, &password);
    v.say(sent.contains("SENT=yes"), "the mailbox hands the mail to the real server");
    v.show("what curl said", &sent);
    wait_until(45, || after(&sim_plain, mark).iter().any(|e| matches!(e, Seen::Ehlo(_))));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_plain, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::Connected)), "the real server connected to the relay (the route is used)");
    v.say(!has_mail(&events) && !has_login(&events), "the relay saw no MAIL FROM, no DATA and no login: nothing was sent unprotected");
    let queue = server.queue();
    v.show("the queue", &queue);
    std::thread::sleep(Duration::from_secs(8));
    let reports = server.mailbox(&address, &password);
    v.show("the newest messages of the mailbox (the report of the server comes back here)", &reports);
    let lower = format!("{queue}\n{reports}").to_lowercase();
    v.say(lower.contains("tls"), "the queue or the report that came back names the protection as the reason");

    println!("--- 2b. a relay that offers STARTTLS and then refuses it");
    server.clear_queue();
    sim_plain.offer_starttls(true);
    let mark = sim_plain.events().len();
    server.send_outside(&address, &password);
    wait_until(45, || after(&sim_plain, mark).iter().any(|e| matches!(e, Seen::Ehlo(_))));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_plain, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(!has_mail(&events) && !has_login(&events), "a relay that refuses STARTTLS sees no MAIL FROM, no DATA and no login");
    let queue = server.queue();
    v.show("the queue", &queue);

    println!("--- 2c. a relay with a certificate nobody trusts");
    let pki = TestPki::new(&["127.0.0.1", "localhost"])?;
    let sim_tls = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_tls.enable_tls(pki.server_config()?);
    let entry_tls = entry_for(&options.domain, sim_tls.port(), Security::Starttls);
    let taken = set(&[&entry_tls]);
    v.say(taken.is_ok(), format!("the order for the TLS relay is carried out ({taken:?})"));
    server.clear_queue();
    let mark = sim_tls.events().len();
    server.send_outside(&address, &password);
    wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_tls, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::StartTls)), "the real server asks for STARTTLS");
    v.say(!events.iter().any(|e| matches!(e, Seen::TlsEstablished)) && !has_login(&events) && !has_mail(&events), "the real server refuses the certificate: no handshake, no login, no mail");
    let queue = server.queue();
    v.show("the queue", &queue);

    // ---- 5. the look at the relay, from the server, over TLS ----
    println!("--- 5. the look at the relay (openssl s_client on the server)");
    let wrong = Secret::new("not-the-password");
    let look = |entry: &RelayEntry, secret: &Secret| look_at_relay(&ssh, &target, entry, secret, &limits).map_err(|w| w.to_string());
    let untrusted = look(&entry_tls, &secret);
    v.say(matches!(untrusted, Ok(RelayVerdict::TlsFailed)), format!("a certificate nobody trusts says TlsFailed ({untrusted:?})"));
    v.say(sim_tls.logins().is_empty(), "the login was not tried over a connection with a certificate nobody trusts");
    sim_plain.offer_starttls(false);
    let no_starttls = look(&entry_plain, &secret);
    v.say(matches!(no_starttls, Ok(RelayVerdict::NoTls)), format!("a relay that offers no STARTTLS says NoTls ({no_starttls:?})"));
    let closed = entry_for(&options.domain, azul_testroom::CLOSED_PORT, Security::Starttls);
    let blocked = look(&closed, &secret);
    v.say(matches!(blocked, Ok(RelayVerdict::PortBlocked)), format!("a port where nothing listens says PortBlocked ({blocked:?})"));

    // the authority of the relay goes into the store of the system, as the owner of a private relay would do it
    println!("--- the authority of the test relay is trusted by the system");
    let install_ca = format!(
        "{PRELUDE}$SUDO mkdir -p /usr/local/share/ca-certificates\n$SUDO tee /usr/local/share/ca-certificates/azlin-relay-test.crt >/dev/null <<'CA_PEM'\n{}CA_PEM\n$SUDO update-ca-certificates 2>&1 | tail -n 3\n",
        pki.ca_pem
    );
    let (code, said) = server.run(&install_ca, 120);
    v.say(code == 0, "the authority is in the store of the system");
    v.show("update-ca-certificates", &said);
    let ready = look(&entry_tls, &secret);
    v.say(matches!(ready, Ok(RelayVerdict::Ready)), format!("a trusted certificate and a right login say Ready ({ready:?})"));
    let bad_login = look(&entry_tls, &wrong);
    v.say(matches!(bad_login, Ok(RelayVerdict::WrongPassword)), format!("a wrong login says WrongPassword ({bad_login:?})"));
    let sim_implicit = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_implicit.enable_tls(pki.server_config()?);
    sim_implicit.implicit_tls(true);
    let entry_implicit = entry_for(&options.domain, sim_implicit.port(), Security::Tls);
    let implicit = look(&entry_implicit, &secret);
    v.say(matches!(implicit, Ok(RelayVerdict::Ready)), format!("TLS from the first byte says Ready ({implicit:?})"));
    v.say(!sim_tls.saw_mail() && !sim_implicit.saw_mail(), "no look sent a mail");

    // ---- 2d. the order of the app and the real server's trust ----
    println!("--- 2d. the relay is ordered and the real server decides about the certificate");
    server.clear_queue();
    let mark = sim_tls.events().len();
    let on = set(&[&entry_tls]);
    v.say(on.is_ok(), format!("the relay that is ready is ordered ({on:?})"));
    server.send_outside(&address, &password);
    wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
    std::thread::sleep(Duration::from_secs(8));
    let mut events = after(&sim_tls, mark);
    let mut trusted = events.iter().any(|e| matches!(e, Seen::TlsEstablished));
    v.show("what the relay saw", &format!("{events:?}"));
    if !trusted {
        println!("NOTE the real server did not take the authority from the store of the system; it is started again once to read the store");
        let _ = server.run(&format!("{PRELUDE}$SUDO systemctl restart stalwart.service; sleep 5\n"), 90);
        server.clear_queue();
        let mark = sim_tls.events().len();
        server.send_outside(&address, &password);
        wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
        std::thread::sleep(Duration::from_secs(8));
        events = after(&sim_tls, mark);
        trusted = events.iter().any(|e| matches!(e, Seen::TlsEstablished));
        v.show("what the relay saw after the restart", &format!("{events:?}"));
    }
    println!("NOTE the real server {} the authority of the system's store for the relay", if trusted { "uses" } else { "does not use" });
    if trusted {
        v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "the message went through the relay: the relay saw the data");
        v.say(events.iter().any(|e| matches!(e, Seen::Auth { ok: true, .. })), "the real server logged in with the secret of the order");
    } else {
        v.say(!has_login(&events) && !has_mail(&events), "the real server keeps checking the certificate against its own list of authorities: nothing was sent");
    }
    v.show("the queue", &server.queue());

    // ---- 2e. what the queue says after a wrong login, a 4xx and a 5xx (the certificate is not checked) ----
    println!("--- 2e. the answers of a relay, read in the queue (the plan does not check the certificate here)");
    let mut kept: Vec<SmtpRelaySim> = Vec::new();
    let cases: [(&str, &str, Option<Rcpt>); 4] = [
        ("a wrong login", "a-wrong-password", None),
        ("a 4xx at the recipient", RELAY_PASSWORD, Some(Rcpt::Defer(451, "4.7.1 greylisted, try again later".to_string()))),
        ("a 5xx at the recipient", RELAY_PASSWORD, Some(Rcpt::Refuse(554, "5.7.1 sender address not verified".to_string()))),
        ("a relay that takes the mail", RELAY_PASSWORD, Some(Rcpt::Accept)),
    ];
    for (what, password_in_plan, rcpt) in cases {
        let sim = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
        sim.enable_tls(pki.server_config()?);
        if let Some(rcpt) = rcpt.clone() {
            sim.recipients(rcpt);
        }
        let (taken, said) = apply_text(&server, &plan_by_hand(&options.domain, sim.port(), password_in_plan, Lax::Certificate));
        v.say(taken, format!("{what}: the plan is taken"));
        if !taken {
            v.show("what the tool said", &said);
            kept.push(sim);
            continue;
        }
        server.clear_queue();
        server.send_outside(&address, &password);
        wait_until(45, || sim.events().iter().any(|e| matches!(e, Seen::Auth { .. } | Seen::TlsEstablished | Seen::StartTls)));
        std::thread::sleep(Duration::from_secs(8));
        let events = sim.events();
        v.show(&format!("{what}: what the relay saw"), &format!("{events:?}"));
        match &rcpt {
            None => v.say(events.iter().any(|e| matches!(e, Seen::Auth { ok: false, .. })) && !has_mail(&events), "the real server logged in with a wrong secret and sent no mail"),
            Some(Rcpt::Defer(code, _)) => v.say(events.iter().any(|e| matches!(e, Seen::RcptTo(_, c) if c == code)) && !events.iter().any(|e| matches!(e, Seen::Data(_))), "the real server tried the recipient and the relay deferred it"),
            Some(Rcpt::Refuse(code, _)) => v.say(events.iter().any(|e| matches!(e, Seen::RcptTo(_, c) if c == code)) && !events.iter().any(|e| matches!(e, Seen::Data(_))), "the real server tried the recipient and the relay refused it"),
            Some(Rcpt::Accept) => v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "the relay took the message"),
        }
        v.show(&format!("{what}: the queue"), &server.queue());
        if matches!(rcpt, Some(Rcpt::Refuse(..))) {
            std::thread::sleep(Duration::from_secs(6));
            v.show(&format!("{what}: the newest messages of the mailbox"), &server.mailbox(&address, &password));
        }
        kept.push(sim);
    }

    // ---- 2f. TLS is asked for but not required: a relay that offers none gets the mail in the clear ----
    println!("--- 2f. STARTTLS is optional in the plan and the relay offers none");
    let (sim_clear, events, said) = send_in_the_clear(&server, &options.domain, &address, &password);
    v.say(said.is_none(), "the plan with STARTTLS as optional is taken");
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::Data(_))) && !events.iter().any(|e| matches!(e, Seen::StartTls)), "the message went to the relay in the clear, as the plan allowed");
    kept.push(sim_clear);

    // ---- 2g. the same, with the log at debug level: this is where the server names a delivery without TLS ----
    println!("--- 2g. the log at debug level names a delivery without TLS");
    let set_level = |level: &str| {
        let body = format!(
            "ID=$(cli query Tracer --json 2>&1 | grep -o '\"id\":\"[^\"]*\"' | head -n 1 | cut -d'\"' -f4)\ncli update Tracer \"$ID\" --field level={level} 2>&1\ncli create Action/ReloadSettings --json '{{}}' 2>&1\n"
        );
        server.cli(&body, 60)
    };
    let (code, said) = set_level("debug");
    v.say(code == 0, "the level of the log is set to debug and the settings are reloaded");
    v.show("what the tool said", &said);
    let (sim_debug, events, _) = send_in_the_clear(&server, &options.domain, &address, &password);
    v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "a second message went to the relay in the clear");
    kept.push(sim_debug);
    let unavailable = "grep -c '(delivery.start-tls-unavailable)'";
    let count_line = format!("{PRELUDE}$SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' | {unavailable} || true\n");
    let mut seen_unavailable = server.run(&count_line, 60).1.trim().parse::<u32>().unwrap_or(0);
    if seen_unavailable == 0 {
        println!("NOTE the log level is not taken from a reload; the service is started again once");
        let _ = server.run(&format!("{PRELUDE}$SUDO systemctl restart stalwart.service; sleep 6\n"), 90);
        let (sim_again, events, _) = send_in_the_clear(&server, &options.domain, &address, &password);
        v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "a third message went to the relay in the clear");
        kept.push(sim_again);
        seen_unavailable = server.run(&count_line, 60).1.trim().parse::<u32>().unwrap_or(0);
    }
    v.say(seen_unavailable >= 1, format!("the log names the delivery without TLS ({seen_unavailable} lines of delivery.start-tls-unavailable)"));
    let (_, line) = server.run(&format!("{PRELUDE}$SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' | grep '(delivery.start-tls-unavailable)' | cut -c1-700 | tail -n 2\n"), 60);
    v.show("the line as the server writes it", &line);
    let (code, said) = set_level("info");
    v.say(code == 0, "the level of the log is back at info");
    v.show("what the tool said", &said);

    // ---- 3. switched off ----
    println!("--- 3. the relay is switched off");
    let off = set(&[]);
    v.say(off.is_ok(), format!("the order without a relay is carried out ({off:?})"));
    let back = server.plan_back();
    let strategy = between(&back, "STRATEGY-BEGIN", "STRATEGY-END");
    v.show("the strategy read back", strategy);
    v.say(!strategy.contains(&format!("sender_domain == '{}'", options.domain)) && !strategy.contains("'relay-") && !strategy.contains("'by-hand'"), "the strategy holds no rule for the domain any more");
    // no relay of the test may see a connection from now on: not the ones that are still up, and not the new one
    let sim_off = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    server.clear_queue();
    let sims: Vec<&SmtpRelaySim> = [&sim_plain, &sim_tls, &sim_implicit, &sim_off].into_iter().chain(kept.iter()).collect();
    let marks: Vec<usize> = sims.iter().map(|sim| sim.events().len()).collect();
    // the server looks for the MX records of the recipient's domain when it sends directly: the log counts it
    let lookups = || server.run(&format!("{PRELUDE}$SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' | grep -c '(delivery.mx-lookup-failed)' || true\n"), 60).1.trim().parse::<u32>().unwrap_or(0);
    let lookups_before = lookups();
    let sent = server.send_outside(&address, &password);
    v.say(sent.contains("SENT=yes"), "the mailbox hands the mail to the real server");
    std::thread::sleep(Duration::from_secs(12));
    let touched = sims.iter().zip(&marks).filter(|(sim, mark)| sim.events().len() > **mark).count();
    v.say(touched == 0, format!("the mail did not go to any relay ({touched} of {} relays saw a connection)", sims.len()));
    v.show("the queue (the mail goes out directly, to a domain that does not exist)", &server.queue());
    let lookups_after = lookups();
    v.say(lookups_after > lookups_before, format!("the mail left directly: the server looked for the MX records of the recipient's domain ({lookups_before} lookups before, {lookups_after} after)"));
    let (_, direct) = server.run(&format!("{PRELUDE}$SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' | grep -E '\\((delivery\\.mx-lookup-failed|delivery\\.dsn-perm-fail)\\)' | cut -c1-360 | tail -n 2\n"), 60);
    v.show("the last lines of the log about it", &direct);

    // ---- 4. the log patterns against the real log ----
    println!("--- 4. the counts of the reputation panel against the real log");
    let (_, tracer) = server.cli("ID=$(cli query Tracer --json 2>&1 | grep -o '\"id\":\"[^\"]*\"' | head -n 1 | cut -d'\"' -f4); cli get Tracer \"$ID\" --json 2>&1 | head -c 800\n", 60);
    v.show("where the server writes its log (Tracer)", &tracer);
    let (_, files) = server.run(&format!("{PRELUDE}$SUDO ls -la /var/log/stalwart 2>&1 | head -n 20\n"), 60);
    v.show("the log directory of the server", &files);
    let (_, shape) = server.run(
        &format!(
            "{PRELUDE}T=$(mktemp)\n\
             $SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' > \"$T\"\n\
             wc -l \"$T\"\n\
             echo '== the first lines'; head -n 6 \"$T\" | cut -c1-420\n\
             echo '== the names of the events (count, name)'; grep -o -E '\\([a-z]+\\.[a-z0-9-]+\\)' \"$T\" | sort | uniq -c | sort -rn | head -n 70\n\
             rm -f \"$T\"\n"
        ),
        90,
    );
    v.show("the real log files of the server", &shape);
    let (_, lines) = server.run(
        &format!(
            "{PRELUDE}$SUDO sh -c 'cat /var/log/stalwart/stalwart.log* 2>/dev/null' | grep -E '\\((delivery\\.(delivered|dsn-perm-fail|start-tls-error|start-tls-unavailable|start-tls-disabled|rcpt-to-rejected|auth-failed|mx-lookup-failed)|queue\\.rescheduled)\\)' | cut -c1-800\n"
        ),
        60,
    );
    println!("  | the lines of the events that are counted (all of them):");
    for line in lines.lines() {
        println!("  |   {line}");
    }
    let domain = DnsName::try_from(options.domain.clone()).map_err(|error| format!("{}: {error}", options.domain))?;
    let reputation = || -> Result<Reputation, String> {
        let order = Order::LookReputation { names: Vec::new(), domain: domain.clone() };
        let Done::Reputation(found) = owner.give(&ssh, &target, |server, known| server.watch(known, order, &mut OsRng))? else {
            return Err("the answer of another order".to_string());
        };
        Ok(found)
    };
    let before = reputation()?;
    v.say(matches!(before.deliveries, Look::Known(_)), format!("the order counts the log ({:?})", before.deliveries));
    if let Look::Known(found) = before.deliveries {
        v.say(found.delivered >= 3, format!("the real log counts the delivered mail: the three that went through the relay ({} delivered)", found.delivered));
        v.say(found.deferred >= 4, format!("the real log counts the attempts that wait for another try: the 454, the certificate, the login and the 451 ({} deferred)", found.deferred));
        v.say(found.bounced >= 3, format!("the real log counts the mail that was refused for good: no STARTTLS, the 554 and the address that does not exist ({} bounced)", found.bounced));
        v.say(found.plain >= 1, format!("the real log counts the mail that went out without TLS ({} plain)", found.plain));
    }

    // ---- 6. the DMARC reports the server has read ----
    println!("--- 6. a DMARC report that comes in at postmaster@{} is read back", options.domain);
    let known_before = server.dmarc_ids().len();
    let (_, settings) = server.cli("cli get ReportSettings --json 2>&1 | head -c 1500\n", 60);
    v.show("the settings of the reports (ReportSettings)", &settings);
    for (what, body) in [
        ("the plain query", "cli query DmarcExternalReport 2>&1 | head -c 600\n"),
        ("the query with --json", "cli query DmarcExternalReport --json 2>&1 | head -c 600\n"),
        ("the query with --json and --fields id", "cli query DmarcExternalReport --json --fields id 2>&1 | head -c 600\n"),
        ("the query of the script (a domain filter)", "cli query DmarcExternalReport --json --fields id --where 'domain=example.test' 2>&1 | head -c 600\n"),
    ] {
        let (_, said) = server.cli(body, 60);
        v.show(what, &said);
    }
    let reporter_ip = "198.51.100.23";
    let sent = server.send_dmarc_report(&options.domain, reporter_ip, 7);
    v.show("what the server said to the mail with the report", &sent);
    v.say(sent.contains("SENT=yes"), "postmaster@ takes the mail with the report");
    let came = wait_until(40, || server.dmarc_ids().len() > known_before);
    v.say(came, "the server keeps the report as an object (DmarcExternalReport)");
    let ids = server.dmarc_ids();
    if let Some(id) = ids.first() {
        let (_, plain) = server.cli(&format!("cli get DmarcExternalReport '{id}' 2>&1 | head -c 2500\n"), 60);
        v.show("cli get DmarcExternalReport (as text)", &plain);
        let (_, json) = server.cli(&format!("cli get DmarcExternalReport '{id}' --json 2>&1 | head -c 2500\n"), 60);
        v.show("cli get DmarcExternalReport --json", &json);
    }
    // the order takes the first reports: the tool must list the newest one first
    std::thread::sleep(Duration::from_secs(2));
    let second_ip = "198.51.100.24";
    let sent_again = server.send_dmarc_report(&options.domain, second_ip, 3);
    v.say(sent_again.contains("SENT=yes"), "postmaster@ takes a second report");
    v.say(wait_until(40, || server.dmarc_ids().len() >= known_before + 2), "the server keeps the second report as well");
    let ids = server.dmarc_ids();
    if let Some(first) = ids.first() {
        let (_, json) = server.cli(&format!("cli get DmarcExternalReport '{first}' --json 2>&1 | head -c 3000\n"), 60);
        v.say(json.contains(second_ip), format!("the id that the tool lists first is the newest report (ids in the order of the tool: {ids:?})"));
    }
    let after = reputation()?;
    match (&before.reports, &after.reports) {
        (Look::Known(old), Look::Known(new)) => {
            v.say(new.reports == old.reports + 2, format!("the order reads both reports ({} before, {} now)", old.reports, new.reports));
            v.say(new.unreadable == old.unreadable, format!("no report is left unread ({} before, {} now)", old.unreadable, new.unreadable));
            for (ip, count) in [(reporter_ip, 7), (second_ip, 3)] {
                // a computer that was used before has the reports of the runs before
                let of = |reports: &Reports| reports.senders.iter().find(|sender| sender.address.to_string() == ip).map_or((0, 0), |sender| (sender.messages, sender.passed));
                let (was, now) = (of(old), of(new));
                v.say(now.0 == was.0 + count && now.1 == was.1, format!("{ip} has {count} messages more, and none of them passed ({was:?} before, {now:?} now)"));
            }
        }
        (before, after) => v.say(false, format!("the order gives the sum of the reports ({before:?} before, {after:?} after)")),
    }

    // ---- 7. a server that was set up before the group postmaster ----
    println!("--- 7. the Configure step looks at the group postmaster and puts it back");
    let host = check_host(&ssh, &target, &limits).map_err(|w| format!("host check: {w}"))?;
    let triple = triple_for(&host.report.arch).map_err(|w| format!("triple: {w}"))?;
    let look = |what: &str| check_step(&ssh, &target, &spec, StepId::Configure, triple, &limits).map_err(|w| format!("{what}: {w}"));
    match look("look with the group") {
        Ok(report) => v.say(report.state == Some(CheckState::Unchanged) && report.drift.is_empty(), format!("a server with the group is looked at as done ({:?}, drift {:?})", report.state, report.drift)),
        Err(e) => v.say(false, e),
    }
    let (_, accounts) = server.cli("cli query Account --json --fields name 2>&1 | head -c 1500\n", 60);
    v.show("the accounts as the tool prints them", &accounts);
    v.say(accounts.contains("\"postmaster\""), "the group postmaster is among the accounts");
    // an old server: the group is taken away
    let take = "ID=$(cli query Account --json --fields name 2>/dev/null | tr '{}' '\\n\\n' | grep '\"name\": *\"postmaster\"' | sed -n 's/.*\"id\": *\"\\([a-z0-9]*\\)\".*/\\1/p' | head -n 1)\n\
                echo \"GROUP-ID=$ID\"\n\
                [ -n \"$ID\" ] && cli delete Account --ids \"$ID\" 2>&1 | head -c 400\n";
    let (_, taken_away) = server.cli(take, 60);
    v.show("the group is taken away", &taken_away);
    let refused = server.send_dmarc_report(&options.domain, "198.51.100.25", 1);
    v.show("a report to the address without the group", &refused);
    v.say(refused.contains("SENT=no"), "without the group the server refuses the mail of a report (the finding of case 6)");
    match look("look without the group") {
        Ok(report) => {
            v.say(report.state == Some(CheckState::Drift), format!("the look of the old server says drift ({:?})", report.state));
            v.say(report.drift.iter().any(|d| d == "account:postmaster"), format!("the drift names the group ({:?})", report.drift));
        }
        Err(e) => v.say(false, e),
    }
    match apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits) {
        Ok(state) => v.say(state == StepState::Changed, format!("the apply of the step makes the group ({state:?})")),
        Err(w) => v.say(false, format!("the apply of the step failed: {w}")),
    }
    match look("look after the repair") {
        Ok(report) => v.say(report.state == Some(CheckState::Unchanged) && report.drift.is_empty(), format!("the look after the repair says done ({:?}, drift {:?})", report.state, report.drift)),
        Err(e) => v.say(false, e),
    }
    let accepted = server.send_dmarc_report(&options.domain, "198.51.100.26", 2);
    v.show("a report to the repaired address", &accepted);
    v.say(accepted.contains("SENT=yes"), "after the repair the server takes the mail of a report again");
    match apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits) {
        Ok(state) => v.say(state == StepState::Unchanged, format!("a second apply changes nothing ({state:?})")),
        Err(w) => v.say(false, format!("the second apply failed: {w}")),
    }

    // ---- 8. a server that was set up before programs could no longer register themselves ----
    println!("--- 8. the Configure step closes the registration of programs");
    let (_, address) = server.run(&format!("{PRELUDE}$SUDO ip addr add {OWN_ADDRESS}/32 dev lo 2>/dev/null; ip addr show dev lo\n"), 30);
    v.say(address.contains(OWN_ADDRESS), "the computer has an address that is not the loopback (the rule lets the loopback in)");
    v.say(server.register() == "404", format!("the server of the set-up knows no address to register at ({})", server.register()));
    let open = r#"cli update Http --json '{"allowedEndpoints":{"match":{},"else":"200"}}' && cli create Action/ReloadSettings --json '{}'"#;
    let (code, said) = server.cli(&format!("{open}\n"), 60);
    v.say(code == 0, format!("the rule is taken away, as on an older server (exit {code}): {}", said.lines().last().unwrap_or_default()));
    let before = server.register();
    v.say(before == "201", format!("without the rule anybody registers a program ({before})"));
    match look("look at an open server") {
        Ok(report) => v.say(report.drift.iter().any(|d| d == "doors:open"), format!("the look says it ({:?})", report.drift)),
        Err(e) => v.say(false, e),
    }
    for wanted in [StepState::Changed, StepState::Unchanged] {
        match apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits) {
            Ok(state) => v.say(state == wanted, format!("the apply says {state:?}")),
            Err(w) => v.say(false, format!("the apply failed: {w}")),
        }
    }
    let after = server.register();
    v.say(after == "404", format!("after it nobody does ({after})"));
    match look("look at the closed server") {
        Ok(report) => v.say(report.drift.is_empty(), format!("the look says done ({:?})", report.drift)),
        Err(e) => v.say(false, e),
    }
    // the owner's own rule is his: it is neither reported nor replaced
    let own = r#"cli update Http --json '{"allowedEndpoints":{"match":{"0":{"if":"starts_with(path, '"'"'/scim'"'"')","then":"403"}},"else":"200"}}' && cli create Action/ReloadSettings --json '{}'"#;
    let (code, _) = server.cli(&format!("{own}\n"), 60);
    match apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits) {
        Ok(state) => v.say(code == 0 && state == StepState::Unchanged, format!("a rule of the owner is left alone ({state:?})")),
        Err(w) => v.say(false, format!("the apply over the owner's rule failed: {w}")),
    }
    // also when the server does not run: then the step sets it up again in recovery mode
    let (_, _) = server.run(&format!("{PRELUDE}$SUDO systemctl stop stalwart.service\n"), 60);
    let state = apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits);
    let (_, rule) = server.cli("for _ in $(seq 1 60); do curl -s -o /dev/null http://127.0.0.1:8080/healthz/ready && break; sleep 1; done\ncli get Http --json --fields allowedEndpoints\n", 90);
    v.say(state == Ok(StepState::Changed) && rule.contains("/scim") && !rule.contains("/auth/register"), format!("and a set-up of a server that was down keeps it ({state:?}, {})", rule.trim()));
    let (_, _) = server.cli(&format!("{open}\n"), 60);
    let _closed = apply_step(&ssh, &target, &spec, StepId::Configure, triple, &limits);
    server.clear_queue();
    Ok(v.ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| matches!(a.as_str(), "--help" | "-h" | "help")) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = parse(&args).and_then(|options| run(&options));
    match result {
        Ok(true) => {
            println!("VMRELAY-RESULT PASS");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("VMRELAY-RESULT FAIL");
            ExitCode::from(1)
        }
        Err(message) => {
            eprintln!("azworkspace-vmrelay: {message}");
            println!("VMRELAY-RESULT ERROR");
            ExitCode::from(2)
        }
    }
}

//! `azworkspace-vmtest`: the install of Azlin Workspace against a real computer you own, run twice.
//!
//! ```text
//! azworkspace-vmtest USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
//!                              [--mailbox test] [--accept-host-key]
//! ```
//!
//! It signs in with the app's own SSH code, runs the install (download, service, configure,
//! firewall, verify), makes a mailbox, sends one mail to it, and reads the state of the server:
//! the hashes of every file under `/etc/stalwart` and `/etc/azlin`, of the unit files, and the
//! number of messages in the mailbox. Then it runs the whole install a second time from a model
//! that knows nothing and reads the state again. The second run must say `unchanged` for every
//! step that changes the server, and the two states must be equal. Any difference is printed and
//! the program ends with code 1.
//!
//! The computer is changed for real: Stalwart is installed on it. Use a computer that is meant for
//! it (a new virtual machine, a container with systemd, a CI runner). The domain is a made-up one
//! by default; no DNS is needed for this test.

use std::{fs, path::PathBuf, process::ExitCode, time::Duration};

use azworkspace_core::{
    admin_model::Install,
    checks::Level,
    limits::Limits,
    ssh::{check_host_key, pin, HostTrust, OpenSsh, SshTransport, Target},
    ssh_keys::generate_and_store,
    stalwart_plan::{Release, Secret, Spec, StepId, StepState},
    stalwart_ssh::{check_host, create_mailbox, health, install, Event, TcpReach},
};

const HELP: &str = "usage:
  azworkspace-vmtest USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
                               [--mailbox test] [--accept-host-key]";

struct Options {
    user: String,
    host: String,
    port: u16,
    work: PathBuf,
    key: Option<PathBuf>,
    domain: String,
    mailbox: String,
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
        work: PathBuf::from("azworkspace-vmtest-work"),
        key: None,
        domain: "example.test".to_string(),
        mailbox: "test".to_string(),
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
            "--accept-host-key" => options.accept_host_key = true,
            other => return Err(format!("unknown option {other}\n{HELP}")),
        }
    }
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

fn state_script(address: &str, password: &str) -> String {
    format!(
        r#"SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo -n"
echo "HASH-BEGIN"
for d in /etc/stalwart /etc/azlin; do
  if $SUDO test -d "$d"; then $SUDO find "$d" -type f | sort | while read -r f; do $SUDO sha256sum "$f"; done; fi
done
for u in /etc/systemd/system/stalwart*.service /etc/systemd/system/azlin*.service; do [ -f "$u" ] && sha256sum "$u"; done
echo "HASH-END"
USERPASS='{address}:{password}'
SESSION=$(curl -s -u "$USERPASS" http://127.0.0.1:8080/jmap/session)
ACCOUNT=$(printf '%s' "$SESSION" | grep -o '"urn:ietf:params:jmap:mail":"[^"]*"' | head -1 | sed 's/.*:"\([^"]*\)"$/\1/')
COUNT=$(curl -s -u "$USERPASS" -H 'Content-Type: application/json' -d '{{"using":["urn:ietf:params:jmap:core","urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{{"accountId":"'"$ACCOUNT"'","calculateTotal":true}},"c"]]}}' http://127.0.0.1:8080/jmap/ | grep -o '"total":[0-9]*' | head -1 | cut -d: -f2)
echo "MAIL-COUNT=${{COUNT:-unknown}}"
"#
    )
}

fn send_script(address: &str, domain: &str) -> String {
    format!(
        r#"printf 'From: probe@example.net\r\nTo: {address}\r\nSubject: azworkspace vmtest\r\n\r\nthe one mail of the test\r\n' > /tmp/azworkspace-vmtest.eml
curl -s --url smtp://127.0.0.1:25 --mail-from probe@example.net --mail-rcpt '{address}' -T /tmp/azworkspace-vmtest.eml && echo "SENT={domain}"
rm -f /tmp/azworkspace-vmtest.eml
"#
    )
}

struct Run {
    /// `(step, state)` of every step that was run.
    steps: Vec<(StepId, StepState)>,
}

fn pass(ssh: &dyn SshTransport, target: &Target, spec: &Spec, limits: &Limits, label: &str) -> Result<Run, String> {
    println!("--- {label}");
    let host = check_host(ssh, target, limits).map_err(|w| format!("host check: {w}"))?;
    for check in &host.checks {
        println!("check {} {:?}", check.id, check.level);
    }
    let mut model = Install::default();
    let mut steps = Vec::new();
    let mut on_event = |step: StepId, event: &Event| match event {
        Event::Started => println!("step {} ...", step.name()),
        Event::Done(state) => {
            println!("step {} {state:?}", step.name());
            steps.push((step, *state));
        }
        Event::Failed(words) => println!("step {} FAILED {words}", step.name()),
    };
    let installed = install(ssh, target, spec, &host, &mut model, limits, &mut on_event).map_err(|w| format!("install: {w}"))?;
    println!("version {}, domain id {}, {} DKIM keys", installed.version, installed.domain_id, installed.keys.len());
    Ok(Run { steps })
}

fn snapshot(ssh: &dyn SshTransport, target: &Target, address: &str, password: &str) -> Result<(String, String), String> {
    let output = ssh.run(target, &state_script(address, password), Duration::from_secs(120)).map_err(|w| format!("state: {w}"))?;
    let hashes = between(&output.stdout, "HASH-BEGIN", "HASH-END").to_string();
    let count = output.stdout.lines().find_map(|l| l.strip_prefix("MAIL-COUNT=")).unwrap_or("unknown").trim().to_string();
    Ok((hashes, count))
}

fn run(options: &Options) -> Result<bool, String> {
    let limits = Limits::default();
    fs::create_dir_all(&options.work).map_err(|e| format!("cannot make {}: {e}", options.work.display()))?;
    let known_hosts = options.work.join("known_hosts");
    let ssh = OpenSsh::default();

    // the key
    let key_path: PathBuf = match &options.key {
        Some(path) => path.clone(),
        None => {
            let existing = options.work.join("vmtest.key");
            if existing.exists() {
                existing
            } else {
                let key = generate_and_store(&options.work, "vmtest").map_err(|w| format!("key: {w}"))?;
                println!("made a key: {}", key.path);
                PathBuf::from(key.path)
            }
        }
    };
    let target = Target { host: options.host.clone(), port: options.port, user: options.user.clone(), key_path: key_path.clone(), known_hosts: known_hosts.clone() };

    // the host key: shown, and pinned only when you said that you compared it
    match check_host_key(&ssh, &known_hosts, &options.host, options.port).map_err(|w| format!("host key: {w}"))? {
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

    // the sign-in
    let probe = ssh.run(&target, "echo ok", Duration::from_secs(30));
    if probe.as_ref().map_or(true, |o| o.code != 0 || !o.stdout.contains("ok")) {
        let public = fs::read_to_string(format!("{}.pub", key_path.display())).unwrap_or_default();
        return Err(format!(
            "cannot sign in as {}@{}: {}\nput this line into ~/.ssh/authorized_keys of that user on the host, then run again:\n{}",
            options.user,
            options.host,
            probe.map_or_else(|w| w.to_string(), |o| o.stderr.trim().to_string()),
            public.trim()
        ));
    }

    let spec = Spec::new(&options.domain, Release::default(), &limits).map_err(|w| format!("spec: {w}"))?;
    let address = format!("{}@{}", options.mailbox, options.domain);
    let password = random_password()?;

    let first = pass(&ssh, &target, &spec, &limits, "first run")?;
    create_mailbox(&ssh, &target, &options.domain, &options.mailbox, Some(&Secret::new(&password)), &limits).map_err(|w| format!("mailbox: {w}"))?;
    let sent = ssh.run(&target, &send_script(&address, &options.domain), Duration::from_secs(60)).map_err(|w| format!("send: {w}"))?;
    println!("mail sent: {}", sent.stdout.contains("SENT="));
    // the mail is stored a moment after the server accepted it
    let mut before = snapshot(&ssh, &target, &address, &password)?;
    for _ in 0..10 {
        if before.1 != "0" && before.1 != "unknown" {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
        before = snapshot(&ssh, &target, &address, &password)?;
    }

    let second = pass(&ssh, &target, &spec, &limits, "second run")?;
    create_mailbox(&ssh, &target, &options.domain, &options.mailbox, Some(&Secret::new(&password)), &limits).map_err(|w| format!("mailbox (second run): {w}"))?;
    let after = snapshot(&ssh, &target, &address, &password)?;
    // the health of the running server, as the Health page reads it
    let looked = health(&ssh, &target, &spec, &TcpReach::default(), &limits).map_err(|w| format!("health: {w}"))?;
    for check in &looked.checks {
        println!("health {} {:?}", check.id, check.level);
    }

    // the verdict
    let mut ok = true;
    let mut say = |good: bool, text: String| {
        println!("{} {text}", if good { "PASS" } else { "FAIL" });
        ok &= good;
    };
    say(first.steps.iter().any(|(_, s)| *s == StepState::Changed), "the first run changed the server".to_string());
    for (step, state) in &second.steps {
        // the verify step only reads and always says changed
        if *step == StepId::Verify {
            continue;
        }
        say(*state == StepState::Unchanged, format!("second run, step {}: {state:?}", step.name()));
    }
    say(before.0 == after.0, format!("the hashes of /etc/stalwart, /etc/azlin and the units are equal ({} files)", before.0.lines().count()));
    if before.0 != after.0 {
        let a: Vec<&str> = before.0.lines().collect();
        let b: Vec<&str> = after.0.lines().collect();
        for line in a.iter().filter(|l| !b.contains(l)) {
            println!("  only before: {line}");
        }
        for line in b.iter().filter(|l| !a.contains(l)) {
            println!("  only after:  {line}");
        }
    }
    say(looked.report.service == "active", format!("the health reads the service as {:?}", looked.report.service));
    say(looked.checks.iter().all(|c| c.level != Level::Fail), "no check of the health is a failure".to_string());
    say(before.1 == after.1 && before.1 != "unknown", format!("the mail count is {} before and {} after", before.1, after.1));
    Ok(ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| matches!(a.as_str(), "--help" | "-h" | "help")) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = parse(&args).and_then(|options| run(&options));
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("azworkspace-vmtest: {message}");
            ExitCode::from(2)
        }
    }
}

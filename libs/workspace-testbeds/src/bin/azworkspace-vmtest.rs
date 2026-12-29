//! `azworkspace-vmtest`: the install of Azlin Workspace against a real computer you own, run twice.
//!
//! ```text
//! azworkspace-vmtest USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
//!                              [--mailbox test] [--accept-host-key] [--skip-deliver]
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
//! Then it installs the program of the mail drive (the `Deliver` step: the one file `azdrive`, the
//! users `azlin-deliver` and `azlin-sync`, the folders and the two units) four ways: from the
//! published address, again after the program was taken away, from a file on this machine (the
//! local path mode: copied with scp to a stage folder that must be gone afterwards), and with a
//! file that is not the one of its entry (refused before anything is sent). The server needs to
//! reach the addresses of the list; `--skip-deliver` leaves this part out.
//!
//! The computer is changed for real: Stalwart is installed on it. Use a computer that is meant for
//! it (a new virtual machine, a container with systemd, a CI runner). The domain is a made-up one
//! by default; no DNS is needed for this test.

use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use azlin_run_program::{Env, Program, Run, Time, NETWORK, SYSTEM};
use azworkspace_core::{
    admin_model::Install,
    checks::Level,
    dns::Kind,
    dns_records::{mail_records, DkimKey, DmarcPolicy, MailSpec, Role},
    limits::Limits,
    server_files::{chosen_binaries, ServerBinary, BIN_DIR, DELIVER_UNIT, DELIVER_USER, PROGRAMS, SHARED_GROUP, SYNC_UNIT, SYNC_USER},
    ssh::{check_host_key, pin, HostTrust, OpenSsh, SshTransport, Target},
    ssh_agent::AgentSsh,
    ssh_russh::RusshSsh,
    ssh_keys::generate_and_store,
    stalwart_plan::{triple_for, CheckState, Release, Secret, Spec, StepId, StepState, CLI_FUNCTION},
    stalwart_ssh::{apply_deliver, check_deliver, check_host, create_mailbox, health, install, Event, TcpReach},
};

const HELP: &str = "usage:
  azworkspace-vmtest USER@HOST [--port 22] [--work DIR] [--key FILE] [--domain example.test]
                               [--mailbox test] [--accept-host-key] [--skip-deliver]
                               [--key-in-memory] [--russh] [--sign-in-only]";

struct Options {
    user: String,
    host: String,
    port: u16,
    work: PathBuf,
    key: Option<PathBuf>,
    domain: String,
    mailbox: String,
    accept_host_key: bool,
    skip_deliver: bool,
    /// Read the key file into memory and sign in through a private `ssh-agent` (no key file is
    /// given to `ssh`): the way the app connects with a key it keeps in the key store.
    key_in_memory: bool,
    /// Use the pure-Rust SSH client of the phones (the key is in memory as well): the check that it
    /// reaches a real OpenSSH server, with the post-quantum key exchange the policy asks for.
    russh: bool,
    /// Sign in, copy a file, and stop: the check that the way of signing in works on this computer.
    sign_in_only: bool,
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
        skip_deliver: false,
        key_in_memory: false,
        russh: false,
        sign_in_only: false,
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
            "--skip-deliver" => options.skip_deliver = true,
            "--key-in-memory" => options.key_in_memory = true,
            "--russh" => options.russh = true,
            "--sign-in-only" => options.sign_in_only = true,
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
curl -s --url smtp://127.0.0.1:25/probe.example.net --mail-from probe@example.net --mail-rcpt '{address}' -T /tmp/azworkspace-vmtest.eml && echo "SENT={domain}"
rm -f /tmp/azworkspace-vmtest.eml
"#
    )
}

struct Run {
    /// `(step, state)` of every step that was run.
    steps: Vec<(StepId, StepState)>,
    /// The CPU of the server, as the host check read it.
    arch: String,
    /// The id of the domain on the server and the keys it signs with.
    domain_id: String,
    keys: Vec<DkimKey>,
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
    Ok(Run { steps, arch: host.report.arch.clone(), domain_id: installed.domain_id.clone(), keys: installed.keys.clone() })
}

/// The list the programs publish, as it is checked in. The vmtest is built from it, so the test
/// installs the programs the app would install.
const PUBLISHED_LIST: &str = include_str!("../../../deliver/server-binaries.json");

fn published_list() -> Result<Vec<ServerBinary>, String> {
    let file: serde_json::Value = serde_json::from_str(PUBLISHED_LIST).map_err(|e| format!("the list of server programs: {e}"))?;
    if file["published"] != true {
        return Err("the list of server programs says it is not published, its addresses are empty (run again with --skip-deliver)".to_string());
    }
    serde_json::from_value(file["binaries"].clone()).map_err(|e| format!("the list of server programs: {e}"))
}

/// What is on the server of the program: the file, the units, the users, the folders and the stage
/// folders in `/tmp`.
struct ServerPrograms {
    /// `(name, sha256)` of every program that is installed.
    installed: Vec<(String, String)>,
    /// The names of the units that are there.
    units: Vec<String>,
    /// The users that are there and members of the shared group.
    members: Vec<String>,
    /// `<path> <mode> <owner>:<group>` of the folders of the contract that are there.
    folders: Vec<String>,
    /// `/tmp/azlin-stage.*` folders.
    stages: Vec<String>,
}

/// The folders of the contract with their mode and owner (section 1).
fn expected_folders() -> Vec<String> {
    vec![
        "/etc/azlin 755 root:root".to_string(),
        "/var/lib/azlin 755 root:root".to_string(),
        format!("/etc/azlin/mailboxes 700 {DELIVER_USER}:{DELIVER_USER}"),
        format!("/var/lib/azlin/state 700 {DELIVER_USER}:{DELIVER_USER}"),
        format!("/var/lib/azlin/spool 2770 {DELIVER_USER}:{SHARED_GROUP}"),
        format!("/var/lib/azlin/sync 700 {SYNC_USER}:{SYNC_USER}"),
    ]
}

fn look_at_programs(ssh: &dyn SshTransport, target: &Target) -> Result<ServerPrograms, String> {
    let script = format!(
        r#"SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo -n"
for p in {names}; do
  if $SUDO test -f "{BIN_DIR}/$p"; then echo "PROGRAM=$p $($SUDO sha256sum "{BIN_DIR}/$p" | awk '{{ print $1 }}')"; fi
done
for u in {units}; do
  if test -f "/etc/systemd/system/$u.service"; then echo "UNIT=$u"; fi
done
for u in {users}; do
  if id -nG "$u" 2>/dev/null | tr ' ' '\n' | grep -qx {group}; then echo "MEMBER=$u"; fi
done
for d in {folders}; do
  if $SUDO test -d "$d"; then echo "FOLDER=$d $($SUDO stat -c '%a %U:%G' "$d")"; fi
done
for d in /tmp/azlin-stage.*; do if [ -e "$d" ]; then echo "STAGE=$d"; fi; done
true
"#,
        names = PROGRAMS.join(" "),
        units = [DELIVER_UNIT, SYNC_UNIT].join(" "),
        users = [DELIVER_USER, SYNC_USER].join(" "),
        group = SHARED_GROUP,
        folders = expected_folders().iter().filter_map(|f| f.split(' ').next()).collect::<Vec<_>>().join(" "),
    );
    let output = ssh.run(target, &script, Duration::from_secs(60)).map_err(|w| format!("look at the programs: {w}"))?;
    let mut found = ServerPrograms { installed: Vec::new(), units: Vec::new(), members: Vec::new(), folders: Vec::new(), stages: Vec::new() };
    for line in output.stdout.lines() {
        if let Some(rest) = line.strip_prefix("PROGRAM=") {
            if let Some((name, hash)) = rest.split_once(' ') {
                found.installed.push((name.to_string(), hash.trim().to_string()));
            }
        } else if let Some(unit) = line.strip_prefix("UNIT=") {
            found.units.push(unit.trim().to_string());
        } else if let Some(user) = line.strip_prefix("MEMBER=") {
            found.members.push(user.trim().to_string());
        } else if let Some(folder) = line.strip_prefix("FOLDER=") {
            found.folders.push(folder.trim().to_string());
        } else if let Some(stage) = line.strip_prefix("STAGE=") {
            found.stages.push(stage.trim().to_string());
        }
    }
    Ok(found)
}

fn remove_programs(ssh: &dyn SshTransport, target: &Target) -> Result<(), String> {
    let files: Vec<String> = PROGRAMS.iter().map(|p| format!("{BIN_DIR}/{p}")).collect();
    let script = format!("SUDO=\"\"; [ \"$(id -u)\" -ne 0 ] && SUDO=\"sudo -n\"\n$SUDO rm -f {}\n", files.join(" "));
    let output = ssh.run(target, &script, Duration::from_secs(60)).map_err(|w| format!("take the programs away: {w}"))?;
    if output.code == 0 {
        Ok(())
    } else {
        Err(format!("the programs could not be taken away: {}", output.stderr.trim()))
    }
}

/// Downloads the programs of one CPU into `dir` on this machine and returns the list that names
/// them by file: no address, a `local_path`. The same list is written next to the files, the way a
/// person would write it by hand, and read back.
fn download_local(list: &[ServerBinary], triple: &str, dir: &Path) -> Result<Vec<ServerBinary>, String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let mut local = Vec::new();
    for binary in chosen_binaries(list, triple).map_err(|w| format!("deliver: {w}"))? {
        let path = dir.join(&binary.name);
        let words = ["-fsSL", "--retry", "3", "--max-time", "900", "-o"].map(OsStr::new).into_iter().chain([path.as_os_str(), OsStr::new(&binary.url)]);
        // four tries of 15 minutes
        let limit = Time::AtMost(Duration::from_secs(4 * 900 + 60));
        let ran = Run::new(Program::on_path("curl"), words, Env::ours(&[SYSTEM, NETWORK]), limit).run().map_err(|e| e.to_string())?;
        if !ran.went_well() {
            return Err(format!("the download of {}: curl {}: {}", binary.url, ran.end, ran.err.text().trim()));
        }
        local.push(ServerBinary { url: String::new(), local_path: Some(binary.name.clone()), ..binary.clone() });
    }
    let text = serde_json::to_string_pretty(&serde_json::json!({ "version": 1, "binaries": local })).map_err(|e| e.to_string())?;
    let file = dir.join("server-binaries-local.json");
    fs::write(&file, &text).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    let read: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    serde_json::from_value(read["binaries"].clone()).map_err(|e| format!("the list of local files: {e}"))
}

/// The verdict of a part of the test: every line is printed, one failure fails the part.
struct Verdict {
    ok: bool,
}

impl Verdict {
    fn say(&mut self, good: bool, text: impl AsRef<str>) {
        println!("{} {}", if good { "PASS" } else { "FAIL" }, text.as_ref());
        self.ok &= good;
    }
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

/// The records Stalwart says the domain needs (its own text, `dnsZoneFile`) against the records
/// the app lists. The mail exchanger and the DKIM keys must agree. A difference in any other
/// record is printed as a note: it is what the test teaches about the real server.
fn zone_comparison(ssh: &dyn SshTransport, target: &Target, options: &Options, run: &Run) -> Result<bool, String> {
    println!("--- the records of the server's own list (dnsZoneFile) against the list of the app");
    if run.domain_id.is_empty() || !run.domain_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(format!("the domain id {:?} is not usable", run.domain_id));
    }
    let script = format!("SUDO=\"\"; [ \"$(id -u)\" -ne 0 ] && SUDO=\"sudo -n\"\n{CLI_FUNCTION}cli get Domain '{}' --fields dnsZoneFile --json\n", run.domain_id);
    let output = ssh.run(target, &script, Duration::from_secs(120)).map_err(|w| format!("zone: {w}"))?;
    let mut v = Verdict { ok: true };
    let json = output.stdout.find('{').and_then(|a| output.stdout.rfind('}').map(|b| &output.stdout[a..=b]));
    let text = json.and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok()).and_then(|j| j["dnsZoneFile"].as_str().map(str::to_string));
    let Some(zone) = text else {
        v.say(false, format!("the server gave no dnsZoneFile (exit {}): {} {}", output.code, output.stdout.trim(), output.stderr.trim()));
        return Ok(v.ok);
    };
    println!("the zone file of the server:\n{zone}");
    let domain = options.domain.to_ascii_lowercase();
    let theirs = zone_records(&zone, &domain);
    v.say(!theirs.is_empty(), format!("the zone file holds {} records", theirs.len()));
    let spec = MailSpec { domain: domain.clone(), server_ip: options.host.parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string()), dkim: run.keys.clone(), dmarc: DmarcPolicy::None };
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
    for key in &run.keys {
        v.say(squashed.contains(&key.public_key), format!("the key {} the app reads from the server is in the server's own list", key.selector));
    }
    Ok(v.ok)
}

/// The `Deliver` step on a real server: from the addresses, taken away and installed again, from
/// files on this machine, with a file that differs, and with both an address and a file.
fn deliver(ssh: &dyn SshTransport, target: &Target, limits: &Limits, work: &Path, arch: &str) -> Result<bool, String> {
    let triple = triple_for(arch).map_err(|w| format!("deliver: {w}"))?;
    let list = published_list()?;
    let wanted: Vec<(String, String)> = chosen_binaries(&list, triple).map_err(|w| format!("deliver: {w}"))?.iter().map(|b| (b.name.clone(), b.sha256.to_ascii_lowercase())).collect();
    let programs_ok = |found: &ServerPrograms| wanted.iter().all(|w| found.installed.contains(w)) && [DELIVER_UNIT, SYNC_UNIT].iter().all(|u| found.units.iter().any(|f| f == u));
    let layout_ok = |found: &ServerPrograms| [DELIVER_USER, SYNC_USER].iter().all(|u| found.members.iter().any(|m| m == u)) && expected_folders().iter().all(|f| found.folders.contains(f));
    let mut v = Verdict { ok: true };

    println!("--- the programs of the mail drive, from the addresses of the list ({triple})");
    remove_programs(ssh, target)?;
    let look = check_deliver(ssh, target, &list, triple, limits).map_err(|w| format!("deliver, look: {w}"))?;
    v.say(look.state == Some(CheckState::Needed), format!("before the install the look says {:?}", look.state));
    let done = apply_deliver(ssh, target, &list, triple, work, limits).map_err(|w| format!("deliver from the addresses: {w}"))?;
    v.say(done == StepState::Changed, format!("the install from the addresses: {done:?}"));
    let found = look_at_programs(ssh, target)?;
    v.say(programs_ok(&found), "the program is on the server with the pinned hash and both units are there");
    v.say(layout_ok(&found), format!("the users {DELIVER_USER} and {SYNC_USER} are in the group {SHARED_GROUP} and the folders have the modes and owners of the contract ({:?}, members {:?})", found.folders, found.members));
    v.say(found.stages.is_empty(), format!("no stage folder is made when there is no local file ({:?})", found.stages));
    let look = check_deliver(ssh, target, &list, triple, limits).map_err(|w| format!("deliver, look: {w}"))?;
    v.say(look.is_unchanged(), format!("after the install the look says {:?}", look.state));
    let again = apply_deliver(ssh, target, &list, triple, work, limits).map_err(|w| format!("deliver, second install: {w}"))?;
    v.say(again == StepState::Unchanged, format!("a second install from the addresses: {again:?}"));

    println!("--- the programs are taken away and installed again from the addresses");
    remove_programs(ssh, target)?;
    let look = check_deliver(ssh, target, &list, triple, limits).map_err(|w| format!("deliver, look: {w}"))?;
    v.say(!look.is_unchanged(), format!("with the programs gone the look says {:?} {:?}", look.state, look.missing));
    let done = apply_deliver(ssh, target, &list, triple, work, limits).map_err(|w| format!("deliver, reinstall: {w}"))?;
    v.say(done == StepState::Changed, format!("the reinstall: {done:?}"));
    v.say(programs_ok(&look_at_programs(ssh, target)?), "the program and both units are back with the pinned hash");

    println!("--- the programs from files on this machine (local path mode)");
    let local_dir = work.join("programs");
    let local = download_local(&list, triple, &local_dir)?;
    remove_programs(ssh, target)?;
    let first = apply_deliver(ssh, target, &local, triple, &local_dir, limits).map_err(|w| format!("deliver from local files: {w}"))?;
    v.say(first == StepState::Changed, format!("the install from local files: {first:?}"));
    let found = look_at_programs(ssh, target)?;
    v.say(programs_ok(&found), "the program is on the server with the pinned hash");
    v.say(found.stages.is_empty(), format!("the stage folder is gone ({:?})", found.stages));
    let look = check_deliver(ssh, target, &local, triple, limits).map_err(|w| format!("deliver, look at local files: {w}"))?;
    v.say(look.is_unchanged(), format!("a look at a list of local files needs no file and says {:?}", look.state));
    let again = apply_deliver(ssh, target, &local, triple, &local_dir, limits).map_err(|w| format!("deliver, second install from local files: {w}"))?;
    v.say(again == StepState::Unchanged, format!("a second install from local files: {again:?}"));
    v.say(look_at_programs(ssh, target)?.stages.is_empty(), "the stage folder is gone after the second install too");

    println!("--- a file that is not the one of its entry");
    let mut tampered = local.clone();
    let victim = tampered.iter_mut().find(|b| b.name == PROGRAMS[0]).ok_or_else(|| format!("no entry for {}", PROGRAMS[0]))?;
    let mut bytes = fs::read(local_dir.join(&victim.name)).map_err(|e| e.to_string())?;
    bytes[0] ^= 0xff;
    fs::write(local_dir.join("changed-program"), bytes).map_err(|e| e.to_string())?;
    victim.local_path = Some("changed-program".to_string());
    remove_programs(ssh, target)?;
    let refused = apply_deliver(ssh, target, &tampered, triple, &local_dir, limits);
    v.say(
        refused.as_ref().err().is_some_and(|w| w.key == "azworkspace-deliver-binary-bad" && w.get("field") == Some("local_path")),
        format!("the changed file is refused by field: {}", refused.map_or_else(|w| w.to_string(), |s| format!("accepted ({s:?})"))),
    );
    let found = look_at_programs(ssh, target)?;
    v.say(found.installed.is_empty() && found.stages.is_empty(), format!("nothing was sent: {} programs and {} stage folders on the server", found.installed.len(), found.stages.len()));

    println!("--- a file and an address that cannot be reached: the file wins");
    let mut both = local.clone();
    for binary in &mut both {
        binary.url = "https://127.0.0.1:9/never-fetched".to_string();
    }
    let done = apply_deliver(ssh, target, &both, triple, &local_dir, limits).map_err(|w| format!("deliver with both: {w}"))?;
    v.say(done == StepState::Changed, format!("the install with both set: {done:?}"));
    let found = look_at_programs(ssh, target)?;
    v.say(programs_ok(&found) && found.stages.is_empty(), "the program is on the server and the stage folder is gone");
    println!("--- the two units");
    let verify = ssh
        .run(target, &format!("SUDO=\"\"; [ \"$(id -u)\" -ne 0 ] && SUDO=\"sudo -n\"\n$SUDO systemd-analyze verify /etc/systemd/system/{DELIVER_UNIT}.service /etc/systemd/system/{SYNC_UNIT}.service 2>&1\necho EXIT=$?\n"), Duration::from_secs(60))
        .map_err(|w| format!("systemd-analyze verify: {w}"))?;
    let exit = verify.stdout.lines().rev().find_map(|l| l.strip_prefix("EXIT=")).unwrap_or("?").trim().to_string();
    v.say(exit == "0", format!("both unit files pass systemd-analyze verify (exit {exit}): {}", verify.stdout.lines().filter(|l| !l.starts_with("EXIT=")).collect::<Vec<_>>().join(" | ")));
    Ok(v.ok)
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
    let ssh: Box<dyn SshTransport> = if options.russh {
        let text = fs::read_to_string(&key_path).map_err(|e| format!("cannot read the key {}: {e}", key_path.display()))?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let client = RusshSsh::new(&Secret::from_string(text), None, now).map_err(|w| format!("russh: {w}"))?;
        println!("the pure-Rust client of the phones signs in; it offers {:?}", client.kex.names);
        Box::new(client)
    } else if options.key_in_memory {
        let text = fs::read_to_string(&key_path).map_err(|e| format!("cannot read the key {}: {e}", key_path.display()))?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let agent = AgentSsh::new(OpenSsh::default(), None, now, &Secret::from_string(text)).map_err(|w| format!("key in memory: {w}"))?;
        println!("the key is held by a private ssh-agent; ssh gets no key file");
        Box::new(agent)
    } else {
        Box::new(OpenSsh::default())
    };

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

    if options.sign_in_only {
        // a file goes over scp with the same key, and is checked and taken away on the server
        let local = options.work.join("agent-copy.txt");
        fs::write(&local, "azworkspace-vmtest\n").map_err(|e| format!("cannot write {}: {e}", local.display()))?;
        let remote = "/tmp/azlin-vmtest-agent-copy";
        ssh.copy_file(&target, &local, remote, Duration::from_secs(60)).map_err(|w| format!("copy: {w}"))?;
        let looked = ssh.run(&target, &format!("test -s {remote} && rm -f {remote} && echo copied"), Duration::from_secs(30)).map_err(|w| format!("check the copy: {w}"))?;
        let mut ok = looked.stdout.contains("copied");
        let kex = probe.as_ref().ok().and_then(|o| o.kex.clone());
        if options.russh {
            // the exchange the connection used must be one of the strong ones of the policy
            let strong = kex.as_deref().is_some_and(azworkspace_core::policy::is_strong);
            println!("key exchange used: {}", kex.as_deref().unwrap_or("not known"));
            println!("{} the key exchange is post-quantum", if strong { "PASS" } else { "FAIL" });
            ok &= strong;
        }
        let how = if options.russh { " with the pure-Rust client" } else if options.key_in_memory { " with the key in memory" } else { "" };
        println!("signed in{how} and copied a file: {ok}");
        return Ok(ok);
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
    ok &= zone_comparison(&ssh, &target, options, &second)?;
    if options.skip_deliver {
        println!("the programs of the mail drive were left out (--skip-deliver)");
    } else {
        ok &= deliver(&ssh, &target, &limits, &options.work, &second.arch)?;
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| matches!(a.as_str(), "--help" | "-h" | "help")) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = parse(&args).and_then(|options| run(&options));
    // the last line of every run: a CI step that reads the log needs to find it, and its absence is a failure
    match result {
        Ok(true) => {
            println!("VMTEST-RESULT PASS");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("VMTEST-RESULT FAIL");
            ExitCode::from(1)
        }
        Err(message) => {
            eprintln!("azworkspace-vmtest: {message}");
            println!("VMTEST-RESULT ERROR");
            ExitCode::from(2)
        }
    }
}

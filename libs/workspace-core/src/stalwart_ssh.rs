//! The install engine: runs the plan of [`crate::stalwart_plan`] on a server over SSH, one visible
//! step at a time, and looks at the server afterwards.
//!
//! Every step is safe to run again, so "resume" is "run the steps that are not done". Each step
//! reports before and after ([`Event`]); the state of the install is the model's [`Install`], which
//! the caller saves after every event. The last step reads the real state of the server instead of
//! trusting what the steps said.
//!
//! No secret leaves through a problem or a log: what a failed command printed is cut to one line
//! and blanked of the administrator's secret before it becomes words.

use std::{
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::Duration,
};

use crate::{
    admin_model::{Install, StepStatus},
    checks::{worst, Check, Level},
    dns_records::DkimKey,
    limits::Limits,
    server_files::{chosen_binaries, deliver_script, deliver_script_staged, local_file, stage_path_ok, ServerBinary, STAGE_PREFIX},
    ssh::{Output, SshTransport, Target},
    stalwart_plan::{
        acme_plan, apply_script, domain_id, domains_script, health_checks, health_script, host_checks, keys_of, mailbox_plan,
        mailbox_script_for, parse_acme_providers, parse_check, parse_domains, parse_health, parse_probe, parse_secret, parse_state, probe_script, restart_script, reveal_script, script_for,
        script_for_mode, sh_quote, triple_for, undo_script, values, CheckReport, CheckState, HealthReport, HostReport, Mode, Secret, Spec, StepId, StepState, StepScript, MAIL_PORTS,
    },
    words::{redact, redact_hex_runs, Outcome, Words},
};

/// What happens to a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started,
    Done(StepState),
    Failed(Words),
}

/// What the host check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostCheck {
    pub report: HostReport,
    pub checks: Vec<Check>,
}

impl HostCheck {
    /// Nothing stops the install.
    #[must_use]
    pub fn can_install(&self) -> bool {
        worst(&self.checks) < Level::Fail
    }
}

/// What the install left: the real state of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub health: HealthReport,
    pub checks: Vec<Check>,
    /// The id of the domain on the server.
    pub domain_id: String,
    /// The keys the server signs this domain's mail with.
    pub keys: Vec<DkimKey>,
    pub version: String,
}

/// Whether a port of a server answers, asked from this computer.
pub trait Reach: Send + Sync {
    fn can_connect(&self, host: &str, port: u16) -> bool;
}

/// The real thing: a TCP connection with a time limit.
#[derive(Clone, Debug)]
pub struct TcpReach {
    pub timeout: Duration,
}

impl Default for TcpReach {
    fn default() -> TcpReach {
        TcpReach { timeout: Duration::from_secs(4) }
    }
}

impl Reach for TcpReach {
    fn can_connect(&self, host: &str, port: u16) -> bool {
        (host, port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addresses| addresses.next())
            .is_some_and(|address| TcpStream::connect_timeout(&address, self.timeout).is_ok())
    }
}

/// What a server looks like from here and from inside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Health {
    pub report: HealthReport,
    pub checks: Vec<Check>,
}

pub(crate) fn timeout(limits: &Limits, seconds: u64) -> Duration {
    Duration::from_secs(seconds.min(limits.command_seconds.max(1)))
}

/// The last line of what a command said, cut to 160 characters and blanked of `secrets`.
pub(crate) fn last_line(text: &str, secrets: &[&str]) -> String {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let cut: String = line.chars().take(160).collect();
    redact_hex_runs(&redact(&cut, secrets))
}

/// What a failed step says, in words. The scripts print `AZ-ERROR=code` for the failures they know.
fn failure(step: StepId, output: &Output, secrets: &[&str], limits: &Limits) -> Words {
    let error = values(&output.stderr, "AZ-ERROR", 120).into_iter().next_back().unwrap_or("");
    let (code, rest) = error.split_once(':').unwrap_or((error, ""));
    let rest = redact_hex_runs(&redact(rest.trim(), secrets));
    match code {
        "checksum" => Words::new("azworkspace-install-checksum").arg("file", rest),
        "download" => Words::new("azworkspace-install-download").arg("file", rest),
        "other-release" => Words::new("azworkspace-install-other-release").arg("version", rest),
        "program-newer" => Words::new("azworkspace-install-program-newer").arg("version", rest),
        "not-checked" => Words::new("azworkspace-install-not-checked").arg("version", rest),
        "missing-tools" => Words::new("azworkspace-install-tools-missing").arg("tools", rest),
        "recovery-mode-not-up" => Words::new("azworkspace-install-recovery"),
        "archive" => Words::new("azworkspace-install-archive"),
        _ => {
            let (detail, _) = crate::limits::cap_text(&last_line(&output.stderr, secrets), limits.name_chars * 2, "azworkspace-limit-name");
            let step_words = step.name();
            Words::new("azworkspace-install-failed").arg("step", step_words).arg("code", output.code).arg("detail", detail)
        }
    }
}

/// Runs one script and returns what it printed; a nonzero exit is a failure in words.
pub(crate) fn run_step(
    ssh: &dyn SshTransport,
    target: &Target,
    step: StepId,
    script: &str,
    seconds: u64,
    secrets: &[&str],
    limits: &Limits,
) -> Outcome<Output> {
    let output = ssh.run(target, script, timeout(limits, seconds))?;
    if output.code == 0 {
        Ok(output)
    } else {
        Err(failure(step, &output, secrets, limits))
    }
}

/// Signs in, looks at the server and says whether the install can go on. Nothing is changed.
///
/// # Errors
///
/// The connection fails (the words of [`crate::ssh`]).
pub fn check_host(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<HostCheck> {
    let probe = probe_script();
    let output = ssh.run(target, &probe, timeout(limits, 120))?;
    // its shell knows no `sh`
    if output.code != 0 && output.stderr.contains("is not recognized as") {
        return Err(Words::new("azworkspace-check-not-linux").arg("system", "Windows"));
    }
    if output.code != 0 {
        return Err(Words::new("azworkspace-install-failed").arg("step", StepId::HostCheck.name()).arg("code", output.code).arg("detail", last_line(&output.stderr, &[])));
    }
    let report = parse_probe(&output.stdout, limits);
    let checks = host_checks(&report);
    Ok(HostCheck { report, checks })
}

/// Runs the steps of the install that are not done: download, service, configure, firewall,
/// verify. `host` is what [`check_host`] found; a server with a blocker is refused before any step
/// runs. `install` records every step, and `on_event` is told before and after each one (the
/// caller saves the model there).
///
/// # Errors
///
/// The host cannot take the install (`azworkspace-install-blocked`), a step fails (its words; the
/// step is `Failed` in `install` and the later ones stay `Pending`), or the server is not as it
/// should be after the steps (`azworkspace-install-not-running`, `azworkspace-install-no-keys`).
pub fn install(
    ssh: &dyn SshTransport,
    target: &Target,
    spec: &Spec,
    host: &HostCheck,
    install: &mut Install,
    limits: &Limits,
    on_event: &mut dyn FnMut(StepId, &Event),
) -> Outcome<Installed> {
    if let Some(blocker) = host.checks.iter().find(|c| c.level == Level::Fail) {
        return Err(Words::new("azworkspace-install-blocked").arg("why", &blocker.id));
    }
    let triple = triple_for(&host.report.arch)?;
    install.release = spec.release.clone();
    install.set(StepId::Connect, StepStatus::Done(StepState::Unchanged));
    install.set(StepId::HostCheck, StepStatus::Done(StepState::Unchanged));
    let mut installed: Option<Installed> = None;
    for step in [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall, StepId::Verify] {
        // a step that is done is not run again; the last one always looks at the real server
        if step != StepId::Verify && matches!(install.status(step), StepStatus::Done(_)) {
            continue;
        }
        install.set(step, StepStatus::Running);
        on_event(step, &Event::Started);
        let result = run_install_step(ssh, target, spec, step, triple, limits);
        match result {
            Ok((state, found)) => {
                install.set(step, StepStatus::Done(state));
                on_event(step, &Event::Done(state));
                if found.is_some() {
                    installed = found;
                }
            }
            Err(words) => {
                install.set(step, StepStatus::Failed(words.clone()));
                on_event(step, &Event::Failed(words.clone()));
                return Err(words);
            }
        }
    }
    let installed = installed.ok_or_else(|| Words::new("azworkspace-install-not-running"))?;
    install.version = Some(installed.version.clone());
    Ok(installed)
}

fn run_install_step(
    ssh: &dyn SshTransport,
    target: &Target,
    spec: &Spec,
    step: StepId,
    triple: &str,
    limits: &Limits,
) -> Outcome<(StepState, Option<Installed>)> {
    let script = script_for(step, spec, triple)?;
    let seconds = if step == StepId::Verify { 180 } else { limits.command_seconds };
    let output = run_step(ssh, target, step, &script.script, seconds, &[], limits)?;
    if step != StepId::Verify {
        return Ok((parse_state(&output.stdout), None));
    }
    let report = parse_health(&output.stdout, limits);
    if report.service != "active" || report.ready != 200 {
        return Err(Words::new("azworkspace-install-not-running").arg("state", if report.service.is_empty() { "unknown" } else { &report.service }));
    }
    let id = domain_id(&report, &spec.domain).ok_or_else(|| Words::new("azworkspace-install-no-keys"))?.to_string();
    let keys = keys_of(&report, &id);
    if keys.is_empty() {
        return Err(Words::new("azworkspace-install-no-keys"));
    }
    let checks = health_checks(&report);
    let version = report.version.clone();
    Ok((StepState::Changed, Some(Installed { health: report, checks, domain_id: id, keys, version })))
}

/// The steps a look is asked of: the ones that change the server. The three that only read
/// (connect, host check, verify) are always "unchanged".
pub const LOOKED_AT: [StepId; 4] = [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall];

/// Looks at one step of the install on the real server. Nothing is changed: the script is the
/// step's own in check mode.
///
/// # Errors
///
/// The connection fails, the script fails (its words), or the server prints no state
/// (`azworkspace-check-no-answer`: a look that failed is never "unchanged").
pub fn check_step(ssh: &dyn SshTransport, target: &Target, spec: &Spec, step: StepId, triple: &str, limits: &Limits) -> Outcome<CheckReport> {
    let script = script_for_mode(step, spec, triple, Mode::Check)?;
    let output = run_step(ssh, target, step, &script.script, 120, &[], limits)?;
    let report = parse_check(&output.stdout, limits);
    if report.state.is_none() {
        return Err(Words::new("azworkspace-check-no-answer").arg("step", step.name()));
    }
    Ok(report)
}

/// Looks at every step in [`LOOKED_AT`], in order. One step that cannot be looked at does not hide
/// the others: each answer is its own outcome.
pub fn check_install(ssh: &dyn SshTransport, target: &Target, spec: &Spec, triple: &str, limits: &Limits) -> Vec<(StepId, Outcome<CheckReport>)> {
    LOOKED_AT.iter().map(|&step| (step, check_step(ssh, target, spec, step, triple, limits))).collect()
}

/// Does one step (the "Apply this step" and "Put it back" of the set-up page) and says what it
/// did. The step is safe to run again.
///
/// # Errors
///
/// The connection fails or the step fails (its words).
pub fn apply_step(ssh: &dyn SshTransport, target: &Target, spec: &Spec, step: StepId, triple: &str, limits: &Limits) -> Outcome<StepState> {
    let script = script_for_mode(step, spec, triple, Mode::Apply)?;
    let seconds = if step == StepId::Verify { 180 } else { limits.command_seconds };
    let output = run_step(ssh, target, step, &script.script, seconds, &[], limits)?;
    Ok(parse_state(&output.stdout))
}

/// Looks with the script of a step that has no script of the Stalwart plan (`Drive`, `SyncRule`,
/// or `Deliver` without files): the script was built in check mode. Nothing is changed.
///
/// # Errors
///
/// The connection fails, the script fails (its words), or the server prints no state
/// (`azworkspace-check-no-answer`).
pub fn check_script(ssh: &dyn SshTransport, target: &Target, script: &StepScript, limits: &Limits) -> Outcome<CheckReport> {
    let output = run_step(ssh, target, script.id, &script.script, 120, &[], limits)?;
    let report = parse_check(&output.stdout, limits);
    if report.state.is_none() {
        return Err(Words::new("azworkspace-check-no-answer").arg("step", script.id.name()));
    }
    Ok(report)
}

/// Does the step of `script` (built in apply mode) and says what it did.
///
/// # Errors
///
/// The connection fails or the step fails (its words).
pub fn apply_script_step(ssh: &dyn SshTransport, target: &Target, script: &StepScript, limits: &Limits) -> Outcome<StepState> {
    let output = run_step(ssh, target, script.id, &script.script, limits.command_seconds, &[], limits)?;
    Ok(parse_state(&output.stdout))
}

/// Looks at the `Deliver` step: are the users and the folders there, is the program there with
/// the pinned hash, and do the two units say what the program prints for each side. A look needs no file, so a list with local files is looked at
/// without copying anything.
///
/// # Errors
///
/// A binary of the list is not valid, or as [`check_script`].
pub fn check_deliver(ssh: &dyn SshTransport, target: &Target, binaries: &[ServerBinary], triple: &str, limits: &Limits) -> Outcome<CheckReport> {
    check_script(ssh, target, &deliver_script(binaries, triple, Mode::Check)?, limits)
}

/// Does the `Deliver` step. An entry with a `local_path` is the local path mode: the file is read
/// here and compared with the size and the hash of the entry (a file that differs is refused and
/// nothing is sent), copied to a new folder on the server (`/tmp/azlin-stage.<random>`, mode
/// 0700), and installed from there after the server compares the hash again. The folder is
/// removed at the end, also when the step fails. Entries with an address only are downloaded by
/// the server, as before.
///
/// `list_dir` is the folder of the list: a relative `local_path` is read from it.
///
/// # Errors
///
/// A binary of the list is not valid or its file differs (`azworkspace-deliver-binary-bad`), the
/// transport cannot copy, the connection fails, or the step fails (its words).
pub fn apply_deliver(ssh: &dyn SshTransport, target: &Target, binaries: &[ServerBinary], triple: &str, list_dir: &Path, limits: &Limits) -> Outcome<StepState> {
    let chosen = chosen_binaries(binaries, triple)?;
    // everything that can be refused is refused before the first byte is sent
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for binary in &chosen {
        binary.check()?;
        if binary.local_path.is_some() {
            files.push((binary.name.clone(), local_file(binary, list_dir)?));
        }
    }
    if files.is_empty() {
        return apply_script_step(ssh, target, &deliver_script(binaries, triple, Mode::Apply)?, limits);
    }
    let make = ssh.run(target, &format!("d=$(mktemp -d {STAGE_PREFIX}XXXXXXXX) || exit 1\nchmod 0700 \"$d\"\necho \"AZ-STAGE=$d\"\n"), timeout(limits, 60))?;
    let dir = values(&make.stdout, "AZ-STAGE", 200).first().map(|d| d.trim().to_string()).filter(|d| make.code == 0 && stage_path_ok(d));
    let Some(dir) = dir else {
        return Err(Words::new("azworkspace-deliver-stage-failed").arg("host", &target.host));
    };
    let result = run_staged(ssh, target, binaries, triple, &files, &dir, limits);
    // the folder goes whether the step worked or not; a cleanup that fails does not hide the result
    let _ = ssh.run(target, &format!("rm -rf -- {}\n", sh_quote(&dir)), timeout(limits, 60));
    result
}

/// Copies the files into the stage folder and runs the step that installs them.
fn run_staged(ssh: &dyn SshTransport, target: &Target, binaries: &[ServerBinary], triple: &str, files: &[(String, std::path::PathBuf)], dir: &str, limits: &Limits) -> Outcome<StepState> {
    let mut staged = Vec::new();
    for (name, local) in files {
        let remote = format!("{dir}/{name}");
        ssh.copy_file(target, local, &remote, timeout(limits, limits.command_seconds))?;
        staged.push((name.clone(), remote));
    }
    apply_script_step(ssh, target, &deliver_script_staged(binaries, triple, Mode::Apply, &staged)?, limits)
}

/// What a resumed install found and did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resumed {
    /// The real state of the server after the steps.
    pub installed: Installed,
    /// The steps that are done but differ from what this version would write, left as they are
    /// (the app never fixes a difference without a press).
    pub drift: Vec<(StepId, CheckReport)>,
}

/// What a resumed install needs: the connection, the wanted state and the choice about drift.
pub struct Resume<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    pub spec: &'a Spec,
    /// What [`check_host`] found.
    pub host: &'a HostCheck,
    /// Do a step that has drift ("Put it back"). Off: such a step is left and returned.
    pub put_back: bool,
    pub limits: &'a Limits,
}

impl Resume<'_> {
    /// Resumes the install by asking the SERVER, not the saved progress: every step is looked at
    /// first and done only when it is `needed`. A step that is `unchanged` is not touched. A step
    /// with `drift` is done only when `put_back` says so; otherwise it stays as it is, stays
    /// `Pending` in `install`, and is returned in [`Resumed::drift`]. A difference the user kept
    /// (`Install::accept_drift`) is not drift. Run twice, the second run does nothing.
    ///
    /// # Errors
    ///
    /// As [`install`], and `azworkspace-check-no-answer` for a step whose look printed no state.
    pub fn run(&self, install: &mut Install, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<Resumed> {
        let Resume { ssh, target, spec, host, limits, .. } = *self;
        if let Some(blocker) = host.checks.iter().find(|c| c.level == Level::Fail) {
            return Err(Words::new("azworkspace-install-blocked").arg("why", &blocker.id));
        }
        let triple = triple_for(&host.report.arch)?;
        install.release = spec.release.clone();
        install.set(StepId::Connect, StepStatus::Done(StepState::Unchanged));
        install.set(StepId::HostCheck, StepStatus::Done(StepState::Unchanged));
        let mut drift = Vec::new();
        for step in LOOKED_AT {
            install.set(step, StepStatus::Running);
            on_event(step, &Event::Started);
            let outcome = self.look_and_do(step, triple, install.accepted_for(step));
            match outcome {
                Ok(Step::Done(state)) => {
                    install.set(step, StepStatus::Done(state));
                    on_event(step, &Event::Done(state));
                }
                Ok(Step::Differs(report)) => {
                    install.set(step, StepStatus::Pending);
                    drift.push((step, report));
                }
                Err(words) => {
                    install.set(step, StepStatus::Failed(words.clone()));
                    on_event(step, &Event::Failed(words.clone()));
                    return Err(words);
                }
            }
        }
        install.set(StepId::Verify, StepStatus::Running);
        on_event(StepId::Verify, &Event::Started);
        match run_install_step(ssh, target, spec, StepId::Verify, triple, limits) {
            Ok((state, Some(installed))) => {
                install.set(StepId::Verify, StepStatus::Done(state));
                on_event(StepId::Verify, &Event::Done(state));
                install.version = Some(installed.version.clone());
                Ok(Resumed { installed, drift })
            }
            Ok((_, None)) => Err(Words::new("azworkspace-install-not-running")),
            Err(words) => {
                install.set(StepId::Verify, StepStatus::Failed(words.clone()));
                on_event(StepId::Verify, &Event::Failed(words.clone()));
                Err(words)
            }
        }
    }
}

/// What looking at a step and doing it, when it must be done, came to.
enum Step {
    Done(StepState),
    Differs(CheckReport),
}

impl Resume<'_> {
    /// Looks at `step`; does it when it is needed (or has drift and `put_back`); leaves it when it
    /// has drift that was not kept.
    fn look_and_do(&self, step: StepId, triple: &str, kept: &[String]) -> Outcome<Step> {
        let Resume { ssh, target, spec, put_back, limits, .. } = *self;
        let report = check_step(ssh, target, spec, step, triple, limits)?;
        match report.state {
            Some(CheckState::Unchanged) => Ok(Step::Done(StepState::Unchanged)),
            Some(CheckState::Drift) if !put_back => {
                if !report.drift.is_empty() && report.drift.iter().all(|code| kept.contains(code)) {
                    Ok(Step::Done(StepState::Unchanged))
                } else {
                    Ok(Step::Differs(report))
                }
            }
            _ => apply_step(ssh, target, spec, step, triple, limits).map(Step::Done),
        }
    }
}

/// Looks at a running server: from inside (the service, its ports, the disk, the certificate) and
/// from here (whether the mail ports answer). What cannot be told from here is a warning, never
/// "down": many home networks block port 25.
///
/// # Errors
///
/// The connection fails.
pub fn health(ssh: &dyn SshTransport, target: &Target, spec: &Spec, reach: &dyn Reach, limits: &Limits) -> Outcome<Health> {
    let output = run_step(ssh, target, StepId::Verify, &health_script(spec, false), 120, &[], limits)?;
    let report = parse_health(&output.stdout, limits);
    let mut checks = health_checks(&report);
    // which key exchange the connection used, when the transport can tell: a weaker one is a warning
    // for as long as a rule allows it, so that it is never forgotten
    if let Some(kex) = &output.kex {
        let strong = crate::policy::is_strong(kex);
        let key = if strong { "azworkspace-check-kex-strong" } else { "azworkspace-check-kex-weak" };
        checks.push(Check::new("kex", if strong { Level::Ok } else { Level::Warn }, Words::new(key).arg("kex", kex)));
    }
    if report.service == "active" {
        for (port, name) in &MAIL_PORTS {
            if matches!(*port, 80) {
                continue;
            }
            let open = reach.can_connect(&target.host, *port);
            let words = if open {
                Words::new("azworkspace-check-reachable").arg("port", port).arg("name", name)
            } else {
                Words::new("azworkspace-check-unreachable").arg("port", port).arg("name", name)
            };
            checks.push(Check::new(&format!("reach-{port}"), if open { Level::Ok } else { Level::Warn }, words));
        }
    }
    Ok(Health { report, checks })
}

/// Makes the mailbox `local_part@domain` on the server (or sets its password when it is there).
///
/// With `password` the mailbox gets the one the user typed. With `None` the SERVER makes a password
/// (the app makes none) and it is returned once: show it, hand it over, keep nothing.
///
/// # Errors
///
/// The connection fails, the domain is not on the server (`azworkspace-mail-no-domain`), or the
/// server refuses (`azworkspace-mail-failed`).
pub fn create_mailbox(
    ssh: &dyn SshTransport,
    target: &Target,
    domain: &str,
    local_part: &str,
    password: Option<&Secret>,
    limits: &Limits,
) -> Outcome<Option<Secret>> {
    let secrets: Vec<&str> = password.map(Secret::expose).into_iter().collect();
    let listing = run_step(ssh, target, StepId::Configure, &domains_script(), 120, &secrets, limits)?;
    let domains = parse_domains(&listing.stdout, limits);
    let id = domains
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(domain))
        .map(|(id, _)| id.as_str())
        .ok_or_else(|| Words::new("azworkspace-mail-no-domain").arg("domain", domain))?;
    let plan = mailbox_plan(local_part, id, password);
    let script = mailbox_script_for(&plan, &format!("{local_part}@{domain}"), password).ok_or_else(|| Words::new("azworkspace-install-script-unsafe"))?;
    let output = ssh.run(target, &script, timeout(limits, 120))?;
    if output.code != 0 {
        return Err(Words::new("azworkspace-mail-failed").arg("address", format!("{local_part}@{domain}")).arg("detail", last_line(&output.stderr, &secrets)));
    }
    Ok(if password.is_some() { None } else { parse_secret(&output.stdout, limits) })
}

/// Reads the administrator's secret from the server, for the user who asks to see it. It is shown
/// and not kept: the app never stores it and never writes it to a log.
///
/// # Errors
///
/// The connection fails, or the server has no such file (`azworkspace-secret-missing`).
pub fn reveal_admin_secret(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<Secret> {
    let output = run_step(ssh, target, StepId::Verify, &reveal_script(), 60, &[], limits)?;
    parse_secret(&output.stdout, limits).ok_or_else(|| Words::new("azworkspace-secret-missing"))
}

/// Tells the server to ask for the domain's certificate by itself. Call it when the domain's names
/// point at the server: the authority checks that.
///
/// # Errors
///
/// The connection fails, or the server refuses the plan (`azworkspace-install-failed`).
pub fn enable_certificate(ssh: &dyn SshTransport, target: &Target, spec: &Spec, contact: &str, limits: &Limits) -> Outcome<StepState> {
    let listing = run_step(ssh, target, StepId::Configure, &domains_script(), 120, &[], limits)?;
    let existing = parse_acme_providers(&listing.stdout, limits).into_iter().find(|(_, directory)| *directory == spec.acme_directory).map(|(id, _)| id);
    let plan = acme_plan(spec, existing.as_deref(), contact);
    let script = apply_script(&plan).ok_or_else(|| Words::new("azworkspace-install-script-unsafe"))?;
    let output = run_step(ssh, target, StepId::Configure, &script, 180, &[], limits)?;
    Ok(parse_state(&output.stdout))
}

/// Starts the service again.
///
/// # Errors
///
/// The connection fails or the service does not start.
pub fn restart(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    run_step(ssh, target, StepId::Verify, &restart_script(), 120, &[], limits).map(|_| ())
}

/// Opens the mail ports in the server's firewall, when it has one that is on.
///
/// # Errors
///
/// The connection fails or the firewall refuses.
pub fn open_ports(ssh: &dyn SshTransport, target: &Target, spec: &Spec, limits: &Limits) -> Outcome<StepState> {
    let script = script_for(StepId::Firewall, spec, "")?;
    let output = run_step(ssh, target, StepId::Firewall, &script.script, 120, &[], limits)?;
    Ok(parse_state(&output.stdout))
}

/// Stops the service and takes its unit away. The mail and the data stay on the server.
///
/// # Errors
///
/// The connection fails.
pub fn undo(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    run_step(ssh, target, StepId::Service, &undo_script(), 120, &[], limits).map(|_| ())
}

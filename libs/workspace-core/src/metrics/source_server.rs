//! A server over SSH: CPU, load, memory, swap, disks, inodes, network, uptime, the need to restart,
//! failed units, the state of the services, the errors of the journal, and how long the server
//! took to answer.
//!
//! The look is the script of `azlin_metrics::host`, the same one `azdrive monitor sample` runs on the
//! server once a minute, so a number from the app and a number from the server's own history are the
//! same number. The script changes nothing and needs no privilege.
//!
//! The history of the time the app was closed is read with [`backfill`]: it asks the server for
//! what the timer wrote (`azdrive monitor dump`). A server without the timer has no such history,
//! and the page says so ([`sampler_gap`]).

use std::{sync::Arc, time::{Duration, Instant}};

use azlin_metrics::{
    dump::{ingest, Ingest},
    host::{self, Options},
    Kind, Store, Time, AHEAD_MAX,
};

use crate::{
    metrics::source::{with_label, Collected, Context, Gap, Part, Source},
    ssh::{SshTransport, Target},
    words::{Outcome, Words},
};

/// How long a look at a server may take.
pub const LOOK_TIMEOUT: Duration = Duration::from_secs(40);

/// The program on the server, and the user the history timer runs as.
pub static PROGRAM: &str = "/usr/local/bin/azdrive";
pub static MONITOR_USER: &str = "azlin-monitor";

/// The services the look reads on a mail server.
pub static MAIL_UNITS: [&str; 3] = ["stalwart.service", "azlin-deliver.service", "azlin-sync.service"];

/// A server the app looks at over SSH.
#[derive(Clone)]
pub struct ServerSource {
    /// The id of the server in the workspace (the label `server`).
    pub id: String,
    pub ssh: Arc<dyn SshTransport>,
    pub target: Target,
    /// The services whose state is read.
    pub units: Vec<String>,
    /// The server is a mail server: its mail ports are read from inside.
    pub mail: bool,
}

impl ServerSource {
    /// A source for a server. A mail server reads the three services of the mail to the drive.
    #[must_use]
    pub fn new(id: &str, ssh: Arc<dyn SshTransport>, target: Target, mail: bool) -> ServerSource {
        let units = if mail { MAIL_UNITS.iter().map(|u| (*u).to_string()).collect() } else { Vec::new() };
        ServerSource { id: id.to_string(), ssh, target, units, mail }
    }
}

impl Source for ServerSource {
    fn id(&self) -> String {
        format!("server:{}", self.id)
    }

    fn part(&self) -> Part {
        Part::Servers
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        let units: Vec<&str> = self.units.iter().map(String::as_str).collect();
        let started = Instant::now();
        let answer = self.ssh.run(&self.target, &host::script(&units), LOOK_TIMEOUT);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match answer {
            // the key could not be read here: that says nothing of the server
            Err(why) if matches!(why.key.as_str(), "azworkspace-key-store-missing" | "azworkspace-key-store-failed") => out.gaps.push(Gap::not_available(Part::Servers, &self.id(), "all", why)),
            Err(why) => {
                out.put(&ctx.limits, "server.reach.down", &[("server", &self.id)], Kind::State, 2.0);
                out.gaps.push(Gap::unreachable(Part::Servers, &self.id(), "all", why));
            }
            Ok(output) => {
                let samples = host::parse(&output.stdout, &Options { mail: self.mail }, &ctx.limits);
                if samples.is_empty() {
                    // the command ran, and said nothing we can read: look at it, but it is not "down"
                    out.put(&ctx.limits, "server.reach.down", &[("server", &self.id)], Kind::State, 1.0);
                    out.gaps.push(Gap::not_available(Part::Servers, &self.id(), "all", Words::new("azworkspace-gap-script-unreadable").arg("code", output.code)));
                } else {
                    out.samples.extend(with_label(samples, "server", &self.id, &ctx.limits));
                    out.put(&ctx.limits, "server.reach.down", &[("server", &self.id)], Kind::State, 0.0);
                    out.put(&ctx.limits, "server.reach.ms", &[("server", &self.id)], Kind::Gauge, ms);
                }
            }
        }
        out
    }
}

fn sudo_prelude() -> &'static str {
    "set -u\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n"
}

/// The two things a read needs: the program, and the user of the timer.
fn guard() -> String {
    format!("if [ ! -x {PROGRAM} ]; then echo AZ-SAMPLER=missing; exit 0; fi\nif ! id {MONITOR_USER} >/dev/null 2>&1; then echo AZ-SAMPLER=none; exit 0; fi\n")
}

/// The script that reads what the timer wrote since `since` (seconds since 1970).
#[must_use]
pub fn dump_script(since: Time) -> String {
    format!("{}{}$SUDO runuser -u {MONITOR_USER} -- {PROGRAM} monitor dump --since {since} 2>/dev/null || echo AZ-SAMPLER=old\n", sudo_prelude(), guard())
}

/// The script that says whether the timer is alive (`azdrive monitor check`).
#[must_use]
pub fn check_script() -> String {
    format!("{}{}$SUDO runuser -u {MONITOR_USER} -- {PROGRAM} monitor check 2>/dev/null || true\n", sudo_prelude(), guard())
}

/// The script that puts the timer on a server: the user, the folder, the two unit files (printed by
/// the program itself, so the text is never copied into the app), and `enable --now`. It can run
/// again: what is there is left.
#[must_use]
pub fn install_script() -> String {
    format!(
        "set -eu\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n\
         if [ ! -x {PROGRAM} ]; then echo 'AZ-ERROR=program-missing' >&2; exit 20; fi\n\
         if ! {PROGRAM} monitor print-unit >/dev/null 2>&1; then echo 'AZ-ERROR=program-old' >&2; exit 21; fi\n\
         getent group azlin >/dev/null 2>&1 || $SUDO groupadd --system azlin\n\
         id {MONITOR_USER} >/dev/null 2>&1 || $SUDO useradd --system --no-create-home --shell /usr/sbin/nologin --groups azlin {MONITOR_USER}\n\
         if getent group systemd-journal >/dev/null 2>&1; then $SUDO usermod -aG systemd-journal {MONITOR_USER}; fi\n\
         $SUDO install -d -m 0755 -o root -g root /var/lib/azlin\n\
         $SUDO install -d -m 0750 -o {MONITOR_USER} -g {MONITOR_USER} /var/lib/azlin/monitor\n\
         {PROGRAM} monitor print-unit | $SUDO tee /etc/systemd/system/azlin-monitor.service >/dev/null\n\
         {PROGRAM} monitor print-timer | $SUDO tee /etc/systemd/system/azlin-monitor.timer >/dev/null\n\
         $SUDO systemctl daemon-reload\n\
         $SUDO systemctl enable --now azlin-monitor.timer\n\
         echo 'AZ-STATE=changed'\n"
    )
}

/// What the timer on a server is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampler {
    /// The program is not on the server.
    Missing,
    /// The program is there but is too old to know `monitor`.
    Old,
    /// The timer has written nothing yet.
    None,
    /// The newest look is older than ten minutes: the timer stopped.
    Stale,
    /// The times of the timer are later than our own clock, and none is recent.
    ClockAhead,
    /// Alive.
    Ok,
}

/// Reads the answer of [`check_script`].
#[must_use]
pub fn parse_check(stdout: &str) -> Sampler {
    if stdout.contains("AZ-SAMPLER=missing") {
        return Sampler::Missing;
    }
    if stdout.contains("AZ-SAMPLER=none") {
        return Sampler::None;
    }
    if stdout.contains("AZ-SAMPLER=old") || stdout.trim().is_empty() {
        return Sampler::Old;
    }
    for line in stdout.lines() {
        match line.trim() {
            "STATE=ok" => return Sampler::Ok,
            "STATE=stale" => return Sampler::Stale,
            "STATE=none" => return Sampler::None,
            _ => {}
        }
    }
    Sampler::Old
}

/// The gap a server without a live timer leaves: its history exists only while the app runs.
#[must_use]
pub fn sampler_gap(server: &str, state: Sampler) -> Option<Gap> {
    let key = match state {
        Sampler::Ok => return None,
        Sampler::Missing => "azworkspace-gap-sampler-missing",
        Sampler::Old => "azworkspace-gap-sampler-old",
        Sampler::None => "azworkspace-gap-sampler-none",
        Sampler::Stale => "azworkspace-gap-sampler-stale",
        Sampler::ClockAhead => "azworkspace-gap-sampler-clock",
    };
    Some(Gap::not_available(Part::Servers, &format!("server:{server}"), "history", Words::new(key)))
}

/// How long the install of the timer may take.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(90);

/// Asks the server whether its timer is alive. The server judges that by its own clock. When it says that its newest look is later than `now`,
/// our own clock, the answer is [`Sampler::ClockAhead`].
///
/// # Errors
///
/// The server could not be reached.
pub fn check(ssh: &dyn SshTransport, target: &Target, now: Time) -> Outcome<Sampler> {
    let output = ssh.run(target, &check_script(), LOOK_TIMEOUT)?;
    let newest = output.stdout.lines().find_map(|line| line.trim().strip_prefix("NEWEST=")?.parse::<Time>().ok());
    Ok(match newest {
        Some(newest) if newest > now.saturating_add(AHEAD_MAX) => Sampler::ClockAhead,
        Some(_) | None => parse_check(&output.stdout),
    })
}

/// Puts the history timer on the server ([`install_script`]).
///
/// # Errors
///
/// The server could not be reached, or it said why the timer could not be put there: the program is
/// not on it, or it is too old to know `monitor`.
pub fn install(ssh: &dyn SshTransport, target: &Target) -> Outcome<()> {
    let output = ssh.run(target, &install_script(), INSTALL_TIMEOUT)?;
    match output.code {
        0 => Ok(()),
        20 => Err(Words::new("azworkspace-monitor-install-no-program")),
        21 => Err(Words::new("azworkspace-monitor-install-old-program")),
        code => Err(Words::new("azworkspace-monitor-install-failed").arg("code", code)),
    }
}

/// What a backfill did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backfill {
    /// Lines read in all, across the pages.
    pub lines: usize,
    pub skipped: usize,
    /// Of the skipped lines, those with a time later than our own clock.
    pub ahead: usize,
    /// The newest time that was read (0 when nothing was).
    pub newest: Time,
    /// The server has no timer (or an old program): there was nothing to read.
    pub sampler: Option<Sampler>,
}

/// The most pages a backfill reads in one go (a page is [`Limits::dump_lines`] lines).
pub const BACKFILL_PAGES: usize = 8;

/// What the timer on a server said, as the text of its pages, not yet put anywhere. A worker reads
/// it (it waits on the network); the thread that owns the history puts it in with [`absorb`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    /// The pages, oldest first. Each is the text of one `azdrive monitor dump`.
    pub pages: Vec<String>,
    /// Set when the server has no readable timer: the pages are then empty.
    pub sampler: Option<Sampler>,
}

/// Asks the server for what its timer wrote since `since` (seconds since 1970). A long history
/// comes in pages: each page starts at the newest time of the one before. `now` is our own clock.
///
/// # Errors
///
/// The server could not be reached.
pub fn fetch(ssh: &dyn SshTransport, target: &Target, server: &str, since: Time, now: Time) -> Outcome<Fetched> {
    let mut fetched = Fetched::default();
    let mut from = since;
    // the pages are read once to find where the next one starts; the text is kept for `absorb`
    let mut scratch = Store::standard();
    for _ in 0..BACKFILL_PAGES {
        let output = ssh.run(target, &dump_script(from), LOOK_TIMEOUT)?;
        if !output.stdout.contains("AZ-MONITOR=1") {
            fetched.sampler = Some(parse_check(&output.stdout));
            return Ok(fetched);
        }
        let got: Ingest = ingest(&mut scratch, &output.stdout, &[("server", server)], now);
        fetched.pages.push(output.stdout);
        if !got.truncated || got.newest <= from {
            break;
        }
        from = got.newest;
    }
    Ok(fetched)
}

/// Puts what [`fetch`] found into `store`, every series with the label `server`. `now` is our own clock: a line with a later time is left out.
pub fn absorb(store: &mut Store, server: &str, fetched: &Fetched, now: Time) -> Backfill {
    let mut report = Backfill { sampler: fetched.sampler, ..Backfill::default() };
    for page in &fetched.pages {
        let got: Ingest = ingest(store, page, &[("server", server)], now);
        report.lines += got.points + got.buckets;
        report.skipped += got.skipped;
        report.ahead += got.ahead;
        report.newest = report.newest.max(got.newest);
    }
    report
}

/// Reads what the timer on the server wrote since `since` into `store`: [`fetch`], then [`absorb`].
///
/// # Errors
///
/// The server could not be reached.
pub fn backfill(ssh: &dyn SshTransport, target: &Target, server: &str, store: &mut Store, since: Time, now: Time) -> Outcome<Backfill> {
    let fetched = fetch(ssh, target, server, since, now)?;
    Ok(absorb(store, server, &fetched, now))
}

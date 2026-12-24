//! What the window says about the state of the workspace: the one list of lines to look at (every
//! section shows its lines of the same list, the Overview shows all of them), the tiles of the
//! Overview, the state of the mail setup. Plain functions of the saved workspace: nothing here
//! asks a server or DNS, so every answer is the last one found.

use azworkspace_core::{
    admin_model::{Domain, Mailbox, Server, ServerRole, StepStatus, Workspace},
    checks::{Fix, Level},
    dns_records::{Need, State},
    words::Words,
};

use crate::ws_nav::{Section, SECTION_COUNT};

/// Where a line belongs: the page its button opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Server(String),
    Domain(String),
    Mail,
    Updates,
    /// A page of the Pages section.
    Page(String),
    /// An alert that has no page of its own: the Alerts tab of the Overview.
    Alerts,
    /// The Versions tab of the servers: an update of the mail server.
    Versions,
    /// The mesh of the runners: a machine that wants to join, a runner that does not answer.
    Runners,
    /// The Servers view of the updates.
    Fleet,
    /// Access of a person that is still open somewhere.
    People,
    /// A network of the pages whose servers do not know its last change.
    Network(String),
    /// The backup of the workspace and its keys: the sheet of the recovery code.
    Backup,
    /// The recovery code of the account that is signed in.
    Recovery(CodeNeed),
}

/// Why a recovery code has to be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeNeed {
    /// There is none yet.
    Missing,
    /// The file that belongs to it is damaged, of another account, or older than the code.
    Dead,
}

impl CodeNeed {
    /// The key of what is wrong.
    pub(crate) const fn words(self) -> &'static str {
        match self {
            CodeNeed::Missing => "azworkspace-recovery-needed",
            CodeNeed::Dead => "azworkspace-recovery-dead",
        }
    }

    /// The key of the button that settles it.
    pub(crate) const fn button(self) -> &'static str {
        match self {
            CodeNeed::Missing => "azworkspace-recovery-make",
            CodeNeed::Dead => "azworkspace-recovery-new",
        }
    }
}

impl Place {
    /// The section the line is shown in besides the Overview.
    pub(crate) fn section(&self) -> Section {
        match self {
            Place::Server(_) | Place::Versions => Section::Servers,
            Place::Domain(_) => Section::Domains,
            Place::Mail => Section::Mail,
            Place::Updates => Section::Updates,
            Place::Page(_) | Place::Network(_) => Section::Pages,
            Place::Alerts | Place::Backup => Section::Overview,
            Place::People => Section::People,
            Place::Runners => Section::Runners,
            Place::Fleet => Section::Updates,
            Place::Recovery(_) => Section::Settings,
        }
    }

    /// Whether it is about the mail: the servers, the names and the mail itself.
    pub(crate) fn is_of_mail(&self) -> bool {
        match self {
            Place::Server(_) | Place::Versions | Place::Domain(_) | Place::Mail => true,
            Place::Updates | Place::Page(_) | Place::Network(_) | Place::Alerts | Place::Runners | Place::Fleet | Place::People | Place::Backup | Place::Recovery(_) => false,
        }
    }
}

/// One thing to look at: a check with its level, in plain words, with at most one fix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    /// A stable name (`server:srv-1:certificate`).
    pub(crate) id: String,
    pub(crate) level: Level,
    /// What the line is about, in front of its words: a server's or a domain's name.
    pub(crate) source: String,
    pub(crate) words: Words,
    pub(crate) fix: Option<Fix>,
    pub(crate) place: Place,
}

impl Line {
    /// The key of the words on the button of this line: what its repair does, else what the button opens.
    pub(crate) fn button(&self) -> &'static str {
        if self.kind() == Kind::Begun && self.fix == Some(Fix::InstallAgain) {
            return "azworkspace-line-install-continue";
        }
        self.fix.and_then(fix_label).unwrap_or(match &self.place {
            Place::Server(_) => "azworkspace-open-server",
            Place::Domain(_) => "azworkspace-open-domain",
            Place::Mail => "azworkspace-open-mail",
            Place::Updates | Place::Fleet => "azworkspace-open-updates",
            Place::Page(_) => "azworkspace-open-website",
            Place::Alerts => "azworkspace-open-alerts",
            Place::Versions => "azworkspace-open-versions",
            Place::Runners => "azworkspace-open-runners",
            Place::People => "azworkspace-open-people",
            Place::Network(_) => "azworkspace-open-network",
            Place::Backup => "azworkspace-copy-save",
            Place::Recovery(need) => need.button(),
        })
    }

    /// What comes first: the worst, and a fault before something that was only begun.
    pub(crate) fn rank(&self) -> (Level, bool) {
        (self.level, self.kind() == Kind::Fault)
    }

    /// Whether something is wrong, or only not finished.
    pub(crate) fn kind(&self) -> Kind {
        let is_begun = matches!(self.place, Place::Updates | Place::Fleet | Place::Backup | Place::Recovery(CodeNeed::Missing))
            || self.id.starts_with("person:")
            || ["not-looked", "install", "server", "waiting"].iter().any(|end| self.id.rsplit(':').next() == Some(*end));
        match self.level {
            Level::Ok => Kind::Fine,
            Level::Warn if is_begun => Kind::Begun,
            Level::Warn | Level::Fail => Kind::Fault,
        }
    }
}

/// What a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Fine,
    /// A step of the setup that was not made or not finished: open, and no fault. It has no warning colour and marks no section.
    Begun,
    Fault,
}

/// The key of the words on a fix's button; none for a fix only the server's company can make.
pub(crate) fn fix_label(fix: Fix) -> Option<&'static str> {
    match fix {
        Fix::RestartService => Some("azworkspace-fix-restart"),
        Fix::OpenPorts => Some("azworkspace-fix-open-ports"),
        Fix::AddDnsRecords => Some("azworkspace-fix-add-lines"),
        Fix::GetCertificate => Some("azworkspace-fix-certificate"),
        Fix::InstallAgain => Some("azworkspace-fix-install-again"),
        Fix::AddKey => Some("azworkspace-first-login-button"),
        Fix::SendAgain => Some("azworkspace-try-again"),
        Fix::SaveBackup => Some("azworkspace-copy-save"),
        Fix::AtTheHost => None,
    }
}

/// Whether nobody looked at `server` yet: nothing is known of it, so nothing is fine.
pub(crate) fn never_looked(server: &Server) -> bool {
    server.checked_at == 0 && server.checks.is_empty()
}

/// The oldest of the last looks at the servers and the names: what the Overview says is as old as that. `None`: nobody looked at anything.
pub(crate) fn oldest_look(workspace: &Workspace) -> Option<u64> {
    let servers = workspace.servers.iter().map(|server| server.checked_at);
    let domains = workspace.domains.iter().map(|domain| domain.checked_at);
    servers.chain(domains).filter(|at| *at > 0).min()
}

fn server_lines(server: &Server, out: &mut Vec<Line>) {
    let place = Place::Server(server.id.clone());
    let mail = server.roles.contains(&ServerRole::Mail);
    if (!mail || server.install.finished()) && never_looked(server) {
        out.push(Line {
            id: format!("server:{}:not-looked", server.id),
            level: Level::Warn,
            source: server.name.clone(),
            words: Words::new("azworkspace-server-not-looked"),
            fix: None,
            place: place.clone(),
        });
    }
    if mail && !server.install.finished() {
        let failed = server.install.steps.iter().find_map(|(_, status)| match status {
            StepStatus::Failed(words) => Some(words.clone()),
            _ => None,
        });
        let (level, words) = match failed {
            Some(words) => (Level::Fail, words),
            None => (Level::Warn, Words::new("azworkspace-line-install-open")),
        };
        out.push(Line {
            id: format!("server:{}:install", server.id),
            level,
            source: server.name.clone(),
            words,
            fix: Some(Fix::InstallAgain),
            place: place.clone(),
        });
    }
    for check in &server.checks {
        if check.level == Level::Ok {
            continue;
        }
        out.push(Line {
            id: format!("server:{}:{}", server.id, check.id),
            level: check.level,
            source: server.name.clone(),
            words: check.words.clone(),
            fix: check.fix,
            place: place.clone(),
        });
    }
}

fn domain_lines(domain: &Domain, out: &mut Vec<Line>) {
    let place = Place::Domain(domain.name.clone());
    if domain.mail_server.is_none() {
        out.push(Line {
            id: format!("domain:{}:server", domain.name),
            level: Level::Warn,
            source: domain.name.clone(),
            words: Words::new("azworkspace-line-no-mail-server"),
            fix: None,
            place,
        });
        return;
    }
    let required: Vec<_> = domain.records.iter().filter(|r| r.need == Need::Required && r.state != State::Found).collect();
    let broken = required.iter().filter(|r| matches!(r.state, State::Missing | State::Wrong(_))).count();
    if broken > 0 {
        out.push(Line {
            id: format!("domain:{}:required", domain.name),
            level: Level::Fail,
            source: domain.name.clone(),
            words: Words::new("azworkspace-line-dns-missing").arg("count", broken),
            fix: Some(Fix::AddDnsRecords),
            place: place.clone(),
        });
    } else if !required.is_empty() {
        out.push(Line {
            id: format!("domain:{}:waiting", domain.name),
            level: Level::Warn,
            source: domain.name.clone(),
            words: Words::new("azworkspace-line-dns-waiting").arg("count", required.len()),
            fix: Some(Fix::AddDnsRecords),
            place: place.clone(),
        });
    }
    let advised = domain
        .records
        .iter()
        .filter(|r| r.need == Need::Advised && matches!(r.state, State::Missing | State::Wrong(_)))
        .count();
    if advised > 0 {
        out.push(Line {
            id: format!("domain:{}:advised", domain.name),
            level: Level::Warn,
            source: domain.name.clone(),
            words: Words::new("azworkspace-line-dns-advised").arg("count", advised),
            fix: Some(Fix::AddDnsRecords),
            place,
        });
    }
}

/// Every line to look at, the worst first (the order inside a level is the order of the
/// workspace). `updates_ready` is how many apps have an update waiting (the manager's table).
pub(crate) fn lines(workspace: &Workspace, updates_ready: usize) -> Vec<Line> {
    let mut out = Vec::new();
    for server in &workspace.servers {
        server_lines(server, &mut out);
    }
    for domain in &workspace.domains {
        domain_lines(domain, &mut out);
    }
    for person in &workspace.people {
        let (Some(mail), Some(address)) = (&person.mail, person.address()) else { continue };
        match &mail.mailbox {
            Mailbox::Yes => {}
            Mailbox::No => out.push(Line {
                id: format!("person:{}", person.id),
                level: Level::Warn,
                source: person.name.clone(),
                words: Words::new("azworkspace-line-mailbox-open").arg("address", address),
                fix: None,
                place: Place::Mail,
            }),
            Mailbox::Failed(words) => out.push(Line {
                id: format!("person:{}", person.id),
                level: Level::Warn,
                source: person.name.clone(),
                words: words.clone(),
                fix: None,
                place: Place::Mail,
            }),
        }
    }
    for network in &workspace.networks.list {
        if let Some(words) = network.sent.words() {
            out.push(Line {
                id: format!("network:{}:unsent", network.id),
                level: Level::Warn,
                source: network.name.clone(),
                words,
                fix: Some(Fix::SendAgain),
                place: Place::Network(network.id.clone()),
            });
        }
    }
    if updates_ready > 0 {
        out.push(Line {
            id: "updates".to_string(),
            level: Level::Warn,
            source: String::new(),
            words: Words::new("azworkspace-line-updates").arg("count", updates_ready),
            fix: None,
            place: Place::Updates,
        });
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.level));
    out
}

/// The worst level of each section's lines, in the order of `ws_nav::SECTIONS`. What was only begun marks none.
pub(crate) fn section_levels(lines: &[Line]) -> [Level; SECTION_COUNT] {
    let mut levels = [Level::Ok; SECTION_COUNT];
    for line in lines.iter().filter(|line| line.kind() == Kind::Fault) {
        if let Some(i) = Section::all().position(|s| s == line.place.section()) {
            levels[i] = levels[i].max(line.level);
        }
    }
    levels
}

/// The worst level of all lines (the one status of the window).
pub(crate) fn overall(lines: &[Line]) -> Level {
    lines.iter().map(|l| l.level).max().unwrap_or(Level::Ok)
}

/// The lines that are not fine (what the sidebar's foot counts).
pub(crate) fn to_look_at(lines: &[Line]) -> usize {
    lines.iter().filter(|l| l.level != Level::Ok).count()
}

/// The line that explains the status of the mail best: the worst of the lines about the mail (the
/// servers, the names, the mail itself; not the updates), the first of them when several are as
/// bad. `None` when there is nothing to complain about.
pub(crate) fn worst_for_mail(lines: &[Line]) -> Option<&Line> {
    let about_mail = || lines.iter().filter(|l| l.place.is_of_mail() && l.level != Level::Ok);
    let level = about_mail().map(|l| l.level).max()?;
    about_mail().find(|l| l.level == level)
}

/// How the mail setup stands, in one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MailState {
    /// No mail server is added.
    NotSet,
    /// A server or its name lines are not ready.
    SettingUp,
    /// All is in place.
    Works,
    /// It was in place and something is broken now.
    Trouble,
}

impl MailState {
    /// The key of the words of the status card.
    pub(crate) fn words(self) -> &'static str {
        match self {
            MailState::NotSet => "azworkspace-mail-state-not-set",
            MailState::SettingUp => "azworkspace-mail-state-setting-up",
            MailState::Works => "azworkspace-mail-state-works",
            MailState::Trouble => "azworkspace-mail-state-trouble",
        }
    }
}

/// The mail server of the workspace: the first server with the Mail role.
pub(crate) fn mail_server(workspace: &Workspace) -> Option<&Server> {
    workspace.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail))
}

/// The state of the mail setup.
pub(crate) fn mail_state(workspace: &Workspace) -> MailState {
    let Some(server) = mail_server(workspace) else {
        return MailState::NotSet;
    };
    if !server.install.finished() {
        return MailState::SettingUp;
    }
    let names_ready = workspace
        .domains
        .iter()
        .filter(|d| d.mail_server.as_deref() == Some(server.id.as_str()))
        .all(|d| !d.records.is_empty() && azworkspace_core::dns_records::required_ready(&d.records));
    if !names_ready || workspace.domains.is_empty() {
        return MailState::SettingUp;
    }
    if server.checks.iter().any(|c| c.level == Level::Fail) {
        return MailState::Trouble;
    }
    MailState::Works
}

/// How far one step of the mail setup is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepState {
    Done,
    /// The step to do now.
    Next,
    Later,
    Failed,
}

/// One step of the mail setup, in the order a user does them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SetupStep {
    /// The key of its name.
    pub(crate) name: &'static str,
    pub(crate) state: StepState,
}

/// The steps of the mail setup: install, name lines, certificate, first address. The
/// certificate comes after the name lines, because the authority checks the names.
pub(crate) fn setup_steps(workspace: &Workspace) -> Vec<SetupStep> {
    let server = mail_server(workspace);
    let installed = server.is_some_and(|s| s.install.finished());
    let failed = server.is_some_and(|s| s.install.steps.iter().any(|(_, st)| matches!(st, StepStatus::Failed(_))));
    let names = installed
        && workspace
            .domains
            .iter()
            .any(|d| !d.records.is_empty() && azworkspace_core::dns_records::required_ready(&d.records));
    // looked at, and no complaint about the certificate
    let certificate = names
        && server.is_some_and(|s| s.checked_at > 0 && !s.checks.iter().any(|c| c.id == "certificate" && c.level != Level::Ok));
    let address = workspace.people.iter().any(azworkspace_core::admin_model::Person::has_mailbox);
    let flags = [installed, names, certificate, address];
    let mut next_found = false;
    let keys = [
        "azworkspace-setup-install",
        "azworkspace-setup-names",
        "azworkspace-setup-certificate",
        "azworkspace-setup-address",
    ];
    keys.iter()
        .zip(flags)
        .enumerate()
        .map(|(i, (name, done))| {
            let state = if done {
                StepState::Done
            } else if i == 0 && failed {
                StepState::Failed
            } else if !next_found {
                next_found = true;
                StepState::Next
            } else {
                StepState::Later
            };
            SetupStep { name, state }
        })
        .collect()
}

/// One tile of the Overview: a short fact about a section and its worst level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tile {
    pub(crate) section: Section,
    /// The key of the words: a plural one gets `count`.
    pub(crate) words: &'static str,
    pub(crate) count: usize,
    pub(crate) level: Level,
}

impl Tile {
    /// Nothing of it is there yet: no light says that it is fine.
    pub(crate) fn empty(&self) -> bool {
        self.level == Level::Ok && (self.words == "azworkspace-tile-mail-not-set" || (self.count == 0 && !matches!(self.section, Section::Mail | Section::Updates)))
    }
}

/// The cards of the Overview: one per section that holds things to count, in the order of the sidebar.
pub(crate) fn tiles(workspace: &Workspace, lines: &[Line], updates_ready: usize, servers_outdated: Option<usize>) -> Vec<Tile> {
    let updates = updates_ready + servers_outdated.unwrap_or(0);
    // also what was only begun: a server that is not installed yet has no green light
    let level = |s: Section| lines.iter().filter(|line| line.place.section() == s).map(|line| line.level).max().unwrap_or(Level::Ok);
    vec![
        Tile { section: Section::Domains, words: "azworkspace-tile-domains", count: workspace.domains.len(), level: level(Section::Domains) },
        Tile {
            section: Section::Mail,
            words: match mail_state(workspace) {
                MailState::NotSet => "azworkspace-tile-mail-not-set",
                MailState::SettingUp => "azworkspace-tile-mail-setting-up",
                MailState::Works => "azworkspace-tile-mail-works",
                MailState::Trouble => "azworkspace-tile-mail-trouble",
            },
            count: workspace.people.len(),
            level: level(Section::Mail),
        },
        Tile { section: Section::Pages, words: "azworkspace-tile-pages", count: workspace.pages.list.len(), level: level(Section::Pages) },
        Tile { section: Section::People, words: "azworkspace-tile-people", count: workspace.groups.groups.iter().filter(|group| group.kind != azworkspace_core::groups::GroupKind::Everyone).count(), level: level(Section::People) },
        Tile { section: Section::Servers, words: "azworkspace-tile-servers", count: workspace.servers.len(), level: level(Section::Servers) },
        Tile {
            section: Section::Updates,
            words: match (updates, servers_outdated) {
                (0, None) => "azworkspace-fleet-not-looked",
                (0, Some(_)) => "azworkspace-tile-updates-none",
                _ => "azworkspace-tile-updates",
            },
            count: updates,
            level: level(Section::Updates),
        },
    ]
}

#[cfg(test)]
#[path = "ws_lines_test.rs"]
mod ws_lines_test;

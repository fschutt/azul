//! What becomes of work when somebody signs out while it runs, with the button. (When the window locks by itself, it goes on: `ws_lock`.) What
//! the work found is kept and written down. The next piece of it goes on only when it needs nobody ([`after_sign_out`]); what a page or the timer asks for anew is silent; everything else is written into the
//! activity and told with the next sign-in: nobody finds a half-done change by accident.
//!
//! Some work ends with a secret that is shown once and kept nowhere: the password of a new mailbox, for example. While nobody is signed in it is
//! not shown, and it does not wait in the memory either ([`forget_unseen`]).

use azworkspace_core::words::Words;

use crate::{
    ws::{Sheet, Ws},
    ws_jobs::{Next, WsJob},
    ws_site_keys::KeySheet,
    ws_sshkeys::SshJob,
    ws_team::TeamSheet,
    ws_vm_jobs::Job as VmJob,
};

/// Work that somebody asked for and that a sign-out ended before it was done, or whose result nobody saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    ServerCheck,
    HostKey,
    MailServer,
    Mailbox,
    TestMail,
    Names,
    Keys,
    Drive,
    Settings,
    Order,
    Page,
    Install,
    Update,
    /// Who is in a network, or which servers there are.
    Servers,
    /// A server was ended, and azproxy did not hear of it.
    Listed,
    /// The password of a mailbox was made, and nobody was there to see it.
    MailboxPassword,
    /// The same for the password of the admin of a website.
    SitePassword,
    /// The same for a key that publishes a website.
    SiteKey,
    /// The same for an invitation into the workspace.
    Invitation,
}

impl Left {
    pub(crate) fn words(self) -> Words {
        Words::new(match self {
            Left::ServerCheck => "azworkspace-left-server-check",
            Left::HostKey => "azworkspace-left-host-key",
            Left::MailServer => "azworkspace-left-mail-server",
            Left::Mailbox => "azworkspace-left-mailbox",
            Left::TestMail => "azworkspace-left-test-mail",
            Left::Names => "azworkspace-left-names",
            Left::Keys => "azworkspace-left-keys",
            Left::Drive => "azworkspace-left-drive",
            Left::Settings => "azworkspace-left-settings",
            Left::Order => "azworkspace-left-order",
            Left::Page => "azworkspace-left-page",
            Left::Install => "azworkspace-left-install",
            Left::Update => "azworkspace-left-update",
            Left::Servers => "azworkspace-left-servers",
            Left::Listed => "azworkspace-left-listed",
            Left::MailboxPassword => "azworkspace-left-mailbox-password",
            Left::SitePassword => "azworkspace-left-site-password",
            Left::SiteKey => "azworkspace-left-site-key",
            Left::Invitation => "azworkspace-left-invitation",
        })
    }
}

/// What becomes of a job that follows an answer when nobody is signed in.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterSignOut {
    /// It only writes down what is so already, or it is the sign-in itself.
    Goes,
    /// A look that a page or the timer does again.
    Resumes,
    Dropped(Left),
}

/// What a job of a page does, as far as a sign-out goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Writes down what is so already, in a file of this computer.
    Writes,
    /// Reads, and changes nothing.
    Looks,
    Changes,
}

const fn next(kind: Kind, left: Left) -> AfterSignOut {
    match kind {
        Kind::Writes => AfterSignOut::Goes,
        Kind::Looks => AfterSignOut::Resumes,
        Kind::Changes => AfterSignOut::Dropped(left),
    }
}

/// The table: a new kind of work has to say here what becomes of it.
#[allow(clippy::too_many_lines)] // one match: a job, what becomes of it
pub(crate) fn after_sign_out(job: &WsJob) -> AfterSignOut {
    use AfterSignOut::{Dropped, Goes, Resumes};
    match job {
        // the second read of a sign-in, which lets the system ask the person, follows the first one's answer
        WsJob::Save { .. } | WsJob::Login(_) | WsJob::Account(_) | WsJob::Password(_) | WsJob::Proof(_) => Goes,
        WsJob::Look { .. }
        | WsJob::Wait { .. }
        | WsJob::Facts { .. }
        | WsJob::Releases { .. }
        | WsJob::LookInstall { .. }
        | WsJob::Runs(_)
        | WsJob::Ci(_)
        | WsJob::Monitor(_)
        | WsJob::Times(_)
        | WsJob::Watch(_)
        // the copies of the keys are made with every sign-in, and it looks for the keys without an account too
        | WsJob::Recovery(_)
        | WsJob::OldKeys(_)
        // a step that takes access away is in the workspace, and starts again with the next sign-in
        | WsJob::Access(_)
        // so are the rules of the copy: the next look finds the ones that are missing
        | WsJob::Sync(_) => Resumes,
        WsJob::HostCheck { .. } | WsJob::Health { .. } => Dropped(Left::ServerCheck),
        WsJob::ScanHostKey { .. } | WsJob::PinHostKey { .. } => Dropped(Left::HostKey),
        WsJob::Install { .. } | WsJob::ServerFix { .. } | WsJob::ApplyStep { .. } => Dropped(Left::MailServer),
        WsJob::MakeMailbox { .. } => Dropped(Left::Mailbox),
        WsJob::TestMail { .. } => Dropped(Left::TestMail),
        WsJob::Discover { .. } | WsJob::Identify { .. } | WsJob::Available { .. } | WsJob::CfCheck { .. } | WsJob::CfWrite { .. } | WsJob::ApplyLink { .. } => Dropped(Left::Names),
        WsJob::CfKeep { .. } | WsJob::ImportKey { .. } | WsJob::MakeKey { .. } | WsJob::KeepShare { .. } => Dropped(Left::Keys),
        WsJob::PageConnect(_) | WsJob::NewSite(_) => Dropped(Left::Page),
        WsJob::Programs(_) => Dropped(Left::Install),
        WsJob::Mail(job) => next(job.kind(), Left::MailServer),
        WsJob::Vm(job) => match &**job {
            VmJob::Look { .. } | VmJob::Names { .. } => Resumes,
            // the note about the key that waits: a file beside the workspace
            VmJob::KeepKey { .. } | VmJob::Leave { .. } | VmJob::ForgetKey { .. } => Goes,
            VmJob::Key { .. } => Dropped(Left::Keys),
            VmJob::End { .. } | VmJob::Gone { .. } => Dropped(Left::Order),
        },
        WsJob::Buy(job) => next(job.kind(), Left::Order),
        WsJob::Upgrade(job) => next(job.kind(), Left::MailServer),
        WsJob::Move(job) => next(job.kind(), Left::Names),
        WsJob::Zone(job) => next(job.kind(), Left::Names),
        WsJob::Drive(job) => next(job.kind(), Left::Drive),
        WsJob::GroupsFile(job) => next(job.kind(), Left::Settings),
        WsJob::Team(job) => next(job.kind(), Left::Settings),
        WsJob::Secrets(job) => next(job.kind(), Left::Keys),
        WsJob::Ssh(job) => next(job.kind(), job.left()),
        WsJob::Pages(job) => next(job.kind(), job.left()),
        WsJob::File(job) => next(job.kind(), Left::Page),
        WsJob::Requests(job) => next(job.kind(), Left::Page),
        WsJob::Databases(job) => next(job.kind(), Left::Page),
        WsJob::Site(job) => next(job.kind(), Left::Page),
        WsJob::Mesh(job) => next(job.kind(), job.left()),
        WsJob::Fleet(job) => next(job.kind(), job.left()),
    }
}

/// Nobody is signed in any more, and the work ran on: what it found is kept and written down. After "Sign out" only that follows which needs
/// nobody. When the window locked by itself ([`crate::ws_lock`]), what the person started goes on to its end; a look waits for him.
pub(crate) fn hold_back(ws: &mut Ws, next: &mut Next) {
    forget_unseen(ws);
    let works_on = ws.works_on();
    let mut goes = Vec::new();
    for job in std::mem::take(&mut next.jobs) {
        match after_sign_out(&job) {
            AfterSignOut::Goes => goes.push(job),
            AfterSignOut::Resumes => never_began(ws, &job),
            AfterSignOut::Dropped(_) if works_on => goes.push(job),
            AfterSignOut::Dropped(left) => {
                never_began(ws, &job);
                ws.leave(left);
            }
        }
    }
    next.jobs = goes;
    next.open_urls.clear();
    next.copy.clear();
    next.act = None;
    if !works_on {
        ws.let_go();
    }
}

/// An answer brought a secret that is shown once, and nobody is signed in to see it. It is wiped now and does not wait for the next sign-in, which
/// says that another one has to be made. Example: Anna makes a mailbox for Ben and reads something in her browser for ten seconds. The window
/// signed her out, and then the server answers with the password. She signs in again, reads that the password was not shown, and makes a new one.
fn forget_unseen(ws: &mut Ws) {
    let mut unseen = Vec::new();
    if matches!(ws.sheet, Sheet::Password { .. }) {
        unseen.push(Left::MailboxPassword);
    }
    // the sheet of the new website stays without the password: it also says how the order ended
    if ws.newsite_ui.made.as_mut().and_then(|made| made.password.take()).is_some() {
        unseen.push(Left::SitePassword);
    }
    if ws.site_ui.keys.shown.take().is_some() {
        unseen.push(Left::SiteKey);
    }
    if ws.team.code.take().is_some() {
        unseen.push(Left::Invitation);
    }
    // the sheet of the links says by itself that they are shown once
    ws.deploy_ui.forget_links();
    // the key of a seller that the keyring did not take
    ws.buy.session = None;
    if matches!(ws.sheet, Sheet::Password { .. } | Sheet::SiteKeys(KeySheet::Shown) | Sheet::Team(TeamSheet::Code)) {
        ws.close_sheet();
    }
    for left in unseen {
        ws.leave(left);
    }
}

/// What the screens wrote down of `job` before it was dropped: with it they would wait for it for ever.
fn never_began(ws: &mut Ws, job: &WsJob) {
    match job {
        WsJob::Fleet(job) if job.changes() => ws.fleet_ui.never_began(),
        WsJob::Ssh(job) => match &**job {
            SshJob::Upgrade { server, .. } => ws.ssh_ui.upgrading.retain(|id| id != server),
            SshJob::Audit { .. } => ws.ssh_ui.looking = false,
            SshJob::Key(job) => ws.ssh_ui.never_began(job),
            SshJob::RemoveClassical { .. } => {}
        },
        // the sheet of the new mailbox says that the mail is on its way
        WsJob::TestMail { .. } => ws.mail_test = None,
        WsJob::Requests(_) => ws.requests_ui.busy = false,
        WsJob::Team(_) => ws.team.busy = false,
        WsJob::NewSite(_) => ws.newsite_ui.making = false,
        // "Another install is running"
        WsJob::Programs(_) => ws.programs_ui.run = None,
        WsJob::Mail(job) => crate::ws_mail_work::never_began(ws, job),
        WsJob::Fleet(_)
        | WsJob::Save { .. }
        | WsJob::Discover { .. }
        | WsJob::Identify { .. }
        | WsJob::Available { .. }
        | WsJob::Wait { .. }
        | WsJob::CfCheck { .. }
        | WsJob::CfKeep { .. }
        | WsJob::CfWrite { .. }
        | WsJob::Look { .. }
        | WsJob::ApplyLink { .. }
        | WsJob::ImportKey { .. }
        | WsJob::MakeKey { .. }
        | WsJob::ScanHostKey { .. }
        | WsJob::PinHostKey { .. }
        | WsJob::HostCheck { .. }
        | WsJob::Install { .. }
        | WsJob::LookInstall { .. }
        | WsJob::ApplyStep { .. }
        | WsJob::Health { .. }
        | WsJob::ServerFix { .. }
        | WsJob::MakeMailbox { .. }
        | WsJob::Releases { .. }
        | WsJob::Facts { .. }
        | WsJob::Sync(_)
        | WsJob::KeepShare { .. }
        | WsJob::Drive(_)
        | WsJob::GroupsFile(_)
        | WsJob::Vm(_)
        | WsJob::Upgrade(_)
        | WsJob::Move(_)
        | WsJob::Buy(_)
        | WsJob::Secrets(_)
        | WsJob::Runs(_)
        | WsJob::Ci(_)
        | WsJob::Monitor(_)
        | WsJob::Pages(_)
        | WsJob::Mesh(_)
        | WsJob::File(_)
        | WsJob::Login(_)
        | WsJob::PageConnect(_)
        | WsJob::Zone(_)
        | WsJob::Databases(_)
        | WsJob::Site(_)
        | WsJob::Access(_)
        | WsJob::Times(_)
        | WsJob::Watch(_)
        | WsJob::Recovery(_)
        | WsJob::OldKeys(_)
        | WsJob::Account(_)
        | WsJob::Password(_)
        | WsJob::Proof(_) => {}
    }
}

impl Ws {
    /// The account that is signed in, or the one whose work an answer is that comes in behind the login page.
    pub(crate) fn who_works(&self) -> Option<&str> {
        self.login.signed_in_id().or(self.answers_for.as_deref())
    }

    /// An answer is put in with `put_in`. When nobody is signed in any more, it counts as the work of the person who started it: he was
    /// allowed to, the servers have it, and the buttons are behind the login page.
    pub(crate) fn as_who_acted<T>(&mut self, put_in: impl FnOnce(&mut Ws) -> T) -> T {
        self.answers_for = if self.login.signed_in_id().is_none() { self.acted.clone() } else { None };
        let done = put_in(self);
        self.answers_for = None;
        done
    }

    /// What did not go well while the person was elsewhere: the sheet it was asked in is closed, or shows something else.
    pub(crate) fn tell_apart(&mut self, why: Words) {
        self.log(azul_appkit::update::unix_now(), why.clone());
        self.notice = Some(why);
    }

    /// Work ends here before it is done: the activity has it, and the next sign-in tells it.
    pub(crate) fn leave(&mut self, left: Left) {
        self.log(azul_appkit::update::unix_now(), left.words());
        if !self.left_off.contains(&left) {
            self.left_off.push(left);
        }
    }

    /// Somebody signed in: what the sign-out before ended is told, the first of it at the top and all of it in the activity.
    pub(crate) fn tell_left(&mut self) {
        if let Some(left) = std::mem::take(&mut self.left_off).into_iter().next() {
            self.notice = Some(left.words());
            // the news of a shared workspace come a second later, and are told with it
            self.team.told = vec![left.words()];
        }
    }
}

#[cfg(test)]
#[path = "ws_sign_out_test.rs"]
mod ws_sign_out_test;

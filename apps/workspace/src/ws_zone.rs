//! "Advanced" of a domain at Cloudflare: the token, what it may do, and the DNS records of the zone one by one.
//!
//! Closed until a person opens it. Opening reads the saved token of the zone from the keychain (`connect::zone_token_entry`: the
//! same entry that "Connect" of a page reads) and, with one, asks Cloudflare what it may do and reads the records. A typed token
//! is checked first ([`check_token`]) and only one that can work with the records is offered to be saved. After that the field is
//! gone and the row says "Saved".
//!
//! Every button about a record touches that one record ([`cf_records`]): what a person was shown is read again before it is
//! changed or deleted, and the list is read again after every write, also after one whose answer never came.
//!
//! The token is in the field, in the state while the part is open, and in the jobs. It is in no file, no log and no words.
//! Leaving the domain, the section or the account forgets it here; the keychain keeps the saved one.

use std::{fmt, net::IpAddr, sync::Arc};

use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    transport::Transport,
};
use azworkspace_core::{
    admin_model::Workspace,
    cf_access::{check_token, token_of, Right, TokenCheck, TokenText, ZoneSeen},
    cf_records::{self, AddEnd, ChangeEnd, DeleteEnd, DraftFault, NewRecord, RecordDraft, RecordKind, ZoneRecord},
    cloudflare::{Cloudflare, Endpoints, Zone},
    connect::zone_token_entry,
    limits::Limits,
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::Words,
};

use crate::{screen, ws_sign_out::Kind};

/// The sheets of the records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ZoneSheet {
    Add,
    /// The record as the list showed it when the sheet was opened.
    Edit(Box<ZoneRecord>),
    Delete(Box<ZoneRecord>),
}

/// The texts that are typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZoneField {
    /// The token: in memory only.
    Token,
    Name,
    Value,
    Priority,
    Search,
}

/// A token of the keychain and the zone it is kept for. It prints as `***`.
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    pub(crate) zone: String,
    pub(crate) token: Secret,
}

/// What is known of the saved token.
#[derive(Clone, Debug, Default)]
pub(crate) enum Saved {
    /// The keychain was not asked yet.
    #[default]
    NotRead,
    /// The keychain has none for the domain: the field is on show.
    Missing,
    /// The keychain does not answer: the field is on show, with why.
    Unreadable(Words),
    There(Kept),
    /// "Replace" was pressed: the field is on show until another token is saved, or it is cancelled.
    Replacing(Kept),
}

/// What the last check said. The secret is the text that was checked: "Save" keeps this one and no other.
#[derive(Clone, Debug, Default)]
pub(crate) enum Checked {
    #[default]
    NotYet,
    Typed(TokenCheck, Secret),
    OfSaved(TokenCheck),
    /// Nothing is known about the token: Cloudflare did not say it.
    Failed(Words),
}

/// The records of the zone.
#[derive(Clone, Debug, Default)]
pub(crate) enum Records {
    #[default]
    NotRead,
    Shown(Vec<ZoneRecord>),
    Failed(Words),
}

/// What runs. One piece of work at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Doing {
    #[default]
    Nothing,
    /// The saved token is read from the keychain.
    Opening,
    /// The keychain is written.
    Keeping,
    Checking,
    Reading,
    /// A record is written at Cloudflare.
    Writing,
}

/// How the last button ended, for the part to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Said {
    #[default]
    Nothing,
    /// It was done.
    Done(Words),
    /// It was not done, or nobody knows: a person has to read it.
    NotDone(Words),
}

/// What the screen holds.
#[derive(Clone, Default)]
pub(crate) struct ZoneUi {
    /// The number of the visit: an answer of another one goes nowhere.
    pub(crate) flow: u64,
    /// The domain whose part is open.
    pub(crate) open: Option<String>,
    pub(crate) saved: Saved,
    pub(crate) checked: Checked,
    pub(crate) records: Records,
    pub(crate) doing: Doing,
    pub(crate) said: Said,
    /// Addresses of the same kind that stand at the name of the record in the sheet already: its button asks once more.
    pub(crate) beside: Vec<ZoneRecord>,
    pub(crate) token: Zeroizing<String>,
    pub(crate) draft: RecordDraft,
    pub(crate) search: String,
}

impl fmt::Debug for ZoneUi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZoneUi")
            .field("open", &self.open)
            .field("saved", &self.saved)
            .field("checked", &self.checked)
            .field("doing", &self.doing)
            .field("token", &if self.token.is_empty() { "" } else { "***" })
            .field("draft", &self.draft)
            .finish_non_exhaustive()
    }
}

impl ZoneUi {
    /// The part is closed: the token, the records and the fields are gone from the memory.
    pub(crate) fn forget(&mut self) {
        *self = ZoneUi { flow: self.flow + 1, ..ZoneUi::default() };
    }

    /// The window locked by itself: the tokens and the records are gone from the memory, and what was typed about a record stays. An answer that
    /// is on its way goes nowhere.
    pub(crate) fn forget_keys(&mut self) {
        let before = std::mem::take(self);
        *self = ZoneUi { flow: before.flow + 1, open: before.open, draft: before.draft, search: before.search, ..ZoneUi::default() };
    }

    /// Keeps `text` as it is typed. Another token than the checked one has to be checked first.
    pub(crate) fn set(&mut self, field: ZoneField, text: &str) {
        match field {
            ZoneField::Token => {
                self.token = Zeroizing::new(text.to_string());
                if let Checked::Typed(_, of) = &self.checked {
                    if token_of(text) != Ok(of.expose()) {
                        self.checked = Checked::NotYet;
                    }
                }
            }
            ZoneField::Name => self.changed(|draft| &mut draft.name, text),
            ZoneField::Value => self.changed(|draft| &mut draft.value, text),
            ZoneField::Priority => self.changed(|draft| &mut draft.priority, text),
            ZoneField::Search => self.search = text.to_string(),
        }
    }

    /// Another record than the one that was asked about is asked about again.
    fn changed(&mut self, slot: impl Fn(&mut RecordDraft) -> &mut String, text: &str) {
        let slot = slot(&mut self.draft);
        if slot.as_str() != text {
            *slot = text.to_string();
            self.beside.clear();
        }
    }

    #[cfg(test)]
    pub(crate) fn text(&self, field: ZoneField) -> &str {
        match field {
            ZoneField::Token => self.token.as_str(),
            ZoneField::Name => &self.draft.name,
            ZoneField::Value => &self.draft.value,
            ZoneField::Priority => &self.draft.priority,
            ZoneField::Search => &self.search,
        }
    }

    /// The zone and the saved token, when the records can be worked with.
    pub(crate) fn at(&self) -> Option<(&Zone, &Secret)> {
        let kept = match &self.saved {
            Saved::There(kept) | Saved::Replacing(kept) => kept,
            Saved::NotRead | Saved::Missing | Saved::Unreadable(_) => return None,
        };
        match &self.checked {
            Checked::OfSaved(TokenCheck::Active { zone: ZoneSeen::Found { zone, read: Right::Yes, .. }, .. }) => Some((zone, &kept.token)),
            Checked::OfSaved(_) | Checked::Typed(..) | Checked::NotYet | Checked::Failed(_) => None,
        }
    }

    /// Whether the keychain or a record is being written: the part stays open until its end is told.
    pub(crate) fn holds(&self) -> bool {
        match self.doing {
            Doing::Keeping | Doing::Writing => true,
            Doing::Nothing | Doing::Opening | Doing::Checking | Doing::Reading => false,
        }
    }

    /// Whether something stands here that a person has to read before the window goes.
    pub(crate) fn to_read(&self) -> bool {
        match self.said {
            Said::NotDone(_) => true,
            Said::Nothing | Said::Done(_) => false,
        }
    }

    /// Whether the saved token may change records, as far as it is known.
    pub(crate) fn may_change(&self) -> bool {
        match &self.checked {
            Checked::OfSaved(check) => check.usable_zone().is_some(),
            Checked::Typed(..) | Checked::NotYet | Checked::Failed(_) => false,
        }
    }

    /// The records of the zone at `name`.
    #[cfg(test)]
    pub(crate) fn at_name(&self, name: &str) -> Vec<&ZoneRecord> {
        match &self.records {
            Records::Shown(list) => list.iter().filter(|r| r.record.name == name).collect(),
            Records::NotRead | Records::Failed(_) => Vec::new(),
        }
    }
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ZoneAct {
    /// "Advanced" of this domain: open, or closed again.
    Toggle(String),
    Check,
    Save,
    /// "Replace": the field for another token.
    Replace,
    /// The field goes and the saved token stays.
    KeepSaved,
    /// "Remove", after its question.
    RemoveToken,
    /// Reads the records again.
    Look,
    Sheet(ZoneSheet),
    Kind(RecordKind),
    /// One of the own servers is the value.
    Server(IpAddr),
    Add,
    /// "Save" of the sheet of one record.
    Change,
    /// "Delete" of the sheet of one record.
    Delete,
    /// Enter in a field.
    Enter(ZoneField),
}

// ---- the work ----

/// What one job does. A token in it prints as `***`.
#[derive(Clone, Debug)]
pub(crate) enum Work {
    /// Looks for a saved token of the domain or of a domain over it.
    Load { domain: String },
    CheckTyped { domain: String, token: Secret },
    CheckSaved { domain: String, token: Secret },
    /// Saves the token of `zone`. The one it replaces stood under `before`: it goes when that is a longer name.
    Keep { zone: String, token: Secret, before: Option<String> },
    Remove { zone: String },
    List { zone: String, token: Secret },
    /// `agreed`: the addresses at its name that the person has seen.
    Add { zone: String, token: Secret, wanted: NewRecord, agreed: Vec<ZoneRecord> },
    Change { zone: String, token: Secret, shown: ZoneRecord, wanted: NewRecord, agreed: Vec<ZoneRecord> },
    Delete { zone: String, token: Secret, shown: ZoneRecord },
}

/// What a job reaches.
#[derive(Clone)]
pub(crate) struct World {
    pub(crate) http: Arc<dyn Transport>,
    pub(crate) keyring: Arc<dyn KeyringStore>,
    pub(crate) limits: Limits,
}

/// One job: the work and the world it runs in.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) work: Work,
    pub(crate) world: World,
    pub(crate) flow: u64,
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match &self.work {
            Work::Load { .. } | Work::CheckTyped { .. } | Work::CheckSaved { .. } | Work::List { .. } => Kind::Looks,
            Work::Keep { .. } | Work::Remove { .. } | Work::Add { .. } | Work::Change { .. } | Work::Delete { .. } => Kind::Changes,
        }
    }
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Loaded(Result<LoadEnd, Words>),
    CheckedTyped(Result<TokenCheck, Words>, Secret),
    CheckedSaved(Result<TokenCheck, Words>),
    Kept(Result<Kept, Words>),
    Removed(Result<(), Words>),
    Listed(Result<Vec<ZoneRecord>, Words>),
    Added(NewRecord, Result<AddEnd, Words>),
    Changed(Result<ChangeEnd, Words>),
    Deleted(ZoneRecord, Result<DeleteEnd, Words>),
}

impl Answer {
    /// Whether the token in the keychain may be another one after this. An error counts: a part may have been done before it.
    pub(crate) fn touched_keychain(&self) -> bool {
        match self {
            Answer::Kept(_) | Answer::Removed(_) => true,
            Answer::Loaded(_) | Answer::CheckedTyped(..) | Answer::CheckedSaved(_) | Answer::Listed(_) | Answer::Added(..) | Answer::Changed(_) | Answer::Deleted(..) => false,
        }
    }

    /// What a person has to know who closed the part, or signed out: a token or a record that is not as it was asked for.
    pub(crate) fn not_done(self) -> Option<Words> {
        match self {
            Answer::Kept(Err(words)) | Answer::Removed(Err(words)) | Answer::Added(_, Err(words)) | Answer::Changed(Err(words)) | Answer::Deleted(_, Err(words)) => Some(words),
            Answer::Added(wanted, Ok(AddEnd::Unsure)) => Some(Words::new("azworkspace-zone-unsure").arg("record", new_line(&wanted))),
            Answer::Added(_, Ok(AddEnd::Blocked(records))) | Answer::Changed(Ok(ChangeEnd::Blocked(records))) => Some(blocked(&records)),
            Answer::Added(_, Ok(AddEnd::Beside(records))) | Answer::Changed(Ok(ChangeEnd::Beside(records))) => Some(beside_left(&records)),
            Answer::Added(_, Ok(AddEnd::MayNot)) | Answer::Changed(Ok(ChangeEnd::MayNot)) | Answer::Deleted(_, Ok(DeleteEnd::MayNot)) => Some(may_not()),
            Answer::Changed(Ok(ChangeEnd::Gone)) => Some(Words::new("azworkspace-zone-gone")),
            Answer::Changed(Ok(ChangeEnd::ChangedElsewhere(now))) | Answer::Deleted(_, Ok(DeleteEnd::ChangedElsewhere(now))) => Some(Words::new("azworkspace-zone-elsewhere").arg("record", line_of(&now))),
            Answer::Changed(Ok(ChangeEnd::OfCloudflare)) | Answer::Deleted(_, Ok(DeleteEnd::OfCloudflare)) => Some(Words::new("azworkspace-zone-of-cloudflare")),
            Answer::Changed(Ok(ChangeEnd::Unsure)) => Some(Words::new("azworkspace-zone-unsure-change")),
            Answer::Deleted(shown, Ok(DeleteEnd::Unsure)) => Some(unsure_delete(&shown)),
            Answer::Kept(Ok(_))
            | Answer::Removed(Ok(()))
            | Answer::Added(_, Ok(AddEnd::Added(_) | AddEnd::AlreadyThere(_)))
            | Answer::Changed(Ok(ChangeEnd::Changed(_) | ChangeEnd::Same))
            | Answer::Deleted(_, Ok(DeleteEnd::Deleted | DeleteEnd::Gone))
            | Answer::Loaded(_)
            | Answer::CheckedTyped(..)
            | Answer::CheckedSaved(_)
            | Answer::Listed(_) => None,
        }
    }
}

/// What the keychain had.
#[derive(Clone, Debug)]
pub(crate) enum LoadEnd {
    Found(Kept),
    Nothing,
}

/// `domain` and the names over it that can be a zone, the longest first.
fn zones_over(domain: &str) -> Vec<String> {
    let labels: Vec<&str> = domain.trim().trim_end_matches('.').split('.').collect();
    (0..labels.len().saturating_sub(1)).map(|start| labels[start..].join(".").to_ascii_lowercase()).collect()
}

/// The names under which the token for the zone of `domain` can be in the keychain.
pub(crate) fn token_entries(domain: &str) -> Vec<String> {
    zones_over(domain).iter().map(|zone| zone_token_entry(zone)).collect()
}

/// Why the keychain did not do what was asked, for a person.
pub(crate) fn no_keychain(why: KeyringError) -> Words {
    match why {
        KeyringError::Closed | KeyringError::Denied => Words::new("azworkspace-zone-keychain-denied"),
        KeyringError::WrongPassword => Words::new("azworkspace-login-wrong-password"),
        KeyringError::LockedOut => Words::new("azworkspace-login-locked-out"),
        KeyringError::Unavailable => Words::new("azworkspace-zone-keychain-missing"),
        KeyringError::NotAsked | KeyringError::Deferred => Words::new("azworkspace-zone-keychain-not-asked"),
        KeyringError::Failed(said) => Words::new("azworkspace-zone-keychain").arg("why", said),
    }
}

/// The saved token for the zone of `domain`. A saved text that cannot be a token counts as none.
///
/// # Errors
///
/// The keychain does not answer.
pub(crate) fn load(keyring: &dyn KeyringStore, domain: &str) -> Result<LoadEnd, Words> {
    for zone in zones_over(domain) {
        let text = keyring.get(&zone_token_entry(&zone)).map_err(no_keychain)?.map(Zeroizing::new);
        if let Some(Ok(token)) = text.as_ref().map(|text| token_of(text)) {
            return Ok(LoadEnd::Found(Kept { token: Secret::new(token), zone }));
        }
    }
    Ok(LoadEnd::Nothing)
}

/// Saves `token` for `zone`. A token saved under a longer name would be found before it ([`load`]), so the replaced one goes then. One of a
/// shorter name stays: it is the token of another domain. When the old one cannot be deleted the end is an error and it is still the one in
/// use: "Save" can be pressed again.
fn keep(keyring: &dyn KeyringStore, zone: String, token: Secret, before: Option<String>) -> Result<Kept, Words> {
    keyring.set(&zone_token_entry(&zone), token.expose()).map_err(no_keychain)?;
    if let Some(old) = before.filter(|old| old.len() > zone.len()) {
        keyring.delete(&zone_token_entry(&old)).map_err(no_keychain)?;
    }
    Ok(Kept { zone, token })
}

/// Saves `token` for `zone`, in the place of the one that is saved for `domain` now.
///
/// # Errors
///
/// The keychain does not answer.
pub(crate) fn replace(keyring: &dyn KeyringStore, domain: &str, zone: String, token: Secret) -> Result<(), Words> {
    let before = match load(keyring, domain)? {
        LoadEnd::Found(kept) => Some(kept.zone),
        LoadEnd::Nothing => None,
    };
    keep(keyring, zone, token, before).map(|_| ())
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let world = &job.world;
    let cf = |token: &Secret| Cloudflare::new(world.http.as_ref(), token.clone(), Endpoints::production(), world.limits.clone());
    match job.work {
        Work::Load { domain } => Answer::Loaded(load(world.keyring.as_ref(), &domain)),
        Work::CheckTyped { domain, token } => Answer::CheckedTyped(check_token(&cf(&token), &domain), token),
        Work::CheckSaved { domain, token } => Answer::CheckedSaved(check_token(&cf(&token), &domain)),
        Work::Keep { zone, token, before } => Answer::Kept(keep(world.keyring.as_ref(), zone, token, before)),
        Work::Remove { zone } => Answer::Removed(world.keyring.delete(&zone_token_entry(&zone)).map_err(no_keychain)),
        Work::List { zone, token } => Answer::Listed(cf_records::list(&cf(&token), &zone)),
        Work::Add { zone, token, wanted, agreed } => {
            let end = cf_records::add(&cf(&token), &zone, &wanted, &agreed);
            Answer::Added(wanted, end)
        }
        Work::Change { zone, token, shown, wanted, agreed } => Answer::Changed(cf_records::change(&cf(&token), &zone, &shown, &wanted, &agreed)),
        Work::Delete { zone, token, shown } => {
            let end = cf_records::delete(&cf(&token), &zone, &shown);
            Answer::Deleted(shown, end)
        }
    }
}

// ---- the screen ----

/// What only this screen asks of its host.
pub(crate) enum Out {
    /// `busy` is the key of the words shown while it runs.
    Job { busy: &'static str, work: Work },
}

pub(crate) type Cmd = screen::Cmd<ZoneSheet, Out>;

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &ZoneSheet) -> &'static str {
    match sheet {
        ZoneSheet::Add => "zone-record-add",
        ZoneSheet::Edit(_) => "zone-record-edit",
        ZoneSheet::Delete(_) => "zone-record-delete",
    }
}

/// A record in one line: `A wp.example.org 203.0.113.7`.
pub(crate) fn line_of(record: &ZoneRecord) -> String {
    let priority = record.priority().map(|p| format!("{p} ")).unwrap_or_default();
    format!("{} {} {priority}{}", record.record.kind, record.record.name, record.value())
}

fn new_line(record: &NewRecord) -> String {
    let priority = record.priority.map(|p| format!("{p} ")).unwrap_or_default();
    format!("{} {} {priority}{}", record.kind.label(), record.name, record.value)
}

fn lines(records: &[ZoneRecord]) -> String {
    records.iter().map(line_of).collect::<Vec<_>>().join(", ")
}

/// The own servers whose address fits a record of `kind`: the name and the address.
pub(crate) fn servers_for(model: &Workspace, kind: RecordKind) -> Vec<(String, IpAddr)> {
    let fits = |address: &IpAddr| match kind {
        RecordKind::A => address.is_ipv4(),
        RecordKind::Aaaa => address.is_ipv6(),
        RecordKind::Cname | RecordKind::Txt | RecordKind::Mx => false,
    };
    let mut out: Vec<(String, IpAddr)> = Vec::new();
    for server in &model.servers {
        for text in server.ipv4.iter().chain(std::iter::once(&server.host)) {
            if let Some(address) = text.trim().parse::<IpAddr>().ok().filter(|a| fits(a)) {
                if !out.iter().any(|(_, there)| *there == address) {
                    out.push((server.name.clone(), address));
                }
            }
        }
    }
    out
}

fn job(st: &mut ZoneUi, work: Work, cmds: &mut Vec<Cmd>) {
    let (doing, busy) = match &work {
        Work::Load { .. } => (Doing::Opening, "azworkspace-busy-zone-key"),
        Work::Keep { .. } | Work::Remove { .. } => (Doing::Keeping, "azworkspace-busy-zone-key"),
        Work::CheckTyped { .. } | Work::CheckSaved { .. } => (Doing::Checking, "azworkspace-busy-zone-check"),
        Work::List { .. } => (Doing::Reading, "azworkspace-busy-zone-list"),
        Work::Add { .. } | Work::Change { .. } => (Doing::Writing, "azworkspace-busy-zone-write"),
        Work::Delete { .. } => (Doing::Writing, "azworkspace-busy-zone-delete"),
    };
    st.doing = doing;
    cmds.push(Cmd::Out(Out::Job { busy, work }));
}

fn read_list(st: &mut ZoneUi, cmds: &mut Vec<Cmd>) {
    if let Some((zone, token)) = st.at().map(|(zone, token)| (zone.id.clone(), token.clone())) {
        job(st, Work::List { zone, token }, cmds);
    }
}

fn say_in_sheet(words: Words, cmds: &mut Vec<Cmd>) {
    cmds.push(Cmd::Notice(Some(words)));
}

/// The part of `domain` is opened.
fn open(st: &mut ZoneUi, domain: String, cmds: &mut Vec<Cmd>) {
    st.forget();
    st.open = Some(domain.clone());
    job(st, Work::Load { domain }, cmds);
}

/// "Check token": the typed one when the field is on show, else the saved one.
fn check(st: &mut ZoneUi, cmds: &mut Vec<Cmd>) {
    let Some(domain) = st.open.clone() else { return };
    let work = match &st.saved {
        Saved::NotRead => Work::Load { domain },
        Saved::There(kept) => Work::CheckSaved { domain, token: kept.token.clone() },
        Saved::Missing | Saved::Unreadable(_) | Saved::Replacing(_) => match token_of(&st.token) {
            Ok(token) => Work::CheckTyped { domain, token: Secret::new(token) },
            Err(TokenText::Empty) => {
                st.checked = Checked::Failed(Words::new("azworkspace-zone-token-empty"));
                return;
            }
            Err(TokenText::NotAToken) => {
                st.checked = Checked::Failed(Words::new("azworkspace-cf-token-shape"));
                return;
            }
        },
    };
    cmds.push(Cmd::Unfocus);
    job(st, work, cmds);
}

/// The record of the sheet, or the words of its first wrong field.
fn good(read: Result<NewRecord, DraftFault>, cmds: &mut Vec<Cmd>) -> Option<NewRecord> {
    match read {
        Ok(wanted) => Some(wanted),
        Err(fault) => {
            say_in_sheet(fault.words(), cmds);
            None
        }
    }
}

fn add(st: &mut ZoneUi, cmds: &mut Vec<Cmd>) {
    let Some((zone, token)) = st.at().map(|(zone, token)| (zone.clone(), token.clone())) else { return };
    let Some(wanted) = good(st.draft.read(&zone.name), cmds) else { return };
    let agreed = st.beside.clone();
    cmds.push(Cmd::Unfocus);
    cmds.push(Cmd::Notice(None));
    job(st, Work::Add { zone: zone.id, token, wanted, agreed }, cmds);
}

/// What the buttons do. While a job runs only "Advanced" and the ways out of a sheet do something, and while the keychain or a record is
/// written "Advanced" waits too.
pub(crate) fn update(st: &mut ZoneUi, sheet: Option<&ZoneSheet>, act: ZoneAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    let act = match act {
        ZoneAct::Toggle(domain) => {
            if st.holds() {
                return cmds;
            }
            if st.open.as_deref() == Some(domain.as_str()) {
                st.forget();
            } else {
                open(st, domain, &mut cmds);
            }
            return cmds;
        }
        other => other,
    };
    if st.doing != Doing::Nothing {
        return cmds;
    }
    match act {
        ZoneAct::Toggle(_) => {}
        ZoneAct::Check | ZoneAct::Enter(ZoneField::Token) => {
            st.said = Said::Nothing;
            check(st, &mut cmds);
        }
        ZoneAct::Save => {
            if let Checked::Typed(found, token) = &st.checked {
                if let Some(zone) = found.usable_zone().map(|zone| zone.name.clone()) {
                    let token = token.clone();
                    let before = match &st.saved {
                        Saved::There(kept) | Saved::Replacing(kept) => Some(kept.zone.clone()),
                        Saved::NotRead | Saved::Missing | Saved::Unreadable(_) => None,
                    };
                    st.said = Said::Nothing;
                    job(st, Work::Keep { zone, token, before }, &mut cmds);
                }
            }
        }
        ZoneAct::Replace => {
            if let Saved::There(kept) = &st.saved {
                st.saved = Saved::Replacing(kept.clone());
                st.checked = Checked::NotYet;
                st.said = Said::Nothing;
            }
        }
        ZoneAct::KeepSaved => {
            if let Saved::Replacing(kept) = &st.saved {
                st.saved = Saved::There(kept.clone());
                st.token = Zeroizing::new(String::new());
                st.checked = Checked::NotYet;
                st.said = Said::Nothing;
                check(st, &mut cmds);
            }
        }
        ZoneAct::RemoveToken => {
            if let Saved::There(kept) | Saved::Replacing(kept) = &st.saved {
                let zone = kept.zone.clone();
                job(st, Work::Remove { zone }, &mut cmds);
            }
        }
        ZoneAct::Look => {
            st.said = Said::Nothing;
            read_list(st, &mut cmds);
        }
        ZoneAct::Sheet(next) => {
            if st.at().is_none() {
                return cmds;
            }
            st.said = Said::Nothing;
            st.beside.clear();
            match &next {
                ZoneSheet::Add => st.draft = RecordDraft::default(),
                ZoneSheet::Edit(shown) => match RecordDraft::of(shown) {
                    Some(draft) => st.draft = draft,
                    None => return cmds,
                },
                ZoneSheet::Delete(_) => {}
            }
            cmds.push(Cmd::Notice(None));
            cmds.push(Cmd::Open(next));
        }
        ZoneAct::Kind(kind) => {
            st.draft.kind = kind;
            st.beside.clear();
        }
        ZoneAct::Server(address) => {
            st.draft.value = address.to_string();
            st.beside.clear();
            cmds.push(Cmd::Unfocus);
        }
        ZoneAct::Add => add(st, &mut cmds),
        ZoneAct::Change => {
            let Some(ZoneSheet::Edit(shown)) = sheet else { return cmds };
            let Some((zone, token)) = st.at().map(|(zone, token)| (zone.clone(), token.clone())) else { return cmds };
            let Some(wanted) = good(st.draft.read_change(&zone.name, shown), &mut cmds) else { return cmds };
            let agreed = st.beside.clone();
            cmds.push(Cmd::Unfocus);
            cmds.push(Cmd::Notice(None));
            job(st, Work::Change { zone: zone.id, token, shown: (**shown).clone(), wanted, agreed }, &mut cmds);
        }
        ZoneAct::Delete => {
            let Some(ZoneSheet::Delete(shown)) = sheet else { return cmds };
            let Some((zone, token)) = st.at().map(|(zone, token)| (zone.id.clone(), token.clone())) else { return cmds };
            job(st, Work::Delete { zone, token, shown: (**shown).clone() }, &mut cmds);
        }
        ZoneAct::Enter(ZoneField::Name | ZoneField::Value | ZoneField::Priority) => match sheet {
            Some(ZoneSheet::Add) => add(st, &mut cmds),
            Some(ZoneSheet::Edit(_)) => return update(st, sheet, ZoneAct::Change),
            Some(ZoneSheet::Delete(_)) | None => {}
        },
        // the list is drawn again with what was typed
        ZoneAct::Enter(ZoneField::Search) => cmds.push(Cmd::Unfocus),
    }
    cmds
}

/// Cloudflare did a change, or refused one for the token: the row of that right says it from now on.
fn right_is(st: &mut ZoneUi, right: Right) {
    if let Checked::OfSaved(TokenCheck::Active { zone: ZoneSeen::Found { change, .. }, .. }) = &mut st.checked {
        *change = right;
    }
}

/// The records are read again after a write: the list is what Cloudflare has, not what was asked for.
fn after_write(st: &mut ZoneUi, sheet: Option<&ZoneSheet>, said: Said, cmds: &mut Vec<Cmd>) {
    st.said = said;
    st.beside.clear();
    if sheet.is_some() {
        cmds.push(Cmd::Close);
    }
    read_list(st, cmds);
}

/// Nothing was written: the sheet stays open and says why. A sheet that was closed meanwhile leaves it to the part.
fn not_written(st: &mut ZoneUi, sheet: Option<&ZoneSheet>, words: Words, cmds: &mut Vec<Cmd>) {
    if sheet.is_some() {
        say_in_sheet(words, cmds);
    } else {
        st.said = Said::NotDone(words);
    }
}

/// These addresses stand at the name: the sheet asks. A sheet that was closed meanwhile was the answer, and the part says that nothing was done.
fn ask_beside(st: &mut ZoneUi, sheet: Option<&ZoneSheet>, records: Vec<ZoneRecord>) {
    if sheet.is_some() {
        st.beside = records;
    } else {
        st.said = Said::NotDone(beside_left(&records));
    }
}

fn beside_left(records: &[ZoneRecord]) -> Words {
    Words::new("azworkspace-zone-beside-left").arg("records", lines(records))
}

fn may_not() -> Words {
    Words::new("azworkspace-zone-may-not")
}

fn unsure_delete(shown: &ZoneRecord) -> Words {
    Words::new("azworkspace-zone-unsure-delete").arg("record", line_of(shown))
}

fn blocked(records: &[ZoneRecord]) -> Words {
    Words::new("azworkspace-zone-blocked").arg("records", lines(records))
}

/// An answer comes in. `sheet` is the one of this screen that is open.
pub(crate) fn apply(st: &mut ZoneUi, sheet: Option<&ZoneSheet>, answer: Answer) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    st.doing = Doing::Nothing;
    match answer {
        Answer::Loaded(Ok(LoadEnd::Found(kept))) => {
            st.saved = Saved::There(kept);
            check(st, &mut cmds);
        }
        Answer::Loaded(Ok(LoadEnd::Nothing)) => st.saved = Saved::Missing,
        Answer::Loaded(Err(words)) => st.saved = Saved::Unreadable(words),
        Answer::CheckedTyped(result, token) => {
            // the field may hold another text by now
            if token_of(&st.token) == Ok(token.expose()) {
                st.checked = match result {
                    Ok(check) => Checked::Typed(check, token),
                    Err(words) => Checked::Failed(words),
                };
            }
        }
        Answer::CheckedSaved(result) => {
            st.checked = match result {
                Ok(check) => Checked::OfSaved(check),
                Err(words) => Checked::Failed(words),
            };
            read_list(st, &mut cmds);
        }
        Answer::Kept(Ok(kept)) => {
            st.token = Zeroizing::new(String::new());
            st.checked = match std::mem::take(&mut st.checked) {
                Checked::Typed(check, _) => Checked::OfSaved(check),
                other @ (Checked::NotYet | Checked::OfSaved(_) | Checked::Failed(_)) => other,
            };
            st.saved = Saved::There(kept);
            read_list(st, &mut cmds);
        }
        Answer::Kept(Err(words)) => st.said = Said::NotDone(words),
        Answer::Removed(Ok(())) => {
            st.saved = Saved::NotRead;
            st.checked = Checked::NotYet;
            st.records = Records::NotRead;
            st.said = Said::Done(Words::new("azworkspace-zone-token-removed"));
            // a token of the domain over it may be there too
            if let Some(domain) = st.open.clone() {
                job(st, Work::Load { domain }, &mut cmds);
            }
        }
        Answer::Removed(Err(words)) => st.said = Said::NotDone(words),
        Answer::Listed(Ok(list)) => st.records = Records::Shown(list),
        Answer::Listed(Err(words)) => st.records = Records::Failed(words),
        Answer::Added(wanted, end) => match end {
            Ok(AddEnd::Added(record)) => {
                right_is(st, Right::Yes);
                after_write(st, sheet, Said::Done(Words::new("azworkspace-zone-did-add").arg("record", line_of(&record))), &mut cmds);
            }
            Ok(AddEnd::AlreadyThere(record)) => after_write(st, sheet, Said::Done(Words::new("azworkspace-zone-did-there").arg("record", line_of(&record))), &mut cmds),
            Ok(AddEnd::Unsure) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-unsure").arg("record", new_line(&wanted))), &mut cmds),
            Ok(AddEnd::Blocked(records)) => not_written(st, sheet, blocked(&records), &mut cmds),
            Ok(AddEnd::Beside(records)) => ask_beside(st, sheet, records),
            Ok(AddEnd::MayNot) => {
                right_is(st, Right::No);
                not_written(st, sheet, may_not(), &mut cmds);
            }
            Err(words) => not_written(st, sheet, words, &mut cmds),
        },
        Answer::Changed(end) => match end {
            Ok(ChangeEnd::Changed(record)) => {
                right_is(st, Right::Yes);
                after_write(st, sheet, Said::Done(Words::new("azworkspace-zone-did-change").arg("record", line_of(&record))), &mut cmds);
            }
            Ok(ChangeEnd::Same) => not_written(st, sheet, Words::new("azworkspace-zone-did-same"), &mut cmds),
            Ok(ChangeEnd::Gone) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-gone")), &mut cmds),
            Ok(ChangeEnd::ChangedElsewhere(now)) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-elsewhere").arg("record", line_of(&now))), &mut cmds),
            Ok(ChangeEnd::OfCloudflare) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-of-cloudflare")), &mut cmds),
            Ok(ChangeEnd::Unsure) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-unsure-change")), &mut cmds),
            Ok(ChangeEnd::Blocked(records)) => not_written(st, sheet, blocked(&records), &mut cmds),
            Ok(ChangeEnd::Beside(records)) => ask_beside(st, sheet, records),
            Ok(ChangeEnd::MayNot) => {
                right_is(st, Right::No);
                not_written(st, sheet, may_not(), &mut cmds);
            }
            Err(words) => not_written(st, sheet, words, &mut cmds),
        },
        Answer::Deleted(shown, end) => match end {
            Ok(DeleteEnd::Deleted) => {
                right_is(st, Right::Yes);
                after_write(st, sheet, Said::Done(Words::new("azworkspace-zone-did-delete").arg("record", line_of(&shown))), &mut cmds);
            }
            Ok(DeleteEnd::Gone) => after_write(st, sheet, Said::Done(Words::new("azworkspace-zone-gone")), &mut cmds),
            Ok(DeleteEnd::ChangedElsewhere(now)) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-elsewhere").arg("record", line_of(&now))), &mut cmds),
            Ok(DeleteEnd::OfCloudflare) => after_write(st, sheet, Said::NotDone(Words::new("azworkspace-zone-of-cloudflare")), &mut cmds),
            Ok(DeleteEnd::MayNot) => {
                right_is(st, Right::No);
                not_written(st, sheet, may_not(), &mut cmds);
            }
            Ok(DeleteEnd::Unsure) => after_write(st, sheet, Said::NotDone(unsure_delete(&shown)), &mut cmds),
            Err(words) => not_written(st, sheet, words, &mut cmds),
        },
    }
    cmds
}

#[cfg(test)]
#[path = "ws_zone_test.rs"]
mod ws_zone_test;

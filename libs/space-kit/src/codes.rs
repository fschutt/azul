//! What becomes of a join code: whether it can still be used, who let somebody in with one, and the note that a second use leaves behind.
//!
//! A code works once. Whoever comes with it again is refused, and that can mean two things: the same person tried it on another device, or somebody else had
//! the code. Only the people of the account can tell. So the program that is refused leaves a **note** at `people/t/<id>.json`: when it was, signed with
//! the key that the code stands for. Nobody without the code can leave one, and there is one for each code: the last use. A changed program leaves none,
//! and so none is no proof that a code was used once only.

use azlin_seams::{DeviceId, Domain};
use azul_storage::{ops::list_all, Drive, Limit};
use serde::{Deserialize, Serialize};

use crate::{
    keys::{id16, SecretKeys},
    people::{InviteState, People},
    places::Kept,
    service::{check_empty, opened_code, Code, Host, Service},
    util::{b64, corrupt, hex, invalid, missing, now, of_the_drive, read, unb64, Result},
};

const NOTE_DOMAIN: Domain = Domain::new("azlin-space-kit-second-use-v1");
/// Where the notes are.
const NOTES: &str = "people/t/";
/// The most notes that are looked at: there are as many as codes that somebody came with twice.
const NOTES_MAX: usize = 100;
const NOTE_LIMIT: Limit = Limit::new("the note of a second use", 64 << 10);

/// How a join code stands, as the signed list of the members says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeState {
    /// A device can join with it.
    Open,
    /// A device has joined with it.
    Used,
    /// Somebody took it back, or whoever made it is gone.
    TakenBack,
    /// Its last day is over.
    Ended,
    /// It is a code of another account, or of none.
    NotOfThisAccount,
}

/// The code that a member came into the account with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedCode {
    /// The id of the member who made it; `None` when that one's device is not known any more.
    pub by: Option<String>,
    /// The last second in which it worked. Whether it was in time says the clock of whoever came: ask the own one, too.
    pub until: u64,
}

/// Somebody came with a code that was used already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondUse {
    /// The id of the code, for [`Service::forget_second_use`].
    pub id: String,
    /// The id of the member the code was made for.
    pub member: String,
    /// When it was, in seconds since 1970, by the clock of that device.
    pub at: u64,
}

/// The note, as it lies on the drive.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    v: u32,
    at: u64,
    sig: String,
}

fn note_key(id: &str) -> String {
    format!("{NOTES}{id}.json")
}

/// What a note signs.
fn signed(account: &str, id: &str, at: u64) -> Vec<u8> {
    format!("{account}|{id}|{at}").into_bytes()
}

fn state_of(people: &People, id: &DeviceId, now: u64) -> CodeState {
    let Some(invite) = people.invites.get(id) else { return CodeState::NotOfThisAccount };
    match (invite.state, invite.is_over(now)) {
        (InviteState::Used, _) => CodeState::Used,
        (InviteState::Open, false) => CodeState::Open,
        (InviteState::Open | InviteState::Closed, true) => CodeState::Ended,
        (InviteState::Closed, false) => CodeState::TakenBack,
    }
}

/// Says to the people of the account that somebody came with a code that was used before. For any other code nothing is said.
pub(crate) fn note_second_use(drive: &dyn Drive, people: &People, invite: &SecretKeys) -> Result<()> {
    let at = now();
    if state_of(people, &invite.id, at) != CodeState::Used {
        return Ok(());
    }
    let id = hex(invite.id.as_bytes());
    let sig = b64(&invite.sign(NOTE_DOMAIN, &signed(&hex(people.account.as_bytes()), &id, at))?);
    let note = serde_json::to_vec(&Note { v: 1, at, sig }).map_err(|e| corrupt("the note of a second use", e.to_string()))?;
    drive.put(&note_key(&id), &note)
}

impl Service {
    /// How `code` stands. It changes nothing, and needs no keys of the account.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no code, `NotFound` when there is no account in this place, `NotArrived` when only a part of one is there yet, and what
    /// the drive says.
    pub fn code_state(host: &Host, code: &str) -> Result<CodeState> {
        let Code { account, keys: invite, .. } = opened_code(code)?;
        let Some(people) = People::load(host.drive.as_ref(), Kept::default())? else {
            check_empty(host.drive.as_ref())?;
            return Err(missing("the account"));
        };
        if hex(people.account.as_bytes()) != account {
            return Ok(CodeState::NotOfThisAccount);
        }
        Ok(state_of(&people, &invite.id, now()))
    }

    /// The codes that somebody came with after a device had joined, while the member they were made for is one.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn second_uses(&self) -> Result<Vec<SecondUse>> {
        let drive = self.inner.host.drive.as_ref();
        let notes = list_all(drive, NOTES)?;
        let people = self.inner.people()?;
        let account = hex(people.account.as_bytes());
        let mut out = Vec::new();
        for object in notes {
            let Some(id) = object.key.strip_prefix(NOTES).and_then(|key| key.strip_suffix(".json")) else { continue };
            let Ok(device) = id16("a join code", id).map(DeviceId::from_bytes) else { continue };
            let Some(invite) = people.invites.get(&device) else { continue };
            if invite.state != InviteState::Used || !people.is_member(&invite.member, people.next) || out.len() == NOTES_MAX {
                continue;
            }
            let note = match read(drive, &object.key, NOTE_LIMIT) {
                Ok(Some(bytes)) => serde_json::from_slice::<Note>(&bytes),
                // Somebody has read it meanwhile.
                Ok(None) => continue,
                Err(e) if of_the_drive(&e) => return Err(e),
                // One that somebody made too long hides no other one.
                Err(_) => continue,
            };
            // The same for one that is none.
            let Ok(note) = note else { continue };
            let is_signed = unb64("a note", &note.sig).and_then(|sig| invite.keys.verify("a note", NOTE_DOMAIN, &signed(&account, id, note.at), &sig)).is_ok();
            if note.v == 1 && is_signed {
                out.push(SecondUse { id: id.to_string(), member: hex(invite.member.as_bytes()), at: note.at });
            }
        }
        Ok(out)
    }

    /// Takes the note of the code `id` away: somebody has read it.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no id, and what the drive says.
    pub fn forget_second_use(&self, id: &str) -> Result<()> {
        let id = id16("a join code", id).map_err(|_| invalid("the id of an invitation has 32 hex digits"))?;
        self.inner.host.drive.delete(&note_key(&hex(&id)))
    }

    /// The code that `member` (an id) came into the account with. `None` for whoever made the account, for somebody who has not come, and for an id that
    /// is nobody's.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn came_with(&self, member: &str) -> Result<Option<UsedCode>> {
        let people = self.inner.people()?;
        let first = people.invites.values().filter(|invite| invite.state == InviteState::Used && hex(invite.member.as_bytes()) == member).min_by_key(|invite| invite.seq);
        let maker = |device: &DeviceId| people.devices.get(device).map(|device| hex(device.member.as_bytes()));
        Ok(first.map(|invite| UsedCode { by: maker(&invite.by), until: invite.until }))
    }

    /// The names of the members who were invited, never came, and whose last code is over by its last day.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn ran_out(&self) -> Result<Vec<String>> {
        let people = self.inner.people()?;
        let now = now();
        let mut last = std::collections::BTreeMap::new();
        for (id, invite) in &people.invites {
            let newest = last.entry(invite.member).or_insert((invite.seq, id));
            if invite.seq > newest.0 {
                *newest = (invite.seq, id);
            }
        }
        let has_come = |member| people.devices.values().any(|device| device.member == member);
        last.into_iter()
            .filter(|(member, (_, id))| !has_come(*member) && state_of(&people, id, now) == CodeState::Ended)
            .map(|(member, _)| self.inner.name_of(&people, &member))
            .collect()
    }
}

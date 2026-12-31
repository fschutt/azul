//! Somebody comes into the account of another person, because she was invited.
//!
//! What the one who has invited her does is in [`people`](super::people). Three texts go back and forth. Between two of them can lie a day, so
//! everything that was drawn here is in the keychain before anybody else hears of it, and the program can end in between.

use std::{fmt, sync::Arc};

use azlin_client::{
    enroll::{paper_text, Invitation, NewPerson, OwnDevice, PersonStands, Welcome},
    first::{AccountAddress, PersonAddress},
    Client, ClientVersion, NotDone,
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{MemberId, OsEntropy};
use azlin_session::Ended;
use azlin_teamlog::Role;
use azul_storage::runtime::block_on;
use zeroize::Zeroizing;

use super::{
    after_restore,
    change::may_be_there,
    fault::{Fault, NotByInvitation},
    folder::{here, AccountFolder, Here},
    join::{first_credential, Shown},
    this_device::ThisDevice,
};

/// Somebody who was invited and is not in the account yet, or of whom this computer does not know whether she is.
///
/// 1. [`PersonComing::begin`] with the line that she got. The program shows her [`PersonComing::asks`], and she says yes to it.
/// 2. [`PersonComing::paper`]: she prints it. Without it nobody can bring her back when this computer is lost.
/// 3. [`PersonComing::shown`]: she sends the answer to whoever has invited her, and reads the six words to him.
/// 4. [`PersonComing::comes`] with the text that she gets back.
pub struct PersonComing {
    folder: AccountFolder,
    address: AccountAddress,
    person: NewPerson,
}

impl fmt::Debug for PersonComing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PersonComing({})", self.address.account)
    }
}

/// Somebody who is in.
#[derive(Debug)]
pub struct CameIn {
    pub device: ThisDevice,
    pub role: Role,
    /// Who has let her in, by the signed log. The line could not say it: whoever writes a line can put any name there. The name is in
    /// [`ThisDevice::names`].
    pub let_in_by: Option<MemberId>,
}

impl PersonComing {
    /// Draws the keys of the person and of this computer and writes them down, or takes those that an earlier try with the same line has left.
    /// Nothing is sent.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`]: this folder belongs to somebody already. [`NotByInvitation::Another`]: an earlier invitation into the same account was
    /// begun here. It ends with [`PersonComing::gives_up`], and then the new one can begin.
    pub fn begin(folder: &AccountFolder, line: &PersonAddress) -> Result<PersonComing, Fault> {
        let asks = Invitation::read(line).map_err(NotByInvitation::Line)?;
        let draw = || Ok(NewPerson::draw(asks.clone(), &mut OsEntropy)?.to_secret_bytes());
        let kept = folder.begin_person(line.account, draw)?;
        let person = NewPerson::from_secret_bytes(&kept)?;
        if *person.invitation() != asks {
            return Err(NotByInvitation::Another.into());
        }
        Ok(PersonComing {
            folder: folder.clone(),
            address: line.account,
            person,
        })
    }

    /// Goes on with the invitation that was begun in this folder, for a program that was started again.
    ///
    /// # Errors
    ///
    /// [`Fault::NoAccount`]: none was begun here.
    pub fn goes_on(folder: &AccountFolder) -> Result<PersonComing, Fault> {
        let address = match here(folder)? {
            Here::Coming(address) => address,
            Here::Nobody => return Err(Fault::NoAccount),
            Here::Opening(_) | Here::LetIn(_) | Here::Back(_) | Here::In(_) => {
                return Err(Fault::HasAccount)
            }
        };
        // The keys are there since the first day. When they are gone, other ones would have other words.
        let kept = folder.begin_person(address, || Err(Fault::HalfOpened))?;
        Ok(PersonComing {
            folder: folder.clone(),
            address,
            person: NewPerson::from_secret_bytes(&kept)?,
        })
    }

    /// Into which account of which storage she comes.
    #[must_use]
    pub const fn address(&self) -> &AccountAddress {
        &self.address
    }

    /// What she says yes to: the role, and the key of the company when a company can open her files. It has a secret in it, so a program shows
    /// single parts of it.
    #[must_use]
    pub const fn asks(&self) -> &Invitation {
        self.person.invitation()
    }

    /// The answer for whoever has invited her, and the six words that she reads to him. The answer is no secret.
    ///
    /// # Errors
    ///
    /// The keys are longer than those of today.
    pub fn shown(&self) -> Result<Shown, Fault> {
        let answer = self.person.answer().map_err(too_long)?;
        Ok(Shown {
            code: answer.squares().map_err(too_long)?.join("\n"),
            words: answer.words().to_string(),
        })
    }

    /// The text of her paper. Whoever has it can come into the account as her within two days.
    #[must_use]
    pub fn paper(&self) -> Zeroizing<String> {
        let member = self.person.invitation().member;
        paper_text(&self.address, &member, self.person.paper())
    }

    /// Comes in with the text that she got back. It takes a second and 512 MB, because the code of her paper is made slow to guess.
    ///
    /// When the answer of the servers gets lost, the same call with the same text goes on: a sign-in finds out whether the servers have her.
    ///
    /// `client` was started in the folder of `folder` ([`client_folder`](super::client_folder)) for the storage of the line.
    ///
    /// # Errors
    ///
    /// [`NotByInvitation::NotComing`]: the text is for somebody else. [`NotByInvitation::TooOld`]: somebody has changed the account since it was
    /// made. She sends the same answer again and gets another text, and nobody has to read words for it.
    pub fn comes(
        &self,
        text: &str,
        client: Arc<Client>,
        version: ClientVersion,
    ) -> Result<CameIn, Fault> {
        let welcome = Welcome::from_text(text).map_err(NotByInvitation::Text)?;
        let change = self.person.change(&welcome, WayForm::One, &mut OsEntropy);
        let change = change.map_err(NotByInvitation::NotComing)?;
        let sent = block_on(client.add_to_team(self.person.ask(), &change))?;
        let device = self.as_itself(Arc::clone(&client), version)?;
        let is_known = match &sent {
            // The server that is asked next can be a moment behind the one that took the entry.
            Ok(_) | Err(NotDone::Unknown(_)) => first_credential(&device),
            // She can have been in before this call.
            Err(_) => device.renew(),
        };
        match (is_known, sent) {
            (Ok(()), _) => {}
            // The servers do not know this computer, so the first answer says why.
            (Err(Fault::SignedOut(Ended::NotKnown)), Err(why)) => {
                let too_old = || after_restore::too_old(&client, &welcome.behind);
                return Err(not_taken(why, too_old));
            }
            (Err(why), _) => return Err(why),
        }

        // What the log says counts, and not the word of one server.
        let (team, now) = (device.team()?, device.now()?);
        let (role, let_in_by) = match self.person.stands(&team.at(now), &welcome.by, now) {
            PersonStands::In { role, let_in_by } => (role, let_in_by),
            why @ (PersonStands::NotThere | PersonStands::Out | PersonStands::OtherKeys) => {
                return Err(NotByInvitation::NotIn(why).into())
            }
        };
        let spaces = match device.spaces_beside(&[]) {
            Ok(spaces) => spaces,
            Err(alarm) if alarm.is_alarm() => return Err(alarm),
            // Mostly there is none yet: somebody shares one with her when she is in. `ThisDevice::look_for_spaces` asks again.
            Err(_the_storage_is_silent) => Vec::new(),
        };
        let own = (device.own(), self.person.invitation().member);
        self.folder.is_in(self.address, own, spaces)?;
        Ok(CameIn {
            device,
            role,
            let_in_by,
        })
    }

    /// Forgets this invitation and the keys that were drawn for it, so that the folder is free. The paper of [`PersonComing::paper`] is worth
    /// nothing afterwards.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`]: the servers know this computer, so she is in, and [`PersonComing::comes`] ends it well. When no server answers,
    /// nothing is forgotten.
    pub fn gives_up(self, client: Arc<Client>, version: ClientVersion) -> Result<(), Fault> {
        match self.as_itself(client, version)?.renew() {
            Err(Fault::SignedOut(Ended::NotKnown)) => self.folder.forgets_person(&self.address),
            Ok(()) | Err(Fault::Waits { .. }) => Err(Fault::HasAccount),
            Err(why) => Err(why),
        }
    }

    fn as_itself(&self, client: Arc<Client>, version: ClientVersion) -> Result<ThisDevice, Fault> {
        let own = OwnDevice::from_secret_bytes(&self.person.first_device().to_secret_bytes())?;
        ThisDevice::of(&self.folder, self.address, client, version, own)
    }
}

/// Why the servers did not take the entry of somebody whom they do not know. `too_old` asks them why the place that her text names is taken.
fn not_taken(why: NotDone, too_old: impl FnOnce() -> NotByInvitation) -> Fault {
    match why {
        // Whether they have it, nobody knows. The same text can be sent again.
        NotDone::Unknown(_) => why.into(),
        // Another entry stands at the place that the text names.
        why if may_be_there(&why) => too_old().into(),
        why => why.into(),
    }
}

fn too_long(why: impl fmt::Display) -> Fault {
    Fault::Computer(why.to_string())
}

#[cfg(test)]
#[path = "coming_test.rs"]
mod coming_test;

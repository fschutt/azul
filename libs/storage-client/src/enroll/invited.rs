//! Coming into an account as the person who was invited. What the one who invites does is in [`invite`](super::invite).

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use azlin_keys::strong::{
    person::{make_missing, Older, Person, PersonDevice, PersonKey},
    recovery::{
        SetNumber, StandingWays, StrongCode, WayForm, WayKeys, WayOwner, WayPublic, WaySet,
    },
    KeyBundle, Signer as SealedBy,
};
use azlin_regbase::{CosignedBy, Cosigner};
use azlin_seams::{AccountId, DeviceId, Entropy, Epoch, KeyId, MemberId, Stamp};
use azlin_teamlog::{DeviceState, MemberState, Op, PublicKeys, Role, Signer, TeamState, TooLong};
use azlin_wire::{
    values::{List, Setting},
    verbs::{Adding, TeamChange, TeamLogAppend},
};
use azul_crypto::{kem::KemPublic, policy::Policy};
use zeroize::Zeroizing;

use super::{
    answer::{Answer, Welcome},
    entry::{sign_all, NoEntry, Spot},
    invite::Invitation,
    own_keys::{behind_hash, public_of, read_seeds, with_hash, Kept, NoKeys, OwnDevice, SEEDS},
    person::{change_of, strong_of, way_for_log},
};

/// The letters of a code, with the hyphens between its 13 groups.
const PAPER: usize = 13 * 4 + 12;

/// The domain of the hash over what is kept.
const KEPT_DOMAIN: &str = "azlin-new-person-kept-v1";

/// What is kept, without the invitation at its end: its length differs.
const BEFORE_INVITATION: usize = AccountId::LEN + OwnDevice::KEPT + SEEDS + PAPER;

/// Somebody who was invited and is not in the account yet, or of whom this device does not know whether he is.
///
/// Between his answer and the line that lets him in can lie a day. So the program writes all of it down **before** it shows the answer
/// ([`NewPerson::to_secret_bytes`]). With other keys he would have to read six other words aloud.
///
/// He gets a paper with a code of his own, like everybody who opens an account.
pub struct NewPerson {
    invitation: Invitation,
    first: OwnDevice,
    person: KeyBundle,
    person_public: PublicKeys,
    paper: StrongCode,
}

/// Why this person does not come in with this line. Nothing was sent.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotComing {
    /// The line is for another person, or for keys that this device had before.
    #[error("this line lets somebody else in")]
    OtherPerson,
    /// The line has another recovery key than the invitation, or it has one and the invitation had none. Whoever has it could open the
    /// files of this person, and she has never said yes to it.
    #[error("this line names another company than the invitation")]
    OtherCompany,
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

/// How the person stands in the log of the account that he wants to come into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonStands {
    /// He is in.
    In {
        /// His role now. An owner can have changed it since the invitation.
        role: Role,
        /// The person whose device has let him in, when the log still has this device. The program shows her name out of the log.
        let_in_by: Option<MemberId>,
    },
    /// No entry with him, or only the invitation.
    NotThere,
    /// He was in and was taken out, or the invitation was taken back.
    Out,
    /// Somebody is in under his number, with other keys. Somebody else has used the invitation, and that was not this person.
    OtherKeys,
}

impl NewPerson {
    /// Draws the keys of the person and of this device, and the code for his paper.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(invitation: Invitation, ent: &mut dyn Entropy) -> Result<NewPerson, NoKeys> {
        let first = OwnDevice::draw(ent)?;
        let person = KeyBundle::generate(ent)?;
        let paper = StrongCode::generate(ent)?;
        NewPerson::of(invitation, first, person, paper)
    }

    fn of(
        invitation: Invitation,
        first: OwnDevice,
        person: KeyBundle,
        paper: StrongCode,
    ) -> Result<NewPerson, NoKeys> {
        Ok(NewPerson {
            person_public: public_of(&person)?,
            invitation,
            first,
            person,
            paper,
        })
    }

    #[must_use]
    pub const fn invitation(&self) -> &Invitation {
        &self.invitation
    }

    #[must_use]
    pub const fn first_device(&self) -> &OwnDevice {
        &self.first
    }

    /// The keys of the person. Everything that he can open is sealed to them.
    #[must_use]
    pub const fn person(&self) -> &KeyBundle {
        &self.person
    }

    /// The code that he prints or writes down. Whoever has it can come into the account as him in two days.
    #[must_use]
    pub const fn paper(&self) -> &StrongCode {
        &self.paper
    }

    /// What the one who has invited him gets, over any way. The screen shows the six words of it.
    ///
    /// # Errors
    ///
    /// The keys are longer than those of today.
    pub fn answer(&self) -> Result<Answer, TooLong> {
        let device = (self.first.id(), self.first.public().clone());
        Answer::new(self.invitation.clone(), device, self.person_public.clone())
    }

    /// The question that goes with [`NewPerson::change`].
    #[must_use]
    pub const fn ask(&self) -> TeamLogAppend {
        TeamLogAppend {
            adding: Adding::Invited {
                account: self.invitation.account,
                member: self.invitation.member,
            },
        }
    }

    /// The change with which he comes in: his first entry with both signatures, his ways back, and his key sealed to this device, to his
    /// paper, and to the company when his invitation has named one.
    ///
    /// With the same line the same entries come out, so a server that has taken them and is asked again answers "already". It takes about
    /// a second and 512 MB, because the keys of the paper are made slowly on purpose.
    ///
    /// # Errors
    ///
    /// See [`NotComing`].
    pub fn change(
        &self,
        welcome: &Welcome,
        form: WayForm,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NotComing> {
        let Invitation {
            account, member, ..
        } = self.invitation;
        if (welcome.member, welcome.device) != (member, self.first.id()) {
            return Err(NotComing::OtherPerson);
        }
        let company = self.company_in(welcome)?;
        let policy = Policy::strongest().at(welcome.at.as_secs());
        let owner = WayOwner { account, member };
        let paper = WayKeys::of_code(&policy, &self.paper, &owner, form)
            .and_then(|keys| keys.public())
            .map_err(|why| NoEntry::from(NoKeys::from(why)))?;
        let entries = self.entries(welcome, &paper, ent)?;
        let person = self.as_person(paper, company).map_err(NoEntry::from)?;
        let device = self.first.id();
        let keys = self.first.strong().map_err(NoEntry::from)?;
        let signer = SealedBy {
            device: &device,
            keys: &keys,
        };
        let stored = BTreeSet::new();
        let envelopes = make_missing(
            &policy,
            &person,
            &self.person,
            Older::First,
            &stored,
            &signer,
            ent,
        )
        .map_err(|why| NoEntry::from(NoKeys::from(why)))?;
        Ok(change_of(entries, envelopes, &person, Setting::Unset)?)
    }

    /// The key of the company in the line, when the invitation has named it.
    fn company_in(&self, welcome: &Welcome) -> Result<Option<KemPublic>, NotComing> {
        let named = self.invitation.company;
        let key = welcome.company.as_ref().map(|key| KemPublic {
            suite: key.suite(),
            bytes: key.keys().to_vec(),
        });
        if key.as_ref().map(KeyId::of_kem) == named {
            Ok(key)
        } else {
            Err(NotComing::OtherCompany)
        }
    }

    /// The two entries, signed by this device, and under the first one also the signature out of the line.
    fn entries(
        &self,
        welcome: &Welcome,
        paper: &WayPublic,
        ent: &mut dyn Entropy,
    ) -> Result<Vec<azlin_wire::verbs::TeamEntry>, NoEntry> {
        let ways = Op::RecoverySet {
            member: self.invitation.member,
            number: Epoch::FIRST,
            ways: BTreeMap::from([way_for_log(paper)?]),
        };
        let key = self.first.signing_key()?;
        let mut entries = sign_all(
            Spot::behind(self.invitation.account, &welcome.behind)?,
            (Signer::Device(self.first.id()), &key),
            welcome.at,
            vec![self.answer()?.joins(), ways],
            ent,
        )?;
        let beside = Cosigner {
            by: CosignedBy::Device { device: welcome.by },
            signatures: welcome.signatures.clone(),
        };
        if let Some(joins) = entries.first_mut() {
            joins.cosigners = List::new(vec![beside]).ok_or(TooLong)?;
        }
        Ok(entries)
    }

    /// The person as the log has him after the change.
    fn as_person(&self, paper: WayPublic, company: Option<KemPublic>) -> Result<Person, NoKeys> {
        let ways = WaySet::new(SetNumber(Epoch::FIRST.get()), vec![paper])?;
        Ok(Person {
            member: self.invitation.member,
            key: PersonKey {
                epoch: Epoch::FIRST,
                keys: strong_of(&self.person_public)?,
            },
            devices: vec![PersonDevice {
                device: self.first.id(),
                kem: strong_of(self.first.public())?.kem,
            }],
            ways: StandingWays::new(ways, Vec::new())?,
            company,
        })
    }

    /// How this person stands in the log. `by` is the device that the line has named ([`Welcome::by`]).
    ///
    /// Whoever read the log has begun with an empty one of this account, so its first entry fits the number in the invitation
    /// (`azlin_teamlog::admit`): a server cannot show the log of another account.
    #[must_use]
    pub fn stands(&self, log: &TeamState, by: &DeviceId, now: Stamp) -> PersonStands {
        let Some(row) = log.member(&self.invitation.member) else {
            return PersonStands::NotThere;
        };
        match row.state {
            MemberState::Invited | MemberState::Pending => return PersonStands::NotThere,
            MemberState::Removed | MemberState::Suspended => return PersonStands::Out,
            MemberState::Active => {}
        }
        // The keys of the person can be newer ones by now, when he has come back with another device. The keys of a device stay.
        match log.device(&self.first.id()) {
            None => PersonStands::OtherKeys,
            Some(device)
                if device.keys != *self.first.public()
                    || device.member != self.invitation.member =>
            {
                PersonStands::OtherKeys
            }
            Some(device) => match device.state {
                state if state.is_active_at(now) => PersonStands::In {
                    role: row.role,
                    let_in_by: log.device(by).map(|device| device.member),
                },
                DeviceState::Active | DeviceState::Pending { .. } | DeviceState::Revoked => {
                    PersonStands::Out
                }
            },
        }
    }

    /// What the program keeps until the person is in. Whoever has these bytes can come in as him: they belong into the keyring of the
    /// system or into a file that only this person reads.
    #[must_use]
    pub fn to_secret_bytes(&self) -> Zeroizing<Vec<u8>> {
        let invitation = self.invitation.to_bytes();
        let mut body = Kept::with_room(BEFORE_INVITATION.saturating_add(invitation.len()));
        body.put(self.invitation.account.as_bytes());
        self.first.write(&mut body);
        body.put(self.person.to_plaintext().expose());
        body.put(self.paper.to_text().as_bytes());
        body.put(&invitation);
        with_hash(KEPT_DOMAIN, &body.done())
    }

    /// Reads what was kept.
    ///
    /// # Errors
    ///
    /// The bytes are not what [`NewPerson::to_secret_bytes`] wrote.
    pub fn from_secret_bytes(kept: &[u8]) -> Result<NewPerson, NoKeys> {
        let rest = behind_hash(KEPT_DOMAIN, kept)?;
        let (account, mut rest) = rest
            .split_first_chunk::<{ AccountId::LEN }>()
            .ok_or(NoKeys::Damaged)?;
        let first = OwnDevice::read(&mut rest)?;
        let person = read_seeds(&mut rest)?;
        let (paper, invitation) = rest.split_at_checked(PAPER).ok_or(NoKeys::Damaged)?;
        let paper = std::str::from_utf8(paper).map_err(|_| NoKeys::Damaged)?;
        let invitation = Invitation::from_bytes(AccountId::from_bytes(*account), invitation)
            .map_err(|_| NoKeys::Damaged)?;
        NewPerson::of(invitation, first, person, StrongCode::parse(paper)?)
    }
}

impl fmt::Debug for NewPerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NewPerson({}, ***)", self.invitation.member)
    }
}

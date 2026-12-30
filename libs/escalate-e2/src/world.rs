//! The people of a story: Anna, those who stand above her, and a friend who may do nothing for her.
//! Everything that they have was made by entries of the log, and all of it counts when a story begins.

use std::collections::{BTreeMap, BTreeSet};

use azlin_policy::AdminQuorum;
use azlin_regbase::{new_key_suite, SignerPublic, Way};
use azlin_seams::{AccountKind, Epoch, MemberId, MemberKind, Span};
use azlin_teamlog::{
    invite_hash, InviteSecret, MemberState, NextMemberKeys, Op, Role, TrustedKeys, WayKeys,
};
use azul_crypto::sig::{sig_keygen, SigningKeys};
use azul_crypto::Rng as _;

use crate::account::{add, Account, Draft};
use crate::people::{cards, Card, Device, Dice, Keys, OpenWay, Paper, Passkey};
use crate::Fault;

/// Who Anna is in the account of a story.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnnaIs {
    /// The only person in it.
    Alone,
    /// One of two owners. The other one is Bob.
    OneOfTwoOwners,
    /// The only owner. Dora and Emil are admins.
    OwnerWithAdmins,
    /// Somebody who works there. Carl is the owner, Dora and Emil are admins, and the rule of the account asks
    /// for two of them.
    Colleague,
}

/// Which devices Anna has when the story begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Has {
    /// One laptop.
    OnlyALaptop,
    /// A laptop and a phone.
    LaptopAndPhone,
}

/// A person with one device and a passkey.
pub struct Someone {
    /// The id in the account.
    pub id: MemberId,
    /// The device.
    pub device: Device,
    /// The finger.
    pub passkey: Passkey,
    /// The code, at home in a drawer.
    pub paper: Paper,
    /// The cards of the contacts.
    pub cards: [Card; 3],
}

impl Someone {
    /// Two of the three contacts put their cards together.
    pub fn two_cards(&self) -> Result<OpenWay, Fault> {
        let [first, second, _] = &self.cards;
        crate::people::read_cards(&[first, second])
    }
}

/// Everybody in the account.
pub struct People {
    /// Anna. Her device is the laptop.
    pub anna: Someone,
    /// Her phone, when she has one.
    pub phone: Option<Device>,
    /// The other owners and admins, the owners first.
    pub others: Vec<Someone>,
    /// A colleague without any special right. Nobody is one while Anna is alone.
    pub friend: Option<Someone>,
}

impl People {
    /// Anna's phone.
    pub fn phone(&self) -> Result<&Device, Fault> {
        self.phone
            .as_ref()
            .ok_or_else(|| Fault::new("Anna has no phone in this story"))
    }

    /// The other owner or admin with this number. In the story of two owners 0 is Bob; for the colleague
    /// 0 is Carl, 1 is Dora and 2 is Emil; for the owner with admins 0 is Dora and 1 is Emil.
    pub fn other(&self, number: usize) -> Result<&Someone, Fault> {
        self.others
            .get(number)
            .ok_or_else(|| Fault(format!("there is no other admin {number} in this story")))
    }

    /// The friend.
    pub fn friend(&self) -> Result<&Someone, Fault> {
        self.friend
            .as_ref()
            .ok_or_else(|| Fault::new("Anna has no colleague in this story"))
    }

    /// All devices that Anna has at the beginning.
    #[must_use]
    pub fn devices_of_anna(&self) -> Vec<&Device> {
        std::iter::once(&self.anna.device)
            .chain(&self.phone)
            .collect()
    }
}

/// An account and its people. `number` decides all random bytes of the story, so each run is the same.
pub fn team(anna_is: AnnaIs, has: Has, number: u64) -> Result<(Account, People), Fault> {
    team_that_trusts(anna_is, has, number, AccountKind::Team, Vec::new())
}

/// The same, in this kind of account and with these keys of the service for payments.
pub fn team_that_trusts(
    anna_is: AnnaIs,
    has: Has,
    number: u64,
    kind: AccountKind,
    payments: Vec<SignerPublic>,
) -> Result<(Account, People), Fault> {
    let mut dice = Dice::new(number);
    let first = MemberId::generate(dice.entropy()).map_err(Fault::at("the id of a person"))?;
    let person = Keys::draw(&mut dice)?;
    let (mut account, device) =
        Account::open(kind, first, &person, dice, TrustedKeys::new(payments))?;
    let opener = settles(&mut account, first, device)?;
    account.passes(Span::days(2))?;

    // Whoever opened the account lets the others in.
    let (anna, others, friend) = match anna_is {
        AnnaIs::Alone => (opener, Vec::new(), None),
        AnnaIs::OneOfTwoOwners => {
            let bob = joins(&mut account, &opener, Role::Owner)?;
            let friend = joins(&mut account, &opener, Role::Member)?;
            (opener, vec![bob], Some(friend))
        }
        AnnaIs::OwnerWithAdmins => {
            let dora = joins(&mut account, &opener, Role::Admin)?;
            let emil = joins(&mut account, &opener, Role::Admin)?;
            let friend = joins(&mut account, &opener, Role::Member)?;
            (opener, vec![dora, emil], Some(friend))
        }
        AnnaIs::Colleague => {
            let anna = joins(&mut account, &opener, Role::Member)?;
            let dora = joins(&mut account, &opener, Role::Admin)?;
            let emil = joins(&mut account, &opener, Role::Admin)?;
            let friend = joins(&mut account, &opener, Role::Member)?;
            let two = Op::AdminQuorumSet {
                quorum: AdminQuorum::new(2).map_err(Fault::at("two people"))?,
            };
            let draft = Draft::new(&opener.device, two).seen_by(&opener.passkey);
            account.takes("two admins for everything that matters", draft)?;
            (anna, vec![opener, dora, emil], Some(friend))
        }
    };
    let phone = match has {
        Has::OnlyALaptop => None,
        Has::LaptopAndPhone => {
            let phone = Device::draw(anna.id, account.dice())?;
            let draft = Draft::new(&anna.device, add(&phone)).seen_by(&anna.passkey);
            account.takes("Anna lets her phone in", draft)?;
            Some(phone)
        }
    };
    // Everything above counts, and nobody is new in a role.
    account.passes(Span::days(60))?;
    let people = People {
        anna,
        phone,
        others,
        friend,
    };
    Ok((account, people))
}

/// A new set of ways: a paper and three cards, and the order that names them.
pub struct NewSet {
    /// The paper.
    pub paper: Paper,
    /// The cards.
    pub cards: [Card; 3],
    /// The order. A device of the person signs it.
    pub order: Op,
}

/// Prints a new paper and new cards for this person.
pub fn new_set(account: &mut Account, member: MemberId) -> Result<NewSet, Fault> {
    let number = match account.newest_number(&member) {
        None => Epoch::FIRST,
        Some(newest) => newest.next().ok_or_else(|| Fault::new("the last number"))?,
    };
    let owner = account.number();
    let paper = Paper::print(owner, member, account.dice())?;
    let (cards, contacts) = cards(owner, member, account.dice())?;
    let code = paper.typed()?;
    let ways = [&code, &contacts]
        .into_iter()
        .map(|way: &OpenWay| Ok((way.way(), way.public()?)))
        .collect::<Result<BTreeMap<Way, WayKeys>, Fault>>()?;
    Ok(NewSet {
        paper,
        cards,
        order: Op::RecoverySet {
            member,
            number,
            ways,
        },
    })
}

impl Account {
    /// The highest number of a set of ways of this person, those that wait among them.
    #[must_use]
    pub fn newest_number(&self, member: &MemberId) -> Option<Epoch> {
        let waiting = self.state().waiting().filter_map(|row| match &row.order {
            Op::RecoverySet {
                member: whose,
                number,
                ..
            } if whose == member => Some(*number),
            _ => None,
        });
        waiting.chain(self.set_that_counts(member)).max()
    }

    /// Whether this person is an owner now.
    #[must_use]
    pub fn is_owner(&self, member: &MemberId) -> bool {
        self.state()
            .member(member)
            .is_some_and(|found| found.role == Role::Owner && found.state == MemberState::Active)
    }
}

/// The next key of a person.
pub fn next_key(account: &mut Account, member: MemberId) -> Result<Op, Fault> {
    let now = account
        .state()
        .member(&member)
        .ok_or_else(|| Fault::new("nobody has this id"))?
        .key_epoch;
    let epoch = now.next().ok_or_else(|| Fault::new("the last number"))?;
    let keys = Keys::draw(account.dice())?.public;
    Ok(Op::MemberRekey {
        member,
        keys: NextMemberKeys { epoch, keys },
    })
}

/// The first things that a person does with the first device: a paper, cards for the contacts, a passkey.
pub fn settles(account: &mut Account, member: MemberId, device: Device) -> Result<Someone, Fault> {
    let set = new_set(account, member)?;
    account.takes("the first ways back", Draft::new(&device, set.order))?;
    let passkey = Passkey::draw(account.dice())?;
    let list = Op::PasskeysSet {
        member,
        passkeys: BTreeMap::from([passkey.listed()?]),
    };
    account.takes("the first passkey", Draft::new(&device, list))?;
    Ok(Someone {
        id: member,
        device,
        passkey,
        paper: set.paper,
        cards: set.cards,
    })
}

/// Somebody comes into the account, invited by `host`, and gets this role. Two days later the passkey counts.
pub fn joins(account: &mut Account, host: &Someone, role: Role) -> Result<Someone, Fault> {
    let member =
        MemberId::generate(account.dice().entropy()).map_err(Fault::at("the id of a person"))?;
    let device = Device::draw(member, account.dice())?;
    let person = Keys::draw(account.dice())?;
    let mut secret = [0; 32];
    account
        .dice()
        .fill(&mut secret)
        .map_err(Fault::at("the secret of an invitation"))?;
    let secret = InviteSecret(secret);
    let (invited_as, later) = match role {
        Role::Guest => (Role::Guest, None),
        Role::Member => (Role::Member, None),
        Role::Owner | Role::Admin | Role::GroupAdmin | Role::Helpdesk => (Role::Member, Some(role)),
    };
    let invited = Op::MemberInvite {
        member,
        kind: MemberKind::Person,
        role: invited_as,
        invite_hash: invite_hash(&secret),
        groups: BTreeSet::new(),
        app: None,
    };
    let draft = Draft::new(&host.device, invited).seen_by(&host.passkey);
    account.takes("an invitation", draft)?;
    let joined = Op::MemberJoin {
        member,
        device: device.id,
        member_keys: person.public,
        device_keys: device.keys.public.clone(),
        secret,
    };
    let draft = Draft::new(&device, joined).with(&host.device);
    account.takes("somebody joins", draft)?;
    let someone = settles(account, member, device)?;
    if let Some(role) = later {
        let order = Op::MemberRole {
            member,
            role,
            admin_scope: None,
        };
        let draft = Draft::new(&host.device, order).seen_by(&host.passkey);
        account.takes("a role", draft)?;
    }
    account.passes(Span::days(2))?;
    Ok(someone)
}

/// The signing keys of a service, as the operator of the storage has them.
pub fn service_key(dice: &mut Dice) -> Result<(SignerPublic, SigningKeys), Fault> {
    let suite = new_key_suite();
    let (public, secret) = sig_keygen(suite, dice).map_err(Fault::at("a key of a service"))?;
    let public =
        SignerPublic::new(suite, &public.to_bytes()).map_err(Fault::at("a key of a service"))?;
    Ok((public, secret))
}

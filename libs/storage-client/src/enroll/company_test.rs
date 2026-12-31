//! A company in which several people give orders. Every entry here is a real one, signed with real keys.
//!
//! Anna opens the account on her phone and lets her laptop in. Bob and Carol come in with an invitation. Anna makes Bob an
//! admin, and Carol stays a member. Anna and Bob have a passkey in the list, Carol has none.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{strong::recovery::WayForm, SeededEntropy};
use azlin_regbase::{PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature};
use azlin_seams::{AccountId, AccountKind, ChainSeq, Hash48, MemberId, Stamp};
use azlin_teamlog::{Op, PasskeyKey, PasskeyParty, Role, TrustedKeys};
use azlin_wire::verbs::{TeamChange, TeamEntry, TeamRow, WrappedKey};
use azul_crypto::compat::{base64url_nopad, es256_signature_to_der, sha256, Es256Key};

use super::{
    rules::AdminOrder, Inside, InvitedAs, NewAccount, NewInvitation, NewPerson, OwnDevice,
    SeenAnswer,
};
use crate::{
    new_keys::names::{EntryNames, Name},
    signed_in::TeamLog,
};

pub(crate) const HOUR: u64 = 60 * 60;
pub(crate) const DAY: u64 = 24 * HOUR;

/// More than a week after Bob became an admin. From then on he counts in every order that an admin can give.
pub(crate) const LATER: u64 = 10 * DAY;

pub(crate) fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

pub(crate) fn drawn(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

/// What the servers have: the team log, and the envelopes that came with it.
pub(crate) struct Servers {
    account: AccountId,
    rows: Vec<TeamRow>,
    pub(crate) wraps: Vec<WrappedKey>,
}

impl Servers {
    pub(crate) fn take(&mut self, change: &TeamChange, time: Stamp) {
        self.take_entries(change.entries.as_slice(), time);
        self.wraps.extend_from_slice(change.keys.as_slice());
    }

    fn take_entries(&mut self, entries: &[TeamEntry], time: Stamp) {
        for entry in entries {
            let seq = ChainSeq::new(self.rows.len() as u64);
            let entry = entry.clone();
            self.rows.push(TeamRow { seq, time, entry });
        }
    }

    /// The team log, read to its end with a head that was signed at that time.
    pub(crate) fn log(&self, now: Stamp) -> TeamLog {
        let trusted = TrustedKeys::none().with_passkeys_of(PasskeyParty::of_our_apps());
        let mut log = TeamLog::new(self.account, trusted);
        log.take(&self.rows, now).unwrap();
        log
    }

    /// Reads the log on this device, and does something with it at once.
    pub(crate) fn read_on<T>(
        &self,
        device: &OwnDevice,
        now: Stamp,
        does: impl FnOnce(&Inside<'_>) -> T,
    ) -> T {
        does(&Inside::of(&self.log(now), device, now).unwrap())
    }

    /// The device signs these orders, and the servers take them.
    pub(crate) fn order(&mut self, device: &OwnDevice, orders: Vec<Op>, now: Stamp) {
        let signed = self.read_on(device, now, |inside| {
            inside.sign(orders, &mut drawn(90)).unwrap().entries
        });
        self.take_entries(&signed, now);
    }

    /// Somebody is invited, both compare the words, and he comes in.
    fn let_in(&mut self, device: &OwnDevice, seed: u64, now: Stamp) -> NewPerson {
        let new = NewInvitation::draw(InvitedAs::Member, BTreeSet::new(), &mut drawn(seed));
        let new = new.unwrap();
        let change = self.read_on(device, now, |inside| {
            new.change(inside, &mut drawn(seed + 1)).unwrap()
        });
        self.take(&change, now);

        let invitation = new.invitation(&self.log(now).at(now)).unwrap();
        let person = NewPerson::draw(invitation, &mut drawn(seed + 2)).unwrap();
        let answer = person.answer().unwrap().squares().unwrap().join("\n");
        let compared = SeenAnswer::from_text(&answer).unwrap().same_words();
        let welcome = self.read_on(device, now, |inside| {
            compared.welcome(inside, &mut drawn(seed + 3)).unwrap()
        });
        let comes = person.change(&welcome, WayForm::ForTests, &mut drawn(seed + 4));
        self.take(&comes.unwrap(), now);
        person
    }
}

/// See the head of this file.
pub(crate) struct Company {
    pub(crate) servers: Servers,
    pub(crate) anna: NewAccount,
    pub(crate) laptop: OwnDevice,
    pub(crate) bob: NewPerson,
    pub(crate) carol: NewPerson,
}

impl Company {
    /// The company at [`LATER`], when everything that waited counts.
    pub(crate) fn of(kind: AccountKind) -> Company {
        let who = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let anna = NewAccount::draw(kind, &who, at(0), &mut drawn(1)).unwrap();
        let mut servers = Servers {
            account: anna.account(),
            rows: Vec::new(),
            wraps: Vec::new(),
        };
        let first = anna.first_change(WayForm::ForTests, &mut drawn(2));
        servers.take(&first.unwrap(), at(0));
        let phone = anna.first_device();

        let laptop = OwnDevice::draw(&mut drawn(3)).unwrap();
        let comes = Op::DeviceAdd {
            member: anna.member(),
            device: laptop.id(),
            keys: laptop.public().clone(),
            note: None,
        };
        servers.order(phone, vec![comes], at(60));
        servers.order(phone, vec![ANNAS.is_listed_for(anna.member())], at(100));

        let bob = servers.let_in(phone, 10, at(200));
        let listed = BOBS.is_listed_for(bob.invitation().member);
        servers.order(bob.first_device(), vec![listed], at(210));
        let carol = servers.let_in(phone, 20, at(300));
        let admin = Op::MemberRole {
            member: bob.invitation().member,
            role: Role::Admin,
            admin_scope: None,
        };
        servers.order(phone, vec![admin], at(400));
        Company {
            servers,
            anna,
            laptop,
            bob,
            carol,
        }
    }

    pub(crate) fn phone(&self) -> &OwnDevice {
        self.anna.first_device()
    }

    pub(crate) fn bobs(&self) -> &OwnDevice {
        self.bob.first_device()
    }

    pub(crate) fn carols(&self) -> &OwnDevice {
        self.carol.first_device()
    }

    /// Anna's phone does something with the log that it has just read.
    pub(crate) fn on_the_phone<T>(&self, now: Stamp, does: impl FnOnce(&Inside<'_>) -> T) -> T {
        self.servers.read_on(self.phone(), now, does)
    }

    /// The order goes from Anna to Bob as a message. He reads it on his device and signs beside her.
    pub(crate) fn bob_signs(&self, order: &AdminOrder, now: Stamp) -> AdminOrder {
        let sent = order.for_another().unwrap();
        self.servers.read_on(self.bobs(), now, |inside| {
            let read = AdminOrder::read(inside, &sent).unwrap();
            assert_eq!(read.order(), order.order(), "he is shown what she signed");
            read.sign_beside(inside, &mut drawn(91)).unwrap()
        })
    }

    /// The servers take the order at this moment.
    pub(crate) fn takes(&mut self, order: &AdminOrder, now: Stamp) {
        let change = self.on_the_phone(now, |inside| order.change(inside).unwrap());
        self.servers.take(&change, now);
    }
}

/// A passkey. Its owner puts a finger on it whenever he is asked.
#[derive(Clone, Copy)]
pub(crate) struct Passkey(u8);

pub(crate) const ANNAS: Passkey = Passkey(1);
pub(crate) const BOBS: Passkey = Passkey(2);
/// It stands in no list.
pub(crate) const A_STRANGERS: Passkey = Passkey(3);

impl Passkey {
    fn key(self) -> Es256Key {
        Es256Key::from_secret(&[self.0; 32]).unwrap()
    }

    pub(crate) fn id(self) -> PasskeyId {
        PasskeyId::new(vec![0x50, self.0]).unwrap()
    }

    fn is_listed_for(self, member: MemberId) -> Op {
        /// `SubjectPublicKeyInfo` of a P-256 key, up to the point (RFC 5480).
        const BEFORE_THE_POINT: [u8; 26] = [
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        let key = [BEFORE_THE_POINT.as_slice(), self.key().public_sec1()].concat();
        Op::PasskeysSet {
            member,
            passkeys: BTreeMap::from([(self.id(), PasskeyKey::new(&key).unwrap())]),
        }
    }

    /// What the browser gives back when the program asks about this order.
    pub(crate) fn confirms(self, order: &AdminOrder) -> PasskeyProof {
        self.says_yes_to(&order.hash())
    }

    /// The same for anything else that is signed: the hash is what the passkey is asked about.
    pub(crate) fn says_yes_to(self, hash: &Hash48) -> PasskeyProof {
        /// The person was there, and the chip saw who it was.
        const VERIFIED: u8 = 0x05;
        let asked = base64url_nopad(hash.as_bytes());
        let client = format!(
            r#"{{"type":"webauthn.get","challenge":"{asked}","origin":"https://workspace.azlin.io","crossOrigin":false}}"#
        );
        let mut chip = sha256(b"azlin.io").to_vec();
        chip.push(VERIFIED);
        chip.extend_from_slice(&0_u32.to_be_bytes());
        let signed = [chip.as_slice(), &sha256(client.as_bytes())].concat();
        let signature = es256_signature_to_der(&self.key().sign(&signed).unwrap()).unwrap();
        PasskeyProof {
            passkey: self.id(),
            client_data: PasskeyDocument::new(client.into_bytes()).unwrap(),
            authenticator_data: PasskeyDocument::new(chip).unwrap(),
            signature: PasskeySignature::new(signature).unwrap(),
        }
    }
}

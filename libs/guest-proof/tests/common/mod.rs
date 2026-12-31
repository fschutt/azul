//! A folder that two companies share, and a phone that knows one of them only by what the storage shows.
#![allow(dead_code)]

use std::collections::BTreeMap;

use azlin_chain::{HeadPin, Restores, Running, Signed, TeamHead};
use azlin_guest_proof::testkit::{device, member, Company, Servers};
use azlin_guest_proof::{Account, Head, Keys, NoProof};
use azlin_known::Read;
use azlin_regbase::{document_verifier, Place};
use azlin_seams::{ChainSeq, Hash48, KeyId, RestoreEpoch, SpaceId, Span, Stamp};
use azlin_space_log::{Author, Home, Members, Position, Writer};
use azlin_spaces::{
    apply_stored, Actor, Authority, Due, EntryText, GrantRole, GrantTo, GuestsNow, HistoryMode,
    Judged, OtherTeam, Payer, RoleThen, SpaceKind, SpaceOp, SpaceState, ToAsk, Writers,
};
use azlin_teamlog::TeamState;
use azlin_wire::verbs::{MemberProof, WhoIs};

/// The question about device `n`.
pub fn whose(n: u8) -> WhoIs {
    WhoIs::Device { device: device(n) }
}

/// The question about member `n`.
pub fn who(n: u8) -> WhoIs {
    WhoIs::Member { member: member(n) }
}

/// Somebody who asks about the people of one other company.
pub struct Phone<'a> {
    servers: &'a Servers,
    pub pin: HeadPin,
    pub restores: Restores,
    pub knows: Account,
}

impl<'a> Phone<'a> {
    pub fn of(servers: &'a Servers, company: &Company) -> Phone<'a> {
        Phone {
            servers,
            pin: HeadPin::new(),
            restores: Restores::new(),
            knows: Account::new(company.account(), company.first_entry()),
        }
    }

    /// Asks an honest storage.
    pub fn asks(&mut self, company: &Company, who: &WhoIs) -> Result<(), NoProof> {
        let (head, proof) = company.answers(self.servers, who);
        self.takes(who, &head, &proof, company.now())
    }

    pub fn takes(
        &mut self,
        who: &WhoIs,
        head: &Signed<TeamHead>,
        proof: &MemberProof,
        now: Stamp,
    ) -> Result<(), NoProof> {
        let signatures = document_verifier();
        let keys = Keys {
            documents: self.servers.documents(),
            signatures: &signatures,
        };
        let how = Head::New {
            pin: &mut self.pin,
            known: &self.restores,
            now: self.servers.time(now),
            running: Running::since_the_start(Span::ZERO),
        };
        self.knows.take(who, head, proof, how, &keys)
    }
}

/// A folder of a company, with its member list.
pub struct Folder {
    list: SpaceState,
    last: Option<(ChainSeq, Hash48)>,
}

impl Folder {
    /// Member 1 of this company makes the folder and is its manager.
    pub fn of(ours: &Company) -> Folder {
        let mut folder = Folder {
            list: SpaceState::new(SpaceId::from_bytes([1; 16]), ours.account()),
            last: None,
        };
        let create = SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: member(1),
            key_id: KeyId::from_bytes([1; 32]),
        };
        folder.adds(ours, Authority::Creator, create);
        folder
    }

    fn adds(&mut self, ours: &Company, authority: Authority, op: SpaceOp) {
        let (seq, prev) = match self.last {
            Some((seq, hash)) => (seq.next().expect("a short list"), hash),
            None => (ChainSeq::MIN, Hash48::ZERO),
        };
        let text = EntryText {
            space: SpaceId::from_bytes([1; 16]),
            seq,
            prev,
            epoch: RestoreEpoch::new(0),
            signer: device(1),
            team: ours.place(),
            op,
        };
        let entry = text.signed(vec![1], Vec::new(), Vec::new());
        let entry = entry.expect("a short entry");
        let judged = Judged {
            by: Actor {
                account: ours.account(),
                member: member(1),
            },
            authority,
            counts_from: ours.now(),
            wait: None,
        };
        apply_stored(&mut self.list, &entry, &judged, ours.now()).expect("it was checked");
        self.last = Some((seq, entry.hash));
    }

    pub fn lets_in(&mut self, ours: &Company, to: GrantTo, role: GrantRole) {
        let grant = SpaceOp::Grant {
            to,
            role,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        self.adds(ours, Authority::Manager, grant);
    }

    /// Member `n` of the other company becomes an editor.
    pub fn lets_in_guest(&mut self, ours: &Company, theirs: &Company, n: u8) {
        let to = GrantTo::Guest {
            account: theirs.account(),
            member: member(n),
            first_entry: theirs.first_entry(),
            log: theirs.place(),
        };
        self.lets_in(ours, to, GrantRole::Editor);
    }

    /// The newest place of both lists.
    pub fn place(&self, ours: &Company) -> Position {
        let (seq, hash) = self.last.expect("a first entry");
        Position {
            space_chain: Place {
                seq,
                hash,
                restores: RestoreEpoch::ZERO,
            },
            team_log: ours.place(),
        }
    }

    /// Whether somebody may write, for a device that has these logs and these proofs.
    pub fn writer(
        &self,
        logs: &[&TeamState],
        others: &[&dyn OtherTeam],
        author: &Author,
        at: &Position,
        now: Stamp,
    ) -> Read<Writer> {
        self.lists(logs, others, now, |lists| lists.writer(author, at))
    }

    /// Whom that device has to ask about first.
    pub fn to_ask(
        &self,
        logs: &[&TeamState],
        others: &[&dyn OtherTeam],
        author: &Author,
        at: &Position,
        now: Stamp,
    ) -> Vec<ToAsk> {
        self.lists(logs, others, now, |lists| lists.to_ask(author, at))
    }

    /// What somebody was, for a device that has these logs and these proofs.
    pub fn standing(
        &self,
        logs: &[&TeamState],
        others: &[&dyn OtherTeam],
        author: &Author,
        at: &Position,
        now: Stamp,
    ) -> Read<RoleThen> {
        self.lists(logs, others, now, |lists| lists.standing(author, at))
    }

    /// Whom that device has to ask about before it knows what somebody was.
    pub fn to_ask_for_standing(
        &self,
        others: &[&dyn OtherTeam],
        author: &Author,
        at: &Position,
        now: Stamp,
    ) -> Vec<ToAsk> {
        self.lists(&[], others, now, |lists| {
            lists.to_ask_for_standing(author, at)
        })
    }

    /// The guests who have left their company after these places.
    pub fn who_left(
        &self,
        logs: &[&TeamState],
        others: &[&dyn OtherTeam],
        read_to: &[(&Company, ChainSeq)],
        now: Stamp,
    ) -> GuestsNow {
        let read_to: BTreeMap<_, _> = read_to
            .iter()
            .map(|(company, place)| (company.account(), *place))
            .collect();
        self.lists(logs, others, now, |lists| lists.guests_who_left(&read_to))
    }

    fn lists<R>(
        &self,
        logs: &[&TeamState],
        others: &[&dyn OtherTeam],
        now: Stamp,
        ask: impl FnOnce(&Writers<'_>) -> R,
    ) -> R {
        let restores = Restores::new();
        let lists = Writers::new(&self.list, logs, &restores, now);
        ask(&lists.with_others(others, &restores))
    }
}

/// Member `n` of the company that the folder belongs to, with his first device.
pub fn colleague(ours: &Company, n: u8) -> Author {
    Author {
        home: Home::Here,
        member: member(n),
        device: device(n),
        signer: ours.signer(&device(n)).id(),
    }
}

/// The place with this number, as somebody names it who knows no restore. Whoever asks here has compared the hash before.
pub fn named(seq: ChainSeq) -> Place {
    Place {
        seq,
        hash: Hash48::from_bytes([0x5A; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

/// Member `n` of another company, who names this place of the log of his company.
pub fn guest(theirs: &Company, n: u8, log: ChainSeq) -> Author {
    Author {
        home: Home::Elsewhere {
            account: theirs.account(),
            log: named(log),
        },
        ..colleague(theirs, n)
    }
}

/// Whether he may write, and with the right key.
pub fn may(writer: &Read<Writer>, author: &Author) -> bool {
    match writer {
        Read::Known(Writer::May(key)) => key.id() == author.signer,
        Read::Known(Writer::MayNot | Writer::NotYet { .. }) => false,
        Read::NotThere | Read::NotKnown(_) => panic!("nobody has said it: {writer:?}"),
    }
}

/// The members of the guests' company for whom the folder needs a new key.
pub fn members_of(due: &[Due]) -> usize {
    due.len()
}

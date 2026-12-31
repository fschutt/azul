//! The teams of other accounts, as far as this device was shown of them.
//!
//! Carol is a guest in "Plans", a folder of Anna's company. Anna's laptop may not read the log of Carol's company, and
//! Carol's phone may not read that of Anna's. Each file and each entry is signed by a device, so both have to know whose
//! device it is and whether he was still there. They ask the servers with `member_get`, and get proofs: the signed entries
//! that brought him in, back to the first entry of his company, and his row under a head that the servers have signed.
//! [`azlin_guest_proof::Account`] checks them.
//!
//! The hash of the first entry never comes from a server. The order that lets a guest in names that of his company, and an
//! invitation names that of the company whose space it is.
//!
//! What nobody has shown stays "not known". It is never a "no", and an answer that is only too old is no alarm.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::RwLockReadGuard,
};

use azlin_chain::{DocumentVerifier, GroupTime, HeadPin, Restores, Running, Signed, TeamHead};
use azlin_contract::native::Status;
use azlin_guest_proof::{Account, Head, KeyNow, Keys, NoProof, WhoIsWrong};
use azlin_known::{Read, Why};
use azlin_regbase::{document_verifier, EndOfList, Fits, Place};
use azlin_seams::{AccountId, ChainSeq, Hash48, MemberId, RestoreEpoch, SpaceId, Stamp};
use azlin_spaces::{GrantRole, Grantee, LetIn, OtherTeam, SpaceState, ToAsk};
use azlin_wire::{
    values::Setting,
    verbs::{MemberProof, WhoIs},
};

use super::{
    after_restore::Rows,
    bad::{BadList, List},
    read::NotRead,
};
use crate::{
    calls::WhoIsThere, client::Client, clock::Now, fault::NotDone, never::NoWord, teller::Teller,
};

/// How many servers are asked about one person, when the answers of the first ones do not show him.
const SERVERS: usize = 3;

/// How many people are asked about in one go. Example: a server makes up ten thousand files, each from another device that
/// nobody has seen. Those are not looked up one after the other while a person waits for his folder.
pub(super) const QUESTIONS: usize = 256;

/// One other account.
#[derive(Clone, Debug)]
struct Known {
    team: Account,
    /// Somebody about whom the servers have answered. Whoever only wants to know how far the log goes asks about him again.
    somebody: Option<WhoIs>,
}

/// The accounts beside the own one that have something to do with one space.
#[derive(Clone, Debug, Default)]
pub(super) struct Others {
    accounts: BTreeMap<AccountId, Known>,
    /// The newest heads that were shown. One such memory follows one metadata group, and a device knows the key of one.
    pin: HeadPin,
    /// How much the restores have left of each log that the member list names.
    rows: Rows,
}

impl Others {
    /// The log of this account begins with the entry that has this hash. A manager has signed that, or the invitation says
    /// it.
    ///
    /// Once something was shown that leads back to the first entry, another one is not taken: two of them cannot both be the
    /// beginning of one log. `azlin_spaces::Writers` then gives no right to whoever was let in with the other one.
    pub(super) fn begin(&mut self, account: AccountId, first_entry: Hash48) {
        let known = self.accounts.get(&account);
        let is_shown = known.is_some_and(|known| known.team.head().is_some());
        let is_the_same = known.is_some_and(|known| known.team.first_entry() == first_entry);
        if !is_shown && !is_the_same {
            let known = Known {
                team: Account::new(account, first_entry),
                somebody: None,
            };
            self.accounts.insert(account, known);
        }
    }

    /// A checked order has let in this guest. An answer about his company that ends before the place which the order names is
    /// not taken from now on.
    pub(super) fn has_come(&mut self, guest: &LetIn) {
        self.begin(guest.who.account, guest.first_entry);
        if let Some(known) = self.accounts.get_mut(&guest.who.account) {
            if known.team.first_entry() == guest.first_entry {
                known.team.must_reach(guest.log);
            }
        }
    }

    /// For the rules of a space.
    pub(super) fn all(&self) -> Vec<&dyn OtherTeam> {
        let teams = self.accounts.values().map(|known| &known.team);
        teams.map(|team| team as &dyn OtherTeam).collect()
    }

    /// The records of the restores, with the rows that were read.
    pub(super) fn restores(&self) -> RwLockReadGuard<'_, Restores> {
        self.rows.read()
    }

    /// Reads how much the restores have left of the log of this account, before somebody of it is judged ([`Rows::come`]).
    ///
    /// Not for an account that the list does not name: the servers refuse that question, and whoever signs under a made-up account
    /// would stop everybody with it.
    async fn rows_of(
        &mut self,
        client: &Client,
        list: &SpaceState,
        account: AccountId,
    ) -> Result<(), NotRead> {
        if !self.accounts.contains_key(&account) {
            return Ok(());
        }
        let space = (list.id(), list.account());
        self.rows.come(client, space, account).await
    }

    /// How a place that somebody names fits what was shown of the log of this account ([`OtherTeam::fits`]).
    pub(super) fn fits(&self, account: &AccountId, place: &Place) -> Fits {
        match self.accounts.get(account) {
            Some(known) => known.team.fits(place),
            None => Fits::NotReadYet,
        }
    }

    /// The end of the log of this account by the newest head that came with a proof. `list` is the end of the member list.
    ///
    /// Nobody of an account that the list does not name was ever let in, so no place of its log is one that somebody may name. The
    /// answer is an end before every entry then, with the time of the list. Example: Eve may write in the folder. She signs an entry
    /// as a guest from an account that she has made up. Whoever waited for the log of that account would wait for ever, and nobody
    /// could write any more.
    pub(super) fn end(&self, account: &AccountId, list: Option<EndOfList>) -> Option<EndOfList> {
        let Some(known) = self.accounts.get(account) else {
            let last = Place {
                seq: ChainSeq::MIN,
                hash: Hash48::ZERO,
                restores: RestoreEpoch::ZERO,
            };
            return list.map(|list| EndOfList { last, ..list });
        };
        let head = known.team.head()?.told();
        Some(EndOfList {
            last: head.place,
            signed_at: head.signed,
        })
    }

    /// The same accounts, and nothing is shown of them yet: for whoever reads the list of the space from its beginning after a
    /// restore. `newest` is the last one, and `own` the account of this device.
    ///
    /// What was shown before the restore has to go. Every new head names the restore, and beside one that does not know it each
    /// of them would be refused, until the program is started again. What an order says of an account comes back when the list
    /// is read ([`Others::has_come`]).
    pub(super) fn by(&self, newest: RestoreEpoch, own: AccountId) -> Others {
        let accounts = self.accounts.iter().map(|(account, known)| {
            let known = Known {
                team: Account::new(*account, known.team.first_entry()),
                somebody: None,
            };
            (*account, known)
        });
        Others {
            accounts: accounts.collect(),
            pin: HeadPin::starting_at(newest),
            rows: Rows::after(newest, own),
        }
    }

    /// When the servers signed the newest head of this account that came with a proof. `None`: none came.
    pub(super) fn signed(&self, account: AccountId) -> Option<Stamp> {
        let head = self.accounts.get(&account)?.team.head()?;
        Some(head.told().signed)
    }

    /// For each account with a guest in this space: the highest place of its log that this device knows
    /// ([`Account::known_place`]).
    ///
    /// The order that has let in a guest names a place, so every one of them has one. An account that is missing here all the same
    /// is one of which this device has read no order, and whoever asks has to stop.
    pub(super) fn places_of_guests(&self, list: &SpaceState) -> BTreeMap<AccountId, Place> {
        let guests = list
            .active_grants()
            .filter_map(|grant| match grant.grantee {
                Grantee::External { account, member: _ } => Some(account),
                Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
            });
        let places = guests.filter_map(|account| {
            let known = self.accounts.get(&account)?;
            Some((account, known.team.known_place()?))
        });
        places.collect()
    }

    /// To which key something may be sealed for somebody of another account ([`Account::key_now`]).
    pub(super) fn key_now(
        &self,
        account: &AccountId,
        member: &MemberId,
        now: Stamp,
    ) -> Read<KeyNow<'_>> {
        match self.accounts.get(account) {
            Some(known) => known.team.key_now(member, now),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The guests who may read in this space and whose keys nobody has shown just now.
    pub(super) fn keys_to_ask(&self, list: &SpaceState, now: Stamp) -> Vec<ToAsk> {
        let grants = list.active_grants().filter(|grant| match grant.role {
            GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer => true,
            // He sends files to a request and reads none.
            GrantRole::Uploader { request: _ } => false,
        });
        let guests = grants.filter_map(|grant| match grant.grantee {
            Grantee::External { account, member } => Some((account, member)),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
        });
        let unknown = guests.filter(
            |(account, member)| match self.key_now(account, member, now) {
                Read::NotKnown(_) => true,
                Read::Known(_) | Read::NotThere => false,
            },
        );
        let ask = unknown.map(|(account, member)| ToAsk::Member { account, member });
        ask.collect()
    }

    /// What to ask the servers for a question of the rules. `None`: nobody of that account has been in this space yet, so
    /// there is nobody to ask about.
    fn about(&self, question: &ToAsk, list: &SpaceState) -> Option<WhoIs> {
        match *question {
            ToAsk::Device { device, .. } => Some(WhoIs::Device { device }),
            ToAsk::Member { member, .. } => Some(WhoIs::Member { member }),
            ToAsk::InGroup { member, group, .. } => Some(WhoIs::InGroup { member, group }),
            ToAsk::HowFar { account } => self.somebody_of(account, list),
        }
    }

    /// Every answer brings the newest head, whoever it is about.
    fn somebody_of(&self, account: AccountId, list: &SpaceState) -> Option<WhoIs> {
        let known = self.accounts.get(&account);
        let asked_before = known.and_then(|known| known.somebody);
        asked_before.or_else(|| {
            list.grants().find_map(|grant| match grant.grantee {
                Grantee::Member(member) if account == list.account() => {
                    Some(WhoIs::Member { member })
                }
                Grantee::External {
                    account: of,
                    member,
                } if of == account => Some(WhoIs::Member { member }),
                Grantee::Member(_)
                | Grantee::External { .. }
                | Grantee::Group(_)
                | Grantee::Capability(_) => None,
            })
        })
    }

    /// Checks an answer and remembers what it shows. `now` is the signed time and a new reading of the clock that only runs
    /// forward.
    ///
    /// The answer can be about another account than the one that the question was meant for: a device draws its number
    /// itself, and two of them can have the same one. It counts for the account that it names.
    ///
    /// # Errors
    ///
    /// See [`NoProof`]. Nothing has changed then.
    pub(super) fn take(
        &mut self,
        who: &WhoIs,
        head: &Signed<TeamHead>,
        proof: &MemberProof,
        now: (GroupTime, Running),
        by: DocumentVerifier<'_>,
    ) -> Result<(), NoProof> {
        // No order has named this account, so nobody can say with which entry it begins.
        let known = self.accounts.get_mut(&head.told().account);
        let known = known.ok_or(NoProof::NotAsked)?;
        let signatures = document_verifier();
        let keys = Keys {
            documents: by,
            signatures: &signatures,
        };
        let (signed, running) = now;
        let restores = self.rows.read();
        let how = Head::New {
            pin: &mut self.pin,
            known: &restores,
            now: signed,
            running,
        };
        known.team.take(who, head, proof, how, &keys)?;
        known.somebody = Some(*who);
        Ok(())
    }
}

/// What came of the questions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heard {
    /// At least one of them was asked now. It makes sense to look at the list again.
    SomethingNew,
    /// Every one of them was asked before, or there were too many of them.
    NothingNew,
}

/// The questions about one entry. None of them is asked twice, so a server that says nothing useful stops nobody for long.
#[derive(Debug, Default)]
pub(super) struct Round {
    asked: Vec<WhoIs>,
    /// Why one of them had no answer.
    silent: Option<NotDone>,
}

impl Round {
    /// Asks the servers over this space, and remembers in `others` what the answers show. That somebody is not shown is no
    /// error here: the rules say afterwards whether that matters.
    ///
    /// # Errors
    ///
    /// No server answers, the storage says no time, or a server shows what cannot come from an honest one.
    pub(super) async fn ask(
        &mut self,
        client: &Client,
        list: &SpaceState,
        others: &mut Others,
        questions: &BTreeSet<ToAsk>,
    ) -> Result<Heard, NotRead> {
        let mut heard = Heard::NothingNew;
        for question in questions {
            let Some(who) = others.about(question, list) else {
                continue;
            };
            if self.asked.contains(&who) || self.asked.len() >= QUESTIONS {
                continue;
            }
            self.asked.push(who);
            heard = Heard::SomethingNew;
            let rows = others.rows_of(client, list, question.account());
            match rows.await {
                Ok(()) => self.one(client, list.id(), others, who).await?,
                // The servers do not say it to this device, so nobody of this account is judged now.
                Err(NotRead::Asked(why @ NotDone::Refused(_))) => self.is_silent(why),
                Err(why) => return Err(why),
            }
        }
        Ok(heard)
    }

    /// Why the list cannot be read further, once everything was asked. `why` is what the rules say. An alarm stays one, also
    /// when a server has not answered: otherwise it could keep the alarm back with its silence.
    pub(super) fn stuck(self, list: List, why: BadList) -> NotRead {
        match self.silent {
            Some(silent) if !why.is_alarm() => NotRead::Asked(silent),
            Some(_) | None => NotRead::List { list, why },
        }
    }

    /// Whether everybody was asked about whom this device may ask. Somebody who is not shown is no error: the servers know him
    /// no more, or he was never there. A refusal of this device itself is one, because then it has to get a new credential
    /// and ask once more.
    ///
    /// # Errors
    ///
    /// That refusal.
    pub(super) fn end(self) -> Result<(), NotRead> {
        match self.silent {
            Some(why) if refuses_whoever_asks(&why) => Err(NotRead::Asked(why)),
            Some(_) | None => Ok(()),
        }
    }

    fn is_silent(&mut self, why: NotDone) {
        if !self.silent.as_ref().is_some_and(refuses_whoever_asks) {
            self.silent = Some(why);
        }
    }

    async fn one(
        &mut self,
        client: &Client,
        space: SpaceId,
        others: &mut Others,
        who: WhoIs,
    ) -> Result<(), NotRead> {
        let mut teller = Teller::default();
        for _ in 0..SERVERS {
            let asked = client.who_is_there_by(Setting::Is(space), who, &mut teller);
            let answer = match asked.await {
                Ok(answer) => answer,
                // The servers know nobody like that in this space, or this device cannot check what they have signed.
                Err(why @ (NotDone::Refused(_) | NotDone::NoWord(_))) => {
                    self.is_silent(why);
                    return Ok(());
                }
                Err(why) => return Err(why.into()),
            };
            let now = client.time().await??;
            let account = answer.head.told().account;
            match checked(client, others, who, answer, now).await? {
                Ok(()) => return Ok(()),
                Err(why) => match why.who_is_wrong() {
                    WhoIsWrong::TheStorage => {
                        return Err(NotRead::List {
                            list: List::Space(space),
                            why: BadList::NoProof {
                                account,
                                why: Box::new(why),
                            },
                        })
                    }
                    // The next server can be further.
                    WhoIsWrong::AskAgain => teller.doubt(),
                },
            }
        }
        Ok(())
    }
}

/// Whether the servers refused because of who asks, and not because of the one whom the question is about.
fn refuses_whoever_asks(why: &NotDone) -> bool {
    match why {
        NotDone::Refused(why) => matches!(
            why.to_ask_next().status(),
            Status::Revoked | Status::Forbidden | Status::Locked
        ),
        NotDone::NoRightAnyMore => true,
        NotDone::NoNode(_)
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => false,
    }
}

/// Checks an answer on a thread that may take its time: a proof has a signature for each entry on the way.
async fn checked(
    client: &Client,
    others: &mut Others,
    who: WhoIs,
    answer: WhoIsThere,
    now: Now,
) -> Result<Result<(), NoProof>, NotRead> {
    let key = client.group_key();
    let mut then = others.clone();
    let checking = client.tasks.blocking(move || {
        let key = key().map_err(|why| NotDone::NoWord(NoWord::NoKey(why)))?;
        let proof = answer.proof.to_check();
        let taken = key.checks(|by| then.take(&who, &answer.head, &proof, now.parts(), by));
        Ok::<_, NotDone>(taken.map(|()| then))
    });
    let taken = checking.await.map_err(|_| NotDone::Stopped)??;
    Ok(taken.map(|then| *others = then))
}

#[cfg(test)]
#[path = "others_test.rs"]
mod tests;

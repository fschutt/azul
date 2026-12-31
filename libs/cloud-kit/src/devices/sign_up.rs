//! A new account: its first entry, the paper with the code, and the first space.

use std::{cmp::Ordering, sync::Arc, time::SystemTime};

use azlin_client::{
    enroll::{paper_text, NewAccount, NoEntry, OwnDevice},
    first::{AccountAddress, StorageAddress},
    new_keys::names::EntryNames,
    signed_in::{NewSpace, TeamLog},
    Client, ClientVersion, NoLink, NotDone, Refusal,
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{AccountKind, OsEntropy, SpaceId, Stamp};
use azlin_session::Ended;
use azlin_spaces::SpaceKind;
use azlin_teamlog::EnrolledBy;
use azlin_wire::{
    claimed::Claimed,
    ids::Voucher,
    refuse::{Forbidden, WhyForbidden, WhyNoAccount},
    values::Setting,
    verbs::EntryAdded,
};
use azul_storage::runtime::block_on;
use zeroize::Zeroizing;

use super::{
    after_restore,
    fault::Fault,
    folder::AccountFolder,
    this_device::{HowNew, ThisDevice},
};

/// An account that is being opened on this computer.
///
/// Everything that was drawn is in the keychain before a byte of it is sent. When the program ends in the middle, the next
/// [`SignUp::begin`] in the same folder goes on with the same account, and the same paper opens it.
///
/// 1. [`SignUp::begin`]
/// 2. [`SignUp::paper`]: the person prints it. Without it nobody can bring the account back when this computer is lost.
/// 3. [`SignUp::send`]
pub struct SignUp {
    folder: AccountFolder,
    address: AccountAddress,
    new: NewAccount,
    /// Whose rules the account begins with.
    kind: AccountKind,
}

impl std::fmt::Debug for SignUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SignUp({})", self.address.account)
    }
}

impl SignUp {
    /// Draws the keys and writes them down, or takes those that an earlier try has left. `kind` picks the rules with which the account
    /// begins. `who` are the names of the person and of this computer ([`EntryNames::Person`]): the people whom she lets in later read them
    /// in the list of the account, and no server does.
    ///
    /// The names of an earlier try stay as they are, because its first entry can be with the servers already. `kind` is the one of this call, also
    /// when the earlier try had another one: after [`Fault::OtherKind`] the person has chosen anew. The keys and the paper stay the same.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`], [`Fault::PlainSecrets`], or the folder cannot be written.
    pub fn begin(
        folder: &AccountFolder,
        storage: &StorageAddress,
        kind: AccountKind,
        who: &EntryNames,
    ) -> Result<SignUp, Fault> {
        let draw = || Ok(NewAccount::draw(kind, who, wall_clock(), &mut OsEntropy)?);
        let (address, kept) = folder.begin(storage, draw)?;
        let before = kept.to_secret_bytes().map_err(NoEntry::from)?;
        let new = kept.with_rules_of(kind);
        if *new.to_secret_bytes().map_err(NoEntry::from)? != *before {
            folder.begins_with_rules(&address, &new)?;
        }
        Ok(SignUp {
            folder: folder.clone(),
            address,
            new,
            kind,
        })
    }

    /// The line of the storage with the number of the new account.
    #[must_use]
    pub const fn address(&self) -> &AccountAddress {
        &self.address
    }

    /// The text of the paper. Whoever has it can take over the account within two days.
    #[must_use]
    pub fn paper(&self) -> Zeroizing<String> {
        paper_text(&self.address, &self.new.member(), self.new.paper())
    }

    /// Sends the first entry, signs in, and makes the first space. It takes a second and 512 MB, because the code of the paper is made slow
    /// to guess.
    ///
    /// The number of the account is made of the key of this computer. So when the answer to the first entry gets lost, a sign-in finds out
    /// whether the servers have the account: nobody else can have opened it.
    ///
    /// `voucher` is the secret that came with a payment or an invitation. A storage that is free asks for none.
    ///
    /// The storage can ask for the rules of another kind: the operator has invited a company, and the person has chosen an account for herself.
    /// Stricter rules are taken without a question. Before softer ones the person decides.
    ///
    /// # Errors
    ///
    /// The storage takes no new account, or it does not answer. The same can be tried again. [`Fault::OtherKind`]: see there.
    pub fn send(
        &self,
        client: Arc<Client>,
        version: ClientVersion,
        voucher: Option<Voucher>,
    ) -> Result<ThisDevice, Fault> {
        let voucher = voucher.map_or(Setting::Unset, Setting::Is);
        let mut sent = sends(&client, &self.new, voucher)?;
        if let Some(wants) = sent.as_ref().err().and_then(other_kind) {
            // The kinds stand in the order of their rules, the softest first.
            match wants.cmp(&self.kind) {
                Ordering::Greater => {
                    let same = self.new.to_secret_bytes().map_err(NoEntry::from)?;
                    let stricter = NewAccount::from_secret_bytes(&same)?.with_rules_of(wants);
                    // Written down before it is sent, as the first one was.
                    self.folder.begins_with_rules(&self.address, &stricter)?;
                    sent = sends(&client, &stricter, voucher)?;
                }
                // One server that lies could make the account of a company one in which nobody writes down who did what.
                Ordering::Less => {
                    let chosen = self.kind;
                    return Err(Fault::OtherKind { chosen, wants });
                }
                // These are the rules that it has refused. The sign-in below says whether there is an account.
                Ordering::Equal => {}
            }
        }
        let own = OwnDevice::from_secret_bytes(&self.new.first_device().to_secret_bytes())?;
        let device = ThisDevice::of(&self.folder, self.address, client, version, own)?;
        match (device.renew(), sent) {
            (Ok(()), _) => {}
            // The servers do not know this computer, so the first answer says why there is no account.
            (Err(Fault::SignedOut(Ended::NotKnown)), Err(why)) => return Err(why.into()),
            (Err(why), _) => return Err(why),
        }
        // What the log says counts, and not the word of one server.
        let team = device.team()?;
        let member = device.member(&team.at(device.now()?))?;
        self.folder
            .is_in(self.address, (device.own(), member), Vec::new())?;
        device.first_space()?;
        Ok(device)
    }
}

/// Sends the first entry with the rules of `new`. It names the newest restore of the storage, or the servers refuse it for good.
fn sends(
    client: &Client,
    new: &NewAccount,
    voucher: Setting<Voucher>,
) -> Result<Result<Claimed<EntryAdded>, NotDone>, Fault> {
    let restores = after_restore::newest(client)?;
    // The clock of this moment, and not the one of the beginning: the person may have set a wrong one right since.
    let now = wall_clock();
    let change = new.first_change_at(now, restores, WayForm::One, &mut OsEntropy)?;
    Ok(block_on(client.add_to_team(new.ask(voucher), &change))?)
}

/// The kind whose rules the storage asks for. `None`: it refuses for another reason.
fn other_kind(why: &NotDone) -> Option<AccountKind> {
    let (NotDone::Refused(refused) | NotDone::NoNode(NoLink::Refused(refused))) = why else {
        return None;
    };
    match refused.to_show() {
        Refusal::Forbidden(Forbidden {
            why:
                WhyForbidden::NewAccount {
                    why: WhyNoAccount::SofterRules { kind },
                },
        }) => Some(*kind),
        _another_reason => None,
    }
}

impl ThisDevice {
    /// The first space of the account, for the drive that everybody has. The computer that opened the account makes it when there is none yet.
    ///
    /// Every other computer has heard of the spaces from the one that let it in, or from the storage. When it knows none, there can still be
    /// one. If it made a new one, the person would see an empty drive and think that her files are gone.
    ///
    /// # Errors
    ///
    /// [`Fault::NoSpaceKnown`]: this computer did not open the account and knows no space of it. Otherwise the storage did not take the space or
    /// did not answer, and the next call goes on with the same one.
    pub fn first_space(&self) -> Result<SpaceId, Fault> {
        if let Some(first) = self.spaces()?.first() {
            return Ok(*first);
        }
        // A space that this computer has begun is its own. Otherwise the storage says first whether there is one, and when it cannot say it, no space
        // is made.
        let is_begun = self
            .folder()
            .record()?
            .is_some_and(|record| record.making.is_some());
        if !is_begun {
            if let Some(first) = self.look_for_spaces()?.first() {
                return Ok(*first);
            }
        }
        let team = self.team()?;
        if !self.opened_the_account(&team)? {
            return Err(Fault::NoSpaceKnown);
        }
        let drawn =
            SpaceId::generate(&mut OsEntropy).map_err(|why| Fault::Computer(why.to_string()))?;
        // Written down before it is sent, so after a lost answer the same space is looked for and no second one is made.
        let record = self.folder().change(|record| {
            record.making.get_or_insert(drawn);
        })?;
        let space = record.making.ok_or(Fault::NoAccount)?;
        let sent = self.make_space(space, &team);
        match (self.space(space, HowNew::Now), sent) {
            (Ok(seen), _) if seen.list.state().is_created() => {}
            (_, Err(why)) | (Err(why), Ok(())) => return Err(why),
            // The server said that it is done, and the list has no first entry.
            (Ok(_), Ok(())) => return Err(Fault::NotConfirmed),
        }
        self.folder().change(|record| {
            record.making = None;
            record.spaces.push(space);
        })?;
        Ok(space)
    }

    /// Whether this computer came with the first entry of the account.
    fn opened_the_account(&self, team: &TeamLog) -> Result<bool, Fault> {
        let team = team.at(self.now()?);
        Ok(team
            .device(&self.id())
            .is_some_and(|device| device.enrolled_by == EnrolledBy::Genesis))
    }

    fn make_space(&self, space: SpaceId, team: &TeamLog) -> Result<(), Fault> {
        let now = self.now()?;
        let new = NewSpace::make(
            space,
            SpaceKind::Root,
            team,
            self.own(),
            now,
            &mut OsEntropy,
        )?;
        block_on(self.client().change_space(new.ask(), new.change()))??;
        Ok(())
    }
}

/// The clock of this computer. The servers tell their signed time only to somebody whom they know, and nobody is known before his first entry.
pub(super) fn wall_clock() -> Stamp {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    Stamp::from_secs(since.map_or(0, |since| since.as_secs()))
}

#[cfg(test)]
#[path = "sign_up_test.rs"]
mod tests;

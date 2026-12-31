//! "Sign out on this computer".
//!
//! Example: Anna sells her old laptop. She signs out on it, and afterwards the laptop has no key of hers any more. The files in her folder stay
//! where they are, and she deletes them herself when she wants to.
//!
//! | step | what |
//! |---|---|
//! | 1 | the uploads that are still on their way reach the storage, or the person says that they need not. Months that she has paid for reach it always |
//! | 2 | the laptop signs an entry that takes it out of the account, and sends it |
//! | 3 | the servers answer the next question with "you are out" and show the signed entry. The laptop checks it |
//! | 4 | the laptop deletes its keys, and what it has seen of the storage |
//!
//! When the network goes away after step 2, the person does the same again and the laptop goes on with step 3. It does not delete its keys on the
//! word of a server: one that was broken into could keep the entry back, and the account would have a device that nobody knows of. Whoever has
//! an old copy of the disk could go on to use it.
//!
//! No server can show such an entry when the account itself is closed or deleted: nobody took this computer out, and a deleted account has no list any
//! more. Then the person decides ([`IfClosed`]). Example: Anna deleted her account three weeks ago, and her laptop still shows it. She hears "the
//! storage says that this account is closed. Remove it from this computer?", and says yes.
//!
//! The key of the person stays as it is until another device of hers makes the next one. This laptop would know the one that it makes.

use azlin_client::{
    enroll::{Inside, SignOut},
    proof::{Disk, Me, NotShown, Out, What},
    signed_in::TeamLog,
    Resumed,
};
use azlin_seams::{MemberId, OsEntropy};
use azlin_session::{Ended, Refused};
use azlin_teamlog::Wipe;
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, Sends, LOOKS, LOOK_AGAIN, TRIES},
    fault::Fault,
    folder::{here, Account, AccountFolder, Here, Starts},
    this_device::ThisDevice,
};

/// What happens to files that have not reached the storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StillOnTheWay {
    /// Nothing is done, so that the person can wait for them.
    Wait,
    /// The person knows it. They stay in her folder on this computer, and nobody else gets them.
    LeaveBehind,
}

/// What happens when a server says that the account is closed. It can be one that was broken into, and it has no proof to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfClosed {
    /// Nothing is done, so that the person can be asked.
    Ask,
    /// The person has been asked and wants it: the keys are deleted. If the account opens again, she needs her paper or another computer to come
    /// back.
    RemoveAnyway,
}

/// What came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedOut {
    /// This computer is out of the account and has no key of it any more. It says who ordered that: somebody else can have been faster.
    Done(Out),
    /// This computer was let in and still had to wait. Its keys are deleted. It stands in the list of the devices until another one takes it out
    /// there, because it could not sign that itself.
    StillWaited,
    /// Nothing was changed. So many uploads have not reached the storage.
    StillSends { uploads: usize },
    /// Nothing was changed. A server says that the account is closed ([`IfClosed::Ask`]).
    AccountClosed,
    /// A server says that the account is closed, and this computer has no key of it any more ([`IfClosed::RemoveAnyway`]). When the account opens
    /// again, this computer stands in the list of the devices until another one takes it out there.
    LeftClosed,
}

enum Sent {
    Yes,
    StillSends { uploads: usize },
}

/// Signs out on this computer. No other program may have the folder open, so an app that runs stops its own [`ThisDevice`] first.
///
/// # Errors
///
/// The storage does not answer, or it does not show that this computer is out ([`Fault::NotConfirmed`]). Then the keys are still here, and the same
/// can be done again.
///
/// [`Fault::SignedOut`]: an administrator has taken this computer out and wants its files erased, or the person is locked out. Nothing was changed.
/// [`taken_out`](super::taken_out) does what was ordered. A program that shows no folder calls [`leaves_if_out`](super::leaves_if_out).
pub fn sign_out(
    folder: &AccountFolder,
    starts: &Starts,
    on_the_way: StillOnTheWay,
    if_closed: IfClosed,
) -> Result<SignedOut, Fault> {
    let account = match here(folder)? {
        Here::In(account) => account,
        Here::Nobody => {
            // The last time this program ended in the middle of step 4.
            folder.finishes_leaving()?;
            return Err(Fault::NoAccount);
        }
        Here::LetIn(address) => {
            folder.forgets_let_in(&address)?;
            return Ok(SignedOut::StillWaited);
        }
        Here::Opening(_) | Here::Coming(_) | Here::Back(_) => return Err(Fault::HalfOpened),
    };
    let device = ThisDevice::start(folder, &account.address, starts)?;
    let came = goes(&device, &account, on_the_way);
    device.stop();
    ends(folder, came, if_closed)
}

/// Step 4, when this computer is out or the person wants its keys gone. Every other end leaves them here, and so does an order to erase: without the
/// keys nobody could follow it any more.
fn ends(
    folder: &AccountFolder,
    came: Result<SignedOut, Fault>,
    if_closed: IfClosed,
) -> Result<SignedOut, Fault> {
    let came = match (came, if_closed) {
        (Err(Fault::NoCredential(Refused::Closed(_))), IfClosed::Ask) => SignedOut::AccountClosed,
        (Err(Fault::NoCredential(Refused::Closed(_))), IfClosed::RemoveAnyway) => {
            SignedOut::LeftClosed
        }
        (came, IfClosed::Ask | IfClosed::RemoveAnyway) => came?,
    };
    match came {
        SignedOut::Done(out) if erases(out.what) => {
            return Err(Fault::SignedOut(Ended::TakenOut));
        }
        SignedOut::Done(_) | SignedOut::LeftClosed => folder.leaves()?,
        SignedOut::StillWaited | SignedOut::StillSends { .. } | SignedOut::AccountClosed => {}
    }
    Ok(came)
}

fn goes(
    device: &ThisDevice,
    account: &Account,
    on_the_way: StillOnTheWay,
) -> Result<SignedOut, Fault> {
    let sent = device
        .ready()
        .and_then(|()| device.sends_its_end(on_the_way));
    match sent {
        Ok(Sent::StillSends { uploads }) => return Ok(SignedOut::StillSends { uploads }),
        // Out already: the answer to the last try was lost, or somebody else has taken this computer out.
        Ok(Sent::Yes) | Err(Fault::SignedOut(_)) => {}
        Err(why) => return Err(why),
    }
    device.is_shown_out(account.member).map(SignedOut::Done)
}

impl ThisDevice {
    fn sends_its_end(&self, on_the_way: StillOnTheWay) -> Result<Sent, Fault> {
        let uploads = self.uploads_on_the_way()?;
        match on_the_way {
            StillOnTheWay::Wait if uploads > 0 => return Ok(Sent::StillSends { uploads }),
            StillOnTheWay::Wait | StillOnTheWay::LeaveBehind => {}
        }
        self.hands_over_months()?;
        for _ in 0..TRIES {
            let team = self.team()?;
            let now = self.now()?;
            let inside = Inside::of(&team, self.own(), now)?;
            let end = SignOut::make(&inside, Wipe::Keep, &mut OsEntropy)?;
            // When an earlier one is in the log, the refusal ends in `Fault::SignedOut`.
            match self.send(Sends::Away, end.change()) {
                Ok(_) => return Ok(Sent::Yes),
                Err(Fault::NoAnswer(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why),
            }
        }
        Err(Fault::TooManyTries)
    }

    /// Goes on with every upload that is written down here, and says how many are not in the storage after that.
    fn uploads_on_the_way(&self) -> Result<usize, Fault> {
        let mut open = 0;
        for space in self.spaces()? {
            let uploads = self.asked(|| Ok(block_on(self.client().resume(space))??))?;
            let is_open = |upload: &&Resumed| match upload {
                Resumed::Committed(_) => false,
                Resumed::Missing(_) | Resumed::NotKnown(..) => true,
            };
            open += uploads.iter().filter(is_open).count();
        }
        Ok(open)
    }

    /// Asks until a server shows the signed entry that takes this computer out for good.
    ///
    /// # Errors
    ///
    /// As for [`ThisDevice::is_shown_its_end`]. When the person is only locked out it is [`Fault::SignedOut`]: she can be let in again, and this
    /// computer with her, so it keeps its keys.
    pub(super) fn is_shown_out(&self, member: MemberId) -> Result<Out, Fault> {
        let out = self.is_shown_its_end(member)?;
        if ends_for_good(out.what) {
            Ok(out)
        } else {
            Err(Fault::SignedOut(Ended::TakenOut))
        }
    }

    /// Asks until a server shows the signed entry that takes this computer out, or that locks its person out. The server that is asked first can be
    /// behind.
    ///
    /// # Errors
    ///
    /// No server answers, or what they show is no proof ([`Fault::NotConfirmed`]). Then nothing here is changed.
    pub(super) fn is_shown_its_end(&self, member: MemberId) -> Result<Out, Fault> {
        let me = Me {
            device: self.id(),
            member,
        };
        let read: TeamLog = self.team_as_read();
        for look in 1..=LOOKS {
            match self.renew() {
                Ok(()) | Err(Fault::SignedOut(_)) => {}
                Err(why) => return Err(why),
            }
            match block_on(self.client().was_taken_out(me, &read))? {
                Ok(out) => return Ok(out),
                Err(NotShown::OnlyAWord) if look < LOOKS => std::thread::sleep(LOOK_AGAIN),
                Err(NotShown::Asked(why)) => return Err(Fault::NoAnswer(why)),
                Err(NotShown::OnlyAWord | NotShown::Entries(_) | NotShown::OwnList(_)) => {
                    return Err(Fault::NotConfirmed)
                }
            }
        }
        Err(Fault::NotConfirmed)
    }
}

/// Whether the files of the account go from this computer too.
const fn erases(what: What) -> bool {
    match what {
        What::Device {
            disk: Disk::Erase | Disk::EraseInADay,
        } => true,
        What::Device { disk: Disk::Keep } | What::Member | What::Account | What::Suspended => false,
    }
}

/// Whether nobody can come back with the keys of this computer.
const fn ends_for_good(what: What) -> bool {
    match what {
        What::Device { .. } | What::Member | What::Account => true,
        What::Suspended => false,
    }
}

#[cfg(test)]
#[path = "sign_out_test.rs"]
mod sign_out_test;

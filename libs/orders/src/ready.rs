//! The whole way until a machine takes the orders of its owner: the program is on it, belongs to this owner, and knows the orders of the app.
//!
//! ```text
//! a new machine              what are you? -> copy the program -> claim it -> look
//! one that the app knows     look
//! ... and its program is old look -> what are you? -> send the new program. It is old when its version is, also with the same orders
//! ... and was set up anew    look: nobody owns it -> as a new machine
//! ```

use std::cmp::Ordering;

use azul_crypto::rng::Rng;

use crate::{
    frame,
    send::{bring, machine, Brought, Known, MachineIs, Processor, Sender, Sent, Way},
    Claimed, Digest, Ended, Number, OrderSet, OwnerKey, Refusal, Release,
};

/// How the program got to where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    WasThere,
    /// It was copied there now, and the machine has its owner.
    Brought,
    /// An older one was there.
    Replaced,
    /// An older one is there and stays. It has the same orders, and there is no newer one for it: the source of the app could not be reached or has none
    /// yet, or the machine did not take it.
    Older {
        version: Release,
    },
}

/// Whether a machine takes orders. `E` is why there was no connection, and `P` why the app has no program for it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ready<E, P> {
    /// The caller stores `known`.
    Takes { known: Known, came: Came },
    NotStarted(E),
    /// The machine did not say what it is.
    NoAnswer,
    /// No Linux, or a processor that there is no program for.
    OtherMachine,
    NoFile(P),
    NotBrought(Brought<E>),
    NotLooked(Sent<frame::Done, frame::No, E>),
    NotReplaced(Sent<frame::Done, frame::No, E>),
    /// The program on the machine has a newer list of orders than the app. The app has to be updated.
    AppOlder { have: u32 },
    /// The program that the app got is older than the app itself.
    FileOlder { have: u32 },
}

/// Makes the machine take the orders of `S`. `kept` is what the app remembers of it, and `program` gets the file for a processor.
///
/// Nothing is copied to a machine that is ready already. It can be done again after any failure.
pub fn ready<S: OrderSet, W: Way, P>(
    sender: &Sender<'_, W>,
    kept: Option<Known>,
    program: &dyn Fn(Processor) -> Result<Vec<u8>, P>,
    rng: &mut dyn Rng,
) -> Ready<W::Error, P> {
    let first = match kept {
        Some(known) => Ok((known, Came::WasThere)),
        None => place::<S, W, P>(sender, program),
    };
    let (mut known, mut came) = match first {
        Ok(there) => there,
        Err(not) => return not,
    };
    let mut looked = sender.frame::<S>(&mut known, frame::Order::Look, &[], rng);
    if kept.is_some() && is_gone(&looked) {
        (known, came) = match place::<S, W, P>(sender, program) {
            Ok(there) => there,
            Err(not) => return not,
        };
        looked = sender.frame::<S>(&mut known, frame::Order::Look, &[], rng);
    }
    let have = match looked {
        Sent::Ended(Ended::Done(frame::Done::Looked(looked))) => looked.program,
        not => return Ready::NotLooked(not),
    };
    match (have.orders.cmp(&S::VERSION), have.version.cmp(&S::RELEASE)) {
        (Ordering::Equal, Ordering::Equal | Ordering::Greater) => Ready::Takes { known, came },
        (Ordering::Greater, _) => Ready::AppOlder { have: have.orders },
        (Ordering::Less, _) | (Ordering::Equal, Ordering::Less) => replace::<S, W, P>(sender, known, &have, program, rng),
    }
}

/// Whether the machine is not the one any more that the app remembers: somebody set it up again.
fn is_gone<E>(looked: &Sent<frame::Done, frame::No, E>) -> bool {
    match looked {
        Sent::NoProgram | Sent::Ended(Ended::Refused(Refusal::NotClaimed | Refusal::OtherServer)) => true,
        Sent::Ended(Ended::Done(_) | Ended::Refused(_) | Ended::No(_) | Ended::Stopped { .. } | Ended::NotKnown(_)) | Sent::NotStarted(_) | Sent::NotSealed(_) | Sent::NoNumber => false,
    }
}

fn file<S: OrderSet, W: Way, P>(way: &W, program: &dyn Fn(Processor) -> Result<Vec<u8>, P>) -> Result<Vec<u8>, Ready<W::Error, P>> {
    match machine::<S, W>(way) {
        MachineIs::Linux(processor) => program(processor).map_err(Ready::NoFile),
        MachineIs::Other => Err(Ready::OtherMachine),
        MachineIs::NotStarted(why) => Err(Ready::NotStarted(why)),
        MachineIs::NotKnown => Err(Ready::NoAnswer),
    }
}

fn place<S: OrderSet, W: Way, P>(sender: &Sender<'_, W>, program: &dyn Fn(Processor) -> Result<Vec<u8>, P>) -> Result<(Known, Came), Ready<W::Error, P>> {
    let file = file::<S, W, P>(sender.way, program)?;
    match bring::<S, W>(sender.way, sender.login, &file, OwnerKey::of(&sender.keys.verify_keys())) {
        Brought::Claim(Ended::Done(claimed)) => {
            let came = match claimed {
                Claimed::New { .. } => Came::Brought,
                // another computer of the owner was here before. The machine says which number was the last one when it gets an old one
                Claimed::Already { .. } => Came::WasThere,
            };
            Ok((Known { server: claimed.server(), last: Number::NONE }, came))
        }
        not => Err(Ready::NotBrought(not)),
    }
}

/// Sends a newer program than `have`.
fn replace<S: OrderSet, W: Way, P>(
    sender: &Sender<'_, W>,
    mut known: Known,
    have: &frame::Facts,
    program: &dyn Fn(Processor) -> Result<Vec<u8>, P>,
    rng: &mut dyn Rng,
) -> Ready<W::Error, P> {
    // with the same orders the old one can go on: a source of programs that is down keeps nobody from closing a port
    let stays = |known, not| if have.orders == S::VERSION { Ready::Takes { known, came: Came::Older { version: have.version } } } else { not };
    let file = match file::<S, W, P>(sender.way, program) {
        Ok(file) => file,
        Err(not @ Ready::NoFile(_)) => return stays(known, not),
        Err(not) => return not,
    };
    let sha384 = Digest::of(&file);
    if sha384 == have.sha384 {
        return stays(known, Ready::FileOlder { have: have.orders });
    }
    let order = frame::Order::NewProgram { sha384, bytes: u64::try_from(file.len()).unwrap_or(u64::MAX) };
    let now = match sender.frame::<S>(&mut known, order, &file, rng) {
        Sent::Ended(Ended::Done(frame::Done::Replaced { program })) => program.orders,
        // nothing was changed, for example because the new one does not start there
        not @ Sent::Ended(Ended::No(_) | Ended::Refused(_)) => return stays(known, Ready::NotReplaced(not)),
        not => return Ready::NotReplaced(not),
    };
    match now.cmp(&S::VERSION) {
        Ordering::Equal => Ready::Takes { known, came: Came::Replaced },
        Ordering::Greater => Ready::AppOlder { have: now },
        Ordering::Less => Ready::FileOlder { have: now },
    }
}

#[cfg(all(test, unix))]
#[path = "ready_test.rs"]
mod ready_test;

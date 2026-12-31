//! The whole way until a machine takes the orders of this computer: the program is on it, has the key in its list, and knows the orders of the app.
//!
//! ```text
//! a new machine              what are you? -> copy the program -> claim it -> look
//! one that the app knows     look
//! ... and its program is old look -> send the new program for the processor that the old one names. It is old when its version is, also with the same orders
//! ... and was set up anew    look: nobody owns it -> as a new machine
//! ```

use std::cmp::Ordering;

use azul_crypto::rng::Rng;

use crate::{
    frame::{self, BuiltFor, Looked},
    send::{bring, machine, Brought, Known, MachineIs, Processor, Sender, Sent, Way},
    Claimed, Digest, Ended, Number, OrderSet, PublicKey, Refusal, Role,
};

/// How the program got to where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    WasThere,
    /// It was copied there now, and this computer is the owner of the machine.
    Brought,
    /// An older one was there.
    Replaced,
}

/// Why an older program stays on a machine. `P` is why the app has no program for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stays<P> {
    /// The source of the app gave none, for example because it could not be reached.
    NoFile(P),
    /// The newest one that the source has is the one on the machine.
    NoNewer,
    /// The machine did not take the new one, for example because it does not start there.
    NotTaken(frame::No),
    /// Among them [`Refusal::NotAllowed`]: only an owner sends another program, and this computer is an admin there.
    Refused(Refusal),
}

/// Whether a machine takes orders. `E` is why there was no connection, and `P` why the app has no program for it.
///
/// `looked` is what the machine said about itself: whose orders it takes, and who gave the last one.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ready<E, P> {
    /// The caller stores `known`.
    Takes { known: Known, came: Came, looked: Looked },
    /// It takes them with an older program that has the same orders. The caller stores `known` and says that the program is old: until it is replaced, the
    /// machine keeps the faults that the newer one does not have.
    TakesOld { known: Known, looked: Looked, why: Stays<P> },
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
    let looked = match looked {
        Sent::Ended(Ended::Done(frame::Done::Looked(looked))) => looked,
        not => return Ready::NotLooked(not),
    };
    match (looked.program.orders.cmp(&S::VERSION), looked.program.version.cmp(&S::RELEASE)) {
        (Ordering::Equal, Ordering::Equal | Ordering::Greater) => Ready::Takes { known, came, looked },
        (Ordering::Greater, _) => Ready::AppOlder { have: looked.program.orders },
        (Ordering::Less, _) | (Ordering::Equal, Ordering::Less) => replace::<S, W, P>(sender, known, looked, program, rng),
    }
}

/// Whether the machine is not the one any more that the app remembers: somebody set it up again.
fn is_gone<E>(looked: &Sent<frame::Done, frame::No, E>) -> bool {
    match looked {
        Sent::NoProgram | Sent::Ended(Ended::Refused(Refusal::NotClaimed | Refusal::OtherServer)) => true,
        Sent::Ended(Ended::Done(_) | Ended::Refused(_) | Ended::No(_) | Ended::Stopped { .. } | Ended::NotKnown(_)) | Sent::NotStarted(_) | Sent::NotSealed(_) | Sent::NoNumber => false,
    }
}

fn place<S: OrderSet, W: Way, P>(sender: &Sender<'_, W>, program: &dyn Fn(Processor) -> Result<Vec<u8>, P>) -> Result<(Known, Came), Ready<W::Error, P>> {
    let file = match machine::<S, W>(sender.way) {
        MachineIs::Linux(processor) => program(processor).map_err(Ready::NoFile)?,
        MachineIs::Other => return Err(Ready::OtherMachine),
        MachineIs::NotStarted(why) => return Err(Ready::NotStarted(why)),
        MachineIs::NotKnown => return Err(Ready::NoAnswer),
    };
    match bring::<S, W>(sender.way, sender.login, &file, sender.name.into(), PublicKey::of(&sender.keys.verify_keys())) {
        Brought::Claim(Ended::Done(claimed)) => {
            let came = match claimed {
                Claimed::New { .. } => Came::Brought,
                // it has the key in its list. The machine says which number was the last one when it gets an old one
                Claimed::Already { .. } => Came::WasThere,
            };
            Ok((Known { server: claimed.server(), last: Number::NONE, changed: Number::NONE }, came))
        }
        not => Err(Ready::NotBrought(not)),
    }
}

/// Sends a newer program than the one in `looked`.
fn replace<S: OrderSet, W: Way, P>(
    sender: &Sender<'_, W>,
    mut known: Known,
    looked: Looked,
    program: &dyn Fn(Processor) -> Result<Vec<u8>, P>,
    rng: &mut dyn Rng,
) -> Ready<W::Error, P> {
    let have = looked.program.orders;
    // with the same orders the old one can go on: a source of programs that is down keeps nobody from closing a port
    let stays = |known, looked, why| match (have == S::VERSION, why) {
        (true, why) => Ready::TakesOld { known, looked, why },
        (false, Stays::NoFile(why)) => Ready::NoFile(why),
        (false, Stays::NoNewer) => Ready::FileOlder { have },
        (false, Stays::NotTaken(no)) => Ready::NotReplaced(Sent::Ended(Ended::No(no))),
        (false, Stays::Refused(refusal)) => Ready::NotReplaced(Sent::Ended(Ended::Refused(refusal))),
    };
    // the machine would refuse it, so the file is not fetched and sent for nothing
    match looked.keys.entry(&PublicKey::of(&sender.keys.verify_keys())).map(|entry| entry.role) {
        Some(Role::Admin) => return stays(known, looked, Stays::Refused(Refusal::NotAllowed { needs: Role::Owner })),
        Some(Role::Owner) | None => {}
    }
    // it is not asked with `uname`: with a key that opens only orders, the answer would be the one of the program
    let processor = match looked.program.built_for {
        BuiltFor::Linux(processor) => processor,
        BuiltFor::Other => return Ready::OtherMachine,
    };
    let file = match program(processor) {
        Ok(file) => file,
        Err(why) => return stays(known, looked, Stays::NoFile(why)),
    };
    let sha384 = Digest::of(&file);
    if sha384 == looked.program.sha384 {
        return stays(known, looked, Stays::NoNewer);
    }
    let order = frame::Order::NewProgram { sha384, bytes: u64::try_from(file.len()).unwrap_or(u64::MAX) };
    let program = match sender.frame::<S>(&mut known, order, &file, rng) {
        Sent::Ended(Ended::Done(frame::Done::Replaced { program })) => program,
        // nothing was changed, for example because the new one does not start there
        Sent::Ended(Ended::No(no)) => return stays(known, looked, Stays::NotTaken(no)),
        Sent::Ended(Ended::Refused(refusal)) => return stays(known, looked, Stays::Refused(refusal)),
        not => return Ready::NotReplaced(not),
    };
    match program.orders.cmp(&S::VERSION) {
        Ordering::Equal => Ready::Takes { known, came: Came::Replaced, looked: Looked { program, ..looked } },
        Ordering::Greater => Ready::AppOlder { have: program.orders },
        Ordering::Less => Ready::FileOlder { have: program.orders },
    }
}

#[cfg(all(test, unix))]
#[path = "ready_test.rs"]
mod ready_test;

//! The next keys of an account on Azlin servers, made by a mail program.
//!
//! *Example.* Anna's laptop was stolen. She takes it out in AzDrive on her phone and puts the phone away. The servers give the laptop nothing any more,
//! and it still has the keys of yesterday. AzMail runs on her other computer all day. It sees in the signed list that new keys are due, and makes them.
//!
//! What is done, and when, stands in `azcloud_kit::devices::key_round`. Here is the thread that does it as long as a mailbox is open, and what the
//! person hears about it ([`KeysSay`]).

use std::fmt;

#[cfg(feature = "space")]
pub use keeper::Keeper;

/// What a person has to hear about the keys of her account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeysSay {
    /// A server showed something that cannot be right. The text says what.
    Alarm(String),
    /// No device of hers has her key. She finds it with her paper or with two cards.
    HerKey,
    /// Something could not be done, and it is tried again. The text says why.
    Failed(String),
    /// The servers do not say what time it is, so nobody makes a key now.
    NoSignedTime,
    /// Somebody who is out still has the key of the drive, and only a computer of somebody who manages the drive makes the next one.
    AManager,
}

/// In plain English, for a program without a window.
impl fmt::Display for KeysSay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeysSay::Alarm(why) => write!(f, "ALARM: the storage showed something that cannot be right: {why}"),
            // `azdrive cloud` is a device of its own, so its command finds the key only where it is in the account too.
            KeysSay::HerKey => f.write_str(
                "no device of yours has the key of your account; it is on your paper. Where azdrive cloud is in the account, azdrive cloud new-key \
                 --paper FILE --yes brings it back",
            ),
            KeysSay::Failed(why) => write!(f, "the keys of the account could not be brought up to date, and it is tried again: {why}"),
            KeysSay::NoSignedTime => f.write_str("the storage does not say what time it is, so nobody can make a new key now; it is tried again"),
            KeysSay::AManager => {
                f.write_str("somebody who is out still has the key of this drive; it changes when a computer of somebody who manages the drive is on")
            }
        }
    }
}

#[cfg(feature = "space")]
mod keeper {
    use std::{
        sync::{
            mpsc::{self, RecvTimeoutError, Sender},
            Arc, Mutex, MutexGuard, PoisonError,
        },
        thread,
        time::Instant,
    };

    use azcloud_kit::devices::{KeyClock, KeyRound, KeysLeft, ThisDevice};
    use azlin_seams::{OsEntropy, SpaceId};

    use super::KeysSay;

    type Says = Arc<Mutex<Option<KeysSay>>>;

    /// Makes the rounds for the keys of an account on a thread of its own, until it is dropped. A round that goes on then ends by itself, because
    /// its device stops.
    pub struct Keeper {
        says: Says,
        /// Asks for a round at once. The thread also sees when this end is gone.
        asks: Sender<Now>,
    }

    /// The next round is due now.
    struct Now;

    fn locked(says: &Says) -> MutexGuard<'_, Option<KeysSay>> {
        // It is written in one step, so it is whole after a panic too.
        says.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Keeper {
        /// `name` stands in the names of conflict copies. `space` is the drive about which the person hears.
        #[must_use]
        pub fn of(device: &ThisDevice, space: SpaceId, name: &'static str) -> Keeper {
            let device = device.clone();
            let clock = KeyClock::new(Instant::now(), &mut OsEntropy);
            Keeper::runs(clock, space, move || device.key_round(name))
        }

        fn runs(mut clock: KeyClock, space: SpaceId, mut round: impl FnMut() -> KeyRound + Send + 'static) -> Keeper {
            let says = Says::default();
            let (asks, asked) = mpsc::channel();
            let into = Arc::clone(&says);
            let rounds = move || {
                loop {
                    match asked.recv_timeout(clock.wait(Instant::now())) {
                        Ok(Now) => clock.at_once(Instant::now()),
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {
                            let done = round();
                            clock.went(&done, Instant::now());
                            let mut says = locked(&into);
                            let before = says.take();
                            *says = after(before, done.left(space));
                        }
                    }
                }
            };
            if let Err(why) = thread::Builder::new().name(String::from("azlin-keys")).spawn(rounds) {
                *locked(&says) = Some(KeysSay::Failed(why.to_string()));
            }
            Keeper { says, asks }
        }

        /// This program has taken a person or a device out: the next round begins now, or as soon as the one that runs has ended.
        pub fn at_once(&self) {
            // drop: a thread that did not start has said so in `says`
            drop(self.asks.send(Now));
        }

        /// `None`: she does not have to hear anything.
        #[must_use]
        pub fn says(&self) -> Option<KeysSay> {
            locked(&self.says).clone()
        }
    }

    /// What she hears after a round. Without an answer nobody knows more than before.
    fn after(before: Option<KeysSay>, left: KeysLeft<'_>) -> Option<KeysSay> {
        match left {
            KeysLeft::Nothing => None,
            KeysLeft::Alarm(why) => Some(KeysSay::Alarm(why.to_string())),
            KeysLeft::HerKey => Some(KeysSay::HerKey),
            KeysLeft::Failed(why) => Some(KeysSay::Failed(why.to_string())),
            KeysLeft::NoAnswer(_) => before,
            KeysLeft::NoSignedTime => Some(KeysSay::NoSignedTime),
            KeysLeft::AManager => Some(KeysSay::AManager),
        }
    }

    #[cfg(test)]
    #[path = "account_keys_test.rs"]
    mod tests;
}

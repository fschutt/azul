//! The bytes of the orders and of their answers. An order stands in the log of the metadata group,
//! and its answer goes back to the server that somebody asked.
//!
//! Whoever adds an order writes its bytes beside it, with three macros:
//!
//! ```text
//! variants_in_bytes! { LinksCmd {
//!     1 => Create(create),
//!     2 => Revoke { account, link },
//!     3 => ForgetAll,
//! } }
//! fields_in_bytes! { LinkCounts { files, size } }
//! messages_in_bytes! { LinkCreate, LinkUpdate }
//! ```
//!
//! - The number of a variant is never used again for another one.
//! - The fields are named in the order in which they are written. One that is left out does not
//!   compile.
//! - `messages_in_bytes!` is for the messages of azlin/1, which have a form of their own. Two fields
//!   that contradict each other are refused here as well, and not only by the server that somebody
//!   asked.
//!
//! The reader is strict ([`crate::canon`]): what it accepts has exactly one form. An order that
//! does not read is answered with an error and never guessed at.

use azlin_contract::ReadOnlyWhy;
use azlin_seams::RestoreEpoch;
use azlin_wire::head::Header;

use super::command::{Answer, Command, Refresh};
use super::tick::{TickCmd, Ticked};
use super::{Broken, Stopped};
use crate::canon::{Canon, Reader, Writer};
use crate::check::AccountSays;
use crate::error::CanonError;
use crate::store::PageLimit;

/// The bytes of an enum that stands elsewhere: the number of the variant, then what is in it.
macro_rules! variants_in_bytes {
    ($name:ident {
        $(
            $number:literal => $variant:ident
                $( ( $($one:ident),+ $(,)? ) )?
                $( { $($field:ident),+ $(,)? } )?
        ),+ $(,)?
    }) => {
        impl $crate::canon::Canon for $name {
            fn put(&self, w: &mut $crate::canon::Writer) {
                match self {
                    $(
                        $name::$variant $( ( $($one),+ ) )? $( { $($field),+ } )? => {
                            w.u8($number);
                            $( $( $crate::canon::Canon::put($one, w); )+ )?
                            $( $( $crate::canon::Canon::put($field, w); )+ )?
                        }
                    )+
                }
            }

            fn get(
                r: &mut $crate::canon::Reader<'_>,
            ) -> Result<$name, $crate::error::CanonError> {
                match r.u8()? {
                    $(
                        $number => {
                            $( $( let $one = $crate::canon::Canon::get(r)?; )+ )?
                            $( $( let $field = $crate::canon::Canon::get(r)?; )+ )?
                            Ok($name::$variant $( ( $($one),+ ) )? $( { $($field),+ } )?)
                        }
                    )+
                    _ => Err($crate::error::CanonError::BadTag(stringify!($name))),
                }
            }
        }
    };
}

/// The bytes of a struct that stands elsewhere: its fields, one after the other.
macro_rules! fields_in_bytes {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        impl $crate::canon::Canon for $name {
            fn put(&self, w: &mut $crate::canon::Writer) {
                let $name { $($field),+ } = self;
                $( $crate::canon::Canon::put($field, w); )+
            }

            fn get(
                r: &mut $crate::canon::Reader<'_>,
            ) -> Result<$name, $crate::error::CanonError> {
                $( let $field = $crate::canon::Canon::get(r)?; )+
                Ok($name { $($field),+ })
            }
        }
    };
}

/// The bytes of messages of azlin/1: a length, then the message as it goes over the network.
macro_rules! messages_in_bytes {
    ($($message:ty),+ $(,)?) => {
        $(
            impl $crate::canon::Canon for $message {
                fn put(&self, w: &mut $crate::canon::Writer) {
                    $crate::dispatch::bytes::put_message(self, w);
                }

                // the reader that does the most for this message
                #[allow(clippy::needless_borrow)]
                fn get(
                    r: &mut $crate::canon::Reader<'_>,
                ) -> Result<$message, $crate::error::CanonError> {
                    use $crate::dispatch::bytes::reading::{AsBody, AsHeader, AsQuestion, Of};
                    let of = Of::<$message>::new();
                    (&&&of).read_from(r)
                }
            }
        )+
    };
}

mod map;
mod own;
mod session;

/// Writes a message.
///
/// A message with a field over its limit has no bytes. An empty text stands for it, and no reader
/// takes that for a message. So the leader, who reads an order before it goes into the log, finds
/// it.
pub fn put_message<M: Header>(message: &M, w: &mut Writer) {
    match message.encode() {
        Ok(bytes) => w.blob(&bytes),
        Err(_) => w.blob(&[]),
    }
}

/// How a message is read. A body and a question can say whether their fields fit together
/// (`Body::check`, `Ask::check`), and the rest is only taken apart.
///
/// Each message has the best of three readers, and nobody has to choose it: the compiler takes the
/// first of the three traits that the message has, by the number of references in front of
/// [`Of`](reading::Of). With a macro for each of them, one wrong word would leave a check out, and
/// nobody would see it.
pub mod reading {
    use core::marker::PhantomData;

    use azlin_wire::bad::Bad;
    use azlin_wire::body::Body;
    use azlin_wire::head::Header;
    use azlin_wire::question::Ask;

    use crate::canon::Reader;
    use crate::error::CanonError;

    /// A message that is to be read.
    #[derive(Debug)]
    pub struct Of<M>(PhantomData<M>);

    impl<M> Of<M> {
        /// The reader of this message.
        #[allow(clippy::new_without_default)]
        pub const fn new() -> Of<M> {
            Of(PhantomData)
        }
    }

    /// The bytes of one message. It knows its own longest form and compares that first.
    fn take<M: Header>(
        r: &mut Reader<'_>,
        read: impl FnOnce(&[u8]) -> Result<M, Bad>,
    ) -> Result<M, CanonError> {
        let most = r.remaining();
        read(r.blob(most)?).map_err(|_| CanonError::BadValue(M::NAME))
    }

    /// The body of a message.
    pub trait AsBody<M> {
        /// Reads it.
        ///
        /// # Errors
        /// The bytes are not this body in its one form, or its fields contradict each other.
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError>;
    }

    impl<M: Body> AsBody<M> for &&Of<M> {
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError> {
            take(r, M::read)
        }
    }

    /// A question.
    pub trait AsQuestion<M> {
        /// Reads it.
        ///
        /// # Errors
        /// The bytes are not this question in its one form, or its fields contradict each other.
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError>;
    }

    impl<M: Ask> AsQuestion<M> for &Of<M> {
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError> {
            take(r, |bytes| {
                let asked = M::decode(bytes)?;
                asked.check()?;
                Ok(asked)
            })
        }
    }

    /// Any other part of a message.
    pub trait AsHeader<M> {
        /// Reads it.
        ///
        /// # Errors
        /// The bytes are not this part in its one form.
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError>;
    }

    impl<M: Header> AsHeader<M> for Of<M> {
        fn read_from(&self, r: &mut Reader<'_>) -> Result<M, CanonError> {
            take(r, M::decode)
        }
    }
}

// ---- the order and the answer -------------------------------------------------------------------

variants_in_bytes! { Command {
    1 => Refresh(refresh),
    2 => Enroll(cmd),
    3 => TeamLog(cmd),
    4 => Spaces(cmd),
    5 => Sync(cmd),
    6 => Guests(cmd),
    7 => Links(cmd),
    8 => Requests(cmd),
    9 => Watch(cmd),
    10 => Entitlement(cmd),
    11 => Operator(cmd),
    12 => KeyRevocation(cmd),
    13 => GroupKey(cmd),
    14 => Tick(cmd),
    15 => Map(cmd),
    16 => Invitation(cmd),
    17 => Erase(cmd),
} }

variants_in_bytes! { Answer {
    0 => Stopped(why),
    1 => Refresh(outcome),
    2 => Enroll(reply),
    3 => TeamLog(reply),
    4 => Spaces(reply),
    5 => Sync(reply),
    6 => Guests(reply),
    7 => Links(reply),
    8 => Requests(reply),
    9 => Watch(reply),
    10 => Account(outcome),
    12 => KeyRevocation(outcome),
    13 => GroupKey(outcome),
    14 => Tick(done),
    15 => Map(reply),
    16 => Invitation(outcome),
    17 => Erase(reply),
} }

fields_in_bytes! { Refresh { cmd, signs_with } }

variants_in_bytes! { Stopped {
    1 => NoSuchAccount,
    2 => Account(says),
    3 => AnotherKeyIsActive,
    4 => Contradiction(broken),
    5 => TimeNotAgreed,
} }

variants_in_bytes! { AccountSays {
    1 => ReadOnly(why),
    2 => Banned,
    3 => Closed,
} }

impl Canon for Broken {
    fn put(&self, w: &mut Writer) {
        w.blob(self.name().as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<Broken, CanonError> {
        let name = r.text(Broken::NAME_MOST)?;
        Broken::heard(name).ok_or(CanonError::BadValue("Broken"))
    }
}

// ---- the regular work ---------------------------------------------------------------------------

impl Canon for TickCmd {
    fn put(&self, w: &mut Writer) {
        w.count(self.limit.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<TickCmd, CanonError> {
        let rows = r.count()?;
        match PageLimit::new(rows) {
            // a number above the largest page would come out as another one
            Ok(limit) if limit.get() == rows => Ok(TickCmd { limit }),
            Ok(_) | Err(_) => Err(CanonError::BadValue("PageLimit")),
        }
    }
}

fields_in_bytes! { Ticked { teams, begins, revocations, invitations, accounts, keys, sync } }

// ---- what several parts use ---------------------------------------------------------------------

impl<T: Canon, E: Canon> Canon for Result<T, E> {
    fn put(&self, w: &mut Writer) {
        match self {
            Ok(value) => {
                w.u8(1);
                value.put(w);
            }
            Err(why) => {
                w.u8(0);
                why.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Result<T, E>, CanonError> {
        match r.u8()? {
            1 => T::get(r).map(Ok),
            0 => E::get(r).map(Err),
            _ => Err(CanonError::BadTag("result")),
        }
    }
}

impl Canon for RestoreEpoch {
    fn put(&self, w: &mut Writer) {
        w.u64(self.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<RestoreEpoch, CanonError> {
        Ok(RestoreEpoch::new(r.u64()?))
    }
}

variants_in_bytes! { ReadOnlyWhy {
    0 => Unknown,
    1 => Unpaid,
    2 => LockdownPending,
    3 => Operator,
    4 => Archived,
    5 => Moving,
    6 => Closing,
} }

// ---- the parts without an order so far ----------------------------------------------------------

/// An enum without a variant has no bytes.
macro_rules! empty_so_far {
    ($($part:ident :: $name:ident),+ $(,)?) => {
        $(
            impl Canon for super::$part::$name {
                fn put(&self, _w: &mut Writer) {
                    match *self {}
                }

                fn get(_r: &mut Reader<'_>) -> Result<super::$part::$name, CanonError> {
                    Err(CanonError::BadTag(stringify!($name)))
                }
            }
        )+
    };
}

// Whoever puts the first order into his file takes his line away here, and writes the bytes beside
// his two enums. The empty lines between them let two of us do that at the same time.

empty_so_far!(enroll::EnrollCmd, enroll::EnrollReply);

empty_so_far!(guests::GuestsCmd, guests::GuestsReply);

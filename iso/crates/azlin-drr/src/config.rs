//! What a line is started with. Every number is checked once, in [`Drr::new`](crate::Drr::new).

use std::num::NonZeroU32;

use azlin_proto::units::ByteSize;

/// A piece of work may cost at most so many quanta. Bigger work has to be cut by whoever brings it, because a disk
/// that has begun with a piece cannot be taken away from it.
pub(crate) const QUANTA_OF_ONE_ITEM: u64 = 8;
/// With a bigger quantum the sums could leave 64 bits.
const QUANTUM_MOST: ByteSize = ByteSize::tib(1);

/// How much an account gets in each round, compared with the others.
///
/// It is given with each piece of work and comes from what the account pays for. The newest one counts for all of its
/// line. It is small on purpose: in one round an account gets its weight times the quantum in one go, and everybody
/// behind it waits that long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Weight(NonZeroU32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a weight is a number from 1 to {most}, not {asked}", most = Weight::MOST)]
pub struct WeightError {
    pub asked: u32,
}

impl Weight {
    /// Everybody the same.
    pub const EQUAL: Weight = Weight(NonZeroU32::MIN);
    pub const MOST: u32 = 64;

    pub const fn new(asked: u32) -> Result<Weight, WeightError> {
        match NonZeroU32::new(asked) {
            Some(n) if asked <= Weight::MOST => Ok(Weight(n)),
            Some(_) | None => Err(WeightError { asked }),
        }
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// How many of each 1,000 bytes the work of the server itself may take while customers wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BackgroundShare(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the server's own work gets 0 to {most} of 1000, not {asked}", most = BackgroundShare::MOST)]
pub struct ShareError {
    pub asked: u16,
}

impl BackgroundShare {
    /// It is only done while no customer waits.
    pub const ONLY_WHEN_IDLE: BackgroundShare = BackgroundShare(0);
    /// A tenth always stays for the customers.
    pub const MOST: u16 = 900;

    pub const fn new(asked: u16) -> Result<BackgroundShare, ShareError> {
        if asked > BackgroundShare::MOST {
            return Err(ShareError { asked });
        }
        Ok(BackgroundShare(asked))
    }

    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// The work of the server itself: it makes lost pieces again and checks old ones. It belongs to no account.
///
/// It has places of its own, so customers cannot fill the line in front of a repair, and a long repair takes no place
/// from a customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Background {
    pub share: BackgroundShare,
    /// How many pieces of it may wait.
    pub cap: usize,
}

/// The numbers of one line.
///
/// For a disk the quantum is 1 MiB and a piece of work costs its bytes. For the leader of a metadata group it is 1,
/// and each request costs 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// What an account of weight 1 gets in each round.
    pub quantum: ByteSize,
    /// What a piece of work costs at least. Deleting a file moves no bytes, and a disk needs time for it anyway:
    /// without this a million of them would go through in one round.
    pub least_cost: ByteSize,
    /// How many pieces of one account may wait.
    pub per_key_cap: usize,
    /// How many pieces of all accounts together may wait. One place is kept for each account that has none waiting, so an
    /// account that is alone reaches its `per_key_cap` only when this is `per_key_cap + max_keys - 1` at least. Less is
    /// refused: with 1,024 places and 1,024 accounts only one piece of it could wait.
    pub total_cap: usize,
    /// How many accounts may have work waiting. `total_cap` has a place for each of them.
    pub max_keys: usize,
}

/// Numbers with which a line would not work. They stop the start of the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("the quantum is {asked:?}: it has to be between 1 byte and {most:?}", most = QUANTUM_MOST)]
    Quantum { asked: ByteSize },
    #[error(
        "a piece of work costs at least {asked:?}: it has to be between 1 byte and one quantum"
    )]
    LeastCost { asked: ByteSize },
    #[error("no piece of an account may wait")]
    NoPlaceForAPiece,
    #[error("no account may have work waiting")]
    NoPlaceForAnAccount,
    #[error("{total_cap} places are too few for {max_keys} accounts: each of them needs one")]
    FewerPlacesThanAccounts { total_cap: usize, max_keys: usize },
    #[error(
        "of {total_cap} places one is kept for each of the other accounts, so an account that is alone never has \
         {per_key_cap} pieces waiting: that needs {needs} places"
    )]
    AnAccountAloneFindsNoPlace {
        per_key_cap: usize,
        total_cap: usize,
        needs: usize,
    },
    #[error("no piece of the server's own work may wait")]
    NoPlaceForTheServer,
}

impl Config {
    pub(crate) fn check(self, background: Option<Background>) -> Result<(), ConfigError> {
        if self.quantum.is_zero() || self.quantum > QUANTUM_MOST {
            return Err(ConfigError::Quantum {
                asked: self.quantum,
            });
        }
        if self.least_cost.is_zero() || self.least_cost > self.quantum {
            return Err(ConfigError::LeastCost {
                asked: self.least_cost,
            });
        }
        if self.per_key_cap == 0 {
            return Err(ConfigError::NoPlaceForAPiece);
        }
        if self.max_keys == 0 {
            return Err(ConfigError::NoPlaceForAnAccount);
        }
        if self.total_cap < self.max_keys {
            return Err(ConfigError::FewerPlacesThanAccounts {
                total_cap: self.total_cap,
                max_keys: self.max_keys,
            });
        }
        let needs = self.per_key_cap.saturating_add(self.max_keys - 1);
        if self.total_cap < needs {
            return Err(ConfigError::AnAccountAloneFindsNoPlace {
                per_key_cap: self.per_key_cap,
                total_cap: self.total_cap,
                needs,
            });
        }
        match background {
            Some(Background { cap: 0, .. }) => Err(ConfigError::NoPlaceForTheServer),
            Some(_) | None => Ok(()),
        }
    }

    /// The most that one piece of work may cost.
    pub(crate) const fn dearest(self) -> ByteSize {
        self.quantum.saturating_mul(QUANTA_OF_ONE_ITEM)
    }
}

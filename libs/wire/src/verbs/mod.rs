//! The questions and answers of the verbs, in files by what they are about. A question has the name of its verb, its answer the same name with
//! `Answer` behind it: [`PackPut`] and [`PackPutAnswer`]. Verbs that add to a signed list have one answer together, [`EntryAdded`].

pub mod chain;
pub mod data;
pub mod devices;
pub mod durability;
pub mod links;
pub mod logs;
pub mod orders;
pub mod papers;
pub mod region;
pub mod requests;
pub mod session;
pub mod shards;
pub mod space;
pub mod team;
pub mod watch;

pub use chain::*;
pub use data::*;
pub use devices::*;
pub use durability::*;
pub use links::*;
pub use logs::*;
pub use orders::*;
pub use papers::*;
pub use region::*;
pub use requests::*;
pub use session::*;
pub use shards::*;
pub use space::*;
pub use team::*;
pub use watch::*;

/// What the answers and the bodies here name and another crate owns.
pub use crate::ids::{
    Again, CosignedBy, Cosigner, Named, ObjectClass, PasskeyProof, Place, RecordPlace, Way,
};

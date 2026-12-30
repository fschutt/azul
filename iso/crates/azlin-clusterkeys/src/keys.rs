//! Every kind of key that a cluster has.
//!
//! One list, read by the code that makes the recovery kit and by the page that says what is missing. A new kind of key does not compile
//! until somebody has said what its loss means and where its second copy lies.

use azul_crypto::key_loss::Loss;

use crate::kit::Part;

macro_rules! each {
    ($(#[$doc:meta])* $name:ident { $($(#[$what:meta])* $one:ident,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($(#[$what])* $one,)+
        }

        impl $name {
            /// All of them, made from the list itself, so none is left out.
            pub const ALL: &'static [$name] = &[$($name::$one,)+];
        }
    };
}
pub(crate) use each;

each! {
    /// A kind of key, or of access, that the operator of a cluster has.
    ClusterKey {
        /// Vouches for the map keys. Its name stands in every connection text.
        Root,
        /// Signs the maps, the price lists and the record of a restore.
        Map,
        /// Stands in for the paired phone when the list of approvers has to change and no phone is left.
        Approver,
        /// Signs what a customer has paid for.
        Payments,
        /// The identity key and the credential keys of a metadata group. The voters make them and keep them.
        Group,
        /// The one secret of a server, from which its other keys come.
        Server,
        /// Seals the names and the lists of the off-site copy.
        CopySeal,
        /// Opens the account at the provider of the off-site copy.
        CopyLogin,
        /// Opens the daily export of the databases.
        Export,
        /// Opens a database.
        Database,
        /// Signs the images and the programs that the servers run.
        Release,
    }
}

/// Where the second copy of a key lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondCopy {
    /// In the recovery kit, as this part of it.
    Kit(Part),
    /// In three shares, any two of which give it back.
    Shares,
    /// There is none. This says how a new key takes the place of the lost one.
    Replaced(&'static str),
}

impl ClusterKey {
    /// Whether the loss of the only copy can be made good.
    pub const fn loss(self) -> Loss {
        match self {
            // the apps know the root by its name: maps under another root are maps of another cluster
            ClusterKey::Root => Loss::Final,
            // without phones and without this key nobody can name a new approver
            ClusterKey::Approver => Loss::Final,
            // what is sealed or encrypted already opens with this key alone
            ClusterKey::CopySeal | ClusterKey::Export => Loss::Final,
            // every server takes only what this key signed
            ClusterKey::Release => Loss::Final,
            ClusterKey::Map
            | ClusterKey::Payments
            | ClusterKey::Group
            | ClusterKey::Server
            | ClusterKey::CopyLogin
            | ClusterKey::Database => Loss::Renewable,
        }
    }

    #[must_use]
    pub const fn second_copy(self) -> SecondCopy {
        match self {
            ClusterKey::Root => SecondCopy::Kit(Part::Root),
            ClusterKey::Map => SecondCopy::Kit(Part::NextMapKey),
            ClusterKey::Approver => SecondCopy::Kit(Part::Approver),
            ClusterKey::CopySeal => SecondCopy::Kit(Part::CopySeal),
            // renewable at the provider, but only by somebody who still gets into the account there
            ClusterKey::CopyLogin => SecondCopy::Kit(Part::CopyPassword),
            ClusterKey::Export => SecondCopy::Kit(Part::Export),
            ClusterKey::Payments | ClusterKey::Release => SecondCopy::Shares,
            ClusterKey::Group => {
                SecondCopy::Replaced("the voters make new ones, and the next map names them")
            }
            ClusterKey::Server => {
                SecondCopy::Replaced("a new server makes its own, and the next map names it")
            }
            ClusterKey::Database => {
                SecondCopy::Replaced("made on the page of the provider of the databases")
            }
        }
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;

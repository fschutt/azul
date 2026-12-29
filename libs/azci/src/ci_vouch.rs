//! Who vouches for the files of a run that lie in a place: the machine that ran it signs their list, and another machine takes the list when the one
//! that signed it is in its network.
//!
//! ```text
//! PLACE/<RUN>/outputs.json   the list of the files, each with its sha384
//!             outputs.sig    {"v":1,"signer":"<id of the machine>","keys":"<hex of its public keys>","sig":"<hex>"}, over every byte of the list
//! ```
//!
//! Whoever can write to the place can exchange a file, its digest in the list and the signature. They cannot make the signature of a machine of the
//! network: the id of a machine is the digest of its keys, and the list of the members names the ids.

use std::fmt;

/// The name of the signature, beside the list.
pub const NAME: &str = "outputs.sig";
/// The most bytes of it that are read.
pub const MOST_BYTES: u64 = 128 << 10;

/// Whose keys sign and whose list of members is asked.
#[derive(Clone, Debug)]
pub enum Voucher {
    /// This machine.
    Here,
    /// Nobody, as in a build without the mesh.
    #[cfg(test)]
    Nobody,
    #[cfg(all(test, feature = "mesh"))]
    At(crate::mesh::net::util::Home),
}

/// What signing a list gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    /// The text of the file [`NAME`].
    #[cfg(feature = "mesh")]
    Made(String),
    /// This machine is in no network, so its signature would say nothing to another one.
    NoNetwork,
}

/// Why nobody vouches for a list. A build without the mesh knows no machine, so it cannot tell more than the first two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unvouched {
    NotSigned,
    /// This machine is in no network and knows nobody.
    NoNetwork,
    /// The machine that signed is not in the network of this one.
    #[cfg(feature = "mesh")]
    Stranger,
    /// The signature is not one of this list.
    #[cfg(feature = "mesh")]
    Changed(String),
    /// The list of the members of this machine cannot be read.
    #[cfg(feature = "mesh")]
    Unknown(String),
}

impl Unvouched {
    /// Whether a person can take the files all the same. A signature that is there and wrong says that somebody changed something.
    pub fn is_for_a_person(&self) -> bool {
        match self {
            Unvouched::NotSigned | Unvouched::NoNetwork => true,
            #[cfg(feature = "mesh")]
            Unvouched::Stranger => true,
            #[cfg(feature = "mesh")]
            Unvouched::Changed(_) | Unvouched::Unknown(_) => false,
        }
    }
}

impl fmt::Display for Unvouched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unvouched::NotSigned => f.write_str("the list of its files is not signed"),
            Unvouched::NoNetwork => f.write_str("this machine is in no network, so it knows no machine that could have signed the list of its files"),
            #[cfg(feature = "mesh")]
            Unvouched::Stranger => f.write_str("the list of its files is signed by a machine that is not in your network"),
            #[cfg(feature = "mesh")]
            Unvouched::Changed(why) => write!(f, "the list of its files was changed after it was signed: {why}"),
            #[cfg(feature = "mesh")]
            Unvouched::Unknown(why) => write!(f, "the machines of your network cannot be read: {why}"),
        }
    }
}

impl Voucher {
    /// Signs the text of a list.
    pub fn sign(&self, list: &str) -> Result<Signature, String> {
        #[cfg(feature = "mesh")]
        if let Some(home) = self.home()? {
            return signed::sign(&home, list);
        }
        let _ = list;
        Ok(Signature::NoNetwork)
    }

    /// The name of the machine of this network that signed the list. `signature` is the text of the file beside it, when there is one.
    pub fn check(&self, list: &str, signature: Option<&str>) -> Result<String, Unvouched> {
        let signature = signature.ok_or(Unvouched::NotSigned)?;
        #[cfg(feature = "mesh")]
        if let Some(home) = self.home().map_err(Unvouched::Unknown)? {
            return signed::check(&home, list, signature);
        }
        // drop: a build without the mesh has no keys to check with, so nobody reads the two
        let _ = (list, signature);
        Err(Unvouched::NoNetwork)
    }

    #[cfg(feature = "mesh")]
    fn home(&self) -> Result<Option<crate::mesh::net::util::Home>, String> {
        use crate::mesh::net::util::Home;
        match self {
            // the keyring asks a person who is there, and nobody else
            Voucher::Here if std::io::IsTerminal::is_terminal(&std::io::stdin()) => Home::open().map(Some),
            Voucher::Here => Home::open_quietly().map(Some),
            #[cfg(test)]
            Voucher::Nobody => Ok(None),
            #[cfg(test)]
            Voucher::At(home) => Ok(Some(home.clone())),
        }
    }
}

#[cfg(feature = "mesh")]
mod signed {
    use azlin_mesh::Id;
    use serde_json::{json, Value};

    use super::{Signature, Unvouched};
    use crate::mesh::net::{
        keys::{self, DOMAIN_RUN, MAX_SIG_BYTES},
        members,
        util::{hex, unhex, Home},
    };

    pub fn sign(home: &Home, list: &str) -> Result<Signature, String> {
        let Some((_, view)) = members::load(home)? else { return Ok(Signature::NoNetwork) };
        let own = keys::load_or_create(home)?;
        if view.find(&own.id()).is_none() {
            return Err(members::not_in_own_list(home, &view.name));
        }
        let made = keys::sign(&own, DOMAIN_RUN, list.as_bytes())?;
        Ok(Signature::Made(format!("{}\n", json!({"v": 1, "signer": own.id_text(), "keys": own.keys_hex(), "sig": hex(&made)}))))
    }

    pub fn check(home: &Home, list: &str, signature: &str) -> Result<String, Unvouched> {
        let changed = |why: &str| Unvouched::Changed(why.to_string());
        let value: Value = serde_json::from_str(signature).map_err(|_| changed("the signature is no JSON"))?;
        if value["v"] != 1 {
            return Err(changed("the signature is of a version that this azci does not read"));
        }
        let field = |key: &str| value[key].as_str().ok_or_else(|| Unvouched::Changed(format!("the signature has no {key:?}")));
        let signer = Id::parse(field("signer")?).ok_or_else(|| changed("the signature names no machine"))?;
        let Some((_, view)) = members::load(home).map_err(Unvouched::Unknown)? else { return Err(Unvouched::NoNetwork) };
        let member = view.find(&signer).ok_or(Unvouched::Stranger)?;
        let keys = keys::keys_of_id(&signer, field("keys")?).map_err(Unvouched::Changed)?;
        let made = unhex(field("sig")?, MAX_SIG_BYTES).map_err(Unvouched::Changed)?;
        keys::verify(&keys, DOMAIN_RUN, list.as_bytes(), &made).map_err(Unvouched::Changed)?;
        Ok(member.name.clone())
    }
}

#[cfg(all(test, feature = "mesh"))]
#[path = "ci_vouch_test.rs"]
mod tests;

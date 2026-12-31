//! Whether this computer is out of its account, for a program that hears so from a server.
//!
//! [`sign_out`](super::sign_out) takes this computer out. Here nothing is sent. A server that says "you are out" can be one that was broken into, and
//! a program that answered with a sign-out would do what that server wants. So the program asks with [`leaves_if_out`] whether a signed entry
//! shows it.

use azlin_client::proof::Out;

use super::{
    fault::Fault,
    folder::{here, AccountFolder, Here, Starts},
    this_device::ThisDevice,
};

/// What came of [`leaves_if_out`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfOut {
    /// A signed entry has taken this computer out, and it has no key of the account any more. The answer says who ordered that.
    Left(Out),
    /// A server takes this computer, so it is in. Nothing was changed.
    StillIn,
}

/// Deletes the keys of this computer when the signed log shows that it is out of the account for good. No other program may have the folder open, so an
/// app that runs stops its own [`ThisDevice`] first.
///
/// # Errors
///
/// No server shows the signed entry ([`Fault::NotConfirmed`]), the person is only suspended ([`Fault::SignedOut`]), or none answers. Then the keys are
/// still here.
pub fn leaves_if_out(folder: &AccountFolder, starts: &Starts) -> Result<IfOut, Fault> {
    let account = match here(folder)? {
        Here::In(account) => account,
        Here::Nobody => {
            // The last time this program ended while it deleted the keys.
            folder.finishes_leaving()?;
            return Err(Fault::NoAccount);
        }
        Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) => {
            return Err(Fault::HalfOpened)
        }
    };
    let device = ThisDevice::start(folder, &account.address, starts)?;
    let shown = match device.renew() {
        Ok(()) => Ok(None),
        Err(Fault::SignedOut(_)) => device.is_shown_out(account.member).map(Some),
        Err(why) => Err(why),
    };
    device.stop();
    ends(folder, shown)
}

fn ends(folder: &AccountFolder, shown: Result<Option<Out>, Fault>) -> Result<IfOut, Fault> {
    match shown? {
        Some(out) => {
            folder.leaves()?;
            Ok(IfOut::Left(out))
        }
        None => Ok(IfOut::StillIn),
    }
}

#[cfg(test)]
#[path = "is_out_test.rs"]
mod is_out_test;

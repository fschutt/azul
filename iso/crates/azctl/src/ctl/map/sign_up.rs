//! `azctl map sign-up`: how somebody gets an account in the cluster.
//!
//! ```text
//! azctl map sign-up paid                          who pays gets what he paid for
//! azctl map sign-up invited                       who has an invitation (this is how a cluster begins)
//! azctl map sign-up free --size 5GB --seats 1     whoever asks gets this much
//! ```
//!
//! It stands in the signed map because a free account has no paper that a server could check. The word of the operator reaches every voter
//! of the metadata group this way, and a server that somebody took over gives no storage away.

use azlin_proto::placement::map::{AccountKind, ClusterMap, FreeAccount, SignUp};
use azlin_proto::units::ByteSize;

use super::super::control::parse_size;
use super::super::out;

/// The three ways, as a person writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Way {
    /// Whoever pays.
    Paid,
    /// Whoever has an invitation.
    Invited,
    /// Whoever asks.
    Free,
}

/// What follows `azctl map sign-up`.
#[derive(clap::Args, Debug, Clone, Copy)]
pub struct SignUpArgs {
    /// How somebody gets an account.
    #[arg(value_enum)]
    way: Way,
    /// With `free`: how much a free account can store, e.g. 5GB
    #[arg(long, value_parser = parse_size)]
    size: Option<ByteSize>,
    /// With `free`: how many people can belong to it (default: 1)
    #[arg(long)]
    seats: Option<u32>,
    /// With `free`: personal, family, team or business (default: personal)
    #[arg(long)]
    kind: Option<AccountKind>,
}

impl SignUpArgs {
    /// # Errors
    /// `free` without a size, or one of the other two with something that only a free account has.
    pub fn read(self) -> anyhow::Result<SignUp> {
        let SignUpArgs {
            way,
            size,
            seats,
            kind,
        } = self;
        let refused = |why: &str| out::err(out::REFUSED, why);
        let plain = |sign_up: SignUp| match (size, seats, kind) {
            (None, None, None) => Ok(sign_up),
            _ => Err(refused("--size, --seats and --kind belong to `free`")),
        };
        match way {
            Way::Paid => plain(SignUp::Paid),
            Way::Invited => plain(SignUp::Invited),
            Way::Free => {
                let size = size.ok_or_else(|| {
                    refused("say how much a free account can store, e.g. `azctl map sign-up free --size 5GB`")
                })?;
                Ok(SignUp::Free(FreeAccount {
                    kind: kind.unwrap_or(AccountKind::Personal),
                    bytes: size.get(),
                    seats: seats.unwrap_or(1),
                }))
            }
        }
    }
}

/// Sets it in the draft.
///
/// # Errors
/// A free account without room or without a person, or `paid` before the draft says where ([`super::pay_at`]).
pub fn set_sign_up(map: &mut ClusterMap, sign_up: SignUp) -> anyhow::Result<()> {
    sign_up
        .check()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    map.pay_at.fits(sign_up).map_err(|why| {
        let help = "name the site first, e.g. `azctl map pay-at pay.example.com`";
        out::err(out::REFUSED, format!("{why}: {help}"))
    })?;
    map.sign_up = sign_up;
    Ok(())
}

/// As the list of the changes shows it. The size stands there to the byte as well: between two sizes that both read `5.0 GB` is a change
/// that the operator has to see.
pub fn sign_up_words(sign_up: &SignUp) -> String {
    match *sign_up {
        SignUp::Paid => "paid".to_string(),
        SignUp::Invited => "invited".to_string(),
        SignUp::Free(FreeAccount { kind, bytes, seats }) => format!(
            "free: {kind}, {} ({bytes} bytes), seats: {seats}",
            ByteSize::new(bytes).si()
        ),
    }
}

#[cfg(test)]
#[path = "sign_up_tests.rs"]
mod tests;

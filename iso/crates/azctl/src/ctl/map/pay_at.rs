//! `azctl map pay-at`: where somebody pays for storage in the cluster.
//!
//! ```text
//! azctl map pay-at pay.example.com      an app shows this name and opens it over https
//! azctl map pay-at nobody               nobody takes money here (this is how a cluster begins)
//! ```
//!
//! It is the name alone, without `https://`, port or path. `azctl map sign-up paid` needs it before.

use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::names::HostName;
use azlin_proto::placement::pay_at::PayAt;

use super::super::out;

/// The word for [`PayAt::Nobody`]. No host has this name, because it has no dot.
const NOBODY: &str = "nobody";

/// What follows `azctl map pay-at`.
#[derive(clap::Args, Debug, Clone)]
pub struct PayAtArgs {
    /// The site, e.g. pay.example.com, or `nobody`
    #[arg(value_parser = read)]
    site: PayAt,
}

impl PayAtArgs {
    #[must_use]
    pub fn read(self) -> PayAt {
        self.site
    }
}

fn read(word: &str) -> Result<PayAt, String> {
    if word == NOBODY {
        return Ok(PayAt::Nobody);
    }
    match HostName::parse(word) {
        Ok(host) => Ok(PayAt::Site { host }),
        Err(why) => Err(why.to_string()),
    }
}

/// Sets it in the draft.
///
/// # Errors
/// `nobody`, while an account costs money in this draft.
pub fn set_pay_at(map: &mut ClusterMap, pay_at: PayAt) -> anyhow::Result<()> {
    pay_at.fits(map.sign_up).map_err(|why| {
        let help = "choose another way first, e.g. `azctl map sign-up invited`";
        out::err(out::REFUSED, format!("{why}: {help}"))
    })?;
    map.pay_at = pay_at;
    Ok(())
}

/// As the operator writes it.
#[must_use]
pub fn pay_at_words(pay_at: &PayAt) -> String {
    match pay_at {
        PayAt::Nobody => NOBODY.to_string(),
        PayAt::Site { host } => host.to_string(),
    }
}

#[cfg(test)]
#[path = "pay_at_tests.rs"]
mod tests;

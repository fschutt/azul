//! `pay.sign`: the payments key signs an entitlement. The function has no network and no database.
//!
//! It signs what `pay.settle` or `pay.redeem` sealed ([`For::Owed`]), and an invitation that the operator sealed
//! ([`For::Invite`]). Whoever brings a paper cannot change it, so anybody may bring one: the app of somebody who has just
//! paid, and `azctl pay deliver`.

use azlin_creds::{sign_entitlement, EntitlementClaims, EntitlementFor, SeedSigner};
use azlin_fn::{Failed, Refused, Wrong};
use azlin_keys::OsEntropy;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{b64, b64_decode};
use azlin_token::pay_asks::{is_now, For, Invitation, SharedKey, Signed, ToSign, MOST_PAPERS};

use crate::desk::shared_key;
use crate::settings::Settings;

/// The keys of this function.
pub struct Keys {
    payments: SeedSigner,
    owed: SharedKey,
    invite: SharedKey,
}

impl Keys {
    /// # Errors
    ///
    /// A key is missing, or is none.
    pub fn of(settings: &Settings) -> Result<Keys, Wrong> {
        let none = || Failed("PAYMENTS_KEY is no key of a signer in base64".to_string());
        let secret = b64_decode(settings.need("PAYMENTS_KEY")?).ok_or_else(none)?;
        Ok(Keys {
            payments: SeedSigner::from_secret(&secret).map_err(|_| none())?,
            owed: shared_key(settings, "OWED_KEY", For::Owed)?,
            invite: shared_key(settings, "INVITE_KEY", For::Invite)?,
        })
    }

    /// The signed entitlements, in the order of the ask: all of them, or none.
    ///
    /// # Errors
    ///
    /// A seal does not fit, or a paper is not what its seal is for.
    pub fn sign(&self, ask: &str, now: UnixSecs<WorkerClock>) -> Result<Signed, Wrong> {
        let no = |why: &str| Refused(why.to_string());
        let ask: ToSign = serde_json::from_str(ask).map_err(|_| no("This is no paper."))?;
        let papers = match ask {
            ToSign::Owed { papers } => {
                if papers.len() > MOST_PAPERS as usize {
                    return Err(no("These are too many papers at once."));
                }
                if !papers
                    .iter()
                    .all(|one| self.owed.fits(&one.claims, &one.seal))
                {
                    return Err(no("The seal does not fit."));
                }
                let papers = papers.iter().map(|one| {
                    self.entitlement(&one.claims, |whom| match whom {
                        EntitlementFor::Account(_) => true,
                        EntitlementFor::FirstWhoShows(_) => false,
                    })
                });
                papers.collect::<Result<Vec<String>, Wrong>>()?
            }
            ToSign::Invitation(Invitation { at, claims, seal }) => {
                if !self.invite.fits(&Invitation::text(at, &claims), &seal) || !is_now(at, now) {
                    return Err(no("The seal does not fit, or it is too old."));
                }
                vec![self.entitlement(&claims, |whom| match whom {
                    EntitlementFor::FirstWhoShows(_) => true,
                    EntitlementFor::Account(_) => false,
                })?]
            }
        };
        Ok(Signed { papers })
    }

    fn entitlement(
        &self,
        claims: &str,
        is_for: impl Fn(&EntitlementFor) -> bool,
    ) -> Result<String, Wrong> {
        let bytes = b64_decode(claims).unwrap_or_default();
        let claims = EntitlementClaims::decode_payload(&bytes)
            .ok()
            .filter(|claims| is_for(&claims.whom))
            .ok_or_else(|| Refused("This is no such entitlement.".to_string()))?;
        let signed = sign_entitlement(&self.payments, claims, &mut OsEntropy)?;
        Ok(b64(&signed.encode()?))
    }
}

#[cfg(test)]
#[path = "sign_test.rs"]
mod tests;

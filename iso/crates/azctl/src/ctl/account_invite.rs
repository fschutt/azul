//! `azctl account invite`: a plan for somebody who has no account yet.
//!
//! ```text
//! azctl account invite --kind team --space 2TB --seats 5 --until 2027-12-31
//!
//!   1  draws a secret of 32 random bytes
//!   2  signs a plan for whoever shows this secret first
//!   3  the storage writes the plan down, with the hash of the secret
//!   4  shows the link with the secret, and the same as a picture
//! ```
//!
//! The operator sends the link to one person. Her app reads it, opens an account, and has the plan. A second person with the same
//! link gets nothing: an invitation opens one account.
//!
//! A new cluster takes nobody who has no invitation, so this is how the first account comes into it.
//!
//! The payments key signs. In a cluster of one's own it is in the key store of this computer ([`super::payments_key`]). Whoever has
//! a payments site asks that one (`--site`), and this computer never sees the key.

use std::path::PathBuf;

use azinit::util::now as unix_now;
use azlin_client::first::{StorageAddress, Way};
use azlin_client::WhyNever;
use azlin_creds::{
    sign_entitlement, Canonical, EntitlementClaims, EntitlementFor, SeedSigner, SignedEntitlement,
};
use azlin_keys::{OsEntropy, Secret, Span};
use azlin_proto::placement::address::{InvitationSecret, InvitedAddress};
use azlin_proto::placement::map::{AccountKind, ClusterMap};
use azlin_proto::units::ByteSize;
use azlin_regbase::{DayStart, EntitlementState, Features, LeaderTime, RegionSet};
use azlin_seams::ByteCount;
use azlin_token::pay_asks::{For, Invitation, ToSign};
use serde::Serialize;

use super::control::{parse_size, Ctl};
use super::pay_deliver::{
    key_in, now as now_there, storage_of, Desk, LiveSite, LiveStorage, Put, Site, Storage,
};
use super::{first_address, map, out, payments_key, prices, qr};

/// How long the storage keeps something that was deleted: the same as for a plan that is sold.
pub(crate) const KEPT: Span = Span::days(14);

/// The first plan of an account has the number 1.
pub(crate) const FIRST: u64 = 1;

/// What follows `azctl account invite`.
#[derive(clap::Args, Debug, Clone)]
pub struct InviteArgs {
    /// personal, family, team or business.
    #[arg(long, default_value = "personal")]
    pub kind: AccountKind,
    /// How much the account can store, e.g. 500GB.
    #[arg(long, value_parser = parse_size)]
    pub space: ByteSize,
    /// How many people can belong to it.
    #[arg(long, default_value_t = 1)]
    pub seats: u32,
    /// The last day of the plan, e.g. 2027-12-31. The link opens nothing after it. `azctl account set` gives the account another end
    /// or none.
    #[arg(long)]
    pub until: String,
    /// The payments site that signs, e.g. https://pay.example. Without it the payments key of this computer does.
    #[arg(long, requires = "key_file")]
    pub site: Option<String>,
    /// The file with the key that the site takes invitations with.
    #[arg(long, requires = "site")]
    pub key_file: Option<PathBuf>,
    #[arg(long, default_value = map::DEFAULT_CLUSTER)]
    pub cluster: String,
}

/// What `azctl account invite` says. It has the secret, so it is never logged.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Invited {
    /// Whoever opens this first has the account.
    pub link: String,
    /// The same as a picture, in half blocks.
    pub qr: Vec<String>,
    pub kind: String,
    pub space: ByteSize,
    pub seats: u32,
    /// The last day of the plan.
    pub until: String,
}

/// Who signs.
enum Signs<'a, S: Site> {
    /// The payments key of this computer.
    Here(&'a SeedSigner),
    /// The payments site.
    There(Desk<'a, S>),
}

/// Makes an invitation. It is with the storage when this returns.
///
/// # Errors
/// An argument makes no plan, nobody signs it, or the storage has not said that it took it. The link is not shown then.
pub async fn invite(ctl: &Ctl, env: &str, args: &InviteArgs) -> anyhow::Result<Invited> {
    let Some((_, map)) = map::published(ctl, env, &args.cluster).await? else {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "cluster {} has no published map yet, so no server can take an invitation: `azctl map apply` publishes the first one",
                args.cluster
            ),
        ));
    };
    let now = unix_now();
    match (&args.site, &args.key_file) {
        (Some(site), Some(file)) => {
            let (site, key) = (LiveSite::at(site)?, key_in(file, For::Invite)?);
            let desk = Desk {
                site: &site,
                key: &key,
                clock: &now_there,
            };
            invite_at(&map, args, &Signs::There(desk), now).await
        }
        (None, _) | (_, None) => {
            let key = payments_key::own_in(env, &map, now)?;
            let here: Signs<'_, LiveSite> = Signs::Here(&key);
            invite_at(&map, args, &here, now).await
        }
    }
}

async fn invite_at<S: Site>(
    map: &ClusterMap,
    args: &InviteArgs,
    signs: &Signs<'_, S>,
    now: i64,
) -> anyhow::Result<Invited> {
    let folder = tempfile::tempdir()?;
    let storage = LiveStorage::by(way_to(map)?.1, folder.path().to_path_buf()).await?;
    let done = invite_with(map, args, signs, &storage, now).await;
    storage.stop().await;
    done
}

/// The first server of the link, and the way to all of them.
pub(crate) fn way_to(map: &ClusterMap) -> anyhow::Result<(StorageAddress, Way)> {
    let mut all = Vec::new();
    for line in first_address::doc_of(map)?.lines {
        all.push(storage_of(&line.text)?);
    }
    let first = *all.first().ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "the map names no server that somebody new may ask",
        )
    })?;
    let mut way = Way::by_text(&first);
    for other in all.iter().skip(1) {
        way.nodes.extend(Way::by_text(other).nodes);
    }
    Ok((first, way))
}

async fn invite_with<S: Site>(
    map: &ClusterMap,
    args: &InviteArgs,
    signs: &Signs<'_, S>,
    storage: &impl Storage,
    now: i64,
) -> anyhow::Result<Invited> {
    let secret = Secret::<32>::generate(&mut OsEntropy)
        .map_err(|why| out::err(out::FAILED, format!("no random numbers: {why}")))?;
    let claims = claims_of(args, EntitlementFor::who_shows(&secret), now)?;
    let paper = signs.sign(&claims).await?;
    match storage.put(paper).await {
        Put::Has => {}
        Put::Higher(_)
        | Put::SameNumber
        | Put::Never(WhyNever::Erased | WhyNever::SmallerKind) => {
            return Err(out::err(
                out::FAILED,
                "the storage has another invitation with this secret, which 32 random bytes never give: nothing was made",
            ))
        }
        Put::Never(WhyNever::Over) => {
            return Err(out::err(
                out::REFUSED,
                "the last day of the invitation is over by the clock of the storage. Is the clock of this computer right? Nothing was made",
            ))
        }
        Put::Refused(why) => {
            return Err(out::err(
                out::REFUSED,
                format!("the storage does not take the invitation: {why}. Does the newest map name the payments key? `azctl map show` says it"),
            ))
        }
        Put::NoAnswer(why) => {
            return Err(out::err(
                out::UNREACHABLE,
                format!("the storage did not say that it has the invitation: {why}. Run it again: it makes another link, and nobody ever sees the one of this run"),
            ))
        }
    }
    let link = InvitedAddress {
        storage: way_to(map)?.0,
        secret: InvitationSecret::from_bytes(*secret.expose()),
        // the app writes the first rules of the account from this: those of a company, or of a private person
        kind: args.kind,
    }
    .to_string();
    Ok(Invited {
        qr: qr::QrModules::of(&link)
            .map(|code| code.half_blocks())
            .unwrap_or_default(),
        link,
        kind: args.kind.as_str().to_string(),
        space: args.space,
        seats: args.seats,
        until: azlin_proto::time::ymd(last_day(&args.until, now)?),
    })
}

/// A second of the last day of the plan.
fn last_day(until: &str, now: i64) -> anyhow::Result<i64> {
    let last = prices::when(until, now)?;
    if azlin_proto::time::day_start(last) < azlin_proto::time::day_start(now) {
        return Err(out::err(
            out::REFUSED,
            format!("--until {until} is over already"),
        ));
    }
    Ok(last)
}

/// The first day after `until`: from then on the plan is over.
pub(crate) fn over_from(until: &str, now: i64) -> anyhow::Result<DayStart> {
    day_of(last_day(until, now)?)
        .and_then(|day| day.plus_days(Span::days(1)))
        .ok_or_else(|| out::err(out::REFUSED, format!("--until {until} is no day")))
}

/// The day of the second `at`.
pub(crate) fn day_of(at: i64) -> Option<DayStart> {
    let at = u64::try_from(at).ok()?;
    Some(DayStart::of(LeaderTime::from_secs(at)))
}

/// The plan.
fn claims_of(
    args: &InviteArgs,
    whom: EntitlementFor,
    now: i64,
) -> anyhow::Result<EntitlementClaims> {
    let refused = |why: String| out::err(out::REFUSED, why);
    if args.space.get() == 0 || args.seats == 0 {
        return Err(refused(
            "an account has at least one byte and one seat".to_string(),
        ));
    }
    let over_from = over_from(&args.until, now)?;
    let today = day_of(now)
        .ok_or_else(|| refused("the clock of this computer is before 1970".to_string()))?;
    Ok(EntitlementClaims {
        whom,
        kind: args.kind,
        seats: args.seats,
        quota: ByteCount::new(args.space.get()),
        retention: KEPT,
        features: Features::empty(),
        period_until: Some(over_from),
        state: EntitlementState::Active,
        // the account has nothing to choose: its files lie where the cluster is
        regions_allowed: RegionSet::empty(),
        issued_at: today,
        version: FIRST,
    })
}

impl<S: Site> Signs<'_, S> {
    /// The signed plan. It says what `claims` say, whoever signed it: the operator reads "2 TB, 5 seats" and sends a link that
    /// gives just that.
    async fn sign(&self, claims: &EntitlementClaims) -> anyhow::Result<Vec<u8>> {
        match self {
            Signs::Here(key) => {
                Ok(sign_entitlement(*key, claims.clone(), &mut OsEntropy)?.encode()?)
            }
            Signs::There(desk) => {
                let ask = Invitation::new((desk.clock)(), &claims.canonical_bytes()?, desk.key);
                let paper = desk.signs(&ToSign::Invitation(ask)).await?.pop();
                paper
                    .filter(|paper| {
                        SignedEntitlement::decode(paper).is_ok_and(|paper| paper.claims() == claims)
                    })
                    .ok_or_else(|| {
                        out::err(
                            out::FAILED,
                            "the payments site signed something else than the plan of this invitation: is it of another version than this azctl? Nothing was made",
                        )
                    })
            }
        }
    }
}

/// What a person reads.
#[must_use]
pub fn text(invited: &Invited) -> String {
    let Invited {
        link,
        qr,
        kind,
        space,
        seats,
        until,
    } = invited;
    format!(
        "{}\n\n{link}\n\nFor one person, who opens it with the app: a {kind} account with {} and {seats} seats.\nThe link opens until {until}, and the account ends on the same day. `azctl account set` gives it another end or none.\nThe link is shown once. Whoever sees it before that person can take the account.\n",
        qr.join("\n"),
        space.si(),
    )
}

#[cfg(test)]
#[path = "account_invite_tests.rs"]
mod tests;

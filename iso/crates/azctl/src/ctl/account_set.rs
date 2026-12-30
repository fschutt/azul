//! `azctl account set`: another plan for an account that is there.
//!
//! ```text
//! azctl account set --account 5f1c… --until 2028-12-31
//!
//!   1  the storage shows the paper that the account has now
//!   2  this computer signs the next one: the same plan with the new end, and a number one higher
//!   3  the storage takes it, and it counts from then on
//! ```
//!
//! In a cluster of one's own nobody pays, so nobody renews a plan. An account that came with an invitation until the end of 2027
//! would end then for good. The operator gives it another end with this command, or none.
//!
//! Only what is named changes. *Example:* Anna has 2 TB for five people until the end of 2027. `--space 4TB` gives her 4 TB, and the
//! five people and the last day stay.
//!
//! An account can hold more than its new plan gives. Then it takes no more files, and its people can still read and delete. So the
//! command shows both plans side by side, and asks before it makes something smaller or ends it earlier.
//!
//! The map key asks the servers what the account has ([`super::server_orders`]), and the payments key signs the plan
//! ([`super::payments_key`]). Both are in the key store of this computer. Accounts that are paid for belong
//! to the payments site, and this command cannot change them: the map names the key of the site.

use std::convert::Infallible;
use std::str::FromStr;

use azinit::contract::orders::ItsPaper;
use azinit::util::now as unix_now;
use azlin_client::WhyNever;
use azlin_creds::{
    sign_entitlement, verify_entitlement, EntitlementClaims, EntitlementError, EntitlementFor,
    SeedSigner, SignedEntitlement,
};
use azlin_keycert::SignerRevocation;
use azlin_keys::{OsEntropy, Span};
use azlin_proto::placement::map::{AccountKind, ClusterMap, SignUp};
use azlin_proto::units::ByteSize;
use azlin_regbase::{
    AccountId, AnchorSet, DayStart, EntitlementState, Features, LeaderTime, RegionSet,
};
use azlin_seams::ByteCount;
use serde::Serialize;

use super::account_invite::{day_of, over_from, way_to, FIRST, KEPT};
use super::config::confirm;
use super::control::{parse_size, Ctl};
use super::pay_deliver::{LiveStorage, Put, Storage};
use super::server_orders::{show_account, Orders};
use super::{map, out, payments_key};

/// What follows `azctl account set`.
#[derive(clap::Args, Debug, Clone)]
pub struct SetArgs {
    /// The number of the account: 32 characters, as the app shows it.
    #[arg(long)]
    pub account: AccountId,
    /// personal, family, team or business. It never gets smaller.
    #[arg(long)]
    pub kind: Option<AccountKind>,
    /// How much the account can store, e.g. 500GB.
    #[arg(long, value_parser = parse_size)]
    pub space: Option<ByteSize>,
    /// How many people can belong to it.
    #[arg(long)]
    pub seats: Option<u32>,
    /// The last day of the plan, e.g. 2028-12-31, or never.
    #[arg(long)]
    pub until: Option<Until>,
    /// Answers the question whether something may get smaller or end earlier.
    #[arg(long)]
    pub yes: bool,
    #[arg(long, default_value = map::DEFAULT_CLUSTER)]
    pub cluster: String,
}

/// The end of a plan, as the operator writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Until {
    /// `never`: the plan has no end.
    Never,
    /// Its last day.
    Day(String),
}

impl FromStr for Until {
    type Err = Infallible;

    /// Whether it is a day is seen later, by the clock of the run.
    fn from_str(text: &str) -> Result<Until, Infallible> {
        Ok(match text.trim() {
            "never" => Until::Never,
            day => Until::Day(day.to_string()),
        })
    }
}

/// A plan as the operator reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub kind: String,
    pub space: ByteSize,
    pub seats: u32,
    /// `None`: it has no end.
    pub last_day: Option<String>,
    pub state: String,
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "done", rename_all = "kebab-case")]
pub enum Done {
    /// `before` is `None` for an account that had no plan.
    Changed { before: Option<Plan>, now: Plan },
    /// The account has all that already.
    Same { now: Plan },
    /// The operator said no. Everything is as it was.
    Left,
}

/// The servers, for whoever changes a plan.
pub(crate) trait Accounts: Storage {
    /// The paper that the account has now, as it was signed. Nobody has checked its signature yet.
    ///
    /// # Errors
    /// No server said it.
    async fn paper_of(&self, account: &AccountId) -> anyhow::Result<ItsPaper>;
}

/// The servers of a cluster: the map key of this computer asks them what an account has, and anybody can bring them a signed plan.
struct Live {
    orders: Orders,
    storage: LiveStorage,
}

impl Storage for Live {
    async fn put(&self, paper: Vec<u8>) -> Put {
        self.storage.put(paper).await
    }
}

impl Accounts for Live {
    async fn paper_of(&self, account: &AccountId) -> anyhow::Result<ItsPaper> {
        show_account(&self.orders, *account).await
    }
}

/// `azctl account set`.
///
/// # Errors
/// The cluster has no published map, this computer has no payments key that the map names or no map key, or the storage does not take the
/// plan. The account has then what it had, and the text says so.
pub async fn set(ctl: &Ctl, env: &str, args: &SetArgs) -> anyhow::Result<Done> {
    let Some((_, map)) = map::published(ctl, env, &args.cluster).await? else {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "cluster {} has no published map yet, so it has no account: `azctl map apply` publishes the first one",
                args.cluster
            ),
        ));
    };
    let now = unix_now();
    let key = payments_key::own_in(env, &map, now)?;
    let ended = map::end_key::ended_payments(ctl, env, &map).await?;
    let folder = tempfile::tempdir()?;
    let live = Live {
        storage: LiveStorage::by(way_to(&map)?.1, folder.path().to_path_buf()).await?,
        orders: Orders::open(ctl, env, &args.cluster).await?,
    };
    let asks = |question: &str| ask(question, args.yes);
    let done = set_with(&map, &ended, args, &key, &live, &asks, now).await;
    let Live { orders, storage } = live;
    orders.stop().await;
    storage.stop().await;
    done
}

/// What the account has now.
#[derive(Debug)]
enum Has {
    /// A payments key that the map names has signed it.
    Counts(EntitlementClaims),
    /// The key is not in the map any more, or it was stolen before it signed this. The plan is no beginning for the next one then: a thief may have signed
    /// it.
    Over(EntitlementClaims),
    /// The account is there, and it never had a plan. It has what the map gives to a free account.
    NoPlan(SignUp),
    /// The storage has no such account.
    NoAccount,
}

/// Which question comes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    First,
    /// Somebody else changed the account since the last look.
    Again,
}

/// The question to the operator. `--yes` answers it, and he can still read afterwards what was asked: it goes where the messages go,
/// so a program that reads the answer of this one is not disturbed.
pub(crate) fn ask(question: &str, yes: bool) -> anyhow::Result<bool> {
    if yes {
        errln!("{question}");
    }
    confirm(question, yes)
}

/// Changes the plan of an account. `ended` are the payments keys that the operator has ended, and `asks` is the question to him.
pub(crate) async fn set_with(
    map: &ClusterMap,
    ended: &[SignerRevocation],
    args: &SetArgs,
    key: &SeedSigner,
    storage: &impl Accounts,
    asks: &(dyn Fn(&str) -> anyhow::Result<bool> + Sync),
    now: i64,
) -> anyhow::Result<Done> {
    let anchors = payments_key::anchors_of(map, ended);
    let mut look = Look::First;
    loop {
        let paper = storage.paper_of(&args.account).await?;
        let has = Has::read(paper, args.account, &anchors, map.sign_up, now)?;
        let next = next_of(&has, args, now)?;
        let (before, gets) = (has.plan(), plan_of(&next));
        if let (Has::Counts(_), Some(same)) = (&has, before.as_ref().filter(|had| **had == gets)) {
            return Ok(Done::Same { now: same.clone() });
        }
        if let Some(question) = question(&has, &next, look, now) {
            if !asks(&question)? {
                return Ok(Done::Left);
            }
        }
        let signed = sign_entitlement(key, next, &mut OsEntropy)?.encode()?;
        match storage.put(signed).await {
            Put::Has => return Ok(Done::Changed { before, now: gets }),
            // Somebody else was faster, and the operator has not seen what the account has now. A higher number would take that away.
            Put::Higher(_) | Put::SameNumber if args.yes => {
                return Err(out::err(
                    out::REFUSED,
                    "somebody else changed this account in this moment, and this run changed nothing. Run it again, and look at what the account has now",
                ))
            }
            Put::Higher(_) | Put::SameNumber => look = Look::Again,
            Put::Never(why) => {
                let why = match why {
                    WhyNever::Erased => "this account was deleted, and no plan brings it back",
                    WhyNever::SmallerKind => "this account is of a larger kind by now, and it never gets a smaller one",
                    // A plan of an account has no last day behind which it is refused.
                    WhyNever::Over => "the storage calls this plan an invitation",
                };
                return Err(out::err(
                    out::REFUSED,
                    format!("{why}. Nothing was changed"),
                ));
            }
            Put::Refused(why) => {
                return Err(out::err(
                    out::REFUSED,
                    format!("the storage does not take the plan: {why}. The account keeps what it had"),
                ))
            }
            Put::NoAnswer(why) => {
                return Err(out::err(
                    out::UNREACHABLE,
                    format!("the storage did not say that it has the plan: {why}. Run it again: it shows first what the account has"),
                ))
            }
        }
    }
}

impl Has {
    /// # Errors
    /// The server shows something that is no paper of this account.
    fn read(
        paper: ItsPaper,
        account: AccountId,
        anchors: &AnchorSet,
        sign_up: SignUp,
        now: i64,
    ) -> anyhow::Result<Has> {
        let paper = match paper {
            ItsPaper::Signed { entitlement } => entitlement.0,
            ItsPaper::None => return Ok(Has::NoPlan(sign_up)),
            ItsPaper::NoAccount => return Ok(Has::NoAccount),
        };
        let odd = |why: EntitlementError| {
            out::err(
                out::FAILED,
                format!("the server shows a plan of this account that is none: {why}. Nothing was changed"),
            )
        };
        let paper = SignedEntitlement::decode(&paper).map_err(|why| odd(why.into()))?;
        match paper.claims().whom {
            EntitlementFor::Account(whose) if whose != account => {
                return Err(odd(EntitlementError::ForSomebodyElse))
            }
            // An account that came with an invitation has that as its first paper. Only the storage knows which account it is, so the
            // operator sees the plan before he signs the next one.
            EntitlementFor::Account(_) | EntitlementFor::FirstWhoShows(_) => {}
        }
        let claims = paper.claims().clone();
        let now = LeaderTime::from_secs(u64::try_from(now).unwrap_or(0));
        match verify_entitlement(&paper, anchors, now) {
            Ok(_) => Ok(Has::Counts(claims)),
            Err(
                EntitlementError::UnknownKey
                | EntitlementError::KeyWindow
                | EntitlementError::Revoked,
            ) => Ok(Has::Over(claims)),
            Err(
                why @ (EntitlementError::NotYetIssued
                | EntitlementError::BadSignature
                | EntitlementError::Malformed
                | EntitlementError::ForSomebodyElse
                | EntitlementError::Over
                | EntitlementError::Sign(_)
                | EntitlementError::SignerFault),
            ) => Err(odd(why)),
        }
    }

    fn plan(&self) -> Option<Plan> {
        match self {
            Has::Counts(claims) | Has::Over(claims) => Some(plan_of(claims)),
            Has::NoPlan(_) | Has::NoAccount => None,
        }
    }
}

/// The next plan: what the account has, with what is named in `args`.
fn next_of(has: &Has, args: &SetArgs, now: i64) -> anyhow::Result<EntitlementClaims> {
    let refused = |why: String| out::err(out::REFUSED, why);
    let issued_at =
        day_of(now).ok_or_else(|| refused("the clock of this computer is before 1970".into()))?;
    let mut next = match has {
        Has::Counts(old) => EntitlementClaims {
            version: old
                .version
                .checked_add(1)
                .ok_or_else(|| refused("the plan of this account has the highest number".into()))?,
            ..old.clone()
        },
        Has::Over(_) | Has::NoPlan(_) | Has::NoAccount => whole(has, args, issued_at)?,
    };
    next.whom = EntitlementFor::Account(args.account);
    next.issued_at = issued_at;
    next.kind = args.kind.unwrap_or(next.kind);
    next.seats = args.seats.unwrap_or(next.seats);
    if let Some(space) = args.space {
        next.quota = ByteCount::new(space.get());
    }
    if let Some(until) = &args.until {
        next.period_until = match until {
            Until::Never => None,
            Until::Day(day) => Some(over_from(day, now)?),
        };
        next.state = EntitlementState::Active;
    }
    if next.quota == ByteCount::new(0) || next.seats == 0 {
        return Err(refused(
            "an account has at least one byte and one seat".into(),
        ));
    }
    match has {
        Has::Counts(old) if next.kind < old.kind => Err(refused(format!(
            "a {} account does not become a {} one: people and spaces that the smaller kind does not have would be left over",
            old.kind.as_str(),
            next.kind.as_str()
        ))),
        Has::Counts(_) | Has::Over(_) | Has::NoPlan(_) | Has::NoAccount => Ok(next),
    }
}

/// A plan of which every value is named, because there is none to begin with.
fn whole(has: &Has, args: &SetArgs, issued_at: DayStart) -> anyhow::Result<EntitlementClaims> {
    let (version, why) = match has {
        // Where the key was stolen, the storage takes any number: the thief could have used the highest one.
        Has::Counts(old) | Has::Over(old) => (
            old.version.checked_add(1).unwrap_or(FIRST),
            "a key has signed the plan of this account that does not count any more",
        ),
        Has::NoPlan(_) => (FIRST, "this account never had a plan"),
        Has::NoAccount => (FIRST, "the storage knows no account with this number"),
    };
    let (Some(kind), Some(space), Some(seats), Some(_)) =
        (args.kind, args.space, args.seats, &args.until)
    else {
        return Err(out::err(
            out::REFUSED,
            format!("{why}, so name all of the new one: --kind, --space, --seats and --until"),
        ));
    };
    Ok(EntitlementClaims {
        whom: EntitlementFor::Account(args.account),
        kind,
        seats,
        quota: ByteCount::new(space.get()),
        retention: KEPT,
        features: Features::empty(),
        period_until: None,
        state: EntitlementState::Active,
        // the account has nothing to choose: its files lie where the cluster is
        regions_allowed: RegionSet::empty(),
        issued_at,
        version,
    })
}

fn plan_of(claims: &EntitlementClaims) -> Plan {
    Plan {
        kind: claims.kind.as_str().to_string(),
        space: ByteSize::new(claims.quota.get()),
        seats: claims.seats,
        last_day: claims.period_until.map(last_day),
        state: claims.state.as_str().to_string(),
    }
}

/// The last day of a plan that is over from `over_from` on.
fn last_day(over_from: DayStart) -> String {
    let last = over_from.minus_days(Span::days(1)).unwrap_or(over_from);
    let second = i64::try_from(last.start().as_secs()).unwrap_or(i64::MAX);
    azlin_proto::time::ymd(second)
}

/// What the operator is asked, with both plans. `None`: the account loses nothing, and it is the one that he has seen.
fn question(has: &Has, next: &EntitlementClaims, look: Look, now: i64) -> Option<String> {
    let mut why = Vec::new();
    match look {
        Look::First => {}
        Look::Again => why.push("Somebody else has changed this account in this moment.".into()),
    }
    match has {
        Has::NoPlan(sign_up) => {
            why.push("This account never had a plan. Compare its number with the one in the app.".into());
            match sign_up {
                SignUp::Free(free) => why.push(format!(
                    "Without a plan it has what a free account has in this cluster: {} and {} seat(s).",
                    ByteSize::new(free.bytes).si(),
                    free.seats
                )),
                SignUp::Paid | SignUp::Invited => {}
            }
        }
        Has::NoAccount => why.push(
            "The storage knows no account with this number. Whoever has the device with this number can open the account with this plan. Compare the number with the one in the app.".into(),
        ),
        Has::Over(_) => {
            why.push("A key has signed the plan of this account that does not count any more.".into())
        }
        Has::Counts(old) => {
            if let EntitlementFor::FirstWhoShows(_) = old.whom {
                why.push("The account came with an invitation, and that does not say whose it is. Compare the plan with the one that you gave this person.".into());
            }
            why.extend(gets_less(old, next));
        }
    }
    if why.is_empty() {
        return None;
    }
    let table = side_by_side(has.plan().as_ref(), &plan_of(next), now);
    Some(format!("{table}\n{}\nGo on?", why.join("\n")))
}

/// What the account loses, one sentence each.
fn gets_less(old: &EntitlementClaims, next: &EntitlementClaims) -> Vec<String> {
    let mut less = Vec::new();
    if next.quota < old.quota {
        less.push("The account gets less space. If it holds more than that, it takes no more files, and its people can still read and delete.".to_string());
    }
    if next.seats < old.seats {
        less.push("The account gets fewer seats.".to_string());
    }
    let ends_earlier = match (old.period_until, next.period_until) {
        (None, Some(_)) => true,
        (Some(old), Some(next)) => next < old,
        (_, None) => false,
    };
    if ends_earlier {
        less.push("The account ends earlier.".to_string());
    }
    less
}

/// Both plans, a line for each value.
fn side_by_side(before: Option<&Plan>, gets: &Plan, now: i64) -> String {
    let today = azlin_proto::time::ymd(now);
    let end = |plan: &Plan| match &plan.last_day {
        Some(day) if *day < today => format!("{day} (over)"),
        Some(day) => day.clone(),
        None => "no end".to_string(),
    };
    let space = |plan: &Plan| {
        let short = plan.space.si();
        // 2.01 TB and 2.04 TB have the same short form
        let is_unclear =
            before.is_some_and(|had| had.space != gets.space && had.space.si() == gets.space.si());
        if is_unclear {
            format!("{} bytes", plan.space.get())
        } else {
            short
        }
    };
    let values = |plan: &Plan| {
        [
            plan.kind.clone(),
            space(plan),
            plan.seats.to_string(),
            end(plan),
            plan.state.clone(),
        ]
    };
    let had = before.map_or_else(|| std::array::from_fn(|_| "-".to_string()), values);
    let mut text = format!("{:<10}{:<26}{}\n", "", "has now", "gets");
    let names = ["kind", "space", "seats", "last day", "state"];
    for ((name, had), gets) in names.iter().zip(had).zip(values(gets)) {
        text.push_str(&format!("{name:<10}{had:<26}{gets}\n"));
    }
    text
}

/// What a person reads.
#[must_use]
pub fn text(done: &Done, now: i64) -> String {
    let end = |plan: &Plan| match &plan.last_day {
        Some(day) => format!("The account ends on {day}."),
        None => "The account has no end.".to_string(),
    };
    match done {
        Done::Changed { before, now: gets } => format!(
            "{}\nThe storage has the new plan. {}\n",
            side_by_side(before.as_ref(), gets, now),
            end(gets)
        ),
        Done::Same { now: has } => format!(
            "The account has this plan already, and nothing was changed: {}, {}, {} seats. {}\n",
            has.kind,
            has.space.si(),
            has.seats,
            end(has)
        ),
        Done::Left => "Nothing was changed.\n".to_string(),
    }
}

#[cfg(test)]
#[path = "account_set_tests.rs"]
mod tests;

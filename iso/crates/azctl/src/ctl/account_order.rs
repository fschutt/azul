//! `azctl account lock`, `ban`, `close` and the others, and `azctl link block`: what the operator orders about one account.
//!
//! ```text
//! azctl account close 0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a
//!
//!   1  shows what the order does, and what was ordered about this account before
//!   2  signs the order with the map key
//!   3  writes it into the table `account_orders`
//! ```
//!
//! The leader of the metadata group reads the table once a minute, and each server that votes checks the signature again. The row is
//! only the way there: whoever can write the table and has no map key orders nothing, and by deleting a row he does not take back what
//! the storage has carried out.
//!
//! **The number of an order.** The storage carries out an order when its number is higher than that of the last one about the same
//! account. The number is the second in which the order is signed, or one more than the highest one in the table. *Example:* the control
//! database came back from the copy of yesterday, and the ban of today is not in it any more. Counted on from the table, the next order
//! would get the number of the ban. The storage has heard that number already, so the order would do nothing, and nobody would hear of it.

use std::num::NonZeroU64;

use azinit::contract::orders::{ItsAccount, PublicLinkId};
use azlin_keys::Span;
use azlin_oprows::{AccountOrder, Does, Said};
use azlin_proto::args;
use azlin_proto::hrana::StmtKind;
use azlin_proto::placement::sign::{MapKey, MapTrust, RestoreSigRefusal};
use azlin_proto::time::ymd;
use azlin_regbase::{AccountId, DayStart};
use serde_json::json;

use azinit::util::now;

use super::account_invite::{day_of, over_from};
use super::config::confirm;
use super::control::Ctl;
use super::map::{self, own_trust, signing_key};
use super::out::{self, Action};
use super::prices;
use super::server_orders::{whose_link, Orders};
use super::target::{Target, TargetKind, Targets};

/// A new row. An order that somebody else has just written stays: it is not written over.
const ADD: &str = "insert into account_orders (account, number, text, made_at) values (?, ?, ?, ?)";

/// The orders about one account, the newest first.
const BEFORE: &str =
    "select text from account_orders where account = ? order by number desc limit 100";

/// So many orders of before are shown.
const SHOWN: usize = 5;

/// A ban begins at most so many days from today. The storage has the same bound (`azlin_registry::account::MAX_BAN_GRACE`) and refuses
/// a later day. Here it is refused before anything is signed.
const BAN_WITHIN: Span = Span::days(30);

/// The account of an order.
#[derive(clap::Args, Debug, Clone)]
pub struct About {
    /// The number of the account: 32 digits from 0 to 9 and a to f.
    pub account: AccountId,
    /// Show what the order does; order nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// What can be ordered about an account.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum OrderCmd {
    /// Its people read and do not write any more.
    Lock(About),
    /// They write again.
    Unlock(About),
    /// Its links stop at once. Its people read until a day, and then the account is locked.
    Ban {
        #[command(flatten)]
        about: About,
        /// The last day on which its people can read, e.g. 2027-01-15. At most 29 days from today.
        #[arg(long)]
        until: String,
    },
    /// Takes the ban away.
    Unban(About),
    /// Nobody reads or writes anything of it any more, for example after the only laptop of its owner was stolen. The owner can still
    /// come back with the paper or with two contacts. No file is erased.
    Close(About),
    /// Opens a closed account again.
    Reopen(About),
    /// None of its public links opens any more.
    LinksOff(About),
    /// They open again.
    LinksOn(About),
    /// The files of a locked account may go to a disk that is not in the cluster.
    Archive(About),
    /// They are in the cluster again.
    Unarchive(About),
    /// An account that was erased came back with a restore: erases it once more.
    EraseAgain {
        #[command(flatten)]
        about: About,
        /// The day of its line in the journal of deletions, e.g. 2026-12-28.
        #[arg(long)]
        day: String,
    },
}

impl OrderCmd {
    const fn about(&self) -> &About {
        match self {
            OrderCmd::Lock(about)
            | OrderCmd::Unlock(about)
            | OrderCmd::Ban { about, .. }
            | OrderCmd::Unban(about)
            | OrderCmd::Close(about)
            | OrderCmd::Reopen(about)
            | OrderCmd::LinksOff(about)
            | OrderCmd::LinksOn(about)
            | OrderCmd::Archive(about)
            | OrderCmd::Unarchive(about)
            | OrderCmd::EraseAgain { about, .. } => about,
        }
    }

    /// Whether it only shows the plan.
    #[must_use]
    pub const fn dry_run(&self) -> bool {
        self.about().dry_run
    }

    /// The order that this command means.
    fn does(&self, now: i64) -> anyhow::Result<Does> {
        Ok(match self {
            OrderCmd::Lock(_) => Does::Lock,
            OrderCmd::Unlock(_) => Does::Unlock,
            OrderCmd::Ban { until, .. } => Does::Ban {
                until: ban_from(until, now)?,
            },
            OrderCmd::Unban(_) => Does::Unban,
            OrderCmd::Close(_) => Does::Close,
            OrderCmd::Reopen(_) => Does::Reopen,
            OrderCmd::LinksOff(_) => Does::LinksOff,
            OrderCmd::LinksOn(_) => Does::LinksOn,
            OrderCmd::Archive(_) => Does::Archive,
            OrderCmd::Unarchive(_) => Does::Unarchive,
            OrderCmd::EraseAgain { day, .. } => Does::EraseAgain {
                day: erased_on(day, now)?,
            },
        })
    }
}

/// The first day on which a banned account is locked: the one after `until`.
fn ban_from(until: &str, now: i64) -> anyhow::Result<DayStart> {
    let from = over_from(until, now)?;
    let latest = day_of(now).and_then(|today| today.plus_days(BAN_WITHIN));
    if latest.is_none_or(|latest| from > latest) {
        return Err(out::err(
            out::REFUSED,
            format!("--until {until} is too late: a ban begins within 30 days, so its people read for 29 more days at most"),
        ));
    }
    Ok(from)
}

/// The day of a line in the journal of deletions.
fn erased_on(day: &str, now: i64) -> anyhow::Result<DayStart> {
    let at = prices::when(day, now)?;
    if at > now {
        return Err(out::err(
            out::REFUSED,
            format!("--day {day} is still to come: nothing was erased on it"),
        ));
    }
    day_of(at).ok_or_else(|| out::err(out::REFUSED, format!("--day {day} is no day")))
}

/// The id of a link, as the operator writes it.
fn link_id(link: &str) -> anyhow::Result<PublicLinkId> {
    link.trim().parse().map_err(|_| {
        out::err(
            out::USAGE,
            "a link has 12 characters from a to z and 2 to 7: they stand in its address behind /l/ and before the #. Do not type what comes behind the #: it opens the file",
        )
    })
}

/// What follows `azctl link block` and `azctl link unblock`.
#[derive(clap::Args, Debug, Clone)]
pub struct LinkArgs {
    /// The 12 characters behind /l/ in its address.
    pub link_id: String,
    /// The account it belongs to: 32 digits. Without it azctl asks a server.
    #[arg(long)]
    pub account: Option<AccountId>,
    #[arg(long, default_value = map::DEFAULT_CLUSTER)]
    pub cluster: String,
    /// Show what the order does; order nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `azctl link block` and `azctl link unblock`.
///
/// # Errors
/// As [`give`]; there is no such link, or no server says whose it is.
pub async fn order_link(
    ctl: &Ctl,
    env: &str,
    args: &LinkArgs,
    is: LinkIs,
    yes: bool,
) -> anyhow::Result<Action> {
    let link = link_id(&args.link_id)?;
    let account = match args.account {
        Some(account) => account,
        None => owner_of(ctl, env, &args.cluster, link).await?,
    };
    give(ctl, env, account, is.of(link), yes, args.dry_run).await
}

/// The account that a link belongs to. A server says it. If it names a wrong one, the order changes nothing: the storage looks for the
/// link among those of the account in the order, and the alert operator-orders says that it is not there.
async fn owner_of(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    link: PublicLinkId,
) -> anyhow::Result<AccountId> {
    let orders = Orders::open(ctl, env, cluster).await?;
    let said = whose_link(&orders, link).await;
    orders.stop().await;
    match said? {
        ItsAccount::Is { account } => Ok(account),
        ItsAccount::NoLink => Err(out::err(
            out::NOT_FOUND,
            format!(
                "the storage has no link {link}: compare it with the address that was reported"
            ),
        )),
    }
}

/// What a link is after an order about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkIs {
    Blocked,
    Open,
}

impl LinkIs {
    /// The order after which it is so.
    const fn of(self, link: PublicLinkId) -> Does {
        match self {
            LinkIs::Blocked => Does::BlockLink { link },
            LinkIs::Open => Does::UnblockLink { link },
        }
    }
}

/// The order that blocks a link, or lets it open again.
///
/// # Errors
/// It is no id of a link.
pub fn about_link(link: &str, is: LinkIs) -> anyhow::Result<Does> {
    Ok(is.of(link_id(link)?))
}

/// What an order does, for a person.
struct Meaning {
    /// The command that gives it.
    command: &'static str,
    /// In one sentence, without the account.
    does: String,
    /// What the person has to know before.
    knows: &'static str,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    TakesAway,
    GivesBack,
}

/// The day before `day`.
fn last_before(day: DayStart) -> String {
    ymd(seconds(day) - 1)
}

/// The first second of `day`.
fn seconds(day: DayStart) -> i64 {
    i64::try_from(day.start().as_secs()).unwrap_or(i64::MAX)
}

fn meaning(does: &Does) -> Meaning {
    let (command, does, knows, kind) = match does {
        Does::Lock => (
            "account lock",
            "its people read and do not write any more".to_string(),
            "Whoever has one of its devices still reads everything. `azctl account close` ends that too",
            Kind::TakesAway,
        ),
        Does::Unlock => (
            "account unlock",
            "its people write again".to_string(),
            "A lock that came from a ban stays: `azctl account unban` takes the ban away",
            Kind::GivesBack,
        ),
        Does::Ban { until } => (
            "account ban",
            format!(
                "its links stop now, its people read until {}, and then the account is locked",
                last_before(*until)
            ),
            "A deletion that is under way ends with it: the files stay until the ban is taken away",
            Kind::TakesAway,
        ),
        Does::Unban => (
            "account unban",
            "the ban is taken away".to_string(),
            "A deletion that the ban ended does not go on by itself: the owner has to ask for it again",
            Kind::GivesBack,
        ),
        Does::Close => (
            "account close",
            "nobody reads or writes anything of it any more, with no device, no app and no link".to_string(),
            "The owner comes back with the paper or with two contacts and brings a new device. No file is erased, and no device loses its rights for good",
            Kind::TakesAway,
        ),
        Does::Reopen => (
            "account reopen",
            "its devices, apps and links work again".to_string(),
            "A stolen device that is still in the account works again too. Has the owner taken it out?",
            Kind::GivesBack,
        ),
        Does::LinksOff => (
            "account links-off",
            "none of its public links opens any more".to_string(),
            "For one link that was reported, `azctl link block` leaves the others open",
            Kind::TakesAway,
        ),
        Does::LinksOn => (
            "account links-on",
            "its public links open again".to_string(),
            "A link that was blocked by itself stays blocked",
            Kind::GivesBack,
        ),
        Does::BlockLink { link } => (
            "link block",
            format!("the link {link} does not open any more"),
            "The visitor and the person who made it read that the operator has blocked it. The other links of the account stay open",
            Kind::TakesAway,
        ),
        Does::UnblockLink { link } => (
            "link unblock",
            format!("the link {link} opens again"),
            "It opens only if all links of the account are not off",
            Kind::GivesBack,
        ),
        Does::Archive => (
            "account archive",
            "its files may go to a disk that is not in the cluster".to_string(),
            "Only a locked account can be archived. For any other one the storage refuses the order",
            Kind::TakesAway,
        ),
        Does::Unarchive => (
            "account unarchive",
            "its files are in the cluster again".to_string(),
            "Have all its files come back? Whoever opens one that has not gets an error",
            Kind::GivesBack,
        ),
        Does::EraseAgain { day } => (
            "account erase-again",
            format!(
                "all its files are erased for good, as on {}",
                ymd(seconds(*day))
            ),
            "It counts only for an account that has a line of this day in the journal of deletions. A banned account is refused: sign the order again when the ban is over",
            Kind::TakesAway,
        ),
    };
    Meaning {
        command,
        does,
        knows,
        kind,
    }
}

/// What the table says about an account.
#[derive(Debug, Default, PartialEq, Eq)]
struct Earlier {
    /// What the operator has ordered, the newest first.
    orders: Vec<Said>,
    /// So many rows have no signature of the operator.
    not_ours: usize,
}

impl Earlier {
    /// Sorts out the texts of the rows about `account`.
    ///
    /// An order counts here also when the map key that signed it was replaced since: the storage has heard its number.
    fn of<'a>(
        texts: impl IntoIterator<Item = &'a str>,
        account: AccountId,
        trust: &MapTrust,
        now: i64,
    ) -> Earlier {
        let mut found = Earlier::default();
        for text in texts {
            let ours = AccountOrder::parse(text).ok().filter(|order| {
                order.claims().account == account
                    && match order.check(trust, now) {
                        Ok(_) | Err(RestoreSigRefusal::RetiredKey { .. }) => true,
                        Err(
                            RestoreSigRefusal::UnknownKey { .. }
                            | RestoreSigRefusal::NotItsUse { .. }
                            | RestoreSigRefusal::BadSignature { .. },
                        ) => false,
                    }
            });
            match ours {
                Some(order) => found.orders.push(*order.claims()),
                None => found.not_ours += 1,
            }
        }
        found
            .orders
            .sort_by_key(|said| std::cmp::Reverse(said.number));
        found
    }

    /// The number of the next order, signed at `now`.
    fn next(&self, now: i64) -> anyhow::Result<NonZeroU64> {
        let second = u64::try_from(now).unwrap_or(0);
        let after = match self.orders.first() {
            Some(newest) => newest.number.get().checked_add(1),
            None => Some(1),
        };
        after
            .map(|after| after.max(second))
            .and_then(NonZeroU64::new)
            .ok_or_else(|| {
                out::err(
                    out::REFUSED,
                    "an order about this account has the highest number there is, so none can come after it",
                )
            })
    }
}

/// `azctl account lock` and the others.
///
/// # Errors
/// As [`give`]; a day that is none, or one that the storage would refuse.
pub async fn order(ctl: &Ctl, env: &str, cmd: &OrderCmd, yes: bool) -> anyhow::Result<Action> {
    let does = cmd.does(time(ctl).await?)?;
    let About { account, dry_run } = cmd.about();
    give(ctl, env, *account, does, yes, *dry_run).await
}

/// The time of the database, and not of this computer. The storage refuses an order that is a day ahead of its own time, and an order
/// about an account must not depend on whether somebody has set the clock of his laptop.
async fn time(ctl: &Ctl) -> anyhow::Result<i64> {
    Ok(ctl.db_now().await?.get())
}

/// Signs the order `does` about `account` and writes it down. The plan (`dry_run`) changes nothing and unlocks no key.
///
/// # Errors
/// The keychain or the database does not answer, the map key may not sign orders, or somebody else orders something at the same second.
pub async fn give(
    ctl: &Ctl,
    env: &str,
    account: AccountId,
    does: Does,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let refused = |why: String| out::err(out::REFUSED, why);
    let about = account.to_string();
    let trust = own_trust(ctl, env).await?;
    let rows = ctl.client.query(BEFORE, args![about.as_str()]).await?;
    let texts: Vec<String> = rows.iter().map(|row| row.str("text")).collect();
    let texts = texts.iter().map(String::as_str);
    let earlier = Earlier::of(texts, account, &trust, time(ctl).await?);

    let Meaning {
        command,
        does: sentence,
        knows,
        kind,
    } = meaning(&does);
    let summary = format!("Account {about}: {sentence}");
    let mut a = match kind {
        Kind::TakesAway => Action::destructive(
            command,
            dry_run,
            summary,
            Targets::one(target_of(&about, &does)),
        ),
        Kind::GivesBack => Action::new(command, dry_run, summary),
    };
    a.steps = vec![
        format!("sign the order with the map key of {env}"),
        "the leader of the metadata group brings it to every server that votes, within a minute"
            .to_string(),
    ];
    a.warnings = vec![knows.to_string()];
    a.warnings.extend(before_in_words(&earlier, &does));
    a.details = json!({ "account": about, "order": does.to_string() });
    if dry_run {
        return Ok(a);
    }
    if !yes {
        for line in &a.warnings {
            say!("{line}");
        }
    }
    if !confirm(&format!("Account {about}: {sentence}. Order it?"), yes)? {
        return Err(refused("cancelled".to_string()));
    }

    let by = signing_key(ctl, env).await?;
    let at = time(ctl).await?;
    let said = Said {
        account,
        number: earlier.next(at)?,
        day: day_of(at)
            .ok_or_else(|| refused("the time of the database is before 1970".to_string()))?,
        does,
    };
    // read again: `signing_key` may just have put the row of the key back
    let text = signed(said, &by, &own_trust(ctl, env).await?, at)?;
    write(ctl, &said, &text, at).await?;
    // the row in `account_orders` says which account: the log needs only its number
    let line = format!("{command}, order {}", said.number);
    ctl.log_done("ctl", "account-order", Some(&line)).await;
    a.finish(json!({ "account": about, "number": said.number.get() }));
    Ok(a)
}

/// What the confirmation shows as the thing that something is taken from.
fn target_of(account: &str, does: &Does) -> Target {
    match does {
        Does::BlockLink { link } | Does::UnblockLink { link } => Target::new(
            TargetKind::Link,
            format!("public link {link} of account {account}"),
        ),
        Does::Lock
        | Does::Unlock
        | Does::Ban { .. }
        | Does::Unban
        | Does::Close
        | Does::Reopen
        | Does::LinksOff
        | Does::LinksOn
        | Does::Archive
        | Does::Unarchive
        | Does::EraseAgain { .. } => Target::new(TargetKind::Account, account),
    }
}

/// The text of `said`, signed by `by`. Whoever believes `trust` believes it at `now`.
fn signed(said: Said, by: &MapKey, trust: &MapTrust, now: i64) -> anyhow::Result<String> {
    let refused = |why: String| out::err(out::REFUSED, why);
    let order = AccountOrder::issue(said, by).map_err(|why| refused(why.to_string()))?;
    order.check(trust, now).map_err(|why| {
        refused(format!(
            "no server would believe this order: {why}. `azctl map key rotate --root-file FILE` makes a map key that may sign orders"
        ))
    })?;
    Ok(order.to_text())
}

/// The row of an order.
async fn write(ctl: &Ctl, said: &Said, text: &str, now: i64) -> anyhow::Result<()> {
    let number = i64::try_from(said.number.get())
        .map_err(|_| out::err(out::REFUSED, "the number of the order is too high"))?;
    let row = args![said.account.to_string(), number, text, now];
    match ctl.client.execute(ADD, row).await {
        Ok(_) => Ok(()),
        Err(why) if why.kind() == Some(StmtKind::Unique) => Err(out::err(
            out::REFUSED,
            "somebody else has just ordered something about this account. Run the command again: it shows what",
        )),
        Err(why) => Err(why.into()),
    }
}

/// What stood in the table before, for the person who orders `does` now.
fn before_in_words(earlier: &Earlier, does: &Does) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if earlier
        .orders
        .first()
        .is_some_and(|newest| newest.does == *does)
    {
        lines.push("The newest order about this account says the same already".to_string());
    }
    for said in earlier.orders.iter().take(SHOWN) {
        let day = ymd(seconds(said.day));
        let what = meaning(&said.does).command;
        lines.push(format!("Ordered on {day}: `azctl {what}`"));
    }
    if earlier.orders.len() > SHOWN {
        lines.push(format!("And {} before that", earlier.orders.len() - SHOWN));
    }
    if earlier.not_ours > 0 {
        lines.push(format!(
            "{} row(s) about this account in the table account_orders have no signature of ours: somebody else writes into the control database. They order nothing. Find out who it is",
            earlier.not_ours
        ));
    }
    lines
}

/// What the command prints when it is done.
#[must_use]
pub fn text(a: &Action) -> String {
    format!(
        "{}\nThe storage carries it out within a minute. If it refuses the order, the alert operator-orders says why\n",
        a.summary
    )
}

/// The orders that got a new signature, and those that did not, a sentence for each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrdersAgain {
    pub signed: Vec<String>,
    pub left: Vec<String>,
}

/// Signs every order about an account again with `by`, the map key that takes the place of the one before. The number and the day stay:
/// with another day the storage would judge a ban anew, and would refuse it when its last day is over.
///
/// The storage has carried them out, and it hears them again only after a restore: a registry that comes back from an older copy does not
/// know the ban of last week. It takes the order from the table once more, and the map key that signed it may have ended by then.
///
/// The map key directly before `by` may have been stolen, and then the thief may have ordered something. The storage has carried that out
/// already, so it is signed again as well, and the answer names every order for the person to read. An order of an older map key counted
/// for nobody before today, and it stays so ([`OrdersAgain::left`]).
///
/// A row that is no order of the operator goes there too. *Example:* somebody has changed one letter in the order that bans an account.
/// The storage would not carry the ban out again after a restore, so the person has to order it once more.
///
/// # Errors
/// The database does not answer. What was signed stays, and another run signs the rest.
///
/// Caller: `dbmove::sign_lists_again`, for `azctl map key rotate`.
pub async fn sign_again(ctl: &Ctl, trust: &MapTrust, by: &MapKey) -> anyhow::Result<OrdersAgain> {
    let page =
        "select rowid as at, account, number, text from account_orders where rowid > ? order by rowid limit 100";
    let put = "update account_orders set text = ?, made_at = ? where rowid = ? and text = ?";
    let gens = trust.trusted().iter().map(|pin| pin.gen);
    let before = gens.filter(|gen| *gen < by.gen).max();
    let mine = format!("voucher={}", by.public().map_key_id());
    let mut again = OrdersAgain::default();
    let mut no_orders = Vec::new();
    let mut last = i64::MIN;
    loop {
        let rows = ctl.client.query(page, args![last]).await?;
        if rows.is_empty() {
            again.left.extend(say_no_orders(&no_orders));
            return Ok(again);
        }
        for row in rows.iter() {
            last = row.int("at")?;
            let text = row.str("text");
            let no_order = |says: Option<Does>| NoOrder {
                account: row.str("account").parse().ok(),
                number: row.i64("number"),
                says,
            };
            let Ok(order) = AccountOrder::parse(&text) else {
                no_orders.push(no_order(None));
                continue;
            };
            let said = *order.claims();
            let named = format!(
                "account {}, {}: `azctl {}`",
                said.account,
                ymd(seconds(said.day)),
                meaning(&said.does).command
            );
            match order.check(trust, now()) {
                // a run before has signed it already
                Ok(_) if text.lines().any(|line| line == mine) => continue,
                Ok(_) => {}
                Err(RestoreSigRefusal::RetiredKey { key_gen }) if Some(key_gen) == before => {}
                Err(RestoreSigRefusal::RetiredKey { key_gen }) => {
                    again.left.push(format!(
                        "{named}: signed by map key {key_gen}, which had ended before. If it still holds, order it again"
                    ));
                    continue;
                }
                Err(
                    RestoreSigRefusal::UnknownKey { .. }
                    | RestoreSigRefusal::NotItsUse { .. }
                    | RestoreSigRefusal::BadSignature { .. },
                ) => {
                    no_orders.push(no_order(Some(said.does)));
                    continue;
                }
            }
            let new = match signed(said, by, trust, now()) {
                Ok(new) => new,
                Err(why) => {
                    again.left.push(format!("{named}: {why}"));
                    continue;
                }
            };
            if ctl
                .client
                .execute(put, args![new, now(), last, text])
                .await?
                == 0
            {
                again
                    .left
                    .push(format!("{named}: the row has just changed"));
            } else {
                again.signed.push(named);
            }
        }
    }
}

/// A row of `account_orders` that is no order of the operator.
struct NoOrder {
    /// The account of the row, when it is the number of one.
    account: Option<AccountId>,
    number: i64,
    /// What the text orders, when it reads as an order.
    says: Option<Does>,
}

/// So many of them are named. Whoever writes into the table can write any number of rows.
const NAMED: usize = 20;

/// The sentences about these rows. Nothing of the text of a row is repeated: somebody chose it for the person to read.
fn say_no_orders(rows: &[NoOrder]) -> Vec<String> {
    let mut lines: Vec<String> = rows
        .iter()
        .filter_map(|row| Some((row.account?, row)))
        .take(NAMED)
        .map(|(account, row)| {
            let says = row.says.as_ref().map_or_else(String::new, |does| {
                format!(" (it says `azctl {}`)", meaning(does).command)
            });
            format!(
                "row {} about the account {account} in account_orders{says} is no order of the operator, or somebody has changed it: after a restore the storage does not carry it out again. If it was yours, order it again",
                row.number
            )
        })
        .collect();
    match rows.len().saturating_sub(lines.len()) {
        0 => {}
        more => lines.push(format!(
            "{more} more rows in account_orders are no orders of the operator"
        )),
    }
    lines
}

#[cfg(test)]
#[path = "account_order_tests.rs"]
mod tests;

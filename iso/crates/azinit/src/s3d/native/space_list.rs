//! Which spaces are mine, and which spaces of my company have no manager: `space_list`.
//!
//! An example. Anna's only laptop is gone. She has the code that she had printed, and with it a new laptop is in her account. It has her key, and
//! knows the number of no space. It asks here, and reads the member list of each space that it hears of. What this server says gives it no right.
//!
//! ```text
//!  the right to ask ──► read as far as the leader ──► every space: has she a role there now? ──► up to 1,000 of them, in the order of their numbers
//! ```
//!
//! An empty list means "you have no space", and a program may offer to make a first one then. So whatever cannot be read here is "ask again later".
//!
//! A space of an account that is closed or locked stays in the list. Without it the guest's device would take itself for thrown out and let go of
//! its copy. That the account is closed it hears when it asks for something in the space.
//!
//! Another example. Erin leaves the company, and the folder with the contracts is hers alone. Alice, an administrator, asks before that for the spaces that
//! would have no manager without Erin, and Erin shares it first. This list is for the owners and administrators of the account, and it says nothing about
//! what is in a space, not even its name: this server does not know it.

use azlin_regbase::{MemberId, SpaceId};
use azlin_registry::own_spaces::no_manager::{without_manager as unmanaged, WithoutManager};
use azlin_registry::own_spaces::{own_spaces, OwnSpaces as Found};
use azlin_wire::refuse::WhyForbidden;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{OwnSpaces, SpaceList, SpaceListAnswer, UnmanagedSpaces};

use super::allowed::{may, About, Allowed, Asked, Kind, May};
use super::answer::Refused;
use super::reply::Reply;
use super::store::Store;

impl Asked for SpaceList {
    fn about(&self) -> About {
        About::Account
    }
}

/// Names the spaces in which whoever asks has a role now, also those of other accounts.
pub async fn space_list<S: Store>(
    allowed: Allowed<S, may::Own>,
    ask: SpaceList,
) -> Result<Reply<S>, Refused> {
    // Somebody let her in a moment ago, and that is why she asks.
    allowed.catch_up().await?;
    let after = named(ask.after);
    let asker = allowed.asker().clone();
    let now = allowed.free().now();
    let found = allowed
        .look_with(move |rows, checks| own_spaces(rows, checks.teams, &asker, after, now))
        .await?;
    let (spaces, rest) = match found {
        Found::Part { spaces, rest } => (spaces, rest),
        Found::MayNot(why) => return Err(ended(&allowed, &why).await),
    };
    let spaces = List::new(spaces).ok_or_else(too_many)?;
    let answer = SpaceListAnswer { rest };
    Reply::checked(answer, "the spaces of somebody", &OwnSpaces { spaces })
}

/// Names the spaces of the account that have no manager. Whoever is `without` is counted as if he had left already.
///
/// The right to ask is that of every member. Whether he is an owner or an administrator is looked up in the same state from which the list is read.
pub async fn without_manager<S: Store>(
    allowed: Allowed<S, may::Member>,
    without: Setting<MemberId>,
    after: Setting<SpaceId>,
) -> Result<Reply<S>, Refused> {
    // Somebody may have been made a manager a moment ago, and that is why she looks once more.
    allowed.catch_up().await?;
    let (without, after) = (named(without), named(after));
    let asker = allowed.asker().clone();
    let now = allowed.free().now();
    let found = allowed
        .look_with(move |rows, checks| unmanaged(rows, checks.teams, &asker, without, after, now))
        .await?;
    let (spaces, rest) = match found {
        WithoutManager::Part { spaces, rest } => (spaces, rest),
        WithoutManager::NoRole => return Err(Refused::Forbidden(WhyForbidden::Role)),
        WithoutManager::MayNot(why) => return Err(ended(&allowed, &why).await),
    };
    let spaces = List::new(spaces).ok_or_else(too_many)?;
    let answer = SpaceListAnswer { rest };
    Reply::checked(
        answer,
        "the spaces without a manager",
        &UnmanagedSpaces { spaces },
    )
}

fn named<T>(value: Setting<T>) -> Option<T> {
    match value {
        Setting::Is(value) => Some(value),
        Setting::Unset => None,
    }
}

/// The right ended in this moment, so she hears what every other question is answered with now.
async fn ended<S: Store, R: Kind>(allowed: &Allowed<S, R>, why: &May) -> Refused {
    if let Err(refused) = allowed.still().await {
        return refused;
    }
    log::warn!(target: "azlin::native", "azlin/1: somebody may ask for a list of spaces and may not read it: {why:?}");
    Refused::NotReadable
}

fn too_many() -> Refused {
    log::error!(target: "azlin::native", "azlin/1: the registry gave more spaces than an answer has places for");
    Refused::NotReadable
}

#[cfg(test)]
#[path = "space_list_test.rs"]
mod tests;

//! Which spaces are mine: `space_list`.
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

use azlin_registry::own_spaces::{own_spaces, OwnSpaces as Found};
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{OwnSpaces, SpaceList, SpaceListAnswer};

use super::allowed::{may, About, Allowed, Asked};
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
    let after = match ask.after {
        Setting::Is(space) => Some(space),
        Setting::Unset => None,
    };
    let asker = allowed.asker().clone();
    let now = allowed.free().now();
    let found = allowed
        .look_with(move |rows, checks| own_spaces(rows, checks.teams, &asker, after, now))
        .await?;
    let (spaces, rest) = match found {
        Found::Part { spaces, rest } => (spaces, rest),
        Found::MayNot(why) => {
            // It ended in this moment, so she hears what every other question is answered with now.
            allowed.still().await?;
            log::warn!(target: "azlin::native", "azlin/1: somebody may ask for the list of his spaces and may not read it: {why:?}");
            return Err(Refused::NotReadable);
        }
    };
    let Some(spaces) = List::new(spaces) else {
        log::error!(target: "azlin::native", "azlin/1: the registry gave more spaces than an answer has places for");
        return Err(Refused::NotReadable);
    };
    let answer = SpaceListAnswer { rest };
    Reply::checked(answer, "the spaces of somebody", &OwnSpaces { spaces })
}

#[cfg(test)]
#[path = "space_list_test.rs"]
mod tests;

//! What somebody who watches may hear.
//!
//! A right that ends in the middle ends the news with it. Example: Bob's laptop has watched since the morning, and at
//! noon Anna takes Bob out of the space `S`. The change of 12:01 in `S` is read from the database, and only then
//! his right is looked up, so it is looked up in a state in which he is out. His laptop does not hear of it. What he may still
//! read goes on.

use std::sync::Arc;

use azlin_known::{Read, Why};
use azlin_regbase::{AccountId, AccountRole, SpaceId};
use azlin_registry::entries::EntriesLimit;
use azlin_registry::events::keys::{Belongs, Circle};
use azlin_registry::events::Audience;
use azlin_registry::rows::MemberState;
use azlin_registry::space_rows::{SpacePart, SpaceRowKey};
use azlin_registry::{RegistryRead, StoreError};

use super::{may, About, Allowed, May, Right, Whether, Who};
use crate::s3d::feed::rows::{Item, Sees, Whom};
use crate::s3d::feed::Feed;
use crate::s3d::native::answer::Refused;
use crate::s3d::native::limit::End;
use crate::s3d::native::limits::{Share, Watching};
use crate::s3d::native::names::Bucket;
use crate::s3d::native::store::Store;

/// Whether he may do something in a space now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InSpace {
    /// The objects of the space lie with this account.
    Yes { owner: AccountId },
    /// He may not, or there is no such space. He is not told which of the two.
    No,
}

/// Whether a piece of news is for him.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hears {
    Yes,
    No,
}

impl From<bool> for Hears {
    fn from(yes: bool) -> Hears {
        if yes {
            Hears::Yes
        } else {
            Hears::No
        }
    }
}

/// From which accounts somebody can be who hears of a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Home {
    Anywhere,
    /// Only from the one that has the space.
    ThatOfTheSpace,
}

/// What somebody has to be allowed to do in a space, and whose member he has to be. `None`: whoever may watch hears it.
const fn needs(sees: Sees) -> Option<(SpaceId, Right, Home)> {
    match sees {
        Sees::Watchers => None,
        Sees::Readers(space) => Some((space, Right::Read, Home::Anywhere)),
        Sees::Writers(space) => Some((space, Right::Change, Home::Anywhere)),
        Sees::Givers(space) => Some((space, Right::Read, Home::ThatOfTheSpace)),
        Sees::Managers(space) => Some((space, Right::Manage, Home::ThatOfTheSpace)),
    }
}

impl<S: Store> Allowed<S, may::Own> {
    /// Gives back the place among the questions of the account. A watch goes on for days, and a company with 1,000 laptops
    /// would have no place left for its files. The feed counts the watches by itself.
    #[must_use]
    pub fn sits_apart(self) -> Allowed<S, may::Own> {
        Allowed { seat: None, ..self }
    }

    /// Takes a place among the streams of news of this server. It counts for his account until it is dropped. One
    /// account gets a fifth of them at most: a company with 60,000 devices spreads over several servers.
    ///
    /// # Errors
    /// His account has its share, or there is no place at all. Another server may have one.
    pub fn watching(&self) -> Result<Watching, Refused> {
        let who = self.who().ok_or(Refused::Stranger)?;
        let share = Share::Of(Bucket::of(&who.account));
        self.inner.free.store.fair().watch(&share)
    }

    #[must_use]
    pub fn feed(&self) -> &Arc<Feed> {
        self.inner.free.store.feed()
    }

    /// Whether he may do this in a space now.
    ///
    /// The state of the account that has the space does not count. A watch only says that there is something new, and a device that hears nothing
    /// takes its copy for the newest one. It gets the files and the names behind it from questions that do ask for the state.
    ///
    /// # Errors
    /// This server cannot tell. That is no "he may not".
    pub async fn in_space(&self, space: SpaceId, right: Right) -> Result<InSpace, Refused> {
        let whether = Whether {
            asker: self.whether.asker.clone(),
            right,
            about: About::Space(space),
        };
        let late = Read::NotKnown(Why::NoAnswer);
        let end = End::after(self.inner.rules.answer);
        match end.or(late, self.inner.free.store.may(&whether)).await {
            Read::Known(May::Yes(yes)) => match yes.owner {
                Some(owner) => Ok(InSpace::Yes { owner }),
                None => {
                    log::error!(target: "azlin::native", "azlin/1: a space without an account that owns it");
                    Err(Refused::NotReadable)
                }
            },
            Read::Known(May::Never | May::Smaller | May::Ended) => Ok(InSpace::No),
            // that is not about this space: he may not watch any more, or this server is behind
            Read::Known(other @ (May::Behind | May::Expired | May::Revoked(_))) => {
                Err(self.inner.refused(&whether, &other).await)
            }
            Read::NotThere | Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    /// Whether he may hear this now. It has to be asked for each piece of news, after the piece was read, and right before it
    /// goes out.
    ///
    /// # Errors
    /// He may not watch any more, or this server cannot tell.
    pub async fn hears(&self, item: &Item) -> Result<Hears, Refused> {
        self.still().await?;
        if let Some((space, right, from)) = needs(item.sees) {
            let who = self.who().ok_or(Refused::Stranger)?;
            match (self.in_space(space, right).await?, from) {
                (InSpace::Yes { .. }, Home::Anywhere) => {}
                (InSpace::Yes { owner }, Home::ThatOfTheSpace) if owner == who.account => {}
                (InSpace::Yes { .. }, Home::ThatOfTheSpace) | (InSpace::No, _) => {
                    return Ok(Hears::No)
                }
            }
        }
        match item.whom {
            Whom::Listeners => Ok(Hears::Yes),
            Whom::Devices(audience) => self.is_among(audience).await,
            Whom::Circle(circle) => self.is_in(circle).await,
        }
    }

    /// Whether he is one of these people of his team, as the team is now.
    async fn is_in(&self, circle: Circle) -> Result<Hears, Refused> {
        let who = self.who().ok_or(Refused::Stranger)?;
        let now = self.free().now();
        let belongs = self.look_with(move |rows, checks| {
            circle.has(rows, checks.teams, &who.account, &who.member, now)
        });
        Ok(match belongs.await? {
            Belongs::Yes => Hears::Yes,
            Belongs::No => Hears::No,
        })
    }

    /// Whether his device is one of these. That it is not taken out was asked before.
    async fn is_among(&self, audience: Audience) -> Result<Hears, Refused> {
        let who = self.who().ok_or(Refused::Stranger)?;
        match among(&who, audience) {
            Among::Yes => Ok(Hears::Yes),
            Among::No => Ok(Hears::No),
            Among::AsAnAdmin => {
                let row = self.look(move |rows| rows.member(&who.account, &who.member));
                Ok(Hears::from(row.await?.is_some_and(|row| {
                    row.state == MemberState::Active
                        && matches!(row.role, AccountRole::Owner | AccountRole::Admin)
                })))
            }
        }
    }

    /// Every space of his account, whether he may read it or not.
    ///
    /// # Errors
    /// He may not watch any more, or the registry cannot be read.
    pub async fn spaces_of_account(&self) -> Result<Vec<SpaceId>, Refused> {
        let who = self.who().ok_or(Refused::Stranger)?;
        self.look(move |rows| spaces_of(rows, &who.account)).await
    }
}

/// Whether somebody belongs to an audience, as far as it can be said without the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Among {
    Yes,
    No,
    /// If he is an admin now.
    AsAnAdmin,
}

fn among(who: &Who, audience: Audience) -> Among {
    let is = |yes: bool| if yes { Among::Yes } else { Among::No };
    match audience {
        Audience::AllDevicesOfAccount => Among::Yes,
        Audience::Device(device) => is(who.device == Some(device)),
        Audience::MemberDevices(member) => is(who.member == member),
        Audience::AdminsAndMemberDevices(member) if who.member == member => Among::Yes,
        Audience::AdminsAndMemberDevices(_) | Audience::AccountAdmins => Among::AsAnAdmin,
    }
}

/// Whether this is for certain other people. A company tells 1,000 of its people that they were let into a space, and none of
/// their devices has to ask the registry about the other 999.
#[must_use]
pub fn is_for_others(whom: Whom, who: &Who) -> bool {
    match whom {
        // the registry has to be asked
        Whom::Listeners | Whom::Circle(_) => false,
        Whom::Devices(audience) => among(who, audience) == Among::No,
    }
}

/// The spaces of an account, in the order of their ids. A space has many rows, and this reads the first one of each.
fn spaces_of(rows: &dyn RegistryRead, account: &AccountId) -> Result<Vec<SpaceId>, StoreError> {
    let mut spaces = Vec::new();
    let mut next = Some(SpaceId::from_bytes([0; 16]));
    while let Some(from) = next {
        let from = SpaceRowKey::Of(from, SpacePart::Now);
        let page = rows.space_rows_page(account, &from, EntriesLimit::new(1)?)?;
        next = match page.first().and_then(|row| row.key().space()) {
            Some(space) => {
                spaces.push(space);
                after(&space)
            }
            None => None,
        };
    }
    Ok(spaces)
}

/// The id behind this one. `None`: it is the last.
fn after(space: &SpaceId) -> Option<SpaceId> {
    let number = u128::from_be_bytes(*space.as_bytes()).checked_add(1)?;
    Some(SpaceId::from_bytes(number.to_be_bytes()))
}

#[cfg(test)]
#[path = "news_test.rs"]
mod tests;

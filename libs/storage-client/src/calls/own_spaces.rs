//! Which spaces somebody has.

use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    head::Header,
    values::Setting,
    verbs::{OwnSpace, OwnSpaces, SpaceList, SpaceListAnswer},
};
use bytes::Bytes;

use crate::{
    client::{Answer, Client, Unanswered},
    fault::{Lost, NotDone},
    node::NodeId,
    nodes::Whom,
};

/// How many parts of the list are read, with up to 1,000 spaces in each. A longer list is one that a server makes up.
const PARTS_MOST: usize = 1_000;

/// How many servers may answer with a part that does not go on from the one before it.
const ROUNDS: usize = 3;

/// What the storage says about the spaces in which somebody has a role now.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Spaces {
    /// The whole list, in the order of the numbers of the spaces, also those of other accounts.
    ///
    /// It is the word of a server and gives nobody a right: the device reads the member list of each space and goes by that. A space that this
    /// device knows and that is missing here is not gone.
    All(Claimed<Vec<OwnSpace>>),
    /// No server said it, or the list broke off in the middle. This is never "no spaces", so nobody makes a first space after it.
    NotKnown(NotDone),
}

impl Client {
    /// Asks for all spaces in which this person has a role, directly or through a group. An app hears those of its grants.
    ///
    /// Example: Anna loses her only laptop and comes back with the printed code. She has her account and her key again, and nothing on the new
    /// laptop knows which spaces are hers. When the storage cannot say it now, the program says so and asks again later. An empty list would
    /// look as if all her files were gone.
    pub async fn spaces(&self) -> Spaces {
        match self.until_stopped(Box::pin(self.read_spaces())).await {
            Ok(all) => Spaces::All(Claimed::of(all)),
            Err(why) => Spaces::NotKnown(why),
        }
    }

    async fn read_spaces(&self) -> Result<Vec<OwnSpace>, NotDone> {
        let mut all = Vec::new();
        // Those whose part did not go on from the one before it.
        let mut had: Vec<NodeId> = Vec::new();
        let mut asked = SpaceList {
            after: Setting::Unset,
        };
        for _ in 0..PARTS_MOST {
            let (spaces, next) = loop {
                let make = |_| Ok(asked.clone());
                // Another server goes on from the same number: the numbers of the spaces are the same everywhere.
                let whom = Whom::LastThese(had.clone());
                let answer = self.ask(make, Bytes::new(), OwnSpaces::MOST, whom).await;
                let answer = answer.map_err(Unanswered::into_not_done)?;
                match part_of(&asked, &answer) {
                    Some(part) => break part,
                    None if had.len() + 1 == ROUNDS => return Err(NotDone::NoAnswer(Lost::Odd)),
                    None => had.push(answer.from),
                }
            };
            all.extend(spaces);
            match next {
                None => return Ok(all),
                Some(last) => asked.after = Setting::Is(last),
            }
        }
        Err(NotDone::NoAnswer(Lost::TooLong))
    }
}

/// The spaces of a part, and the number behind which the next one begins. `None`: it is no answer to this question.
fn part_of(
    asked: &SpaceList,
    answer: &Answer<SpaceListAnswer>,
) -> Option<(Vec<OwnSpace>, Option<SpaceId>)> {
    let body = OwnSpaces::read(&answer.body).ok()?;
    let next = answer.said.clone().to_check().next(asked, &body).ok()?;
    Some((body.spaces.into_vec(), next))
}

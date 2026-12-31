//! Which spaces somebody has, and which ones of an account nobody manages.

use azlin_seams::{MemberId, SpaceId};
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    head::Header,
    values::Setting,
    verbs::{
        OwnSpace, OwnSpaces, SpaceList, SpaceListAnswer, UnmanagedSpace, UnmanagedSpaces,
        WhichSpaces,
    },
};
use bytes::Bytes;

use crate::{
    client::{Answer, Client, Unanswered},
    fault::{Lost, NotDone},
    node::NodeId,
    nodes::Whom,
};

/// How many parts of the list are read. In each the server has looked at some thousand spaces of the account, and a part can be empty. A longer list
/// is one that a server makes up.
const PARTS_MOST: usize = 1_000;

/// How many servers may answer with a part that does not go on from the one before it.
const ROUNDS: usize = 3;

/// A list of spaces, as a server says it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Spaces<Row = OwnSpace> {
    /// The whole list, in the order of the numbers of the spaces.
    ///
    /// It is the word of a server and gives nobody a right: the device reads the member list of each space and goes by that. A space that this
    /// device knows and that is missing here is not gone.
    All(Claimed<Vec<Row>>),
    /// No server said it, or the list broke off in the middle. This is never "no spaces": nobody makes a first space after it, and no page says that
    /// every space has a manager.
    NotKnown(NotDone),
}

impl<Row> Spaces<Row> {
    fn of(read: Result<Vec<Row>, NotDone>) -> Spaces<Row> {
        match read {
            Ok(all) => Spaces::All(Claimed::of(all)),
            Err(why) => Spaces::NotKnown(why),
        }
    }
}

/// The spaces of a part, and the number behind which the next one begins. `None`: it is no answer to this question.
type Part<Row> = Option<(Vec<Row>, Option<SpaceId>)>;

impl Client {
    /// Asks for all spaces in which this person has a role, directly or through a group, also those of other accounts. An app hears those of its
    /// grants.
    ///
    /// Example: Anna loses her only laptop and comes back with the printed code. She has her account and her key again, and nothing on the new
    /// laptop knows which spaces are hers. When the storage cannot say it now, the program says so and asks again later. An empty list would
    /// look as if all her files were gone.
    pub async fn spaces(&self) -> Spaces {
        let read = self.read_spaces(WhichSpaces::Mine, own_part);
        Spaces::of(self.until_stopped(Box::pin(read)).await)
    }

    /// Asks for the spaces of the own account that have no manager, for an owner or an admin of it. `without` is counted as if he were gone already.
    ///
    /// Example: Bob leaves the company, and nobody but him manages the folder with the contracts. The admin asks with Bob in `without` before she
    /// takes him out, sees that folder, and makes Carla its manager first. After [`Spaces::NotKnown`] her program says that it could not find out, and
    /// not that Bob can go.
    pub async fn spaces_without_manager(
        &self,
        without: Option<MemberId>,
    ) -> Spaces<UnmanagedSpace> {
        let without = without.map_or(Setting::Unset, Setting::Is);
        let read = self.read_spaces(WhichSpaces::WithoutManager { without }, unmanaged_part);
        Spaces::of(self.until_stopped(Box::pin(read)).await)
    }

    async fn read_spaces<Row>(
        &self,
        which: WhichSpaces,
        part_of: fn(&SpaceList, &Answer<SpaceListAnswer>) -> Part<Row>,
    ) -> Result<Vec<Row>, NotDone> {
        let mut all = Vec::new();
        // Those whose part did not go on from the one before it.
        let mut had: Vec<NodeId> = Vec::new();
        let mut asked = SpaceList {
            which,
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

fn own_part(asked: &SpaceList, answer: &Answer<SpaceListAnswer>) -> Part<OwnSpace> {
    let body = OwnSpaces::read(&answer.body).ok()?;
    let next = answer.said.clone().to_check().next(asked, &body).ok()?;
    Some((body.spaces.into_vec(), next))
}

fn unmanaged_part(asked: &SpaceList, answer: &Answer<SpaceListAnswer>) -> Part<UnmanagedSpace> {
    let body = UnmanagedSpaces::read(&answer.body).ok()?;
    let said = answer.said.clone().to_check();
    let next = said.next_unmanaged(asked, &body).ok()?;
    Some((body.spaces.into_vec(), next))
}

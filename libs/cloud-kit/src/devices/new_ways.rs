//! A new paper, and cards for three people whom somebody trusts, made on a computer that is in the account.
//!
//! Example: Anna cannot find her paper any more. She makes a new one, and cards for her brother, a friend and a neighbour with it. All of them
//! count after thirty days, because a thief with her laptop could have made them as well, and in that time her other devices see it. The old
//! paper brings her back until then.

use std::fmt;

use azlin_client::{
    enroll::{new_ways, paper_text, ways_with, NewCards, NoKeys, WayBack, WayStanding},
    first::AccountAddress,
};
use azlin_keys::strong::recovery::{StrongCode, WayForm, WayOwner};
use azlin_seams::{AccountId, MemberId, OsEntropy, Stamp};
use azlin_teamlog::WaysStand;
use zeroize::Zeroizing;

use super::{change::Sends, fault::Fault, this_device::ThisDevice};

/// What somebody wants to have new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewWay {
    Paper,
    Cards,
    PaperAndCards,
}

/// What happens to a paper or to cards that were made some days ago and do not count yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OthersThatWait {
    /// They stay, and nothing new is made.
    Stay,
    /// The new ones take their place, so the ones that wait never count.
    End,
}

/// From when on a paper or cards bring somebody back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counts {
    AtOnce,
    From(Stamp),
}

/// What came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeWays {
    Made(Counts),
    /// Nothing was made: others wait until then, and they would have been lost.
    OthersWait {
        until: Stamp,
    },
}

/// The texts to print. Whoever has one of the papers, or two of the cards, comes into the account as this person.
pub struct WayTexts {
    pub paper: Option<Zeroizing<String>>,
    /// Three, or none. Each is for another person.
    pub cards: Vec<Zeroizing<String>>,
}

impl fmt::Debug for WayTexts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let paper = if self.paper.is_some() {
            "a paper"
        } else {
            "no paper"
        };
        write!(f, "WayTexts({paper}, {} cards)", self.cards.len())
    }
}

/// Draws a new paper. `print` gets its text, and has written it down when it returns. The paper brings nobody back before its way stands in the log.
pub(super) fn printed_paper(
    address: &AccountAddress,
    member: MemberId,
    now: Stamp,
    print: impl FnOnce(&str) -> Result<(), Fault>,
) -> Result<WayBack, Fault> {
    let code = StrongCode::generate(&mut OsEntropy).map_err(NoKeys::from)?;
    let owner = WayOwner {
        account: AccountId::from_bytes(*address.account.bytes()),
        member,
    };
    let way = WayBack::by_code(&owner, &code, WayForm::One, now)?;
    print(&paper_text(address, &member, &code))?;
    Ok(way)
}

impl ThisDevice {
    /// Makes a new paper, new cards or both. What is not made anew stays as it is. It takes a second and half a gigabyte of memory for each.
    ///
    /// `print` gets the texts before anything is sent, and it has written them down when it returns.
    ///
    /// # Errors
    ///
    /// The change was not made, or it cannot be found in the log ([`Fault::NotConfirmed`]). The old paper goes on to count then.
    pub fn new_ways(
        &self,
        what: NewWay,
        others: OthersThatWait,
        print: impl FnOnce(&WayTexts) -> Result<(), Fault>,
    ) -> Result<MadeWays, Fault> {
        let now = self.now()?;
        let log = self.team()?.at(now);
        let member = self.member(&log)?;
        let waits = log
            .ways_of(&member)
            .iter()
            .find_map(|set| match set.stands {
                WaysStand::Waits(until) => Some(until),
                WaysStand::Counts => None,
            });
        match (waits, others) {
            (Some(until), OthersThatWait::Stay) => return Ok(MadeWays::OthersWait { until }),
            (Some(_), OthersThatWait::End) | (None, _) => {}
        }

        let (makes_paper, makes_cards) = match what {
            NewWay::Paper => (true, false),
            NewWay::Cards => (false, true),
            NewWay::PaperAndCards => (true, true),
        };
        let mut texts = WayTexts {
            paper: None,
            cards: Vec::new(),
        };
        let mut ways = Vec::with_capacity(2);
        if makes_paper {
            let code = StrongCode::generate(&mut OsEntropy).map_err(NoKeys::from)?;
            let owner = WayOwner {
                account: self.account(),
                member,
            };
            ways.push(WayBack::by_code(&owner, &code, WayForm::One, now)?);
            texts.paper = Some(paper_text(self.address(), &member, &code));
        }
        if makes_cards {
            let cards = NewCards::draw(self.address(), member, WayForm::One, now, &mut OsEntropy)?;
            texts.cards = cards.texts().to_vec();
            ways.push(cards.into_way());
        }
        let public = ways.iter().map(WayBack::public);
        let public = public.collect::<Result<Vec<_>, NoKeys>>()?;
        print(&texts)?;
        self.changes(Sends::New, |inside, _team| {
            let ways = ways_with(inside, &public)?;
            Ok(new_ways(inside, &ways, &mut OsEntropy)?)
        })?;
        // Both stand in one set, so they count at the same time.
        let one = ways.first().ok_or(Fault::NotConfirmed)?;
        self.counts(one).map(MadeWays::Made)
    }

    /// From when on the way counts, by the log.
    pub(super) fn counts(&self, way: &WayBack) -> Result<Counts, Fault> {
        match way.standing(&self.team()?.at(self.now()?)) {
            WayStanding::Counts => Ok(Counts::AtOnce),
            WayStanding::Waits { until } => Ok(Counts::From(until)),
            WayStanding::NotKnown => Err(Fault::NotConfirmed),
        }
    }
}

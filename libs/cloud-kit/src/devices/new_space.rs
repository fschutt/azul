//! One more space of the account, for something that several people do together.
//!
//! Example: Anna shares the list of the servers of her company with two colleagues. It does not go into the first space of the account, where her own
//! files are. It gets a space of its own, and she lets the two into that one.

use azlin_seams::{OsEntropy, SpaceId};
use azlin_spaces::SpaceKind;

use super::{
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};

impl ThisDevice {
    /// Makes a space whose first manager is the person of this computer. Whoever is let in later reads what is older.
    ///
    /// # Errors
    ///
    /// The storage did not take it, or its answer was lost. In the second case the space can be there all the same. So a caller first looks whether
    /// there is one that it has begun ([`ThisDevice::look_for_spaces`] and [`ThisDevice::has_made`]), and makes another one only when there is none.
    pub fn new_space(&self) -> Result<SpaceId, Fault> {
        let space =
            SpaceId::generate(&mut OsEntropy).map_err(|why| Fault::Computer(why.to_string()))?;
        let sent = self.make_space(space, SpaceKind::Shared, &self.team()?);
        match (self.space(space, HowNew::Now), sent) {
            (Ok(seen), _) if seen.list.state().is_created() => {}
            (_, Err(why)) | (Err(why), Ok(())) => return Err(why),
            // The server said that it is done, and the list has no first entry.
            (Ok(_), Ok(())) => return Err(Fault::NotConfirmed),
        }
        self.folder().change(|record| {
            if !record.spaces.contains(&space) {
                record.spaces.push(space);
            }
        })?;
        Ok(space)
    }

    /// Whether the person of this computer has made this space with [`ThisDevice::new_space`], by the signed list of the space.
    ///
    /// # Errors
    ///
    /// The lists could not be read.
    pub fn has_made(&self, space: SpaceId) -> Result<bool, Fault> {
        let seen = self.space(space, HowNew::Minutes)?;
        let me = self.member(&seen.team.at(self.now()?))?;
        let list = seen.list.state();
        Ok(list.kind() == Some(SpaceKind::Shared) && list.created_by() == Some(me))
    }
}

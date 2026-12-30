//! What a log asks about its space: who may write there, what its keys are, and where its logs ended when it got a new key.
//!
//! The answers come from the signed lists as this device has read and checked them ([`crate::azlin::place`]). A log never asks a server about any of
//! this. In the tests the answers are written down.

use std::{collections::BTreeMap, sync::Arc};

use azlin_chain::{Position, Restores, SignedEnds};
use azlin_content::pack::SealKey;
use azlin_known::{Read, Why};
use azlin_regbase::{DocumentKey, EndOfList, FirstHad, Fits, LogName, Place, ReadList, RecordPlace, Waiting};
use azlin_seams::{Epoch, SpaceId, Stamp};
use azlin_space_log::Members;
use azlin_spaces::SpaceState;
use azlin_sync_node::DeviceAuthor;

use super::way::Way;
use crate::util::Result;

/// How new the lists have to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HowNew {
    /// Some minutes old at most.
    Minutes,
    /// Read now.
    Now,
}

/// The space of a log.
pub(crate) trait Home: Send + Sync {
    fn space(&self) -> SpaceId;

    /// The signed lists and the keys.
    ///
    /// # Errors
    ///
    /// They cannot be read. Then nobody can say what counts, and nothing is shown and nothing is written.
    fn knows(&self, how: HowNew) -> Result<Arc<dyn Knows>>;

    /// Asks for the table with the ends of the logs at the new key `epoch`. From then on [`Knows::end`] has it.
    ///
    /// # Errors
    ///
    /// It did not come, or it is not the one that the signed list names.
    fn bring_ends(&self, epoch: Epoch) -> Result<()>;

    /// The signed records of the restores that this device has read. A log comes back shorter, or with other records, only after one of these.
    fn restores(&self) -> Arc<Restores>;

    /// The signed time of the servers at this moment, as far as this device knows it.
    fn time(&self) -> FirstHad;

    fn way(&self) -> &dyn Way;

    /// The key with which this device signs.
    fn signer(&self) -> &DocumentKey;
}

/// The signed lists and the keys of a space at one moment.
pub(crate) trait Knows: Send + Sync {
    /// Who may write.
    fn members(&self) -> &dyn Members;

    /// How the two places that somebody names fit the lists: the worse of the two answers ([`fits_in_time`]). `first_had`: since when this device has the record
    /// that names them.
    fn fits(&self, at: &Position, first_had: FirstHad) -> Fits;

    /// The last record of this log that the new key `epoch` names. [`Read::NotThere`]: the log had no record then. [`Read::NotKnown`]: the table has not
    /// come yet ([`Home::bring_ends`]).
    fn end(&self, epoch: Epoch, log: &LogName) -> Read<RecordPlace>;

    /// The key with this number, as `azcloud_kit::space::Keys::numbered` gives it.
    fn key(&self, epoch: Epoch) -> Read<SealKey>;

    /// The newest key that the list names. Whatever is new is sealed with it and with no other.
    ///
    /// # Errors
    ///
    /// This device does not have it yet.
    fn newest_key(&self) -> Result<SealKey>;

    /// This device as the author of a record, with the places up to which it has read the lists.
    ///
    /// # Errors
    ///
    /// The lists do not have this device.
    fn me(&self) -> Result<DeviceAuthor>;

    /// The end of the member list. What was judged by a list with this end holds until the list goes on.
    fn list_ends(&self) -> Option<Place>;

    /// The time of the servers, by their signature.
    fn now(&self) -> Stamp;
}

/// How a place that somebody names fits a list. "Not read yet" has an end: whoever signs can only have read what was there before. So the first head of the list
/// that was signed after this device had the record decides. A place behind the end of that head was never there.
///
/// Example: Eve writes a message and names entry 9,000 of a list that has 40. Nobody can say whether her message counts, so a program that works off the log
/// stops there. Some minutes later the servers sign that entry 41 is the last one. Then her message counts for nobody, and the program goes on.
pub(crate) fn fits_in_time(place: &Place, list: &impl ReadList, newest: Option<&EndOfList>, first_had: FirstHad) -> Fits {
    match (place.fits(list), newest) {
        (Fits::NotReadYet, Some(newest)) => match place.waiting(first_had, newest) {
            Waiting::GoesOn => Fits::NotReadYet,
            Waiting::OtherHash => Fits::OtherHash,
        },
        (fits, _) => fits,
    }
}

/// The worse of two answers: a place that is wrong wins over one that this device cannot judge yet.
pub(crate) const fn worse(one: Fits, other: Fits) -> Fits {
    const fn rank(fits: Fits) -> u8 {
        match fits {
            Fits::Same => 0,
            Fits::NotReadYet => 1,
            Fits::NotKnown => 2,
            Fits::LostWithRestore => 3,
            Fits::OtherHash => 4,
        }
    }
    if rank(one) >= rank(other) {
        one
    } else {
        other
    }
}

/// The tables with the ends of the logs that this device has fetched, each under the number of its key.
pub(crate) type Tables = BTreeMap<Epoch, Arc<SignedEnds>>;

/// The end of a log at the new key `epoch`, by the signed member list and the tables that it names.
///
/// A key without a table says that no log got a record since the key before it, so the table before counts. The table counts always. Only for a log that it
/// left out does an entry `log_end_add` of the list name an end. Example: the table ends a log with record 40, and a manager names record 60 later. Record 40
/// stays the end.
pub(crate) fn end_at(list: &SpaceState, tables: &Tables, epoch: Epoch, log: &LogName) -> Read<RecordPlace> {
    let mut keys: Vec<_> = list.epochs().filter(|(number, _)| *number <= epoch).collect();
    if !keys.iter().any(|(number, _)| *number == epoch) {
        return Read::NotKnown(Why::NoAnswer);
    }
    keys.reverse();
    for (number, key) in keys {
        let named_later = || list.log_ends().find(|row| row.epoch == number && row.log == *log).map(|row| row.end);
        if key.ends.is_some() {
            let Some(table) = tables.get(&number) else {
                return Read::NotKnown(Why::NoAnswer);
            };
            return table.end(log).or_else(named_later).map_or(Read::NotThere, Read::Known);
        }
        if let Some(end) = named_later() {
            return Read::Known(end);
        }
    }
    Read::NotThere
}

/// The key whose table [`end_at`] needs for the end of a log at `epoch`. `None`: no key up to there names a table.
pub(crate) fn table_for(list: &SpaceState, epoch: Epoch) -> Option<Epoch> {
    let named = list.epochs().filter(|(number, key)| *number <= epoch && key.ends.is_some());
    named.map(|(number, _)| number).max()
}

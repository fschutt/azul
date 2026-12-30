//! Where a program keeps the credential between two starts: a file, or the keychain of the system.

/// The place of one record. All programs of one device that speak for the same person share it. For
/// example the window of AzDrive and its command line have one credential together.
///
/// Nobody is locked out when the place does not work: the program asks a server for a new credential then.
pub trait Keep: Send + Sync {
    /// Held by the one program that asks for a new credential. It ends when it is dropped, and also
    /// when the program is killed: a lock of the operating system does that, a file that only stands
    /// there does not.
    type Alone: Send;

    /// Makes this program the only one that asks. Two programs that ask at the same moment name the same
    /// last credential, and for the servers that looks like a copied key.
    ///
    /// # Errors
    ///
    /// [`NotAlone::Taken`] when another one asks now. It does not wait for it.
    fn alone(&self) -> Result<Self::Alone, NotAlone>;

    /// The record as it was written last.
    ///
    /// # Errors
    ///
    /// [`KeepFault::NotRead`] when the place does not answer. A place without a record is no error.
    fn read(&self) -> Result<Stored, KeepFault>;

    /// Puts `record` in the place of the last one. After a loss of power there is the old record or
    /// the new one, whole: write a second file, flush it to the disk, and rename it.
    ///
    /// The credential in it is worth nothing without the key of the device. It says who the person is, so
    /// nobody else may read the place.
    ///
    /// # Errors
    ///
    /// [`KeepFault::NotWritten`] when that is not sure.
    fn write(&self, alone: &Self::Alone, record: &[u8]) -> Result<(), KeepFault>;
}

/// What is in the place.
pub enum Stored {
    /// There is no record.
    Nothing,
    /// The record.
    Record(Vec<u8>),
}

/// This program is not the only one that asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotAlone {
    /// Another program of this device asks now.
    #[error("another program of this device asks for a new credential now")]
    Taken,
    /// The place does not say it.
    #[error(transparent)]
    Fault(#[from] KeepFault),
}

/// What is wrong with the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeepFault {
    /// It cannot be read now, for example because the keychain is locked.
    #[error("the saved sign-in cannot be read now")]
    NotRead,
    /// It takes nothing, for example because the disk is full.
    #[error("the new sign-in cannot be saved")]
    NotWritten,
}

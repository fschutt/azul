//! What the servers say about the account itself: its paid time ends, or it is going to be closed.

use azlin_session::AccountNotice;

use super::this_device::ThisDevice;

impl ThisDevice {
    /// What the people of the account have to hear, for example that it is paid until 14 January. A program shows the line as long as this is
    /// there.
    ///
    /// It comes with each credential and lies beside it in the folder of the account, so it is there at the next start too, and in every
    /// program of this computer. A credential lasts for hours: after somebody has paid, the program calls [`ThisDevice::renew`] and asks here
    /// again, and the line goes at once.
    #[must_use]
    pub fn notice(&self) -> Option<AccountNotice> {
        self.voice().notice()
    }
}

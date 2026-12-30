//! The servers of the storage, asked over the storage client: [`Asks`] for `azdrive storage check`.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use azlin_client::{Account, Client, ClientSettings, Share};
use azlin_contract::silent::Heard;
use tokio::runtime::{Builder, Runtime};

use super::{
    exit::{self, Failure},
    storage_check::Asks,
};

/// The storage client of one command, with the thread it runs on.
pub struct Servers {
    runtime: Runtime,
    client: Client,
    /// The same servers in each round. Of a big storage it asks 16.
    share: Share,
}

impl Servers {
    /// Starts the client. Without an account it asks as a stranger: a server proves its key to him too, so he hears whether
    /// it is there.
    ///
    /// # Errors
    ///
    /// The settings or the folder of the client cannot be used, for example because AzDrive runs and has that folder.
    pub fn start(settings: ClientSettings, account: Option<Arc<dyn Account>>) -> Result<Servers, Failure> {
        // One thread is enough. The questions of a round wait for the network, and that they do at the same time.
        let runtime = Builder::new_current_thread().enable_all().build();
        let runtime = runtime.map_err(|why| Failure::new(exit::IO, "io", format!("storage check: {why}")))?;
        let client = runtime
            .block_on(Client::start(settings))
            .map_err(|why| Failure::config("no-storage-client", format!("storage check: {why}")))?;
        if let Some(account) = account {
            client.sign_in(account);
        }
        Ok(Servers { runtime, client, share: Share::draw() })
    }

    /// Says goodbye to the servers, and the folder of the client is free again.
    pub fn stop(self) {
        self.runtime.block_on(self.client.stop());
    }
}

impl Asks for Servers {
    fn ask(&mut self, longest: Duration) -> Result<BTreeMap<String, Heard>, Failure> {
        let asked = self.runtime.block_on(self.client.signs(self.share, longest));
        let signs = asked.map_err(|why| Failure::new(exit::TRY_LATER, "storage-down", format!("storage check: {why}")))?;
        Ok(signs.into_values().map(|sign| (sign.at.to_string(), sign.heard)).collect())
    }
}

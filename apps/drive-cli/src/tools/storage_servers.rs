//! `azdrive storage check <azlin://...>`: the servers of the storage, asked over the storage client.
//!
//! The command needs no login. The line names one server and the root key of the storage. That server has the signed list of
//! the others that a stranger may ask, and each of them proves its key to him as well.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

use azlin_client::{
    first::{begin, AzlinText, Begun, StorageAddress, Way},
    Client, ClientSettings, ClientVersion, Limits, NoStart, Platform, Share,
};
use azlin_contract::silent::{Heard, Pace};
use tokio::runtime::{Builder, Runtime};

use super::{
    exit::{self, Failure},
    storage_check::{self, Asks, SystemPauses},
    Ctx,
};

/// The command.
///
/// # Errors
///
/// The line is none of a storage, or not all servers answer.
pub fn check(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let address = address_in(&cx.parsed.positionals)?;
    // The client locks its folder, so a second check at the same time says that the folder is in use.
    let folder = cx
        .parts
        .platform
        .physical(&cx.settings.state_dir.join("storage-check"));
    let mut servers = Servers::of(&address, folder)?;
    let checked = storage_check::run(cx, &mut servers, &mut SystemPauses::new());
    servers.stop();
    checked
}

fn address_in(words: &[String]) -> Result<StorageAddress, Failure> {
    let [text] = words else {
        return Err(Failure::usage(
            "storage check: name one storage by its azlin:// line",
        ));
    };
    match AzlinText::read(text) {
        Ok(AzlinText::Storage(address)) => Ok(address),
        Ok(AzlinText::Account(account)) => Ok(account.storage),
        Ok(AzlinText::App(_)) => Err(Failure::usage(
            "storage check: this azlin:// line is for an app and names no storage",
        )),
        Err(why) => Err(Failure::usage(format!("storage check: {why}"))),
    }
}

/// The storage client of one command, with the thread it runs on.
pub struct Servers {
    runtime: Runtime,
    client: Client,
    /// The same servers in each round. Of a big storage it asks 16.
    share: Share,
}

impl Servers {
    /// Learns which servers there are.
    ///
    /// # Errors
    ///
    /// The folder of the client cannot be used. That no server answers is no error here: the rounds say so.
    pub fn of(address: &StorageAddress, folder: PathBuf) -> Result<Servers, Failure> {
        // One thread is enough. The questions of a round wait for the network, and that they do at the same time.
        let runtime = Builder::new_current_thread().enable_all().build();
        let runtime =
            runtime.map_err(|why| Failure::new(exit::IO, "io", format!("storage check: {why}")))?;
        let Way { anchors, nodes } = Way::by_text(address);
        let settings = ClientSettings {
            folder,
            anchors,
            nodes,
            version: version(),
            platform: platform(),
            uploads: None,
            limits: Limits::STANDARD,
            provider: Arc::new(azlin_tls::quic::quic_provider()),
        };
        let client = runtime
            .block_on(that_knows_them(settings))
            .map_err(|why| Failure::config("no-storage-client", format!("storage check: {why}")))?;
        Ok(Servers {
            runtime,
            client,
            share: Share::draw(),
        })
    }

    /// Says goodbye to the servers, and the folder of the client is free again.
    pub fn stop(self) {
        self.runtime.block_on(self.client.stop());
    }
}

/// A client that knows every server of the signed list.
async fn that_knows_them(mut settings: ClientSettings) -> Result<Client, NoStart> {
    let stranger = match begin(settings.clone()).await? {
        Begun::Known(client) => return Ok(client),
        Begun::Stranger(stranger) => stranger,
    };
    let met = tokio::time::timeout(Pace::BY_HAND.round, stranger.meet()).await;
    // drop: without the list the rounds ask the server of the line, and they say what is wrong with it
    if let Ok(Ok(met)) = met {
        let seeds = met.seeds();
        if !seeds.is_empty() {
            settings.nodes = seeds;
        }
    }
    // The list is not kept: nobody was asked whether this is the right storage.
    stranger.stop().await;
    Client::start(settings).await
}

fn version() -> ClientVersion {
    // Cargo writes these three, and each is a number.
    let number = |text: &str| text.parse().unwrap_or(0);
    ClientVersion::new(
        number(env!("CARGO_PKG_VERSION_MAJOR")),
        number(env!("CARGO_PKG_VERSION_MINOR")),
        number(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

const fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    }
}

impl Asks for Servers {
    fn ask(&mut self, longest: Duration) -> Result<BTreeMap<String, Heard>, Failure> {
        let asked = self
            .runtime
            .block_on(self.client.signs(self.share, longest));
        let signs = asked.map_err(|why| {
            Failure::new(
                exit::TRY_LATER,
                "storage-down",
                format!("storage check: {why}"),
            )
        })?;
        Ok(signs
            .into_values()
            .map(|sign| (sign.at.to_string(), sign.heard))
            .collect())
    }
}

#[cfg(test)]
#[path = "storage_servers_test.rs"]
mod tests;

//! `azproxy serve --file PATH`: a page served from this computer for a look, with no server and no network: one site (`local`),
//! the plain listener. It is for debugging.
//!
//! `PATH` is a folder (it is packed with the owner key of this computer, as `package` packs it) or a `.sdt` file. By default only
//! this computer can reach it. With `--lan` it listens on the address of
//! this computer on the local network, so a phone in the next room can open it. A public address is refused unless `--public`
//! says that is meant. The router is not touched: how to forward a port is in the help text, not done by the program.

use std::{net::IpAddr, path::Path};

use azdrive_cli::tools::exit::{self, Failure};
use azul_crypto::Rng;

use crate::{
    config::{valid_bind, Config, Exposure},
    home::Home,
    lan::is_lan_address,
    limits::Limits,
    pages::{self, LocalRequest, LOCAL_SITE},
    push::{self, Accepted},
    store::Store,
};

/// The port a page is served on when `--port` does not say.
pub const DEFAULT_PORT: u16 = 8080;

/// The address of this computer on a local network: the one its own route to the network uses. Nothing is sent (a UDP socket
/// that is connected only chooses the route). `None` when there is no route, or the route is a public address.
#[must_use]
pub fn lan_address() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (is_lan_address(address) && !address.is_loopback()).then_some(address)
}

/// The address to listen on, and who may reach it.
///
/// `bind` is `--bind`; without it the address is this computer's (`127.0.0.1`), or with `lan` the one of the local network
/// (`found`, from [`lan_address`]). An address that is not this computer's or a local network's is refused unless `public`.
///
/// # Errors
///
/// A usage failure (64) for a `bind` that is no IP address; a refusal (2) for a `lan` with no address to be found
/// (`no-lan-address`), and for a public address without `public` (`plain-http-public`).
pub fn choose_bind(lan: bool, public: bool, bind: Option<&str>, found: Option<IpAddr>) -> Result<(String, Exposure), Failure> {
    let bind = match bind {
        Some(text) if !valid_bind(text) => return Err(Failure::usage(format!("--bind {text:?} is not an IP address"))),
        Some(text) => text.to_string(),
        None if lan => found.map(|address| address.to_string()).ok_or_else(|| Failure::new(exit::REFUSED, "no-lan-address", "serve --lan: no address of this computer on a local network could be found (no route, or the route is a public address): give one with --bind ADDRESS"))?,
        None => "127.0.0.1".to_string(),
    };
    let ip: IpAddr = bind.parse().map_err(|_| Failure::usage(format!("--bind {bind:?} is not an IP address")))?;
    let exposure = if ip.is_loopback() {
        Exposure::ThisComputer
    } else if is_lan_address(ip) {
        Exposure::LocalNetwork
    } else if public {
        Exposure::Public
    } else {
        return Err(Failure::new(
            exit::REFUSED,
            "plain-http-public",
            format!("{bind} is not an address of this computer or of a local network, and this serves plain HTTP: a page would travel in plain text over the internet. For a look on your own network use --lan. If a public address is really meant, add --public"),
        ));
    };
    Ok((bind, exposure))
}

/// What is ready to be served.
#[derive(Debug)]
pub struct Prepared {
    /// The state folder (the site).
    pub store: Store,
    pub config: Config,
    pub limits: Limits,
    /// The version that is live.
    pub version: u64,
    pub files: usize,
    /// Whether a folder was packed (not a file taken as it was).
    pub packed: bool,
}

/// Packs `source` when it is a folder, and puts it live as the site `local`.
///
/// # Errors
///
/// The failures of packing a folder (`pages::pack_local`) and of taking a file (a refusal, 2, with the sentence that says why),
/// and (74) for the disk.
pub fn prepare(home: &Home, source: &Path, bind: &str, exposure: Exposure, port: u16, now: u64, rng: &mut dyn Rng) -> Result<Prepared, Failure> {
    let state = pages::local_state(home);
    let root = Store::new(state.clone());
    let site = root.ensure_site(LOCAL_SITE)?;
    // The same page may be given again with a lower number, or a changed page with the same one: nothing here is a release.
    let limits = Limits { refuse_older: false, ..Limits::default() };
    let packed = source.is_dir();
    let file = if packed {
        let out = state.join("page.sdt");
        pages::pack_local(home, &LocalRequest { folder: source, out: &out, allow: Vec::new(), now }, rng)?;
        out
    } else {
        source.to_path_buf()
    };
    // The site that is looked at here follows no owner and no earlier page: a file that another key signed, or one of another site, is
    // served for a look as well, so neither the publisher nor the live version of the last look is kept.
    for (file, what) in [(site.publisher_file(), "the publisher of the site local"), (site.current_file(), "the live version of the site local")] {
        match std::fs::remove_file(file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(Failure::io(what, &error)),
        }
    }
    let accepted = push::accept(&site, &limits, now, &file, push::Put::Known)?;
    let (version, files) = match accepted {
        Accepted::Live { version, files } | Accepted::Staged { version, files, .. } => (version, files),
        Accepted::Same { version } => (version, site_files(&site)),
    };
    let config = Config { root: state, bind: bind.to_string(), port, poll_seconds: 3600, proxy_from: crate::proxy_protocol::Trusted::default(), https: None, exposure, network_pages: crate::config::NetworkPages::USUAL, runtime: None };
    Ok(Prepared { store: root, config, limits, version, files, packed })
}

fn site_files(site: &Store) -> usize {
    site.current().ok().flatten().and_then(|dir| crate::site::Site::load(&dir).ok()).map_or(0, |loaded| loaded.files().len())
}

/// The words printed before the listener starts: what this is, where to open it, and what to type next.
#[must_use]
pub fn banner(source: &str, prepared: &Prepared, port: u16) -> String {
    let bind = &prepared.config.bind;
    let shown = if bind.contains(':') { format!("[{bind}]") } else { bind.clone() };
    let (mut text, open) = match prepared.config.exposure {
        Exposure::ThisComputer => (format!("This serves {source} , for a look on this computer. It is not for the internet.\n"), "Open on this computer:"),
        Exposure::LocalNetwork => (format!("This serves {source} , over plain HTTP. It is for debugging, and not for the internet.\n"), "Open on this network:"),
        Exposure::Public => (format!("This serves {source} , over plain HTTP, on a PUBLIC address: everything on it travels in plain text. It is for debugging only.\n"), "Open at:"),
    };
    text.push_str(&format!("{open}  http://{shown}:{port}/\n"));
    text.push_str(&format!("{} files, version {}.\n", prepared.files, prepared.version));
    if let Some(sentence) = prepared.store.site(LOCAL_SITE).ok().and_then(|site| crate::commands::idle_sentence(&site)) {
        text.push_str(&format!("{sentence}.\n"));
    }
    text.push_str(match prepared.config.exposure {
        Exposure::ThisComputer => "Next: open that address in a browser here (to look from another device: azproxy serve --file ... --lan). Stop it with Ctrl-C.\n",
        _ => "Next: open that address in a browser on your phone. Stop it with Ctrl-C.\n",
    });
    text
}

#[cfg(test)]
#[path = "localserve_test.rs"]
mod tests;

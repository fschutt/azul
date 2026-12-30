//! `azinit door`: the door for `azlin/1` as a program of its own.
//!
//! It is the one program of a server that strangers from the internet speak to over this protocol, and it reads every byte of them. So it has as little
//! as possible: the sockets that init opened for it, a line on which it asks the store, and a line on which it asks for the proof of which server this
//! is. It has no key and no token, it can open no file and no connection, and it can start no program.
//!
//! What it does stands in `s3d/native/door.rs`. The store and the keys are at the far ends of the lines ([`Far`], [`FarKeys`]).

use std::io;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::units::ByteSize;
use tokio::signal::unix::{signal, SignalKind};

use crate::contract::started::{DoorSettings, LineName, Started};
use crate::s3d::cluster::tls::hybrid_provider;
use crate::s3d::native::door::far::{Far, FarKeys};
use crate::s3d::native::door::{self, Tls};
use crate::s3d::native::settings::{Limits, Settings};
use crate::util::line::Line;

/// How long the answers that are on their way may take when the server shuts down. init waits a little longer ([`super::children`]).
const FAREWELL: Duration = Duration::from_secs(8);

/// The program, behind its locks. It ends when init says so.
///
/// # Errors
/// init gave it something else than its lines and its sockets.
pub async fn main(started: Started<DoorSettings>) -> anyhow::Result<i32> {
    // `init` is the line to it, open for as long as this runs
    let Started {
        settings,
        locks,
        mut handed,
        init: _init,
    } = started;
    let prefix = format!("[n{} door] ", settings.node_id);
    crate::util::logging::init(&prefix, log::LevelFilter::Info, true);
    log::info!(target: "azlin::locks", "{locks}");
    // before the first client comes: from here on the word of init is heard
    let mut ends = signal(SignalKind::terminate())?;
    let mut line = |name: LineName| {
        let end = handed.lines.take(name).ok_or_else(|| {
            let why = format!("init gave no line `{}`", name.word());
            io::Error::new(io::ErrorKind::NotFound, why)
        })?;
        Line::of(end)
    };
    let keys = FarKeys::new(line(LineName::Proofs)?)?;
    let store = Far::new(line(LineName::Connections)?)?;
    let settings = Settings {
        sockets: handed.native,
        limits: Limits::for_memory(ByteSize::new(settings.memory)),
    };
    let tls = Tls {
        provider: Arc::new(hybrid_provider()),
        exporter: azlin_mesh::proof::CLIENT_EXPORTER,
    };
    let door = door::open(settings, tls, keys, store)?;
    ends.recv().await;
    door.close(FAREWELL).await;
    Ok(0)
}

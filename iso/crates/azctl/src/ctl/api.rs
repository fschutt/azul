//! Typed calls: azctl's commands as functions that answer the CLI's own structs, for a program
//! that links azctl (the AzCtl GUI) instead of reading the JSON the CLI prints. Each call is a
//! run of its own, like [`crate::run`]: the [`Io`] it is handed (its writers for what the
//! command says on its way, its variables, its cancel flag), a runtime of its own, the same
//! configuration and environment rules. The structs are the CLI's `--json` documents without
//! their envelope (iso/docs/AZCTL-JSON.md), so a document the CLI printed reads into them too.

use serde::{Deserialize, Serialize};

pub use super::alerts::{SilenceRow, SilencesDoc};
pub use super::image::{ImageRow, ImagesDoc, PreparedImage};
pub use super::ops::{BlockStatus, LiveStatus, NodeRow, OpenPage, StatusDoc};

use crate::ctx::{self, Halt, Io};

/// The kind of a call's failure when its cancel flag stopped it (no error kind of the contract:
/// a cancelled CLI run prints no document at all).
pub const CANCELLED_KIND: &str = "cancelled";

/// Why a typed call has no answer: the fields of the error document the CLI would print
/// (`kind` from the contract's error kinds, or [`CANCELLED_KIND`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failure {
    pub kind: String,
    pub message: String,
    /// What a run that stopped halfway had changed.
    pub completed: Vec<String>,
    /// What finishes it.
    pub next: Option<String>,
}

impl Failure {
    fn of(e: &anyhow::Error) -> Failure {
        let body = super::out::error_body(e).error;
        Failure {
            kind: body.kind.to_string(),
            message: body.message,
            completed: body.completed,
            next: body.next,
        }
    }
}

/// `f` as one run with `io`: what [`crate::run`] does before a ctl command (the HTTP client, the
/// dev port base, the configuration), then `f` with the configuration and the environment it
/// works on (`env`, else the configured default).
fn call<T, F>(io: Io, env: Option<&str>, f: impl FnOnce(super::config::CtlConfig, String) -> F) -> Result<T, Failure>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let (_run, _entered) = ctx::begin(io);
    azinit::util::install_crypto_provider();
    let env = env.map(str::to_string);
    let answer = ctx::block_on_value(async move {
        super::http::init()?;
        super::dev::check_port_base()?;
        let cfg = super::config::CtlConfig::load()?;
        let env = super::env_of(&cfg, &env);
        f(cfg, env).await
    });
    answer.map_err(|h| match h {
        Halt::Cancelled => Failure {
            kind: CANCELLED_KIND.to_string(),
            message: "cancelled".to_string(),
            ..Failure::default()
        },
        Halt::Failed(e) => Failure::of(&e),
    })
}

/// `status` (every block), or `status <block>` with the nodes' own live figures.
pub fn status(io: Io, env: Option<&str>, block: Option<&str>) -> Result<StatusDoc, Failure> {
    let block = block.map(str::to_string);
    call(io, env, |cfg, env| async move {
        let ops = super::ops::Ops::new(cfg, env)?;
        ops.status_report(block.as_deref()).await
    })
}

/// `image list`: every image in Turso and the one being prepared on this computer.
pub fn images(io: Io, env: Option<&str>) -> Result<ImagesDoc, Failure> {
    call(io, env, |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::image::list_doc(&ctl).await
    })
}

/// `alert silence list`: the silences in force.
pub fn silences(io: Io, env: Option<&str>) -> Result<SilencesDoc, Failure> {
    call(io, env, |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::alerts::silence_list(&ctl).await
    })
}

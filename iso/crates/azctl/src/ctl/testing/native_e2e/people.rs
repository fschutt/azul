//! Somebody who has just opened an account, for one round of a test.
//!
//! A process of its own opens it ([`opening`](super::opening)), and the test hears only its number and its first space.
//! The keys lie in the folders of the two computers. The writer works on one of them, and each reader begins with a copy
//! of the other: a device of the same person that has read nothing yet.

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use azlin_proto::units::Secs;
use azlin_regbase::SpaceId;

use super::client::Client;
use super::devices::Lines;
use super::orders::{Line, Opens, Told};
use super::{all_done, Bench, TO_END};

/// How long the storage may take to give an account and two computers their places.
const PATIENCE: Duration = Duration::from_secs(60);

/// A person with two computers and an empty space.
pub struct Person {
    /// The number of the account in hexadecimal digits. Its things lie in the storage under this name.
    pub account: String,
    pub space: SpaceId,
    /// The folder of the first computer.
    pub writer: PathBuf,
    /// The folder of the second one, which the first one has let in.
    pub reader: PathBuf,
}

impl Person {
    /// Opens an account with nothing but the line of the storage.
    ///
    /// # Errors
    /// The storage does not take the account or the second computer.
    pub async fn arrives(bench: &Bench<'_>, name: &str) -> Result<Person, String> {
        let client = format!("{name}-opens");
        let writer = bench.files.device(&format!("{name}-first-computer"))?;
        let reader = bench.files.device(&format!("{name}-second-computer"))?;
        let orders = Opens {
            storage: bench.nodes.line().await?,
            computers: vec![writer.clone(), reader.clone()],
            patience_secs: Secs::from_duration(PATIENCE),
        };
        // the line of the storage and its map lead to the fronts of the nodes, and nothing stands there but this
        let lines = Lines::to(&bench.nodes)?;
        let process = Client::opens(bench.files.folder(), &client, orders)?;
        let mut opened = None;
        let hear = |line: &Line| {
            if let Told::AccountOpen { account, space } = &line.told {
                opened = Some((account.clone(), space.clone()));
            }
            Ok(())
        };
        let limit = PATIENCE.saturating_add(TO_END);
        let end = bench.hears(&client, process, limit, hear).await?;
        drop(lines);
        all_done(&client, &end)?;
        let (account, space) =
            opened.ok_or_else(|| format!("{client} ended well and named no account"))?;
        Ok(Person {
            account,
            space: SpaceId::from_str(&space).map_err(|e| format!("{client}: {space}: {e}"))?,
            writer,
            reader,
        })
    }
}

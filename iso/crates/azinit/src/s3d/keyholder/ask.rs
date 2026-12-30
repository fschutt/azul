//! A server asks the other voters for their box keys, so that it can seal a copy of a key of the group to each.
//!
//! ```text
//!  who has shown no box key yet? ──► server 3 ──► "which box key do you have?" ──► does the signed map name it? ──► kept
//! ```
//!
//! The leader does this before it asks for a plan ([`Keys::plan`]). A server that is away is asked again at the next look, and until it has
//! answered once, every step that seals something to it waits.

use std::future::Future;

use azlin_proto::placement::ServerId;
use futures::future::join_all;

use super::keys::Keys;
use crate::s3d::Node;

/// Who is asked. The node asks over the links between the servers; the tests answer themselves.
pub trait Voters: Sync {
    /// The public half of the box key of `server`, as that server says it. Nobody believes it before it fits to the signed map.
    fn box_key(&self, server: ServerId) -> impl Future<Output = Result<String, String>> + Send;
}

impl Voters for Node {
    async fn box_key(&self, server: ServerId) -> Result<String, String> {
        let said = self.cluster.box_key(u64::from(server)).await;
        said.map_err(|why| why.to_string())
    }
}

/// Asks every voter whose key is not known yet, all at the same time. A line for each one that gave no key that counts.
pub async fn the_others(voters: &impl Voters, keys: &Keys) -> Vec<String> {
    let unknown = match keys.to_ask().await {
        Ok(unknown) => unknown,
        Err(why) => return vec![format!("the voters could not be read: {why}")],
    };
    let asked = unknown.into_iter().map(|server| async move {
        let why = match voters.box_key(server).await {
            Ok(key) => keys.showed(server, key).await.err()?.to_string(),
            Err(why) => why,
        };
        Some(format!("the box key of server {server}: {why}"))
    });
    join_all(asked).await.into_iter().flatten().collect()
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod tests;

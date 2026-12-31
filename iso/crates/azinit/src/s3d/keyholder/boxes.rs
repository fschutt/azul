//! What others have sealed to the box key of this server, and which of it the store gets.
//!
//! The store works with the key of its block, and it hands a renewed token of the control database on to the program that asks there. So
//! these two are opened for it. What is sealed to this server for another purpose, for example a key of the metadata group, is no such
//! thing, and no question gives it out.

use azlin_orders::Zeroizing;
use azlin_proto::keys::BoxKey;
use azlin_proto::Secret;

/// Whoever has the box key of this server: the program that keeps the keys, or somebody who asks it.
pub trait OpensBoxes: Send + Sync {
    /// The public half, to which others seal.
    fn public(&self) -> String;

    /// The key of a block.
    ///
    /// # Errors
    /// It is not sealed to this server, or it is no key.
    fn block_key(&self, sealed: &str) -> Result<BoxKey, String>;

    /// A token of the control database.
    ///
    /// # Errors
    /// It is not sealed to this server, or it is no text.
    fn token(&self, sealed: &str) -> Result<Secret<String>, String>;
}

impl OpensBoxes for BoxKey {
    fn public(&self) -> String {
        self.public_b64()
    }

    fn block_key(&self, sealed: &str) -> Result<BoxKey, String> {
        let secret = Zeroizing::new(self.unseal_b64(sealed).map_err(|why| why.to_string())?);
        BoxKey::from_secret(&secret).map_err(|why| why.to_string())
    }

    fn token(&self, sealed: &str) -> Result<Secret<String>, String> {
        let bytes = self
            .unseal_b64(sealed)
            .map_err(|e| format!("the row does not open with this node's key: {e}"))?;
        let text = String::from_utf8(bytes).map_err(|e| format!("not a token: {e}"))?;
        Ok(Secret::new(text))
    }
}

#[cfg(test)]
#[path = "boxes_test.rs"]
mod tests;

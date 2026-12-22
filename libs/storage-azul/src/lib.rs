//! The azul side of azlin-storage, for the apps.
//!
//! - [`azul_transport`]: `AzulTransport`, azul's HTTP client as a `Transport`.
//! - [`azul_iroh`]: `IrohTransport`, S3 over an iroh stream.
//! - [`azul_keyring`]: the system keyring through azul, always behind a `KeyringGate` that is closed until the person acts: `AppKeyrings` (an
//!   app's gate, its keyring for the person's actions and its keyring for timers), `azlin_keyring(gate, ..)` and `azlin_keyring_of(gate, ..)`.
//! - [`keyring_call`]: one operation of that keyring for a window's callback, on a thread of its own.
//! - [`azul_documents`]: `AzulDocuments`, the granted folders of a phone.
//!
//! They were modules of azlin-storage behind its `azul` feature. They moved here when libazul began
//! to contain the storage engine: azlin-storage must not depend on libazul any more, or cargo sees
//! a cycle. The names are the same, the crate is `azul_storage_azul`.

#[cfg(feature = "azul")]
pub mod azul_documents;
#[cfg(feature = "azul")]
pub mod azul_iroh;
#[cfg(feature = "azul")]
pub mod azul_keyring;
#[cfg(feature = "azul")]
pub mod azul_transport;
#[cfg(feature = "azul")]
pub mod keyring_call;

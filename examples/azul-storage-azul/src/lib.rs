//! The azul side of azul-storage, for the apps.
//!
//! - [`azul_transport`]: `AzulTransport`, azul's HTTP client as a `Transport`.
//! - [`azul_iroh`]: `IrohTransport`, S3 over an iroh stream.
//! - [`azul_keyring`]: `AzulKeyring`, `azlin_keyring` and `azlin_keyring_of`, the system keyring through azul.
//! - [`azul_documents`]: `AzulDocuments`, the granted folders of a phone.
//!
//! They were modules of azul-storage behind its `azul` feature. They moved here when libazul began
//! to contain the storage engine: azul-storage must not depend on libazul any more, or cargo sees
//! a cycle. The names are the same, the crate is `azul_storage_azul`.

#[cfg(feature = "azul")]
pub mod azul_documents;
#[cfg(feature = "azul")]
pub mod azul_iroh;
#[cfg(feature = "azul")]
pub mod azul_keyring;
#[cfg(feature = "azul")]
pub mod azul_transport;

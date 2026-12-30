//! The settings with which the client process starts.

use super::*;
use crate::ctl::testing::native_e2e::computer::{provider, VERSION};
use azlin_client::{Anchors, ClientSettings, NoStart, NoTls, Platform};
use azlin_proto::placement::names::RootId;

/// A start connects to nobody, so it needs no node: the client takes the settings or refuses them.
#[tokio::test]
async fn the_client_takes_the_cryptography_of_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let settings = |folder: &str, provider| ClientSettings {
        folder: dir.path().join(folder),
        anchors: Anchors {
            root: RootId::from_bytes([7; 48]),
            cluster: None,
        },
        nodes: Vec::new(),
        version: VERSION,
        platform: Platform::Server,
        limits: Limits::STANDARD,
        provider: Arc::new(provider),
        uploads: None,
    };

    let client = Client::start(settings("ours", provider())).await.unwrap();
    client.stop().await;

    // the list of the library, with key exchanges that are not hybrid
    let whole = rustls::crypto::aws_lc_rs::default_provider();
    let refused = Client::start(settings("whole", whole)).await.err();
    assert_eq!(refused, Some(NoStart::Tls(NoTls::NotHybrid)));
}

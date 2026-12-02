//! Local-network discovery via mDNS (`iroh-mdns-address-lookup` / `swarm-discovery`),
//! enabled on all targets except iOS (`cfg(az_iroh_mdns)`).
//!
//! Announces endpoints under service `irohv1` (`<base32-id>._irohv1._udp.local`) on
//! UDP 5353 (`224.0.0.251` and `ff02::fb`) with TTL and PTR records visible to
//! Bonjour (`bonjour.rs`) and Android `NsdManager`.

use std::{
    sync::{atomic::AtomicU64, Arc},
    time::Duration,
};

use iroh::Endpoint;
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use n0_future::StreamExt;

use super::{
    discovery::{announce_filter, Held, LocalDiscovery, LocalLookup},
    multicast_lock,
    nearby::Nearby,
};

/// Active mDNS query interval (vs. iroh's 700 ms default to limit background traffic;
/// announced peers are still discovered immediately).
const QUERY_INTERVAL: Duration = Duration::from_secs(5);

/// mDNS on raw multicast sockets.
pub(super) struct MdnsDiscovery;

impl LocalDiscovery for MdnsDiscovery {
    fn start(
        &self,
        endpoint: &Endpoint,
        announce: bool,
        ignored: &Arc<AtomicU64>,
        nearby: &Arc<Nearby>,
    ) -> Result<Option<Held>, String> {
        // Android Wi-Fi drops multicast without this lock (no-op elsewhere); abort early if refused.
        let held = multicast_lock::acquire()?;
        let mdns = MdnsAddressLookup::builder()
            .advertise(announce)
            .addr_filter(announce_filter())
            .discovery_cadence(QUERY_INTERVAL)
            .build(endpoint.id())
            .map_err(|e| format!("{e:#}"))?;
        let services = endpoint.address_lookup().map_err(|e| format!("{e:#}"))?;
        // Subscribe to discovery announcements; holding only the stream lets this task
        // terminate automatically when the endpoint and lookup are dropped.
        let feed = mdns.clone();
        let list = nearby.clone();
        tokio::spawn(async move {
            let mut events = feed.subscribe().await;
            drop(feed);
            while let Some(event) = events.next().await {
                match event {
                    DiscoveryEvent::Discovered { endpoint_info, .. } => list.seen(&endpoint_info),
                    DiscoveryEvent::Expired { endpoint_id } => list.gone(&endpoint_id),
                    _ => {}
                }
            }
        });
        services.add(LocalLookup::new(mdns, ignored.clone(), nearby.clone()));
        Ok(held)
    }
}

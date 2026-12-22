//! The provider types that come with an API azctl calls, each in a module of its own: its schema
//! (`TYPE`: id, label, capabilities, fields) and its [`Adapter`]. These modules, their recorded
//! answers (`iso/fixtures/<type id>*/`) and their sections of iso/docs/PROVIDERS.md are the only
//! places that name a provider (`provider_names_tests`).

mod hetzner_cloud;
mod hetzner_dns;
mod hetzner_robot;

pub mod suite;

use super::adapter::Adapter;
use super::schema::ProviderType;

/// Every type with an adapter, with it.
static ADAPTERS: [(&ProviderType, &dyn Adapter); 3] = [
    (&hetzner_robot::TYPE, &hetzner_robot::Robot),
    (&hetzner_cloud::TYPE, &hetzner_cloud::Cloud),
    (&hetzner_dns::TYPE, &hetzner_dns::Dns),
];

/// Their types, for the type list.
pub static TYPES: [&ProviderType; 3] = [
    &hetzner_robot::TYPE,
    &hetzner_cloud::TYPE,
    &hetzner_dns::TYPE,
];

/// The adapter of the type `id` (none: a type without an API).
pub fn adapter(id: &str) -> Option<&'static dyn Adapter> {
    ADAPTERS.iter().find(|(t, _)| t.id == id).map(|(_, a)| *a)
}

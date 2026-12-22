//! The fault proxy's documents (`azctl proxy`, §16.4): a port's rule as `POST /rule/<port>` takes
//! it, and `GET /status` with each port's hits. The harness reads them in every build that has
//! it; the proxy itself runs only in a dev build.

use std::collections::HashMap;

use azlin_proto::units::Millis;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default)]
    pub block: bool,
    #[serde(default)]
    pub latency_ms: Millis,
    #[serde(default)]
    pub jitter_ms: Millis,
    /// Per-chunk probability (percent, fractions taken: 0.1) of resetting the connection; a
    /// chunk is one read of up to 16 KiB, so a 1 MiB transfer takes about 64 draws.
    #[serde(default)]
    pub loss_pct: f64,
    #[serde(default)]
    pub bandwidth_bps: u64,
}

/// `GET /status`: the routes, the rules and their hits.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProxyStatus {
    pub routes: HashMap<u16, String>,
    pub rules: HashMap<u16, Rule>,
    #[serde(default)]
    pub hits: HashMap<u16, u64>,
}

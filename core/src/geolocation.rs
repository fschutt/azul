//! Plain geolocation types shared with `azul_core::dom::NodeType::GeolocationProbe`.
//!
//! Kept in `azul-core` to avoid a dependency on `azul-layout`; stateful probe tracking,
//! refcounting, and latest-fix storage live in `azul_layout::managers::geolocation::GeolocationManager`.

/// GPS or network-located position fix modeled after W3C `GeolocationPosition`.
///
/// `accuracy_m` is the 1-sigma radius in meters; `altitude_m`, `altitude_accuracy_m`, `heading_deg`, and `speed_mps` are `f32::NAN` when unavailable from hardware.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct LocationFix {
    /// Latitude in WGS-84 degrees (positive = north, negative = south).
    pub latitude_deg: f64,
    /// Longitude in WGS-84 degrees (positive = east, negative = west).
    pub longitude_deg: f64,
    /// 1-sigma horizontal accuracy radius in metres.
    pub accuracy_m: f32,
    /// Altitude above the WGS-84 ellipsoid in metres. `NaN` if not
    /// reported (the platform couldn't measure it).
    pub altitude_m: f32,
    /// 1-sigma altitude accuracy in metres. `NaN` if `altitude_m` is
    /// `NaN` or the platform doesn't report it.
    pub altitude_accuracy_m: f32,
    /// Bearing in degrees clockwise from true north, `0..360`. `NaN`
    /// if the device is stationary or the platform doesn't report it.
    pub heading_deg: f32,
    /// Ground speed in metres per second. `NaN` if not reported.
    pub speed_mps: f32,
    /// Monotonic timestamp in milliseconds since program start. Lets
    /// callers detect stale fixes without depending on wall-clock time.
    pub timestamp_ms: u64,
}

// FFI Option wrapper for `LocationFix` (mirrors `OptionPenState`) for future C ABI callbacks.
impl_option!(
    LocationFix,
    OptionLocationFix,
    [Debug, Clone, Copy, PartialEq]
);

impl LocationFix {
    #[must_use]
    pub const fn altitude(&self) -> Option<f32> {
        if self.altitude_m.is_nan() {
            None
        } else {
            Some(self.altitude_m)
        }
    }

    #[must_use]
    pub const fn altitude_accuracy(&self) -> Option<f32> {
        if self.altitude_accuracy_m.is_nan() {
            None
        } else {
            Some(self.altitude_accuracy_m)
        }
    }

    #[must_use]
    pub const fn heading(&self) -> Option<f32> {
        if self.heading_deg.is_nan() {
            None
        } else {
            Some(self.heading_deg)
        }
    }

    #[must_use]
    pub const fn speed(&self) -> Option<f32> {
        if self.speed_mps.is_nan() {
            None
        } else {
            Some(self.speed_mps)
        }
    }
}

/// Configuration the user attaches to a `NodeType::GeolocationProbe`
/// to tune the platform subscription. Maps to W3C `PositionOptions`
/// (`enableHighAccuracy` + `maximumAge` + `timeout`).
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct GeolocationProbeConfig {
    /// Requests precise GPS location when `true` (`kCLLocationAccuracyBest` on iOS, `LocationRequest.PRIORITY_HIGH_ACCURACY` on Android); leave `false` for coarse location to save battery.
    pub high_accuracy: bool,
    /// Enables background location updates (defaults to `false`; requires platform manifest entries and `Capability::GeolocationBackground`).
    pub background: bool,
    /// Reject any fix whose `accuracy_m` exceeds this radius. `0`
    /// disables the filter - every native sample is delivered.
    pub max_accuracy_m: f32,
    /// Minimum interval between delivered location updates in milliseconds (`0` disables throttling and forwards every native sample).
    pub min_interval_ms: u32,
}

impl Default for GeolocationProbeConfig {
    fn default() -> Self {
        Self {
            high_accuracy: false,
            background: false,
            max_accuracy_m: 0.0,
            min_interval_ms: 0,
        }
    }
}

/// Canonical bit pattern for hashing, total ordering, and equality of an `f32` config field.
///
/// Collapses `-0.0` and `+0.0` to the same representation and maps all `NaN` values to a single
/// canonical bit pattern so `PartialEq`, `Ord`, and `Hash` agree.
const fn canon_bits(f: f32) -> u32 {
    let bits = f.to_bits();
    if bits.trailing_zeros() >= 31 {
        0 // +0.0 and -0.0 collapse to +0.0
    } else if f.is_nan() {
        f32::NAN.to_bits() // all NaN payloads -> one canonical NaN
    } else {
        bits
    }
}

// Hand-written PartialEq / Ord / Hash compare `max_accuracy_m` via `canon_bits` so NaN equals
// itself and -0.0 == +0.0, preserving the Eq/Hash/Ord contracts required by `NodeType`.
impl PartialEq for GeolocationProbeConfig {
    fn eq(&self, other: &Self) -> bool {
        self.high_accuracy == other.high_accuracy
            && self.background == other.background
            && canon_bits(self.max_accuracy_m) == canon_bits(other.max_accuracy_m)
            && self.min_interval_ms == other.min_interval_ms
    }
}

impl Eq for GeolocationProbeConfig {}

impl PartialOrd for GeolocationProbeConfig {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for GeolocationProbeConfig {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        // f32 comparison via to_bits — gives a total order even with
        // NaNs and matches NodeType::Eq + Hash requirements.
        (
            self.high_accuracy,
            self.background,
            canon_bits(self.max_accuracy_m),
            self.min_interval_ms,
        )
            .cmp(&(
                other.high_accuracy,
                other.background,
                canon_bits(other.max_accuracy_m),
                other.min_interval_ms,
            ))
    }
}

impl core::hash::Hash for GeolocationProbeConfig {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.high_accuracy.hash(state);
        self.background.hash(state);
        canon_bits(self.max_accuracy_m).hash(state);
        self.min_interval_ms.hash(state);
    }
}

#[cfg(test)]
#[path = "geolocation_test.rs"]
mod geolocation_test;

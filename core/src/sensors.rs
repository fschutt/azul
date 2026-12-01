//! POD types for the motion-sensor surface
//! (SUPER_PLAN_2 §1 feature 5 + research/03 §"Feature 5").
//!
//! The three raw sensors apps want — accelerometer, gyroscope,
//! magnetometer — each delivered as an `(x, y, z)` triple in the sensor's
//! natural unit. Defined here in `azul-core` so the manager + accessors
//! cross the FFI without `azul-layout` being a dependency. The stateful
//! side lives in `azul_layout::managers::sensors::SensorManager`.
//!
//! Coordinate frame (research/03 §coordinate-frame): right-handed,
//! +X right, +Y up, +Z out of the screen toward the user, in the device's
//! default-portrait frame (iOS keeps the device frame regardless of UI
//! orientation; Android auto-rotates only fused sensors). v1 reports the
//! raw device frame.

#[cfg(not(feature = "std"))]
use crate::float_math::FloatMath as _;

/// Which motion sensor a `SensorReading` came from.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SensorKind {
    /// Linear acceleration including gravity, in **m/s **
    /// (iOS `CMAccelerometerData` x9.80665, Android `TYPE_ACCELEROMETER`).
    Accelerometer,
    /// Angular velocity, in **rad/s** (iOS `CMGyroData`, Android
    /// `TYPE_GYROSCOPE`).
    Gyroscope,
    /// Geomagnetic field, in ** T** (iOS `magneticField`, Android
    /// `TYPE_MAGNETIC_FIELD`).
    Magnetometer,
    // APPENDED at the end for ABI stability. The three above are the hard
    // ones — they need real per-OS backends and have them. Most of what
    // follows is DERIVED by the OS from those three, which is exactly why it
    // is worth exposing rather than making every app redo the fusion badly.
    /// Device orientation as a unit quaternion, x/y/z carrying the vector
    /// part (Android `TYPE_ROTATION_VECTOR`, iOS `CMAttitude.quaternion`).
    ///
    /// The OS fuses accelerometer, gyroscope and magnetometer to produce it,
    /// with drift correction an app cannot reproduce from the raw three.
    RotationVector,
    /// Gravity alone, in **m/s ** - the accelerometer with device motion
    /// removed (Android `TYPE_GRAVITY`, iOS `CMDeviceMotion.gravity`).
    Gravity,
    /// Device motion alone, in **m/s ** - the accelerometer with gravity
    /// removed (Android `TYPE_LINEAR_ACCELERATION`,
    /// iOS `CMDeviceMotion.userAcceleration`).
    ///
    /// `Gravity` and this always sum to `Accelerometer`; they are separate
    /// kinds because the split is what the OS's fusion buys you.
    LinearAcceleration,
    /// Illuminance in **lux**, in `x`. `y`/`z` unused.
    ///
    /// The signal behind "adapt to a dark room" - a UI dimming itself,
    /// a camera view raising exposure.
    AmbientLight,
    /// Proximity in **cm**, in `x`. `y`/`z` unused. The raw distance, where
    /// the platform reports one (Android, Linux iio).
    ///
    /// Many phone sensors are binary and report only their maximum range or
    /// `0.0`; the TYPED answer - `Proximity::Near`, `Proximity::Far` or a
    /// `Proximity::Distance` - is `CallbackInfo::get_proximity`, which is
    /// also the only form the boolean sensors (iOS, Windows `IsDetected`)
    /// can fill (8e-i-a-i, 8e-i-a-ii).
    Proximity,
    /// Atmospheric pressure in **hPa**, in `x`. `y`/`z` unused. Used for
    /// relative altitude, which GPS gives poorly.
    Barometer,
    /// Cumulative step count since boot, in `x`. `y`/`z` unused.
    ///
    /// Monotonic and not resettable - an app takes differences against its
    /// own baseline rather than expecting it to start at zero.
    StepCounter,
    /// Foldable hinge angle in **degrees**, in `x`: `0.0` fully closed,
    /// `180.0` flat. `y`/`z` unused.
    ///
    /// A LAYOUT input more than a sensor. Android exposes it as
    /// `TYPE_HINGE_ANGLE` and the web as `DevicePosture`, and it is the only
    /// way to tell a book-posture fold from a laptop-posture one - which
    /// decides whether a two-pane layout should split across the crease.
    HingeAngle,
}

impl SensorKind {
    /// How many kinds exist — the length of a slot array indexed by
    /// [`Self::slot`].
    pub const COUNT: usize = 11;

    /// Dense index for this kind, for a fixed-size slot array.
    ///
    /// An array rather than one named field per kind: the set grew from 3 to
    /// 11 and would have needed a new field, two new match arms and a new
    /// accessor each time. Indexing keeps adding a kind to one line.
    #[must_use]
    pub const fn slot(self) -> usize {
        match self {
            Self::Accelerometer => 0,
            Self::Gyroscope => 1,
            Self::Magnetometer => 2,
            Self::RotationVector => 3,
            Self::Gravity => 4,
            Self::LinearAcceleration => 5,
            Self::AmbientLight => 6,
            Self::Proximity => 7,
            Self::Barometer => 8,
            Self::StepCounter => 9,
            Self::HingeAngle => 10,
        }
    }
}

/// One `(x, y, z)` sample from a motion sensor. Units depend on
/// `SensorReading::kind` (see `SensorKind`). All POD / `Copy`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SensorReading {
    /// Which sensor produced this reading.
    pub kind: SensorKind,
    /// X axis (device frame: right), in the kind's unit.
    pub x: f32,
    /// Y axis (device frame: up), in the kind's unit.
    pub y: f32,
    /// Z axis (device frame: out of screen toward user), in the kind's unit.
    pub z: f32,
    /// Monotonic timestamp in milliseconds since program start.
    pub timestamp_ms: u64,
}

impl SensorReading {
    /// The length of the `(x, y, z)` vector: the total acceleration (about 9.81
    /// at rest for the accelerometer) or the field strength.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    #[must_use]
    pub fn magnitude(&self) -> f32 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
}

// FFI Option wrapper for `CallbackInfo::get_sensor_reading(kind) ->
// Option<SensorReading>` (mirrors `OptionLocationFix`).
impl_option!(
    SensorReading,
    OptionSensorReading,
    [Debug, Clone, Copy, PartialEq]
);

/// The length unit of a `ProximityDistance` - the sensor's NATIVE unit,
/// kept rather than converted so no precision is invented: Windows reports
/// millimetres, Android centimetres, Linux iio metres.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DistanceUnit {
    /// Proximity distance expressed in millimeters.
    Millimeters,
    /// Proximity distance expressed in centimeters.
    Centimeters,
    /// Proximity distance expressed in meters.
    Meters,
}

/// A measured distance to the nearest object, from a RANGING proximity
/// sensor (8e-i-a-i, 8e-i-a-ii).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProximityDistance {
    /// Measured proximity distance magnitude expressed in `unit`.
    pub value: f32,
    /// Unit of measurement used to interpret `value`.
    pub unit: DistanceUnit,
}

impl ProximityDistance {
    /// Returns the proximity distance converted to millimeters.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    #[must_use]
    pub fn in_millimeters(&self) -> f32 {
        match self.unit {
            DistanceUnit::Millimeters => self.value,
            DistanceUnit::Centimeters => self.value * 10.0,
            DistanceUnit::Meters => self.value * 1000.0,
        }
    }

    /// Returns the proximity distance converted to centimeters.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    #[must_use]
    pub fn in_centimeters(&self) -> f32 {
        self.in_millimeters() / 10.0
    }

    /// Returns the proximity distance converted to meters.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    #[must_use]
    pub fn in_meters(&self) -> f32 {
        self.in_millimeters() / 1000.0
    }
}

/// What the proximity sensor says: a proper model instead of a distance with
/// a made-up value for "far".
///
/// Most phone sensors are BINARY - iOS exposes only
/// `UIDevice.proximityState`, Windows only `IsDetected` unless the sensor
/// also ranges - and answer `Near` / `Far`. A ranging sensor
/// answers `Distance` in its native unit, and whether that is "near"
/// is the app's call: a distance is a measurement, not a verdict.
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, PartialEq)]
// `Distance` carries a reading and the other two are bare tags; that asymmetry
// is the point of the type (a ranging sensor reports a number, a binary sensor
// reports near/far) and boxing an f32 to even the variants out would be worse.
#[allow(variant_size_differences)]
pub enum Proximity {
    /// Something is close - a phone at the ear, a hand over the sensor.
    Near,
    /// Nothing within the sensor's range.
    Far,
    /// A measured distance (ranging sensors only).
    Distance(ProximityDistance),
}

impl Proximity {
    /// The sensor's own near/far verdict: `Some(true)` near, `Some(false)` far, `None` for a
    /// measured distance, which only the app can judge against its own threshold.
    ///
    /// # Returns
    ///
    /// `OptionBool::Some(Bool)` when available, or `OptionBool::None` if absent.
    #[must_use]
    pub const fn near_verdict(&self) -> Option<bool> {
        match self {
            Self::Near => Some(true),
            Self::Far => Some(false),
            Self::Distance(_) => None,
        }
    }
}

// FFI Option wrapper for `CallbackInfo::get_proximity() -> Option<Proximity>`.
impl_option!(Proximity, OptionProximity, [Debug, Clone, Copy, PartialEq]);

#[cfg(test)]
#[path = "sensors_test.rs"]
mod sensors_test;

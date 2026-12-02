//! Linux motion-sensor backend reading industrial I/O (IIO) devices from `/sys/bus/iio/devices/`.
//!
//! Pure sysfs file reads (no system libraries or dlopen); returns silently when no IIO sensors
//! exist. Converts IIO ABI units to `azul-core` units (`units.rs`): magnetometer Gauss -> uT,
//! pressure kPa -> hPa, proximity meters -> cm, hinge angle radians -> degrees (accel m/s^2 and
//! gyro rad/s pass through unchanged).
//!
//! Channel names follow `Documentation/ABI/testing/sysfs-bus-iio` (e.g., `in_gravity_x_raw`,
//! `in_accel_linear_x_raw`, `in_steps_input`, `in_angl_raw`). Scalar reads prefer `_input` over
//! `_raw * _scale` to avoid double-scaling already-converted values.

use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use azul_core::sensors::{SensorKind, SensorReading};
use azul_layout::managers::sensors::SensorChannel;

use super::units;

/// No persistent subscription - [`poll`] scans sysfs each frame.
pub fn start() {}

/// Scan the iio devices and push the latest accelerometer / gyroscope /
/// magnetometer reading from each device that exposes one, into the app's `channel`.
pub fn poll(channel: &SensorChannel) {
    let dir = match fs::read_dir("/sys/bus/iio/devices") {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // No iio subsystem -> no motion sensors on this host. Normal on
            // desktops; staying quiet here is correct.
            return;
        }
        Err(e) => {
            // Subsystem exists but is unreadable (e.g., EACCES); warn once per process.
            static UNREADABLE: std::sync::Once = std::sync::Once::new();
            UNREADABLE.call_once(|| {
                crate::plog_warn!(
                    "[sensors] /sys/bus/iio/devices exists but cannot be read ({}) — motion \
                     sensors will report nothing",
                    e
                );
            });
            return;
        }
    };
    let now_ms = now_ms();
    for entry in dir.flatten() {
        let dev = entry.path();
        if let Some(r) = read_axes(&dev, "in_accel", SensorKind::Accelerometer, now_ms) {
            channel.push_reading(r);
        }
        if let Some(r) = read_axes(&dev, "in_anglvel", SensorKind::Gyroscope, now_ms) {
            channel.push_reading(r);
        }
        if let Some(r) = read_axes(&dev, "in_magn", SensorKind::Magnetometer, now_ms) {
            channel.push_reading(r);
        }

        // Fused IIO channels (gravity, linear acceleration, rotation); absent files are skipped.
        if let Some(r) = read_axes(&dev, "in_gravity", SensorKind::Gravity, now_ms) {
            channel.push_reading(r);
        }
        // Linear acceleration is an accelerometer modifier (`in_accel_linear_x_raw`).
        if let Some(r) = read_axes(
            &dev,
            "in_accel_linear",
            SensorKind::LinearAcceleration,
            now_ms,
        ) {
            channel.push_reading(r);
        }
        if let Some(r) = read_quaternion(&dev, now_ms) {
            channel.push_reading(r);
        }

        // Scalar channels store their value in `x` with `y`/`z` set to zero.
        for (prefix, kind, convert) in [
            (
                "in_illuminance",
                SensorKind::AmbientLight,
                None::<fn(f32) -> f32>,
            ),
            (
                "in_pressure",
                SensorKind::Barometer,
                Some(units::kpa_to_hpa as fn(f32) -> f32),
            ),
            (
                "in_proximity",
                SensorKind::Proximity,
                Some(units::m_to_cm as fn(f32) -> f32),
            ),
            ("in_steps", SensorKind::StepCounter, None),
            (
                "in_angl",
                SensorKind::HingeAngle,
                Some(units::rad_to_deg as fn(f32) -> f32),
            ),
        ] {
            if let Some(v) = read_scalar(&dev, prefix) {
                channel.push_reading(SensorReading {
                    kind,
                    x: convert.map_or(v, |f| f(v)),
                    y: 0.0,
                    z: 0.0,
                    timestamp_ms: now_ms,
                });
                // IIO proximity reports distance in meters once scaled; forward directly without inventing a threshold.
                if kind == SensorKind::Proximity {
                    use azul_core::sensors::{DistanceUnit, Proximity, ProximityDistance};
                    channel.push_proximity(Proximity::Distance(
                        ProximityDistance {
                            value: v,
                            unit: DistanceUnit::Meters,
                        },
                    ));
                }
            }
        }
    }
}

/// Reads a scalar IIO channel, preferring `<prefix>_input` before falling back to
/// `(<prefix>_raw + offset) * scale` so already-converted `_input` values are never double-scaled
/// (`_scale` is optional for unitless counters like `in_steps_input`).
fn read_scalar(dev: &Path, prefix: &str) -> Option<f32> {
    if let Some(v) = read_f32(&dev.join(format!("{prefix}_input"))) {
        return Some(v);
    }
    let raw = read_f32(&dev.join(format!("{prefix}_raw")))?;
    let scale = read_f32(&dev.join(format!("{prefix}_scale"))).unwrap_or(1.0);
    let offset = read_f32(&dev.join(format!("{prefix}_offset"))).unwrap_or(0.0);
    // Apply `_offset` before `_scale` per the IIO ABI (critical for barometer calibration).
    Some((raw + offset) * scale)
}

/// Reads the fused orientation quaternion from `in_rot_quaternion_raw` (`x y z w` multi-value file).
///
/// Stores the vector part `(x, y, z)` in `SensorKind::RotationVector` (matching Android
/// `TYPE_ROTATION_VECTOR`; `w` is recoverable via `sqrt(1 - x^2 - y^2 - z^2)`).
fn read_quaternion(dev: &Path, now_ms: u64) -> Option<SensorReading> {
    let text = fs::read_to_string(dev.join("in_rot_quaternion_raw")).ok()?;
    let parts = units::parse_multi_value(&text);
    if parts.len() < 3 {
        return None;
    }
    let scale = read_f32(&dev.join("in_rot_quaternion_scale")).unwrap_or(1.0);
    Some(SensorReading {
        kind: SensorKind::RotationVector,
        x: parts[0] * scale,
        y: parts[1] * scale,
        z: parts[2] * scale,
        timestamp_ms: now_ms,
    })
}

/// Read a 3-axis iio channel (`<prefix>_{x,y,z}_raw` * `<prefix>_scale`), or
/// `None` if this device doesn't expose all three axes.
fn read_axes(dev: &Path, prefix: &str, kind: SensorKind, now_ms: u64) -> Option<SensorReading> {
    // Gauss -> microtesla for the magnetometer; accel/gyro are already in
    // azul-core's units after the iio scale.
    let unit = if matches!(kind, SensorKind::Magnetometer) {
        units::GAUSS_TO_UT
    } else {
        1.0
    };
    let scale = read_f32(&dev.join(format!("{prefix}_scale"))).unwrap_or(1.0) * unit;
    let x = read_f32(&dev.join(format!("{prefix}_x_raw")))? * scale;
    let y = read_f32(&dev.join(format!("{prefix}_y_raw")))? * scale;
    let z = read_f32(&dev.join(format!("{prefix}_z_raw")))? * scale;
    Some(SensorReading {
        kind,
        x,
        y,
        z,
        timestamp_ms: now_ms,
    })
}

fn read_f32(p: &Path) -> Option<f32> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

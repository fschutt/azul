//! Shared unit conversions for sensor backends (`azul_core::sensors::SensorKind`).
//!
//! Platform APIs report incompatible units (CoreMotion in g, WinRT in deg/s or mm, Linux iio in
//! kPa or meters). Kept in an unconditional module so unit-conversion tests run on every host
//! even though platform backends are `cfg`-gated.

/// Standard gravity. CoreMotion and the WinRT `Accelerometer` both report in
/// G; `SensorKind::Accelerometer` is m/s^2.
pub const G_TO_MS2: f32 = 9.806_65;

/// The WinRT `Gyrometer` reports degrees per second; `SensorKind::Gyroscope`
/// is rad/s.
pub const DEG_TO_RAD: f32 = core::f32::consts::PI / 180.0;

/// Converts kilopascals (Linux iio `in_pressure_raw`) to hectopascals for `SensorKind::Barometer`
/// (e.g., sea-level `101.325 kPa` -> `1013.25 hPa`).
pub fn kpa_to_hpa(kpa: f32) -> f32 {
    kpa * 10.0
}

/// iio reports angles in radians (`in_angl_raw` scaled);
/// `SensorKind::HingeAngle` is degrees, matching Android's `TYPE_HINGE_ANGLE`
/// and the WinRT `HingeAngleReading`.
pub fn rad_to_deg(rad: f32) -> f32 {
    rad * (180.0 / core::f32::consts::PI)
}

/// iio reports proximity in metres (`in_proximity_raw` scaled);
/// `SensorKind::Proximity` is centimetres.
pub fn m_to_cm(m: f32) -> f32 {
    m * 100.0
}

/// The WinRT `ProximitySensorReading` reports millimetres.
pub fn mm_to_cm(mm: f32) -> f32 {
    mm / 10.0
}

/// iio's magnetometer channel is in Gauss; `SensorKind::Magnetometer` is
/// microtesla. 1 G = 100 uT.
pub const GAUSS_TO_UT: f32 = 100.0;

/// Parses a whitespace-separated multi-value iio sysfs attribute (such as a rotation quaternion).
/// Returns an empty `Vec` if no token parses so absent and unparseable values behave uniformly.
pub fn parse_multi_value(s: &str) -> Vec<f32> {
    s.split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Standard sea-level pressure, the one number anyone would sanity-check
    /// a barometer against.
    #[test]
    fn sea_level_pressure_converts_to_the_familiar_1013() {
        let hpa = kpa_to_hpa(101.325);
        assert!((hpa - 1013.25).abs() < 0.01, "got {hpa}");
    }

    /// A fold's two named postures: flat and closed.
    #[test]
    fn a_flat_hinge_is_180_degrees() {
        assert!((rad_to_deg(core::f32::consts::PI) - 180.0).abs() < 0.001);
        assert!(rad_to_deg(0.0).abs() < 0.001);
        assert!((rad_to_deg(core::f32::consts::FRAC_PI_2) - 90.0).abs() < 0.001);
    }

    #[test]
    fn distances_land_in_centimetres_from_both_directions() {
        // iio: metres.
        assert!((m_to_cm(0.05) - 5.0).abs() < 1e-4);
        // WinRT: millimetres.
        assert!((mm_to_cm(50.0) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn one_g_is_standard_gravity() {
        assert!((1.0 * G_TO_MS2 - 9.806_65).abs() < 1e-4);
        // A gyro turning 360 deg/s is 2*pi rad/s.
        assert!((360.0 * DEG_TO_RAD - core::f32::consts::TAU).abs() < 1e-4);
        // The earth's field is around 50 uT, i.e. 0.5 Gauss.
        assert!((0.5 * GAUSS_TO_UT - 50.0).abs() < 1e-4);
    }

    /// Quaternion attribute: one sysfs file with four numbers.
    #[test]
    fn a_multi_value_attribute_parses_all_of_its_components() {
        let v = parse_multi_value("0 0 707106781 707106781\n");
        assert_eq!(v.len(), 4);
        assert_eq!(v[0], 0.0);

        // A single value still parses, because most attributes hold one.
        assert_eq!(parse_multi_value("1234\n"), vec![1234.0]);

        // Negative and fractional components, which a raw channel can hold
        // once a scale has been applied by the driver.
        let v = parse_multi_value("-0.5 0.5 -0.5 0.5");
        assert_eq!(v.len(), 4);
        assert_eq!(v[0], -0.5);

        // Invalid input returns an empty vec rather than zeros to distinguish missing from 0.
        assert!(parse_multi_value("").is_empty());
        assert!(parse_multi_value("n/a").is_empty());
    }
}

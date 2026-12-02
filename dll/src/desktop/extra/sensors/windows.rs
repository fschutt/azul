//! Windows motion-sensor backend using `Windows.Devices.Sensors` (WinRT).
//!
//! Polls `GetCurrentReading()` on synchronous sensors (accelerometer, gyrometer, magnetometer,
//! orientation, light, barometer, plus gravity and linear acceleration via
//! `AccelerometerReadingType`) and initializes async-only sensors (`Pedometer`, `ProximitySensor`,
//! `HingeAngleSensor`) on a background thread. Converts readings to azul-core units
//! (accelerometer `g` -> `m/s^2`, gyrometer `deg/s` -> `rad/s`, magnetometer `uT` pass-through) and
//! gracefully no-ops when hardware is absent.

use std::{
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use azul_core::sensors::{SensorKind, SensorReading};
use azul_layout::managers::sensors::SensorChannel;
use windows::Devices::Sensors::{
    Accelerometer, AccelerometerReadingType, Barometer, Gyrometer, HingeAngleSensor, LightSensor,
    Magnetometer, OrientationSensor, Pedometer, PedometerStepKind, ProximitySensor,
};

use super::units::{DEG_TO_RAD, G_TO_MS2};

/// Cached sensor handles; a slot stays `None` when the device lacks that sensor.
struct Sensors {
    accel: Option<Accelerometer>,
    gyro: Option<Gyrometer>,
    mag: Option<Magnetometer>,
    /// Shares the `Accelerometer` WinRT class with `accel`, distinguished only by
    /// `AccelerometerReadingType`.
    gravity: Option<Accelerometer>,
    linear: Option<Accelerometer>,
    orientation: Option<OrientationSensor>,
    light: Option<LightSensor>,
    barometer: Option<Barometer>,
}
// WinRT sensor objects are agile; only the layout thread touches them here.
unsafe impl Send for Sensors {}
unsafe impl Sync for Sensors {}
static SENSORS: OnceLock<Sensors> = OnceLock::new();

/// Wrapper allowing agile WinRT objects to be stored in a `OnceLock` across threads.
struct Agile<T>(T);
unsafe impl<T> Send for Agile<T> {}
unsafe impl<T> Sync for Agile<T> {}

/// Resolved asynchronously by `start_async_sensors`; empty until it answers,
/// and forever on a machine without the sensor.
static PEDOMETER: OnceLock<Agile<Pedometer>> = OnceLock::new();
/// Held only to keep the `ReadingChanged` subscription alive.
static HINGE: OnceLock<Agile<HingeAngleSensor>> = OnceLock::new();
/// Proximity sensor resolved via `DeviceInformation` selector enumeration and `FromId`.
static PROXIMITY: OnceLock<Agile<ProximitySensor>> = OnceLock::new();

/// Non-destructive probe for IMU hardware presence (`GetDefault()` or active `SENSORS`).
pub fn has_motion_hardware() -> bool {
    if let Some(s) = SENSORS.get() {
        return s.accel.is_some() || s.gyro.is_some() || s.mag.is_some();
    }
    // GetDefault() errs when no sensor is present (same contract start()
    // relies on with `.ok()`).
    Accelerometer::GetDefault().is_ok()
        || Gyrometer::GetDefault().is_ok()
        || Magnetometer::GetDefault().is_ok()
}

pub fn start(channel: &std::sync::Arc<SensorChannel>) {
    let s = Sensors {
        accel: Accelerometer::GetDefault().ok(),
        gyro: Gyrometer::GetDefault().ok(),
        mag: Magnetometer::GetDefault().ok(),
        gravity: Accelerometer::GetDefaultWithAccelerometerReadingType(
            AccelerometerReadingType::Gravity,
        )
        .ok(),
        linear: Accelerometer::GetDefaultWithAccelerometerReadingType(
            AccelerometerReadingType::Linear,
        )
        .ok(),
        orientation: OrientationSensor::GetDefault().ok(),
        light: LightSensor::GetDefault().ok(),
        barometer: Barometer::GetDefault().ok(),
    };
    // Polling requires setting a report interval (device minimum) to start sensor updates.
    if let Some(a) = &s.accel {
        if let Ok(m) = a.MinimumReportInterval() {
            let _ = a.SetReportInterval(m);
        }
    }
    if let Some(g) = &s.gyro {
        if let Ok(m) = g.MinimumReportInterval() {
            let _ = g.SetReportInterval(m);
        }
    }
    if let Some(mg) = &s.mag {
        if let Ok(m) = mg.MinimumReportInterval() {
            let _ = mg.SetReportInterval(m);
        }
    }
    for a in [s.gravity.as_ref(), s.linear.as_ref()]
        .into_iter()
        .flatten()
    {
        if let Ok(m) = a.MinimumReportInterval() {
            let _ = a.SetReportInterval(m);
        }
    }
    if let Some(o) = &s.orientation {
        if let Ok(m) = o.MinimumReportInterval() {
            let _ = o.SetReportInterval(m);
        }
    }
    if let Some(l) = &s.light {
        if let Ok(m) = l.MinimumReportInterval() {
            let _ = l.SetReportInterval(m);
        }
    }
    if let Some(b) = &s.barometer {
        if let Ok(m) = b.MinimumReportInterval() {
            let _ = b.SetReportInterval(m);
        }
    }
    let _ = SENSORS.set(s);

    start_async_sensors(std::sync::Arc::clone(channel));
}

/// Resolves async-only sensors (`Pedometer`, `ProximitySensor`, `HingeAngleSensor`) on a
/// background thread so `pollster::block_on` never blocks the layout pass.
fn start_async_sensors(channel: std::sync::Arc<SensorChannel>) {
    std::thread::Builder::new()
        .name("azul-sensors-winrt".into())
        .spawn(move || {
            use std::future::IntoFuture;

            use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
            unsafe {
                // Same requirement the biometric backend documents: a WinRT
                // async call needs an initialised apartment on its thread.
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }

            if let Ok(p) =
                Pedometer::GetDefaultAsync().and_then(|op| pollster::block_on(op.into_future()))
            {
                if let Ok(m) = p.MinimumReportInterval() {
                    let _ = p.SetReportInterval(m);
                }
                // `GetCurrentReadings` is synchronous once the object exists,
                // so from here the pedometer is an ordinary polled sensor.
                let _ = PEDOMETER.set(Agile(p));
            }

            // ProximitySensor lacks GetDefault(); enumerate via DeviceInformation selector and open the first device.
            if let Ok(selector) = ProximitySensor::GetDeviceSelector() {
                if let Ok(devices) =
                    windows::Devices::Enumeration::DeviceInformation::FindAllAsyncAqsFilter(
                        &selector,
                    )
                    .and_then(|op| pollster::block_on(op.into_future()))
                {
                    if devices.Size().unwrap_or(0) > 0 {
                        if let Ok(id) = devices.GetAt(0).and_then(|d| d.Id()) {
                            if let Ok(p) = ProximitySensor::FromId(&id) {
                                let _ = PROXIMITY.set(Agile(p));
                            }
                        }
                    }
                }
            }

            if let Ok(h) = HingeAngleSensor::GetDefaultAsync()
                .and_then(|op| pollster::block_on(op.into_future()))
            {
                // Event-driven via ReadingChanged (no synchronous poll); minimum threshold avoids missing folds.
                if let Ok(t) = h.MinReportThresholdInDegrees() {
                    let _ = h.SetReportThresholdInDegrees(t);
                }
                let handler = windows::Foundation::TypedEventHandler::<
                    HingeAngleSensor,
                    windows::Devices::Sensors::HingeAngleSensorReadingChangedEventArgs,
                >::new(move |_sender, args| {
                    if let Some(args) = args.as_ref() {
                        if let Ok(r) = args.Reading() {
                            if let Ok(deg) = r.AngleInDegrees() {
                                channel.push_reading(SensorReading {
                                    kind: SensorKind::HingeAngle,
                                    x: deg as f32,
                                    y: 0.0,
                                    z: 0.0,
                                    timestamp_ms: now_ms(),
                                });
                            }
                        }
                    }
                    Ok(())
                });
                let _ = h.ReadingChanged(&handler);
                // Keep the HingeAngleSensor alive in HINGE so ReadingChanged stays subscribed after this thread exits.
                let _ = HINGE.set(Agile(h));
            }
        })
        .ok();
}

pub fn poll(channel: &SensorChannel) {
    // Poll proximity independently of IMUs; DistanceInMillimeters is optional (present only on ranging sensors).
    if let Some(p) = PROXIMITY.get() {
        if let Ok(r) = p.0.GetCurrentReading() {
            use azul_core::sensors::{DistanceUnit, Proximity, ProximityDistance};
            let ranged = r.DistanceInMillimeters().ok().and_then(|d| d.Value().ok());
            let proximity = match ranged {
                Some(mm) => Proximity::Distance(ProximityDistance {
                    value: mm as f32,
                    unit: DistanceUnit::Millimeters,
                }),
                None if r.IsDetected().unwrap_or(false) => Proximity::Near,
                None => Proximity::Far,
            };
            channel.push_proximity(proximity);
        }
    }

    let Some(s) = SENSORS.get() else {
        return;
    };
    let now = now_ms();

    if let Some(a) = &s.accel {
        if let Ok(r) = a.GetCurrentReading() {
            if let (Ok(x), Ok(y), Ok(z)) = (r.AccelerationX(), r.AccelerationY(), r.AccelerationZ())
            {
                channel.push_reading(SensorReading {
                    kind: SensorKind::Accelerometer,
                    x: x as f32 * G_TO_MS2,
                    y: y as f32 * G_TO_MS2,
                    z: z as f32 * G_TO_MS2,
                    timestamp_ms: now,
                });
            }
        }
    }
    if let Some(g) = &s.gyro {
        if let Ok(r) = g.GetCurrentReading() {
            if let (Ok(x), Ok(y), Ok(z)) = (
                r.AngularVelocityX(),
                r.AngularVelocityY(),
                r.AngularVelocityZ(),
            ) {
                channel.push_reading(SensorReading {
                    kind: SensorKind::Gyroscope,
                    x: x as f32 * DEG_TO_RAD,
                    y: y as f32 * DEG_TO_RAD,
                    z: z as f32 * DEG_TO_RAD,
                    timestamp_ms: now,
                });
            }
        }
    }
    if let Some(mg) = &s.mag {
        if let Ok(r) = mg.GetCurrentReading() {
            if let (Ok(x), Ok(y), Ok(z)) =
                (r.MagneticFieldX(), r.MagneticFieldY(), r.MagneticFieldZ())
            {
                // Already microtesla.
                channel.push_reading(SensorReading {
                    kind: SensorKind::Magnetometer,
                    x,
                    y,
                    z,
                    timestamp_ms: now,
                });
            }
        }
    }

    // Fused accelerometer views share the same class and report values in g.
    for (sensor, kind) in [
        (s.gravity.as_ref(), SensorKind::Gravity),
        (s.linear.as_ref(), SensorKind::LinearAcceleration),
    ] {
        let Some(a) = sensor else { continue };
        if let Ok(r) = a.GetCurrentReading() {
            if let (Ok(x), Ok(y), Ok(z)) = (r.AccelerationX(), r.AccelerationY(), r.AccelerationZ())
            {
                channel.push_reading(SensorReading {
                    kind,
                    x: x as f32 * G_TO_MS2,
                    y: y as f32 * G_TO_MS2,
                    z: z as f32 * G_TO_MS2,
                    timestamp_ms: now,
                });
            }
        }
    }

    if let Some(o) = &s.orientation {
        if let Ok(r) = o.GetCurrentReading() {
            if let Ok(q) = r.Quaternion() {
                if let (Ok(x), Ok(y), Ok(z)) = (q.X(), q.Y(), q.Z()) {
                    // RotationVector stores the quaternion vector part (x, y, z), matching Android TYPE_ROTATION_VECTOR.
                    channel.push_reading(SensorReading {
                        kind: SensorKind::RotationVector,
                        x,
                        y,
                        z,
                        timestamp_ms: now,
                    });
                }
            }
        }
    }

    if let Some(l) = &s.light {
        if let Ok(r) = l.GetCurrentReading() {
            if let Ok(lux) = r.IlluminanceInLux() {
                channel.push_reading(SensorReading {
                    kind: SensorKind::AmbientLight,
                    x: lux,
                    y: 0.0,
                    z: 0.0,
                    timestamp_ms: now,
                });
            }
        }
    }

    if let Some(b) = &s.barometer {
        if let Ok(r) = b.GetCurrentReading() {
            if let Ok(hpa) = r.StationPressureInHectopascals() {
                // Reported directly in hectopascals (unlike iio's kilopascals).
                channel.push_reading(SensorReading {
                    kind: SensorKind::Barometer,
                    x: hpa as f32,
                    y: 0.0,
                    z: 0.0,
                    timestamp_ms: now,
                });
            }
        }
    }

    if let Some(p) = PEDOMETER.get() {
        if let Ok(readings) = p.0.GetCurrentReadings() {
            // Sum across all step kinds (walking, running, unknown); absent kinds return Err and are skipped.
            let total: i32 = [
                PedometerStepKind::Unknown,
                PedometerStepKind::Walking,
                PedometerStepKind::Running,
            ]
            .into_iter()
            .filter_map(|k| readings.Lookup(k).ok())
            .filter_map(|r| r.CumulativeSteps().ok())
            .sum();
            channel.push_reading(SensorReading {
                kind: SensorKind::StepCounter,
                x: total as f32,
                y: 0.0,
                z: 0.0,
                timestamp_ms: now,
            });
        }
    }

    // No hinge arm here on purpose: it is event-driven (see the module docs).
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

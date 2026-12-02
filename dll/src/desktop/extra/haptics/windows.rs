//! Windows pen haptics via WinRT `SimpleHapticsController` (`HapticTarget::Pen`).
//!
//! Gamepad haptics are handled exclusively by `gilrs` and must not be duplicated here.
//! `PenDevice::GetFromPointerId` requires an active `WM_POINTER*` ID, so requests use the most
//! recently tracked pen pointer ID and no-op once the pen leaves proximity. Supported waveforms
//! are checked against `SupportedFeedback` before playback because unsupported waveforms fail at runtime.

use azul_core::haptics::{HapticPattern, HapticRequest};

/// The most recent pen pointer id seen by the window procedure.
///
/// `0` is not a valid pointer id, so it doubles as "no pen".
static LAST_PEN_POINTER: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Record a pen pointer id from the `WM_POINTER*` stream.
pub fn note_pen_pointer(pointer_id: u32) {
    LAST_PEN_POINTER.store(pointer_id, core::sync::atomic::Ordering::Relaxed);
}

/// Plays a haptic feedback pattern on the most recently tracked pen, if it has an actuator.
///
/// Returns `true` if feedback was sent, `false` if no pen or actuator is available.
pub fn play_pen(request: &HapticRequest) -> bool {
    use windows::Devices::{Haptics::KnownSimpleHapticsControllerWaveforms, Input::PenDevice};

    let pointer_id = LAST_PEN_POINTER.load(core::sync::atomic::Ordering::Relaxed);
    if pointer_id == 0 {
        return false;
    }

    // Failure at any step is expected when the pen leaves proximity, lacks an actuator, or runs
    // on a Windows build without this interface; all mean no feedback rather than an error.
    let Ok(pen) = PenDevice::GetFromPointerId(pointer_id) else {
        return false;
    };
    let Ok(controller) = pen.SimpleHapticsController() else {
        return false;
    };

    // The waveform this pattern wants, by weight. A pen has no vocabulary of
    // its own beyond click/press/release, so the nineteen collapse onto three.
    let wanted = match request.pattern {
        HapticPattern::KeyPress | HapticPattern::GestureStart => {
            KnownSimpleHapticsControllerWaveforms::Press()
        }
        HapticPattern::KeyRelease | HapticPattern::GestureEnd => {
            KnownSimpleHapticsControllerWaveforms::Release()
        }
        _ => KnownSimpleHapticsControllerWaveforms::Click(),
    };
    let Ok(wanted) = wanted else {
        return false;
    };

    // Look up waveforms in `SupportedFeedback` rather than assuming support; sending an
    // unsupported waveform fails at runtime, so falling back preserves cross-device support.
    let Ok(supported) = controller.SupportedFeedback() else {
        return false;
    };
    let mut chosen = None;
    let mut first = None;
    if let Ok(count) = supported.Size() {
        for i in 0..count {
            let Ok(feedback) = supported.GetAt(i) else {
                continue;
            };
            let Ok(waveform) = feedback.Waveform() else {
                continue;
            };
            if first.is_none() {
                first = Some(feedback.clone());
            }
            if waveform == wanted {
                chosen = Some(feedback);
                break;
            }
        }
    }
    // Fall back to the pen's first supported waveform rather than dropping the request entirely,
    // matching `HapticPattern::fallback`.
    let Some(feedback) = chosen.or(first) else {
        return false;
    };

    // Intensity is honored only where the pen reports support; the plain call is not equivalent
    // to intensity 1.0 on hardware that does not.
    let intensity = f64::from(request.intensity_clamped());
    let sent = if controller.IsIntensitySupported().unwrap_or(false) {
        controller
            .SendHapticFeedbackWithIntensity(&feedback, intensity)
            .is_ok()
    } else {
        controller.SendHapticFeedback(&feedback).is_ok()
    };
    sent
}

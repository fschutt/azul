//! Which Android input devices are pointers. What a touch does to the mouse is `common::first_finger`, for every platform.

/// `InputDevice.SOURCE_CLASS_JOYSTICK`: the class bit of `SOURCE_JOYSTICK` (0x01000010), the source of a pad's
/// sticks, triggers and hat.
pub const SOURCE_CLASS_JOYSTICK: u32 = 0x0000_0010;

/// Returns whether `source` (`AInputEvent_getSource`) is a gamepad axis source, excluded from
/// touch pointer handling (handled separately by `AzulGamepad.onMotion`).
#[must_use]
pub const fn is_a_pad_stick(source: u32) -> bool {
    source & SOURCE_CLASS_JOYSTICK != 0
}

#[cfg(test)]
#[path = "touch_test.rs"]
mod tests;

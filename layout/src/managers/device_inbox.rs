//! Every window of an app gets what the devices of the computer report.
//!
//! The platform puts each report once into a channel of the app ([`AppServices`]): the state of a
//! gamepad, a reading of a sensor, a report of a HID device, a place, the answer to a permission
//! prompt. A window reads the channels at the start of each of its passes. When it took the reports
//! out for itself, an app with two windows lost them: a tool window that ran its pass first emptied
//! the channel, and the window with the game in it, the only one that listens for the gamepad, heard
//! of no button.
//!
//! So a pass first hands the new reports to every window of the app
//! ([`AppServices::hand_out_device_reports`]) and then reads the ones of its own window
//! ([`DeviceInbox::take`]).

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use std::sync::{Mutex, MutexGuard, PoisonError};

use azul_core::{
    gamepad::GamepadState,
    geolocation::LocationFix,
    hid::{HidDevice, HidReport},
    sensors::{Proximity, SensorReading},
};

use super::{
    app_services::AppServices,
    geolocation::LocationError,
    permission::{Capability, PermissionState},
};

/// How many reports of one kind wait for a window at most. A window that sleeps (it is minimised, or
/// nobody listens in it) reads the newest ones when it wakes up; the older ones are dropped. A mouse
/// with 1000 reports a second fills this in four seconds.
pub const MOST_WAITING: usize = 4096;

/// What the devices reported and one window has not read yet, each list oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceReports {
    /// The states of the gamepads.
    pub gamepads: Vec<GamepadState>,
    /// The readings of the motion sensors.
    pub readings: Vec<SensorReading>,
    /// The newest answer of the proximity sensor.
    pub proximity: Option<Proximity>,
    /// The HID devices of the computer, when the list changed.
    pub hid_devices: Option<Vec<HidDevice>>,
    /// The raw reports of the HID devices.
    pub hid_reports: Vec<HidReport>,
    /// The places the location service found.
    pub fixes: Vec<LocationFix>,
    /// The errors of the location service.
    pub location_errors: Vec<LocationError>,
    /// The answers of the user to permission prompts.
    pub permissions: Vec<(Capability, PermissionState)>,
}

/// Puts `new` behind `waiting` and drops the oldest ones above [`MOST_WAITING`].
fn append<T>(waiting: &mut Vec<T>, new: Vec<T>) {
    if waiting.is_empty() {
        *waiting = new;
    } else {
        waiting.extend(new);
    }
    let too_many = waiting.len().saturating_sub(MOST_WAITING);
    waiting.drain(..too_many);
}

impl DeviceReports {
    /// Takes what the platform put into the channels of `services`.
    fn out_of(services: &AppServices) -> Self {
        Self {
            gamepads: services.gamepad.drain(),
            readings: services.sensors.drain_readings(),
            proximity: services.sensors.take_proximity(),
            hid_devices: services.hid.take_devices(),
            hid_reports: services.hid.drain_reports(),
            fixes: services.geolocation.drain_fixes(),
            location_errors: services.geolocation.drain_errors(),
            permissions: services.permission.drain(),
        }
    }

    fn add(&mut self, new: Self) {
        let Self {
            gamepads,
            readings,
            proximity,
            hid_devices,
            hid_reports,
            fixes,
            location_errors,
            permissions,
        } = new;
        append(&mut self.gamepads, gamepads);
        append(&mut self.readings, readings);
        self.proximity = proximity.or_else(|| self.proximity.take());
        self.hid_devices = hid_devices.or_else(|| self.hid_devices.take());
        append(&mut self.hid_reports, hid_reports);
        append(&mut self.fixes, fixes);
        append(&mut self.location_errors, location_errors);
        append(&mut self.permissions, permissions);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The reports that wait for one window. The window owns it; when the window closes, the app stops
/// putting reports into it.
#[derive(Debug, Default)]
pub struct DeviceInbox(Arc<Mutex<DeviceReports>>);

impl DeviceInbox {
    /// Takes everything that waits for this window.
    #[must_use]
    pub fn take(&self) -> DeviceReports {
        core::mem::take(&mut *lock(&self.0))
    }
}

/// The inboxes of the windows of one app; a clone is another handle on the same ones.
#[derive(Debug, Clone, Default)]
pub struct DeviceInboxes(Arc<Mutex<Inboxes>>);

#[derive(Debug, Default)]
struct Inboxes {
    windows: Vec<Weak<Mutex<DeviceReports>>>,
    /// The last list of the HID devices. The platform makes it once, so a window that opens later
    /// gets it here.
    hid_devices: Option<Vec<HidDevice>>,
}

impl DeviceInboxes {
    /// An inbox for a window that opens now.
    #[must_use]
    pub fn open(&self) -> DeviceInbox {
        let mut inboxes = lock(&self.0);
        let inbox = Arc::new(Mutex::new(DeviceReports {
            hid_devices: inboxes.hid_devices.clone(),
            ..DeviceReports::default()
        }));
        inboxes.windows.push(Arc::downgrade(&inbox));
        DeviceInbox(inbox)
    }

    /// Gives each open window a copy of `reports`.
    fn hand_out(&self, reports: DeviceReports) {
        let mut inboxes = lock(&self.0);
        if reports.hid_devices.is_some() {
            inboxes.hid_devices.clone_from(&reports.hid_devices);
        }
        inboxes.windows.retain(|window| window.strong_count() > 0);
        // The last window gets the reports themselves: with one window nothing is copied.
        let mut open: Vec<_> = inboxes.windows.iter().filter_map(Weak::upgrade).collect();
        let last = open.pop();
        for window in &open {
            lock(window).add(reports.clone());
        }
        if let Some(window) = last {
            lock(&window).add(reports);
        }
    }
}

impl AppServices {
    /// Takes the reports out of the channels the platform fills and puts a copy into the inbox of
    /// every window of the app.
    pub fn hand_out_device_reports(&self) {
        self.device_inboxes.hand_out(DeviceReports::out_of(self));
    }
}

#[cfg(test)]
#[path = "device_inbox_test.rs"]
mod device_inbox_test;

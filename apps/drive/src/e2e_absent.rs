//! What the sync asks the test commands ([`crate::e2e`] of a build with `test-hooks`), in a build that has none: every drive is a drive of the
//! person, and no scenario can make a remote, a fault or a mount.

use azul::prelude::AppConfig;

use crate::sync_jobs::PassDone;

/// Only a scenario makes a pass crash.
pub(crate) const CRASHED: &str = "crashed at ";

pub(crate) const fn register(_config: &mut AppConfig) {}

pub(crate) const fn restore_of(_drive_id: &str) -> Option<azcloud_kit::sync::RestoreNotice> {
    None
}

pub(crate) const fn device_name_of(_drive_id: &str) -> Option<String> {
    None
}

pub(crate) const fn settle_of(_drive_id: &str) -> Option<std::time::Duration> {
    None
}

pub(crate) const fn clock_of(_drive_id: &str) -> Option<f64> {
    None
}

pub(crate) const fn own_devices_of(_drive_id: &str) -> Option<Vec<String>> {
    None
}

/// AzDrive watches the folder of every drive.
pub(crate) const fn watches(_drive_id: &str) -> bool {
    true
}

pub(crate) const fn pass_ended(_drive_id: &str, _result: &Result<PassDone, String>) {}

pub(crate) const fn change_ended(_drive_id: &str) {}

//! Single-threaded capability pump running at the top of each `process_window_events` pass.
//!
//! Drains native backend channels in `AppServices` into the layout managers (`gamepad`, `sensors`,
//! `geolocation`, `permission`, `biometric`, `keyring`, `eyedropper`, `notifications`) before
//! event generation so results take effect in the same pass without dedicated background threads.
//! While any source requires background polling or has in-flight async work,
//! `PlatformWindow::sync_capability_pump_timer` arms `CAPABILITY_PUMP_TIMER_ID`.

use azul_layout::window::LayoutWindow;

/// Poll cadence while a `GamepadInput` listener exists (~60 Hz; pad input is latency-sensitive).
pub const GAMEPAD_INTERVAL_MS: u64 = 16;
/// Poll cadence while a `HidReport` listener exists: a steering wheel or a flight stick is input like a pad.
pub const HID_INTERVAL_MS: u64 = GAMEPAD_INTERVAL_MS;
/// Poll cadence while a `SensorChanged` listener exists (20Hz is plenty for
/// UI-driving motion sensors).
pub const SENSOR_INTERVAL_MS: u64 = 50;
/// Drain cadence while a geolocation subscription is active. Fixes are
/// *pushed* into the channel by native callbacks on OS threads; this only
/// bounds how long a parked fix waits for an otherwise-idle loop.
pub const GEOLOCATION_INTERVAL_MS: u64 = 200;
/// How often the platforms' quiet read of the permissions in use is folded into the manager.
pub const PERMISSION_PROBE_INTERVAL_MS: u64 = 1000;
/// The same while a Subscribe waits for the user's gesture.
pub const PERMISSION_WAITING_PROBE_INTERVAL_MS: u64 = 250;
/// Drain cadence while an async prompt (biometric / keyring / permission)
/// is in flight and its result may be parked by an OS completion handler.
pub const ASYNC_RESULT_INTERVAL_MS: u64 = 100;

/// Drains capability channels into the layout managers and dispatches queued outbound requests;
/// returns `true` if any manager state changed.
///
/// Outbound request dispatch runs before result draining so synchronous stubs resolve in the same pass.
pub fn pump(lw: &mut LayoutWindow) -> bool {
    let mut changed = false;

    // Gamepad: gilrs enumeration is lazy and the poll is a queue pump — only
    // touch it while some node actually listens for GamepadInput.
    if lw.gamepad_manager.has_listeners() {
        crate::desktop::extra::gamepad::ensure_started();
        crate::desktop::extra::gamepad::poll(&lw.app_services.gamepad);
    }

    // Start sensors on demand (`SensorChanged` listeners or active `get_sensor_reading` leases) and
    // poll only while active.
    {
        let listeners = lw.sensor_manager.has_listeners();
        crate::desktop::extra::sensors::sync(&lw.app_services.sensors, listeners);
        if listeners || crate::desktop::extra::sensors::needs_pump(&lw.app_services.sensors) {
            crate::desktop::extra::sensors::poll(&lw.app_services.sensors);
        }
    }

    // Generic HID: enumerate once on first use (listeners or `get_hid_devices`/`get_hid_reports`),
    // avoiding up to ~146 ms of upfront `IOHIDDeviceOpen` cost on macOS when unused, then poll.
    {
        let listening = lw.hid_manager.has_listeners() || lw.gamepad_manager.has_listeners();
        if lw.app_services.hid.claim_enumeration_if_used(listening) {
            crate::desktop::extra::hid::enumerate(&lw.app_services.hid);
        }
        crate::desktop::extra::hid::poll(&lw.app_services.hid);
    }

    // The channels belong to the app: each of its windows gets the new reports, also the ones that do
    // not run a pass now. This window reads its own.
    lw.app_services.hand_out_device_reports();
    let reports = lw.device_inbox.take();
    for state in reports.gamepads {
        changed |= lw.gamepad_manager.set_state(state);
    }
    for reading in reports.readings {
        changed |= lw.sensor_manager.set_reading(reading);
    }
    if let Some(proximity) = reports.proximity {
        changed |= lw.sensor_manager.set_proximity(proximity);
    }
    // `None` means unchanged rather than empty; keep the previous device list.
    if let Some(devices) = reports.hid_devices {
        lw.hid_manager.set_devices(devices);
        changed = true;
    }
    // Retain only the current pass's HID reports for `get_hid_reports` and controller parsers.
    drop(lw.hid_manager.take_reports());
    for report in reports.hid_reports {
        lw.hid_manager.push_report(report);
        changed = true;
    }
    // Decode PlayStation IMU and touchpad state from this pass's raw HID reports when listened to.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    if lw.gamepad_manager.has_listeners() {
        changed |= crate::desktop::extra::gamepad::ingest_hid_reports(lw);
    }

    // Geolocation: fixes / errors are pushed by the native subscription's
    // OS-thread callbacks; folding raises the manager's pending flags
    // (GeolocationFix / GeolocationError provider events).
    for fix in reports.fixes {
        changed |= lw.geolocation_manager.set_latest_fix(fix);
    }
    for error in reports.location_errors {
        lw.geolocation_manager.set_last_error(error);
        changed = true;
    }

    // Permission: async prompt outcomes parked by OS completion handlers.
    for (capability, state) in reports.permissions {
        changed |= lw.permission_manager.set_status(capability, state);
    }
    // Quietly re-probe used capabilities (without prompting) to catch external OS settings changes;
    // poll faster while a `Subscribe` is waiting on user interaction.
    let waiting = lw.permission_manager.has_held() || lw.geolocation_manager.has_held_subscribe();
    let every_ms = if waiting {
        PERMISSION_WAITING_PROBE_INTERVAL_MS
    } else {
        PERMISSION_PROBE_INTERVAL_MS
    };
    if lw.permission_manager.probe_due(every_ms) {
        for capability in lw.permission_manager.capabilities_in_use() {
            let probed = crate::desktop::extra::permission::probe_status(capability);
            changed |= lw.permission_manager.observe(capability, probed);
        }
    }
    if lw.permission_manager.has_held() {
        let events = lw.permission_manager.take_dispatchable();
        if !events.is_empty() {
            crate::desktop::extra::permission::apply_diff_events(
                &events,
                &lw.app_services.permission,
            );
            changed = true;
        }
    }
    if lw.geolocation_manager.has_held_subscribe() {
        let events = {
            let permissions = &mut lw.permission_manager;
            lw.geolocation_manager.take_admitted_events(|| {
                permissions.admit(azul_layout::managers::permission::Capability::Geolocation)
            })
        };
        if !events.is_empty() {
            crate::desktop::extra::geolocation::apply_diff_events(&events, &lw.app_services);
            changed = true;
        }
    }

    // Which of the run's services the scripted user stands in for: a scenario that drives the
    // keyring or the gate asks, so it never reaches the user's own keychain or sensor.
    lw.app_services.biometric.user.set_driven(
        crate::desktop::extra::keyring::is_stand_in_run(),
        azul_core::run_mode::test_hooks().no_biometric,
    );

    // Biometric: cache availability probe, dispatch queued prompts, and fold completed results
    // (every result marks `changed` so repeat outcomes still deliver a `BiometricResult` event).
    lw.biometric_manager.set_availability(crate::desktop::extra::biometric::availability_for(
        &lw.app_services.biometric.user,
    ));
    let bio_requests = lw.app_services.biometric.requests.drain();
    if !bio_requests.is_empty() {
        lw.biometric_manager
            .mark_requests_dispatched(bio_requests.len() as u32);
        changed = true;
    }
    for prompt in &bio_requests {
        // the sheet can be a window of another program: the person who answers it is at this app
        lw.app_services.session.question_opens();
        crate::desktop::extra::biometric::request(
            prompt,
            &lw.app_services.biometric.results,
            &lw.app_services.biometric.user,
        );
    }
    let awaited = lw.biometric_manager.in_flight;
    for result in lw.app_services.biometric.take_answers(awaited) {
        lw.biometric_manager.set_last_result(result);
        lw.app_services.session.question_closes();
        changed = true;
    }

    // Keyring: same request → native backend → parked-result shape.
    let keyring_requests = lw.app_services.keyring.drain_requests_in();
    if !keyring_requests.is_empty() {
        lw.keyring_manager
            .mark_requests_dispatched(keyring_requests.len() as u32);
        changed = true;
    }
    for (namespace, req) in &keyring_requests {
        crate::desktop::extra::keyring::request(
            namespace,
            req,
            &lw.app_services.keyring.results,
            &lw.app_services.biometric.user,
        );
    }
    let awaited = lw.keyring_manager.in_flight;
    for result in lw.app_services.keyring.take_answers(awaited) {
        crate::plog_info!("[keyring] the window takes an answer ({awaited} in flight)");
        lw.keyring_manager.set_last_result(result);
        changed = true;
    }

    // Dispatch queued native notifications here as well as in run-loop pumps (which mobile targets
    // lack); callback event delivery stays in the run loops, which have a target window.
    crate::desktop::notifications::dispatch_queued_requests(&lw.app_services);

    // Eyedropper: drain only results matching request IDs issued by this window.
    let issued = lw.eyedropper_manager.issued().to_vec();
    if !issued.is_empty() {
        for result in lw.app_services.eyedropper.drain_results_for(&issued) {
            if lw.eyedropper_manager.fold_result(
                &lw.app_services.eyedropper,
                result.request_id,
                result.color,
            ) {
                changed = true;
            }
        }
    }

    changed
}

/// Whether a completion (a keyring, biometric or permission answer) can reach a callback in this pass.
///
/// A callback is a node of the window's DOM, so a window that has not laid out yet hears nobody. An
/// app asks in its create callback, which runs before the first layout. Android's keyring answers at
/// once: its answer came in the pass before the first layout, the event fired for nobody and was
/// cleared, and the app waited for ever. The event stays pending until a DOM exists.
#[must_use]
pub fn completions_can_be_heard(lw: &LayoutWindow) -> bool {
    !lw.layout_results.is_empty()
}

/// Returns the shortest poll interval required by active listeners or pending async capability
/// work, or `None` when idle so the timer can be disarmed.
#[must_use]
pub fn desired_interval_ms(lw: &LayoutWindow) -> Option<u64> {
    let mut interval: Option<u64> = None;
    let mut want = |ms: u64| {
        interval = Some(interval.map_or(ms, |cur| cur.min(ms)));
    };

    if lw.gamepad_manager.has_listeners() {
        want(GAMEPAD_INTERVAL_MS);
    }
    if lw.hid_manager.has_listeners() {
        want(HID_INTERVAL_MS);
    }
    // A `SensorChanged` node, or an app that keeps reading a sensor (a read wants its kind for a lease) and the
    // backend groups that run until the pump has stopped them.
    if lw.sensor_manager.has_listeners() || crate::desktop::extra::sensors::needs_pump(&lw.app_services.sensors) {
        want(SENSOR_INTERVAL_MS);
    }
    if lw.geolocation_manager.has_active_subscription() {
        want(GEOLOCATION_INTERVAL_MS);
    }
    // Keep polling while async prompts or OS permission dialogs are in flight.
    if lw.permission_manager.has_pending_async()
        || lw.biometric_manager.has_pending_async()
        || lw.keyring_manager.has_pending_async()
        // Requests queued mid-pass (not yet dispatched, so `in_flight` is still 0) must still arm
        // the timer so a `DoNothing` callback does not stall the prompt.
        || lw.app_services.biometric.has_queued_requests()
        || lw.app_services.keyring.has_queued_requests()
        // A notification posted by a DoNothing callback must not wait for
        // an unrelated event to reach the OS.
        || lw.app_services.notifications.has_queued_requests()
        || lw.eyedropper_manager.has_pending_async()
        // Resumable-API requests (file dialogs, device lists, ...) completed or still pending.
        || azul_layout::request::has_work()
        // An answer that came before the window had a DOM waits for a pass that can deliver it: that pass
        // must come even when nothing else wakes an idle app.
        || lw.keyring_manager.pending_event
        || lw.biometric_manager.pending_event
        // A copy of the app: the system has not answered it, or the app has not heard the answer.
        || lw.clipboard_manager.has_pending_copy()
    {
        want(ASYNC_RESULT_INTERVAL_MS);
    }

    interval
}

/// Builds the recurring pump marker timer; `invoke_expired_timers` drives [`pump`] via
/// `process_window_events` when it fires.
#[must_use]
pub fn make_pump_timer(interval_ms: u64) -> azul_layout::timer::Timer {
    use azul_core::{
        refany::RefAny,
        task::{Duration as AzulDuration, SystemTimeDiff},
    };
    use azul_layout::{
        callbacks::ExternalSystemCallbacks,
        timer::{Timer, TimerCallbackType},
    };

    let external = ExternalSystemCallbacks::rust_internal();
    Timer::create(
        RefAny::new(()),
        pump_timer_marker_callback as TimerCallbackType,
        external.get_system_time_fn,
    )
    .with_interval(AzulDuration::System(SystemTimeDiff {
        secs: interval_ms / 1000,
        nanos: ((interval_ms % 1000) * 1_000_000) as u32,
    }))
}

/// Read the armed interval back out of a timer (for cadence-change detection
/// in `sync_capability_pump_timer`).
#[must_use]
pub fn timer_interval_ms(timer: &azul_layout::timer::Timer) -> Option<u64> {
    use azul_core::task::{Duration as AzulDuration, OptionDuration};
    match &timer.interval {
        OptionDuration::Some(AzulDuration::System(d)) => {
            Some(d.secs * 1000 + u64::from(d.nanos / 1_000_000))
        }
        _ => None,
    }
}

/// Builds a one-shot wake-up timer that fires after `delay_ms` to trigger an event pass
/// (`LONG_PRESS_TIMER_ID`) and self-terminates.
///
/// Sets both `delay` and `interval` to `delay_ms` so `Timer::invoke` does not fire immediately
/// on creation and `Timer::tick_millis` wakes once at the deadline.
#[must_use]
pub fn make_one_shot_pass_timer(delay_ms: u64) -> azul_layout::timer::Timer {
    use azul_core::{
        refany::RefAny,
        task::{Duration as AzulDuration, SystemTimeDiff},
    };
    use azul_layout::{
        callbacks::ExternalSystemCallbacks,
        timer::{Timer, TimerCallbackType},
    };

    let span = AzulDuration::System(SystemTimeDiff {
        secs: delay_ms / 1000,
        nanos: ((delay_ms % 1000) * 1_000_000) as u32,
    });
    let external = ExternalSystemCallbacks::rust_internal();
    Timer::create(
        RefAny::new(()),
        one_shot_pass_marker_callback as TimerCallbackType,
        external.get_system_time_fn,
    )
    .with_delay(span)
    .with_interval(span)
}

extern "C" fn one_shot_pass_marker_callback(
    _data: azul_core::refany::RefAny,
    _info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    // One firing is the whole job (invoke_expired_timers runs the pass).
    azul_core::callbacks::TimerCallbackReturn::terminate_unchanged()
}

extern "C" fn pump_timer_marker_callback(
    _data: azul_core::refany::RefAny,
    _info: azul_layout::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    // Inert marker callback: timer expiration triggers `process_window_events` (and `pump()`)
    // without distorting user-visible timer state.
    azul_core::callbacks::TimerCallbackReturn::continue_unchanged()
}

#[cfg(test)]
#[path = "capability_pump_test.rs"]
mod capability_pump_test;

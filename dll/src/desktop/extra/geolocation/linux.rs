//! Linux geolocation backend using GeoClue2 over D-Bus (`zbus`).
//!
//! On `Subscribe`, a background thread connects to the system bus, creates a GeoClue2 client,
//! configures accuracy, calls `Start`, and forwards `LocationUpdated` events into `GeolocationChannel`.
//! `Release` ends the thread at once, also when the computer stands still and no further place comes: GeoClue2 is told `Stop` and
//! the connection goes, so the system asks for the place no longer. `Reconfigure` restarts it; if GeoClue2 is absent or unavailable,
//! the thread exits quietly with no fixes.

/// Subscribe / reconfigure / release GeoClue; fixes go to the app's geolocation channel.
pub fn handle_event(
    event: &azul_layout::managers::geolocation::GeolocationDiffEvent,
    services: &azul_layout::managers::app_services::AppServices,
) {
    #[cfg(target_os = "linux")]
    imp::handle_event(event, &services.geolocation, &services.permission);
    #[cfg(not(target_os = "linux"))]
    let _ = (event, services);
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::{
        mpsc::{Receiver, Sender},
        Arc, Mutex,
    };

    use azul_layout::managers::{
        geolocation::{GeolocationChannel, GeolocationDiffEvent, LocationFix},
        permission::AsyncPermissionResults,
    };

    /// What the GeoClue thread hears.
    pub(super) enum Word<T> {
        /// GeoClue has a new place.
        Place(T),
        /// The app needs the place no longer.
        LetGo,
        /// The bus or GeoClue has gone: no further place comes.
        Over,
    }

    /// Gives `take` every place until the app lets go or none can come any more.
    pub(super) fn follow<T>(words: &Receiver<Word<T>>, mut take: impl FnMut(T)) {
        while let Ok(word) = words.recv() {
            match word {
                Word::Place(place) => take(place),
                Word::LetGo | Word::Over => return,
            }
        }
    }

    /// Where the currently-running GeoClue thread (if any) hears that the app lets go.
    static ACTIVE: Mutex<Option<Sender<Word<zbus::Message>>>> = Mutex::new(None);

    pub fn handle_event(
        event: &GeolocationDiffEvent,
        channel: &Arc<GeolocationChannel>,
        permission: &AsyncPermissionResults,
    ) {
        match event {
            GeolocationDiffEvent::Subscribe { config } => {
                start(config.high_accuracy, channel, permission);
            }
            GeolocationDiffEvent::Reconfigure { config } => {
                stop();
                start(config.high_accuracy, channel, permission);
            }
            GeolocationDiffEvent::Release => stop(),
        }
    }

    fn start(
        high_accuracy: bool,
        channel: &Arc<GeolocationChannel>,
        permission: &AsyncPermissionResults,
    ) {
        let mut active = match ACTIVE.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if active.is_some() {
            return; // already subscribed
        }
        let (speak, hear) = std::sync::mpsc::channel();
        let from_the_bus = speak.clone();
        let channel = Arc::clone(channel);
        let permission = permission.clone();
        std::thread::spawn(move || {
            geoclue_loop(from_the_bus, &hear, high_accuracy, &channel, &permission);
        });
        *active = Some(speak);
    }

    fn stop() {
        if let Ok(mut active) = ACTIVE.lock() {
            if let Some(speak) = active.take() {
                let _ = speak.send(Word::LetGo); // drop: a thread that ended has let go already
            }
        }
    }

    /// Connect to GeoClue2, start a client, and push each `LocationUpdated` as a
    /// `LocationFix` until the app lets go or the bus/GeoClue is unavailable. The `Start`
    /// outcome is the permission answer, parked in `permission`.
    fn geoclue_loop(
        from_the_bus: Sender<Word<zbus::Message>>,
        words: &Receiver<Word<zbus::Message>>,
        high_accuracy: bool,
        channel: &GeolocationChannel,
        permission: &AsyncPermissionResults,
    ) {
        const SVC: &str = "org.freedesktop.GeoClue2";

        let conn = match zbus::blocking::Connection::system() {
            Ok(c) => c,
            Err(e) => {
                crate::plog_warn!(
                    "[geolocation] no D-Bus system bus ({}) — GeoClue2 unreachable, no location \
                     fixes will arrive",
                    e
                );
                return;
            }
        };
        let manager = match zbus::blocking::Proxy::new(
            &conn,
            SVC,
            "/org/freedesktop/GeoClue2/Manager",
            "org.freedesktop.GeoClue2.Manager",
        ) {
            Ok(p) => p,
            Err(e) => {
                crate::plog_warn!(
                    "[geolocation] GeoClue2 Manager proxy failed ({}) — is GeoClue2 installed? No \
                     location fixes will arrive",
                    e
                );
                return;
            }
        };
        let client_path: zbus::zvariant::OwnedObjectPath = match manager.call("GetClient", &()) {
            Ok(p) => p,
            Err(e) => {
                crate::plog_warn!(
                    "[geolocation] GeoClue2 GetClient failed ({}) — no location fixes will arrive",
                    e
                );
                return;
            }
        };
        let client = match zbus::blocking::Proxy::new(
            &conn,
            SVC,
            client_path.as_str(),
            "org.freedesktop.GeoClue2.Client",
        ) {
            Ok(p) => p,
            Err(e) => {
                crate::plog_warn!(
                    "[geolocation] GeoClue2 Client proxy failed ({}) — no location fixes will \
                     arrive",
                    e
                );
                return;
            }
        };

        // The person says yes to this app, so GeoClue has to hear the app's own name.
        let app = crate::desktop::app_identity::current();
        let _ = client.set_property("DesktopId", app.id.as_str()); // drop: `Start` refuses a client without a name
        // GClueAccuracyLevel: 6 = City, 8 = Exact.
        let _ = client.set_property(
            "RequestedAccuracyLevel",
            if high_accuracy { 8u32 } else { 6u32 },
        ); // drop: without it GeoClue gives the place as exactly as it may
           // Before `Start`: the first place may come at once, and on a computer that stands still no second one follows.
        let signals = match client.receive_signal("LocationUpdated") {
            Ok(s) => s,
            Err(e) => {
                crate::plog_warn!(
                    "[geolocation] subscribing to LocationUpdated failed ({}) — no location fixes \
                     will arrive",
                    e
                );
                return;
            }
        };
        let started: Result<(), _> = client.call("Start", &());
        // GeoClue's `Start` outcome is the agent-mediated geolocation permission result;
        // record it so `PermissionManager` leaves `NotDetermined` (or logs why it was denied).
        {
            use azul_layout::managers::permission::{
                Capability, PermissionQuality, PermissionState,
            };
            match &started {
                Ok(()) => permission.push((
                    Capability::Geolocation,
                    PermissionState::Granted(if high_accuracy {
                        PermissionQuality::Full
                    } else {
                        PermissionQuality::Reduced
                    }),
                )),
                Err(e) => {
                    // Include the zbus error text to preserve why GeoClue refused
                    // (e.g. unregistered DesktopId or agent denial).
                    crate::plog_warn!(
                        "[geolocation] GeoClue2 Start refused ({}) — reporting permission Denied, \
                         no location fixes will arrive",
                        e
                    );
                    permission.push((Capability::Geolocation, PermissionState::Denied));
                }
            }
        }
        if started.is_err() {
            return;
        }

        // Waiting for a signal has no end of its own, so it is done beside: what the app says is heard here at any time.
        std::thread::spawn(move || {
            for msg in signals {
                if from_the_bus.send(Word::Place(msg)).is_err() {
                    return;
                }
            }
            let _ = from_the_bus.send(Word::Over); // drop: nobody listens after the app let go
        });
        follow(words, |msg| {
            let (_old, new): (
                zbus::zvariant::OwnedObjectPath,
                zbus::zvariant::OwnedObjectPath,
            ) = match msg.body().deserialize() {
                Ok(v) => v,
                Err(_) => return,
            };
            let loc = match zbus::blocking::Proxy::new(
                &conn,
                SVC,
                new.as_str(),
                "org.freedesktop.GeoClue2.Location",
            ) {
                Ok(p) => p,
                Err(_) => return,
            };
            let lat: f64 = loc.get_property("Latitude").unwrap_or(f64::NAN);
            let lon: f64 = loc.get_property("Longitude").unwrap_or(f64::NAN);
            let acc: f64 = loc.get_property("Accuracy").unwrap_or(f64::NAN);
            let alt: f64 = loc.get_property("Altitude").unwrap_or(f64::NAN);
            let heading: f64 = loc.get_property("Heading").unwrap_or(-1.0);
            let speed: f64 = loc.get_property("Speed").unwrap_or(-1.0);

            channel.push_fix(LocationFix {
                latitude_deg: lat,
                longitude_deg: lon,
                accuracy_m: acc as f32,
                altitude_m: alt as f32,
                altitude_accuracy_m: f32::NAN,
                heading_deg: if heading >= 0.0 {
                    heading as f32
                } else {
                    f32::NAN
                },
                speed_mps: if speed >= 0.0 { speed as f32 } else { f32::NAN },
                timestamp_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
            });
        });
        let _: Result<(), _> = client.call("Stop", &()); // drop: GeoClue forgets the client with its connection, which goes now
        if let Err(e) = conn.close() {
            crate::plog_warn!("[geolocation] the connection to GeoClue2 did not close ({e})");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "linux_test.rs"]
mod tests;

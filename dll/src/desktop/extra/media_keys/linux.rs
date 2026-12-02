//! Linux media keys via MPRIS (`org.mpris.MediaPlayer2`) over D-Bus (`zbus`).
//!
//! Desktop environments globally grab media keys (`XF86AudioPlay`, etc.) and route them to
//! registered MPRIS players rather than focused windows. Opt-in via
//! `AppConfig::expose_system_media_controls` (off by default) so non-media apps do not appear in
//! desktop media widgets.
//!
//! Transport methods map to `VirtualKeyCode` presses, while `Seek`, `SetPosition`, `OpenUri`, and
//! `Volume` writes enqueue `MediaControlRequest` events. Properties read from
//! `CallbackInfo::set_now_playing` (falling back to a valid `Stopped` stub because `PlaybackStatus`
//! is required by MPRIS); `PropertiesChanged` omits `Position` per spec (announced via `Seeked`).

use std::sync::atomic::{AtomicU64, Ordering};

use azul_core::{
    media_session::{MediaControlKind, MediaControlRequest, MediaPlaybackState, NowPlayingInfo},
    window::VirtualKeyCode,
};
use azul_css::AzString;
use azul_layout::managers::{media_keys::MediaKeyQueues, window_activation::RaiseRequests};

/// The object path both interfaces are served at. Fixed by the MPRIS spec:
/// clients look here and nowhere else.
const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";

/// What the app last published, or `None` if it never has.
static SESSION: std::sync::Mutex<Option<NowPlayingInfo>> = std::sync::Mutex::new(None);

/// Live D-Bus connection kept alive for the process lifetime so the claimed bus name stays
/// registered and `publish` can emit signals.
static CONN: std::sync::OnceLock<zbus::blocking::Connection> = std::sync::OnceLock::new();

/// Target window ID for MPRIS `Raise` requests (MPRIS is per-process, so this tracks the
/// registering window).
static RAISE_TARGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Incremented only on track changes (not pause/seek) so desktop progress bars do not reset.
static TRACK_SERIAL: AtomicU64 = AtomicU64::new(0);

/// A copy of what the app published, for a property getter to answer with.
fn session() -> Option<NowPlayingInfo> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Builds the MPRIS `Metadata` map from the published session (empty when no track is active).
fn metadata_map() -> std::collections::HashMap<String, zbus::zvariant::OwnedValue> {
    use zbus::zvariant::{ObjectPath, OwnedValue, Value};

    let mut map = std::collections::HashMap::new();
    let Some(info) = session() else {
        return map;
    };
    let has_track = !info.title.as_str().is_empty()
        || !info.artist.as_str().is_empty()
        || !info.album.as_str().is_empty()
        || info.duration_ms != 0;
    if !has_track {
        return map;
    }

    let mut put = |key: &str, value: Value<'_>| {
        if let Ok(v) = OwnedValue::try_from(value) {
            map.insert(key.to_string(), v);
        }
    };

    // `mpris:trackid` is required when non-empty and must have D-Bus signature `o` (ObjectPath);
    // keyed by `TRACK_SERIAL` so consecutive identical tracks get distinct IDs.
    let serial = TRACK_SERIAL.load(Ordering::Relaxed);
    if let Ok(path) = ObjectPath::try_from(format!("{OBJECT_PATH}/azul/track/{serial}")) {
        put("mpris:trackid", Value::from(path));
    }
    if info.duration_ms != 0 {
        // MPRIS expects duration in microseconds (milliseconds would make progress bars 1000x short).
        put("mpris:length", Value::from(info.duration_us()));
    }
    if !info.artwork_url.as_str().is_empty() {
        put(
            "mpris:artUrl",
            Value::from(info.artwork_url.as_str().to_string()),
        );
    }
    if !info.title.as_str().is_empty() {
        put("xesam:title", Value::from(info.title.as_str().to_string()));
    }
    if !info.artist.as_str().is_empty() {
        // MPRIS specifies `xesam:artist` as an array of strings (`as`).
        put(
            "xesam:artist",
            Value::from(vec![info.artist.as_str().to_string()]),
        );
    }
    if !info.album.as_str().is_empty() {
        put("xesam:album", Value::from(info.album.as_str().to_string()));
    }
    map
}

/// MPRIS `Player` interface; transport controls dispatch media keys while `Seek`, `SetPosition`,
/// `OpenUri`, and `Volume` writes enqueue `MediaControl` events in `queues`.
struct MprisPlayer {
    queues: MediaKeyQueues,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn play(&self) {
        self.queues.push_media_key(VirtualKeyCode::PlayPause);
    }

    fn pause(&self) {
        self.queues.push_media_key(VirtualKeyCode::PlayPause);
    }

    /// The one the media KEY actually sends: a keyboard's play button is a
    /// toggle, and desktops map it here rather than to `Play` or `Pause`.
    #[zbus(name = "PlayPause")]
    fn play_pause(&self) {
        self.queues.push_media_key(VirtualKeyCode::PlayPause);
    }

    fn stop(&self) {
        self.queues.push_media_key(VirtualKeyCode::MediaStop);
    }

    fn next(&self) {
        self.queues.push_media_key(VirtualKeyCode::NextTrack);
    }

    fn previous(&self) {
        self.queues.push_media_key(VirtualKeyCode::PrevTrack);
    }

    // Position/URI commands carry payloads and route through `MediaControl` (`get_media_control_request`).

    /// `Seek(x)`: move by `offset` microseconds relative to the current
    /// position; negative is backwards. MPRIS: the app clamps.
    fn seek(&self, offset: i64) {
        self.queues.push_media_control(MediaControlRequest {
            kind: MediaControlKind::SeekRelative,
            position_us: offset,
            uri: AzString::from_const_str(""),
            track_id: AzString::from_const_str(""),
            volume: 0.0,
        });
    }

    /// `SetPosition(o, x)`: jump to `position` microseconds on `track_id`.
    /// The track id is passed through so the app can drop a request made
    /// against a track that has since ended, exactly as the spec says.
    #[zbus(name = "SetPosition")]
    fn set_position(&self, track_id: zbus::zvariant::ObjectPath<'_>, position: i64) {
        self.queues.push_media_control(MediaControlRequest {
            kind: MediaControlKind::SeekAbsolute,
            position_us: position,
            uri: AzString::from_const_str(""),
            track_id: track_id.as_str().into(),
            volume: 0.0,
        });
    }

    /// `OpenUri(s)`: open and play `uri`.
    #[zbus(name = "OpenUri")]
    fn open_uri(&self, uri: String) {
        self.queues.push_media_control(MediaControlRequest {
            kind: MediaControlKind::OpenUri,
            position_us: 0,
            uri: uri.into(),
            track_id: AzString::from_const_str(""),
            volume: 0.0,
        });
    }

    /// Returns `"Playing"`, `"Paused"`, or `"Stopped"` (required by MPRIS even before metadata is
    /// published; case-sensitive wire strings).
    #[zbus(property)]
    fn playback_status(&self) -> String {
        match session().map(|s| s.state) {
            Some(MediaPlaybackState::Playing) => "Playing".to_string(),
            Some(MediaPlaybackState::Paused) => "Paused".to_string(),
            _ => "Stopped".to_string(),
        }
    }

    /// The published track, or an empty map when there is none.
    #[zbus(property)]
    fn metadata(&self) -> std::collections::HashMap<String, zbus::zvariant::OwnedValue> {
        metadata_map()
    }

    /// Current track position in microseconds (queried on demand, never emitted in `PropertiesChanged`).
    #[zbus(property)]
    fn position(&self) -> i64 {
        session().map(|s| s.position_us()).unwrap_or(0)
    }

    /// Fixed `1.0` playback rate and bounds (required by MPRIS; missing bounds can be read as `0.0`).
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    /// Capability flags always report `true` so desktop media buttons remain enabled for the app.
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    /// Reports `true` because `Seek` and `SetPosition` are forwarded as `MediaControl` events.
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }

    /// Current volume (`1.0` when unset); mandatory property enabling desktop volume sliders.
    #[zbus(property)]
    fn volume(&self) -> f64 {
        match session().map(|s| s.volume) {
            Some(azul_css::OptionF32::Some(v)) => f64::from(v),
            _ => 1.0,
        }
    }

    /// Enqueues `MediaControlKind::SetVolume` (clamped >= 0.0) when the desktop slider moves.
    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        self.queues.push_media_control(MediaControlRequest {
            kind: MediaControlKind::SetVolume,
            position_us: 0,
            uri: AzString::from_const_str(""),
            track_id: AzString::from_const_str(""),
            volume: volume.max(0.0) as f32,
        });
    }
}

/// Root `org.mpris.MediaPlayer2` interface (required alongside `Player` for desktop discovery).
struct MprisRoot {
    identity: String,
    /// Where `Raise` parks its request, for the event loop to take.
    raise: RaiseRequests,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    /// Queues window activation on the event loop thread for `RAISE_TARGET`.
    fn raise(&self) {
        let target = RAISE_TARGET.load(Ordering::Relaxed);
        self.raise.request_raise(target);
    }

    /// NOT wired to a quit. A media widget's close button terminating the app
    /// would be a surprise; `CanQuit` reports false so no desktop offers it.
    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    /// Reports `true` because `Raise` is wired (compositors such as Wayland may still decline).
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> String {
        self.identity.clone()
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Claims a per-process MPRIS bus name on a dedicated thread and serves `Player` / `MediaPlayer2`
/// (idempotent; silently logs if no session D-Bus is available).
pub fn start(window_id: u64, queues: &MediaKeyQueues, raise: &RaiseRequests) {
    // Recorded before the OnceLock guard, so a second window calling this does
    // not silently leave `Raise` pointing at a window that has since closed.
    RAISE_TARGET.store(window_id, std::sync::atomic::Ordering::Relaxed);
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }

    let queues = queues.clone();
    let raise = raise.clone();
    std::thread::Builder::new()
        .name("azul-mpris".into())
        .spawn(move || {
            // The bus name must be unique per process: two instances of the
            // same app would otherwise fight over one name and the second
            // would fail to register, silently losing its media keys.
            let name = format!("org.mpris.MediaPlayer2.azul.instance{}", std::process::id());
            let identity = std::env::args()
                .next()
                .and_then(|p| {
                    std::path::Path::new(&p)
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "azul".to_string());

            let built = zbus::blocking::connection::Builder::session()
                .and_then(|b| b.name(name.as_str()))
                .and_then(|b| b.serve_at("/org/mpris/MediaPlayer2", MprisPlayer { queues }))
                .and_then(|b| {
                    b.serve_at("/org/mpris/MediaPlayer2", MprisRoot { identity, raise })
                })
                .and_then(zbus::blocking::connection::Builder::build);

            match built {
                Ok(conn) => {
                    crate::plog_info!("[media-keys] MPRIS registered as {}", name);
                    // Keep connection in `CONN` for the process lifetime so the bus name stays claimed
                    // and `publish` can emit signals.
                    let _ = CONN.set(conn);
                    // Announce any metadata published before the bus connection finished connecting.
                    announce();
                    loop {
                        std::thread::park();
                    }
                }
                Err(e) => {
                    // No session bus is normal on a headless machine.
                    crate::plog_info!("[media-keys] MPRIS unavailable: {}", e);
                }
            }
        })
        .ok();
}

/// Stores `info` and emits `PropertiesChanged` on the session bus if connected (called from the
/// event loop).
pub fn publish(info: &NowPlayingInfo) {
    {
        let mut guard = SESSION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Advance `TRACK_SERIAL` only for a new track so pause/seek updates keep the same `mpris:trackid`.
        let new_track = guard
            .as_ref()
            .map_or(true, |old| old.is_different_track(info));
        if new_track {
            TRACK_SERIAL.fetch_add(1, Ordering::Relaxed);
        }
        *guard = Some(info.clone());
    }
    announce();
}

/// Emits `org.freedesktop.DBus.Properties.PropertiesChanged` directly (avoiding async `InterfaceRef`
/// overhead from a blocking context), omitting `Position` per MPRIS spec.
fn announce() {
    let Some(conn) = CONN.get() else {
        return;
    };
    let mut changed: std::collections::HashMap<String, zbus::zvariant::OwnedValue> =
        std::collections::HashMap::new();

    let status = match session().map(|s| s.state) {
        Some(MediaPlaybackState::Playing) => "Playing",
        Some(MediaPlaybackState::Paused) => "Paused",
        _ => "Stopped",
    };
    if let Ok(v) =
        zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from(status.to_string()))
    {
        changed.insert("PlaybackStatus".to_string(), v);
    }
    // `Metadata` has signature `a{sv}`, so the map entry must wrap the dict in a `Variant`.
    if let Ok(v) = zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from(metadata_map()))
    {
        changed.insert("Metadata".to_string(), v);
    }
    // `Volume` IS announced, unlike `Position`: it changes when the user or
    // the app moves it, not continuously, and a desktop slider that is not
    // told stays where the user left it while the app plays at another level.
    if let Some(azul_css::OptionF32::Some(volume)) = session().map(|s| s.volume) {
        if let Ok(v) =
            zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from(f64::from(volume)))
        {
            changed.insert("Volume".to_string(), v);
        }
    }

    let invalidated: Vec<String> = Vec::new();
    if let Err(e) = conn.emit_signal(
        None::<&str>,
        OBJECT_PATH,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        &("org.mpris.MediaPlayer2.Player", changed, invalidated),
    ) {
        // A dead bus is not worth failing a frame over.
        crate::plog_info!("[media-session] PropertiesChanged failed: {}", e);
    }
}

/// Emits MPRIS `Seeked(x)` after an app-driven position jump so desktop scrubbers update.
pub fn announce_seeked(position_us: i64) {
    let Some(conn) = CONN.get() else {
        return;
    };
    if let Err(e) = conn.emit_signal(
        None::<&str>,
        OBJECT_PATH,
        "org.mpris.MediaPlayer2.Player",
        "Seeked",
        &(position_us,),
    ) {
        crate::plog_info!("[media-session] Seeked failed: {}", e);
    }
}

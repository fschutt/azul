//! Windows media session integration via `SystemMediaTransportControls` (SMTC).
//!
//! Uses `ISystemMediaTransportControlsInterop::GetForWindow(HWND)` (since Win32 apps lack a UWP
//! `CoreWindow`) to publish now-playing metadata, album art, and seek state to the volume flyout
//! and lock screen. Subscribes to SMTC `ButtonPressed` while keeping `WM_APPCOMMAND` enabled;
//! `MediaKeyQueues::push_media_key` deduplicates duplicate presses within the same batch.
//! Gated by `AppConfig::expose_system_media_controls`.

use azul_core::{
    media_session::{MediaControlKind, MediaControlRequest, MediaPlaybackState, NowPlayingInfo},
    window::VirtualKeyCode,
};
use azul_css::AzString;
use azul_layout::{
    fetch::{route_of, UriRoute},
    managers::media_keys::MediaKeyQueues,
};
use windows::{
    core::{Interface, HSTRING},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    },
    Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
};

/// A WinRT object parked in a static. WinRT objects are agile - callable from
/// any apartment - which is what makes this sound; the sensor backend asserts
/// the same thing for the same reason.
struct Agile<T>(T);
unsafe impl<T> Send for Agile<T> {}
unsafe impl<T> Sync for Agile<T> {}

/// The registered controls, or empty on a machine or build where the
/// registration did not take.
static CONTROLS: std::sync::OnceLock<Agile<SystemMediaTransportControls>> =
    std::sync::OnceLock::new();

/// Attaches SMTC transport controls to the top-level window `hwnd`.
///
/// Idempotent; initialization errors leave the media session disabled without failing startup.
/// `hwnd` must be the app's own top-level window (unlike `GetForegroundWindow`, which could attach
/// to an unrelated window). Event handlers forward key presses and seeks into `queues`.
pub fn start(hwnd: isize, queues: &MediaKeyQueues) {
    if hwnd == 0 {
        return;
    }
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }

    let built = (|| -> windows::core::Result<SystemMediaTransportControls> {
        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        let controls: SystemMediaTransportControls =
            unsafe { interop.GetForWindow(HWND(hwnd as *mut core::ffi::c_void))? };

        // Controls stay hidden and suppress button events until `IsEnabled` is set.
        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;

        let keys = queues.clone();
        let handler = windows::Foundation::TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(button) = args.Button() {
                    if let Some(key) = button_to_key(button) {
                        // Enqueue for the main thread rather than handling on the system callback thread.
                        keys.push_media_key(key);
                    }
                }
            }
            Ok(())
        });
        controls.ButtonPressed(&handler)?;

        // `PlaybackPositionChangeRequested` enables dragging the flyout seek bar (read-only without a handler).
        // `RequestedPlaybackPosition` uses 100-ns `TimeSpan` ticks (microseconds = ticks / 10).
        let controls_queue = queues.clone();
        let seek_handler = windows::Foundation::TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(position) = args.RequestedPlaybackPosition() {
                    controls_queue.push_media_control(MediaControlRequest {
                        kind: MediaControlKind::SeekAbsolute,
                        position_us: position.Duration / 10,
                        uri: AzString::from_const_str(""),
                        track_id: AzString::from_const_str(""),
                        volume: 0.0,
                    });
                }
            }
            Ok(())
        });
        controls.PlaybackPositionChangeRequested(&seek_handler)?;
        Ok(controls)
    })();

    match built {
        Ok(controls) => {
            crate::plog_info!("[media-keys] SMTC registered");
            let _ = CONTROLS.set(Agile(controls));
        }
        Err(e) => {
            crate::plog_info!("[media-keys] SMTC unavailable: {}", e);
        }
    }
}

/// Maps an SMTC button to the unified `VirtualKeyCode` used by other media-key inputs.
///
/// Maps both `Play` and `Pause` to `PlayPause` to match keyboard and `WM_APPCOMMAND` toggle
/// behavior, and returns `None` for unconfigured transport buttons (record, seek, channel).
fn button_to_key(button: SystemMediaTransportControlsButton) -> Option<VirtualKeyCode> {
    Some(match button {
        SystemMediaTransportControlsButton::Play | SystemMediaTransportControlsButton::Pause => {
            VirtualKeyCode::PlayPause
        }
        SystemMediaTransportControlsButton::Stop => VirtualKeyCode::MediaStop,
        SystemMediaTransportControlsButton::Next => VirtualKeyCode::NextTrack,
        SystemMediaTransportControlsButton::Previous => VirtualKeyCode::PrevTrack,
        _ => return None,
    })
}

/// Publish what the app is playing into the volume flyout and lock screen.
pub fn publish(info: &NowPlayingInfo) {
    let Some(controls) = CONTROLS.get() else {
        return;
    };
    let controls = &controls.0;

    let _ = controls.SetPlaybackStatus(match info.state {
        MediaPlaybackState::Playing => MediaPlaybackStatus::Playing,
        MediaPlaybackState::Paused => MediaPlaybackStatus::Paused,
        MediaPlaybackState::Stopped => MediaPlaybackStatus::Stopped,
    });

    let _ = (|| -> windows::core::Result<()> {
        let updater = controls.DisplayUpdater()?;
        // Must set `MediaPlaybackType::Music` before writing `MusicProperties`, or later `SetType` clears them.
        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        music.SetTitle(&HSTRING::from(info.title.as_str()))?;
        music.SetArtist(&HSTRING::from(info.artist.as_str()))?;
        music.SetAlbumTitle(&HSTRING::from(info.album.as_str()))?;

        // Windows SMTC accepts `artwork_url` as a URI (unlike macOS); skip invalid URIs without failing the metadata update. A
        // picture on another computer (`file://server/a.png`) is skipped too: Windows would sign in there.
        let shows = match route_of(info.artwork_url.as_str()) {
            UriRoute::LocalPath(path) => !path.is_empty(),
            UriRoute::Remote(_) | UriRoute::Unsupported(_) => true,
            UriRoute::OtherComputer(_) => false,
        };
        if shows {
            if let Ok(uri) =
                windows::Foundation::Uri::CreateUri(&HSTRING::from(info.artwork_url.as_str()))
            {
                if let Ok(stream) =
                    windows::Storage::Streams::RandomAccessStreamReference::CreateFromUri(&uri)
                {
                    let _ = updater.SetThumbnail(&stream); // drop: the title is shown without its picture
                }
            }
        }

        // `DisplayUpdater` buffers changes until `Update()` is called.
        updater.Update()?;
        Ok(())
    })();

    // Timeline properties are updated separately from `DisplayUpdater`.
    let _ = (|| -> windows::core::Result<()> {
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        // WinRT `TimeSpan` uses 100-ns ticks rather than milliseconds.
        timeline.SetStartTime(ticks(0))?;
        timeline.SetMinSeekTime(ticks(0))?;
        timeline.SetEndTime(ticks(info.duration_ms))?;
        timeline.SetMaxSeekTime(ticks(info.duration_ms))?;
        timeline.SetPosition(ticks(info.position_ms))?;
        controls.UpdateTimelineProperties(&timeline)?;
        Ok(())
    })();
}

/// Milliseconds as a WinRT `TimeSpan` (100ns ticks).
fn ticks(ms: u64) -> windows::Foundation::TimeSpan {
    windows::Foundation::TimeSpan {
        Duration: azul_core::media_session::ms_to_winrt_ticks(ms),
    }
}

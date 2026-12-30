//! Apple media keys and media session via `MPRemoteCommandCenter` and `MPNowPlayingInfoCenter`.
//!
//! Shared across macOS and iOS (`playbackState` is iOS 13+ / macOS 10.12+). Uses
//! `MPRemoteCommandCenter` instead of a `CGEventTap` so no Accessibility permission is required
//! and other apps are unaffected.
//!
//! - Both `MPRemoteCommandCenter` and `MPNowPlayingInfoCenter` are gated by
//!   `AppConfig::expose_system_media_controls` (macOS only routes media keys to an app marked
//!   "now playing").
//! - On iOS, receiving remote commands requires the app to activate its own `AVAudioSession`
//!   for playback; this module does not override the app's audio-session policy.
//! - Command handlers use `RcBlock` callbacks returning `MPRemoteCommandHandlerStatus`.

use azul_core::{
    media_session::{MediaPlaybackState, NowPlayingInfo},
    window::VirtualKeyCode,
};

/// Local `CGSize` / `NSSize` (`f64` width and height on 64-bit Apple targets) to avoid pulling in a graphics crate.
#[repr(C)]
#[derive(Copy, Clone, Default)]
struct CgSize {
    width: f64,
    height: f64,
}

// SAFETY: matches `struct CGSize { CGFloat width, height; }` exactly, which is
// what the encoding has to describe for objc2 to pass and return it correctly.
unsafe impl objc2::encode::Encode for CgSize {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "CGSize",
        &[
            objc2::encode::Encoding::Double,
            objc2::encode::Encoding::Double,
        ],
    );
}

/// Single-slot retained artwork image returned by the `MPMediaItemArtwork` request block.
///
/// Replaced on each publish so the image outlives `publish()` without leaking per-track images.
static CURRENT_ARTWORK_IMAGE: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
use azul_core::media_session::{MediaControlKind, MediaControlRequest};
use azul_css::AzString;
use azul_layout::managers::media_keys::MediaKeyQueues;

/// `MPRemoteCommandHandlerStatus.success`.
const HANDLER_STATUS_SUCCESS: isize = 0;
/// `MPNowPlayingPlaybackState` values (`unknown` (0) and `interrupted` (4) are system-assigned only).
const PLAYBACK_STATE_PLAYING: isize = 1;
const PLAYBACK_STATE_PAUSED: isize = 2;
const PLAYBACK_STATE_STOPPED: isize = 3;

/// Lazily `dlopen`s `MediaPlayer.framework`, returning `None` if unavailable.
fn library() -> Option<&'static libloading::Library> {
    static LIB: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        unsafe {
            libloading::Library::new("/System/Library/Frameworks/MediaPlayer.framework/MediaPlayer")
        }
        .ok()
    })
    .as_ref()
}

fn ensure_loaded() -> bool {
    library().is_some()
}

/// Looks up an exported `NSString * const` key from `MediaPlayer.framework`.
///
/// Key string values are undocumented, so symbols are resolved via `dlsym` (double-dereferenced
/// from `*mut *mut AnyObject` to `*mut AnyObject`). Missing keys omit only that metadata field.
unsafe fn info_key(symbol: &[u8]) -> Option<*mut objc2::runtime::AnyObject> {
    let lib = library()?;
    // `libloading::Symbol<*mut *mut AnyObject>` yields the address of the exported `NSString *` global.
    let sym: libloading::Symbol<'_, *mut *mut objc2::runtime::AnyObject> =
        unsafe { lib.get(symbol) }.ok()?;
    let slot: *mut *mut objc2::runtime::AnyObject = *sym;
    if slot.is_null() {
        return None;
    }
    let ptr: *mut objc2::runtime::AnyObject = unsafe { *slot };
    if ptr.is_null() {
        None
    } else {
        Some(ptr)
    }
}

/// Registers `MPRemoteCommandCenter` command handlers (no-op if `MediaPlayer.framework` is unavailable); handlers enqueue events onto `queues`.
pub fn start(queues: &MediaKeyQueues) {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    if !ensure_loaded() {
        crate::plog_info!("[media-keys] MediaPlayer.framework unavailable");
        return;
    }

    unsafe {
        use block2::RcBlock;
        use objc2::{msg_send, runtime::AnyObject};

        let Ok(center_name) = std::ffi::CString::new("MPRemoteCommandCenter") else {
            return;
        };
        let Some(center_cls) = objc2::runtime::AnyClass::get(&center_name) else {
            return;
        };
        let center: *mut AnyObject = msg_send![center_cls, sharedCommandCenter];
        if center.is_null() {
            return;
        }

        // Each command is a separate object with its own handler. Registering
        // them individually rather than one handler for all is not a choice -
        // `MPRemoteCommand` has no "which command was this" on the event.
        let mut register = |selector: &str, key: VirtualKeyCode| {
            let Ok(name) = std::ffi::CString::new(selector) else {
                return;
            };
            // Commands are properties on the shared command center, fetched by getter selector.
            let sel = objc2::runtime::Sel::register(&name);
            let command: *mut AnyObject = msg_send![center, performSelector: sel];
            if command.is_null() {
                return;
            }
            let keys = queues.clone();
            let handler = RcBlock::new(move |_event: *mut AnyObject| -> isize {
                // Enqueue onto the shared channel because media daemon callbacks do not run on the main thread.
                keys.push_media_key(key);
                HANDLER_STATUS_SUCCESS
            });
            let _: () = msg_send![command, setEnabled: true];
            let _: *mut AnyObject = msg_send![command, addTargetWithHandler: &*handler];
            // Leak one handler block per command for the process lifetime so MPRemoteCommandCenter retains a valid callback.
            core::mem::forget(handler);
        };

        // `togglePlayPause` is the one a keyboard's play button actually
        // sends; play/pause are what Control Center's separate buttons send.
        register("togglePlayPauseCommand", VirtualKeyCode::PlayPause);
        register("playCommand", VirtualKeyCode::PlayPause);
        register("pauseCommand", VirtualKeyCode::PlayPause);
        register("stopCommand", VirtualKeyCode::MediaStop);
        register("nextTrackCommand", VirtualKeyCode::NextTrack);
        register("previousTrackCommand", VirtualKeyCode::PrevTrack);

        // Enable scrubbing (`changePlaybackPositionCommand`, macOS 10.12.2+ / iOS 8+), delivering `positionTime` in seconds.
        if let Ok(name) = std::ffi::CString::new("changePlaybackPositionCommand") {
            let sel = objc2::runtime::Sel::register(&name);
            let command: *mut AnyObject = msg_send![center, performSelector: sel];
            if !command.is_null() {
                let controls = queues.clone();
                let handler = RcBlock::new(move |event: *mut AnyObject| -> isize {
                    if !event.is_null() {
                        let seconds: f64 = msg_send![event, positionTime];
                        if seconds.is_finite() {
                            controls.push_media_control(MediaControlRequest {
                                kind: MediaControlKind::SeekAbsolute,
                                position_us: (seconds.max(0.0) * 1_000_000.0) as i64,
                                uri: AzString::from_const_str(""),
                                track_id: AzString::from_const_str(""),
                                volume: 0.0,
                            });
                        }
                    }
                    HANDLER_STATUS_SUCCESS
                });
                let _: () = msg_send![command, setEnabled: true];
                let _: *mut AnyObject = msg_send![command, addTargetWithHandler: &*handler];
                core::mem::forget(handler);
            }
        }

        // Set an initial playback state so macOS considers the app eligible for media keys.
        let info_name = std::ffi::CString::new("MPNowPlayingInfoCenter").ok();
        if let Some(info_cls) = info_name.as_deref().and_then(objc2::runtime::AnyClass::get) {
            let info: *mut AnyObject = msg_send![info_cls, defaultCenter];
            if !info.is_null() {
                let _: () = msg_send![info, setPlaybackState: PLAYBACK_STATE_PLAYING];
            }
        }
        crate::plog_info!("[media-keys] MPRemoteCommandCenter registered");
    }
}

/// Publishes metadata and playback state to `MPNowPlayingInfoCenter`.
///
/// Publishing keeps the app eligible for macOS media keys (`Stopped` clears eligibility).
pub fn publish(info: &NowPlayingInfo) {
    if !ensure_loaded() {
        return;
    }

    unsafe {
        use objc2::{msg_send, runtime::AnyObject};

        let Some(info_cls) = std::ffi::CString::new("MPNowPlayingInfoCenter")
            .ok()
            .as_deref()
            .and_then(objc2::runtime::AnyClass::get)
        else {
            return;
        };
        let center: *mut AnyObject = msg_send![info_cls, defaultCenter];
        if center.is_null() {
            return;
        }

        // Replace the entire dictionary; `nowPlayingInfo` returns a copy.
        let Some(dict_cls) = std::ffi::CString::new("NSMutableDictionary")
            .ok()
            .as_deref()
            .and_then(objc2::runtime::AnyClass::get)
        else {
            return;
        };
        let dict: *mut AnyObject = msg_send![dict_cls, dictionary];
        if dict.is_null() {
            return;
        }

        let mut put = |symbol: &[u8], value: *mut AnyObject| {
            if value.is_null() {
                return;
            }
            if let Some(key) = info_key(symbol) {
                let _: () = msg_send![dict, setObject: value, forKey: key];
            }
        };

        if !info.title.as_str().is_empty() {
            put(b"MPMediaItemPropertyTitle\0", nsstring(info.title.as_str()));
        }
        if !info.artist.as_str().is_empty() {
            put(
                b"MPMediaItemPropertyArtist\0",
                nsstring(info.artist.as_str()),
            );
        }
        if !info.album.as_str().is_empty() {
            put(
                b"MPMediaItemPropertyAlbumTitle\0",
                nsstring(info.album.as_str()),
            );
        }
        if info.duration_ms != 0 {
            // Apple expects seconds as f64 (unlike MPRIS microseconds).
            put(
                b"MPMediaItemPropertyPlaybackDuration\0",
                nsnumber(info.duration_ms as f64 / 1000.0),
            );
        }
        put(
            b"MPNowPlayingInfoPropertyElapsedPlaybackTime\0",
            nsnumber(info.position_ms as f64 / 1000.0),
        );
        // Control Center extrapolates elapsed time from playback rate (1.0 playing, 0.0 paused).
        let rate = if info.state == MediaPlaybackState::Playing {
            1.0
        } else {
            0.0
        };
        put(b"MPNowPlayingInfoPropertyPlaybackRate\0", nsnumber(rate));
        if !info.artwork_url.as_str().is_empty() {
            put(
                b"MPMediaItemPropertyArtwork\0",
                artwork_for_url(info.artwork_url.as_str()),
            );
        }

        let _: () = msg_send![center, setNowPlayingInfo: dict];

        let state = match info.state {
            MediaPlaybackState::Playing => PLAYBACK_STATE_PLAYING,
            MediaPlaybackState::Paused => PLAYBACK_STATE_PAUSED,
            MediaPlaybackState::Stopped => PLAYBACK_STATE_STOPPED,
        };
        let _: () = msg_send![center, setPlaybackState: state];
    }
}

/// Fetches artwork bytes for a URI via the shared resolver.
///
/// Local paths load synchronously; remote URLs fetch asynchronously once per URL (in-flight
/// `None` entries deduplicate concurrent 60 Hz publishes) and populate subsequent publishes.
fn artwork_bytes(uri: &str) -> Option<Vec<u8>> {
    use azul_layout::fetch::{route_of, UriRoute};

    match route_of(uri) {
        UriRoute::LocalPath(_) => azul_layout::fetch::fetch_uri(uri).ok(),
        UriRoute::Remote(url) => {
            let mut cache = ARTWORK_CACHE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match cache.get(&url) {
                // `None` means a fetch is in flight or failed; either way, do
                // not start another.
                Some(entry) => entry.clone(),
                None => {
                    cache.insert(url.clone(), None);
                    drop(cache);
                    std::thread::Builder::new()
                        .name("azul-artwork".into())
                        .spawn(move || {
                            let bytes = azul_layout::fetch::fetch_uri(&url).ok();
                            let mut cache = ARTWORK_CACHE
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            cache.insert(url, bytes);
                        })
                        .ok();
                    None
                }
            }
        }
        UriRoute::OtherComputer(_) => {
            static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if WARNED.set(()).is_ok() {
                crate::plog_info!("[media-session] artwork_url on another computer is not read");
            }
            None
        }
        UriRoute::Unsupported(scheme) => {
            static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if WARNED.set(()).is_ok() {
                crate::plog_info!(
                    "[media-session] artwork_url scheme `{}` cannot be fetched",
                    scheme
                );
            }
            None
        }
    }
}

/// Fetched remote artwork, by URL. `None` = in flight, or failed.
static ARTWORK_CACHE: std::sync::Mutex<std::collections::BTreeMap<String, Option<Vec<u8>>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Builds an `MPMediaItemArtwork` from `url` via `initWithData:` (supports both local and remote bytes), or null.
unsafe fn artwork_for_url(url: &str) -> *mut objc2::runtime::AnyObject {
    let null = core::ptr::null_mut();
    let Some(bytes) = artwork_bytes(url) else {
        return null;
    };
    if bytes.is_empty() {
        return null;
    }

    let Some(data_cls) = std::ffi::CString::new("NSData")
        .ok()
        .as_deref()
        .and_then(objc2::runtime::AnyClass::get)
    else {
        return null;
    };
    // `dataWithBytes:length:` copies the buffer, so `bytes` may drop after.
    let data: *mut objc2::runtime::AnyObject = objc2::msg_send![
        data_cls,
        dataWithBytes: bytes.as_ptr().cast::<core::ffi::c_void>(),
        length: bytes.len(),
    ];
    if data.is_null() {
        return null;
    }

    #[cfg(target_os = "macos")]
    let image: *mut objc2::runtime::AnyObject = {
        let Some(cls) = std::ffi::CString::new("NSImage")
            .ok()
            .as_deref()
            .and_then(objc2::runtime::AnyClass::get)
        else {
            return null;
        };
        let alloc: *mut objc2::runtime::AnyObject = objc2::msg_send![cls, alloc];
        objc2::msg_send![alloc, initWithData: data]
    };
    #[cfg(target_os = "ios")]
    let image: *mut objc2::runtime::AnyObject = {
        let Some(cls) = std::ffi::CString::new("UIImage")
            .ok()
            .as_deref()
            .and_then(objc2::runtime::AnyClass::get)
        else {
            return null;
        };
        objc2::msg_send![cls, imageWithData: data]
    };
    if image.is_null() {
        // Bytes the platform will not decode. Not an error: the track still
        // publishes without a cover.
        return null;
    }

    // Retain the decoded image so the outliving requestHandler block can return it safely.
    let retained: *mut objc2::runtime::AnyObject = objc2::msg_send![image, retain];
    let previous = {
        let mut slot = CURRENT_ARTWORK_IMAGE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        core::mem::replace(&mut *slot, retained as usize)
    };
    if previous != 0 {
        let old = previous as *mut objc2::runtime::AnyObject;
        let _: () = objc2::msg_send![old, release];
    }

    let size: CgSize = objc2::msg_send![retained, size];

    let Some(artwork_cls) = std::ffi::CString::new("MPMediaItemArtwork")
        .ok()
        .as_deref()
        .and_then(objc2::runtime::AnyClass::get)
    else {
        return null;
    };
    // `initWithBoundsSize:requestHandler:` is required on macOS (`initWithImage:` is iOS-only/deprecated); system scales the returned image.
    let handler =
        block2::RcBlock::new(move |_size: CgSize| -> *mut objc2::runtime::AnyObject { retained });
    let alloc: *mut objc2::runtime::AnyObject = objc2::msg_send![artwork_cls, alloc];
    // `initWithBoundsSize:requestHandler:` copies the block, so `handler` may drop here.
    objc2::msg_send![
        alloc,
        initWithBoundsSize: size,
        requestHandler: block2::RcBlock::as_ptr(&handler),
    ]
}

/// Lazily `dlopen`s `AVFAudio` (or `AVFoundation`) for `AVAudioSession` on iOS and macOS 11+.
///
/// Missing frameworks or macOS-unavailable selectors degrade to [`AVF_ABSENT`].
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn avfaudio() -> Option<&'static libloading::Library> {
    static LIB: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        unsafe {
            libloading::Library::new("/System/Library/Frameworks/AVFAudio.framework/AVFAudio")
                .or_else(|_| {
                    libloading::Library::new(
                        "/System/Library/Frameworks/AVFoundation.framework/AVFoundation",
                    )
                })
        }
        .ok()
    })
    .as_ref()
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
unsafe fn avf_constant(symbol: &[u8]) -> Option<*mut objc2::runtime::AnyObject> {
    let lib = avfaudio()?;
    let sym: libloading::Symbol<'_, *mut *mut objc2::runtime::AnyObject> =
        unsafe { lib.get(symbol) }.ok()?;
    let slot: *mut *mut objc2::runtime::AnyObject = *sym;
    if slot.is_null() {
        return None;
    }
    let ptr: *mut objc2::runtime::AnyObject = unsafe { *slot };
    if ptr.is_null() {
        None
    } else {
        Some(ptr)
    }
}

/// `AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation`: on release,
/// tell the apps we interrupted that they may resume.
#[cfg(any(target_os = "ios", target_os = "macos"))]
const SET_ACTIVE_NOTIFY_OTHERS: usize = 1;
/// `AVAudioSessionInterruptionTypeBegan`; `Ended` is 0.
#[cfg(any(target_os = "ios", target_os = "macos"))]
const INTERRUPTION_BEGAN: usize = 1;
/// `AVAudioSessionInterruptionOptionShouldResume`.
#[cfg(any(target_os = "ios", target_os = "macos"))]
const INTERRUPTION_SHOULD_RESUME: usize = 1;

/// Fallback takeover result when `AVAudioSession` is unavailable: `false` on iOS (session required
/// for remote commands) and `true` on macOS (desktop mixer shares by default).
#[cfg(any(target_os = "ios", target_os = "macos"))]
const AVF_ABSENT: Option<bool> = Some(cfg!(target_os = "macos"));

/// Activates or deactivates the shared `AVAudioSession` with the playback category.
///
/// Guarded with `respondsToSelector:` because some `AVAudioSession` methods are unavailable on
/// macOS; unsupported configurations fall back to [`AVF_ABSENT`].
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub fn set_system_audio_takeover(active: bool, queues: &MediaKeyQueues) -> Option<bool> {
    use objc2::{msg_send, runtime::AnyObject};

    if avfaudio().is_none() {
        crate::plog_debug!("[media-session] AVFAudio unavailable; no session to take");
        return AVF_ABSENT;
    }
    unsafe {
        let Ok(name) = std::ffi::CString::new("AVAudioSession") else {
            return AVF_ABSENT;
        };
        let Some(cls) = objc2::runtime::AnyClass::get(&name) else {
            crate::plog_debug!("[media-session] AVAudioSession class absent; no session to take");
            return AVF_ABSENT;
        };
        let cls_responds: bool = msg_send![cls, respondsToSelector: objc2::sel!(sharedInstance)];
        if !cls_responds {
            crate::plog_debug!("[media-session] AVAudioSession has no sharedInstance here");
            return AVF_ABSENT;
        }
        let session: *mut AnyObject = msg_send![cls, sharedInstance];
        if session.is_null() {
            return AVF_ABSENT;
        }
        let responds =
            |sel: objc2::runtime::Sel| -> bool { msg_send![session, respondsToSelector: sel] };
        if active {
            if !responds(objc2::sel!(setCategory:error:))
                || !responds(objc2::sel!(setActive:error:))
            {
                crate::plog_debug!(
                    "[media-session] AVAudioSession cannot be activated on this platform"
                );
                return AVF_ABSENT;
            }
            let Some(category) = avf_constant(b"AVAudioSessionCategoryPlayback\0") else {
                crate::plog_debug!("[media-session] AVAudioSessionCategoryPlayback missing");
                return AVF_ABSENT;
            };
            // Pass explicit `*mut AnyObject` out-pointers instead of typed `NSError` because symbols are resolved dynamically.
            let mut err: *mut AnyObject = core::ptr::null_mut();
            let set: bool = msg_send![session, setCategory: category, error: &mut err];
            if !set {
                crate::plog_info!("[media-session] AVAudioSession setCategory failed");
                return Some(false);
            }
            let mut err: *mut AnyObject = core::ptr::null_mut();
            let activated: bool = msg_send![session, setActive: true, error: &mut err];
            if !activated {
                crate::plog_info!("[media-session] AVAudioSession setActive failed");
                return Some(false);
            }
            install_interruption_observer(queues);
            Some(true)
        } else {
            if !responds(objc2::sel!(setActive:withOptions:error:)) {
                crate::plog_debug!(
                    "[media-session] AVAudioSession cannot be released on this platform"
                );
                return AVF_ABSENT;
            }
            let mut err: *mut AnyObject = core::ptr::null_mut();
            let released: bool = msg_send![
                session,
                setActive: false,
                withOptions: SET_ACTIVE_NOTIFY_OTHERS,
                error: &mut err
            ];
            Some(released)
        }
    }
}

/// Registers a once-per-process `AVAudioSessionInterruptionNotification` observer forwarding [`SystemAudioChange`] events to `queues`.
#[cfg(any(target_os = "ios", target_os = "macos"))]
fn install_interruption_observer(queues: &MediaKeyQueues) {
    use azul_core::media_session::SystemAudioChange;
    use block2::RcBlock;
    use objc2::{msg_send, runtime::AnyObject};

    static INSTALLED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if INSTALLED.set(()).is_err() {
        return;
    }
    unsafe {
        let (Some(note_name), Some(type_key), Some(option_key)) = (
            avf_constant(b"AVAudioSessionInterruptionNotification\0"),
            avf_constant(b"AVAudioSessionInterruptionTypeKey\0"),
            avf_constant(b"AVAudioSessionInterruptionOptionKey\0"),
        ) else {
            crate::plog_debug!("[media-session] interruption constants missing; not observed");
            return;
        };
        let Ok(center_name) = std::ffi::CString::new("NSNotificationCenter") else {
            return;
        };
        let Some(center_cls) = objc2::runtime::AnyClass::get(&center_name) else {
            return;
        };
        let center: *mut AnyObject = msg_send![center_cls, defaultCenter];
        if center.is_null() {
            return;
        }
        // The keys are process-lifetime constants, so the raw pointers the
        // block captures never dangle.
        let type_key = type_key as usize;
        let option_key = option_key as usize;
        let queues = queues.clone();
        let handler = RcBlock::new(move |note: *mut AnyObject| {
            if note.is_null() {
                return;
            }
            let info: *mut AnyObject = msg_send![note, userInfo];
            if info.is_null() {
                return;
            }
            let type_key = type_key as *mut AnyObject;
            let option_key = option_key as *mut AnyObject;
            let ty: *mut AnyObject = msg_send![info, objectForKey: type_key];
            let ty: usize = if ty.is_null() {
                0
            } else {
                msg_send![ty, unsignedIntegerValue]
            };
            let change = if ty == INTERRUPTION_BEGAN {
                SystemAudioChange::Interrupted
            } else {
                let opts: *mut AnyObject = msg_send![info, objectForKey: option_key];
                let opts: usize = if opts.is_null() {
                    0
                } else {
                    msg_send![opts, unsignedIntegerValue]
                };
                if opts & INTERRUPTION_SHOULD_RESUME != 0 {
                    SystemAudioChange::Resumed
                } else {
                    SystemAudioChange::Ended
                }
            };
            queues.push_system_audio_change(change);
        });
        let nil: *mut AnyObject = core::ptr::null_mut();
        let _: *mut AnyObject = msg_send![
            center,
            addObserverForName: note_name,
            object: nil,
            queue: nil,
            usingBlock: &*handler
        ];
        core::mem::forget(handler);
    }
}

unsafe fn nsstring(s: &str) -> *mut objc2::runtime::AnyObject {
    use objc2::{msg_send, runtime::AnyObject};

    let Ok(c) = std::ffi::CString::new(s) else {
        return core::ptr::null_mut();
    };
    let Some(cls) = std::ffi::CString::new("NSString")
        .ok()
        .as_deref()
        .and_then(objc2::runtime::AnyClass::get)
    else {
        return core::ptr::null_mut();
    };
    unsafe { msg_send![cls, stringWithUTF8String: c.as_ptr()] }
}

/// An autoreleased `NSNumber` holding a double.
unsafe fn nsnumber(v: f64) -> *mut objc2::runtime::AnyObject {
    use objc2::{msg_send, runtime::AnyObject};

    let Some(cls) = std::ffi::CString::new("NSNumber")
        .ok()
        .as_deref()
        .and_then(objc2::runtime::AnyClass::get)
    else {
        return core::ptr::null_mut();
    };
    unsafe { msg_send![cls, numberWithDouble: v] }
}

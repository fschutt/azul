//! Cross-platform X11 host configuration and pure helpers (compiled with or without `az_x11`).
//!
//! Enables Linux X11 backend (`shell2/linux/x11`) support on macOS via the `x11-macos` feature
//! (`AZ_WINDOW=x11` or `AZ_BACKEND=x11`) targeting XQuartz. Keeping these policies and lookups pure
//! allows host tests to run on all platforms:
//! - [`library_candidates`]: platform library search order (`dlopen`).
//! - [`host_windowing`]: environment-based AppKit vs. X11 selection on macOS.
//! - [`active`]: runtime check for whether X11 drives this process on a non-Linux host.

use core::sync::atomic::{AtomicBool, Ordering};

// Library names

/// One library of the X11 stack, as the X11 backend and its helpers load it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum X11Lib {
    /// libX11: the protocol client everything else is built on.
    X11,
    /// libXi: XInput2 (touch, pen, smooth scroll, per-device keyboards).
    Xi,
    /// libXext: XShape, for windows shaped by their alpha, and MIT-SHM, the
    /// CPU present's shared-memory upload.
    Xext,
    /// libXrender: ARGB visual detection.
    Xrender,
    /// libXrandr: monitor enumeration and screen-change events.
    Xrandr,
    /// libX11-xcb: the XCB connection under an Xlib display.
    X11Xcb,
    /// libxkbcommon: compose sequences and per-seat keymaps.
    XkbCommon,
    /// libxkbcommon-x11: keymaps built from an X input device.
    XkbCommonX11,
    /// libEGL: the GPU path's context.
    Egl,
    /// libGL: core GL entry points `eglGetProcAddress` does not hand out.
    Gl,
    /// libgtk-3: the IME cursor-rectangle bridge.
    Gtk3,
}

/// Whose file naming the loader speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LibHost {
    /// ELF sonames, resolved by `ld.so` through the distribution's paths.
    Linux,
    /// Mach-O dylibs, as XQuartz installs them under `/opt/X11/lib`.
    MacOs,
}

impl LibHost {
    /// The host this binary runs on.
    #[must_use]
    pub(crate) const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// Returns `dlopen` candidate names in priority order for `lib` on `host`.
///
/// On macOS, searches XQuartz full paths before leaf names (allowing `DYLD_LIBRARY_PATH`
/// overrides). Libraries taking an Xlib `Display*` must never load from Homebrew (to avoid two
/// incompatible `libX11` copies in one process); `libxkbcommon` is the sole exception since
/// XQuartz omits it and it never touches `Display*`. Returns empty when unsupported (e.g., GTK
/// on macOS uses Quartz).
#[must_use]
pub(crate) fn library_candidates(lib: X11Lib, host: LibHost) -> &'static [&'static str] {
    match host {
        LibHost::Linux => match lib {
            X11Lib::X11 => &["libX11.so.6", "libX11.so"],
            X11Lib::Xi => &["libXi.so.6", "libXi.so"],
            X11Lib::Xext => &["libXext.so.6", "libXext.so"],
            X11Lib::Xrender => &["libXrender.so.1", "libXrender.so"],
            X11Lib::Xrandr => &["libXrandr.so.2", "libXrandr.so"],
            X11Lib::X11Xcb => &["libX11-xcb.so.1"],
            X11Lib::XkbCommon => &["libxkbcommon.so.0"],
            X11Lib::XkbCommonX11 => &["libxkbcommon-x11.so.0"],
            X11Lib::Egl => &["libEGL.so.1", "libEGL.so"],
            X11Lib::Gl => &["libGL.so.1"],
            X11Lib::Gtk3 => &["libgtk-3.so.0", "libgtk-3.so"],
        },
        LibHost::MacOs => match lib {
            X11Lib::X11 => &["/opt/X11/lib/libX11.6.dylib", "libX11.6.dylib"],
            X11Lib::Xi => &["/opt/X11/lib/libXi.6.dylib", "libXi.6.dylib"],
            X11Lib::Xext => &["/opt/X11/lib/libXext.6.dylib", "libXext.6.dylib"],
            X11Lib::Xrender => &["/opt/X11/lib/libXrender.1.dylib", "libXrender.1.dylib"],
            X11Lib::Xrandr => &["/opt/X11/lib/libXrandr.2.dylib", "libXrandr.2.dylib"],
            X11Lib::X11Xcb => &["/opt/X11/lib/libX11-xcb.1.dylib", "libX11-xcb.1.dylib"],
            X11Lib::XkbCommon => &[
                "/opt/X11/lib/libxkbcommon.0.dylib",
                "libxkbcommon.0.dylib",
                "/opt/homebrew/lib/libxkbcommon.0.dylib",
                "/usr/local/lib/libxkbcommon.0.dylib",
            ],
            X11Lib::XkbCommonX11 => &[
                "/opt/X11/lib/libxkbcommon-x11.0.dylib",
                "libxkbcommon-x11.0.dylib",
            ],
            X11Lib::Egl => &["/opt/X11/lib/libEGL.1.dylib", "libEGL.1.dylib"],
            X11Lib::Gl => &["/opt/X11/lib/libGL.1.dylib", "libGL.1.dylib"],
            X11Lib::Gtk3 => &[],
        },
    }
}

/// [`library_candidates`] for the host this binary runs on.
#[must_use]
pub(crate) fn candidates(lib: X11Lib) -> &'static [&'static str] {
    library_candidates(lib, LibHost::current())
}

// macOS windowing system selection

/// What the environment asks a macOS build to open its windows with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HostWindowing {
    /// AppKit (default when `auto` or unset).
    Native,
    /// The X11 backend, against XQuartz. Needs the `x11-macos` feature.
    X11,
    /// A windowing value this host cannot honour (`wayland`, or an `AZ_WINDOW`
    /// that names no windowing system). Carried for the warning; the window
    /// still opens natively.
    Unsupported(String),
}

/// Parses the requested macOS windowing mode (`AZ_WINDOW` takes precedence over legacy
/// `AZ_BACKEND=x11|wayland`), ignoring render-backend values (`cpu`, `gpu`, `auto`, `headless`, `web://...`).
///
/// Matches case-insensitively without trimming (consistent with `LinuxWindow::select_backend`).
/// Deliberately omits `DISPLAY`-based auto-detection because XQuartz exports `DISPLAY` globally.
#[must_use]
pub(crate) fn host_windowing(az_window: Option<&str>, az_backend: Option<&str>) -> HostWindowing {
    let legacy =
        az_backend.filter(|v| v.eq_ignore_ascii_case("x11") || v.eq_ignore_ascii_case("wayland"));
    match az_window.or(legacy) {
        None => HostWindowing::Native,
        Some(v) if v.eq_ignore_ascii_case("auto") => HostWindowing::Native,
        Some(v) if v.eq_ignore_ascii_case("x11") => HostWindowing::X11,
        Some(v) => HostWindowing::Unsupported(v.to_owned()),
    }
}

// Runtime X11 host activation

/// Set once, by the macOS `run()`, when it hands the process to the X11 loop.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Enables the X11 backend on a non-Linux host and switches macOS shortcut conventions to Ctrl.
/// Must be called before creating the first window so monitor, frame, and menu policies see [`active`].
pub(crate) fn activate() {
    ACTIVE.store(true, Ordering::Release);
    azul_core::window::use_linux_shortcuts_on_macos();
}

/// Returns true when X11 drives windows on a non-Linux host.
///
/// Window-system policies (monitor enumeration, CSD controls, software menu bars) query this
/// instead of `target_os` so X11-on-macOS behaves like X11. Always `false` on Linux or without `az_x11`.
pub(crate) fn active() -> bool {
    cfg!(all(az_x11, not(target_os = "linux"))) && ACTIVE.load(Ordering::Acquire)
}

/// Do this process's windows follow the Linux desktop's window rules - X11's
/// and Wayland's frames, the software menu bar? Always on Linux; elsewhere
/// exactly while [`active`].
pub(crate) fn linux_window_rules() -> bool {
    cfg!(target_os = "linux") || active()
}

// MIT-SHM shared-memory upload helpers (pure policy; driven by `linux/x11`).
// Allows local X servers in the same IPC namespace to read SysV shared memory instead of copying
// pixels through `XPutImage` over the socket.

/// Why a CPU present uploads with plain `XPutImage` instead of MIT-SHM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PutImageWhy {
    /// `AZ_X11_SHM=0`.
    Disabled,
    /// `DISPLAY` names a server reached over the network (`host:0`,
    /// `localhost:10.0` of `ssh -X`, `tcp/...`): it cannot see our memory.
    RemoteDisplay,
    /// libXext is missing, or the server has no MIT-SHM extension.
    NoExtension,
    /// The server refused to attach the segment (another IPC namespace, a
    /// container, a sandbox) or the segment could not be made.
    AttachFailed,
}

/// How a CPU present gets its pixels to the X server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum X11Upload {
    /// `XShmPutImage` from a shared segment.
    Shm,
    /// `XPutImage` through the socket, and why.
    PutImage(PutImageWhy),
}

/// Returns true if `display` (`[protocol/][host]:display[.screen]` or socket path) refers to a local socket.
#[must_use]
pub(crate) fn display_is_local(display: &str) -> bool {
    // A socket path (`/tmp/.X11-unix/X0`, XQuartz's launchd socket).
    if display.starts_with('/') {
        return true;
    }
    // `host:display[.screen]` -- host precedes the final `:`.
    let Some(colon) = display.rfind(':') else {
        return false;
    };
    let (mut host, number) = (&display[..colon], &display[colon + 1..]);
    if !number.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    // DECnet `host::0`: the host ends in the other ':'.
    if host.ends_with(':') {
        return false;
    }
    // `protocol/host`: only the local transports are local, whatever host.
    if let Some(slash) = host.find('/') {
        let protocol = &host[..slash];
        if protocol.eq_ignore_ascii_case("unix") || protocol.eq_ignore_ascii_case("local") {
            return true;
        }
        if !protocol.is_empty() {
            // tcp / inet / inet6: a network transport, even to localhost.
            return false;
        }
        host = &host[slash + 1..];
    }
    // No host = the local socket; `unix` names it explicitly. Anything else
    // (`localhost`, an address, a name) is TCP - `ssh -X` forwards through
    // `localhost:10`, where our memory is on the wrong machine.
    host.is_empty() || host.eq_ignore_ascii_case("unix")
}

/// The upload decision, in the order its inputs are learned: the switch, the
/// display string, the extension query, the attach.
#[must_use]
pub(crate) fn x11_upload(
    enabled: bool,
    display_local: bool,
    extension: bool,
    attach_ok: bool,
) -> X11Upload {
    if !enabled {
        X11Upload::PutImage(PutImageWhy::Disabled)
    } else if !display_local {
        X11Upload::PutImage(PutImageWhy::RemoteDisplay)
    } else if !extension {
        X11Upload::PutImage(PutImageWhy::NoExtension)
    } else if !attach_ok {
        X11Upload::PutImage(PutImageWhy::AttachFailed)
    } else {
        X11Upload::Shm
    }
}

/// Returns true if an existing SHM segment of `segment` dimensions can hold `want` without
/// exceeding twice the required area (allowing reuse across resize drags while shrinking large drops).
#[must_use]
pub(crate) fn shm_segment_reusable(segment: (u32, u32), want: (u32, u32)) -> bool {
    let (sw, sh) = (u64::from(segment.0), u64::from(segment.1));
    let (ww, wh) = (u64::from(want.0), u64::from(want.1));
    ww > 0 && wh > 0 && ww <= sw && wh <= sh && sw * sh <= 2 * ww * wh
}

/// Tracks in-flight `XShmPutImage` requests whose `ShmCompletion` event has not yet arrived.
/// The segment may be rewritten only when `pending == 0` or immediately after `XSync`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ShmPending {
    pending: u32,
}

impl ShmPending {
    /// An `XShmPutImage` with `send_event = True` was issued.
    pub(crate) fn put(&mut self) {
        self.pending = self.pending.saturating_add(1);
    }

    /// A `ShmCompletion` event arrived.
    pub(crate) fn completed(&mut self) {
        self.pending = self.pending.saturating_sub(1);
    }

    /// Must the client `XSync` before it writes into the segment?
    #[must_use]
    pub(crate) fn must_sync_before_write(self) -> bool {
        self.pending > 0
    }
}

#[cfg(test)]
mod tests {
    use super::{host_windowing, library_candidates, HostWindowing, LibHost, X11Lib};

    const ALL: [X11Lib; 11] = [
        X11Lib::X11,
        X11Lib::Xi,
        X11Lib::Xext,
        X11Lib::Xrender,
        X11Lib::Xrandr,
        X11Lib::X11Xcb,
        X11Lib::XkbCommon,
        X11Lib::XkbCommonX11,
        X11Lib::Egl,
        X11Lib::Gl,
        X11Lib::Gtk3,
    ];

    /// The Linux lists are the sonames the loaders hard-coded before the
    /// table existed. Moving them here must not change a single lookup on
    /// the platform the backend was written for.
    #[test]
    fn linux_keeps_the_sonames_it_always_loaded() {
        let linux = |lib| library_candidates(lib, LibHost::Linux);
        assert_eq!(linux(X11Lib::X11), ["libX11.so.6", "libX11.so"]);
        assert_eq!(linux(X11Lib::Xi), ["libXi.so.6", "libXi.so"]);
        assert_eq!(linux(X11Lib::Xext), ["libXext.so.6", "libXext.so"]);
        assert_eq!(linux(X11Lib::Xrender), ["libXrender.so.1", "libXrender.so"]);
        assert_eq!(linux(X11Lib::Xrandr), ["libXrandr.so.2", "libXrandr.so"]);
        assert_eq!(linux(X11Lib::X11Xcb), ["libX11-xcb.so.1"]);
        assert_eq!(linux(X11Lib::XkbCommon), ["libxkbcommon.so.0"]);
        assert_eq!(linux(X11Lib::XkbCommonX11), ["libxkbcommon-x11.so.0"]);
        assert_eq!(linux(X11Lib::Egl), ["libEGL.so.1", "libEGL.so"]);
        assert_eq!(linux(X11Lib::Gl), ["libGL.so.1"]);
        assert_eq!(linux(X11Lib::Gtk3), ["libgtk-3.so.0", "libgtk-3.so"]);
    }

    /// XQuartz first, by full path, then the leaf name for a `DYLD_*` path.
    /// A Linux soname can never load on macOS, so none may leak into the list.
    #[test]
    fn macos_asks_for_xquartz_first_then_the_leaf_name() {
        let x11 = library_candidates(X11Lib::X11, LibHost::MacOs);
        assert_eq!(x11, ["/opt/X11/lib/libX11.6.dylib", "libX11.6.dylib"]);

        for lib in ALL {
            let names = library_candidates(lib, LibHost::MacOs);
            assert!(
                names.iter().all(|n| n.ends_with(".dylib")),
                "{lib:?}: {names:?} carries a non-dylib name"
            );
            if let Some(first) = names.first() {
                assert!(
                    first.starts_with("/opt/X11/lib/"),
                    "{lib:?}: XQuartz's copy must be tried first, got {first}"
                );
                let leaf = first.rsplit('/').next().unwrap_or_default();
                assert_eq!(
                    names.get(1).copied(),
                    Some(leaf),
                    "{lib:?}: the leaf name must follow the path, for DYLD_LIBRARY_PATH"
                );
            }
        }
    }

    /// Libraries accepting a `Display*` must load from XQuartz (or `DYLD_*`), never Homebrew,
    /// to avoid mixing two copies of Xlib (`libxkbcommon` has no `Display*` and is exempt).
    #[test]
    fn nothing_that_takes_a_display_is_taken_from_homebrew() {
        for lib in ALL {
            if lib == X11Lib::XkbCommon {
                continue;
            }
            let names = library_candidates(lib, LibHost::MacOs);
            assert!(
                names
                    .iter()
                    .all(|n| !n.starts_with('/') || n.starts_with("/opt/X11/lib/")),
                "{lib:?}: {names:?}"
            );
        }
        let xkb = library_candidates(X11Lib::XkbCommon, LibHost::MacOs);
        assert!(xkb.contains(&"/opt/homebrew/lib/libxkbcommon.0.dylib"));
    }

    /// GTK on macOS uses Quartz and lacks X11 input-method support, so no candidates are returned.
    #[test]
    fn gtk_is_not_loaded_on_macos() {
        assert!(library_candidates(X11Lib::Gtk3, LibHost::MacOs).is_empty());
        assert!(!library_candidates(X11Lib::Gtk3, LibHost::Linux).is_empty());
    }

    #[test]
    fn nothing_set_opens_appkit() {
        assert_eq!(host_windowing(None, None), HostWindowing::Native);
        assert_eq!(host_windowing(None, Some("cpu")), HostWindowing::Native);
        assert_eq!(host_windowing(Some("auto"), None), HostWindowing::Native);
    }

    /// Both `AZ_WINDOW=x11` and legacy `AZ_BACKEND=x11` select X11 case-insensitively.
    #[test]
    fn x11_is_asked_for_by_either_variable() {
        assert_eq!(host_windowing(None, Some("x11")), HostWindowing::X11);
        assert_eq!(host_windowing(None, Some("X11")), HostWindowing::X11);
        assert_eq!(host_windowing(Some("x11"), None), HostWindowing::X11);
    }

    /// `AZ_WINDOW=auto` overrides legacy `AZ_BACKEND=x11`, while render values combine orthogonally with X11.
    #[test]
    fn az_window_wins_over_the_legacy_variable() {
        assert_eq!(
            host_windowing(Some("auto"), Some("x11")),
            HostWindowing::Native
        );
        assert_eq!(host_windowing(Some("x11"), Some("gpu")), HostWindowing::X11);
    }

    /// Render-mode values in `AZ_BACKEND` do not select X11 windowing.
    #[test]
    fn a_render_value_is_not_a_windowing_request() {
        for render in ["cpu", "gpu", "auto", "headless", "web://127.0.0.1:8080"] {
            assert_eq!(
                host_windowing(None, Some(render)),
                HostWindowing::Native,
                "{render}"
            );
        }
    }

    /// Wayland is the Linux desktop's protocol: asked for on a Mac, it is
    /// named in the warning and the window opens natively.
    #[test]
    fn wayland_and_unknown_values_are_reported_not_honoured() {
        assert_eq!(
            host_windowing(None, Some("wayland")),
            HostWindowing::Unsupported("wayland".into())
        );
        assert_eq!(
            host_windowing(Some("cocoa"), None),
            HostWindowing::Unsupported("cocoa".into())
        );
        // Parsed exactly as `select_backend` parses it, where an empty or
        // padded `AZ_WINDOW` is an invalid request too - never an X11 one.
        assert_eq!(
            host_windowing(Some(""), Some("x11")),
            HostWindowing::Unsupported(String::new())
        );
        assert_eq!(
            host_windowing(Some(" x11 "), None),
            HostWindowing::Unsupported(" x11 ".into())
        );
    }

    /// `active()` stays false until `activate()` is called (and compiles to `false` on Linux).
    #[test]
    fn the_flag_is_off_until_the_run_loop_raises_it() {
        assert!(!super::active());
        assert_eq!(super::linux_window_rules(), cfg!(target_os = "linux"));
    }
}

#[cfg(test)]
mod mit_shm_tests {
    use super::{
        display_is_local, shm_segment_reusable, x11_upload, PutImageWhy, ShmPending, X11Upload,
    };

    #[test]
    fn a_display_on_a_local_socket_is_local() {
        for d in [
            ":0",
            ":1.0",
            "unix:0",
            "unix:0.1",
            "unix/:0",
            "local/:2",
            "/tmp/.X11-unix/X0",
            // XQuartz's launchd socket.
            "/private/tmp/com.apple.launchd.AbCdEf/org.xquartz:0",
        ] {
            assert!(display_is_local(d), "{d:?} should be local");
        }
    }

    #[test]
    fn a_display_reached_over_the_network_is_not_local() {
        for d in [
            "localhost:10.0", // ssh -X
            "127.0.0.1:0",
            "remotehost:0",
            "tcp/localhost:0",
            "inet/remote:1",
            "[::1]:0",
            "host::0", // DECnet
            "",
            "garbage",
        ] {
            assert!(!display_is_local(d), "{d:?} should not be local");
        }
    }

    #[test]
    fn mit_shm_is_used_only_when_every_check_passes() {
        assert_eq!(x11_upload(true, true, true, true), X11Upload::Shm);
    }

    #[test]
    fn the_first_failed_check_names_the_put_image_fallback() {
        use PutImageWhy::*;
        assert_eq!(x11_upload(false, true, true, true), X11Upload::PutImage(Disabled));
        assert_eq!(x11_upload(true, false, true, true), X11Upload::PutImage(RemoteDisplay));
        assert_eq!(x11_upload(true, true, false, true), X11Upload::PutImage(NoExtension));
        assert_eq!(x11_upload(true, true, true, false), X11Upload::PutImage(AttachFailed));
        // Earlier reasons win: a remote display is not even queried.
        assert_eq!(x11_upload(true, false, false, false), X11Upload::PutImage(RemoteDisplay));
    }

    #[test]
    fn a_segment_carries_every_frame_it_holds_until_it_is_twice_too_big() {
        assert!(shm_segment_reusable((800, 600), (800, 600)));
        assert!(shm_segment_reusable((800, 600), (700, 600)), "a small shrink keeps it");
        assert!(!shm_segment_reusable((800, 600), (801, 600)), "a grow needs a new one");
        assert!(!shm_segment_reusable((800, 600), (800, 601)));
        assert!(!shm_segment_reusable((1600, 1200), (400, 300)), "a big shrink frees memory");
        assert!(!shm_segment_reusable((0, 0), (1, 1)));
        assert!(!shm_segment_reusable((10, 10), (0, 10)), "nothing to carry");
    }

    #[test]
    fn the_segment_may_be_written_only_when_no_put_still_reads_it() {
        let mut p = ShmPending::default();
        assert!(!p.must_sync_before_write(), "fresh segment");
        p.put();
        assert!(p.must_sync_before_write(), "one put in flight");
        p.put();
        p.completed();
        assert!(p.must_sync_before_write(), "one of two still in flight");
        p.completed();
        assert!(!p.must_sync_before_write(), "all completed");
        // A stray completion (an XSync already covered it) never underflows.
        p.completed();
        assert!(!p.must_sync_before_write());
        p.put();
        assert!(p.must_sync_before_write());
    }
}

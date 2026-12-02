//! The platform backends, behaviourally: once the one installer ran (what `App::run` does with the App's services, before the first
//! window exists) every backend `azul-layout` looks for is there, for a callback of the very first tick as for the widgets of the first
//! frame. Where the backends are installed from is `platform_backends_contract.rs`'s (no installer in the layout pass).

use azul::desktop::extra::ensure_platform_backends;
use azul_layout::widgets::{capture_common, video};

/// Mutation: an installer out of `ensure_platform_backends` (the state of the first emulator proof: a callback of the first tick met no
/// backend at all).
#[test]
fn every_backend_the_platform_has_is_installed_when_the_apps_services_start() {
    // nothing else in this process installed anything: this test mounts no window and runs no layout pass
    ensure_platform_backends();

    // the video decoder and the map tile fetcher are the same on every platform of a default build
    assert!(video::has_video_decoder(), "the video decoder is installed");
    #[cfg(feature = "map-tiles")]
    assert!(azul_layout::widgets::map::has_map_tile_fetcher(), "the map tile fetcher is installed");

    // the capture sources: Linux has all three (v4l2, ALSA, the screen-cast portal); opening one is a question for a device, having the
    // backend is not
    #[cfg(target_os = "linux")]
    {
        assert!(capture_common::camera_backend().is_some(), "the camera backend is installed");
        assert!(capture_common::mic_backend().is_some(), "the microphone backend is installed");
        assert!(capture_common::screen_backend().is_some(), "the screen capture backend is installed");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = capture_common::camera_backend();

    // once more changes nothing and does not panic: every installer is idempotent
    ensure_platform_backends();
    assert!(video::has_video_decoder());
}

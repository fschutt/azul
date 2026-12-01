//! Media playback POD state returned to callbacks via `CallbackInfo::get_media_state`.
//!
//! The stateful manager lives in `azul_layout::managers::media_player`.

/// Current playback state of a media node (fields ordered by descending alignment for C-ABI
/// layout checks).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackState {
    /// Playback position, in seconds from the start.
    pub position_s: f32,
    /// Total duration in seconds, or `0.0` when unknown (such as live streams or pending
    /// metadata, in which case `Ended` cannot fire).
    pub duration_s: f32,
    /// Output gain, `0.0..=1.0`.
    pub volume: f32,
    /// Whether the transport is running.
    pub playing: bool,
    /// Muted independently of `volume`, exactly as the web models it - so
    /// unmuting restores the level the user had chosen.
    pub muted: bool,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            position_s: 0.0,
            duration_s: 0.0,
            // Full volume, unmuted: the state a `<video>` starts in.
            volume: 1.0,
            playing: false,
            muted: false,
        }
    }
}

impl PlaybackState {
    /// How far through the media we are, `0.0..=1.0`, or `None` while the
    /// duration is unknown - a progress bar with no known length is a real
    /// state, not a zero.
    #[must_use]
    pub fn progress(&self) -> Option<f32> {
        if self.duration_s > 0.0 {
            Some((self.position_s / self.duration_s).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    /// The gain that actually reaches the sink: `0.0` while muted.
    #[must_use]
    pub const fn effective_volume(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume
        }
    }
}

// FFI Option wrapper for `CallbackInfo::get_media_state(node) -> Option<PlaybackState>`,
// where `None` indicates the node is not a media node.
impl_option!(
    PlaybackState,
    OptionPlaybackState,
    [Debug, Clone, Copy, PartialEq]
);

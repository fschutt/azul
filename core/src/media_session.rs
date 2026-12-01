//! The system MEDIA SESSION - what the desktop's media widget shows.
//!
//! This is the second output in the input subsystem, next to [`crate::haptics`]:
//! nothing is being reported, the app is telling the platform something. It
//! lives here because the transport it feeds is the same one the media KEYS
//! arrive on, and because on every platform the two are one object - an app
//! becomes eligible to receive `Play`/`Next` precisely by declaring what it is
//! playing.
//!
//! # Why the app pushes this instead of the engine deriving it
//!
//! Azul has no playback state machine (11c is blocked on exactly that), and it
//! never will have one that covers the interesting cases: an app playing audio
//! through `rodio`, through a system framework, or over the network knows what
//! it is playing and the toolkit cannot see it. So the app pushes, and the
//! engine's only job is to fan that out to the platform session APIs.
//!
//! # Where it goes
//!
//! | platform | sink | notes |
//! |---|---|---|
//! | Linux | MPRIS `org.mpris.MediaPlayer2.Player` | `Metadata`, `PlaybackStatus`, `Position` |
//! | macOS | `MPNowPlayingInfoCenter` | artwork needs image bytes, not a URL - dropped |
//! | Windows | - | needs an SMTC backend that does not exist yet |
//! | iOS / Android | - | both have an equivalent; no backend yet |
//!
//! Publishing on a platform with no sink is a no-op, not an error: the same
//! call site has to be correct everywhere.

use alloc::vec::Vec;

use azul_css::AzString;

/// Playback state reported to the platform's system media widget.
///
/// Matches MPRIS's three states (`Stopped`, `Playing`, `Paused`); omits macOS-specific
/// `unknown` and OS-driven `interrupted` states.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum MediaPlaybackState {
    /// No track is loaded, or playback has finished (desktop widget shows no track).
    #[default]
    Stopped = 0,
    /// Advancing. A desktop extrapolates the position from here, which is why
    /// this must be honest even when the position is not being republished.
    Playing = 1,
    /// Loaded and holding position.
    Paused = 2,
}

/// Metadata and playback status published to the system media widget.
///
/// Uses empty strings and `0` for unknown values instead of `Option<AzString>` to avoid FFI
/// overhead.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct NowPlayingInfo {
    /// What the player is doing. This is the field that decides whether the
    /// desktop shows a play or a pause button.
    pub state: MediaPlaybackState,
    /// Track title. Empty means unknown.
    pub title: AzString,
    /// Performer name (empty means unknown).
    ///
    /// Stored as a single string (callers can join multiple artists with locale-appropriate
    /// separators); the MPRIS backend wraps it in a single-element `xesam:artist` array.
    pub artist: AzString,
    /// Album title. Empty means unknown.
    pub album: AzString,
    /// Cover art URI (`file://` or `http(s)://`, empty if none).
    ///
    /// Uses a URI as expected by MPRIS to avoid copying image bytes on every publish; macOS
    /// (`MPMediaItemArtwork`) drops this field rather than fetching URLs synchronously.
    pub artwork_url: AzString,
    /// Track length in milliseconds (`0` means unknown, such as for a live stream).
    ///
    /// Uses `u64` because `u32` microseconds (used by MPRIS) overflow at 71 minutes; converted to
    /// microseconds in the backend.
    pub duration_ms: u64,
    /// Current playback position in milliseconds.
    ///
    /// Deliberately does not trigger a change announcement in `MediaSessionManager::set`, per
    /// MPRIS requirements.
    pub position_ms: u64,
    /// Application output volume in `0.0..=1.0`, or `None` if not exposed.
    ///
    /// - Published for desktop media widgets (MPRIS `Volume` is read/write); change requests
    ///   arrive as `MediaControl` events with kind `SetVolume`.
    /// - When `None`, MPRIS reports `1.0` and still accepts writes.
    /// - Platform support: MPRIS only; Windows SMTC, Apple remote command center, and Android
    ///   route volume to the system mixer.
    pub volume: azul_css::OptionF32,
}

impl Default for NowPlayingInfo {
    /// A stopped player with no track and no volume of its own. Spelled out
    /// rather than derived so that the "not reported" state of every field is
    /// visible in one place: empty strings, zero times, `None` volume.
    fn default() -> Self {
        Self {
            state: MediaPlaybackState::Stopped,
            title: AzString::from_const_str(""),
            artist: AzString::from_const_str(""),
            album: AzString::from_const_str(""),
            artwork_url: AzString::from_const_str(""),
            duration_ms: 0,
            position_ms: 0,
            volume: azul_css::OptionF32::None,
        }
    }
}

impl NowPlayingInfo {
    /// A stopped player with no track - what an app that has published nothing
    /// looks like.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// True when two publishes differ in a way the platform must be TOLD about,
    /// as opposed to one it will read for itself.
    ///
    /// Everything except the position. See [`MediaSessionManager::set`].
    #[must_use]
    pub fn differs_in_announced_fields(&self, other: &Self) -> bool {
        self.state != other.state
            || self.title != other.title
            || self.artist != other.artist
            || self.album != other.album
            || self.artwork_url != other.artwork_url
            || self.duration_ms != other.duration_ms
            || self.volume != other.volume
    }

    /// True when this is a DIFFERENT TRACK, not merely a different state of
    /// the same one.
    ///
    /// MPRIS identifies a track by `mpris:trackid`, and a desktop keys its
    /// progress bar and its "song changed" notification on that id. Minting a
    /// new one when the user merely hit pause would reset the progress bar and
    /// pop a notification for a track that never changed - so pausing, seeking
    /// and cover-art changes are all the SAME track.
    ///
    /// The duration counts as identity because two tracks with the same title
    /// and artist but different lengths are a live version and a studio one.
    #[must_use]
    pub fn is_different_track(&self, other: &Self) -> bool {
        self.title != other.title
            || self.artist != other.artist
            || self.album != other.album
            || self.duration_ms != other.duration_ms
    }

    /// The track length in MICROSECONDS, which is the unit MPRIS's
    /// `mpris:length` and `Position` both use.
    ///
    /// Saturating and `i64`, because D-Bus types this signed: a nonsense
    /// duration from an app must clamp rather than wrap into a negative
    /// length, which some clients render as a progress bar running backwards.
    #[must_use]
    pub fn duration_us(&self) -> i64 {
        Self::ms_to_us(self.duration_ms)
    }

    /// The playback position in MICROSECONDS. See [`Self::duration_us`].
    #[must_use]
    pub fn position_us(&self) -> i64 {
        Self::ms_to_us(self.position_ms)
    }

    fn ms_to_us(ms: u64) -> i64 {
        i64::try_from(ms.saturating_mul(1000)).unwrap_or(i64::MAX)
    }
}

/// Milliseconds as `WinRT` `TimeSpan` ticks, which are 100 NANOSECONDS each.
///
/// A third unit, disagreeing with both of the others: MPRIS wants microseconds
/// and macOS wants seconds. Publishing milliseconds into a `TimeSpan` makes a
/// three-minute track show as 18 microseconds and pins the scrubber at zero -
/// the same class of silent factor error `duration_us` guards, so it gets the
/// same treatment and the same test.
///
/// Saturating, because `TimeSpan::Duration` is signed and a nonsense duration
/// must clamp rather than wrap negative.
#[must_use]
pub fn ms_to_winrt_ticks(ms: u64) -> i64 {
    i64::try_from(ms.saturating_mul(10_000)).unwrap_or(i64::MAX)
}

/// Inbound control action requested by platform media controls for commands that cannot be
/// represented as transport keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum MediaControlKind {
    /// Seek by `position_us` relative to the current position (MPRIS `Seek`; negative seeks
    /// backward, clamped by the app).
    SeekRelative,
    /// Jump to absolute `position_us` (MPRIS `SetPosition`, SMTC position change,
    /// `MPChangePlaybackPositionCommand`, `onSeekTo`).
    SeekAbsolute,
    /// Open and play `uri` (MPRIS `OpenUri`). `position_us` is 0.
    OpenUri,
    /// Set application output volume to `volume` (MPRIS `Volume`: `0.0` silent, `1.0` full;
    /// values above `1.0` may be clamped), then publish the result in `NowPlayingInfo::volume`.
    SetVolume,
}

/// Inbound value-carrying request from platform media controls (such as a scrubber seek, URI
/// open, or volume slider change).
///
/// Dispatched as `EventType::MediaControl` rather than a media key event because it carries
/// a position, URI, or volume payload.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct MediaControlRequest {
    /// The URI for `OpenUri`, empty otherwise.
    pub uri: AzString,
    /// Target track identifier for `SeekAbsolute` (empty if omitted by the platform), allowing
    /// apps to discard seeks for ended tracks per MPRIS `SetPosition`.
    pub track_id: AzString,
    /// Microseconds, the MPRIS unit; relative for `SeekRelative`, absolute for
    /// `SeekAbsolute`, 0 otherwise.
    pub position_us: i64,
    /// Requested media transport or playback action (play, pause, seek, volume, etc.).
    pub kind: MediaControlKind,
    /// For `SetVolume`: the requested volume, `0.0`..`1.0`. `0.0` otherwise.
    pub volume: f32,
}

impl_option!(
    MediaControlRequest,
    OptionMediaControlRequest,
    copy = false,
    [Debug, Clone, PartialEq]
);

/// System change to the application's audio focus or session hold, read via
/// `CallbackInfo::get_system_audio_change`.
///
/// Unifies iOS audio-session interruption notifications and Android audio-focus changes, naming
/// the action the app should take.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SystemAudioChange {
    /// Audio focus or session is active (iOS session activated, Android focus granted, or shared
    /// desktop mixer requiring no exclusive hold).
    Granted,
    /// Audio temporarily interrupted (call, alarm, or another player): pause playback (iOS
    /// interruption began; Android `AUDIOFOCUS_LOSS_TRANSIENT`).
    Interrupted,
    /// Short transient audio wants priority (notification or navigation prompt): lower volume
    /// and keep playing (Android `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK`; iOS interrupts instead).
    Ducked,
    /// Transient interruption or ducking ended and playback should resume (iOS "should resume"
    /// hint; Android `AUDIOFOCUS_GAIN` after transient loss).
    Resumed,
    /// The interruption ended without a resume hint (iOS): the session is the
    /// app's again, but it must wait for the user to press play.
    Ended,
    /// Audio hold was refused or permanently lost: stop playback and re-acquire only on user
    /// request (iOS activation failure; Android `AUDIOFOCUS_LOSS`).
    Lost,
}

impl_option!(
    SystemAudioChange,
    OptionSystemAudioChange,
    [Debug, Clone, Copy, PartialEq, Eq]
);

/// A position jump larger than this, on the same track, is a SEEK the app
/// made on its own (a click on its own progress bar) and is announced back to
/// the desktop (`Seeked`) so a scrubber re-syncs.
///
/// A player reports its position once per frame, so the natural step is
/// ~16 ms; 2 s is far above any frame stutter and far below any jump a person
/// would make.
pub const POSITION_JUMP_THRESHOLD_US: i64 = 2_000_000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaSessionManager {
    info: NowPlayingInfo,
    /// Set when [`Self::set`] changes a field the platform must be told about.
    needs_publish: bool,
    /// Requests received since the last pass, delivered as `MediaControl`
    /// events by the `EventProvider` impl and cleared by the dispatcher
    /// afterwards.
    pending_requests: Vec<MediaControlRequest>,
    /// The most recent seek, kept after delivery so a callback can read it
    /// (`CallbackInfo::get_media_control_request`).
    last_request: Option<MediaControlRequest>,
    /// A position jump the APP reported; the platform side announces it
    /// (MPRIS `Seeked`) once, then this is cleared.
    seeked_to_us: Option<i64>,
    /// Whether the app currently ASKS to own the system audio
    /// (`CallbackInfo::set_system_audio_takeover`), 9h-i-a-i-d-i. What the
    /// platform did about it arrives as [`SystemAudioChange`]s.
    system_audio_active: bool,
    /// System audio changes received since the last pass, delivered as
    /// `SystemAudioChange` events and cleared with the requests.
    pending_audio_changes: Vec<SystemAudioChange>,
    /// The most recent change, kept after delivery for
    /// `CallbackInfo::get_system_audio_change`.
    last_audio_change: Option<SystemAudioChange>,
}

impl MediaSessionManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record what the app is playing.
    ///
    /// # Why a position-only change does not mark this dirty
    ///
    /// A player calls this once per frame with an advancing position. If that
    /// marked the session dirty, every frame would put a `PropertiesChanged`
    /// signal on the session bus - 60 D-Bus broadcasts a second, woken up in
    /// every listening process on the desktop.
    ///
    /// It would also be WRONG rather than merely wasteful: the MPRIS spec says
    /// `Position` must not appear in `PropertiesChanged` at all, precisely
    /// because it changes continuously. Clients extrapolate it from
    /// `PlaybackStatus` and `Rate` and read the property when they need a
    /// precise value, so the stored position is served on demand instead.
    pub fn set(&mut self, info: NowPlayingInfo) {
        if self.info.differs_in_announced_fields(&info) {
            self.needs_publish = true;
        }
        // A jump on the SAME track is a seek the app made on its own
        // (9h-i-a-i-a): remembered for the platform to announce. A new track
        // starting at 0 is not a seek, and neither is the ordinary per-frame
        // advance.
        if !self.info.is_different_track(&info)
            && (info.position_us() - self.info.position_us()).abs() > POSITION_JUMP_THRESHOLD_US
        {
            self.seeked_to_us = Some(info.position_us());
        }
        self.info = info;
    }

    /// What the app last published, whether or not the platform has been told.
    ///
    /// This is what a property GETTER answers with, which is why it is
    /// unconditional: a desktop reading `Position` must get the current value
    /// even though no announcement was made for it.
    #[must_use]
    pub const fn current(&self) -> &NowPlayingInfo {
        &self.info
    }

    /// The session to announce, or `None` when nothing announceable changed.
    pub fn take_if_dirty(&mut self) -> Option<NowPlayingInfo> {
        if core::mem::take(&mut self.needs_publish) {
            Some(self.info.clone())
        } else {
            None
        }
    }

    /// An inbound seek from the platform (9h-i-a-i-a). Queued; the next pass
    /// delivers it as a `MediaControl` event at the root.
    pub fn push_request(&mut self, request: MediaControlRequest) {
        self.pending_requests.push(request);
    }

    /// The seek being delivered this pass, or the last one delivered - what
    /// a `MediaControl` callback reads.
    #[must_use]
    pub fn current_request(&self) -> Option<&MediaControlRequest> {
        self.pending_requests.first().or(self.last_request.as_ref())
    }

    /// The pass is over: the queued seeks were delivered. The newest is kept
    /// as `last_request`.
    pub fn clear_pending_requests(&mut self) {
        if let Some(last) = self.pending_requests.pop() {
            self.last_request = Some(last);
        }
        self.pending_requests.clear();
        if let Some(last) = self.pending_audio_changes.pop() {
            self.last_audio_change = Some(last);
        }
        self.pending_audio_changes.clear();
    }

    #[must_use]
    pub const fn has_pending_requests(&self) -> bool {
        !self.pending_requests.is_empty() || !self.pending_audio_changes.is_empty()
    }

    /// Record what the app asked for (9h-i-a-i-d-i): `true` while it wants
    /// to own the system audio.
    pub const fn set_system_audio_active(&mut self, active: bool) {
        self.system_audio_active = active;
    }

    #[must_use]
    pub const fn is_system_audio_active(&self) -> bool {
        self.system_audio_active
    }

    /// Queue what the system did with the audio; delivered as a
    /// `SystemAudioChange` event at the root on the next pass. `Lost` also
    /// ends the app's claim, so `is_system_audio_active` reads false after it
    /// without the app having to clean up.
    pub fn push_system_audio_change(&mut self, change: SystemAudioChange) {
        if change == SystemAudioChange::Lost {
            self.system_audio_active = false;
        }
        self.pending_audio_changes.push(change);
    }

    /// The change being delivered on this pass, or the last one delivered.
    #[must_use]
    pub fn current_system_audio_change(&self) -> Option<SystemAudioChange> {
        self.pending_audio_changes
            .first()
            .copied()
            .or(self.last_audio_change)
    }

    /// The position jump to announce (MPRIS `Seeked`), if any; cleared by
    /// the take.
    pub const fn take_seeked(&mut self) -> Option<i64> {
        self.seeked_to_us.take()
    }
}

impl crate::events::EventProvider for MediaSessionManager {
    /// One `MediaControl` event per queued request, at the root: a seek is a
    /// window-level command like a media key, not a node's.
    fn get_pending_events(
        &self,
        timestamp: crate::task::Instant,
    ) -> Vec<crate::events::SyntheticEvent> {
        use crate::events::{
            EventData, EventSource, EventType, MediaControlEventData, SyntheticEvent,
            SystemAudioEventData,
        };
        let controls = self.pending_requests.iter().map(|req| {
            SyntheticEvent::new(
                EventType::MediaControl,
                EventSource::User,
                crate::dom::DomNodeId::ROOT,
                timestamp.clone(),
                EventData::MediaControl(MediaControlEventData {
                    volume: req.volume,
                    kind: req.kind,
                    position_us: req.position_us,
                }),
            )
        });
        let audio = self.pending_audio_changes.iter().map(|change| {
            SyntheticEvent::new(
                EventType::SystemAudioChange,
                EventSource::User,
                crate::dom::DomNodeId::ROOT,
                timestamp.clone(),
                EventData::SystemAudio(SystemAudioEventData { change: *change }),
            )
        });
        controls.chain(audio).collect()
    }
}

#[cfg(test)]
mod seek_tests {
    use super::*;
    use crate::events::SystemAudioEventData;

    fn at(position_us: i64) -> NowPlayingInfo {
        let mut i = NowPlayingInfo::empty();
        i.position_ms = u64::try_from(position_us / 1000).unwrap_or(0);
        i
    }

    #[test]
    fn a_queued_seek_is_delivered_once_then_readable_as_the_last() {
        use crate::events::EventProvider;
        let mut m = MediaSessionManager::new();
        assert!(m.current_request().is_none());
        m.push_request(MediaControlRequest {
            kind: MediaControlKind::SeekAbsolute,
            position_us: 30_000_000,
            uri: AzString::from_const_str(""),
            track_id: AzString::from_const_str("/org/mpris/MediaPlayer2/Track/1"),
            volume: 0.0,
        });
        let events =
            m.get_pending_events(crate::task::Instant::Tick(crate::task::SystemTick::new(0)));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, crate::events::EventType::MediaControl);
        assert_eq!(m.current_request().map(|r| r.position_us), Some(30_000_000));
        m.clear_pending_requests();
        assert!(!m.has_pending_requests());
        assert!(m
            .get_pending_events(crate::task::Instant::Tick(crate::task::SystemTick::new(0)))
            .is_empty());
        assert_eq!(
            m.current_request().map(|r| r.position_us),
            Some(30_000_000),
            "still readable"
        );
    }

    #[test]
    fn a_volume_change_is_announced_and_a_set_volume_request_carries_its_value() {
        use crate::events::{EventData, EventProvider};
        let mut m = MediaSessionManager::new();
        let mut i = NowPlayingInfo::empty();
        i.volume = azul_css::OptionF32::Some(0.5);
        m.set(i.clone());
        assert!(
            m.take_if_dirty().is_some(),
            "a volume is an announced field (MPRIS Volume)"
        );
        i.volume = azul_css::OptionF32::Some(0.25);
        m.set(i.clone());
        assert!(m.take_if_dirty().is_some(), "and so is a change to it");
        m.set(i);
        assert!(m.take_if_dirty().is_none(), "the same volume again is not");
        m.push_request(MediaControlRequest {
            kind: MediaControlKind::SetVolume,
            position_us: 0,
            uri: AzString::from_const_str(""),
            track_id: AzString::from_const_str(""),
            volume: 0.75,
        });
        let events =
            m.get_pending_events(crate::task::Instant::Tick(crate::task::SystemTick::new(0)));
        assert_eq!(events.len(), 1);
        match &events[0].data {
            EventData::MediaControl(d) => {
                assert_eq!(d.kind, MediaControlKind::SetVolume);
                assert_eq!(d.volume, 0.75);
            }
            other => panic!("not a media control event: {:?}", other),
        }
    }

    /// 9h-i-a-i-d-i: a system audio change is delivered once, stays readable,
    /// and `Lost` ends the app's claim by itself.
    #[test]
    fn a_system_audio_change_is_delivered_once_and_lost_ends_the_claim() {
        use crate::events::{EventData, EventProvider};
        let mut m = MediaSessionManager::new();
        m.set_system_audio_active(true);
        m.push_system_audio_change(SystemAudioChange::Interrupted);
        let events =
            m.get_pending_events(crate::task::Instant::Tick(crate::task::SystemTick::new(0)));
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            crate::events::EventType::SystemAudioChange
        );
        assert!(matches!(
            events[0].data,
            EventData::SystemAudio(SystemAudioEventData {
                change: SystemAudioChange::Interrupted
            })
        ));
        assert!(
            m.is_system_audio_active(),
            "an interruption does not end the claim"
        );
        m.clear_pending_requests();
        assert!(m
            .get_pending_events(crate::task::Instant::Tick(crate::task::SystemTick::new(0)))
            .is_empty());
        assert_eq!(
            m.current_system_audio_change(),
            Some(SystemAudioChange::Interrupted),
            "still readable"
        );
        m.push_system_audio_change(SystemAudioChange::Lost);
        assert!(!m.is_system_audio_active(), "Lost ends the claim");
    }

    #[test]
    fn only_a_jump_on_the_same_track_is_announced_as_a_seek() {
        let mut m = MediaSessionManager::new();
        m.set(at(1_000_000));
        m.set(at(1_016_000));
        assert_eq!(m.take_seeked(), None, "the per-frame advance is not a seek");
        m.set(at(40_000_000));
        assert_eq!(m.take_seeked(), Some(40_000_000), "a jump is");
        assert_eq!(m.take_seeked(), None, "announced once");
        m.set(at(1_000_000));
        assert_eq!(m.take_seeked(), Some(1_000_000), "backwards too");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str) -> NowPlayingInfo {
        NowPlayingInfo {
            state: MediaPlaybackState::Playing,
            title: title.into(),
            ..NowPlayingInfo::empty()
        }
    }

    #[test]
    fn a_fresh_manager_has_nothing_to_announce() {
        let mut m = MediaSessionManager::new();
        assert!(m.take_if_dirty().is_none());
        assert_eq!(*m.current(), NowPlayingInfo::empty());
    }

    #[test]
    fn a_new_track_is_announced_once() {
        let mut m = MediaSessionManager::new();
        m.set(track("Aja"));
        assert_eq!(m.take_if_dirty().map(|i| i.title), Some("Aja".into()));
        // Draining twice must not announce the same track again: a desktop
        // that redraws its widget on every signal would flicker.
        assert!(m.take_if_dirty().is_none());
    }

    /// THE POINT OF THE WHOLE DIRTY SPLIT. A player pushing an advancing
    /// position must not put a signal on the bus per frame.
    #[test]
    fn a_position_only_change_is_not_announced() {
        let mut m = MediaSessionManager::new();
        m.set(track("Aja"));
        let _ = m.take_if_dirty();

        for pos in 1..=120u64 {
            let mut t = track("Aja");
            t.position_ms = pos * 16;
            m.set(t);
            assert!(
                m.take_if_dirty().is_none(),
                "a position-only change announced itself at frame {pos}"
            );
        }

        // ...but it IS stored, because the property getter answers from here.
        assert_eq!(m.current().position_ms, 120 * 16);
    }

    /// The other half: a real change while the position is also moving still
    /// gets announced. Comparing the whole struct would have made this pass
    /// for the wrong reason, so it changes the state AND the position.
    #[test]
    fn a_real_change_is_announced_even_while_the_position_moves() {
        let mut m = MediaSessionManager::new();
        m.set(track("Aja"));
        let _ = m.take_if_dirty();

        let mut paused = track("Aja");
        paused.state = MediaPlaybackState::Paused;
        paused.position_ms = 4_000;
        m.set(paused);
        assert_eq!(
            m.take_if_dirty().map(|i| i.state),
            Some(MediaPlaybackState::Paused)
        );
    }

    #[test]
    fn every_announced_field_actually_announces() {
        let base = track("Aja");
        let mut cases: alloc::vec::Vec<(&str, NowPlayingInfo)> = alloc::vec::Vec::new();

        let mut c = base.clone();
        c.state = MediaPlaybackState::Stopped;
        cases.push(("state", c));
        let mut c = base.clone();
        c.title = "Peg".into();
        cases.push(("title", c));
        let mut c = base.clone();
        c.artist = "Steely Dan".into();
        cases.push(("artist", c));
        let mut c = base.clone();
        c.album = "Aja".into();
        cases.push(("album", c));
        let mut c = base.clone();
        c.artwork_url = "file:///cover.png".into();
        cases.push(("artwork_url", c));
        let mut c = base.clone();
        c.duration_ms = 480_000;
        cases.push(("duration_ms", c));

        for (field, changed) in cases {
            let mut m = MediaSessionManager::new();
            m.set(base.clone());
            let _ = m.take_if_dirty();
            m.set(changed);
            assert!(
                m.take_if_dirty().is_some(),
                "changing `{field}` did not announce itself"
            );
        }

        // And the one field that must NOT, stated as a case in the same list
        // so that adding a field to the struct forces a decision about it.
        let mut m = MediaSessionManager::new();
        m.set(base.clone());
        let _ = m.take_if_dirty();
        let mut moved = base.clone();
        moved.position_ms = 9_999;
        m.set(moved);
        assert!(m.take_if_dirty().is_none(), "position_ms announced itself");
    }

    /// A podcast is longer than a `u32` of microseconds can hold. The struct
    /// stores milliseconds and the backend converts, so this pins that the
    /// conversion has room - and that a nonsense value clamps instead of
    /// wrapping negative, which a client would render as a backwards bar.
    #[test]
    fn the_microsecond_conversion_has_room_and_clamps() {
        let mut i = NowPlayingInfo::empty();

        i.duration_ms = 3 * 60 * 60 * 1000;
        assert_eq!(i.duration_us(), 10_800_000_000);
        assert!(i.duration_us() > i64::from(u32::MAX));

        i.position_ms = 1_500;
        assert_eq!(i.position_us(), 1_500_000);

        i.duration_ms = u64::MAX;
        assert_eq!(i.duration_us(), i64::MAX, "an absurd duration must clamp");
        assert!(i.duration_us() > 0, "and must never come out negative");
    }

    /// A THIRD unit, and the one most likely to be got wrong because it looks
    /// like a duration rather than a count: WinRT `TimeSpan` ticks are 100ns.
    #[test]
    fn winrt_ticks_are_hundred_nanoseconds_and_clamp() {
        // One second.
        assert_eq!(ms_to_winrt_ticks(1_000), 10_000_000);
        // A three-minute track, the value a wrong factor makes absurd.
        assert_eq!(ms_to_winrt_ticks(180_000), 1_800_000_000);
        assert_eq!(ms_to_winrt_ticks(0), 0);
        assert_eq!(ms_to_winrt_ticks(u64::MAX), i64::MAX);
        assert!(ms_to_winrt_ticks(u64::MAX) > 0, "must never wrap negative");
    }

    /// THE DISCRIMINANTS CROSS A JNI BOUNDARY. `AzulMediaSession.publish`
    /// switches on these exact integers to pick an Android `PlaybackState`
    /// constant, and renumbering the enum would make a playing track report as
    /// stopped with nothing failing to compile - the same hazard as the sensor
    /// kind codes, and the same guard.
    ///
    /// APPEND, never renumber, if a state is ever added.
    #[test]
    fn the_playback_state_discriminants_are_the_jni_wire_codes() {
        assert_eq!(MediaPlaybackState::Stopped as i32, 0);
        assert_eq!(MediaPlaybackState::Playing as i32, 1);
        assert_eq!(MediaPlaybackState::Paused as i32, 2);
    }

    /// `mpris:trackid` is what a desktop keys its progress bar on, so a pause
    /// must not look like a new track.
    #[test]
    fn pausing_is_the_same_track_but_a_new_title_is_not() {
        let playing = track("Aja");
        let mut paused = playing.clone();
        paused.state = MediaPlaybackState::Paused;
        paused.position_ms = 30_000;
        assert!(!playing.is_different_track(&paused));

        // Late-arriving cover art is also still the same track.
        let mut with_art = playing.clone();
        with_art.artwork_url = "file:///cover.png".into();
        assert!(!playing.is_different_track(&with_art));

        let next = track("Peg");
        assert!(playing.is_different_track(&next));

        // A live version shares a title and artist but not a length.
        let mut live = playing.clone();
        live.duration_ms = 480_000;
        assert!(playing.is_different_track(&live));
    }
}

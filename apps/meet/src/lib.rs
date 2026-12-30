//! AzMeet: video meetings and chat rooms over azul.iroh, end-to-end encrypted.
//!
//! AzMeet talks to a meeting server (the `meet` Worker, azul-apps `cf-workers/meet`) that it does
//! not trust with anything readable (`CRYPTO.md`): every device has its own identity (an Ed25519
//! and an X25519 key from one seed in the OS keyring, `identity.rs`), every room a link with an
//! invite secret in its fragment that never reaches the server, every message is sealed with a
//! room key sealed in turn to each member, and every iroh ticket is signed by its member's device.
//! The rules are `chatroom.rs` (pure), the primitives `crypto.rs`.
//!
//! The window (`ui_frame.rs`) has no ribbon and no sidebar. A call (`ui_call.rs`) is a dark stage that fills it: the tiles
//! (`call_layout.rs`), the bar of round buttons, the menus over it, the panels at its side (`ui_panels.rs`: the chat, the people, the
//! tools, the statistics); what it keeps besides the call - the open menu, the pin, the raised hand, the reactions, the controls that
//! fade - is `call_ui.rs`'s. The start page, the lobby and a room's page are `ui_home.rs`'s, with one row at the top. The search and
//! command bar stands in the row of the start page and of a room.
//! The system's BACK reaches the app as Escape (`ui_frame::back_step`): what lies over the page shuts, then a
//! screen leads one step back; a call is left with Leave. `AZMEET_FORM=phone` asks for the phone's
//! layout on a desktop, and the scenario ops (`e2e_ops.rs`: sample rooms, a demo call and what goes on in it) let one scenario file
//! run on both.
//!
//! Links go out and come in through `share.rs`: a room's link button says "Copy link" on a desktop
//! and "Share link" on a phone (the system's share sheet); the system opens `azlin://meet/<room>`
//! links in the app (the manifest declares the scheme with the host `meet`, the open handler checks
//! the host once more) and the room's view or its waiting room opens, but a call is never left for
//! a link.
//!
//! The start screen: "New meeting" mints a room (its id and invite secret made here, registered
//! with the server), "Schedule" one with a start and an end, "New chat room" one that is kept
//! between calls; "Join with a link or a code" looks one up - a link joins, a code knocks and
//! waits for a member to let this device in. A room opens in the room view, its
//! chat, its members with their safety codes, and "Join call". A meeting opens in the waiting room
//! first (`ui.rs`): the camera preview, the switches, the devices, the name, the meeting's code,
//! link and times, who is in the call already, and "Start meeting" / "Join now" / "Ask to join".
//! Only then does the app announce its signed iroh ticket to the room every sixth of the
//! server's peer TTL (20 seconds), read everyone else's every 2 seconds, keep the tickets a
//! member signed, and dial the peers whose endpoint id is higher than its own. `--screen waiting`
//! opens a new meeting's waiting room (a preview of one when no meeting server answers); with
//! `--shot <png>` that is a screenshot. Every HTTP request runs on an azul `Thread` and resumes on
//! the UI thread, so no callback waits on the network.
//!
//! Two settings say where AzMeet connects, both in Settings > Meetings and both changeable only
//! outside a meeting. The start screen shows neither; it only says when the meetings service
//! cannot be used ("Connection settings" opens them).
//! - The meetings service (the meet Worker): rooms, members, room keys, the schedule, the chat as
//!   ciphertext and the iroh tickets of a call. `--worker` (this run only), else the one saved
//!   last time, else the shared Azlin config's (azlin-appkit `azlin_config`: `AZMEET_WORKER`, else
//!   `endpoints.meet` of the config file `AZLIN_CONFIG` names, else of `~/.azlin/config.json`),
//!   else one built in at build time, else the config profile's (`local`, the default: the local
//!   stack's `http://127.0.0.1:8790`; `production` names none yet) - and nothing else: with none,
//!   the settings ask for one. A new address is used for every request from Enter or leaving the
//!   field on, checked with `GET /health`, and saved once it answers.
//! - The iroh relay, which carries a connection only when two peers cannot reach each other
//!   directly: "Default" (n0's public relays), "Azlin" (`rooms::AZLIN_RELAY`) or "Custom" (a
//!   company's own, by its address). `--relay` (this run only), else the one picked in the
//!   settings, else the shared config's (`AZMEET_RELAY`, `endpoints.relay`; Azlin's relay for
//!   Azlin's trial and production profiles), else none for a meetings service on this computer
//!   and n0's for any other. "No relay" is not offered: `--relay off` is for tests. A new relay
//!   binds the iroh endpoint anew.
//!
//! The sound check (`soundcheck.rs`), in the waiting room and in Settings > Audio & Video: "Test
//! speakers" plays a short chime, "Record a test clip" records three seconds of the microphone
//! and plays them back, on the playout thread's own sink. stdout says `AZMEET_SOUND_CHECK
//! <speakers|recording|playing|ended <outcome>>`.
//!
//! Settings: the gear at the top right of every screen (or Mod+,) opens azlin-appkit's settings
//! page, the one every Azlin app shares (AzMail's File > Options): AzMeet's Audio & Video (the
//! devices, mirror my video, the video quality), Meetings (the name, joining with the microphone
//! or the camera off) and Recording, then the kit's Appearance, Data, Shortcuts and About.
//!
//! Files (see `store.rs`): in the Azlin data tree (azlin-appkit's data root: `--data-dir`,
//! `AZLIN_DATA`, else `<data dir>/Azlin`), `meet/settings.json` keeps the app theme and mode and
//! AzMeet's settings (the kit writes it: `AZMEET_SETTINGS_SAVED`); `meet/rooms.json` the rooms
//! this device is in (their invite secrets sealed with this device's key); each meeting has a
//! folder `meet/<meeting>/` with `meeting.json` (its link, server, when this side joined, who was
//! there) and `chat.jsonl` (the chat as read here, one message per line: the user's own record of
//! it). Every write runs on an azul Thread through azlin-storage's `LocalDrive`; stdout says
//! `AZMEET_SAVED <key>` for each. The meeting server keeps the chat history only as ciphertext.
//!
//! Video (see `video_wire.rs`): each captured camera or screen frame, in every rendition someone
//! shows, goes through an H.264 `VideoEncoder` where one works (VideoToolbox on Apple; found out at start by encoding a
//! test frame and decoding it back), else it is JPEG-encoded; the window says which ("Video:
//! H.264 (VideoToolbox)" / "Video: JPEG (no encoder)"). H.264 packets go to every peer that
//! decodes H.264 as reliable, ordered iroh messages, since a P-frame needs every packet since the
//! last keyframe; JPEG frames go to the others on the latest-wins frame path. Each peer's tracks
//! have their own `VideoDecoder`: after a missing packet it decodes nothing until the next
//! keyframe and asks the sender for one, which the sender forces (at most twice a second, and
//! every 3 seconds anyway, and for every new peer). A peer whose link falls 24 packets behind is
//! paused and resumes at a keyframe.
//!
//! Audio (see `audio.rs`): the microphone's chunks are cut into 20 ms mono 16-bit PCM packets and
//! sent on their own track, three packets to a frame (iroh frames are latest-wins, so a skipped
//! frame loses nothing). Each peer's packets go into its own jitter buffer, which a playout thread
//! drains every 20 ms into that peer's `AudioSink`; the UI thread only pushes packets. Mute and
//! deafen travel as a two-byte control message and show in the people list ("Ben · connected ·
//! muted"). Leave disconnects every peer, stops announcing, removes this participant from the
//! room on the meeting server, and returns to the start screen.
//!
//! Rooms of three and more (see `routes.rs`): every participant sends everyone a small report (a
//! `ConnectionSync`: its uplink, estimated from iroh's path statistics, how stable it is, and the
//! tiles it shows) on connect, on every change and every 2 seconds. Every side feeds the same
//! reports to `IrohLoadBalancer` and gets the same plan: up to the mesh cap everyone sends to
//! everyone; above it the best-connected peers form the backbone, and every other participant
//! uploads its media once, to its backbone parent, which passes it on (audio frames, video
//! packets, and the keyframe requests and acknowledgements that travel back toward the origin).
//! Each tile asks for the rendition its role and laid-out height need (`IrohTileRole`: grid tile,
//! stage, thumbnail); a sender encodes the smallest and the largest rendition asked for, one encoder
//! each, and nothing nobody shows. The network panel shows the plan, the routes, this side's report
//! and one line per peer.
//!
//! Chat (`chatroom.rs`): a room's chat is kept by the meeting server as ciphertext, read every 2
//! seconds while the room is open (in a call or the room view) and every 15 seconds otherwise
//! (the unread counts of "Your rooms"). stdout, for scripts: `AZMEET_CHAT <name>: <text>` per
//! message from someone else, `AZMEET_KEY <room> epoch=<n> key=<id> members=<n> by=<who>` for
//! every room key made or taken, `AZMEET_MEMBER <room> <joined|left|knocking> <name> <safety
//! code>`, `AZMEET_HISTORY <room> <n>` once a room's history is read, `AZMEET_IDENTITY <device>
//! <keyring|file|session>` and `AZMEET_SAFETY <code>` once this device's identity is loaded.
//!
//! Switches (`args.rs`, `--help` lists them): each AzMeet switch also reads its `AZMEET_*`
//! environment variable when it is not given (`1` for a switch without a value), so older scripts
//! keep working; the switch wins.
//! - `--worker <url>` (`AZMEET_WORKER`): the meetings service, e.g. `http://127.0.0.1:8790` (the
//!   local stack's `wrangler dev`). `--worker` wins over the one saved in the settings; the
//!   variable and the shared config only count when none was saved. Else the `PRODUCTION_WORKER`
//!   constant, set at build time with `AZMEET_DEFAULT_WORKER=<url>`, else the config profile's
//!   address, else none: the settings ask for one. A headless run (`AZ_BACKEND=headless`)
//!   keeps no files unless it is given a data root (`--data-dir`, `AZLIN_DATA`), so without one
//!   nothing saved outranks the configuration there.
//! - `--identity-file <path>` (only as a switch): keep this device's seed in that file
//!   (made with mode 0600) instead of the system keyring - for tests (a headless run's keyring
//!   lives in memory) and unattended machines.
//! - `--starts-at <time>` / `--ends-at <time>` (`AZMEET_STARTS_AT`, `AZMEET_ENDS_AT`, RFC 3339):
//!   with `--autocreate`, the meeting's times.
//! - `--chat-room` (`AZMEET_CHAT_ROOM=1`): with `--autocreate`, a chat room instead of a meeting,
//!   opened in the room view; `--open <link>` (`AZMEET_OPEN`): open that room's view at start
//!   (joining it when this device is not in it yet).
//! - `--name <name>` (`AZMEET_NAME`, under the name typed last time): the name others see
//!   (default: `$USER`).
//! - `--autocreate` (`AZMEET_AUTOCREATE=1`): create a meeting at start, enter it without the
//!   waiting room and print `AZMEET_LINK <link>` on stdout (`--screen call` does the same;
//!   `--screen waiting` stops in the new meeting's waiting room, or in a preview of one when no
//!   meeting server answers).
//! - `--join <link>` (`AZMEET_JOIN`): join that meeting at start, without the waiting room. When AzMeet is open already, its window
//!   opens the meeting's waiting room (`wish.rs`).
//! - `--waiting-room` (`AZMEET_WAITING_ROOM=1`): with `--join` / `--autocreate`, stop in the
//!   waiting room (stdout `AZMEET_WAITING <link>`) until "Join now" / "Start meeting" is clicked.
//! - `--relay <off|default|azlin|url>` (`AZMEET_RELAY`): this run's relay, over the one picked in
//!   the settings and the shared config file's `endpoints.relay` (the local stack names its
//!   `iroh-relay --dev` there; Azlin's trial and production profiles name Azlin's relay); with
//!   none of them, off for a meetings service on this machine and the public iroh relays
//!   otherwise. `off` is for tests: the settings do not offer it.
//! - `--relay-only` (`AZMEET_RELAY_ONLY=1`): never a direct path - no UDP socket, no hole
//!   punching, every packet through the relay (`IrohConfig::with_relay_only`); stderr says
//!   `relay only` with the endpoint, the statistics say `relayed` per peer.
//! - `--test-tone` (`AZMEET_TEST_TONE=1`): a 440 Hz tone replaces the microphone, which starts
//!   unmuted.
//! - `--no-echo-cancel` (`AZMEET_ECHO_CANCEL=0`): send the microphone as it is (with headphones);
//!   by default, while received audio plays on a device, the echo of what plays is cancelled from
//!   the microphone (`EchoCanceller`).
//! - `--test-pattern` (`AZMEET_TEST_PATTERN=1`): moving colour bars replace the camera (and the
//!   screen share), the camera starts on, and a "Drop a video packet" button drops the next packet
//!   before it leaves.
//! - `--video-codec jpeg` (`AZMEET_VIDEO_CODEC=jpeg`): send JPEG even where H.264 works.
//! - `--mesh-cap <n>` (`AZMEET_MESH_CAP`): rooms of up to n people send everything directly
//!   (default 4; the design's value is 8).
//! - `--uplink-kbps <kbit/s>` (`AZMEET_UPLINK_KBPS`): report this uplink instead of the estimate.
//! - `--no-forward` (`AZMEET_NO_FORWARD=1`): never forward other people's media; `--on-battery`
//!   (`AZMEET_ON_BATTERY=1`): report running on battery (either ranks this side last for the
//!   backbone).
//! - `--layout speaker` (`AZMEET_LAYOUT`) and `--stage <name>` (`AZMEET_STAGE`): start in speaker
//!   view with that participant pinned to the stage (else the active speaker, else the first); the
//!   controls switch between the gallery and the speaker view.
//! - `--panel <people|chat|statistics|closed>` (`AZMEET_PANEL`): what the side panel shows at
//!   start (the scripts open the statistics, whose lines they read).
//! - `AZ_BACKEND=headless` or `AZUL_HEADLESS=1` (the engine's, no switch): no audio device, camera or screen is
//!   opened: the microphone is the tone (muted until switched on, unless `--test-tone`), received
//!   audio is counted, not played, and the camera and the screen share are test patterns (off until
//!   switched on, unless `--test-pattern`).
//!
//! The code by concern: this file holds the state, the window's snapshot, the link's events and
//! the start; the call's audio (`call_audio.rs`), video (`call_video.rs`) and forwarding
//! (`forwarding.rs`), the meetings service's requests (`service.rs`), Settings > Meetings'
//! connection (`connection.rs`), the data tree (`data_tree.rs`), this device's identity
//! (`device_identity.rs`), the room view (`room_view.rs`), the other controls (`controls.rs`),
//! direct calls (`direct_call.rs`) and chat over the peers (`peer_chat.rs`) are modules of their
//! own that read this one with `use super::*`.

/// What the item is called that starts AzMeet at login (Settings, General).
pub(crate) const LOGIN_ITEM: azul_appkit::login_item::Names =
    azul_appkit::login_item::Names { label: "io.azlin.meet", entry: "io.azlin.meet", script: "AzMeet" };
/// What AzMeet's About says (azlin-appkit's facts, azul's AboutDialog shows them).
pub(crate) const ABOUT: azul_appkit::AboutInfo = azul_appkit::AboutInfo {
    name: "AzMeet",
    version: env!("CARGO_PKG_VERSION"),
    summary: "Video meetings and chat rooms over azul.iroh, end-to-end encrypted: camera, screen \
              sharing, the people and a chat the meeting server cannot read; each meeting's \
              record and chat are files in the Azlin data tree.",
    license: "MIT",
    app_folder: store::APP_FOLDER,
};

mod alerts;
mod args;
mod call_layout;
mod call_ui;
mod audio;
mod azlin_relay;
mod audio_probe;
mod chat_link;
mod code_blocks;
mod direct;
mod direct_call;
mod identity;
mod ids;
mod jpeg_size;
/// A room's invite key from the invite secret of its link (CRYPTO.md section 4); public, since
/// AzCalendar's meeting links are made with it too (it includes the file: `azlin-room-core`'s).
pub use azul_room_core::invite;
// The sealed rooms AzMeet shares with AzChat (`azlin-room-core`): the device identity and the room
// keys, the room state machine and the records the peers exchange, the message text limit and the
// list of this device's rooms. The modules keep the names the rest of AzMeet reads them by.
pub(crate) use azul_room_core::{
    chatroom, crypto,
    posting::{Standing, WayOut},
    roomlist,
};
mod keys;
mod l10n;
#[cfg(test)]
mod l10n_tests;
mod pace;
mod peer_chat;
mod device_state;
mod nav;
mod notes;
mod rate;
mod reachable;
mod relays;
mod rooms;
mod routes;
mod sample_de;
mod sample_picture;
mod share;
mod speaker;
mod soundcheck;
mod record;
mod record_run;
mod record_tape;
mod store;
mod tiles;
mod times;
mod transcribe;
mod transcript;
mod ui;
mod ui_call;
mod ui_frame;
mod ui_home;
mod ui_panels;
mod ui_parts;
mod ui_record;
mod ui_transcribe;
mod video_wire;
mod watch;
mod wish;
mod write_notes;
// The app by concern (each reads the crate root with `use super::*`).
mod call_audio;
mod call_proof;
mod call_video;
mod closing;
mod connection;
mod controls;
mod commands;
mod data_tree;
mod device_identity;
mod e2e_ops;
mod forwarding;
mod room_view;
mod service;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

use azul::{
    audio::{
        AudioConfig, AudioDecoder, AudioDeviceList, AudioDeviceListResult, AudioEncoder,
        AudioFrame, AudioSink, EchoCanceller,
    },
    callbacks::{CallbackInfo, TimerCallbackInfo, TimerCallbackReturn, UpdateImageType},
    css::{DarkLightMode, LogicalSize},
    dom::{Callback, ClipboardContent, DomNodeId, NodeId, VirtualKeyCode},
    error::{
        HttpError, KeyringResult, ResultRawImageDecodeImageError, ResultU8VecEncodeImageError,
    },
    file::FilePath,
    http::{HttpGetResult, HttpMethod, HttpRequestConfig},
    image::{ImageRef, RawImage, RawImageData, RawImageFormat},
    iroh::{
        IrohConfig, IrohEndpoint, IrohEvent, IrohEventKind, IrohLoadBalancer, IrohPeerCapacity,
        IrohRelayMode, IrohTileRole,
    },
    json::Json,
    misc::{Capability, PermissionState, SettingsOpened},
    option::{OptionDarkLightMode, OptionKeyringResult, OptionString},
    prelude::*,
    str::String as AzString,
    task::{Thread, ThreadId, ThreadReceiver, ThreadSender, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    url::Url,
    vec::{F32Vec, StyledTextRunVec, U8Vec, U8VecRef},
    video::{VideoDecoder, VideoEncoder, VideoFrame},
    widgets::{
        CheckBoxState, ConsumerFrame, FrameConsumer, LevelMeter, LevelMeterThrottle,
        OnTextInputReturn, SegmentedState, TextInput, TextInputState, TextInputValid,
    },
    window::{PlatformCapability, WindowDecorations},
};
use azul_appkit::{
    azlin_config,
    l10n::{t, t_args, t_text, Arg, Phrase, Text},
    said,
    ui as kit,
};
use identity::Describe;
use rooms::{Dialed, PeerRecord, Relay, RoomKey};
use video_wire::{Codec, Control, Message};
use self::{call_audio::*, call_video::*, connection::*, controls::*, data_tree::*, device_identity::*, forwarding::*, room_view::*, service::*};

/// The protocol name, the wire version of the sealed records (`chatroom::WIRE_VERSION_V2`): a peer of
/// an older version cannot connect, and is not downgraded to. A peer of `azmeet/4` does not know the
/// chat's history lists, and a peer of `azmeet/5` seals room keys to X25519 and signs with Ed25519
/// only, where this version seals to suite 3 and signs with signature sets (CRYPTO.md section 12).
const ALPN: &str = "azmeet/6";
const CAMERA_TRACK: u32 = 1;
const SCREEN_TRACK: u32 = 2;
/// The audio track: 20 ms Opus or PCM packets, three to a frame (`audio.rs`).
const AUDIO_TRACK: u32 = 3;
/// The rate the microphone (or the test tone) is asked for.
const MIC_RATE: u32 = 48_000;
/// How long after it played an echo can still reach the microphone (ms): the output's and the
/// input's buffers, a laptop's speaker to its microphone, the room.
const ECHO_TAIL_MS: u32 = 300;
const TONE_HZ: f32 = 440.0;
const FEED_W: u32 = 320;
const FEED_H: u32 = 180;
/// The size of the test pattern's still in the own tile and the waiting room's preview.
const PATTERN_STILL: (u32, u32) = (640, 360);
/// The pixel format video travels in: NV12 (4:2:0 YCbCr in two planes, the
/// camera's own format), which the H.264 encoder takes and the decoder gives
/// without a conversion, and which a tile shows through the GPU's YUV shader
/// (or the CPU rasterizer's fused convert of the rows it paints). The real
/// matrix and range travel with every frame (`VideoFrame::format`).
const VIDEO_FORMAT: RawImageFormat = RawImageFormat::NV12Rec709Video;
const JPEG_QUALITY: u8 = 75;
/// The H.264 encoder's target bitrate for the 320x180 probe frame (renditions use
/// `IrohLoadBalancer::rendition_kbps`).
const VIDEO_KBPS: u32 = 400;
/// Audio one participant sends one peer (kbit/s): 48 kHz 16-bit PCM, every packet sent three
/// times.
const AUDIO_KBPS: u64 = 2304;
/// What the camera and the screen tracks are called in the window, by `track_slot`.
const SOURCES: [&str; 2] = ["camera", "screen"];
/// How often the statistics are gathered (and the report re-sent, and the plan re-made).
const STATS_EVERY_MS: u64 = 2000;

/// The meetings service when nothing else names one: the deployed `meet` Worker (azul-apps
/// `cf-workers/meet/README.md`, "Deploy"), baked in at build time with
/// `AZMEET_DEFAULT_WORKER=https://...`. Empty means none: the shared Azlin config's profile
/// names one, else the settings ask for one.
const PRODUCTION_WORKER: &str = match option_env!("AZMEET_DEFAULT_WORKER") {
    Some(url) => url,
    None => "",
};
/// How often a participant in a room reads the peers list.
const ROOM_POLL_MS: u64 = 2000;
/// Polls between two announcements until the Worker says its peer TTL (then a sixth of it).
const REANNOUNCE_POLLS: u32 = 10;
/// Polls after which a request that never answered is given up.
const STUCK_REQUEST_POLLS: u32 = 8;
const HTTP_TIMEOUT_SECS: u64 = 5;
/// How often the chat rooms are looked at for a request to send (`chat_tick`).
const CHAT_TICK_MS: u64 = 250;
/// How often a room is read while it is open (a call, the room view), and otherwise (the unread
/// counts of the start screen).
const CHAT_OPEN_SYNC_MS: u64 = 2000;
const CHAT_IDLE_SYNC_MS: u64 = 15_000;
/// How often the start screen asks a meeting server that did not answer again by itself.
const SERVER_RETRY_MS: u64 = 10_000;
/// What a chat line says for a member whose name does not open (a key of AzMeet's resources).
const UNKNOWN_NAME: &str = "azmeet-someone";

/// One connected peer.
struct Remote {
    /// Connection handle on this endpoint.
    handle: u64,
    /// The peer's endpoint id.
    node_id: String,
    /// The peer's key in the routing plan (`routes::peer_key` of its endpoint id).
    key: u64,
    /// Which of the peer's tracks (camera, screen) have a tile.
    tracks: [bool; 2],
    /// Muted and deafened, from the peer's last control message; `None` until the first.
    state: Option<audio::PeerState>,
    /// Whether the peer decodes H.264, from its caps message; `None` until that arrives, and the
    /// peer gets JPEG until then.
    h264: Option<bool>,
    /// Whether the peer encodes H.264, from its caps message.
    encodes: Option<bool>,
    /// Whether the peer decodes Opus audio, from its caps message; `None` until that arrives,
    /// and everyone gets 16-bit PCM until every peer said yes.
    opus: Option<bool>,
    /// The peer's last `ConnectionSync`; the peer is part of the plan from its first one.
    sync: Option<routes::Sync>,
    /// Direct (else relayed) and the RTT in ms of the connection, from the last statistics.
    path: Option<(bool, f64)>,
    /// The laid-out height of the peer's camera and screen tiles, by `track_slot`.
    tile_height: [Option<f32>; 2],
    /// The same tiles' size in device pixels: what the decoders hand frames
    /// out at (scaled once, by the decoder, not by the renderer every paint).
    tile_px: [Option<(u32, u32)>; 2],
    /// Whether some of each tile shows in the window (`CallbackInfo::is_node_visible`): a tile
    /// scrolled out of the tiles pane, or in a minimized window, asks for no stream.
    tile_visible: [bool; 2],
    /// How far this side ran ahead of the peer on each of its own H.264 streams, by (track,
    /// rendition height).
    sent: BTreeMap<(u32, u16), video_wire::SendWindow>,
    /// The peer's video streams as they reach this side (to show, or to pass on), by (track,
    /// rendition height).
    received: BTreeMap<(u32, u16), VideoIn>,
    /// Whether the peer has heard which chat records of the call's room this side holds (it
    /// answers with the ones this side lacks: `peer_chat`).
    chat_have_sent: bool,
    /// It heard so a second time (`peer_chat::on_have`).
    chat_have_again: bool,
}

impl Remote {
    fn new(handle: u64, node_id: String) -> Self {
        Remote {
            handle,
            key: routes::peer_key(&node_id),
            node_id,
            tracks: [false; 2],
            state: None,
            h264: None,
            encodes: None,
            opus: None,
            sync: None,
            path: None,
            tile_height: [None; 2],
            tile_px: [None; 2],
            tile_visible: [true; 2],
            sent: BTreeMap::new(),
            received: BTreeMap::new(),
            chat_have_sent: false,
            chat_have_again: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// The start screen: "New meeting" and "Join with a link".
    Start,
    /// A new room or a link is being looked up.
    Opening,
    /// The room is found (or made): the waiting room shows it, nothing is announced yet.
    Waiting,
    /// In the room: announcing and polling.
    InRoom,
    /// The room is gone from the server; the peers already connected stay.
    Ended,
}

/// A participant's side of a meeting-server room.
struct RoomSession {
    worker: String,
    stage: Stage,
    join_text: String,
    /// This endpoint's id and ticket (the ticket arrives with the `Ready` event).
    node_id: String,
    ticket: String,
    room_id: String,
    code: String,
    link: String,
    copied: bool,
    /// The peers list of the last poll.
    peers: Vec<PeerRecord>,
    dialed: BTreeMap<String, Dialed>,
    polls: u32,
    announced_at: Option<u32>,
    /// When this side entered the call (a meeting or a direct call): the zero of the call report's times.
    entered_at: Option<std::time::Instant>,
    /// A request is in flight; `busy_polls` counts the polls it has been.
    busy: bool,
    busy_polls: u32,
    /// The last request failed and `MeetState::notice` says why.
    trouble: bool,
    /// Counts the meetings entered and left. A request carries the session it was sent in, and
    /// an answer from an earlier session (a meeting since left) is ignored.
    session: u32,
    /// The meeting server field as typed; `worker` takes it on Enter or when the field loses
    /// focus.
    server_text: String,
    /// Under the field: whether the meeting server answers.
    server_status: Text,
    /// The meeting server answered its last check.
    server_ok: bool,
    /// The meeting server has not answered the check of its address yet (at the start, or
    /// after a new address): the start screen says nothing about it meanwhile.
    server_pending: bool,
    /// Counts the checks of the meeting server; the answer to an older one is ignored.
    checks: u32,
    /// The person typed this address: it is saved once it answers. One from the profile, the configuration or the command line is not:
    /// saved, it would win over them for good.
    server_typed: bool,
    /// The person took the service out: no room asks its own service either.
    server_out: bool,
    /// Where the iroh endpoint relays (`relay_for`): `--relay`, the settings' choice, the shared
    /// config, else by the meetings service's host.
    relay: Relay,
    /// Settings > Meetings: the custom relay field as typed; `relay_custom` while "Custom" is
    /// picked and no address of it is used yet (the field shows, nothing is rebound);
    /// `relay_status` why what was typed is no relay address.
    relay_text: String,
    relay_custom: bool,
    relay_status: Text,
    /// The meeting the waiting room shows (`Stage::Waiting`), entered with "Join now".
    waiting: Option<RoomInfo>,
    /// Who is in the waiting room's meeting already (its peers list, read every poll while
    /// waiting, nothing announced); `None` until the first answer.
    waiting_people: Option<Vec<String>>,
    /// A read of that list is in flight; `waiting_polls` counts the polls it has been.
    waiting_busy: bool,
    waiting_polls: u32,
    /// The waiting room is a preview: `--screen waiting` with no meeting server answering (a
    /// screenshot's), so its meeting exists only here and "Join now" says so.
    preview: bool,
    /// The meeting being opened or waited for was made by this side ("New meeting"), not looked
    /// up: the waiting room says "Start meeting".
    created: bool,
    /// The meeting being opened is entered at once, without the waiting room (`AZMEET_JOIN`,
    /// `AZMEET_AUTOCREATE`, `--screen call`: scripts).
    straight_in: bool,
    /// The invite secret of the link being looked up (its `#` fragment); `None` for a code, which
    /// knocks.
    join_secret: Option<String>,
    /// How the person enters, as the link that was opened said (`rooms::LinkEntry`).
    /// The room it was opened for stands beside it: in any other meeting the words say nothing.
    entry: Option<(String, rooms::LinkEntry)>,
    /// The room being made ("New meeting", "Schedule", "New chat room"): what `POST /rooms`
    /// registers.
    minting: Option<Minting>,
    /// The waiting room's knock went out ("Ask to join"): the meeting is entered once a member lets
    /// this device in.
    asked: bool,
    /// Polls between two announcements: a sixth of the Worker's peer TTL once it said it.
    reannounce_polls: u32,
    /// When (`wall_ms`) the meeting server was checked last, for the start screen's own retries.
    checked_at: u64,
    /// The start screen's "Schedule" form: the start (local time, `YYYY-MM-DD HH:MM`) and the
    /// minutes.
    schedule_start: String,
    schedule_minutes: String,
    /// The call is a direct one (`direct_call.rs`): no room on the meetings service, nothing
    /// announced, polled or left there.
    direct: bool,
}

/// A room this side is making: its invite (the id and the secret made here, CRYPTO.md section 4),
/// its kind and its times (RFC 3339, as sent).
struct Minting {
    invite: crypto::Invite,
    kind: chatroom::RoomKind,
    times: Option<(String, String)>,
}

impl RoomSession {
    fn new(worker: String, relay: Relay) -> Self {
        RoomSession {
            waiting: None,
            waiting_people: None,
            waiting_busy: false,
            waiting_polls: 0,
            preview: false,
            created: false,
            straight_in: false,
            join_secret: None,
            entry: None,
            minting: None,
            asked: false,
            reannounce_polls: REANNOUNCE_POLLS,
            checked_at: 0,
            schedule_start: String::new(),
            schedule_minutes: String::from("60"),
            session: 0,
            server_text: worker.clone(),
            relay_text: match rooms::RelayChoice::of(&relay) {
                Some(rooms::RelayChoice::Custom) => match &relay {
                    Relay::Custom(url) => url.clone(),
                    _ => String::new(),
                },
                _ => String::new(),
            },
            relay_custom: false,
            relay_status: Text::default(),
            server_status: Text::default(),
            server_ok: false,
            server_pending: false,
            checks: 0,
            server_typed: false,
            server_out: false,
            relay,
            worker,
            stage: Stage::Start,
            join_text: String::new(),
            node_id: String::new(),
            ticket: String::new(),
            room_id: String::new(),
            code: String::new(),
            link: String::new(),
            copied: false,
            peers: Vec::new(),
            dialed: BTreeMap::new(),
            polls: 0,
            announced_at: None,
            entered_at: None,
            busy: false,
            busy_polls: 0,
            trouble: false,
            direct: false,
        }
    }

    /// Into a direct call: the call screen, with no room of the meetings service behind it.
    fn enter_direct(&mut self) {
        self.session = self.session.wrapping_add(1);
        self.stage = Stage::InRoom;
        self.direct = true;
        self.waiting = None;
        self.close_waiting();
        self.straight_in = false;
        self.room_id.clear();
        self.code.clear();
        self.link.clear();
        self.copied = false;
        self.peers.clear();
        self.dialed.clear();
        self.polls = 0;
        self.announced_at = None;
        self.entered_at = Some(std::time::Instant::now());
        self.busy = false;
    }

    fn enter(&mut self, found: RoomInfo) {
        self.session = self.session.wrapping_add(1);
        self.stage = Stage::InRoom;
        self.waiting = None;
        self.close_waiting();
        self.straight_in = false;
        self.link = found.share_link();
        self.room_id = found.room;
        self.code = found.code;
        self.copied = false;
        self.peers.clear();
        self.dialed.clear();
        self.polls = 0;
        self.announced_at = None;
        self.entered_at = Some(std::time::Instant::now());
    }

    fn leave(&mut self) {
        self.session = self.session.wrapping_add(1);
        self.stage = Stage::Start;
        self.direct = false;
        self.waiting = None;
        self.close_waiting();
        self.created = false;
        self.straight_in = false;
        self.minting = None;
        self.join_secret = None;
        self.entry = None;
        self.room_id.clear();
        self.code.clear();
        self.link.clear();
        self.peers.clear();
        self.dialed.clear();
        self.announced_at = None;
        self.busy = false;
    }

    /// The words of `link` are kept for its room, in the place of an earlier link's. A code names no room yet and says nothing.
    fn keep_entry(&mut self, link: &rooms::RoomLink) {
        self.entry = match &link.key {
            RoomKey::Id(id) => Some((id.clone(), link.entry.clone())),
            RoomKey::Code(_) => None,
        };
    }

    /// How the person enters meeting `room`, as the link that was opened for it said; nothing for any other meeting.
    fn entry_for(&self, room: &str) -> rooms::LinkEntry {
        self.entry.as_ref().filter(|(id, _)| id == room && !self.direct).map(|(_, entry)| entry.clone()).unwrap_or_default()
    }

    /// The waiting room is left (joined, Back, or the meeting left): who was in its meeting is
    /// forgotten, and a read of that still in flight is not waited for.
    fn close_waiting(&mut self) {
        self.waiting_people = None;
        self.waiting_busy = false;
        self.waiting_polls = 0;
        self.preview = false;
        self.asked = false;
    }

    /// In the waiting room: a read of its meeting's peers list (who is in it already), nothing
    /// announced; one at a time, a stuck one given up after `STUCK_REQUEST_POLLS`. None for a
    /// preview, whose meeting no server knows.
    fn waiting_job(&mut self) -> Option<HttpJob> {
        if self.stage != Stage::Waiting || self.preview || self.waiting.is_none() {
            return None;
        }
        if self.waiting_busy {
            self.waiting_polls += 1;
            if self.waiting_polls < STUCK_REQUEST_POLLS {
                return None;
            }
        }
        self.waiting_busy = true;
        self.waiting_polls = 0;
        Some(HttpJob::waiting_peers(self))
    }

    /// The announcement to send right away, when the ticket is already known and this device is a
    /// member of the room (`signer`: its identity and the server's time; the Worker takes a signed
    /// announcement from a member only).
    fn first_job(&mut self, signer: Option<(&crypto::Identity, u64)>) -> Option<HttpJob> {
        let (me, ts) = signer?;
        if self.stage != Stage::InRoom || self.busy || self.ticket.is_empty() {
            return None;
        }
        self.busy = true;
        self.busy_polls = 0;
        self.announced_at = Some(self.polls);
        Some(HttpJob::announce(self, me, ts))
    }

    /// What this poll sends: an announcement when one is due and this device can sign one (it is
    /// a member), else a read of the peers list; in the waiting room only that read
    /// (`waiting_job`).
    fn next_job(&mut self, signer: Option<(&crypto::Identity, u64)>) -> Option<HttpJob> {
        if self.stage == Stage::Waiting {
            return self.waiting_job();
        }
        if self.direct {
            return None;
        }
        if self.stage != Stage::InRoom {
            return None;
        }
        self.polls = self.polls.wrapping_add(1);
        if self.busy {
            self.busy_polls += 1;
            if self.busy_polls < STUCK_REQUEST_POLLS {
                return None;
            }
            self.busy = false;
        }
        if self.ticket.is_empty() {
            return None;
        }
        let polls = self.polls;
        let every = self.reannounce_polls.max(1);
        let due = self
            .announced_at
            .is_none_or(|at| polls.wrapping_sub(at) >= every);
        self.busy = true;
        self.busy_polls = 0;
        match signer {
            Some((me, ts)) if due => {
                self.announced_at = Some(polls);
                Some(HttpJob::announce(self, me, ts))
            }
            _ => Some(HttpJob::poll(self)),
        }
    }
}

/// A pending connection: a peer dialed this side before its signed announcement was read here
/// (CRYPTO.md section 10). Nothing is sent to it, nothing it sends is taken, until a read of the
/// peers list confirms it; it is dropped after `PENDING_POLLS` reads that do not.
struct Pending {
    handle: u64,
    node_id: String,
    polls: u32,
    /// What it said meanwhile about itself (its capabilities, its report, its call state): a peer
    /// says each once, when it took the connection, so dropping them leaves this side sending it
    /// only audio and never learning what it decodes. Replayed when it is confirmed.
    held: Vec<Vec<u8>>,
}

/// Reads of the peers list a pending connection may wait for its announcement.
const PENDING_POLLS: u32 = 3;

/// The messages a pending connection's [`Pending::held`] keeps (the newest).
const PENDING_HELD: usize = 32;

struct MeetState {
    name: String,
    endpoint: Option<IrohEndpoint>,
    /// How the endpoint is bound late (`connection::ensure_endpoint`): with the local network or without, and the tries a platform that
    /// was not ready yet has cost.
    late_bind: connection::LateBind,
    /// Whether Azlin's own relay answers, for the settings.
    azlin_relay: azlin_relay::Looked,
    remotes: Vec<Remote>,
    /// Connections waiting for their signed announcement (`Pending`).
    pending: Vec<Pending>,
    link_status: String,
    /// One line under the header: what the meeting server said, what a room needs.
    /// The line under the tabs: said in the language of the layout pass that shows it, so a language
    /// changed while it stands (or set before the window had one) shows in its words.
    notice: Text,
    /// The state of the search and command bar.
    bar: azul_appkit::command_bar::BarState,
    /// Commands the bar ran, waiting for the timer that runs them (`commands.rs`).
    queued_commands: Vec<commands::Queued>,
    /// The rooms the bar's last search found (their ids, in the order of the list) and the one shown, if any: Enter shows the next.
    search_hits: Vec<String>,
    search_shown: Option<usize>,
    /// When (`now_ms`) the statistics were gathered last.
    stats_at_ms: u64,
    /// The statistics text the overlay showed last: the window changes for the statistics only
    /// while the overlay is open and its text moved.
    stats_shown: Vec<String>,
    /// How often the pump runs (`pace.rs`).
    pace: pace::PumpPace,
    mic_on: bool,
    cam_on: bool,
    screen_on: bool,
    mic_level: f32,
    /// When the level meter may move: at most every `METER_INTERVAL_MS`, not with every 20 ms
    /// audio chunk, and by half a percent or more (azul's `LevelMeterThrottle`).
    meter: LevelMeterThrottle,
    meter_bar: Option<DomNodeId>,
    mics: Vec<String>,
    speakers: Vec<String>,
    devices_requested: bool,
    /// The meeting server, the start screen's form, the waiting room and the call: there once the
    /// window is up (`start`).
    room: Option<RoomSession>,
    /// This participant hears nobody: received audio is dropped.
    deafened: bool,
    /// The link of a meeting switched the sound off (`rooms::LinkEntry`): the next meeting has it again.
    deafened_by_link: bool,
    /// The microphone is the test tone (`AZMEET_TEST_TONE=1`, and every headless run).
    tone_mic: bool,
    /// What this side saw of the peers' media, for the call report a proof run asks for.
    proof: call_proof::Proof,
    /// The tone while the microphone is on, and when it started.
    tone: Option<(audio::ToneSource, std::time::Instant)>,
    packetizer: audio::Packetizer,
    /// This side's Opus encoder, opened with the first audio sent at a rate (mono): the rate it
    /// was opened for, and the encoder (`None` where it does not open; not asked again at that
    /// rate).
    opus_out: Option<(u32, Option<AudioEncoder>)>,
    /// Numbers this side's Opus packets and puts three in a frame.
    opus_framer: audio::OpusFramer,
    /// The codec this side's audio went out in last (`audio::CODEC_OPUS` / `CODEC_PCM16`).
    audio_codec_out: Option<u8>,
    /// This machine decodes Opus (an `AudioDecoder` opens here): said in the caps.
    decodes_opus: bool,
    /// Each peer's Opus decoder and which of its packets were decoded, by origin key.
    opus_in: BTreeMap<u64, (AudioDecoder, audio::OpusOrder)>,
    /// The codec of each origin's last audio frame: a change starts its jitter buffer over (the
    /// two codecs number their packets apart).
    audio_codec_in: BTreeMap<u64, u8>,
    /// Received audio, shared with the playout thread; started with the first packet.
    playout: Option<Arc<Mutex<Playout>>>,
    /// Received audio may be played on a device (false in a headless run).
    play_audio: bool,
    /// This participant's clock for the video rules (keyframe spacing, keyframe requests).
    clock: std::time::Instant,
    /// What this machine does with H.264 (`probe_video`); the encoder turns to `Err` when it stops
    /// working.
    video: VideoSupport,
    /// The sending side of this side's video, one per (track, rendition height).
    video_out: BTreeMap<(u32, u16), VideoOut>,
    /// The camera and the screen share are test patterns (`AZMEET_TEST_PATTERN=1`, and every
    /// headless run).
    pattern_video: bool,
    /// The system refused the camera (a runtime permission on a phone, a privacy switch on a
    /// desktop): the camera tile says so instead of showing a black box.
    camera_denied: bool,
    /// The system refused the microphone: the level meter says so instead of sitting at zero.
    mic_denied: bool,
    /// When it was switched on and heard last (`device_state.rs`).
    mic_clock: device_state::DeviceClock,
    /// The same of the camera and its pictures.
    cam_clock: device_state::DeviceClock,
    /// A still of the test pattern, made once with `pattern_video`: the own camera tile and the
    /// waiting room's preview show it as a camera would show its picture.
    pattern_still: Option<ImageRef>,
    /// When each test pattern's next frame is due, by `track_slot`.
    pattern_clocks: [video_wire::PatternClock; 2],
    /// Shows the "Drop a video packet" button (`AZMEET_TEST_PATTERN=1`).
    video_debug: bool,
    /// The renditions whose next packet is dropped instead of sent (the button).
    drop_video: BTreeSet<(u32, u16)>,
    /// This participant's key in the routing plan (`routes::peer_key` of its endpoint id).
    me: u64,
    /// Rooms of up to this many people send everything directly (`AZMEET_MESH_CAP`).
    mesh_cap: u32,
    /// The uplink and stability this side reports.
    capacity: routes::CapacityEstimator,
    /// Never forward other people's media (`AZMEET_NO_FORWARD=1`).
    opted_out: bool,
    /// Report running on battery (`AZMEET_ON_BATTERY=1`).
    on_battery: bool,
    /// What this side last told the others (its `ConnectionSync`).
    sync: routes::Sync,
    /// Who sends whose media to whom, from everyone's reports.
    plan: routes::Plan,
    /// The plan before it, and when (the window's clock, ms) this one took its place
    /// (`forwarding::passes_on`).
    plan_before: routes::Plan,
    plan_since: u64,
    view: ViewMode,
    /// Who is on the stage in speaker view (`AZMEET_STAGE`); empty for the first by name.
    stage_name: String,
    /// Device pixels per logical pixel, from the window.
    scale: f32,
    /// What this side passes on for others.
    relay: Relaying,
    /// This device's identity (CRYPTO.md section 3): `None` until the keyring (or the identity
    /// file) answered; nothing is signed, sealed or joined before.
    identity: Option<crypto::Identity>,
    /// Where the identity's seed lives.
    identity_source: Option<identity::Source>,
    /// What the keyring was asked last (its answer arrives as a window event).
    keyring: Option<KeyringStep>,
    /// The keyrings of this app and the gate in front of them: closed at the start, opened by the person's "Unlock"
    /// (or by a start, a join or a link that needs the key, or the notes written by a provider). Until then
    /// the keyring is not asked.
    keyrings: azul_appkit::ai_page::AppKeyrings,
    /// The start's own steps (`--join`, `--autocreate`, `--open`) wait for the identity.
    autostart_due: bool,
    /// A link the system asked this app to open (`share::on_open`) before the identity was loaded:
    /// the start's steps open it first, once the identity is here.
    asked_link: Option<String>,
    /// "New meeting" (or a chat room) was asked for before the identity was loaded: it is made once the identity is here.
    asked_new: Option<AskedNew>,
    /// Every room this device is in, and the one being looked at, by room id (`chatroom.rs`):
    /// its members, keys and the chat, ciphertext on the meeting server.
    chats: BTreeMap<String, chatroom::ChatRoom>,
    /// `meet/rooms.json` as this device knows it (`roomlist.rs`).
    index: roomlist::RoomIndex,
    /// The room the room view shows; `None` outside it.
    open_room: Option<String>,
    /// The open room view's presence on its room's rendezvous, for its chat between calls
    /// (`chat_link.rs`); how many links were opened (an answer for an earlier one is ignored).
    chat_link: Option<chat_link::ChatLink>,
    chat_links_opened: u32,
    /// The connections that carry one room's chat and nothing else (a room view's, a viewer of
    /// the call's room), and the ones waiting for their device's announcement to be read.
    chat_conns: Vec<chat_link::ChatConn>,
    chat_pending: Vec<(u64, String)>,
    /// The devices that may connect for a room's chat: their endpoint ids, with the room.
    chat_known: BTreeMap<String, String>,
    /// Rooms whose chat-only announcement leaves their rendezvous with the next tick, each with
    /// the time its leave is signed at.
    chat_leaving: Vec<(String, u64)>,
    /// The one request for all rooms (`watch.rs`).
    watch: watch::RoomsWatch,
    /// Direct calls: the screen, the call being made or coming in, the people in one, the recent
    /// calls (`direct.rs`, `direct_call.rs`).
    direct: direct::DirectState,
    /// What the peers' chat records changed, by room, until the pump shows it
    /// (`peer_chat::take_changes`).
    peer_chat: Vec<(String, chatroom::Changes)>,
    /// The room view's "Copy link" was clicked.
    room_copied: bool,
    /// The copy that the clipboard has not answered yet.
    copying: azul_appkit::copying::Copying<share::CopiedText>,
    /// Who is on the stage of the speaker view, from the levels of the audio each peer sends.
    speaker: speaker::ActiveSpeaker,
    /// What the call's side panel shows.
    panel: SidePanel,
    /// What is typed in the chat field and not sent, by room.
    chat_drafts: BTreeMap<String, String>,
    /// The room whose draft the live chat field holds (`chat_tick` sets the field when another room is on the screen).
    chat_field_room: Option<String>,
    /// Desktop or phone: `AZMEET_FORM`, else asked of the window.
    form: azul::widgets::FormFactor,
    /// The window's width at the last layout: what an event handler asks whether the window is a phone's.
    window_width: f32,
    /// What the call's window keeps besides the call: the open menu, the pin, the hand, the reactions (`call_ui.rs`).
    call: call_ui::CallUi,
    /// The microphones and speakers were listed.
    devices_listed: bool,
    /// The battery as the statistics show it, and when (`now_ms`) it was asked last.
    battery: Option<ui::BatteryView>,
    battery_at_ms: u64,
    /// This participant's azlin-appkit kit (`make_kit`): the settings page (open or not, its
    /// category) and `meet/settings.json` - the one copy of the settings, which the kit writes.
    kit: RefAny,
    /// This program alone writes in the data folder; from the start on until the window is up, which keeps it then.
    keeper: Option<wish::Keeper>,
    /// The On-device AI page's state (azlin-appkit `ai_page`): shown in the settings, kept for the whole run.
    ai: RefAny,
    /// AzMeet's settings changed in the kit since they were written last (`save_prefs`).
    prefs_unsaved: bool,
    /// The devices picked in the settings: an index into "System default" + the microphones /
    /// speakers, and into `CAMERAS` (the camera's facing).
    mic_choice: usize,
    speaker_choice: usize,
    camera_choice: usize,
    /// The microphone and the speaker remembered, by name (`None`: the system's default): the
    /// pickers find them again once the devices are listed.
    mic_name: Option<String>,
    speaker_name: Option<String>,
    /// The video quality this side asks for (`ui::QUALITY_LABELS`): automatic, data saver, low.
    quality: usize,
    /// This side's own camera is shown mirrored.
    mirror: bool,
    /// The waiting room starts with the microphone off, with the camera off.
    join_muted: bool,
    join_camera_off: bool,
    /// The system is told of calls, people asking to join and messages (`alerts.rs`), and what it was told.
    notifications: bool,
    announced: alerts::Announced,
    /// The display that is shared, by its native id; `None`: the main one.
    share_display: Option<u32>,
    /// The meeting this side is in, as `meet/<meeting>/meeting.json` says; `None` outside one.
    record: Option<store::MeetingRecord>,
    /// The files that changed since they were written last (`flush_files`).
    unsaved: Unsaved,
    /// The files on their way to the disk, and what did not land.
    files: store::Files,
    /// The rooms whose files of an earlier visit are being read back (`on_history_read`): their
    /// chat and record are not written over meanwhile.
    reading_history: BTreeSet<String>,
    /// The files of an earlier visit that neither read nor move aside: they are not written over either.
    blocked: store::Blocked,
    /// The records of meetings that this side left, until they are written ([`data_tree::keep_record`]).
    kept_records: BTreeMap<String, store::MeetingRecord>,
    /// The sound check of the waiting room and the settings (`soundcheck.rs`): the speaker
    /// test's chime, the test clip being recorded or played back.
    sound_check: soundcheck::SoundCheck,
    /// The sound check's timer runs (`sound_check_tick`); it ends with the check, so an idle
    /// window has no timer of its own for it.
    sound_check_ticking: bool,
    /// The seconds the recording button showed last: the window changes once a second while
    /// recording, not with every tick.
    sound_check_shown: u64,
    /// The transcript of the call: who agreed, the stream that listens, the lines (`transcribe.rs`).
    transcription: transcribe::Transcription,
    /// The recordings of the call, this device's and the others' (`record.rs`), and the file of this one's (`record_run.rs`).
    recordings: record::Recordings,
    writing: Option<record_run::Writing>,
    /// What a connection did not take of the words about recordings.
    unsaid: record_run::Unsaid,
    /// The question about this person's voice that the window shows.
    question: record_run::Question,
    /// The recordings that the page of the open room lists.
    shelf: record_run::Shelf,
    /// The setting "Let others transcribe my voice", and what was answered in each room.
    transcribe_me: bool,
    transcribe_answers: transcribe::Answers,
    /// The room view's "Write notes": how the last run went (`write_notes.rs`).
    notes: write_notes::Notes,
    /// The model that writes notes on this device, kept between two notes for the idle time of the settings.
    kept_writer: write_notes::KeptWriter,
    /// The window is being closed during a call (`closing.rs`).
    closing: closing::Closing,
}

/// What the keyring was asked (`identity.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeyringStep {
    /// The seed, at start.
    Get,
    /// A new seed, kept.
    Store,
}

/// A room asked for while the device's key was not there yet (`begin_new_room`'s arguments).
struct AskedNew {
    straight_in: bool,
    kind: chatroom::RoomKind,
    times: Option<(String, String)>,
}

/// The files of the data tree that changed since the last [`flush_files`] (the settings file is
/// the kit's: [`remember`]).
#[derive(Debug, Default, Clone)]
struct Unsaved {
    record: bool,
    /// The rooms whose `chat.jsonl` changed.
    chats: BTreeSet<String>,
    /// `meet/rooms.json`.
    index: bool,
}

impl MeetState {
    fn new(name: &str, kit: RefAny) -> Self {
        let keyrings = azul_appkit::ai_page::AppKeyrings::closed("unlock this device's key");
        let ai = {
            let mut handle = kit.clone();
            let root = handle
                .downcast_ref::<azul_appkit::ui::Kit>()
                .map_or_else(std::path::PathBuf::new, |k| azul_appkit::ai_page::models_root(&k));
            azul_appkit::ai_page::AiPanel::create(&kit, root, keyrings.clone())
        };
        let kept_writer = write_notes::KeptWriter::default();
        azul_appkit::ai_page::AiPanel::on_delete(&ai, {
            let kept = kept_writer.clone();
            std::sync::Arc::new(move || kept.let_go())
        });
        MeetState {
            ai,
            kit,
            keeper: None,
            prefs_unsaved: false,
            name: name.to_string(),
            endpoint: None,
            late_bind: connection::LateBind::default(),
            azlin_relay: azlin_relay::Looked::default(),
            remotes: Vec::new(),
            pending: Vec::new(),
            link_status: String::from("binding"),
            notice: Text::default(),
            bar: azul_appkit::command_bar::BarState::default(),
            queued_commands: Vec::new(),
            search_hits: Vec::new(),
            search_shown: None,
            stats_at_ms: 0,
            stats_shown: Vec::new(),
            pace: pace::PumpPace::new(),
            mic_on: false,
            cam_on: false,
            screen_on: false,
            mic_level: 0.0,
            meter: LevelMeterThrottle::create(METER_INTERVAL_MS),
            meter_bar: None,
            mics: Vec::new(),
            speakers: Vec::new(),
            devices_requested: false,
            room: None,
            deafened: false,
            deafened_by_link: false,
            tone_mic: false,
            tone: None,
            proof: call_proof::Proof::default(),
            packetizer: audio::Packetizer::new(),
            opus_out: None,
            opus_framer: audio::OpusFramer::new(),
            audio_codec_out: None,
            decodes_opus: AudioDecoder::create(AudioConfig {
                sample_rate: audio::OPUS_RATE,
                channels: 1,
            })
            .is_open(),
            opus_in: BTreeMap::new(),
            audio_codec_in: BTreeMap::new(),
            playout: None,
            play_audio: true,
            clock: std::time::Instant::now(),
            video: VideoSupport::not_probed(),
            video_out: BTreeMap::new(),
            pattern_video: false,
            camera_denied: false,
            mic_denied: false,
            mic_clock: device_state::DeviceClock::default(),
            cam_clock: device_state::DeviceClock::default(),
            pattern_still: None,
            pattern_clocks: [
                video_wire::PatternClock::new(video_wire::PATTERN_FPS),
                video_wire::PatternClock::new(video_wire::PATTERN_FPS),
            ],
            video_debug: false,
            drop_video: BTreeSet::new(),
            me: 0,
            mesh_cap: routes::DEFAULT_MESH_CAP,
            capacity: routes::CapacityEstimator::new(None),
            opted_out: false,
            on_battery: false,
            sync: routes::Sync::default(),
            plan: routes::Plan::default(),
            plan_before: routes::Plan::default(),
            plan_since: 0,
            view: ViewMode::Grid,
            stage_name: String::new(),
            scale: 1.0,
            relay: Relaying::default(),
            identity: None,
            identity_source: None,
            keyring: None,
            keyrings,
            autostart_due: true,
            asked_link: None,
            asked_new: None,
            chats: BTreeMap::new(),
            index: roomlist::RoomIndex::default(),
            open_room: None,
            chat_link: None,
            chat_links_opened: 0,
            chat_conns: Vec::new(),
            chat_pending: Vec::new(),
            chat_known: BTreeMap::new(),
            chat_leaving: Vec::new(),
            watch: watch::RoomsWatch::default(),
            direct: direct::DirectState::default(),
            peer_chat: Vec::new(),
            room_copied: false,
            copying: azul_appkit::copying::Copying::default(),
            speaker: speaker::ActiveSpeaker::new(),
            panel: SidePanel::Closed,
            chat_drafts: BTreeMap::new(),
            chat_field_room: None,
            form: ui_frame::form_of(std::env::var(ui_frame::FORM_VAR).ok().as_deref()),
            window_width: 0.0,
            call: call_ui::CallUi::default(),
            devices_listed: false,
            battery: None,
            battery_at_ms: 0,
            mic_choice: 0,
            speaker_choice: 0,
            camera_choice: 0,
            mic_name: None,
            speaker_name: None,
            quality: 0,
            mirror: true,
            join_muted: false,
            join_camera_off: false,
            notifications: true,
            announced: alerts::Announced::default(),
            share_display: None,
            record: None,
            unsaved: Unsaved::default(),
            files: store::Files::default(),
            reading_history: BTreeSet::new(),
            blocked: store::Blocked::default(),
            kept_records: BTreeMap::new(),
            sound_check: soundcheck::SoundCheck::new(),
            sound_check_ticking: false,
            sound_check_shown: 0,
            transcription: transcribe::Transcription::new(),
            recordings: record::Recordings::default(),
            writing: None,
            shelf: record_run::Shelf::default(),
            unsaid: record_run::Unsaid::default(),
            question: record_run::Question::default(),
            transcribe_me: false,
            transcribe_answers: transcribe::Answers::default(),
            notes: write_notes::Notes::default(),
            kept_writer,
            closing: closing::Closing::No,
        }
    }
}

/// What the call's side panel shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SidePanel {
    /// Everyone in the call, with their microphone and camera.
    People,
    /// The chat.
    Chat,
    /// The transcript, the notes, the sound check.
    Tools,
    /// The statistics: devices, video, audio, network.
    Statistics,
    /// Nothing: the tiles take the window.
    Closed,
}

/// How the call shows the others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ViewMode {
    /// Every camera in an equal grid tile.
    Grid,
    /// One participant on a large stage, the others as thumbnails.
    Speaker,
}

/// What this side passes on for others, as a backbone peer or a leaf's parent.
#[derive(Default)]
struct Relaying {
    /// How far this side ran ahead of a child on a passed-on H.264 stream, by (child connection,
    /// origin, track, height).
    windows: BTreeMap<(u64, u64, u32, u16), video_wire::SendWindow>,
    /// The frame lane of each origin whose frames this side passes on (`routes::frame_track`).
    lanes: BTreeMap<u64, u32>,
    /// When this side last asked upstream for a keyframe of a passed-on stream, by (origin, track,
    /// height).
    asked: BTreeMap<(u64, u32, u16), u64>,
    /// H.264 packets (messages) and audio and JPEG frames passed on, one per child, and keyframe
    /// requests passed on toward their origin.
    packets: u64,
    frames: u64,
    requests: u64,
    /// Whose media came over a connection that the plan does not name for it, by (connection,
    /// origin): each is said once.
    refused: BTreeSet<(u64, u64)>,
}

/// The height of a tile's box until it is laid out, by its role: a gallery tile, the stage, a
/// filmstrip tile (the CallShell's 176 px wide cell at 16:9). A tile asks for the rendition of
/// its height (`IrohTileRole::rendition_height`).
const TILE_H: f32 = 200.0;
const STAGE_H: f32 = 320.0;
const FILMSTRIP_H: f32 = 99.0;

fn track_slot(track: u32) -> Option<usize> {
    match track {
        CAMERA_TRACK => Some(0),
        SCREEN_TRACK => Some(1),
        _ => None,
    }
}

/// The marker of the tile showing `track` of the peer behind connection `handle`.
fn tile_marker(handle: u64, track: u32) -> String {
    format!("azmeet-peer-{handle}-track-{track}")
}

extern "C" fn on_devices_enumerated(
    mut data: RefAny,
    _info: CallbackInfo,
    result: RefAny,
) -> Update {
    let Some(answer) = AudioDeviceListResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let mic_slice: &[AzString] = answer.devices.inputs.as_ref();
    let mics: Vec<String> = mic_slice.iter().map(|s| s.as_str().to_string()).collect();
    let spk_slice: &[AzString] = answer.devices.outputs.as_ref();
    let speakers: Vec<String> = spk_slice.iter().map(|s| s.as_str().to_string()).collect();
    eprintln!(
        "[azmeet] {} mic(s), {} speaker(s) detected",
        mics.len(),
        speakers.len()
    );
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        // The pickers show the devices remembered, where they are still there.
        s.mic_choice = device_index(&mics, s.mic_name.as_deref());
        s.speaker_choice = device_index(&speakers, s.speaker_name.as_deref());
        s.mics = mics;
        s.speakers = speakers;
        s.devices_listed = true;
    }
    Update::RefreshDom
}

/// The picker index of the device named `name` among `devices` ("System default" is 0, the
/// devices follow); 0 for no name, or a device no longer there.
fn device_index(devices: &[String], name: Option<&str>) -> usize {
    name.and_then(|name| devices.iter().position(|d| d == name))
        .map_or(0, |i| i + 1)
}

/// The device name at picker index `index` (`device_index`'s inverse); `None` for the system's
/// default.
fn device_name(devices: &[String], index: usize) -> Option<String> {
    index.checked_sub(1).and_then(|i| devices.get(i)).cloned()
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    // The width the window is laid out in: what an event handler asks whether it is a phone's.
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        s.window_width = info.get_window_width();
    }
    meet_layout(data, &info)
}

/// The "track" of the camera's pictures that nobody gets: they say that the camera runs, also while no one looks at it.
const CAMERA_WATCH: u32 = 0xff;

/// The capture consumer behind [`CAMERA_WATCH`], 16 by 9 pixels.
fn watch_consumer() -> FrameConsumer {
    feed_consumer(CAMERA_WATCH, 9)
}

/// The capture consumer cutting `track`'s frames at the `height` rendition (16:9).
fn feed_consumer(track: u32, height: u16) -> FrameConsumer {
    FrameConsumer::create(
        consumer_id(track, height),
        routes::rendition_width(height),
        u32::from(height),
    )
}

/// A capture consumer's id: the track in the low byte, the rendition height above it.
fn consumer_id(track: u32, height: u16) -> u32 {
    (track & 0xff) | u32::from(height) << 8
}

/// The (track, rendition height) of a capture consumer's id.
fn consumer_stream(id: u32) -> (u32, u16) {
    (id & 0xff, (id >> 8) as u16)
}

fn short_id(id: &str) -> &str {
    id.get(..direct::ID_CHARS).unwrap_or(id)
}

/// The name to show for the peer with endpoint id `node_id`: its member's, from the signed
/// announcement read last; in a direct call the one they said, told apart from the same name of somebody else.
fn remote_name(s: &MeetState, node_id: &str) -> String {
    s.room
        .as_ref()
        .and_then(|room| room.peers.iter().find(|p| p.node_id == node_id))
        .map(|p| p.name.clone())
        .or_else(|| direct_call::name_in_call(s, node_id))
        .unwrap_or_else(|| short_id(node_id).to_string())
}

/// A member's name as the window shows it: the one its record carries, else [`UNKNOWN_NAME`].
fn member_name(name: &str) -> String {
    if name.trim().is_empty() {
        t(UNKNOWN_NAME)
    } else {
        name.to_string()
    }
}

/// The window's screen: the settings while open, the room view of an open room, the start screen
/// before a meeting, the waiting room for a meeting not joined yet, else the call.
fn ui_screen(s: &MeetState) -> ui::UiScreen {
    if kit::settings_open(&s.kit) {
        return ui::UiScreen::Settings;
    }
    match s.room.as_ref().map(|room| room.stage) {
        Some(Stage::Start | Stage::Opening) | None if s.direct.open => ui::UiScreen::Direct,
        Some(Stage::Start | Stage::Opening) if s.open_room.is_some() => ui::UiScreen::Room,
        Some(Stage::Start | Stage::Opening) | None => ui::UiScreen::Lobby,
        Some(Stage::Waiting) => ui::UiScreen::Waiting,
        Some(Stage::InRoom | Stage::Ended) => ui::UiScreen::Call,
    }
}

/// The room of the call (or the waiting room), when there is one.
fn call_room_id(s: &MeetState) -> Option<String> {
    let room = s.room.as_ref()?;
    match room.stage {
        Stage::InRoom | Stage::Ended if !room.room_id.is_empty() => Some(room.room_id.clone()),
        Stage::Waiting => room.waiting.as_ref().map(|found| found.room.clone()),
        _ => None,
    }
}

/// The room whose chat is on the screen: the room view's, else the call's.
fn active_room_id(s: &MeetState) -> Option<String> {
    s.open_room.clone().or_else(|| call_room_id(s))
}

/// The members of a room as the window lists them: this device first, then by name; with their
/// safety codes and whether the user verified them.
fn member_rows(s: &MeetState, chat: &chatroom::ChatRoom) -> Vec<ui::MemberRow> {
    let me = s.identity.as_ref().map(|i| i.device().to_string()).unwrap_or_default();
    let mut rows: Vec<ui::MemberRow> = chat
        .members()
        .map(|m| ui::MemberRow {
            room: chat.room.clone(),
            device: m.device.clone(),
            name: if m.device == me { s.name.clone() } else { member_name(&m.name) },
            code: m.safety_code.clone(),
            verified: s.index.is_verified(&m.device),
            me: m.device == me,
        })
        .collect();
    rows.sort_by(|a, b| b.me.cmp(&a.me).then_with(|| a.name.cmp(&b.name)));
    rows
}

/// The devices knocking at a room, oldest first.
fn knock_rows(s: &MeetState, chat: &chatroom::ChatRoom) -> Vec<ui::MemberRow> {
    let me = s.identity.as_ref().map(|i| i.device().to_string()).unwrap_or_default();
    chat.knocks()
        .filter(|k| k.device != me && !s.call.refused.contains(&call_ui::knock_key(&chat.room, k)))
        .map(|k| ui::MemberRow {
            room: chat.room.clone(),
            device: k.device.clone(),
            name: member_name(&k.name),
            code: k.safety_code.clone(),
            verified: s.index.is_verified(&k.device),
            me: false,
        })
        .collect()
}

/// The people panel: this side, then everyone the meeting server lists with a member's signed
/// announcement (and connected peers it no longer lists), each with its safety code. In a direct call: everyone in it, each with
/// the safety words between them and this side, then whom this side let in and who did not say yes yet.
fn people(s: &MeetState) -> Vec<ui::PersonView> {
    let now = now_ms(s);
    let me = my_state(s);
    let chat = call_room_id(s).and_then(|id| s.chats.get(&id));
    let my_code = s.identity.as_ref().map(crypto::Identity::safety_code);
    let mut rows = vec![ui::PersonView {
        key: None,
        hand: me.hand,
        name: s.name.clone(),
        me: true,
        status: t(if s.cam_on { "azmeet-camera-on" } else { "azmeet-camera-off" }),
        muted: me.muted,
        deafened: me.deafened,
        speaking: call_ui::i_speak(s, now),
        code: my_code.filter(|_| !s.direct.in_call),
        words: None,
        verified: false,
        presence: Some(nav::Presence::Here),
    }];
    let person = |name: String, status: &str, presence: Option<nav::Presence>, r: Option<&Remote>, device: Option<&str>| {
        let member = device.and_then(|d| chat.and_then(|c| c.member(d)));
        ui::PersonView {
            key: r.map(|r| r.key),
            hand: r.and_then(|r| r.state).is_some_and(|state| state.hand),
            name,
            me: false,
            status: status.to_string(),
            muted: r.and_then(|r| r.state).is_some_and(|state| state.muted),
            deafened: r.and_then(|r| r.state).is_some_and(|state| state.deafened),
            speaking: r.is_some_and(|r| call_ui::speaks(s, r.key, now)),
            code: member.map(|m| m.safety_code.clone()),
            words: r.and_then(|r| direct_call::words_with(s, &r.node_id)),
            verified: device.is_some_and(|d| s.index.is_verified(d)),
            presence,
        }
    };
    if let Some(room) = &s.room {
        for p in &room.peers {
            let remote = s.remotes.iter().find(|r| r.node_id == p.node_id);
            // a whole pie for who is connected, a half one for who is being dialled, none for who waits and for who is not dialled
            let (status, presence) = if remote.is_some() {
                (t("azmeet-status-connected"), Some(nav::Presence::Here))
            } else if !rooms::dials(&room.node_id, &p.node_id) {
                (t("azmeet-status-waiting"), None)
            } else if let Some(relay) = relays::in_the_way(s, &p.ticket) {
                (t_args("azmeet-status-unknown-relay", &[("relay", Arg::from(relay.host().as_str()))]), None)
            } else {
                (t("azmeet-status-connecting"), Some(nav::Presence::Connecting))
            };
            rows.push(person(p.name.clone(), &status, presence, remote, p.device.as_deref()));
        }
        // Connected peers whose record expired from the server stay listed.
        for r in &s.remotes {
            if !room.peers.iter().any(|p| p.node_id == r.node_id) {
                rows.push(person(
                    remote_name(s, &r.node_id),
                    &t("azmeet-status-connected"),
                    Some(nav::Presence::Here),
                    Some(r),
                    None,
                ));
            }
        }
        for name in direct_call::awaited(s) {
            rows.push(person(name, &t("azmeet-status-waiting"), None, None, None));
        }
    }
    rows
}

/// The view of `tile`: this side's own, or a peer's (its stream's image node once a stream of it
/// arrives, its microphone, whether it speaks).
fn tile_view(s: &MeetState, tile: tiles::Tile, now: u64) -> ui::TileView {
    let track = match tile.kind {
        tiles::TileKind::Camera => CAMERA_TRACK,
        tiles::TileKind::Screen => SCREEN_TRACK,
    };
    if tile.key == s.me {
        return ui::TileView {
            tile,
            me: true,
            name: s.name.clone(),
            marker: None,
            muted: !is_heard(s),
            speaking: tile.kind == tiles::TileKind::Camera && call_ui::i_speak(s, now),
            hand: tile.kind == tiles::TileKind::Camera && s.call.hand,
            still: s.call.staged.pictures.get(&tile).cloned(),
        };
    }
    let remote = s.remotes.iter().find(|r| r.key == tile.key);
    let camera = tile.kind == tiles::TileKind::Camera;
    ui::TileView {
        tile,
        me: false,
        name: remote.map_or_else(|| name_of(s, tile.key), |r| remote_name(s, &r.node_id)),
        marker: remote.and_then(|r| {
            let slot = track_slot(track)?;
            r.tracks[slot].then(|| tile_marker(r.handle, track))
        }),
        muted: remote
            .and_then(|r| r.state)
            .is_some_and(|state| state.muted),
        speaking: camera && call_ui::speaks(s, tile.key, now),
        hand: camera && remote.and_then(|r| r.state).is_some_and(|state| state.hand),
        still: s.call.staged.pictures.get(&tile).cloned(),
    }
}

/// The statistics panel: the devices, the video (codec, link, every stream), the audio and the
/// network plan.
fn stats_sections(s: &MeetState) -> Vec<ui::StatSection> {
    let mut video = vec![codec_status(s), s.link_status.clone()];
    video.extend(video_lines(s));
    let source = if s.tone_mic {
        format!("{} Hz test tone", tone_hz())
    } else {
        String::from("microphone")
    };
    let mut audio = vec![if s.mic_on {
        format!(
            "Sending: {source}, 16-bit PCM, 20 ms packets, {} so far",
            s.packetizer.next_sequence()
        )
    } else {
        String::from("Sending: nothing (muted)")
    }];
    if s.deafened {
        audio.push(String::from("Deafened: nothing is played"));
    }
    audio.extend(audio_lines(s));
    // How packets may travel ("Transport: relay-only http://..."), then the plan and the peers.
    let mut network: Vec<String> = transport_line(s).into_iter().collect();
    network.extend(network_lines(s));
    let section = |title: &str, lines: Vec<String>| ui::StatSection {
        title: title.to_string(),
        lines,
    };
    let mut strength = Vec::new();
    if !s.remotes.is_empty() {
        strength.push(t_args("azmeet-status-link-detail", &[("percent", Arg::from(link_strength_now(s).percent))]));
    }
    if let Some(b) = s.battery {
        let key = if b.charging { "azmeet-status-battery-charging" } else { "azmeet-status-battery-detail" };
        strength.push(t_args(key, &[("percent", Arg::from(u32::from(b.percent)))]));
    }
    network.splice(0..0, strength);
    vec![
        section(&t("azmeet-stats-people"), roster_lines(s)),
        section(&t("azmeet-stats-microphones"), s.mics.clone()),
        section(&t("azmeet-stats-speakers"), s.speakers.clone()),
        section(&t("azmeet-stats-video"), video),
        section(&t("azmeet-stats-audio"), audio),
        section(&t("azmeet-stats-network"), network),
    ]
}

/// The statistics' people lines: "Ada (you)", then "Ben · connected · muted" per participant
/// (what the scripts read).
fn roster_lines(s: &MeetState) -> Vec<String> {
    people(s)
        .into_iter()
        .map(|person| {
            let label = if person.status.is_empty() || person.me {
                ui::shown_name(&person.name, person.me)
            } else {
                format!("{} · {}", person.name, person.status)
            };
            audio::person_line(
                &label,
                Some(audio::PeerState {
                    muted: person.muted,
                    deafened: person.deafened,
                    hand: person.hand,
                }),
            )
        })
        .collect()
}

/// The cameras the settings offer: by facing (there is no camera list API); keys of AzMeet's
/// resources.
const CAMERAS: [&str; 3] = ["azmeet-camera-front", "azmeet-camera-back", "azmeet-camera-external"];

/// "System default", then `devices`.
fn device_choices(devices: &[String]) -> Vec<String> {
    let mut choices = vec![t("azmeet-system-default")];
    choices.extend(devices.iter().cloned());
    choices
}

/// "Thu 9 Oct 2026, 14:00-15:00 · starts in 25 min": a meeting's times in this computer's time
/// zone, and where it stands now.
fn times_text(starts: u64, ends: u64) -> String {
    let offset = chrono::Local::now().offset().local_minus_utc();
    let now = azul_storage::time::now_unix();
    format!(
        "{} · {}",
        times::when_text(starts, ends, offset),
        times::meeting_status(starts, ends, now)
    )
}

/// A room as the start screen lists it: its kind and code, its times, its unread count.
fn room_row(s: &MeetState, entry: &roomlist::RoomEntry) -> ui::RoomRow {
    let chat = s.chats.get(&entry.room);
    let kind = chatroom::RoomKind::parse(Some(entry.kind.as_str()));
    let code = chat
        .map(|c| c.code.clone())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| entry.code.clone());
    let title = room_title(kind, &code);
    let times = match (entry.starts_at, entry.ends_at) {
        (Some(a), Some(b)) => Some(times_text(a, b)),
        _ => None,
    };
    let members = chat.map_or(0, |c| c.members().count());
    let mut detail = match chat.map(|c| c.state) {
        Some(chatroom::Membership::Knocking) => t("azmeet-row-knocking"),
        Some(chatroom::Membership::Closed) => t("azmeet-row-ended"),
        _ if members > 0 => t_args("azmeet-row-members", &[("count", Arg::from(members))]),
        _ => String::new(),
    };
    if let Some(times) = times {
        if !detail.is_empty() {
            detail.push_str(" · ");
        }
        detail.push_str(&times);
    }
    ui::RoomRow {
        room: entry.room.clone(),
        chat: kind == chatroom::RoomKind::Chat,
        title,
        detail,
        next: match (entry.starts_at, entry.ends_at) {
            (Some(starts), Some(ends)) if ends > wall_ms() / 1000 => Some(starts),
            _ => None,
        },
        unread: chat.map_or(0, chatroom::ChatRoom::unread),
    }
}

/// A room's title: a meeting is its code alone ("4K7-29Q"), a chat room says so ("Chat room 4K7-29Q").
/// The band's title has room for about 280 dp on a phone, and a meeting's icon says what it is.
/// A meeting with no code yet says "Meeting".
fn room_title(kind: chatroom::RoomKind, code: &str) -> String {
    match kind {
        chatroom::RoomKind::Chat => t_args("azmeet-chat-room-code", &[("code", Arg::from(code))]),
        chatroom::RoomKind::Meeting if code.is_empty() => t("azmeet-meeting"),
        chatroom::RoomKind::Meeting => code.to_string(),
    }
}

/// The room view of the open room.
fn room_page(s: &MeetState) -> Option<ui::RoomPage> {
    let id = s.open_room.as_ref()?;
    let chat = s.chats.get(id)?;
    let me = s.identity.as_ref()?;
    let status = t(match chat.state {
        chatroom::Membership::Member => "azmeet-room-member",
        chatroom::Membership::Knocking => "azmeet-room-knocking",
        chatroom::Membership::Joining => "azmeet-room-joining",
        chatroom::Membership::Leaving => "azmeet-room-leaving",
        chatroom::Membership::Left => "azmeet-room-left",
        chatroom::Membership::Closed => "azmeet-room-closed",
        chatroom::Membership::Outside => "azmeet-room-outside",
    });
    let key_line = match chat.current_key(me.device()) {
        Some((epoch, _, holders)) => t_args(
            "azmeet-room-key",
            &[("epoch", Arg::from(epoch.to_string())), ("count", Arg::from(holders))],
        ),
        None => t("azmeet-room-key-later"),
    };
    Some(ui::RoomPage {
        title: room_title(chat.kind, &chat.code),
        times: match (chat.starts_at, chat.ends_at) {
            (Some(a), Some(b)) => Some(times_text(a, b)),
            _ => None,
        },
        link: chat.link(rooms::APP_LINK_PREFIX),
        copied: s.room_copied,
        my_code: me.safety_code(),
        status,
        members: member_rows(s, chat),
        knocks: knock_rows(s, chat),
        can_call: chat.state == chatroom::Membership::Member,
        not_accepted: chat.not_accepted().map(|r| (member_name(&r.name), t_text(&r.why.text()))).collect(),
        unopened: chat.unopened().texts().iter().map(t_text).collect(),
        key_line,
        notes: write_notes::view(s, id),
        recordings: s.shelf.of(id),
    })
}

/// When a message of `ts` (ms since 1970) was written, as the chat says it: "21:14" today, "20 Dec, 21:14" before.
fn when_written(ts: u64) -> String {
    use chrono::TimeZone;
    let Some(at) = i64::try_from(ts).ok().and_then(|ms| chrono::Local.timestamp_millis_opt(ms).single()) else {
        return String::new();
    };
    let (day, today) = (at.date_naive(), chrono::Local::now().date_naive());
    let time = at.format("%H:%M");
    if day == today {
        time.to_string()
    } else {
        format!("{}, {time}", azul_appkit::l10n::short_date(day, today))
    }
}

/// The chat lines of `chat`, oldest first.
fn chat_lines(s: &MeetState, chat: Option<&chatroom::ChatRoom>) -> Vec<ui::ChatLine> {
    chat.map(|c| {
        c.messages()
            .iter()
            .map(|m| ui::ChatLine {
                name: if m.mine { s.name.clone() } else { member_name(&m.name) },
                text: m.text.clone(),
                mine: m.mine,
                standing: if m.mine { c.standing(&m.id) } else { Standing::Sent },
                at: m.ts,
                when: when_written(m.ts),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Everything the window shows, from the state.
fn snapshot(s: &MeetState) -> ui::CallView {
    let now = now_ms(s);
    let arr = arrangement(s);
    let camera_renditions = my_renditions(s, CAMERA_TRACK);
    let rooms: Vec<ui::RoomRow> = match &s.identity {
        Some(me) => s
            .index
            .rooms_of(me.device())
            .into_iter()
            .map(|entry| room_row(s, entry))
            .collect(),
        None => Vec::new(),
    };
    let lobby = s.room.as_ref().map(|room| ui::LobbyView {
        opening: room.stage == Stage::Opening,
        server_ok: room.server_ok,
        server_pending: room.server_pending,
        server_unset: room.worker.is_empty(),
        join_text: room.join_text.clone(),
        schedule_start: room.schedule_start.clone(),
        schedule_minutes: room.schedule_minutes.clone(),
        rooms,
        identity_ready: s.identity.is_some(),
        key_waiting: s.identity.is_none() && s.keyring.is_none(),
    });
    let waiting = s.room.as_ref().and_then(|room| {
        room.waiting.as_ref().map(|found| {
            // With only the code (not a meeting this side made, a preview's): "Ask to join".
            let knock = (found.invite.is_none() && !room.created).then_some(room.asked);
            ui::WaitingView {
                code: found.code.clone(),
                link: found.share_link(),
                copied: room.copied,
                created: room.created,
                people: room.waiting_people.clone(),
                times: match (found.starts_at, found.ends_at) {
                    (Some(a), Some(b)) => Some(times_text(a, b)),
                    _ => None,
                },
                knock,
                local: room.preview,
            }
        })
    });
    let call_chat = call_room_id(s).and_then(|id| s.chats.get(&id));
    let active_chat = active_room_id(s).and_then(|id| s.chats.get(&id));
    let knocks = call_chat.map(|c| knock_rows(s, c)).unwrap_or_default();
    let chat_note = active_chat.map_or_else(String::new, |_| t("azmeet-chat-encrypted"));
    let chat_lines_over = active_chat.map(|c| (c.room.clone(), c.lines())).unwrap_or_default();
    let identity = match (&s.identity, &s.identity_source) {
        (Some(me), Some(source)) => format!("{} ({})", me.safety_code(), source.describe()),
        _ => t("azmeet-identity-loading"),
    };
    ui::CallView {
        room_page: room_page(s),
        knocks,
        chat_note,
        chat_lines_over,
        screen: ui_screen(s),
        notice: data_tree::notice_shown(s),
        name: s.name.clone(),
        lobby,
        waiting,
        stage: arr.stage.map(|tile| tile_view(s, tile, now)),
        tiles: arr.tiles.iter().map(|tile| tile_view(s, *tile, now)).collect(),
        panel: match s.panel {
            SidePanel::People => ui::PanelView::People,
            SidePanel::Chat => ui::PanelView::Chat,
            SidePanel::Tools => ui::PanelView::Tools,
            SidePanel::Statistics => ui::PanelView::Statistics,
            SidePanel::Closed => ui::PanelView::Closed,
        },
        people: people(s),
        chat: chat_lines(s, active_chat),
        chat_unread: call_chat.map_or(0, chatroom::ChatRoom::unread) as u32,
        chat_draft: chat_draft(s),
        stats: if s.panel == SidePanel::Statistics {
            stats_sections(s)
        } else {
            Vec::new()
        },
        link: s.room.as_ref().map(|room| room.link.clone()).unwrap_or_default(),
        copied: s.room.as_ref().is_some_and(|room| room.copied),
        mic: s.mic_on,
        cam: s.cam_on,
        screen_on: s.screen_on,
        deafened: s.deafened,
        in_call: accepts_peers(s),
        cam_culled: s.cam_on && !s.remotes.is_empty() && camera_renditions.is_empty(),
        speaker_view: s.view == ViewMode::Speaker,
        tone_mic: s.tone_mic,
        pattern_video: s.pattern_video,
        microphone: device_state::microphone(s),
        camera: device_state::camera(s),
        pattern_still: s.pattern_still.clone(),
        mirror: s.mirror,
        screen_renditions: my_renditions(s, SCREEN_TRACK),
        camera_renditions,
        mic_level: s.mic_level,
        video_debug: s.video_debug,
        sound_check: sound_check_state(s, now),
        sound_check_note: ui::sound_check_note(s.sound_check.outcome()),
        settings: ui::SettingsView {
            mics: device_choices(&s.mics),
            mic_choice: s.mic_choice,
            mic_name: s.mic_name.clone().unwrap_or_default(),
            speakers: device_choices(&s.speakers),
            speaker_choice: s.speaker_choice,
            cameras: CAMERAS.iter().map(|c| t(c)).collect(),
            camera_choice: s.camera_choice,
            quality: s.quality,
            mirror: s.mirror,
            join_muted: s.join_muted,
            join_camera_off: s.join_camera_off,
            notifications: s.notifications,
            server: s
                .room
                .as_ref()
                .map(|room| room.worker.clone())
                .filter(|worker| !worker.is_empty())
                .unwrap_or_else(|| t("azmeet-server-none-set")),
            server_text: s.room.as_ref().map(|room| room.server_text.clone()).unwrap_or_default(),
            server_status: s.room.as_ref().map(|room| t_text(&room.server_status)).unwrap_or_default(),
            server_ok: s.room.as_ref().is_some_and(|room| room.server_ok),
            server_unset: s.room.as_ref().is_none_or(|room| room.worker.is_empty()),
            server_editable: s.room.as_ref().is_some_and(|room| room.stage == Stage::Start),
            relay_choice: s.room.as_ref().map_or(0, |room| {
                if room.relay_custom {
                    rooms::RelayChoice::Custom.index()
                } else {
                    rooms::RelayChoice::of(&room.relay).map_or(0, rooms::RelayChoice::index)
                }
            }),
            azlin_relay: s.azlin_relay.found,
            relay_off: s.room.as_ref().is_some_and(|room| room.relay == Relay::Off),
            relay_text: s.room.as_ref().map(|room| room.relay_text.clone()).unwrap_or_default(),
            relay_status: s.room.as_ref().map(|room| t_text(&room.relay_status)).unwrap_or_default(),
            relay_shown: s.room.as_ref().map_or_else(String::new, |room| relay_words(&room.relay)),
            name: s.name.clone(),
            recordings: files_root().map_or_else(
                || t("azmeet-recordings-nowhere"),
                |root| {
                    t_args(
                        "azmeet-recordings-folder",
                        &[("path", Arg::from(azul_appkit::data::local_path(root, store::APP_FOLDER).display().to_string()))],
                    )
                },
            ),
            identity,
            ai: s.ai.clone(),
            transcribe_me: s.transcribe_me,
        },
        direct: direct_call::view(s),
        incoming: direct_call::incoming_view(s),
        frame: ui::FrameView {
            form: s.form,
        },
        call: stage_view(s),
        room_title: current_room_title(s),
        link_strength: link_strength_now(s),
        transcribe: transcribe::view(s),
        recording: record_run::view(s),
    }
}

/// What the call's window keeps besides the call, as the window shows it.
fn stage_view(s: &MeetState) -> ui::StageView {
    use chrono::Timelike;
    let now = chrono::Local::now();
    ui::StageView {
        popup: s.call.popup,
        hover: s.call.hover,
        pinned: s.call.pinned,
        hand: s.call.hand,
        reactions: s.call.reactions.iter().cloned().collect(),
        captions: s.transcription.captions(),
        idle: s.call.idle,
        codes: s.call.codes,
        fullscreen: s.call.fullscreen,
        clock: format!("{:02}:{:02}", now.hour(), now.minute()),
        day: azul_appkit::l10n::short_date(now.date_naive(), now.date_naive()),
        displays: s.call.displays.clone(),
        share_display: s.share_display,
        leaving: s.call.leaving.is_some() && s.call.leaving == s.open_room,
        scheduling: s.call.scheduling,
        facts: s.call.facts.unwrap_or(!ui_frame::phone_now(s.form, s.window_width)),
    }
}

/// The title of the room the window is about: the open room's, the call's or the waiting room's (its
/// kind and its code); `None` for a direct call and where no room is shown.
fn current_room_title(s: &MeetState) -> Option<String> {
    if let Some(chat) = s.open_room.as_ref().and_then(|id| s.chats.get(id)) {
        return Some(room_title(chat.kind, &chat.code));
    }
    let room = s.room.as_ref()?;
    match room.stage {
        Stage::Waiting => room.waiting.as_ref().map(|found| room_title(found.kind, &found.code)),
        Stage::InRoom | Stage::Ended => call_room_id(s)
            .and_then(|id| s.chats.get(&id))
            .map(|chat| room_title(chat.kind, &chat.code))
            .or_else(|| (!room.code.is_empty()).then(|| room_title(chatroom::RoomKind::Meeting, &room.code))),
        Stage::Start | Stage::Opening => None,
    }
}

/// How strong the link is: in a call the mean of the connections to the others (direct or relayed,
/// their round trips), else the meeting server's answer.
fn link_strength_now(s: &MeetState) -> nav::Strength {
    let paths: Vec<nav::PathSample> = s
        .remotes
        .iter()
        .filter_map(|r| r.path.map(|(direct, rtt_ms)| nav::PathSample { direct, rtt_ms }))
        .collect();
    let server = match s.room.as_ref() {
        Some(room) if room.worker.is_empty() => nav::ServerState::Unset,
        Some(room) if room.server_ok => nav::ServerState::Answering,
        Some(room) if room.server_pending => nav::ServerState::Asking,
        Some(_) => nav::ServerState::Silent,
        None => nav::ServerState::Unset,
    };
    nav::link_strength(&paths, server)
}

/// How often the battery is asked (ms): the engine reads the platform on its own thread, this only
/// copies the cached reading.
const BATTERY_EVERY_MS: u64 = 20_000;

/// Asks the engine for the battery when it was not asked lately; true when what the window shows
/// changed. A device without a battery (a desktop) shows none.
fn refresh_battery(s: &mut MeetState) -> bool {
    let now = now_ms(s);
    if s.battery_at_ms != 0 && now.saturating_sub(s.battery_at_ms) < BATTERY_EVERY_MS {
        return false;
    }
    s.battery_at_ms = now.max(1);
    let state = azul::sensor::BatteryState::query();
    let shown = (state.present && state.level_percent <= 100).then_some(ui::BatteryView {
        percent: state.level_percent,
        charging: state.charging,
    });
    if s.battery == shown {
        return false;
    }
    s.battery = shown;
    true
}

/// Whether the system refuses a device: asked and denied, or restricted by a policy (a parent, an
/// employer). Not asked yet is not a refusal: the request is on its way.
fn refused(state: PermissionState) -> bool {
    matches!(state, PermissionState::Denied | PermissionState::Restricted)
}

/// The system answered a permission request, or the person changed it in Settings: the camera and
/// the microphone are looked at again, and a refusal is told on the screen (the camera tile and the
/// level meter) instead of a black box and a bar that never moves.
extern "C" fn on_permission_changed(mut data: RefAny, info: CallbackInfo) -> Update {
    let camera = refused(info.get_permission_status(Capability::Camera));
    let microphone = refused(info.get_permission_status(Capability::Microphone));
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if s.camera_denied == camera && s.mic_denied == microphone {
        return Update::DoNothing;
    }
    s.camera_denied = camera;
    s.mic_denied = microphone;
    // the others see a refused microphone as muted
    send_state_to_all(&s);
    Update::RefreshDom
}

/// "Open settings" beside a refused camera: the system's page of AzMeet's camera permission (a refused permission is not
/// asked again, this is the way back).
extern "C" fn on_open_camera_settings(data: RefAny, info: CallbackInfo) -> Update {
    open_permission_settings(data, info, Capability::Camera)
}

/// The same beside a refused microphone.
extern "C" fn on_open_microphone_settings(data: RefAny, info: CallbackInfo) -> Update {
    open_permission_settings(data, info, Capability::Microphone)
}

/// Open the system's page of `capability`'s permission. A system with no such page (Linux) is told so in the notice,
/// with where to look, instead of a button that does nothing.
fn open_permission_settings(mut data: RefAny, mut info: CallbackInfo, capability: Capability) -> Update {
    if matches!(info.open_app_settings(capability), SettingsOpened::Opened) {
        return Update::DoNothing;
    }
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    s.notice = Text::key("azmeet-settings-unsupported");
    Update::RefreshDom
}

/// The app's callbacks, as the window wires them (`ui::Actions`).
const ACTIONS: ui::Actions = ui::Actions {
    mic: mic_toggle,
    cam: cam_toggle,
    share: call_ui::on_share,
    deafen: deafen_toggle,
    view: view_toggle,
    leave: on_leave,
    settings: on_settings_open,
    copy_link: on_copy_link,
    drop_packet: on_drop_video_packet,
    chat_text: on_chat_text,
    chat_key: on_chat_key,
    chat_send: on_chat_send,
    chat_blur: on_chat_blur,
    name_text: on_name_text,
    name_blur: on_name_blur,
    server_text: on_server_text,
    server_key: on_server_key,
    server_blur: on_server_blur,
    join_text: on_join_text,
    join: on_join,
    join_now: on_join_now,
    waiting_back: on_waiting_back,
    preview_retry: on_preview_retry,
    mic_choice: on_mic_choice,
    speaker_choice: on_speaker_choice,
    camera_choice: on_camera_choice,
    quality: on_quality,
    mirror: on_mirror,
    join_muted: on_join_muted,
    join_camera_off: on_join_camera_off,
    notifications: on_notifications,
    key: on_key,
    keyring: on_keyring_result,
    permission: on_permission_changed,
    open_camera_settings: on_open_camera_settings,
    open_microphone_settings: on_open_microphone_settings,
    retry_server: on_retry_server,
    schedule: on_schedule,
    schedule_start: on_schedule_start,
    schedule_minutes: on_schedule_minutes,
    room_back: on_room_back,
    room_leave: on_room_leave,
    room_copy: on_room_copy,
    admit: on_admit,
    verify: on_verify,
    way_out: room_view::on_way_out,
    test_speakers: on_test_speakers,
    test_mic: on_test_mic,
    connection_settings: on_connection_settings,
    unlock_key: on_unlock_key,
    relay_choice: on_relay_choice,
    relay_text: on_relay_text,
    relay_key: on_relay_key,
    relay_blur: on_relay_blur,
    direct_open: direct_call::on_open,
    direct_back: direct_call::on_back,
    direct_form: direct_call::on_form,
    direct_copy: direct_call::on_copy,
    direct_text: direct_call::on_text,
    direct_call: direct_call::on_call,
    direct_recent: direct_call::on_recent,
    direct_cancel: direct_call::on_cancel,
    direct_accept: direct_call::on_accept,
    direct_decline: direct_call::on_decline,
    transcribe: transcribe::on_toggle,
    transcribe_allow: transcribe::on_allow,
    transcribe_decline: transcribe::on_decline,
    transcribe_me: transcribe::on_setting,
    write_notes: write_notes::on_write,
};

/// Where the call's tiles stand in `window`; the tiles there is no room for are noted: they ask for no stream.
fn place_tiles(data: &mut RefAny, view: &ui::CallView, window: &ui_call::Window) -> ui_call::Geometry {
    let (_, others) = ui_call::split(view);
    let corner = data.downcast_ref::<MeetState>().and_then(|s| s.call.corner);
    let geometry = ui_call::geometry(window, view.stage.is_some(), others.len(), view.panel != ui::PanelView::Closed, corner, ui_call::shows_captions(view));
    let hidden: BTreeSet<tiles::Tile> = others.iter().skip(geometry.plan.tiles.len()).map(|t| t.tile).collect();
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        s.call.hidden = hidden;
        s.call.floats = geometry.plan.me_floats;
    }
    geometry
}

fn meet_layout(mut data: RefAny, info: &LayoutCallbackInfo) -> Dom {
    let Some((view, kit_ref)) = data
        .downcast_ref::<MeetState>()
        .map(|s| (snapshot(&s), s.kit.clone()))
    else {
        return Dom::create_body();
    };

    let first_layout = data
        .downcast_mut::<MeetState>()
        .map(|mut s| {
            let first = !s.devices_requested;
            s.devices_requested = true;
            first
        })
        .unwrap_or(false);
    if first_layout {
        let _request = AudioDeviceList::enumerate(data.clone(), on_devices_enumerated);
    }
    let window = ui_frame::window_of(view.frame.form, info);
    let geometry = place_tiles(&mut data, &view, &ui_record::below(&view.recording, &window));
    ui_frame::window(&view, &data, &kit_ref, &ACTIONS, &window, &geometry)
}

extern "C" fn meter_mounted(mut data: RefAny, info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        s.meter_bar = Some(info.get_hit_node());
    }
    Update::DoNothing
}

extern "C" fn meter_unmounted(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        s.meter_bar = None;
    }
    Update::DoNothing
}

/// A frame the camera or the screen widget cut for one of its consumers (one per rendition someone
/// shows): sent to whoever gets that rendition.
extern "C" fn send_feed_frame(
    mut data: RefAny,
    _info: CallbackInfo,
    frame: ConsumerFrame,
) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        let (track, height) = consumer_stream(frame.consumer.id);
        if track == CAMERA_WATCH {
            let now = now_ms(&s);
            s.cam_clock.heard(now);
        } else {
            send_video(&mut s, track, height, frame.frame);
        }
    }
    Update::DoNothing
}

/// A connection came up: the endpoint `node_id` on connection `handle`. True when the window changes.
fn peer_connected(s: &mut MeetState, handle: u64, node_id: String) -> bool {
    // A direct call's connection (made, expected, or someone calling).
    if let Some(changed) = direct_call::on_connected(s, handle, &node_id) {
        return changed;
    }
    // A connection for a room's chat (a room view's, a viewer of the call's room).
    if let Some(changed) = chat_link::on_connected(s, handle, &node_id) {
        return changed;
    }
    if !accepts_peers(s) {
        // Not in a meeting (after Leave): a peer that still dials is refused.
        if let Some(endpoint) = s.endpoint.as_ref() {
            endpoint.disconnect(handle);
        }
        eprintln!(
            "[azmeet] {}: refused {} (not in a meeting)",
            s.name,
            short_id(&node_id)
        );
        return false;
    }
    if has_another_connection(s, handle, &node_id) {
        refuse_second_connection(s, handle, &node_id);
        return false;
    }
    if !peer_announced(s, &node_id) {
        // Its signed announcement has not been read here yet: nothing goes to it, nothing
        // it sends is taken, until a read of the peers list confirms it (CRYPTO.md 10).
        eprintln!(
            "[azmeet] {}: {} connected; waiting for its signed announcement",
            s.name,
            short_id(&node_id)
        );
        if !s.pending.iter().any(|p| p.handle == handle) {
            s.pending.push(Pending {
                handle,
                node_id,
                polls: 0,
                held: Vec::new(),
            });
        }
        return false;
    }
    accept_peer(s, handle, node_id)
}

fn apply_link_event(s: &mut MeetState, event: &IrohEvent) -> bool {
    match event.kind {
        IrohEventKind::Ready => {
            eprintln!("[azmeet] {}: iroh endpoint ready", s.name);
            // For scripts: how another AzMeet calls this one directly (`direct_call.rs`).
            // The address names this computer's place in the network: no log has it.
            if said::Reader::now() == said::Reader::Script {
                println!("AZMEET_DIRECT_ADDRESS {}", event.text.as_str());
            }
            if let Some(room) = s.room.as_mut() {
                room.ticket = event.text.as_str().to_string();
            }
            s.link_status = String::from("waiting for a peer");
            true
        }
        IrohEventKind::PeerConnected => peer_connected(s, event.peer, event.text.as_str().to_string()),
        IrohEventKind::PeerDisconnected => {
            if chat_link::on_disconnected(s, event.peer) {
                // (perhaps it was waiting for a hello, too)
                s.direct.knocks.retain(|k| k.handle != event.peer);
                return false;
            }
            s.pending.retain(|p| p.handle != event.peer);
            let direct_changed = direct_call::on_disconnected(s, event.peer);
            let Some(gone) = forget_peer(s, event.peer) else {
                return direct_changed;
            };
            // (the other side can write what it likes there)
            let why = said::one_line(event.text.as_str());
            eprintln!("[azmeet] {}: {} disconnected: {why}", s.name, short_id(&gone.node_id));
            s.link_status = format!("disconnected: {why}");
            network_changed(s, false);
            // The last other person of a direct call left: the call is over.
            direct_call::end_if_alone(s);
            true
        }
        IrohEventKind::Error => {
            let why = said::one_line(event.text.as_str());
            eprintln!("[azmeet] {}: iroh error: {why}", s.name);
            s.link_status = format!("error: {why}");
            true
        }
        IrohEventKind::Message => apply_peer_state(s, event.peer, event.data.as_ref()),
        _ => false,
    }
}

/// A peer's call state (`audio::Control::State`: the microphone, the sound, the hand) or its reaction from connection `conn`.
/// True when the window changes.
fn apply_peer_state(s: &mut MeetState, conn: u64, bytes: &[u8]) -> bool {
    let state = match audio::decode_control(bytes) {
        Some(audio::Control::State(state)) => state,
        Some(audio::Control::Reaction(kind)) => {
            let Some(node_id) = s.remotes.iter().find(|r| r.handle == conn).map(|r| r.node_id.clone()) else {
                return false;
            };
            let (who, now) = (remote_name(s, &node_id), now_ms(s));
            return s.call.react(who, kind, now);
        }
        None => return false,
    };
    let Some(remote) = s.remotes.iter_mut().find(|r| r.handle == conn) else {
        return false;
    };
    if remote.state == Some(state) {
        return false;
    }
    remote.state = Some(state);
    let node_id = remote.node_id.clone();
    let label = format!("{} · connected", remote_name(s, &node_id));
    eprintln!(
        "[azmeet] {}: {}",
        s.name,
        audio::person_line(&label, Some(state))
    );
    true
}

/// A message a connection sent while it was pending ([`Pending::held`]), taken now that it is a
/// peer: its report, its capabilities, its call state. Media it sent then is gone (a keyframe
/// request brings the picture back).
fn replay_held(s: &mut MeetState, conn: u64, bytes: &[u8]) -> bool {
    let Some(sender) = s.remotes.iter().find(|r| r.handle == conn).map(|r| r.key) else {
        return false;
    };
    if let Some(sync) = routes::decode_sync(bytes) {
        return apply_sync(s, conn, sync);
    }
    if let Some(kind) = transcript::decode_consent(bytes) {
        return transcribe::on_consent(s, sender, kind);
    }
    if let Some(changed) = record_run::on_message(s, sender, bytes) {
        return changed;
    }
    match video_wire::decode_message(bytes) {
        Some(Message::Control(control)) => apply_video_control(s, conn, sender, None, control),
        Some(Message::Packet(..)) => false,
        None => apply_peer_state(s, conn, bytes),
    }
}

/// Whether a peer may connect: only in a meeting.
fn accepts_peers(s: &MeetState) -> bool {
    s.room
        .as_ref()
        .is_some_and(|room| matches!(room.stage, Stage::InRoom | Stage::Ended))
}

/// Whether the endpoint `node_id` is in the peers list as read last: a member's device signed its
/// announcement (`on_peers` keeps no other).
fn peer_announced(s: &MeetState, node_id: &str) -> bool {
    s.room
        .as_ref()
        .is_some_and(|room| room.peers.iter().any(|p| p.node_id == node_id))
}

/// Whether the peer `node_id` has another connection than `handle`, in the call or waiting for its announcement. A second one is a
/// duplicate: a peer that was dialed again while its first connection waited for the announcement was listed twice for the whole call,
/// with a tile each, and got its media twice.
fn has_another_connection(s: &MeetState, handle: u64, node_id: &str) -> bool {
    s.remotes.iter().any(|r| r.node_id == node_id && r.handle != handle)
        || s.pending.iter().any(|p| p.node_id == node_id && p.handle != handle)
}

/// A second connection of a peer that has one: this side closes it and keeps the first. The peer's own side closes the same one, as the
/// first it saw is the first this side saw.
fn refuse_second_connection(s: &MeetState, handle: u64, node_id: &str) {
    eprintln!(
        "[azmeet] {}: a second connection of {} is closed",
        s.name,
        short_id(node_id)
    );
    if let Some(endpoint) = s.endpoint.as_ref() {
        endpoint.disconnect(handle);
    }
}

/// The peer behind connection `handle` is in the call no more: its sound, its place as the speaker and what this side relays for it.
fn forget_peer(s: &mut MeetState, handle: u64) -> Option<Remote> {
    let pos = s.remotes.iter().position(|r| r.handle == handle)?;
    let gone = s.remotes.remove(pos);
    drop_audio(s, Some(gone.key));
    s.speaker.forget(gone.key);
    forget_relaying(s, &gone);
    // Dial again on the next poll if the peer is still listed.
    if let Some(room) = s.room.as_mut() {
        room.dialed.remove(&gone.node_id);
    }
    Some(gone)
}

/// Somebody who calls again before the end of their first connection was noticed (a direct call) is in the call once: the new
/// connection takes the place of the old one, whose end would else be taken for the end of the new one.
fn end_older_connections(s: &mut MeetState, handle: u64, node_id: &str) {
    let older: Vec<u64> = s.remotes.iter().filter(|r| r.handle != handle && r.node_id == node_id).map(|r| r.handle).collect();
    for old in older {
        eprintln!("[azmeet] {}: {} is here again, the older connection ends", s.name, short_id(node_id));
        direct_call::on_disconnected(s, old);
        forget_peer(s, old);
        if let Some(endpoint) = s.endpoint.as_ref() {
            endpoint.disconnect(old);
        }
    }
}

/// The peer `node_id` behind connection `handle` is in the call: its state, what this side codes,
/// and a new report for everyone.
fn accept_peer(s: &mut MeetState, handle: u64, node_id: String) -> bool {
    eprintln!("[azmeet] {}: connected to {}", s.name, short_id(&node_id));
    end_older_connections(s, handle, &node_id);
    s.link_status = format!("connected to {}", short_id(&node_id));
    if !s.remotes.iter().any(|r| r.handle == handle) {
        s.remotes.push(Remote::new(handle, node_id));
        if let Some(key) = s.remotes.last().map(|r| r.key) {
            s.proof.connected(key);
        }
    }
    send_state(s, &[handle]);
    // Whether this person lets the peer transcribe their voice (a peer that hears nothing never does).
    transcribe::send_consent(s, &[handle]);
    // Nobody is recorded by surprise: who joins while this device records hears so and is asked.
    if let Some(key) = s.remotes.iter().find(|r| r.handle == handle).map(|r| r.key) {
        record_run::connected(s, handle, key);
    }
    // What this side decodes and encodes; until the peer's answer arrives it gets JPEG.
    send_caps(s, &[handle]);
    // The new peer's tiles change what this side shows: everyone hears the new report.
    network_changed(s, true);
    true
}

/// After a read of the peers list: a pending connection whose announcement is there now joins
/// the call; one still unconfirmed after [`PENDING_POLLS`] reads is dropped. True when the window
/// changes.
fn settle_pending(s: &mut MeetState, fresh: bool) -> bool {
    let pending = std::mem::take(&mut s.pending);
    let mut changed = false;
    for mut p in pending {
        if has_another_connection(s, p.handle, &p.node_id) {
            refuse_second_connection(s, p.handle, &p.node_id);
            continue;
        }
        if peer_announced(s, &p.node_id) {
            changed |= accept_peer(s, p.handle, p.node_id);
            for bytes in std::mem::take(&mut p.held) {
                changed |= replay_held(s, p.handle, &bytes);
            }
            continue;
        }
        p.polls += u32::from(fresh);
        if p.polls >= PENDING_POLLS {
            eprintln!(
                "[azmeet] {}: dropped {}: no member signed its announcement",
                s.name,
                short_id(&p.node_id)
            );
            if let Some(endpoint) = s.endpoint.as_ref() {
                endpoint.disconnect(p.handle);
            }
        } else {
            s.pending.push(p);
        }
    }
    changed
}

/// Shows `picture` in the tile of `track` of the peer behind connection `peer`, once that tile
/// exists (it is laid out after the track's first packet).
fn show_picture(info: &mut TimerCallbackInfo, peer: u64, track: u32, picture: RawImage) {
    let Some(image) = ImageRef::create_rawimage(picture).into_option() else {
        return;
    };
    let marker = tile_marker(peer, track);
    let Some(node) = info
        .callback_info
        .get_node_id_by_marker(AzString::from(marker.as_str()))
        .into_option()
    else {
        return;
    };
    let index = node.node.into_raw();
    if index > 0 {
        info.callback_info.change_node_image(
            node.dom,
            NodeId { inner: index - 1 },
            image,
            UpdateImageType::Content,
        );
    }
}

extern "C" fn pump_link(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(endpoint) = data
        .downcast_ref::<MeetState>()
        .and_then(|s| s.endpoint.clone())
    else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let mut refresh = false;
    // The newest picture of each (peer, track), shown once every event is taken in.
    let mut pictures: BTreeMap<(u64, u32), RawImage> = BTreeMap::new();
    let mut had_events = false;
    while let Some(event) = endpoint.recv().into_option() {
        had_events = true;
        let Some(mut s) = data.downcast_mut::<MeetState>() else {
            continue;
        };
        refresh |= match event.kind {
            IrohEventKind::Frame | IrohEventKind::Message => {
                receive_item(&mut s, &endpoint, &event, &mut pictures)
            }
            _ => apply_link_event(&mut s, &event),
        };
    }
    // The codecs work on their own threads: what they finished since the last pump comes out
    // here - packets to send, pictures to show.
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        drain_decoders(&mut s, &mut pictures);
        drain_encoders(&mut s, &endpoint);
        // This side's chat messages to the peers of the call.
        peer_chat::flush(&mut s, &endpoint);
    }
    // What the peers' chat records changed: the lines, the files, the window.
    let chat_changes = data
        .downcast_mut::<MeetState>()
        .map(|mut s| peer_chat::take_changes(&mut s))
        .unwrap_or_default();
    for (room, changes) in chat_changes {
        let app = data.clone();
        let applied = data
            .downcast_mut::<MeetState>()
            .map(|mut s| apply_chat_changes(&mut s, &mut info.callback_info, &app, &room, changes));
        if let Some((update, follow_up)) = applied {
            refresh |= matches!(update, Update::RefreshDom);
            if let Some(job) = follow_up {
                spawn_http(&mut info.callback_info, app, job);
            }
        }
    }
    for ((peer, track), picture) in pictures {
        show_picture(&mut info, peer, track, picture);
    }
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        pump_pattern(&mut s);
    }
    pump_tone(&mut data, &mut info);
    let mut rearm = None;
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        let now = now_ms(&s);
        if !s.remotes.is_empty() && now.saturating_sub(s.stats_at_ms) >= STATS_EVERY_MS {
            s.stats_at_ms = now;
            network_tick(&mut s, &endpoint, &mut info.callback_info);
            note_people(&mut s);
            let lines: Vec<String> = s
                .remotes
                .iter()
                .map(|r| {
                    let stats = endpoint.peer_stats(r.handle);
                    format!(
                        "{}: {} · RTT {:.1} ms · sent {} · received {} · skipped {}",
                        remote_name(&s, &r.node_id),
                        if stats.direct { "direct" } else { "relayed" },
                        stats.rtt_us as f64 / 1000.0,
                        stats.frames_sent,
                        stats.frames_received,
                        stats.frames_skipped
                    )
                })
                .collect();
            s.link_status = lines.join("; ");
            eprintln!("[azmeet] {}: {}", s.name, s.link_status);
            for line in video_log_lines(&s) {
                eprintln!("[azmeet] {}: {line}", s.name);
            }
            for line in network_lines(&s) {
                eprintln!("[azmeet] {}: {line}", s.name);
            }
            // The statistics show only in their overlay: nothing on screen changes for them
            // while it is closed, or while its text stands still.
            if s.panel == SidePanel::Statistics {
                let shown = stats_lines(&s);
                if shown != s.stats_shown {
                    s.stats_shown = shown;
                    refresh = true;
                }
            }
        }
        // What the people agreed to be transcribed, the lines the stream gave, the file.
        refresh |= transcribe::pump_all(&mut s, &mut info.callback_info, &app);
        // Notes are written after a call: one that was going on when this call began is stopped.
        write_notes::stop_for_call(&mut s);
        // The chat that arrived, the people met: into the meeting's folder. A direct call taken
        // on the way is a recent call in the settings.
        flush_files(&mut s, &mut info.callback_info, &app);
        save_prefs(&mut s, &mut info.callback_info);
        // Media flows (or is due) when something arrived, this side sends audio or video to
        // someone, or a stream is being decoded: the pump runs fast; else it slows down.
        let busy = had_events
            || (!s.remotes.is_empty() && (s.mic_on || !my_streams(&s).is_empty()));
        rearm = s.pace.after_pump(busy, now);
    }
    if let Some(interval) = rearm {
        // A timer keeps its interval: a new pace is a new timer, and this one ends.
        let get_time = info.callback_info.get_system_time_fn();
        info.callback_info.add_timer(
            TimerId::unique(),
            Timer::create(data.clone(), pump_link, get_time)
                .with_interval(Duration::System(SystemTimeDiff::from_millis(interval))),
        );
        return if refresh {
            TimerCallbackReturn::terminate_and_refresh_dom()
        } else {
            TimerCallbackReturn::terminate_unchanged()
        };
    }
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// What the statistics overlay shows: the codec, the link, every stream sent and received, the
/// audio, the network plan.
fn stats_lines(s: &MeetState) -> Vec<String> {
    let mut lines = vec![codec_status(s), s.link_status.clone()];
    lines.extend(video_lines(s));
    lines.extend(audio_lines(s));
    lines.extend(network_lines(s));
    lines
}

// ==== Chat: the room's end-to-end encrypted chat on the meeting server (`chatroom.rs`) ====

/// This side writes `text` in the chat of the room on screen (the room view's, else the call's):
/// listed at once, sealed and sent by the next `chat_tick`. False for an empty message, or no
/// room to write in.
fn send_chat(s: &mut MeetState, text: &str) -> bool {
    let Some(id) = active_room_id(s) else {
        return false;
    };
    let Some(me) = s.identity.as_ref() else {
        return false;
    };
    let Some(chat) = s.chats.get_mut(&id) else {
        return false;
    };
    let sent = chat.send(me, text, wall_ms()).is_some();
    if sent {
        s.watch.wrote(&chat.server);
        s.unsaved.chats.insert(id);
    }
    sent
}

/// One line per connected peer whose audio arrived: what its jitter buffer took in and played,
/// whether it waits to fill up (the peer went quiet), and who passes it on.
fn audio_lines(s: &MeetState) -> Vec<String> {
    let Some(shared) = s.playout.as_ref() else {
        return Vec::new();
    };
    let playout = lock(shared);
    let lines: Vec<String> = s
        .remotes
        .iter()
        .filter_map(|r| {
            let jitter = playout.peers.get(&r.key)?;
            let mut line = audio::audio_line(
                &remote_name(s, &r.node_id),
                &jitter.stats(),
                jitter.buffered(),
            );
            if !jitter.is_playing() {
                line.push_str(", filling up");
            }
            if let Some(via) = s.plan.parent(s.me, r.key).filter(|p| *p != r.key) {
                line.push_str(&format!(", via {}", name_of(s, via)));
            }
            Some(line)
        })
        .collect();
    lines
}

/// How often the level meter may move: 10 times a second reads as live, and each move repaints
/// the meter (50 moves a second, one per audio chunk, repainted it for every chunk).
const METER_INTERVAL_MS: u64 = 100;

/// The level meter's new value (azul's `LevelMeter` scale: the RMS on -60..0 dB), when the
/// meter's throttle lets it move (by half a percent or more, [`METER_INTERVAL_MS`] or more after
/// the last move) and the meter is shown.
fn meter_change(s: &mut MeetState, samples: &[f32]) -> Option<(DomNodeId, f32)> {
    let level = LevelMeter::level_of(AudioFrame {
        sample_rate: MIC_RATE,
        channels: 1,
        samples: F32Vec::from(samples.to_vec()),
    })
    .round();
    let now = now_ms(s);
    let level = s.meter.next(level, now).into_option()?;
    s.mic_level = level;
    s.meter_bar.map(|bar| (bar, level))
}

/// Moves the meter in place (its segments and its accessibility value; no rebuild).
fn show_level(info: CallbackInfo, bar: DomNodeId, level: f32) {
    LevelMeter::update_level(info, bar, level);
}

/// Every pump while the microphone is the tone: the samples due since the last pump, sent like
/// microphone audio.
fn pump_tone(data: &mut RefAny, info: &mut TimerCallbackInfo) {
    let meter = data.downcast_mut::<MeetState>().and_then(|mut guard| {
        let s = &mut *guard;
        let (source, started) = s.tone.as_mut()?;
        let samples = source.take(started.elapsed().as_millis() as u64);
        let rate = source.sample_rate();
        if samples.is_empty() {
            return None;
        }
        send_audio(s, rate, 1, &samples);
        s.sound_check.feed(rate, 1, &samples);
        meter_change(s, &samples)
    });
    if let Some((bar, level)) = meter {
        show_level(info.callback_info, bar, level);
    }
}

// ==== The sound check: the speaker test and the test clip (the rules are in soundcheck.rs) ====

/// How often the sound check looks at the clock while it runs: the recording's countdown and the
/// end of what plays need no finer step.
const SOUND_CHECK_TICK_MS: u64 = 100;

/// The sound check as the window shows it at `now`.
fn sound_check_state(s: &MeetState, now: u64) -> ui::SoundCheckState {
    match s.sound_check.phase() {
        soundcheck::Phase::Idle => ui::SoundCheckState::Idle,
        soundcheck::Phase::Recording { .. } => ui::SoundCheckState::Recording {
            seconds_left: s.sound_check.seconds_left(now),
        },
        soundcheck::Phase::Playing { clip: true, .. } => ui::SoundCheckState::PlayingClip,
        soundcheck::Phase::Playing { clip: false, .. } => ui::SoundCheckState::PlayingChime,
    }
}

/// Hands the sound check's packets to the playout thread, in place of any it still plays.
fn play_check(s: &mut MeetState, rate: u32, packets: Vec<Vec<i16>>) {
    let play = s.play_audio;
    let speaker = s.speaker_name.clone();
    let shared = s.playout.get_or_insert_with(|| start_playout(play, speaker));
    let mut playout = lock(shared);
    playout.check = packets.into();
    playout.check_rate = rate;
}

/// Drops what the sound check still had to play.
fn stop_check_playback(s: &MeetState) {
    if let Some(shared) = s.playout.as_ref() {
        lock(shared).check.clear();
    }
}

/// Starts the sound check's timer unless it runs already. Called after the state's borrow is
/// given back: the timer holds a clone of `data`.
fn start_sound_check_timer(data: &RefAny, info: &mut CallbackInfo, needed: bool) {
    if !needed {
        return;
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data.clone(), sound_check_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(SOUND_CHECK_TICK_MS))),
    );
}

/// Marks the sound check's timer as running; true when it has to be started.
fn claim_sound_check_timer(s: &mut MeetState) -> bool {
    !std::mem::replace(&mut s.sound_check_ticking, true)
}

/// "Test speakers": the chime plays through the speaker, in place of any check that runs.
extern "C" fn on_test_speakers(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let needed = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let now = now_ms(s);
        let packets = s.sound_check.start_chime(MIC_RATE, now);
        play_check(s, MIC_RATE, packets);
        sync_mic(s);
        println!("AZMEET_SOUND_CHECK speakers");
        claim_sound_check_timer(s)
    };
    start_sound_check_timer(&data, &mut info, needed);
    Update::RefreshDom
}

/// "Record a test clip": the microphone is recorded for a few seconds (opened for it while it is
/// muted) and then played back. A click while it records or plays the clip back stops it.
extern "C" fn on_test_mic(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let needed = {
        let Some(mut guard) = data.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let now = now_ms(s);
        let busy = matches!(
            s.sound_check.phase(),
            soundcheck::Phase::Recording { .. } | soundcheck::Phase::Playing { clip: true, .. }
        );
        if busy {
            s.sound_check.cancel();
            stop_check_playback(s);
            sync_mic(s);
            return Update::RefreshDom;
        }
        s.sound_check.start_recording(now);
        s.sound_check_shown = s.sound_check.seconds_left(now);
        // A chime still playing stops: the clip must not record it.
        stop_check_playback(s);
        sync_mic(s);
        println!("AZMEET_SOUND_CHECK recording");
        claim_sound_check_timer(s)
    };
    start_sound_check_timer(&data, &mut info, needed);
    Update::RefreshDom
}

/// Every [`SOUND_CHECK_TICK_MS`] while the sound check runs: the tone microphone's samples (a
/// headless run's), the countdown, the recorded clip handed to the playout, the end. The timer
/// ends with the check.
extern "C" fn sound_check_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let tone = data
        .downcast_ref::<MeetState>()
        .is_some_and(|s| s.tone_mic && s.sound_check.records());
    if tone {
        pump_tone(&mut data, &mut info);
    }
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let s = &mut *guard;
    let now = now_ms(s);
    let changed = match s.sound_check.tick(now) {
        soundcheck::Tick::Nothing => {
            let left = s.sound_check.seconds_left(now);
            left != std::mem::replace(&mut s.sound_check_shown, left)
        }
        soundcheck::Tick::Play(rate, packets) => {
            play_check(s, rate, packets);
            sync_mic(s);
            println!("AZMEET_SOUND_CHECK playing");
            true
        }
        soundcheck::Tick::Ended => {
            sync_mic(s);
            println!("AZMEET_SOUND_CHECK ended {:?}", s.sound_check.outcome());
            true
        }
    };
    if s.sound_check.phase() == soundcheck::Phase::Idle {
        s.sound_check_ticking = false;
        return if changed {
            TimerCallbackReturn::terminate_and_refresh_dom()
        } else {
            TimerCallbackReturn::terminate_unchanged()
        };
    }
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// The code of a waiting room's preview (`abc-defg-hij`, `--screen waiting` with no meeting
/// server): a made-up meeting no server knows, so no key and no secret go with it.
fn gen_link() -> String {
    let n = azul_storage::ids::random_seed();
    format!(
        "{:03x}-{:04x}-{:03x}",
        (n & 0xfff) as u16,
        ((n >> 12) & 0xffff) as u16,
        ((n >> 28) & 0xfff) as u16,
    )
}

/// Whether an endpoint bound for `relay` also announces itself on the local network and looks for the
/// others there (the engine's local-network discovery, mDNS): when a feature asks for it (`wanted`: a
/// direct call by its bare id finds the peer by its key on the local network, so the direct-call screen
/// asks), and always with no relay at all, where it is the way peers find each other. The rooms do not
/// need it with a relay: the meeting server's peers list gives each peer's ticket, which carries its
/// direct addresses and its relay, so they meet through the relay and still form direct paths over the
/// LAN. Off, nothing is announced or browsed, and on iOS and macOS the system's question about the local
/// network does not come with the bind.
fn lan_for(relay: &Relay, wanted: bool) -> bool {
    wanted || matches!(relay, Relay::Off)
}

/// This side's iroh endpoint with the relays of `relay`; `relay_only` (`--relay-only`) binds no
/// UDP socket at all, so no direct path forms and every packet goes through the relay. `lan`: a
/// feature asks for the local network (`lan_for`).
fn bind_endpoint(relay: &Relay, relay_only: bool, lan: bool) -> IrohEndpoint {
    let config = IrohConfig::create(ALPN);
    let config = match relay {
        Relay::Off => config.with_relay_mode(IrohRelayMode::Disabled),
        Relay::Default => config.with_relay_mode(IrohRelayMode::Default),
        Relay::Custom(url) => config
            .with_relay_mode(IrohRelayMode::Custom)
            .with_relay_url(url.as_str()),
    };
    IrohEndpoint::bind(config.with_relay_only(relay_only).with_local_discovery(lan_for(relay, lan)))
}

/// `--relay-only` (`AZMEET_RELAY_ONLY=1`): never a direct path.
fn relay_only() -> bool {
    setting_on("AZMEET_RELAY_ONLY")
}

/// Whether everything this side sends goes through relays: the switch says so, or "Without IP addresses" is chosen on the
/// direct-call screen. It is about the whole endpoint. A connection tells the other side every IP address of the endpoint as soon
/// as it stands, so an endpoint that has some cannot keep them from one person.
fn through_relays_only(s: &MeetState) -> bool {
    relay_only() || s.direct.form == direct::AddressForm::WithoutAddresses
}

/// What the statistics' Network section starts with: how this side's packets may travel.
fn transport_line(s: &MeetState) -> Option<String> {
    let room = s.room.as_ref()?;
    Some(format!(
        "Transport: {}",
        rooms::transport_label(&room.relay, through_relays_only(s))
    ))
}

fn bind_failure(endpoint: &IrohEndpoint) -> String {
    match endpoint.recv().into_option() {
        Some(event) if event.kind == IrohEventKind::Error => event.text.as_str().to_string(),
        _ => String::from("the iroh endpoint did not bind"),
    }
}

/// The name others see: `--name`, else the one typed in the lobby last time, else
/// `AZMEET_NAME`, else the account's full name (what the system's login window shows), else
/// the login name.
fn display_name() -> String {
    if let Some(name) = launch_args().name.clone().filter(|n| !n.trim().is_empty()) {
        return name.trim().to_string();
    }
    if let Some(name) = store::Prefs::read(saved_settings()).name {
        return name;
    }
    let set = |key: &str| {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    set("AZMEET_NAME")
        .or_else(account_full_name)
        .or_else(|| set("USER"))
        .or_else(|| set("USERNAME"))
        .unwrap_or_else(|| t("azmeet-guest"))
}

/// The account's full name: on macOS what `id -F` says, elsewhere the first field of the
/// account's GECOS entry (`getent passwd`); `None` when the system keeps none.
fn account_full_name() -> Option<String> {
    use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
    // the window may wait for it, and `getent` can ask a server of the company
    let ask = |program, words: &[&str]| Run::new(Program::of_the_system(program), words, Env::ours(&[SYSTEM]), Time::AtMost(std::time::Duration::from_millis(500))).run().ok();
    let ran = if cfg!(target_os = "macos") {
        ask("id", &["-F"])?
    } else if cfg!(unix) {
        // no name of an account begins with `-`: it would be an option
        let user = std::env::var("USER").ok().filter(|user| !user.starts_with('-'))?;
        ask("getent", &["passwd", &user])?
    } else {
        return None;
    };
    if !ran.went_well() {
        return None;
    }
    let text = ran.out.text();
    if cfg!(target_os = "macos") {
        full_name_of(text.trim())
    } else {
        full_name_of(text.trim().split(':').nth(4)?)
    }
}

/// A full name as the account keeps it: the GECOS field's first part (`Felix Schütt,Room 1`),
/// trimmed; `None` when empty.
fn full_name_of(gecos: &str) -> Option<String> {
    let name = gecos.split(',').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Host (IPv6 without brackets) and port of an http(s) address.
fn server_address(url: &str) -> Option<(String, u16)> {
    let parsed = Url::parse(url).into_result().ok()?;
    let host = parsed
        .host
        .as_str()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    if !(parsed.is_http() || parsed.is_https()) || host.is_empty() {
        return None;
    }
    Some((host, parsed.effective_port()))
}

/// Where the Azlin services are for this run, as azlin-appkit's shared config resolves them
/// (`azlin_config::resolve_endpoints`): the profile's addresses (`local`, the default: the local
/// stack's; `production`: n0's relays and the live meetings service), under the config file's
/// `endpoints` (`AZLIN_CONFIG`, else `~/.azlin/config.json`), under the environment
/// (`AZMEET_WORKER`, `AZMEET_RELAY`, `AZLIN_PROFILE`), under the switches (`--worker`,
/// `--relay`). A `--shot` run (a screenshot fixture) reads no config file, as the kit does.
fn azlin_endpoints() -> &'static azlin_config::EffectiveEndpoints {
    static RESOLVED: std::sync::OnceLock<azlin_config::EffectiveEndpoints> =
        std::sync::OnceLock::new();
    RESOLVED.get_or_init(|| {
        let args = launch_args();
        let flags = azlin_config::EndpointFlags {
            meet: args.switch(args::WORKER_VAR).map(String::from),
            relay: args.switch("AZMEET_RELAY").map(String::from),
            ..azlin_config::EndpointFlags::default()
        };
        let home = FilePath::get_home_dir()
            .into_option()
            .map(|dir| std::path::PathBuf::from(dir.inner.as_str()));
        let path = if args.kit.shot.is_some() {
            None
        } else {
            azlin_config::config_path(
                std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(),
                home.as_deref(),
            )
        };
        let loaded = path.map(|path| {
            let (config, problem) = azlin_config::AzlinConfig::load(&path);
            if let Some(problem) = problem {
                eprintln!("[azmeet] {}: {problem}", path.display());
            }
            (path, config)
        });
        let file = loaded
            .as_ref()
            .map(|(path, config)| (path.as_path(), &config.endpoints));
        let env = |var: &str| std::env::var(var).ok();
        let resolved = azlin_config::resolve_endpoints(file, &env, &flags);
        for endpoint in [azlin_config::Endpoint::Meet, azlin_config::Endpoint::Relay] {
            for (source, raw, why) in &resolved.get(endpoint).rejected {
                eprintln!(
                    "[azmeet] {} from {} passed over: {raw:?} {why}",
                    endpoint.key(),
                    source.label()
                );
            }
        }
        resolved
    })
}

/// The shared config's value of `endpoint` as AzMeet takes it: not a profile's built-in address
/// in a screenshot run (`--shot` renders the same everywhere), and not the switch's (AzMeet weighs
/// its switches itself). With where it came from.
fn shared_endpoint(endpoint: azlin_config::Endpoint) -> Option<(&'static str, String)> {
    let resolved = azlin_endpoints().get(endpoint);
    if azlin_endpoints().is_off(endpoint) {
        return Some((rooms::SERVER_OFF, resolved.source.label()));
    }
    let value = resolved.value.as_deref()?;
    let shot = launch_args().kit.shot.is_some();
    match resolved.source {
        azlin_config::Source::Env(_) | azlin_config::Source::File(_) => {}
        azlin_config::Source::Profile(_) | azlin_config::Source::BuiltIn if !shot => {}
        _ => return None,
    }
    Some((value, resolved.source.label()))
}

/// The meetings service at start and where it came from (for the log and the settings), asked
/// nothing yet: `--worker` (this run only), else the one saved last time
/// (the settings' field), else the shared Azlin config's (`AZMEET_WORKER`, else its file's
/// `endpoints.meet`), else one built in at build time (`AZMEET_DEFAULT_WORKER`), else the config
/// profile's (`local`: the local stack's `http://127.0.0.1:8790`), else none - the settings ask
/// for one. A headless run without a data root of its own reads no settings, so nothing
/// saved outranks the configuration there.
fn meeting_server() -> (String, String) {
    let saved = store::Prefs::read(saved_settings()).server;
    let flag = launch_args().switch(args::WORKER_VAR);
    // the production server is set at build time: empty in a build without one, which is this
    // constant's value here and not the answer of every build
    #[allow(clippy::const_is_empty)]
    let none_built_in = PRODUCTION_WORKER.is_empty();
    let shared = shared_endpoint(azlin_config::Endpoint::Meet).filter(|_| {
        // A meeting server built in at build time outranks a profile's.
        !matches!(
            azlin_endpoints().get(azlin_config::Endpoint::Meet).source,
            azlin_config::Source::Profile(_) | azlin_config::Source::BuiltIn
        ) || none_built_in
    });
    let (url, source) = rooms::server_choice(
        flag,
        saved.as_deref(),
        shared.as_ref().map(|(value, _)| *value),
        PRODUCTION_WORKER,
    );
    let from = match source {
        rooms::ServerSource::CommandLine => String::from("--worker"),
        rooms::ServerSource::Saved => t("azmeet-server-saved"),
        rooms::ServerSource::Environment => shared.map(|(_, label)| label).unwrap_or_default(),
        rooms::ServerSource::BuiltIn => t("azmeet-server-built-in"),
        rooms::ServerSource::Unset => t("azmeet-server-none-set"),
    };
    (url, from)
}

/// Whether [`meeting_server`] found none because somebody said so (`off`), the closest word to the person first.
fn server_taken_out() -> bool {
    let off = |value: Option<&str>| value.is_some_and(|v| v.trim().eq_ignore_ascii_case(rooms::SERVER_OFF));
    let saved = store::Prefs::read(saved_settings()).server;
    let flag = launch_args().switch(args::WORKER_VAR);
    off(flag) || (flag.is_none() && (off(saved.as_deref()) || (saved.is_none() && azlin_endpoints().is_off(azlin_config::Endpoint::Meet))))
}

/// The command line this run was started with (`args.rs`), read once by [`start`].
static ARGS: std::sync::OnceLock<args::Args> = std::sync::OnceLock::new();

fn launch_args() -> &'static args::Args {
    ARGS.get_or_init(args::Args::default)
}

/// AzMeet's setting `var` (`AZMEET_RELAY`): its switch (`--relay`), else the environment
/// variable (older scripts); trimmed, `None` when unset or blank (`args.rs`).
fn setting(var: &str) -> Option<String> {
    launch_args().setting(var)
}

/// Whether the setting `var` is on: its switch (`--test-tone`) was given, or the environment
/// variable is `1` (`AZMEET_TEST_TONE=1`).
fn setting_on(var: &str) -> bool {
    launch_args().on(var)
}

/// The app theme and the mode of this run: `--theme` / `--mode` (this run only), else the saved
/// ones.
fn launch_look() -> (azul_appkit::Theme, azul_appkit::ModePref) {
    saved_settings().effective(&launch_args().kit)
}

/// The settings screen the command line asked for, and what the settings remember, on a
/// participant's state.
fn apply_launch_args(s: &mut MeetState) {
    if launch_args().screen == args::Screen::Settings {
        kit::open_settings(&s.kit, launch_args().kit.category.as_deref());
    }
    let prefs = kit_prefs(&s.kit);
    s.quality = prefs.quality.min(QUALITY_CAPS.len() - 1);
    s.camera_choice = prefs.camera.min(CAMERAS.len() - 1);
    s.mirror = prefs.mirror;
    s.join_muted = prefs.join_muted;
    s.join_camera_off = prefs.join_camera_off;
    s.notifications = prefs.notifications;
    s.transcribe_me = prefs.transcribe_me;
    s.transcribe_answers = transcribe::Answers::from_saved(&prefs.transcribe_asked);
    s.mic_name = prefs.microphone;
    s.speaker_name = prefs.speaker;
    s.direct.recents = direct::recents_from_text(prefs.direct_calls.as_deref().unwrap_or_default());
    s.direct.form = if prefs.relays_only { direct::AddressForm::WithoutAddresses } else { direct::AddressForm::WithAddresses };
}

pub fn start() {
    match args::parse(std::env::args().skip(1)) {
        Ok(parsed) if parsed.help => {
            print!("{}", args::usage());
            return;
        }
        Ok(parsed) => {
            let _ = ARGS.set(parsed);
        }
        Err(why) => {
            eprintln!("AzMeet: {why}");
            std::process::exit(2);
        }
    }
    // The words first: the meeting server's first check is said before the window or its kit
    // exists, in the language `--language` or the settings file chose (the system's otherwise).
    let language = launch_args()
        .kit
        .language
        .unwrap_or_else(|| saved_settings().language());
    let _words = crate::l10n::speak(language);
    let (worker, from) = meeting_server();
    start_rooms(worker, &from);
}

/// The relays for a meetings service at `worker`: `--relay` (this run only), else `saved` (the
/// one picked in the settings), else the shared Azlin config's (`AZMEET_RELAY`, its file's
/// `endpoints.relay`, Azlin's relay for Azlin's profiles), else none for a meetings service on
/// this machine and the public iroh relays for any other (`rooms::relay_setting_of`,
/// `rooms::relay_choice`).
fn relay_for(worker: &str, saved: Option<&str>) -> Relay {
    let host = server_address(worker)
        .map(|(host, _)| host)
        .unwrap_or_default();
    let setting = rooms::relay_setting_of(launch_args().switch("AZMEET_RELAY"), saved, shared_relay_setting());
    rooms::relay_choice(setting, &host)
}

/// The relay setting of the shared Azlin config: one the environment or the config file names, or the
/// profile's unless that is n0's default (Azlin's profiles name Azlin's relay): `rooms::shared_relay`.
fn shared_relay_setting() -> Option<&'static str> {
    let resolved = azlin_endpoints().get(azlin_config::Endpoint::Relay);
    match resolved.source {
        azlin_config::Source::Env(_) | azlin_config::Source::File(_) => {
            rooms::shared_relay(resolved.value.as_deref(), false)
        }
        azlin_config::Source::Profile(_) => rooms::shared_relay(resolved.value.as_deref(), true),
        _ => None,
    }
}

/// The room session the window starts with, for the meetings service at `worker` (`from`:
/// where its address came from) and the relays `relay`.
fn room_at_start(worker: String, relay: Relay, from: &str) -> RoomSession {
    let mut room = RoomSession::new(worker, relay);
    // Never checked: the first room tick (and the window's start) asks at once.
    room.checked_at = 0;
    room.server_pending = !room.worker.is_empty();
    room.server_out = room.worker.is_empty() && server_taken_out();
    room.server_status = if room.worker.is_empty() {
        no_server_notice()
    } else {
        say("azmeet-asking-server-from", &[("server", Arg::from(room.worker.as_str())), ("from", Arg::from(from))])
    };
    room
}

/// The window with the start screen, talking to the meeting server at `worker` (none when
/// empty; `from`: where its address came from). The server is asked once the window is up
/// (`startup`); an unreachable or missing one is said on the start screen and, with a Retry
/// button, under the settings' field: nothing else opens instead.
// An unused `wish` is a link that the open window never gets. An unused `keeper` frees the data folder at the end of this function, and a
// second AzMeet writes over the files of this one.
#[deny(unused_variables)]
fn start_rooms(worker: String, from: &str) {
    let saved = store::Prefs::read(saved_settings());
    let relay = relay_for(&worker, saved.relay.as_deref());
    // (what `through_relays_only` says once the window's state stands)
    let relays_only = relay_only() || saved.relays_only;
    let name = display_name();
    if relay_only() && relay == Relay::Off {
        eprintln!(
            "[azmeet] {name}: --relay-only needs a relay (--relay <url> or --relay default): \
             nothing can carry a packet"
        );
    }
    // For scripts: how this side's packets may travel (the relay phase of azmeet_e2e.py).
    println!(
        "AZMEET_TRANSPORT {}",
        rooms::transport_label(&relay, relays_only)
    );
    let wish = wish::Wish::of_start(launch_args(), setting);
    let keeper = files_root().and_then(|root| wish::keep(root, &wish));
    let mut me = MeetState::new(&name, make_kit());
    me.keeper = keeper;
    let room = room_at_start(worker.clone(), relay.clone(), from);
    if worker.is_empty() {
        me.notice = no_server_notice();
    }
    // Nothing is bound here: the endpoint is bound when the first thing that needs it starts (a meeting entered, a room's view opened, a
    // direct call: `connection::ensure_endpoint`). A bind starts the engine's network: on iOS and macOS the system asks about the local
    // network then, and on Android the activity does not exist yet when this runs from the library's constructor (the engine refuses
    // then, "the Android context is not ready"). The start screen and the settings need no endpoint, and say nothing about one.
    eprintln!(
        "[azmeet] {name}: network not started (relays {relay:?}{}), meeting server {} ({from})",
        if relays_only { ", relay only" } else { "" },
        if worker.is_empty() { "none" } else { worker.as_str() }
    );
    me.link_status = String::from("not in a meeting");
    me.room = Some(room);
    // The rooms this device is in (their chats come back once its identity is loaded).
    match files_root().map(store::load_index) {
        Some(read) => take_index(&mut me, read),
        None => {}
    }
    configure_audio(&mut me);
    // The H.264 probe opens codecs: it runs from the window's create callback (`startup`), not here,
    // where Android runs the library's constructor (no context yet, the linker's lock held).
    configure_video(&mut me, &VideoSupport::not_probed());
    configure_network(&mut me);
    apply_launch_args(&mut me);
    // No device opens here: the camera and the microphone open when the user turns one on or starts or
    // joins a meeting (`apply_join_defaults`), so a fresh install shows no permission dialog at launch.
    run(me);
}

/// The app with its one window.
fn run(me: MeetState) {
    let me_form = me.form;
    let (theme, mode) = launch_look();
    let mut config = AppConfig::create()
        .with_theme(AzString::from(theme.name()))
        .with_mode(mode_option(mode.index()));
    let _words = crate::l10n::register(&mut config);
    // The kit's icons: Material, and Haiku's under flora with `azul-appkit/haiku-icons`.
    kit::add_kit_icons(&mut config);
    // Calmet UI, the typeface of every Azlin app.
    azul_appkit::typeface::use_calmet(&mut config);
    // The rooms and the call a phone cannot be started with (no meeting server in a scenario): the
    // scenario files and the debug server load them through ops.
    e2e_ops::register_ops(&mut config);
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(me), config);
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    window.create_callback = Some(Callback::create(startup)).into();
    // azlin-appkit's `--size WxH`, else 1100 x 720 (a phone's size for the phone's preset).
    let default_size = if me_form == azul::widgets::FormFactor::Phone { ui_frame::PHONE_WINDOW } else { (1100.0, 720.0) };
    let (width, height) = launch_args().kit.size.unwrap_or(default_size);
    window.window_state.size.dimensions = LogicalSize::create(width, height);
    window.window_state.title = AzString::from("AzMeet");
    app.run(window);
}

#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

#[cfg(test)]
mod header_tests;
#[cfg(test)]
mod leave_test;
#[cfg(test)]
mod room_title_tests;
#[cfg(test)]
mod startup_tests;
#[cfg(test)]
mod guest_tests;

#[cfg(test)]
mod service_down_tests {
    use super::*;

    /// The start screen with no meetings service set.
    fn lobby_without_a_service() -> MeetState {
        let mut s = MeetState::new("Ada", make_kit());
        s.room = Some(RoomSession::new(String::new(), rooms::Relay::Default));
        s
    }

    #[test]
    fn without_a_meetings_service_a_new_meeting_opens_its_waiting_room_with_the_camera_on() {
        let _words = crate::l10n::in_english();
        let mut s = lobby_without_a_service();
        let _ = open_local_meeting(&mut s, Text::key("azmeet-preview-no-server"));
        let room = s.room.as_ref().expect("a room");
        assert_eq!(room.stage, Stage::Waiting, "the waiting room opens");
        let view = snapshot(&s);
        assert!(view.cam, "its camera preview is on");
        let waiting = view.waiting.expect("the waiting room's facts");
        assert!(waiting.local, "it says the meeting is made here, with Retry");
        assert!(waiting.code.contains('-'), "a code made here: {}", waiting.code);
    }

    #[test]
    fn the_name_is_the_accounts_full_name_without_its_extra_fields() {
        assert_eq!(full_name_of("Felix Schütt").as_deref(), Some("Felix Schütt"));
        assert_eq!(full_name_of(" Felix Schütt ,Room 1,,").as_deref(), Some("Felix Schütt"));
        assert_eq!(full_name_of(""), None);
        assert_eq!(full_name_of(",,,"), None);
    }

    #[test]
    fn the_start_screen_opens_no_device_until_the_user_turns_one_on() {
        let _words = crate::l10n::in_english();
        let s = lobby_without_a_service();
        let view = snapshot(&s);
        assert!(matches!(view.screen, ui::UiScreen::Lobby), "the start screen");
        assert!(!view.cam, "no camera is open at launch: it would ask for its permission before anything needs it");
        assert!(!view.mic, "nor the microphone");
    }
}

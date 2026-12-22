//! AzReview's DOM ids, each name defined ONCE with the app's `__azreview_`
//! prefix (user ruling 2026-10-02).

use azul::str::String as AzString;

/// The sheet strip (the virtual view the pages scroll in), as text: the
/// page rail looks it up by its id attribute.
pub const STRIP_NAME: &str = "__azreview_sheet-strip";

pub const STRIP: AzString = AzString::from_const_str(STRIP_NAME);
/// The file list (in the flyout).
pub const FILES: AzString = AzString::from_const_str("__azreview_files");
/// The flyout the files show in, over the pages.
pub const FLYOUT: AzString = AzString::from_const_str("__azreview_flyout");
/// The title row's switch that flies the files out and folds them away.
pub const SIDEBAR_TOGGLE: AzString = AzString::from_const_str("__azreview_sidebar-toggle");
/// The page numbers' row, as text: the strip's scroll looks it up to keep
/// the lit number in view.
pub const PAGES_NAME: &str = "__azreview_pages";

pub const PAGES: AzString = AzString::from_const_str(PAGES_NAME);
/// The page rail's record, save and settings buttons.
pub const RECORD: AzString = AzString::from_const_str("__azreview_record");
pub const SAVE: AzString = AzString::from_const_str("__azreview_save");
pub const SETTINGS: AzString = AzString::from_const_str("__azreview_settings");
/// The side column of notes, its title row's switch, its hint when empty, its "listening" pill, its
/// stop button.
pub const SYMBOLS_STATUS: AzString = AzString::from_const_str("__azreview_symbols-status");
pub const BACK: AzString = AzString::from_const_str("__azreview_back");
pub const BAR_MORE_DONE: AzString = AzString::from_const_str("__azreview_bar-more-done");
pub const BAR_FEWER_DONE: AzString = AzString::from_const_str("__azreview_bar-fewer-done");
pub const LISTENING: AzString = AzString::from_const_str("__azreview_listening");
pub const DICTATION_STOP: AzString = AzString::from_const_str("__azreview_dictation-stop");
/// The settings page's dictation rows.
pub const SETTING_INPUT: AzString = AzString::from_const_str("__azreview_setting-input");
pub const SETTING_REST: AzString = AzString::from_const_str("__azreview_setting-rest");
pub const SETTING_QUIET: AzString = AzString::from_const_str("__azreview_setting-quiet");
pub const SETTING_STANDBY: AzString = AzString::from_const_str("__azreview_setting-standby");
pub const SETTING_STANDBY_IDLE: AzString = AzString::from_const_str("__azreview_setting-standby-idle");
pub const SETTING_ARMED: AzString = AzString::from_const_str("__azreview_setting-wb-armed");
pub const WHITEBOARD_HELP: AzString = AzString::from_const_str("__azreview_wb-help");
/// The flyout's "Open folder" button.
pub const OPEN_FOLDER: AzString = AzString::from_const_str("__azreview_open-folder");
/// The empty page's "Open folder" button, and the microphone widget that records a clip.
pub const OPEN_FOLDER_EMPTY: AzString = AzString::from_const_str("__azreview_open-folder-empty");
pub const MICROPHONE: AzString = AzString::from_const_str("__azreview_microphone");
/// The recorder's window, and the nodes its devices live in (the screen's capture, the camera, the microphone) and its
/// level meter: what a script or a test finds them by.
pub const REC_WINDOW_NAME: &str = "__azreview_recorder";
pub const REC_SCREEN: AzString = AzString::from_const_str("__azreview_rec-screen");
pub const REC_CAMERA: AzString = AzString::from_const_str("__azreview_rec-camera");
pub const REC_MICROPHONE: AzString = AzString::from_const_str("__azreview_rec-microphone");
pub const REC_LEVEL: AzString = AzString::from_const_str("__azreview_rec-level");
/// The title row's labeled "Open folder..." button, and the chip that names the folder under review.
pub const OPEN_FOLDER_BAR: AzString = AzString::from_const_str("__azreview_open-folder-bar");
pub const FOLDER_CHIP: AzString = AzString::from_const_str("__azreview_folder-chip");
/// The file tree (the whole window's height, it pushes the pages) and the grip on its right edge.
pub const TREE: AzString = AzString::from_const_str("__azreview_tree");
pub const TREE_GRIP: AzString = AzString::from_const_str("__azreview_tree-grip");
/// The right bar, its key, the panel it opens (the whiteboard's place) and the grip on the panel's left edge.
pub const RIGHT_BAR: AzString = AzString::from_const_str("__azreview_right-bar");
pub const RIGHT_TOGGLE: AzString = AzString::from_const_str("__azreview_right-toggle");
pub const RIGHT_PANEL: AzString = AzString::from_const_str("__azreview_right-panel");
pub const RIGHT_GRIP: AzString = AzString::from_const_str("__azreview_right-grip");
/// The settings page's list of the recognisers and their state.
pub const SPEECH_STATUS: AzString = AzString::from_const_str("__azreview_speech-status");
/// The sentence at the foot of the tree about how much of the workspace is reviewed.
pub const REVIEWED: AzString = AzString::from_const_str("__azreview_reviewed");
/// The settings page's line about the microphone's state.
pub const MIC_STATUS: AzString = AzString::from_const_str("__azreview_mic-status");
/// The bottom bar of the agents at work.
pub const BOTTOM_BAR: AzString = AzString::from_const_str("__azreview_agents-bar");
/// What the tree shows of a file's conversations: an agent at work (the spinner), a suggestion waiting, all done.
pub const FILE_MARK_WORKING: AzString = AzString::from_const_str("__azreview_file-mark-working");
pub const FILE_MARK_SUGGESTED: AzString = AzString::from_const_str("__azreview_file-mark-suggested");
pub const FILE_MARK_DONE: AzString = AzString::from_const_str("__azreview_file-mark-done");
/// The settings page's switch of the phone companion (Off / On), the line that says what it is doing and the note about what it is.
pub const SETTING_COMPANION: AzString = AzString::from_const_str("__azreview_setting-companion");
pub const COMPANION_STATUS: AzString = AzString::from_const_str("__azreview_companion-status");
pub const COMPANION_NOTE: AzString = AzString::from_const_str("__azreview_companion-note");
/// The key on the first screen (no folder yet) that goes to the settings of the phone companion.
pub const COMPANION_FIRST_RUN: AzString = AzString::from_const_str("__azreview_companion-first-run");
/// The phone companion's pairing: the key that makes a code, the box of the code that is open (its picture, its text, the keys that copy
/// and close it), the list of the paired phones, and the bar that asks whether the six digits are the same (with the digits and its keys).
pub const COMPANION_PAIR: AzString = AzString::from_const_str("__azreview_companion-pair");
pub const COMPANION_OFFER: AzString = AzString::from_const_str("__azreview_companion-offer");
pub const COMPANION_OFFER_TEXT: AzString = AzString::from_const_str("__azreview_companion-offer-text");
pub const COMPANION_QR: AzString = AzString::from_const_str("__azreview_companion-qr");
pub const COMPANION_COPY: AzString = AzString::from_const_str("__azreview_companion-copy");
pub const COMPANION_CLOSE: AzString = AzString::from_const_str("__azreview_companion-close");
pub const COMPANION_PHONES: AzString = AzString::from_const_str("__azreview_companion-phones");
pub const COMPANION_ASK: AzString = AzString::from_const_str("__azreview_companion-ask");
pub const COMPANION_CODE: AzString = AzString::from_const_str("__azreview_companion-code");
pub const COMPANION_ACCEPT: AzString = AzString::from_const_str("__azreview_companion-accept");
pub const COMPANION_DECLINE: AzString = AzString::from_const_str("__azreview_companion-decline");
/// The block of the four quick buttons' fields in the settings.
pub const COMPANION_BUTTONS: AzString = AzString::from_const_str("__azreview_companion-buttons");
/// The review session's key at the top right: the group, the state (Start review / Recording 0:42 / Paused 0:42), the dot in it (red only while
/// audio is being captured) and Stop.
pub const REVIEW_GROUP: AzString = AzString::from_const_str("__azreview_review-group");
pub const REVIEW_STATE: AzString = AzString::from_const_str("__azreview_review-state");
pub const REVIEW_DOT: AzString = AzString::from_const_str("__azreview_review-dot");
pub const REVIEW_STOP: AzString = AzString::from_const_str("__azreview_review-stop");
/// A review with others: the switch, the name and the state in the settings; the strip with who is there, and its word about what happened.
/// (The bars are `__azreview_peers-bar-<which>`, the keys `__azreview_peers-<key>`, the digits `__azreview_peers-code`.)
pub const SETTING_PEERS: AzString = AzString::from_const_str("__azreview_setting-peers");
pub const PEERS_NAME: AzString = AzString::from_const_str("__azreview_peers-name");
pub const PEERS_STATUS: AzString = AzString::from_const_str("__azreview_peers-status");
pub const PEERS_STRIP: AzString = AzString::from_const_str("__azreview_peers-strip");
pub const PEERS_SAID: AzString = AzString::from_const_str("__azreview_peers-said");
/// Settings > Agents: the key that shows the rarely used rows. (The rows are `__azreview_agent-<task>-<row>`, their problems
/// `__azreview_agent-problem-<task>-<row>`, the test's key and answer `__azreview_agent-test-<task>` and `__azreview_agent-result-<task>`.)
pub const AGENT_MORE: AzString = AzString::from_const_str("__azreview_agent-more");

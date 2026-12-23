//! Every DOM id AzMeet names, defined ONCE, each with the app's prefix `__azmeet_` (the widgets'
//! own names carry `__azul_`): the scripts find the controls and the tiles by them, and no string
//! literal repeats (wave-6 prefix ruling). `AzString::from_const_str` borrows the static bytes.

use azul::str::String as AzString;

// ==== The controls bar (`MIC` and `CAM` are the waiting room's switches too) ====

pub const MIC: AzString = AzString::from_const_str("__azmeet_mic");
pub const CAM: AzString = AzString::from_const_str("__azmeet_cam");
pub const SHARE: AzString = AzString::from_const_str("__azmeet_share");
pub const DEAFEN: AzString = AzString::from_const_str("__azmeet_deafen");
pub const VIEW: AzString = AzString::from_const_str("__azmeet_view");
/// "Drop a video packet" (`AZMEET_TEST_PATTERN=1`).
pub const DROP: AzString = AzString::from_const_str("__azmeet_drop");
pub const LEAVE: AzString = AzString::from_const_str("__azmeet_leave");
/// The button that starts and stops the transcript of the call (the bar, the tools panel).
pub const TRANSCRIBE: AzString = AzString::from_const_str("__azmeet_transcribe");
/// The one-line question of a room, "Let the others transcribe your voice?", and its answers.
pub const RECORD: AzString = AzString::from_const_str("__azmeet_record");
/// The red mark of a recording; its question with yes and no; the way out of it.
pub const RECORD_MARK: AzString = AzString::from_const_str("__azmeet_record_mark");
pub const RECORD_ASK: AzString = AzString::from_const_str("__azmeet_record_ask");
pub const RECORD_YES: AzString = AzString::from_const_str("__azmeet_record_yes");
pub const RECORD_NO: AzString = AzString::from_const_str("__azmeet_record_no");
/// The recordings on a room's page.
pub const RECORD_SHELF: AzString = AzString::from_const_str("__azmeet_record_shelf");
pub const RECORD_DELETE_NOW: AzString = AzString::from_const_str("__azmeet_record_delete_now");
pub const RECORD_OUT: AzString = AzString::from_const_str("__azmeet_record_out");
pub const TRANSCRIBE_ASK: AzString = AzString::from_const_str("__azmeet_transcribe_ask");
pub const TRANSCRIBE_ALLOW: AzString = AzString::from_const_str("__azmeet_transcribe_allow");
pub const TRANSCRIBE_DECLINE: AzString = AzString::from_const_str("__azmeet_transcribe_decline");
/// The line of the call that says that transcription is on, and whose voices are in it.
pub const TRANSCRIBE_BANNER: AzString = AzString::from_const_str("__azmeet_transcribe_banner");
/// The room view's "Write notes", the line that says how it went, and the notes' first lines.
pub const WRITE_NOTES: AzString = AzString::from_const_str("__azmeet_write_notes");
pub const NOTES_STATUS: AzString = AzString::from_const_str("__azmeet_notes_status");
/// "Sent to <provider>" under the notes a provider wrote, and why a provider could not be used.
pub const NOTES_SENT: AzString = AzString::from_const_str("__azmeet_notes_sent");
pub const NOTES_PROBLEM: AzString = AzString::from_const_str("__azmeet_notes_problem");
pub const NOTES_EXCERPT: AzString = AzString::from_const_str("__azmeet_notes_excerpt");
/// The tools panel's own button for the transcript, and the cards of it: no recognizer, the file is full.
pub const TRANSCRIBE_PREVIEW: AzString = AzString::from_const_str("__azmeet_transcribe_preview");
pub const TRANSCRIBE_PROBLEM: AzString = AzString::from_const_str("__azmeet_transcribe_problem");
pub const TRANSCRIBE_FULL: AzString = AzString::from_const_str("__azmeet_transcribe_full");

// ==== The call's window ====

/// The window's content, whatever page it shows; the stage of a call; the bar at its bottom; the menu that is open, and what lies
/// between it and the stage.
pub const FRAME: AzString = AzString::from_const_str("__azmeet_frame");
pub const CALL: AzString = AzString::from_const_str("__azmeet_call");
pub const BAR: AzString = AzString::from_const_str("__azmeet_bar");
pub const MENU: AzString = AzString::from_const_str("__azmeet_menu");
pub const SCRIM: AzString = AzString::from_const_str("__azmeet_scrim");
/// The bar's other buttons: the arrows of the devices, the reactions, the hand, More.
pub const MIC_MENU: AzString = AzString::from_const_str("__azmeet_mic_menu");
pub const SPEAKER_MENU: AzString = AzString::from_const_str("__azmeet_speaker_menu");
pub const CAM_MENU: AzString = AzString::from_const_str("__azmeet_cam_menu");
pub const REACT: AzString = AzString::from_const_str("__azmeet_react");
pub const HAND: AzString = AzString::from_const_str("__azmeet_hand");
pub const MORE: AzString = AzString::from_const_str("__azmeet_more");
/// The rows of More.
pub const OWN: AzString = AzString::from_const_str("__azmeet_own");
pub const FULLSCREEN: AzString = AzString::from_const_str("__azmeet_fullscreen");
pub const STATISTICS_BUTTON: AzString = AzString::from_const_str("__azmeet_statistics_button");
/// The settings: a row of More, the gear of the other pages.
pub const SETTINGS_BUTTON: AzString = AzString::from_const_str("__azmeet_settings");
/// The group beside the bar, and the panel it opens with its close button.
pub const CHAT_BUTTON: AzString = AzString::from_const_str("__azmeet_chat_button");
pub const PEOPLE_BUTTON: AzString = AzString::from_const_str("__azmeet_people_button");
pub const TOOLS_BUTTON: AzString = AzString::from_const_str("__azmeet_tools_button");
pub const PANEL: AzString = AzString::from_const_str("__azmeet_panel");
pub const PANEL_SHUT: AzString = AzString::from_const_str("__azmeet_panel_shut");
pub const TOOLS: AzString = AzString::from_const_str("__azmeet_tools");
/// "Show safety codes" in the people panel; the pin of a person there is this prefix and their name.
pub const CODES: AzString = AzString::from_const_str("__azmeet_codes");
pub const PIN_PREFIX: &str = "__azmeet_pin_";
/// "Report" beside a person: the prefix, then the name.
pub const REPORT_PREFIX: &str = "__azmeet_report_";
/// The top row: the time, the details' button, the number of people; the link in the details.
pub const CLOCK: AzString = AzString::from_const_str("__azmeet_clock");
pub const DETAILS_BUTTON: AzString = AzString::from_const_str("__azmeet_details");
pub const LINK: AzString = AzString::from_const_str("__azmeet_link");
pub const PEOPLE_COUNT: AzString = AzString::from_const_str("__azmeet_people_count");
/// What the call says or asks, a card under the other.
pub const CARDS: AzString = AzString::from_const_str("__azmeet_cards");
/// The captions, a reaction in the menu (its place in the list) and one on its way (its number).
pub const CAPTIONS: AzString = AzString::from_const_str("__azmeet_captions");
pub const REACT_PREFIX: &str = "__azmeet_react_";
pub const REACTION_PREFIX: &str = "__azmeet_reaction_";
/// The tile that counts the people there is no room for; the pin on the tile under the pointer.
pub const MORE_PEOPLE: AzString = AzString::from_const_str("__azmeet_more_people");
pub const PIN: AzString = AzString::from_const_str("__azmeet_pin");
/// The line over the screen: what the meeting server said, "Open settings" for a refused device.
pub const NOTICE_BAR: AzString = AzString::from_const_str("__azmeet_notice");

/// Closes that line in a call.
pub const NOTICE_SHUT: AzString = AzString::from_const_str("__azmeet_notice_shut");

// ==== The top bar (every screen) ====

/// "Open settings" beside the gear while the system refuses the camera or the microphone the screen shows.
pub const PERMISSION_SETTINGS: AzString = AzString::from_const_str("__azmeet_permission_settings");

// ==== The side panel ====

pub const PEOPLE: AzString = AzString::from_const_str("__azmeet_people");
pub const CHAT_MESSAGES: AzString = AzString::from_const_str("__azmeet_chat_messages");
pub const CHAT_FIELD: AzString = AzString::from_const_str("__azmeet_chat_field");
pub const CHAT_SEND: AzString = AzString::from_const_str("__azmeet_chat_send");
pub const STATISTICS: AzString = AzString::from_const_str("__azmeet_statistics");
/// "Copy link" beside the meeting's link (under the side panel; in the waiting room).
pub const COPY_LINK: AzString = AzString::from_const_str("__azmeet_copy_link");

// ==== The start screen ====

/// "Connection settings" under a meetings service that cannot be used: Settings > Meetings.
pub const CONNECTION_SETTINGS: AzString = AzString::from_const_str("__azmeet_connection_settings");
/// The start screen's "Unlock this device's key".
pub const UNLOCK_KEY: AzString = AzString::from_const_str("__azmeet_unlock_key");
/// The start page, its rooms, a room of it (this and its id), the row that opens the form of a meeting at a set time.
pub const START: AzString = AzString::from_const_str("__azmeet_start");
pub const ROOMS: AzString = AzString::from_const_str("__azmeet_rooms");
pub const ROOM_PREFIX: &str = "__azmeet_room_";
pub const SCHEDULING: AzString = AzString::from_const_str("__azmeet_scheduling");
/// Back, at the top of a page.
pub const BACK: AzString = AzString::from_const_str("__azmeet_back");
pub const JOIN_FIELD: AzString = AzString::from_const_str("__azmeet_join_field");
pub const NEW_MEETING: AzString = AzString::from_const_str("__azmeet_new");
pub const NEW_CHAT_ROOM: AzString = AzString::from_const_str("__azmeet_new_chat_room");
pub const JOIN: AzString = AzString::from_const_str("__azmeet_join");
/// The "Schedule" form: the start, the minutes, the button.
pub const SCHEDULE_START: AzString = AzString::from_const_str("__azmeet_schedule_start");
pub const SCHEDULE_MINUTES: AzString = AzString::from_const_str("__azmeet_schedule_minutes");
pub const SCHEDULE: AzString = AzString::from_const_str("__azmeet_schedule");

// ==== The room view ====

/// The room view's root.
pub const ROOM_VIEW: AzString = AzString::from_const_str("__azmeet_room_view");
/// The room's facts: "Join call" and "Leave room" (in red), beside "Copy link".
pub const ROOM_CALL: AzString = AzString::from_const_str("__azmeet_room_call");
pub const ROOM_LEAVE: AzString = AzString::from_const_str("__azmeet_room_leave");
/// "Leave room" once it asked.
pub const ROOM_LEAVE_NOW: AzString = AzString::from_const_str("__azmeet_room_leave_now");
/// The button that shows and hides the room's facts, and the facts.
pub const FACTS: AzString = AzString::from_const_str("__azmeet_facts");
pub const ROOM_FACTS: AzString = AzString::from_const_str("__azmeet_room_facts");
pub const ROOM_COPY: AzString = AzString::from_const_str("__azmeet_room_copy");
/// This device's safety code.
pub const MY_CODE: AzString = AzString::from_const_str("__azmeet_my_code");
/// The members, and the devices knocking.
pub const MEMBERS: AzString = AzString::from_const_str("__azmeet_members");
/// The devices listed as members that this app does not accept.
pub const NOT_ACCEPTED: AzString = AzString::from_const_str("__azmeet_not_accepted");
/// What a room says over its message field, and its buttons.
pub const ROOM_LINES: AzString = AzString::from_const_str("__azmeet_room_lines");
pub const SEND_AGAIN: AzString = AzString::from_const_str("__azmeet_send_again");
pub const REGISTER_AGAIN: AzString = AzString::from_const_str("__azmeet_register_again");
pub const KNOCKS: AzString = AzString::from_const_str("__azmeet_knocks");
/// "Admit" / "Verified" beside a device are this, then the device id's first 16 characters.
pub const ADMIT_PREFIX: &str = "__azmeet_admit_";
/// "Dismiss" beside a device asking to join.
pub const REFUSE_PREFIX: &str = "__azmeet_refuse_";
pub const VERIFY_PREFIX: &str = "__azmeet_verify_";

// ==== The waiting room ====

/// The waiting room's root.
pub const WAITING: AzString = AzString::from_const_str("__azmeet_waiting");
/// The preview: this side's camera (mirrored) or its initials.
pub const PREVIEW: AzString = AzString::from_const_str("__azmeet_preview");
/// The meeting's code (or its link when it has no code).
pub const MEETING_CODE: AzString = AzString::from_const_str("__azmeet_meeting_code");
/// When the meeting is (a meeting with times).
pub const MEETING_TIMES: AzString = AzString::from_const_str("__azmeet_meeting_times");
/// Who is in the meeting already: their faces and "Ada is in this meeting".
pub const WHO_IS_HERE: AzString = AzString::from_const_str("__azmeet_who_is_here");
/// The name others see (the waiting room and the settings' Meetings).
pub const NAME: AzString = AzString::from_const_str("__azmeet_name");
/// "Join now", or "Start meeting" for a meeting this side just made.
pub const JOIN_NOW: AzString = AzString::from_const_str("__azmeet_join_now");
/// Back to the start screen without joining.
pub const WAITING_BACK: AzString = AzString::from_const_str("__azmeet_waiting_back");
/// A meeting made here: the line saying no meetings service answers, and its "Retry".
pub const LOCAL_MEETING: AzString = AzString::from_const_str("__azmeet_local_meeting");
pub const SERVICE_RETRY: AzString = AzString::from_const_str("__azmeet_service_retry");

// ==== AzMeet's settings sections (on azlin-appkit's settings page) ====

pub const MIRROR: AzString = AzString::from_const_str("__azmeet_mirror");
pub const JOIN_MUTED: AzString = AzString::from_const_str("__azmeet_join_muted");
pub const JOIN_CAMERA_OFF: AzString = AzString::from_const_str("__azmeet_join_camera_off");
pub const NOTIFICATIONS: AzString = AzString::from_const_str("__azmeet_notifications");
/// "Let others transcribe my voice" (Settings > On-device AI).
pub const TRANSCRIBE_ME: AzString = AzString::from_const_str("__azmeet_transcribe_me");

// ==== The settings ====

/// The meetings service field (Settings > Meetings).
pub const SERVER: AzString = AzString::from_const_str("__azmeet_server");
/// "Retry" beside a meetings service that does not answer.
pub const RETRY: AzString = AzString::from_const_str("__azmeet_retry");
/// The custom relay's field (Settings > Meetings, with "Custom" picked).
pub const RELAY_FIELD: AzString = AzString::from_const_str("__azmeet_relay_field");

// ==== The sound check (the waiting room, Settings > Audio & Video) ====

pub const TEST_SPEAKERS: AzString = AzString::from_const_str("__azmeet_test_speakers");
pub const TEST_MIC: AzString = AzString::from_const_str("__azmeet_test_mic");

// ==== The tiles ====

/// A tile's id is this, then who (`me`, or the name in lower case with every other character an
/// underscore), an underscore and the picture (`camera`, `screen`): `__azmeet_tile_ben_camera`.
pub const TILE_PREFIX: &str = "__azmeet_tile_";

// ==== Direct calls (`direct_call.rs`) ====

/// Settings > Meetings' "Direct call...".
pub const DIRECT_OPEN: AzString = AzString::from_const_str("__azmeet_direct_open");
/// The direct-call screen's card, its address form switch, the address, Copy, the Call field,
/// Call, Cancel, the line under them, the recent calls and Back.
pub const DIRECT: AzString = AzString::from_const_str("__azmeet_direct");
pub const DIRECT_FORM: AzString = AzString::from_const_str("__azmeet_direct_form");
pub const DIRECT_ADDRESS: AzString = AzString::from_const_str("__azmeet_direct_address");
pub const DIRECT_COPY: AzString = AzString::from_const_str("__azmeet_direct_copy");
pub const DIRECT_FIELD: AzString = AzString::from_const_str("__azmeet_direct_field");
pub const DIRECT_CALL: AzString = AzString::from_const_str("__azmeet_direct_call");
pub const DIRECT_CANCEL: AzString = AzString::from_const_str("__azmeet_direct_cancel");
pub const DIRECT_STATUS: AzString = AzString::from_const_str("__azmeet_direct_status");
pub const DIRECT_RECENTS: AzString = AzString::from_const_str("__azmeet_direct_recents");
/// A recent call's Call button is this and its place in the list: `__azmeet_direct_recent_0`.
pub const DIRECT_RECENT_PREFIX: &str = "__azmeet_direct_recent_";
pub const DIRECT_BACK: AzString = AzString::from_const_str("__azmeet_direct_back");
/// The prompt of a direct call coming in, and its Accept and Decline.
pub const DIRECT_INCOMING: AzString = AzString::from_const_str("__azmeet_direct_incoming");
pub const DIRECT_ACCEPT: AzString = AzString::from_const_str("__azmeet_direct_accept");
pub const DIRECT_DECLINE: AzString = AzString::from_const_str("__azmeet_direct_decline");

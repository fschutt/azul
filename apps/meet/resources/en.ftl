# AzMeet's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzMeet

azmeet-settings = Settings
azmeet-you-name = { $name } (you)
azmeet-guest = Guest
azmeet-your-screen = Your screen
azmeet-their-screen = { $name }'s screen
azmeet-tile-muted = muted
azmeet-pattern = Test pattern
azmeet-camera-is-off = Camera is off
azmeet-camera-denied = Camera access is off: allow it for AzMeet in the system settings.
azmeet-mic-denied = Microphone access is off: allow it for AzMeet in the system settings.
azmeet-open-settings = Open settings
azmeet-settings-unsupported = Allow camera and microphone access for AzMeet in your system's privacy settings.
azmeet-screen-pattern = Your screen - test pattern
azmeet-tab-chat = Chat
azmeet-tab-people = People
azmeet-tab-statistics = Statistics
azmeet-safety-label = Safety code
azmeet-safety-words-label = Safety words
azmeet-badge-verified = verified
azmeet-badge-speaking = speaking
azmeet-badge-deafened = deafened
azmeet-asking-to-join = Asking to join
azmeet-admit = Admit
azmeet-mark-verified = Mark verified
azmeet-no-messages = No messages yet
azmeet-you-sending = You (sending...)
azmeet-you = You
azmeet-message-everyone = Message everyone
azmeet-send = Send
azmeet-nothing-yet = (none yet)
azmeet-copied = Copied
azmeet-copy-link = Copy link
azmeet-share-link = Share link
azmeet-share-link-title = Join my AzMeet room
azmeet-open-busy = Leave this meeting first to open the link of another room.
azmeet-open-other-server = This meeting is on { $server }. Close AzMeet, then join again.
azmeet-your-safety-code = Your safety code
azmeet-compare-codes = Compare your code with the one each member sees for you, and theirs with the one you see. If both match, mark them verified.
azmeet-members-count = Members ({ $count })
azmeet-join-call = Join call
azmeet-leave-room = Leave room
azmeet-back = Back
azmeet-mic-level = Mic level
azmeet-microphone-level = Microphone level
azmeet-mute = Mute
azmeet-unmute = Unmute
azmeet-stop-video-unseen = Stop video (nobody sees it)
azmeet-stop-video = Stop video
azmeet-start-video = Start video
azmeet-stop-sharing = Stop sharing
azmeet-share-screen = Share screen
azmeet-undeafen = Undeafen
azmeet-deafen = Deafen
azmeet-gallery-view = Gallery view
azmeet-speaker-view = Speaker view
azmeet-drop-packet = Drop video packet
azmeet-leave = Leave
azmeet-join-placeholder = Enter code or link
azmeet-retry = Retry
azmeet-please-wait = Opening…
azmeet-new-meeting = New meeting
azmeet-new-chat-room = New chat room
azmeet-minutes = minutes
azmeet-schedule = Schedule
azmeet-join-with = Join with link or code
azmeet-join = Join
azmeet-schedule-label = Schedule meeting
azmeet-meeting-server = Meeting server
azmeet-loading-key = Loading this device's key...
azmeet-key-waiting = Rooms and calls need this device's key from the keychain.
azmeet-key-unlock = Unlock key
azmeet-unread = { $count } unread
azmeet-start-meeting = Start meeting
azmeet-join-now = Join now
azmeet-ask-to-join = Ask to join
azmeet-waiting-let-in = Waiting to be let in...
azmeet-meeting-ready = Meeting created
azmeet-ready-to-join = Join the meeting?
azmeet-joined-with-code = Someone in the meeting has to let you in. Compare your safety code with theirs.
azmeet-your-name = Name
azmeet-nobody-here = No one else is here yet
azmeet-one-here = { $name } is in this meeting
azmeet-many-here = { $names } are in this meeting
azmeet-others = { $count } others
azmeet-meeting = Meeting
azmeet-microphone = Microphone
azmeet-speaker = Speaker
azmeet-camera = Camera
azmeet-category-audio-video = Audio & Video
azmeet-category-meetings = Meetings
azmeet-category-recording = Recording
azmeet-category-on-device-ai = On-device AI
azmeet-quality-auto = Automatic (up to 720p)
azmeet-quality-saver = Data saver (up to 360p)
azmeet-quality-low = Low (up to 180p)
azmeet-mirror = Mirror my video
azmeet-video-received = Video I receive
azmeet-video-quality = Video quality
azmeet-join-muted = Join with microphone off
azmeet-join-camera-off = Join with camera off
azmeet-device-safety-code = This device's safety code
azmeet-encryption-note = Rooms and chats are end-to-end encrypted. To check who is really there, compare the safety codes in the list of members.
azmeet-recordings-go-to = Recordings folder
azmeet-about-summary = End-to-end encrypted video meetings and chat rooms.
azmeet-someone = Someone
azmeet-camera-on = camera on
azmeet-camera-off = camera off
azmeet-status-connected = connected
azmeet-status-connecting = connecting
azmeet-status-waiting = waiting
azmeet-stats-people = People
azmeet-stats-microphones = Microphones
azmeet-stats-speakers = Speakers
azmeet-stats-video = Video
azmeet-stats-audio = Audio
azmeet-stats-network = Network
azmeet-camera-front = Front camera
azmeet-camera-back = Back camera
azmeet-camera-external = External camera
azmeet-system-default = System default
azmeet-row-knocking = waiting to be let in
azmeet-row-ended = ended
azmeet-row-members = { $count ->
    [one] { $count } member
   *[other] { $count } members
 }
azmeet-chat-room-code = Chat room { $code }
azmeet-room-member = End-to-end encrypted. Only the members can read it.
azmeet-room-knocking = A member has to let you in. Compare your safety code with theirs.
azmeet-room-joining = Joining...
azmeet-room-leaving = Leaving...
azmeet-room-left = You left this room.
azmeet-room-closed = This room is closed.
azmeet-room-outside = You are not in this room.
azmeet-room-key = { $count ->
    [one] Room key { $epoch }, on the devices of { $count } member
   *[other] Room key { $epoch }, on the devices of { $count } members
}
azmeet-room-key-later = A room key is created with the first message.
azmeet-chat-encrypted = End-to-end encrypted
azmeet-identity-loading = loading...
azmeet-server-none-set = none set
azmeet-recordings-nowhere = none (this session does not save files)
azmeet-recordings-folder = { $path } (each meeting's own folder)
azmeet-timed-out = timed out
azmeet-no-answer = no answer
azmeet-too-many-attempts = Too many attempts from this network; try again in a few minutes.
azmeet-server-answered = Error { $status } from the meeting server. { $message }
azmeet-server-unreachable = The meeting server { $server } cannot be reached: { $why }
azmeet-link-expired = The link of this meeting has expired. Nobody new can join. Everyone here stays connected.
azmeet-meeting-ended = This meeting has ended, or the link is wrong.
azmeet-meeting-not-encrypted = This meeting was created with an old version of AzMeet and is not end-to-end encrypted. AzMeet does not join it.
azmeet-secret-damaged = This link is incomplete. Ask for the whole link.
azmeet-not-server-address = Enter an address that starts with https:// or http://.
azmeet-asking-server = Connecting to { $server } ...
azmeet-asking-server-from = Connecting to { $server } ({ $from }) ...
azmeet-server-answers = The meeting server answers.
azmeet-no-server = No meeting server is set. Enter its address under Settings > Meetings.
azmeet-left-room = You left the room.
azmeet-key-not-loaded = The device key is loading…
azmeet-no-random = The room could not be created: the system gave no random numbers.
azmeet-making-chat-room = Creating chat room...
azmeet-making-meeting = Creating meeting...
azmeet-not-a-link = This is no meeting link. Paste an azlin://meet/... link, the meeting's web address or a room code.
azmeet-looking-up = Searching for meeting...
azmeet-schedule-bad-start = Enter the start as year-month-day hour:minute, for example 2027-01-15 14:00 (your time).
azmeet-schedule-bad-length = Enter how many minutes the meeting lasts (1 to 10080).
azmeet-schedule-past = This time is in the past.
azmeet-preview-cannot-join = Nobody can join: the meeting server does not answer. Its address is under Settings > Meetings.
azmeet-asked-to-join = Asked to join. Someone in the meeting has to let you in. Compare your safety code with theirs.
azmeet-preview-no-server = Preview of the waiting room. No meeting server is set.
azmeet-preview-silent-server = Preview of the waiting room. The meeting server does not answer.
azmeet-service-down = The meeting server does not answer. Check its address under Settings > Meetings.
azmeet-local-meeting = Nobody can join: the meeting server does not answer. You can still test camera, microphone and sound.
azmeet-keyring-stored = stored
azmeet-keyring-retrieved = retrieved
azmeet-keyring-deleted = deleted
azmeet-keyring-not-found = not found
azmeet-keyring-denied = denied
azmeet-keyring-unavailable = unavailable
azmeet-keyring-error = error
azmeet-keyring-file-unused = was not used: the identity file { $why }
azmeet-keyring-session = The keychain { $why }. When you quit, this device's key is lost, and with it your rooms.
azmeet-no-device-key = AzMeet cannot join rooms: no device key could be created ({ $why }).
azmeet-keyring-unreadable = contains an unreadable key ({ $why })
azmeet-keyring-is = is { $state }
azmeet-keyring-not-kept = did not keep it ({ $state })
azmeet-keyring-run-only = The keychain { $why }. When you quit, this device's key is lost.
azmeet-leaving-room = Leaving room...
azmeet-members-only-call = Only members of the room can join its call.
azmeet-left-meeting = You left the meeting.
azmeet-server-saved = saved in the settings
azmeet-server-built-in = built in
azmeet-no-network = No network connection: { $why }

## AzMeet: rooms, identity, times

azmeet-identity-keyring = saved in the keychain
azmeet-identity-file = kept in { $path }
azmeet-identity-session = only until you quit: the keychain { $why }
azmeet-span-min = { $min } min
azmeet-span-h = { $h } h
azmeet-span-h-min = { $h } h { $min } min
azmeet-span-days = { $days ->
    [one] { $days } day
   *[other] { $days } days
 }
azmeet-starts-in = starts in { $span }
azmeet-started-ago = started { $ago } ago, ends in { $left }
azmeet-ended-ago = ended { $ago } ago
azmeet-shortcuts-call = Call
azmeet-shortcut-mic = Mute or unmute microphone
azmeet-shortcut-camera = Turn camera on or off

## The meetings service and the relay, on the start screen and in the settings

azmeet-lobby-no-server = No meeting server is set.
azmeet-lobby-server-silent = The meeting server does not answer.
azmeet-connection-settings = Connection
azmeet-server-locked = Meeting server and relay cannot be changed during a meeting or in a room.

## The sound check (the waiting room, Settings > Audio & Video)

azmeet-sound-check = Sound check
azmeet-test-speakers = Test speakers
azmeet-test-speakers-playing = Playing a sound...
azmeet-test-speakers-done = Nothing heard? Check the speaker and its volume.
azmeet-test-mic = Record a test clip
azmeet-test-mic-recording = Recording... { $seconds } s
azmeet-test-mic-playing = Playing recording...
azmeet-test-mic-done = This is how the others hear you.
azmeet-test-mic-quiet = The microphone is silent. Check that it is plugged in, not muted, and that AzMeet may use it.
azmeet-test-mic-none = No sound from the microphone. Check that it is plugged in and that AzMeet may use it.

## The iroh relay (Settings > Meetings)

azmeet-relay = iroh relay
azmeet-relay-default = Default (n0's public relays)
azmeet-relay-azlin = Azlin (connect.azlin.io)
azmeet-relay-custom = Custom
azmeet-relay-none = None (direct connections only)
azmeet-relay-off = No relay in this session. The devices connect directly.
azmeet-relay-silent = The relay does not answer.
azmeet-relay-not-address = Enter an address that starts with https:// or http://.
azmeet-relay-note = The relay is used only when two devices cannot reach each other directly. It passes on encrypted data and cannot read it. For a relay of your own, choose Custom and enter its address.

# Direct calls (direct_call.rs)
azmeet-direct-title = Direct call
azmeet-direct-open = Direct call...
azmeet-direct-note = Calls another computer by its address, without a meeting server. There is no room, no link and no history.
azmeet-direct-intro = Call another AzMeet by its address, without a meeting server. When it rings, read the safety words to each other. If both screens show the same sixteen words, nobody stands between you. The voice tells you who it is.
azmeet-direct-your-address = Your address
azmeet-direct-with-addresses = With direct addresses
azmeet-direct-without-addresses = Without IP addresses
azmeet-direct-with-addresses-note = Connects faster, but shows your IP addresses to everybody who has the address.
azmeet-direct-without-addresses-note = Everything goes through relays, meetings too. The meeting server and the relays see your IP addresses, also a relay that another person runs.
azmeet-direct-needs-relay = "Without IP addresses" needs a relay, and AzMeet uses none.
azmeet-direct-form-in-use = Cannot be changed while a connection is open.
azmeet-direct-relay-awaited = Connecting to the relay...
azmeet-direct-address-needs-relay = "Without IP addresses" can only call an address that contains a relay.
azmeet-direct-copy = Copy
azmeet-direct-call-someone = Call address
azmeet-direct-address-placeholder = Address of other computer
azmeet-direct-call = Call
azmeet-direct-cancel = Cancel
azmeet-direct-dialing = Calling...
azmeet-direct-ringing = Ringing. Safety words: { $words }. Read them to each other. Both screens must show the same words.
azmeet-direct-no-answer = Nobody answered
azmeet-direct-busy = The other computer is in a meeting.
azmeet-direct-declined = The call was declined.
azmeet-direct-cancelled = The call was canceled.
azmeet-direct-caller-gone = The caller hung up.
azmeet-direct-no-address = Enter the address of the other computer first.
azmeet-direct-yourself = This is the address of this computer.
azmeet-direct-no-network = No network connection. Direct calls are not possible.
azmeet-direct-cannot-dial = This address cannot be called.
azmeet-direct-other-version = The other AzMeet is a different version. Update both to call directly.
azmeet-direct-recent = Recent direct calls
azmeet-direct-called = You called { $name } · { $when }
azmeet-direct-was-called = { $name } called you · { $when }
azmeet-direct-calls-you = { $name } calls you directly
azmeet-direct-brings = { $by } wants to bring in { $name }
azmeet-direct-words = Safety words: { $words }
azmeet-direct-words-note = Read them to each other. The caller must see the same sixteen words.
azmeet-direct-words-note-newcomer = Compare them as soon as you hear each other.
azmeet-direct-accept = Accept
azmeet-direct-decline = Decline
azmeet-direct-in-call = { $name } · safety words: { $words }
azmeet-direct-ended = The direct call ended.

## The pages

azmeet-sidebar-rooms = Rooms
azmeet-waiting-room = Waiting room
azmeet-needs-room = Open a room first.
azmeet-needs-call = Only in a call.
azmeet-share-unavailable = Sharing the screen is not available on this device.
azmeet-incoming-title = Incoming call
azmeet-status-link = Link
azmeet-status-link-detail = Link quality { $percent } %
azmeet-status-battery = Battery
azmeet-status-battery-detail = Battery { $percent } %
azmeet-status-battery-charging = Battery { $percent } %, charging
azmeet-bar-scope = Search
azmeet-cmd-new-chat = New chat room
azmeet-cmd-new-meeting = New meeting
azmeet-cmd-join = Join with link or code
azmeet-cmd-join-needs-a-link = Type the link or the code after /join.
azmeet-cmd-leave = Leave call
azmeet-cmd-mic = Mute or unmute microphone
azmeet-cmd-camera = Turn camera on or off
azmeet-cmd-share = Share screen
azmeet-cmd-copy-link = Copy room link
azmeet-cmd-settings = Settings
azmeet-cmd-direct-call = Call device directly
azmeet-cmd-connection-settings = Connection settings
azmeet-transcribe-me = Let others transcribe my voice
azmeet-transcribe-me-warning = Everyone in your calls can transcribe your voice without asking you. The transcripts stay on their devices.
azmeet-transcribe-ask = May the others transcribe your voice in this call? The transcripts stay on their devices.
azmeet-transcribe-allow = Allow
azmeet-transcribe-decline = Not now
azmeet-transcribe-start = Transcribe
azmeet-transcribe-stop = Stop transcribing
azmeet-transcribe-you = you
azmeet-transcribe-banner = Transcription allowed: { $names }.
azmeet-transcribe-banner-here = This device is transcribing the call. Being transcribed: { $names }.
azmeet-transcribe-banner-nobody = This device is transcribing the call. Nobody has allowed it for their voice yet.
azmeet-transcribe-no-recognizer = This device has no speech recognition
azmeet-transcribe-full = The transcript is full. Nothing more is written down.
azmeet-transcribe-detail = The transcript stays on this device. It contains only the voices of people who allowed it, and the meeting notes are written from it.
azmeet-write-notes = Write notes
azmeet-notes-after-call = Written after the call, in the room.
azmeet-notes-stopped = A call started, so the notes were not finished. Write them again after the call.
azmeet-notes-writing = Writing notes...
azmeet-notes-written = Notes saved: { $file }
azmeet-notes-empty = Nothing was transcribed in this meeting, so there are no notes.
azmeet-notes-failed = The notes could not be written: { $why }
azmeet-notes-no-folder = This session does not save files, so no notes can be written.
azmeet-notes-not-saved = The notes are written, but this session does not save files.
azmeet-notes-local-problem = The notes consist of the most important sentences, because the model on this computer failed: { $why }
azmeet-notes-on-battery = On battery, the notes consist of the most important sentences.
azmeet-files-saving = Saving files...
azmeet-file-unread = { $file } cannot be read: { $why }
azmeet-file-unread-aside = { $file } cannot be read. It is kept as { $aside }.
azmeet-files-not-saved = { $count ->
    [one] 1 file could not be saved: { $why }
   *[other] { $count } files could not be saved: { $why }
}
azmeet-files-close-without = { $count ->
    [one] 1 file is not saved. Close again to quit without it.
   *[other] { $count } files are not saved. Close again to quit without them.
}
azmeet-transcribe-title = Transcript

# The call's window, the start page and the lobby.
azmeet-more = More
azmeet-close = Close
azmeet-open = Open
azmeet-tools = Tools
azmeet-notes = Meeting notes
azmeet-details = Meeting details
azmeet-react = React
azmeet-react-yes = Thumbs up
azmeet-react-heart = Heart
azmeet-react-hooray = Hooray
azmeet-react-laugh = Laugh
azmeet-react-sad = Oh no
azmeet-react-fire = Fire
azmeet-react-no = Thumbs down
azmeet-raise-hand = Raise hand
azmeet-lower-hand = Lower hand
azmeet-hand-up = Hand raised
azmeet-captions = Captions
azmeet-captions-on = Turn on captions
azmeet-captions-off = Turn off captions
azmeet-sound-devices = Microphone and speaker
azmeet-camera-devices = Choose camera
azmeet-no-microphone = No microphone found
azmeet-mic-no-sound = No sound from this microphone
azmeet-camera-no-picture = No picture from the camera
azmeet-fullscreen = Full screen
azmeet-window = Leave full screen
azmeet-pin = Pin { $name }
azmeet-report = Report { $name }
azmeet-unpin = Unpin { $name }
azmeet-people-count = { $count ->
    [one] { $count } person
   *[other] { $count } people
 }
azmeet-people-title = People ({ $count })
azmeet-codes-show = Show safety codes
azmeet-codes-hide = Hide safety codes
azmeet-words-show = Show safety words
azmeet-words-hide = Hide safety words
azmeet-screen-coming = Loading the screen...
azmeet-share-which = Share screen
azmeet-display = Screen { $number }
azmeet-dismiss = Dismiss
azmeet-asks-to-join = { $name } asks to join
azmeet-leave-room-ask = Leave this room for good?
azmeet-notifications = Notifications
azmeet-next-meetings = Next meetings
azmeet-no-meetings = No meetings yet
azmeet-starts = Start
azmeet-shortcut-view = Gallery or speaker view
azmeet-shortcut-leave = Leave call
azmeet-key-ctrl = Ctrl
azmeet-key-shift = Shift
azmeet-own-grid = Show me in grid
azmeet-own-corner = Show me in corner

## Recording a call (record_run.rs, ui_record.rs)

azmeet-record-title = Recordings
azmeet-record-start = Record call
azmeet-record-stop = Stop recording
azmeet-record-mark = Recording: { $names }.
azmeet-record-missing = Not being recorded: { $names }. While they speak, nobody is recorded.
azmeet-record-ask = { $name } records this call. Record your voice too?
azmeet-record-yes = Record my voice
azmeet-record-no = Not my voice
azmeet-record-inside = Your voice is recorded by { $names }.
azmeet-record-out = Stop recording me
azmeet-record-saved = Recording saved: { $path }
azmeet-record-failed = The recording stopped: { $why }
azmeet-record-full = The file is full. Recording saved: { $path }
azmeet-record-disk-full = The disk is full. Recorded until then: { $path }
azmeet-record-not-allowed = AzMeet may not write to { $path }.
azmeet-record-nothing-heard = Nothing heard yet
azmeet-record-leaving = Your voice is still recorded by { $names }.
azmeet-record-note-missing = Not recorded: { $names }.
azmeet-record-note-spoke = { $name } ({ $seconds } s)
azmeet-record-note-part = { $seconds } s of { $name } are missing.
azmeet-record-note-others = { $seconds } s of everybody are missing because somebody spoke who was not recorded.
azmeet-record-note-lost = { $seconds } s are silent because this device did not keep up.
azmeet-record-note-unknown = It is not known who can be heard.
azmeet-record-kept = What you said before stays in the recording.
azmeet-record-unaware = Not shown to: { $names }.
azmeet-record-alert = Recording
azmeet-record-finishing = The last recording is still being saved.
azmeet-record-no-files = This session does not save files.
azmeet-record-delete = Delete
azmeet-record-delete-ask = Delete this recording for good?
azmeet-record-not-deleted = The recording could not be deleted: { $why }

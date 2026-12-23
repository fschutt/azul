# AzChat's words in English (src/l10n.rs). Every key the source names is here and in the other language's file.

## Names and places

azchat-chat = Chat
azchat-conversations = Conversations
azchat-section-requests = Requests
azchat-section-channels = Channels
azchat-section-direct = Direct messages
azchat-kind-request = Message request
azchat-people = People
azchat-help = Keyboard shortcuts
azchat-today = Today
azchat-yesterday = Yesterday
azchat-you = You
azchat-someone = Someone
azchat-default-name = Someone

## Commands

azchat-join-by-link = Join by link
azchat-call = Call
azchat-mute = Mute
azchat-mark-read = Mark as read
azchat-back = Back
azchat-cancel = Cancel
azchat-create = Create
azchat-join = Join
azchat-send = Send
azchat-attach = Attach a file
azchat-attach-title = Attach a file
azchat-attach-failed = The file could not be read: { $why }
azchat-file-save = Save { $name }
azchat-file-not-sent = This file did not come with the message.
azchat-file-in-drive = The file is in the team drive: { $name }
azchat-delete = Delete

## The message list

azchat-none-open = No conversation is open
azchat-new-messages = { $count ->
    [one] 1 new message
   *[other] { $count } new messages
 }
azchat-deleted = This message was deleted
azchat-edited = (edited)
azchat-sending = Not sent yet
azchat-editing = Editing the message
azchat-replies = { $count ->
    [one] 1 reply
   *[other] { $count } replies
 }
azchat-join-call = Join
azchat-reaction-chip = { $reaction }: { $count }
azchat-react-thumb = Thumbs up
azchat-react-heart = Heart
azchat-react-smile = Smile
azchat-react-party = Party
azchat-react-eyes = Looking
azchat-react-check = Done
azchat-react-question = Question
azchat-react-fire = Fire
azchat-react-other = Reaction
azchat-tool-reply = Reply in a thread
azchat-tool-react = React
azchat-tool-edit = Edit
azchat-tool-delete = Delete
azchat-tool-copy = Copy the text
azchat-tool-report = Report
azchat-delete-ask = Delete this message for everyone?
azchat-thread-title = Thread
azchat-thread-placeholder = Reply in thread

## Search

azchat-search-placeholder = Search
azchat-search-count = { $count ->
    [one] 1 message found
   *[other] { $count } messages found
 }
azchat-search-none = Nothing found

## Requests

azchat-request-from = { $name } wants to write to you
azchat-request-accept = Accept
azchat-request-delete = Delete
azchat-request-block = Block

## New conversation and join

azchat-new-name = Name
azchat-new-needs-name = A name is needed.
azchat-new-needs-people = Pick at least one person.
azchat-pick-search = Search people
azchat-by-link = by link
azchat-no-directory = No company directory is connected. Create the conversation and send its link to the people.
azchat-join-link = Link
azchat-join-placeholder = azlin://chat/...
azchat-link-invalid = This is not a link to a conversation.
azchat-service-down = The meeting service is unreachable. Messages stay on this device and send once it responds.
azchat-service-refused = The meeting service refused this conversation. Messages stay on this device.
azchat-link-no-secret = This link is missing its key. Ask for the complete link.
azchat-no-server = No meeting service is set. The conversation stays on this device. Set one in the Azlin settings.
azchat-joined-link = You joined the conversation.
azchat-no-random = No random numbers are available to make a key.
azchat-call-needs-connection = A call needs a meeting service. Set one in the Azlin settings.
azchat-call-not-opened = AzMeet could not be opened. Install AzMeet to join the call.

## People of a conversation

azchat-invite-note = Anyone with this link can join.
azchat-invite-send = Send this link to { $name }.
azchat-alone = Nobody else has joined yet.
azchat-copy-link = Copy link
azchat-link-copied = Link copied
azchat-leave = Leave conversation
azchat-leave-ask = Leave? The messages are removed from this device.

## Report

azchat-report-title = Report a message
azchat-reason-0 = Spam or advertising
azchat-reason-1 = Harassment or abuse
azchat-reason-2 = Something illegal
azchat-reason-3 = Something else
azchat-report-block = Also block this person
azchat-report-note = Goes to abuse@azlin.io by email, with this message.
azchat-report-send = Report

## Storage and backup

azchat-storage-title = Storage and backup
azchat-storage-device = On this device
azchat-storage-device-note = The chats are encrypted on this device.
azchat-storage-sample = (sample data — changes are not saved)
azchat-storage-drive = Team drive
azchat-drive-signed-in = Your team drive is signed in.
azchat-drive-not-signed-in = No team drive is signed in. Your chats stay on this device.
azchat-storage-no-drive-note = With a team drive, the chats are backed up there too, encrypted. A new device can restore them.
azchat-backup-choose = A backup needs a key. Start a backup, or enter the key of another device to restore.
azchat-backup-start-new = Start a backup
azchat-backup-have-key = I have a backup key
azchat-backup-key-field = Backup key
azchat-backup-use-key = Use this key
azchat-backup-key-note = Write this key down. A new device needs it to read the backup.
azchat-backup-copy-key = Copy the key
azchat-backup-show-key = Show the key
azchat-backup-now = Back up now
azchat-backup-restore = Restore from the drive
azchat-backup-key-copied = The key is copied. The clipboard forgets it after a minute.
azchat-backup-started = The backup is on. Keep the key: you need it on a new device.
azchat-backup-key-invalid = This is not a backup key. It has 64 characters: 0 to 9 and a to f.
azchat-backup-cannot = The backup cannot start now. It needs the team drive and a key, and no other backup may be running.
azchat-backup-failed = The backup failed: { $why }
azchat-restored = Restored { $spaces } conversations and { $records } messages.
azchat-restore-pieces = { $count ->
    [one] 1 piece could not be read.
   *[other] { $count } pieces could not be read.
 }
azchat-restore-others = { $count ->
    [one] 1 device is under another key.
   *[other] { $count } devices are under another key.
 }
azchat-restore-wrong-key = This key does not open the backup on the team drive.
azchat-restore-nothing = There is no backup on the team drive.
azchat-restore-newer = A newer AzChat wrote this backup. Update AzChat to restore it.
azchat-restore-newer-pieces = { $count ->
    [one] 1 piece is of a newer AzChat.
   *[other] { $count } pieces are of a newer AzChat.
 }
azchat-restore-unnamed = { $count ->
    [one] 1 conversation is in no list and was left out.
   *[other] { $count } conversations are in no list and were left out.
 }
azchat-restore-no-store = The chats are not kept on this device.
azchat-backup-why-drive = the team drive folder: { $detail }
azchat-backup-why-no-folder = the team drive folder does not exist
azchat-backup-why-store = the chats on this device: { $detail }
azchat-backup-unread = { $count ->
    [one] Copied to the team drive folder, but for 1 piece that cannot be read on this device
   *[other] Copied to the team drive folder, but for { $count } pieces that cannot be read on this device
 }
azchat-backup-unkept = Not all chats are saved on this device
azchat-close-without = Close the window again to quit anyway.
azchat-backup-why-key = the key does not fit
azchat-history-unreadable = The backup key in the keyring cannot be read.
azchat-set-drive-dir = Team drive folder
azchat-drive-dir-placeholder = The folder AzDrive keeps in sync
azchat-backup-not-signed-in = Sign in to your team drive in AzDrive to back up your chats.
azchat-backup-up-to-date = Everything is copied to the team drive folder.
azchat-backup-waiting = { $count ->
    [one] 1 piece waits for the team drive
   *[other] { $count } pieces wait for the team drive
 }
azchat-backup-last = Last copy at { $time }
azchat-backup-not-looked = Not checked yet
azchat-backup-no-key = The backup has no key yet
azchat-status-local = On this device only
azchat-status-backup-off = Backup is off
azchat-status-backup-ok-words = Copied to the team drive folder
azchat-status-unread = { $count ->
    [one] 1 unread message
   *[other] { $count } unread messages
 }

## Settings and shortcuts

azchat-settings = Settings
azchat-settings-chat = Chat
azchat-set-name = Name
azchat-name-placeholder = The name others see
azchat-set-notifications = Notifications
azchat-set-backup = Back up to the team drive
azchat-shortcut-send = Send the message
azchat-shortcut-cancel = Close what is open, or go to the latest
azchat-shortcut-next-conversation = Next or previous conversation
azchat-shortcut-mute = Mute the conversation
azchat-shortcut-panes = Panes
azchat-shortcut-panes-next = Next or previous pane

## Limits and problems

azchat-limit-message = This message is too long. It was not sent.
azchat-limit-file = A file in a message can have at most { $limit }. Share larger files on your team drive.
azchat-limit-name = The name was too long. It is shortened.
azchat-limit-group-people = A group can have at most { $limit } people.
azchat-limit-channel-people = A channel can have at most { $limit } people.
azchat-limit-history = This device keeps at most { $limit } messages of one conversation.
azchat-limit-spaces = This device lists at most { $limit } conversations.
azchat-limit-live-rooms = This device keeps at most { $limit } conversations up to date at once. Open one to bring it up to date.
azchat-limit-peers = This device connects directly to at most { $limit } other devices. The others get the messages through the meeting service.
azchat-no-network = Direct connections are not available ({ $why }). Messages go through the meeting service.
azchat-store-failed = The chats could not be saved: { $why }
azchat-segments-skipped = { $count ->
    [one] 1 stored piece of the history could not be read
   *[other] { $count } stored pieces of the history could not be read
 }
azchat-identity-file-unused = The identity file could not be used: { $why }
azchat-identity-session = { $why } This session uses a temporary identity.
azchat-keyring-unavailable = The key store is not available.
azchat-locked = Your messages are locked
azchat-unlock = Unlock the messages
azchat-keyring-unreadable = The key in the key store could not be read: { $why }
azchat-keyring-not-kept = The key could not be saved in the key store. It is kept for this session only.
azchat-no-device-key = Could not create device key: { $why }

## Teams, voice, pictures, signs

azchat-close = Close
azchat-add = Add
azchat-more = More
azchat-open = Open
azchat-new = New
azchat-jump = Jump to…
azchat-jump-none = Nothing found
azchat-text-channels = Text channels
azchat-voice-channels = Voice channels
azchat-kind-text = Text
azchat-kind-voice = Voice
azchat-no-name = unnamed
azchat-first-channel = general
azchat-new-team = Create a team
azchat-new-channel = Create a channel
azchat-new-voice = Create a voice channel
azchat-new-message = New message
azchat-invite = Invite people
azchat-invite-none = This conversation has no invite link.
azchat-leave-team = Leave the team
azchat-remove-channel = Delete the channel
azchat-remove-channel-ask = Delete this channel for the team, and your copy of it?
azchat-channel-out = { $name } is no longer in the team. You keep its messages.
azchat-call-video = Video call
azchat-pins = Pinned messages
azchat-pins-none = Nothing is pinned
azchat-pin-row = Keep at the top
azchat-unpin-row = No longer at the top
azchat-unmute = Unmute
azchat-online = Online
azchat-mic-on = Turn the microphone on
azchat-mic-off = Turn the microphone off
azchat-sound-on = Turn the sound on
azchat-sound-off = Turn the sound off
azchat-search-close = Close the search
azchat-messages = Messages
azchat-latest = Jump to latest
azchat-to-new = Jump to the first new message
azchat-message-to = Message { $name }
azchat-answering = Replying to
azchat-quote-gone = The message is not here
azchat-signs = Signs
azchat-tool-quote = Reply
azchat-tool-pin = Pin
azchat-tool-unpin = Unpin
azchat-here = Online
azchat-away = Offline
azchat-people-more = { $count } more
azchat-write-to = Message
azchat-block = Block
azchat-unblock = Unblock
azchat-blocked = Blocked
azchat-types-one = { $name } is typing…
azchat-types-two = { $name } and { $other } are typing…
azchat-types-many = Several people are typing…
azchat-voice-message = Voice message
azchat-voice-record = Record a voice message
azchat-voice-drop = Discard the recording
azchat-voice-play = Play
azchat-voice-stop = Stop
azchat-voice-refused = The microphone is not allowed. Allow it in the system settings.
azchat-voice-longest = A voice message is a minute long at most.
azchat-set-face = Picture
azchat-face-pick = Choose
azchat-face-drop = Remove
azchat-face-unreadable = This file is not a picture that can be used.
azchat-limit-teams = This device lists at most { $limit } teams.
azchat-limit-team-channels = A team can have at most { $limit } channels.
azchat-shortcut-line = New line
azchat-shortcut-edit-last = Edit the last message
azchat-shortcut-next-unread = Next or previous unread
azchat-react-laugh = Laughing
azchat-react-sad = Sad
azchat-react-wave = Waving
azchat-react-down = Thumbs down
azchat-react-star = Star
azchat-react-rocket = Rocket
azchat-react-trophy = Trophy
azchat-react-idea = Idea
azchat-react-bolt = Lightning
azchat-react-coffee = Coffee
azchat-react-cake = Cake
azchat-react-music = Music
azchat-react-game = Game
azchat-react-sun = Sun
azchat-react-leaf = Leaf
azchat-react-paw = Paw

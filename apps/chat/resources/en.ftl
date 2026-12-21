# AzChat's words in English (src/l10n.rs). Every key the source names is here and in the other language's file.


## Names and places

azchat-app-name = AzChat
azchat-chat = Chat
azchat-conversations = Conversations
azchat-section-requests = Requests
azchat-section-channels = Channels
azchat-section-direct = Direct messages
azchat-kind-channel = Channel
azchat-kind-direct = Direct message
azchat-kind-group = Group
azchat-kind-request = Message request
azchat-people = People
azchat-people-count = { $count ->
    [one] 1 person
   *[other] { $count } people
 }
azchat-help = Keyboard shortcuts
azchat-tab-file = File
azchat-tab-home = Home
azchat-tab-view = View
azchat-group-new = New
azchat-group-conversation = Conversation
azchat-group-messages = Messages
azchat-group-data = Storage
azchat-group-layout = Layout
azchat-cmd-sidebar = Sidebar
azchat-cmd-thread-pane = Thread
azchat-today = Today
azchat-yesterday = Yesterday
azchat-you = You
azchat-someone = Someone
azchat-default-name = Someone

## Commands

azchat-new-conversation = New conversation
azchat-join-by-link = Join by link
azchat-call = Call
azchat-mute = Mute
azchat-pin = Pin
azchat-mark-read = Mark as read
azchat-needs-conversation = Open a conversation first.
azchat-back = Back
azchat-cancel = Cancel
azchat-create = Create
azchat-join = Join
azchat-send = Send
azchat-attach = Attach a file
azchat-attach-title = Attach a file
azchat-attach-failed = The file could not be read: { $why }
azchat-file-save = Save { $name }
azchat-file-saved = Saved as { $name }.
azchat-file-save-failed = The file could not be saved: { $why }
azchat-file-not-sent = This file did not come with the message.
azchat-file-in-drive = The file is in the team drive: { $name }
azchat-delete = Delete
azchat-keep = Keep
azchat-load-earlier = Show earlier messages

## The message list

azchat-message-placeholder = Write a message
azchat-none-open = No conversation is open
azchat-none-open-detail = Pick one in the sidebar or start one.
azchat-no-messages = No messages yet
azchat-no-messages-detail = Write the first message below.
azchat-new-messages = { $count ->
    [one] 1 new message
   *[other] { $count } new messages
 }
azchat-deleted = This message was deleted
azchat-edited = (edited)
azchat-sending = Not sent yet
azchat-editing = Editing the message
azchat-edit-cancel = Cancel the edit
azchat-replies = { $count ->
    [one] 1 reply
   *[other] { $count } replies
 }
azchat-last-reply = last reply { $time }
azchat-call-started = { $name } started a call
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
azchat-thread-close = Close the thread
azchat-thread-placeholder = Reply in thread
azchat-thread-no-answers = No replies yet

## Search

azchat-search-placeholder = Search messages
azchat-search-count = { $count ->
    [one] 1 message found
   *[other] { $count } messages found
 }
azchat-search-none = No message matches
azchat-search-none-detail = Only the messages loaded on this device are searched.

## Requests

azchat-request-from = { $name } wants to write to you
azchat-request-note = This person sees that you read the message once you accept.
azchat-request-accept = Accept
azchat-request-delete = Delete
azchat-request-block = Block

## New conversation and join

azchat-new-name = Name
azchat-new-name-placeholder = general
azchat-new-channel-note = Everyone with the link can join.
azchat-new-needs-name = A channel needs a name.
azchat-new-needs-one-person = A direct message needs one person.
azchat-new-needs-people = A group needs at least one person.
azchat-pick-people = People
azchat-pick-search = Search people
azchat-by-link = by link
azchat-no-directory = No company directory is connected. Create the conversation and send its link to the people.
azchat-join-link = Link
azchat-join-note = Paste the link
azchat-join-placeholder = azlin://chat/...
azchat-link-invalid = This is not a link to a conversation.
azchat-service-down = The meeting service is unreachable. Messages stay on this device and send once it responds.
azchat-service-refused = The meeting service refused this conversation. Messages stay on this device.
azchat-link-no-secret = This invite link is missing its key. Request the full link to join.
azchat-no-server = No meeting service is set. The conversation stays on this device. Set one in the Azlin settings.
azchat-joined-link = You joined the conversation.
azchat-no-random = No random numbers are available to make a key.
azchat-call-needs-connection = A call needs a meeting service. Set one in the Azlin settings.
azchat-call-not-opened = AzMeet could not be opened. Install AzMeet to join the call.

## People of a conversation

azchat-invite-link = Invite link
azchat-invite-note = Anyone with this link can join.
azchat-copy-link = Copy link
azchat-link-copied = Link copied
azchat-leave = Leave conversation
azchat-leave-ask = Leave this conversation? Its messages are removed from this device.
azchat-leave-note = Leaving removes the conversation from this device. Copies in the team drive backup stay.

## Report

azchat-report-title = Report a message
azchat-report-why = Why do you report it?
azchat-reason-0 = Spam or advertising
azchat-reason-1 = Harassment or abuse
azchat-reason-2 = Something illegal
azchat-reason-3 = Something else
azchat-report-block = Also block this person
azchat-report-note = The report is saved on this device.
azchat-report-send = Report
azchat-report-kept = The report is saved.

## Storage and backup

azchat-storage-title = Storage and backup
azchat-storage-device = On this device
azchat-storage-device-note = Chats are kept sealed on this device.
azchat-storage-sample = (sample data — changes are not saved)
azchat-storage-drive = Team drive
azchat-drive-signed-in = Your team drive is signed in.
azchat-drive-not-signed-in = No team drive is signed in. Your chats stay on your devices and sync between them.
azchat-storage-no-drive-note = With a team drive, chats are also backed up there, sealed. A new device can restore them.
azchat-backup-choose = A backup needs a key. Start a backup, or enter the key of another device to restore.
azchat-backup-start-new = Start a backup
azchat-backup-have-key = I have a backup key
azchat-backup-key-field = Backup key
azchat-backup-key-placeholder = 3f9a12bc-0d4e5f60-...
azchat-backup-use-key = Use this key
azchat-backup-key-note = Write this key down. A new device needs it to read the backup.
azchat-backup-copy-key = Copy the key
azchat-backup-show-key = Show the key
azchat-backup-now = Back up now
azchat-backup-restore = Restore from the drive
azchat-backup-key-copied = The key is copied. The clipboard forgets it after a minute.
azchat-backup-started = The backup is on. Keep the key: you need it on a new device.
azchat-backup-key-invalid = Invalid backup key. Enter 64 hexadecimal characters (0-9, a-f).
azchat-backup-cannot = Backup cannot start right now. Ensure a team drive is signed in, a key is set, and no other backup is running.
azchat-backup-failed = The backup failed: { $why }
azchat-restored = Restored { $spaces } conversations and { $records } messages.
azchat-history-unreadable = The backup key in the keyring cannot be read.
azchat-set-drive-dir = Team drive folder
azchat-drive-dir-placeholder = The folder AzDrive keeps in sync
azchat-backup-not-signed-in = Sign in to your team drive in AzDrive to back up your chats.
azchat-backup-up-to-date = Everything is backed up.
azchat-backup-waiting = { $count ->
    [one] 1 piece waits for the team drive
   *[other] { $count } pieces wait for the team drive
 }
azchat-backup-last = Last copy at { $time }
azchat-backup-never = Not copied yet
azchat-status-local = On this device only
azchat-status-backup-label = Backup
azchat-status-backup-off = Backup is off
azchat-status-backup-ok = OK
azchat-status-backup-ok-words = Backed up
azchat-status-unread-label = Unread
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
azchat-shortcut-cancel = Close prompt, thread, or screen
azchat-shortcut-next-conversation = Next or previous conversation
azchat-shortcut-mute = Mute the conversation
azchat-shortcut-panes = Panes
azchat-shortcut-panes-next = Next or previous pane

## Limits and problems

azchat-limit-message = Messages are limited to { $limit } bytes. This one was not sent.
azchat-limit-file = Message attachments are limited to { $limit }. Share larger files via your team drive.
azchat-limit-name = Names are limited to { $limit } bytes; extra text was trimmed.
azchat-limit-group-people = A group can have at most { $limit } people.
azchat-limit-channel-people = A channel can have at most { $limit } people.
azchat-limit-history = This device keeps at most { $limit } messages of one conversation.
azchat-limit-spaces = This device lists at most { $limit } conversations.
azchat-limit-live-rooms = This device keeps at most { $limit } conversations up to date at once. Open one to bring it up to date.
azchat-limit-peers = This device connects directly to at most { $limit } other devices at once. Additional peers receive messages through the meeting service.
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
azchat-locked-detail = The key of this device is in the key store of the system. It is read when you unlock.
azchat-unlock = Unlock the messages
azchat-keyring-unreadable = The key in the key store could not be read: { $why }
azchat-keyring-not-kept = The key could not be saved in the key store. It is kept for this session only.
azchat-no-device-key = Could not create device key: { $why }

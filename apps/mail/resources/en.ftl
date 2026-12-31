# AzMail's words in English (azul's Fluent; the keys are `azmail-<area>-<what>`).
# Every key the source names is here and in the other language's file (l10n_tests.rs).

azmail-tab-home = Home

## The main window: the ribbon, its menus and notices

azmail-tab-send-receive = Send / Receive
azmail-tab-folder = Folder
azmail-tab-view = View
azmail-tab-file = File
azmail-group-new = New
azmail-group-delete = Delete
azmail-group-respond = Respond
azmail-group-move = Move
azmail-group-tags = Tags
azmail-group-find = Find
azmail-group-send-receive = Send & Receive
azmail-group-download = Download
azmail-group-actions = Actions
azmail-group-clean-up = Clean Up
azmail-group-properties = Properties
azmail-group-arrangement = Arrangement
azmail-group-layout = Layout
azmail-group-message = Message
azmail-group-zoom = Zoom
azmail-cmd-new-mail = New Email
azmail-cmd-junk = Junk
azmail-cmd-delete = Delete
azmail-cmd-archive = Archive
azmail-cmd-reply = Reply
azmail-cmd-reply-all = Reply All
azmail-cmd-forward = Forward
azmail-cmd-move = Move
azmail-cmd-rules = Rules
azmail-cmd-unread-read = Unread/ Read
azmail-cmd-categorize = Categorize
azmail-cmd-follow-up = Follow Up
azmail-cmd-address-book = Address Book
azmail-cmd-filter = Filter Email
azmail-cmd-cancel-all = Cancel All
azmail-cmd-send-receive-all = Send/Receive All Folders
azmail-cmd-send-receive-groups = Send/Receive Groups
azmail-cmd-show-progress = Show Progress
azmail-cmd-new-folder = New Folder
azmail-cmd-rename-folder = Rename Folder
azmail-cmd-delete-folder = Delete Folder
azmail-cmd-mark-all-read = Mark All as Read
azmail-cmd-delete-all = Delete All
azmail-cmd-folder-properties = Folder Properties
azmail-cmd-reverse-sort = Reverse Sort
azmail-cmd-unread-only = Unread Only
azmail-cmd-navigation-pane = Navigation Pane
azmail-cmd-reading-pane = Reading Pane
azmail-cmd-todo-bar = To-Do Bar
azmail-cmd-plain-text = Plain Text
azmail-cmd-zoom-in = Zoom In
azmail-cmd-zoom-out = Zoom Out
azmail-menu-flag = Flag / Clear Flag
azmail-menu-all-mail = All Mail
azmail-menu-unread = Unread
azmail-menu-all-accounts = All Accounts
azmail-menu-normal = Normal
azmail-menu-minimized = Minimized
azmail-menu-right = Right
azmail-menu-off = Off
azmail-find-contact = Find Contact
azmail-notice-read-only = This command is not in AzMail yet.
azmail-nothing-running = Nothing is being sent or received.

## The main window: the list, the reading pane, the status bar, the To-Do bar, the panes

azmail-message-list = Message list
azmail-about-summary = Email for IMAP, POP3, JMAP and Azlin drives. Every message is a file on this computer.
azmail-about-credits = Built with
azmail-category-mail = Mail
azmail-category-on-device-ai = On-device AI
azmail-newest-on-top = Newest on top
azmail-option-plain-text = Read as plain text
azmail-notice-outbox-first = The Outbox's mail is not in the drive yet: it is sent first.
azmail-notice-already-there = The messages are already in this folder.
azmail-notice-outbox-removed = { $count ->
    [one] 1 mail was removed from the Outbox; its text is kept in removed/outbox/.
   *[other] { $count } mails were removed from the Outbox; their texts are kept in removed/outbox/.
 }
azmail-notice-outbox-waiting = Only messages marked “Not sent” can be removed from the Outbox; others are still sending.
azmail-notice-outbox-busy = Send/Receive is using the Outbox. Try again in a moment.
azmail-notice-outbox-remove-failed = A mail could not be removed from the Outbox: { $why }
azmail-notice-select-first = Select a message first.
azmail-notice-draft-open = This draft is already open in a message window.
azmail-notice-recovered = { $count ->
    [one] A message that was not saved is in Drafts.
   *[other] { $count } messages that were not saved are in Drafts.
 }
azmail-error-download = Could not download this message: { $why }
azmail-notice-marks-wait = Read and flag marks sync with the next Send/Receive: { $why }
azmail-notice-keywords-not-set = The server did not accept the mark: { $why }
azmail-category-primary = Primary
azmail-category-social = Social
azmail-category-promotions = Promotions
azmail-category-updates = Updates
azmail-category-forums = Forums
azmail-chip-unread = { $name } ({ $unread })
azmail-option-chips = Show categories above the Inbox (beta)
azmail-notice-category-select = Select one or more messages first.
azmail-notice-category-done = { $count ->
    [one] Put 1 message in { $category }.
   *[other] Put { $count } messages in { $category }.
 }
azmail-notice-category-left-out =
    { $count ->
    [one] 1 message was skipped: at most { $most } can be updated at once.
       *[other] { $count } messages were skipped: at most { $most } can be updated at once.
     }
azmail-notice-category-failed = The category could not be changed: { $why }
azmail-notice-category-some-failed = { $count ->
    [one] 1 message could not be changed: { $why }
   *[other] { $count } messages could not be changed: { $why }
 }
azmail-notice-category-local = Category saved on this computer only. Set it again after Send/Receive to save it on the server.
azmail-notice-category-full = Too many changes are waiting. Try again in a moment.
azmail-notice-moved = { $count ->
    [one] Moved 1 message to { $folder }.
   *[other] Moved { $count } messages to { $folder }.
 }
azmail-notice-not-moved = Could not move to { $folder }: { $why }
azmail-notice-deleted = { $count ->
    [one] Deleted 1 message for good.
   *[other] Deleted { $count } messages for good.
 }
azmail-notice-not-deleted = Could not delete: { $why }
azmail-progress = Send/Receive: { $status } ({ $percent }%).
azmail-progress-last = Last Send/Receive: { $text }
azmail-no-folder = No folder
azmail-folder-facts = { $folder }: { $items } items, { $unread } unread.
azmail-status-unread = Unread: { $count }
azmail-status-syncing = { $status } ({ $percent }%)
azmail-status-keys-waiting = Not connected. Press Send / Receive.
azmail-no-account = No account
azmail-up-to-date-azlin = All folders are up to date · Connected to Azlin drive { $drive }
azmail-up-to-date-server = All folders are up to date.   Connected to { $server }
azmail-up-to-date = All folders are up to date.
azmail-todo-no-appointments = No upcoming appointments
azmail-todo-new-task = Type a new task
azmail-task-not-saved = The task could not be saved: { $why }
azmail-modules = Go to
azmail-module-mail = Mail
azmail-module-contacts = Contacts
azmail-favorites-hint = Drag favorite folders here
azmail-no-account-yet = No account yet
azmail-add-account = Add Account…
azmail-list-to = To: { $name }
azmail-no-subject = (no subject)
azmail-unclear-sender = (sender unclear)
# Above a message whose header can be read in two ways: the mail server may have checked another sender than the one named.
azmail-doubt-sender = The sender may be forged.
azmail-doubt-sender-named = The sender may be forged. The message names: { $names }
azmail-doubt-header = Recipients, subject or date may be forged.
# A list row's name for a screen reader, and the tooltip of its date.
azmail-row-name-unread = unread, { $who }, { $subject }, { $date }
azmail-row-name-read = { $who }, { $subject }, { $date }
azmail-row-name-flagged = { $name }, flagged
# Whether the domain of the sender's address stands behind a message.
azmail-vouch-sent = Really sent by { $domain }
azmail-vouch-denied = Not sent by { $domain }
azmail-vouch-other-address = Not the address you know
azmail-row-stamp = { $date }, { $time }
azmail-bar-scope = Search this folder
azmail-contacts-search = Search contacts
azmail-contacts-none = No contacts yet
azmail-contacts-none-found = No contact found
azmail-contacts-write = Write mail
azmail-contacts-open = Open in contacts app
azmail-contacts-not-opened = The contact could not be opened: { $why }
azmail-contacts-not-read = { $count ->
    [one] 1 contact file could not be read.
   *[other] { $count } contact files could not be read.
}
azmail-contacts-more = { $count ->
    [one] 1 more contact
   *[other] { $count } more contacts
}
azmail-held-title = Restore Mail
azmail-held-none = No removed mail
azmail-held-pull = { $folder }, { $date } ({ $count })
azmail-held-restore = Restore
azmail-held-restore-all = Restore All
azmail-held-more = { $count } more
azmail-held-back = { $count ->
    [one] 1 message is back in { $folder }.
   *[other] { $count } messages are back in { $folder }.
}
azmail-held-there = { $count ->
    [one] 1 was there already.
   *[other] { $count } were there already.
}
azmail-held-missing = { $count ->
    [one] 1 was never downloaded whole.
   *[other] { $count } were never downloaded whole.
}
azmail-held-failed = The removed mail could not be read or restored: { $why }
azmail-select-item = Select a message
azmail-field-from = From
azmail-field-sent = Sent
azmail-field-to = To
azmail-field-cc = Cc
azmail-see-more-about = See more about: { $name }.
azmail-some-pictures = some pictures
azmail-pictures-held = Not loaded, so that the sender does not see that you read this message: { $held }
azmail-download-pictures = Download pictures
azmail-more-lines = ({ $count } more lines)
azmail-rest-not-shown = The message is too long. The rest is not shown.
azmail-html-not-shown = The HTML part could not be shown: { $why }
azmail-attachment-later = { $name } is part of the message. Saving single attachments is not available yet.

## The folders

azmail-folder-inbox = Inbox
azmail-folder-drafts = Drafts
azmail-folder-sent = Sent Items
azmail-folder-trash = Deleted Items
azmail-folder-junk = Junk Email
azmail-folder-archive = Archive
azmail-folder-all = All Mail
azmail-folder-flagged = Flagged
azmail-folder-outbox = Outbox
azmail-local-folders = Local Folders

## Send/Receive, the keyring, the Outbox, writing files

azmail-error-no-account = no account
azmail-error-not-mail = This file is not a mail message.
azmail-downloading = Downloading this message ({ $size }) from the Azlin drive…
azmail-error-read = Could not read { $path }: { $why }
azmail-keyring-stored = stored
azmail-keyring-retrieved = retrieved
azmail-keyring-deleted = deleted
azmail-keyring-not-found = not found
azmail-keyring-denied = denied
azmail-keyring-unavailable = unavailable
azmail-keyring-error = error
azmail-keyring-password-saved = Password saved in the keychain.
azmail-keyring-password-not-saved = The password could not be saved in the keychain ({ $outcome }). AzMail forgets it when you quit.
azmail-keyring-enter-token = Enter the drive token again. The keychain has none for this account ({ $outcome }).
azmail-keyring-enter-password = Enter the password again. The keychain has none for this account ({ $outcome }).
azmail-keyring-dkim-saved = DKIM key saved in the keychain.
azmail-keyring-dkim-not-saved = The DKIM key could not be saved in the keychain ({ $outcome }). AzMail forgets it when you quit. Then create another key.
azmail-keyring-no-dkim = The keychain has no DKIM key for this account ({ $outcome }). Signed mail waits in the Outbox until you create another key under Account Settings, Sending.
azmail-reading-token = Reading the drive token from the keychain…
azmail-reading-password = Reading the password from the keychain…
azmail-reading-dkim = Reading the DKIM key from the keychain…
azmail-connecting-azlin = Connecting to the Azlin drive…
azmail-connecting = Connecting to { $server }…
azmail-token-not-saved = The new token of the Azlin drive could not be saved in the keychain ({ $why }). AzMail forgets it when you quit and then asks for a drive token again.
azmail-receiving-folder = Receiving { $folder } (folder { $index } of { $count })
azmail-receiving-messages = Receiving { $folder }: { $done } of { $total } messages
azmail-new-messages = { $count ->
    [one] 1 new message.
   *[other] { $count } new messages.
 }
azmail-sign-in-failed = Sign-in failed: { $why }
azmail-restore-kept = { $count ->
    [one] The Azlin drive was restored to an earlier state. 1 message was missing there and is put back from this computer.
   *[other] The Azlin drive was restored to an earlier state. { $count } messages were missing there and are put back from this computer.
}
azmail-restore-header-only = { $count ->
    [one] The Azlin drive was restored to an earlier state. 1 message is missing there and cannot be put back, because this computer has only its header.
   *[other] The Azlin drive was restored to an earlier state. { $count } messages are missing there and cannot be put back, because this computer has only their headers.
}
azmail-removed-held = { $count ->
    [one] 1 message of { $folder } was removed from the drive; it stays on this computer for { $days } days, in { $where }.
   *[other] { $count } messages of { $folder } were removed from the drive; they stay on this computer for { $days } days, in { $where }.
 }
azmail-hold-refused = { $count ->
    [one] 1 message is gone from the Azlin drive. It stays in its folder for now, because { $why }. Once that is solved, this computer keeps it for { $days } days.
   *[other] { $count } messages are gone from the Azlin drive. They stay in their folders for now, because { $why }. Once that is solved, this computer keeps them for { $days } days.
}
azmail-removed-sweep-failed = Could not clean up messages removed from the drive ({ $why }); they stay on this computer.
azmail-restore-unknown = { $count ->
    [one] 1 message is missing from the Azlin drive. AzMail could not find out whether the drive was restored ({ $why }), so the message stays here until the next Send/Receive.
   *[other] { $count } messages are missing from the Azlin drive. AzMail could not find out whether the drive was restored ({ $why }), so the messages stay here until the next Send/Receive.
}
azmail-drops-wait-other-key = New mail waits in the drive because it is encrypted with a different drive key. AzMail receives it when this computer has the current key.
azmail-drops-wait-key-change = New mail waits in the drive until you finish the key change in AzDrive. Nothing was deleted.
azmail-drops-wait-damaged = New mail cannot be received because the drive's mail key file is damaged. The file cannot be replaced yet. Nothing was deleted.
azmail-send-receive-error = Send/Receive error: { $why }
azmail-error-host-unreachable = The mail server cannot be reached
azmail-send-receive-stopped = Send/Receive stopped. Messages received so far are saved.
azmail-outbox-empty-no-account = The Outbox is empty. To receive mail, add an account: File > Info > Add Account.
azmail-outbox-empty-local = The Outbox of the local folders is empty.
azmail-sending-outbox = Sending the Outbox…
azmail-outbox-counts = Outbox: { $sent } sent, { $queued } waiting, { $failed } failed.
azmail-error-azlin-sign-in-old = the sign-in to the Azlin drive has expired: press Send/Receive (F9)
azmail-notice-send-receive-first = Press Send/Receive (F9) first to sign in to the Azlin drive.
azmail-error-azlin-only = This message is only in the Azlin drive. Press Send/Receive (F9) to sign in and open it.
azmail-error-write-sending = Could not write the sending settings: { $why }
azmail-error-write-account = Could not write the account file: { $why }
azmail-error-read-marks = Could not read the read marks ({ $why }). They stay unchanged.
azmail-error-save-marks = Could not save the read marks: { $why }
azmail-error-write = Could not write { $key }: { $why }
azmail-bridge-no-password = The keychain has no bridge password ({ $outcome }). Create one in AzDrive: File > Options > Drives.

## Account Settings: Other programs (the Azlin Bridge)

azmail-bridge-copy = Copy
azmail-bridge-not-set-up = The Azlin Bridge opens your Azlin drive to other mail, file and calendar apps on this computer. Set it up in AzDrive: File > Options > Drives.
azmail-bridge-running = Enter these settings and the bridge password in the other app:
azmail-bridge-not-running = The Azlin Bridge is set up but not running. Start it in AzDrive: File > Options > Drives.
azmail-bridge-mail = Mail (Apple Mail, Thunderbird, Outlook)
azmail-bridge-files = Files (Finder, Explorer, the file managers)
azmail-bridge-calendars = Calendars and contacts
azmail-bridge-copy-all = Copy all settings
azmail-bridge-every-setting = every setting
azmail-bridge-copy-password = Copy password
azmail-bridge-copied = Copied: { $what }.
azmail-bridge-no-file-password = The bridge has no password. Create one in AzDrive: File > Options > Drives.
azmail-bridge-asking-keyring = Reading the bridge password from the keychain…
azmail-bridge-password-copied = Bridge password copied. It is removed from the clipboard after a minute.

## The account wizard and Account Settings

azmail-acct-step-account = Account
azmail-acct-step-incoming = Incoming mail
azmail-acct-step-sending = Sending
azmail-acct-step-finish = Finish
azmail-acct-category-account = Account
azmail-acct-category-other = Other programs
azmail-acct-kind-imap = IMAP server
azmail-acct-kind-azlin = Azlin drive
azmail-acct-kind-pop3 = POP3 server
azmail-acct-kind-jmap = JMAP server
azmail-acct-pop3-note = Downloads the Inbox to this computer. All other folders exist only on this computer.
azmail-acct-jmap-note = Keeps a copy of every mailbox on this computer.
azmail-acct-pop3-server = Incoming mail server (POP3) and port:
azmail-acct-jmap-server = JMAP server and port:
azmail-acct-pop3-delete = Delete messages from server after download
azmail-acct-pop3-delete-note = When off, messages stay on the server and AzMail downloads each one once.
azmail-acct-jmap-url = Session URL (only when it is not https://<server>/.well-known/jmap):
azmail-acct-jmap-url-example = https://mail.example.org/jmap/session
azmail-acct-azlin-note = Mail is stored in your Azlin drive, with a copy on this computer.
azmail-acct-azlin-sending-note = The Azlin drive stores mail. This computer sends it.
# Mode B: the drive names the mail server, the mail is read from the drive and sent through the server.
azmail-acct-server-note = Outgoing mail server: { $host }
azmail-acct-server-password = Mailbox password
azmail-acct-server-password-note = The password of this mailbox on the mail server. AzMail keeps it in the keychain.
azmail-server-mode-on = This account now sends through { $host }.
azmail-server-mode-password = This account now sends through { $host }. Enter the mailbox password under Account Settings, Sending.
azmail-server-login-differs = The mail server uses the login “{ $login }” for this mailbox. AzMail can only sign in with the address, so this account still sends from this computer.
azmail-server-elsewhere = The team’s drive names the mail server { $server }, which is not at your domain. This account keeps sending as before.
azmail-server-not-saved = The team's mail server could not be added to the account: { $why }
azmail-server-file-problem = The mail server settings in the drive cannot be used: { $why }. The account sends as before.
azmail-reading-server-password = Reading the mailbox password from the keychain…
azmail-keyring-no-server-password = The keychain has no mailbox password for this account ({ $outcome }). Mail waits in the Outbox until you enter it under Account Settings, Sending.
azmail-acct-saved = Account settings saved
azmail-acct-added = { $address } was added
azmail-acct-exists = { $address } is already in AzMail. Change it under Account Settings.
azmail-acct-enter-address = Enter your email address.
azmail-acct-enter-token = Enter the drive token, or create a drive.
azmail-acct-paste-token = Paste your OAuth access token.
azmail-acct-enter-password = Enter your password or app password.
azmail-space-way = Mailbox
azmail-space-way-token = Drive token
azmail-space-way-account = Azlin account
azmail-space-connect = Connect this device
azmail-space-connect-again = Connect again
azmail-space-connecting = Connecting…
azmail-space-connected = This device is in the account.
azmail-space-counts-from = This device was let in. It counts from { $when }.
azmail-space-counts-later = This device was let in and has to wait until it counts.
azmail-space-how = On a computer with your account, open AzDrive and the menu of the drive, then Computers of the account… and Add a computer. Put this code in. Both screens have to show the same six words.
azmail-space-copy-code = Copy code
azmail-space-new-code = New code
azmail-space-line = Line from the other computer
azmail-space-continue = Continue
azmail-space-no-line = This is not the line from the other computer. Copy it again.
azmail-space-not-let-in = The other computer has not let this one in yet.
azmail-space-not-connected = This device did not get into the account: { $why }
azmail-space-closed = The storage says that this account is closed. When you remove it from this device and it opens again, another computer has to let this device in anew.
azmail-space-remove = Remove from this device
azmail-space-connect-first = Connect this device first.
azmail-space-offline = The storage does not answer.
azmail-space-in-use = Another AzMail has this account open. Close it first.
azmail-space-signed-out = This device is signed out of the account. Connect it again.
azmail-space-no-files = This device does not know yet where the files of the account are. Open the account on another computer of yours, or try again later.
azmail-space-is-closed = The storage says that this account is closed.
azmail-space-update = AzMail is too old for this account. Update it.
azmail-space-company = Sign in at your company first.
azmail-space-alarm = The storage says something that cannot be right: { $why }. Ask the people who run the storage.
azmail-space-not-open = The account could not be opened: { $why }.
azmail-space-summary = your Azlin account
azmail-space-still-sends = { $count ->
    [one] 1 file of this device is still on its way to the server. Send and receive first.
   *[other] { $count } files of this device are still on their way to the server. Send and receive first.
}
azmail-keys-hers = This computer does not have your key, and no other computer of yours can give it. It is on your paper.
azmail-keys-failed = The keys of this account could not be renewed: { $why }. Until then, whoever was removed can have the key to new mail. AzMail tries again.
azmail-keys-no-time = The storage does not know the time now. The keys of this account are renewed later.
azmail-keys-manager = Whoever was removed from this drive still has the key to new mail. The next key comes when a computer of somebody who manages the drive is on.
azmail-space-false-key = { $count ->
    [one] 1 new mail is sealed with a key that is not from your account. Somebody may be reading your new mails. Check the mail server.
   *[other] { $count } new mails are sealed with a key that is not from your account. Somebody may be reading your new mails. Check the mail server.
}
azmail-space-waits-manager = { $count ->
    [one] 1 new file is not from your mail server. Whoever manages the drive decides about it.
   *[other] { $count } new files are not from your mail server. Whoever manages the drive decides about them.
}
azmail-space-waits-key = { $count ->
    [one] 1 new mail waits, because this device has no key for it.
   *[other] { $count } new mails wait, because this device has no key for them.
}
azmail-space-waits-update = { $count ->
    [one] 1 new mail needs a newer AzMail. Please update.
   *[other] { $count } new mails need a newer AzMail. Please update.
}
azmail-space-waits-damaged = { $count ->
    [one] 1 new mail is damaged and stays on the server.
   *[other] { $count } new mails are damaged and stay on the server.
}
azmail-space-waits-pieces = { $count ->
    [one] A part of 1 new mail is missing. AzMail shows it when the rest is here.
   *[other] Parts of { $count } new mails are missing. AzMail shows them when the rest is here.
}
azmail-form-bad-email = Enter your email address (name@example.org).
azmail-form-no-imap-host = Enter the IMAP server.
azmail-form-no-incoming-host = Enter the { $protocol } server.
azmail-form-bad-port = The port for { $field } must be a number from 1 to 65535, not “{ $value }”.
azmail-form-plain-not-local = An unencrypted connection is only allowed to a test server on this computer, not to { $host }. Anyone on the network could read your password.
azmail-form-other-hosts = Answer the question about { $hosts } first.
azmail-form-no-token-server = Enter the Azlin server (https://...).
azmail-form-no-drive = Enter the drive ID (d_...), or create a drive.
azmail-acct-saving = Saving account and connecting…
azmail-acct-add-title = Add Account
azmail-acct-back = < Back
azmail-acct-next = Next >
azmail-acct-save = Save
azmail-acct-oauth-token = OAuth access token (XOAUTH2):
azmail-acct-password = Password:
azmail-acct-keep-saved = Leave empty to keep the saved one
azmail-acct-type = Account type:
azmail-acct-imap-note = Keeps a copy of every folder on this computer.
azmail-acct-your-name = Name:
azmail-acct-name-example = Example: Ada Lovelace
azmail-acct-address = Email Address:
azmail-acct-address-example = Example: ada@example.org
azmail-acct-app-password-note = Gmail and iCloud need an app password.
azmail-acct-oauth-grant-note = This token expires after about an hour. To let AzMail renew it, paste the JSON from your provider's tool, with “access_token”, “refresh_token”, “expires_at”, “token_url” and “client_id”.
azmail-acct-use-oauth = Sign in with OAuth access token (XOAUTH2)
azmail-acct-token-server-example = https://...
azmail-acct-keep-token = Leave empty to keep the saved one
azmail-acct-token-server = Azlin server:
azmail-acct-drive-id = Drive ID:
azmail-acct-drive-token = Drive token:
azmail-acct-drive-token-note = Use a drive token from your Azlin provider that no other app uses. Every sign-in replaces it. The server signs out a device that uses an old one.
azmail-acct-create-drive = Create drive
azmail-acct-code-saved = Code written down
azmail-acct-asking-drive = Creating drive…
azmail-acct-new-drive-test-only = Works only with a test server. A real drive comes from your Azlin provider.
azmail-acct-local-folder = Local mail folder:
azmail-acct-imap-server = Incoming mail server (IMAP) and port:
# Only DNS names these servers, and they lie outside of the domain of the address.
azmail-acct-other-hosts = According to the name server of this network, the mail of { $domain } is at { $hosts }. Send the password there?
azmail-acct-other-hosts-send = Send password
azmail-acct-other-hosts-keep = Don't send
azmail-acct-server-not-found = The server was not found. Enter it.
azmail-acct-user-name = User Name:
azmail-acct-unencrypted = Unencrypted connection (only for a test server on this computer)
azmail-acct-send-mail = Send mail:
azmail-acct-smtp-server = Outgoing mail server (SMTP) and port:
azmail-acct-tls-implicit = TLS
azmail-acct-tls-starttls = STARTTLS
azmail-acct-submission-note = Outgoing mail server: { $host }, port { $port }, { $protection }
azmail-acct-direct-note = AzMail delivers straight to the recipients' mail servers. Some providers refuse mail from home connections. It then waits in the Outbox.
azmail-acct-starttls = Use STARTTLS when the server offers it
azmail-acct-dkim = Sign mail with DKIM (needs your own domain)
azmail-acct-domain-selector = Domain and selector:
azmail-acct-create-key = Create key
azmail-acct-create-new-key = New key
azmail-acct-check-dns = Check DNS
azmail-acct-working = Working…
azmail-acct-dkim-what = AzMail creates the key on this computer and keeps the private key in the keychain. You add the public key to your domain's DNS.
azmail-acct-publish-txt = Add this TXT record to your domain's DNS:
azmail-acct-zone-line = For a zone file:
azmail-acct-new-key-note = Save to keep the new key. Receivers cannot check the signature until you add its DNS record.
azmail-dkim-note-dmarc = Add this DMARC record too: TXT { $name } with the value { $value }
azmail-dkim-note-spf = SPF: the address of a home connection changes, so the SPF record must end in ~all, not -all.
azmail-dkim-note-ptr = Reverse DNS: some receivers refuse mail from home connections. Send through an SMTP server then.
azmail-dkim-note-port = Port 25: many internet providers block it. AzMail checks this when it reaches no mail server.
azmail-dkim-published = DKIM record: found, with this key.
azmail-dkim-revoked = DKIM record: revoked (p= is empty). Add the record above.
azmail-dkim-other-key = DKIM record: a different key was found (p={ $key }). Replace it with the record above.
azmail-dkim-missing = DKIM record: not found yet. This can take up to an hour.
azmail-dkim-unknown = DKIM record: the DNS lookup failed ({ $why }).
azmail-dkim-dmarc = DMARC: { $record }
azmail-dkim-no-dmarc = DMARC: no record yet. Add the record below.
azmail-dkim-spf-hard = SPF ({ $record }) ends with -all, so some providers reject mail sent from this computer. Change it to ~all.
azmail-dkim-spf = SPF: { $record }
azmail-dkim-no-spf = SPF: no record. If this computer sends directly, add a TXT record with v=spf1 ~all.
azmail-dkim-asked = DNS servers: { $servers }
azmail-acct-azlin-drive-at = the Azlin drive { $drive } at { $server }
azmail-acct-summary-account = Account: { $address }
azmail-acct-summary-incoming = Incoming: { $server }
azmail-acct-summary-sending = Sending: { $how }
azmail-acct-new-drive-encrypted = The new drive { $drive } is ready and encrypted. Write down the recovery code and keep it away from this computer. It is shown only once, and Azlin cannot reset it. RECOVERY CODE: { $code }
azmail-acct-new-drive = The new drive { $drive } is ready. It is added when you finish the setup.
azmail-pending-code = The recovery code of the new drive { $drive } was never shown because AzMail was closed. The drive is empty. Create another drive for this account.
azmail-pending-code-shown = The recovery code of the Azlin drive { $drive } was shown, but not confirmed as saved. If you did not write it down, create another one in AzDrive.
azmail-pending-code-unreadable = The note about a drive's recovery code cannot be read ({ $why }). The drive may be encrypted with a code nobody saw. Create another drive for this account.
azmail-acct-no-drive = The drive could not be created: { $why }
azmail-route-direct = Directly
azmail-route-smtp = Through an SMTP server
azmail-route-provider-sign-in = Through my provider's server (sign in)
azmail-route-direct-delivery = Direct delivery
azmail-route-provider-signed-in = Through my provider's server, signed in
azmail-route-tls-required = { ", " }STARTTLS required
azmail-route-dkim-signed = { $route }, DKIM-signed ({ $domain })
azmail-dkim-bad-selector = The selector “{ $selector }” is not allowed. Use at most 63 letters, digits and hyphens.
azmail-dkim-create-key-first = Create a key first.
azmail-smtp-enter-server = Enter the SMTP server, for example smtp.example.org.
azmail-smtp-bad-port = The port must be a number from 1 to 65535.

## File: Info, Help, Print

azmail-file-info = Info
azmail-file-print = Print
azmail-file-help = Help
azmail-file-options = Options
azmail-file-exit = Exit
azmail-info-no-account = Add an email account to send and receive mail.
azmail-info-azlin = Azlin drive { $drive } ({ $server }) - { $folders } folders, { $unread } unread
azmail-info-run-server = the Azlin server
azmail-info-imap = IMAP { $server } - { $folders } folders, { $unread } unread
azmail-info-add-account = Add Account
azmail-info-account-settings = Account Settings
azmail-info-now = Now: { $status } ({ $percent }%).
azmail-info-send-receive = Send/Receive
azmail-info-title = Account Information
azmail-info-mail-folder = Mail is kept in { $folder }
azmail-help-shortcuts = Keyboard Shortcuts
azmail-help-mail-folder = Mail folder
azmail-help-accounts = Accounts
azmail-print-from = From:
azmail-print-sent = Sent:
azmail-print-to = To:
azmail-print-cc = Cc:
azmail-print-subject = Subject:
azmail-print-attachments = Attachments:
azmail-print-no-pdf = PDF export is not available in this version.
azmail-print-select-first = Select a message to print.
azmail-printed-to = Printed to { $path }
azmail-print-not-drawn = The preview could not be created.
azmail-print-into = Into { $folder }
azmail-print-printer = Printer
azmail-print-pdf-file = PDF file
azmail-print-settings = Settings
azmail-print-memo = Memo Style
azmail-print-preview = Preview
azmail-print-nothing-open = Select a message to print.
azmail-print-pages = { $pages ->
    [one] 1 page
   *[other] Page 1 of { $pages }
 }
azmail-print-drawing = Creating preview…
azmail-print-not-read = The PDF cannot be read: { $why }

## The message window

azmail-compose-untitled = Untitled - Message (HTML)
azmail-compose-title = { $subject } - Message (HTML)
azmail-forward-separator = ---------- Forwarded message ----------
azmail-forward-from = From: { $value }
azmail-forward-date = Date: { $value }
azmail-forward-subject = Subject: { $value }
azmail-forward-to = To: { $value }
azmail-forward-cc = Cc: { $value }
azmail-quote-wrote = { $from } wrote:
azmail-quote-on-wrote = On { $date }, { $from } wrote:
azmail-quote-date = { $weekday }, { $day } { $month } { $year } at { $time }
azmail-compose-no-recipient = Add at least one recipient.
azmail-compose-bad-address = “{ $address }” is not a valid email address.
azmail-compose-no-sender = Enter your email address in From before sending.
azmail-compose-from-placeholder = Name <you@example.org>
azmail-compose-closed = This message was closed.
azmail-compose-tab-message = Message
azmail-compose-group-include = Include
azmail-compose-attach = Attach File
azmail-compose-link = Link
azmail-compose-group-save = Save
azmail-compose-save-draft = Save Draft
azmail-compose-discard = Discard
azmail-compose-local-queued = In the Outbox. { $reason } AzMail tries again with every Send/Receive (F9). To send through your provider, add an account: File > Info > Add Account.
azmail-compose-local-note = No account. This computer sends straight to the recipients' mail servers.
azmail-compose-azlin-queued = In the Outbox. { $reason } AzMail tries again with every Send/Receive (F9).
azmail-compose-sending = Sending…
azmail-compose-queued = Queued
azmail-compose-send = Send
azmail-compose-from = From
azmail-compose-to = To...
azmail-compose-cc = Cc...
azmail-compose-bcc = Bcc...
azmail-compose-subject = Subject:
azmail-compose-label-to = To
azmail-compose-label-cc = Cc
azmail-compose-label-bcc = Bcc
azmail-compose-label-subject = Subject
azmail-compose-close = Close
azmail-compose-tools = Message tools
azmail-compose-more-recipients = Cc and Bcc
azmail-compose-link-address = Address:
azmail-compose-insert-link = Insert Link
azmail-compose-save-question = Do you want to save changes to this message?
azmail-compose-save-question-detail = A saved message is kept in Drafts.
azmail-compose-dont-save = Don't Save
azmail-compose-ask-no-subject = Send without a subject?
azmail-compose-ask-no-subject-detail = The subject line is empty.
azmail-compose-ask-no-attachment = Send without an attachment?
azmail-compose-ask-no-attachment-detail = The text mentions an attachment, but none is attached.
azmail-compose-send-anyway = Send Anyway
azmail-compose-attached = Attached:
azmail-compose-remove = Remove
azmail-compose-body = Message body
azmail-compose-draft = Draft
azmail-compose-new = New message
azmail-compose-saving = Saving draft…
azmail-compose-saved = Draft saved at { $time }.
azmail-compose-status-queued = In the Outbox, sent with the next Send/Receive: { $reason }
azmail-compose-not-sent = Not sent: { $reason }
azmail-compose-attachments = { $count ->
    [one] 1 attachment
   *[other] { $count } attachments
 }
azmail-compose-link-first = Enter an address first.
azmail-compose-not-an-address = { $entry } is not a valid email address.
azmail-outbox-next-try = Next try { $when } ({ $attempts ->
        [one] 1 try
       *[other] { $attempts } tries
    })
azmail-outbox-failed = Not sent ({ $attempts ->
        [one] 1 try
       *[other] { $attempts } tries
    })
azmail-outbox-next-sync = Sent with the next Send / Receive
azmail-compose-account-gone = This account no longer exists.
azmail-compose-refused = Not delivered to { $who }.
azmail-compose-refused-waiting = AzMail still tries to deliver to { $who }.
azmail-compose-refused-others = All other recipients have received it.
azmail-compose-send-again = Send Again
azmail-compose-ask-discard = Delete this draft?
azmail-compose-ask-discard-detail = This cannot be undone.
azmail-compose-delete-draft = Delete Draft
azmail-compose-draft-not-deleted = The draft could not be deleted: { $why }
azmail-compose-not-attached = Not attached, the file cannot be read: { $files }
azmail-sent-unfiled-notice = Sent, but the copy is not in Sent Items: { $subject } ({ $why })
azmail-outbox-unfiled = Sent, copy missing
azmail-outbox-refused = Not delivered to { $count ->
        [one] { $who }
       *[other] { $count } recipients
    }
azmail-compose-draft-not-saved = The draft could not be saved: { $why }
azmail-compose-in-outbox = In the Outbox: { $subject }
azmail-compose-draft-later = The draft is saved here; the next Send/Receive puts it into the Azlin drive ({ $why }).
azmail-ban-sends-nothing = This account cannot send. Your messages stay in the Outbox.

## Options, a mail's web content, the shortcuts

azmail-options-title = AzMail Options
azmail-remote-pictures = { $count ->
    [one] 1 picture
   *[other] { $count } pictures
 }
azmail-remote-fonts = { $count ->
    [one] 1 font
   *[other] { $count } fonts
 }
azmail-remote-style-sheets = { $count ->
    [one] 1 style sheet
   *[other] { $count } style sheets
 }
azmail-remote-and = { $first } and { $last }
azmail-shortcut-leave-file = Close File menu
azmail-shortcut-save-draft = Save draft

## Send/Receive's errors

azmail-sync-connect = could not connect: { $detail }
azmail-sync-auth = the server refused the sign-in: { $detail }
azmail-sync-protocol = unexpected server response: { $detail }
azmail-sync-storage = could not write the mail folder: { $detail }
azmail-sync-stopped = stopped
azmail-sync-drafts-not-filed = Your drafts are not on the server: { $why }
azmail-sync-old-drafts-stay = Old versions of your drafts are still on the server: { $why }
azmail-sync-sent-not-filed = Sent mail is missing from the server's Sent folder: { $why }
azmail-sync-sent-twice = Some sent mail is listed twice: { $why }
azmail-sync-no-folders = The folders on this computer could not be created: { $why }
azmail-sync-not-given = { $count ->
    [one] 1 message could not be fetched from the server. The next Send/Receive tries again.
   *[other] { $count } messages could not be fetched from the server. The next Send/Receive tries again.
}
azmail-sync-too-large = { $count ->
    [one] 1 message is too large for AzMail and stays on the server.
   *[other] { $count } messages are too large for AzMail and stay on the server.
 }
azmail-sent-notice = Sent: { $subject }

## AzMail's own refusals: a folder command it will not run, and a command that stopped (SyncError::Refused)

azmail-refuse-rename-built-in = built-in folders (Inbox, Sent Items, Drafts, Deleted Items, Junk Email, Archive) cannot be renamed
azmail-refuse-delete-built-in = built-in folders (Inbox, Sent Items, Drafts, Deleted Items, Junk Email, Archive) cannot be deleted
azmail-refuse-no-trash = the server has no Deleted Items folder; delete the messages on the server permanently
azmail-command-canceled = The command stopped unexpectedly. Press Send/Receive to see what the server has now.
azmail-refuse-name-empty = the folder needs a name: { $name }
azmail-refuse-name-chars = folder names cannot contain control characters, `*`, or `%`: { $name }
azmail-refuse-name-delimiter = folder names cannot contain `{ $delimiter }` (use `{ $delimiter }` only between subfolders): { $name }
azmail-refuse-name-long = the folder name is longer than 200 characters: { $name }
azmail-refuse-folder-needs-name = a folder needs a name
azmail-refuse-folder-taken = a folder with this name already exists
azmail-refuse-name-reserved = this name is reserved for a built-in mail folder

# The sidebar family's own words (the sidebar's status slot, the Preview)
azmail-sidebar-unread = Unread
azmail-preview-title = Message
azmail-preview-details = Message details
azmail-preview-attachments = Attachments
azmail-preview-people = People
azmail-preview-pictures-held = Pictures held back: { $held }
azmail-cmd-share = Share
azmail-cmd-open-with = Open with...
azmail-share-unsupported = Sharing is not available here: { $reason }
azmail-share-failed = Could not share: { $reason }
azmail-share-refused = The system did not allow sharing: { $reason }
azmail-share-too-big = This file is too big to share ({ $size }).
azmail-share-nothing = Select an item to share first.
azmail-open-not-mail = This link is not an email address. AzMail opens mailto: links.
azmail-open-file = AzMail cannot open the file { $name } yet.
azmail-open-text = AzMail opens mailto: links only.
azmail-mailto-cut = The link contained too much text. The rest was left out.
azmail-more-attachments = ({ $count } more attachments)
azmail-sidebar-up-to-date = Up to date
azmail-sidebar-failed = Failed
azmail-sidebar-partly = Incomplete

azmail-notice-sync-running = Send/Receive is running. Try again when it is done.
azmail-notice-no-such-folder = The server does not have this folder.
azmail-notice-imap-send-receive-first = Press Send/Receive (F9) first to sign in to the mail server.
azmail-imap-removed-held = { $count ->
    [one] 1 message of { $folder } is gone from the server; it stays on this computer for { $days } days, in { $where }.
   *[other] { $count } messages of { $folder } are gone from the server; they stay on this computer for { $days } days, in { $where }.
 }
azmail-imap-hold-refused = { $count ->
    [one] 1 message is gone from the server. It stays in its folder for now, because { $why }.
   *[other] { $count } messages are gone from the server. They stay in their folders for now, because { $why }.
}
azmail-imap-problem = The server did not take a change in { $folder }: { $why }
azmail-imap-sweep-failed = Old removed mail could not be cleaned up on this computer: { $why }
azmail-cmd-save-attachment = Save as...
azmail-option-recent-only = First download only recent mail (one year, 5000 messages per folder)
azmail-option-notify = Notifications for new mail
azmail-option-notify-content = Show sender and subject
azmail-notify-count = { $count ->
    [one] 1 new message
   *[other] { $count } new messages
}
azmail-cmd-load-older = Load older mail
azmail-notice-nothing-older = All messages in this folder are already downloaded.
azmail-notice-loaded-older = { $count ->
    [one] 1 older message loaded; { $left } are still on the server.
   *[other] { $count } older messages loaded; { $left } are still on the server.
 }
azmail-notice-loaded-older-all =
    { $count ->
    [one] 1 older message loaded; all mail in this folder is now here.
       *[other] { $count } older messages loaded; all mail in this folder is now here.
     }
azmail-notice-not-loaded-older = Could not load older mail: { $why }
azmail-ask-delete-folder = Delete folder “{ $folder }”?
azmail-ask-delete-folder-detail = The folder and its messages are also deleted on the server.
azmail-ask-delete-all = { $count ->
    [one] Delete the one message of “{ $folder }”?
   *[other] Delete all { $count } messages of “{ $folder }”?
 }
azmail-ask-delete-all-to-trash = The messages move to Deleted Items.
azmail-ask-delete-all-for-good = The messages are deleted permanently.
azmail-ask-delete-chosen = { $count ->
    [one] Delete this message for good?
   *[other] Delete these { $count } messages for good?
 }
azmail-ask-delete-chosen-detail = This cannot be undone.
azmail-ask-button-delete = Delete
azmail-ask-folder-name = Name (Work/2027 creates 2027 inside Work):
azmail-ask-new-folder = New folder
azmail-ask-rename-folder = Rename folder
azmail-cmd-copy-to = Copy to
azmail-notice-select-folder-first = Open a folder first.
azmail-notice-folder-has-a-task = Built-in folders cannot be renamed or deleted.
azmail-notice-folder-is-empty = The folder is empty.
azmail-notice-folder-made = Folder created
azmail-notice-folder-not-made = Could not create the folder: { $why }
azmail-notice-folder-renamed = Folder renamed
azmail-notice-folder-not-renamed = Could not rename the folder: { $why }
azmail-notice-folder-deleted = Folder deleted
azmail-notice-folder-not-deleted = Could not delete the folder: { $why }
azmail-notice-copied = { $count ->
    [one] 1 message copied to { $folder }.
   *[other] { $count } messages copied to { $folder }.
 }
azmail-notice-not-copied = Could not copy to { $folder }: { $why }
azmail-option-threads = Group messages by conversation
azmail-cmd-conversation = Open conversation
azmail-list-conversation = { $who } ({ $count })
azmail-acct-signature = Signature
azmail-acct-signature-hint = Under every new message, reply and forward (plain text)
azmail-option-isp-database = Look up unknown mail servers in Mozilla's database (sends the domain name)

## Sending through a relay service (beta)
azmail-route-relay = Through a relay service (beta)
azmail-route-relay-described = Through { $service } (relay service)
azmail-relay-service = Service:
azmail-relay-region = Region (for example eu-west-1):
azmail-relay-region-example = eu-west-1
azmail-relay-login = SMTP login:
azmail-relay-key = Key or token:
azmail-relay-note = Server: { $host }, port { $port }. Verify your domain at { $service } first. Help: { $docs }
azmail-relay-secret-cloudflare = A Cloudflare API token with the permission Email Sending: Edit
azmail-relay-secret-resend = A Resend API key
azmail-relay-secret-ses = The SMTP password made for the SMTP user (not the IAM secret key itself)
azmail-relay-secret-brevo = A Brevo SMTP key (not an API key)
azmail-relay-secret-postmark = The server token (it is the user name and the password)
azmail-relay-secret-mailgun = The SMTP password of the sending domain
azmail-relay-secret-sendgrid = A SendGrid API key with the Mail Send permission
azmail-relay-secret-mandrill = An active Mailchimp Transactional API key
azmail-relay-choose-service = Choose a relay service.
azmail-relay-enter-key = Enter the key or token of the relay service.
azmail-relay-enter-region = Enter a region, for example eu-west-1.
azmail-relay-bad-region = { $region } is not a valid region name (use letters, digits, and hyphens).
azmail-relay-enter-login = Enter the SMTP login.
azmail-keyring-relay-saved = Key of the relay service saved in the keychain.
azmail-keyring-relay-not-saved = The key of the relay service could not be saved in the keychain ({ $outcome }). AzMail forgets it when you quit. Enter it again then.
azmail-keyring-no-relay = The keychain has no key of the relay service for this account ({ $outcome }). Mail waits in the Outbox until you enter it under Account Settings, Sending.
azmail-reading-relay = Reading the key of the relay service from the keychain…

## Moving mail from an old account (beta)
azmail-info-move-mail = Move Mail (beta)
azmail-option-migration-method = Move mail with (beta)
azmail-migrate-title = Move Mail (beta)
azmail-migrate-intro = Copies mail into another account. The old account keeps its mail.
azmail-migrate-need-two = Add the old and the new account first (File > Info > Add Account). The new account must be an IMAP or JMAP account.
azmail-migrate-from = From:
azmail-migrate-to = To:
azmail-migrate-method = Method: { $method } (File > Options > Mail)
azmail-migrate-choice-pull = Pull (beta)
azmail-migrate-choice-imap-copy = IMAP copy (beta)
azmail-migrate-choice-gmail-forwarding = Gmail forwarding rule (beta)
azmail-migrate-choice-graph-forwarding = Outlook and Microsoft 365 forwarding rule (beta)
azmail-migrate-choice-manual-forwarding = Forwarding set by hand (beta)
azmail-migrate-pull-what = AzMail downloads messages from the old account and adds them to the new one, with read marks and dates. A stopped run continues where it ended.
azmail-migrate-unfinished = This method is not available yet. Choose Pull under File > Options > Mail.
azmail-app-id-is = App ID for { $provider }: { $id }
azmail-app-id-missing = No app ID for { $provider } yet.
azmail-app-id-problem = The team's app ID cannot be used: { $why }
azmail-app-id-share = Use for the whole team
azmail-app-id-share-of = Use for the team of { $account }
azmail-app-id-replace = Replace the team's app ID
azmail-app-id-other = The team has another app ID for { $provider }: { $id }
azmail-app-id-waits = The team gets it with the next Send / Receive.
azmail-app-id-shared = The team has the app ID for { $provider }.
azmail-app-id-not-shared = The app ID could not be shared: { $why }
azmail-app-id-own = Own app ID
azmail-migrate-start = Start moving
azmail-migrate-stop = Stop
azmail-migrate-waiting-key = Reading the passwords from the keychain…
azmail-migrate-connecting = Connecting to the two accounts…
azmail-migrate-running = Copying { $folder }: { $done } messages so far.
azmail-migrate-stopping = Stopping…
azmail-migrate-done = { $copied ->
    [one] Moved 1 message.
   *[other] Moved { $copied } messages.
 } { $skipped } were there already, { $failed } could not be moved.
azmail-migrate-done-stopped = Stopped. { $copied ->
    [one] Moved 1 message.
   *[other] Moved { $copied } messages.
} To continue, press Start moving.
azmail-migrate-folders-made = Folders made in the new account: { $folders }
azmail-migrate-same = Choose two different accounts.
azmail-migrate-wait-for-sync = Send / Receive is running: wait until it is done.
azmail-migrate-busy = Send / Receive waits until the mail is moved.
azmail-migrate-no-key = The keychain has no password for { $account } ({ $outcome }). Enter it under Account Settings first.
azmail-migrate-old-failed = The old account { $account } could not be opened: { $why }
azmail-migrate-new-failed = The new account { $account } could not be opened: { $why }
azmail-migrate-copy-failed = The copy stopped: { $why }
azmail-migrate-crashed = The copy stopped unexpectedly. To continue, press Start moving.

# ---- File > Info > Rules (beta) ----
azmail-info-rules = Rules (beta)
azmail-rules-title = Rules (beta)
azmail-rules-intro = Rules file, mark or delete new mail in the Inbox after each Send/Receive.
azmail-rules-no-server = Rules need an account with folders on a server (IMAP or JMAP).
azmail-rules-of = Rules of { $account }
azmail-rules-unreadable = The rules file cannot be read: { $why }. Until it is repaired, no rule runs.
azmail-rules-none = No rule yet
azmail-rules-new = New rule
azmail-rules-from = The message is from (an address or a part of it)
azmail-rules-subject = The subject has the word
azmail-rules-do = Then
azmail-rules-folder = File it in the folder
azmail-rules-act-move = Move to a folder
azmail-rules-act-read = Mark as read
azmail-rules-act-star = Star
azmail-rules-act-delete = Delete
azmail-rules-add = Add rule
azmail-rules-delete = Delete
azmail-rules-need-condition = Enter an address or a word of the subject.
azmail-rules-need-folder = The account has no folder to file the mail in yet. Run Send / Receive first.
azmail-rules-cannot-run = This rule cannot be used: a text is too long, or there are too many rules.
azmail-rules-error-write = The rules could not be saved: { $why }
azmail-rules-if-from = is from { $value }
azmail-rules-if-to = is sent to { $value }
azmail-rules-if-subject = has { $value } in the subject
azmail-rules-and = and
azmail-rules-or = or
azmail-rules-then-move = file it in { $folder }
azmail-rules-then-read = mark it read
azmail-rules-then-star = star it
azmail-rules-then-tag = tag it { $tag }
azmail-rules-then-delete = delete it
azmail-rules-then-forward = forward it to { $address }
azmail-rules-summary = If the message { $when }, { $then }.
azmail-rules-done = Rules: { $moved } filed, { $marked } marked, { $deleted } deleted.
azmail-rules-server-only = { $count ->
    [one] 1 message was not forwarded or tagged: only the mail server can do that.
   *[other] { $count } messages were not forwarded or tagged: only the mail server can do that.
 }
azmail-rules-problem = The rules did not run: { $why }
azmail-rules-folder-gone = A rule files mail in “{ $folder }”, but the folder does not exist. The mail stays in the Inbox.
azmail-ai-done = On-device sorting: { $labelled } labeled, { $categorised } sorted into a category, { $suggested } suggested.
azmail-ai-problem = The on-device sorting did not run: { $why }
azmail-ai-remote-problem = The sorting with { $provider } did not run: { $why }
azmail-ai-sort-title = Sorting rules
azmail-ai-sort-intro = New mail in the Inbox is sorted on this device. The model only decides what words and headers cannot.
azmail-ai-sort-no-model = Without a model, only words and headers decide.
azmail-ai-sort-no-account = Add an account to sort its mail.
azmail-ai-sort-unreadable = The sorting rules file cannot be read: { $why } Changes will not be saved until it is fixed.
azmail-ai-sensitivity = Sensitivity (0 to 100)
azmail-ai-rule-invoice = Invoices and receipts
azmail-ai-rule-newsletter = Newsletters and marketing
azmail-ai-rule-needs-reply = Mail that needs a reply
azmail-ai-rule-meeting = Meeting invitations
azmail-ai-rule-personal = Personal mail
azmail-ai-rule-fraud = Possible fraud
azmail-ai-then-label = Adds label “{ $name }”
azmail-ai-then-category = Sorts it into { $name }
azmail-ai-then-folder = Suggests filing it in “{ $name }”
azmail-ai-then-archive = Suggests archiving
azmail-ai-then-read = Suggests marking as read
azmail-ai-then-suspect = Counts as a sign of fraud
azmail-ai-error-write = The sorting rules could not be written: { $why }
azmail-sieve-uploaded = The server now runs your rules and sorts new mail.
azmail-sieve-declined = The server already runs its own filter script ({ $name }). AzMail leaves it untouched and runs your rules on this computer.
azmail-sieve-problem = The server did not accept your rules: { $why }

# ---- File > Info > Spam check (beta) ----
azmail-spam-reason-sender-allowed = You marked messages from this sender as not spam.
azmail-spam-reason-sender-blocked = You marked messages from this sender as spam.
azmail-spam-reason-server-marked = The server marked it as spam.
azmail-spam-reason-score-very-high = The server's spam score is very high.
azmail-spam-reason-score-high = The server's spam score is high.
azmail-spam-reason-score-low = The server's spam score is low.
azmail-spam-reason-dmarc-fail = DMARC failed: the sender's domain does not authorize this message.
azmail-spam-reason-spf-fail = The sending server may not send for the domain (SPF fail).
azmail-spam-reason-dkim-fail = DKIM signature check failed.
azmail-spam-reason-pretends = The sender or a link pretends to be somebody else.
azmail-spam-reason-resembles = An address resembles one you know.
azmail-spam-reason-company = It names a company, but is not from its address.
azmail-spam-reason-new-address = You do not know this address of the sender.
azmail-spam-reason-own-name = It uses your own name or address.
azmail-spam-reason-mailbox = It is about your mailbox, but not from your provider.
azmail-spam-reason-private-mailbox = A business mail from a private mailbox.
azmail-spam-reason-unclear-sender = It does not say clearly who sent it.
azmail-spam-reason-too-much = It has unusually many links.
azmail-spam-reason-unreadable = Some of its text cannot be read.
azmail-spam-reason-reply-elsewhere = Answers go to another address.
azmail-spam-reason-link = A link hides where it leads.
azmail-spam-reason-wants = It asks for data or money.
azmail-spam-reason-blackmail = It demands money for silence.
azmail-spam-reason-asks-password = It asks for a password.
azmail-spam-reason-program = A program is attached.
azmail-spam-reason-letters = An address mixes two alphabets.
azmail-spam-reason-only-code = It is only a picture with a QR code.
azmail-spam-reason-model = The model on this computer considers it fraud.
azmail-info-spam = Spam check (beta)
azmail-spam-title = Spam check (beta)
azmail-spam-intro = AzMail checks recent mail in Inbox and Junk and suggests moves. Nothing moves without your OK.
azmail-spam-no-server = Spam check requires an IMAP or JMAP account with server folders.
azmail-spam-of = Spam check of { $account }
azmail-spam-looking = Checking mail…
azmail-spam-nothing = Nothing to move
azmail-spam-unreadable = Your earlier spam decisions cannot be read: { $why } AzMail suggests nothing until this is fixed.
azmail-spam-failed = The mail could not be checked: { $why }
azmail-spam-to-junk = Move to Junk
azmail-spam-to-inbox = Move to Inbox
azmail-spam-keep = Keep
azmail-spam-row-inbox = { $from }: { $subject } (Inbox)
azmail-spam-row-junk = { $from }: { $subject } (Junk)
azmail-spam-send-receive-first = Press Send/Receive first to sign in.
azmail-spam-error-write = Could not save your spam decision: { $why }
azmail-spam-again = Check again
azmail-spam-left-older = Only the newest { $most } mails of each folder were checked.
azmail-spam-left-not-here =
    { $count ->
        [one] 1 mail is not on this computer and was not checked.
       *[other] { $count } mails are not on this computer and were not checked.
    }
azmail-spam-left-full = The list ends at { $most }. Check again for more.

# End-to-end encryption
azmail-crypt-title = Encryption
azmail-crypt-group = Security
azmail-crypt-sign = Sign
azmail-crypt-encrypt = Encrypt
azmail-crypt-encrypted = Encrypted
azmail-crypt-partly-encrypted = Partly encrypted
azmail-crypt-opening = Opening…
azmail-crypt-signed = Signed. Key of { $name } not verified
azmail-crypt-signed-verified = Signed by { $name }, verified
azmail-crypt-signed-by-other = Signed by { $name }, not by the sender
azmail-crypt-key-changed = Key changed: signed with another key of { $name }
azmail-crypt-not-valid = Signature not valid
azmail-crypt-unknown-key = Unknown key
azmail-crypt-signer-expired = Signed by { $name }, key expired
azmail-crypt-signer-revoked = Signed by { $name }, key revoked
azmail-crypt-weak = Signature too weak
azmail-crypt-partly-signed = Partly signed
azmail-crypt-other-sender = The encrypted text names another sender.
azmail-crypt-part-both = Encrypted and signed
azmail-crypt-part-signed = Signed
azmail-crypt-part-plain = Not signed, not encrypted
azmail-crypt-key-missing = Key missing
azmail-crypt-damaged = The encrypted message is damaged or was changed.
azmail-crypt-not-safe = The encryption of this message is not safe.
azmail-crypt-key-not-usable = This key cannot be used.
azmail-crypt-key-other-address = The key belongs to another address.
azmail-crypt-own-incomplete = This copy lacks a part of your key. Nothing was changed.
azmail-crypt-newer-files = These keys were written by a newer AzMail.
azmail-crypt-wrong-passphrase = Wrong passphrase
azmail-crypt-no-keyring = The keychain did not answer.
azmail-crypt-error = The message or key cannot be read ({ $why }).
azmail-crypt-no-print = Encrypted messages are not written to a PDF.
azmail-crypt-own-keys = Own Keys
azmail-crypt-contacts = Contacts' Keys
azmail-crypt-no-contacts = No keys of contacts
azmail-crypt-create = Create Key
azmail-crypt-import = Import Key
azmail-crypt-make-recovery = Recovery File
azmail-crypt-save-public = Save Public Key
azmail-crypt-expire = Expire in Two Years
azmail-crypt-never-expire = Never Expire
azmail-crypt-revoke = Revoke
azmail-crypt-delete = Delete
azmail-crypt-verify = Verify
azmail-crypt-unverify = Remove Verification
azmail-crypt-take = Use Changed Key
azmail-crypt-keep = Keep Old Key
azmail-crypt-save-file = Save File
azmail-crypt-code-noted = Code Written Down
azmail-crypt-code-title = Recovery Code
azmail-crypt-code-once = It is shown once. File and code together open the key.
azmail-crypt-passphrase = Passphrase of the key file
azmail-crypt-no-recovery = No recovery file
azmail-crypt-changed-key = Changed key
azmail-crypt-state-valid = Valid
azmail-crypt-state-until = Valid until { $date }
azmail-crypt-state-expired = Expired { $date }
azmail-crypt-state-revoked = Revoked
azmail-crypt-state-verified = Verified
azmail-crypt-state-first = Not verified
azmail-crypt-imported-own = Your key was imported
azmail-crypt-imported = Key imported: { $who }
azmail-crypt-choose = The file names several addresses. For whom is the key?
azmail-crypt-add = Add for This Address
azmail-crypt-import-mine = Import as My Key
azmail-crypt-ask-mine = Is this your own key? The file holds the private key for { $who }. Whoever else has the file can read your mail.
azmail-crypt-left-out = Not added, because the encrypted text does not name them: { $who }
azmail-crypt-add-all = Add All
azmail-crypt-unverified-for = Key not verified: { $who }
azmail-crypt-found = Keys found for { $found } of { $asked } recipients
azmail-crypt-ask-revoke = Revoke the key for good? Contacts stop using it when they get the revoked key.
azmail-crypt-ask-delete = Delete the key? Messages encrypted to it open only with its recovery file.
azmail-crypt-ask-verify = Did the contact confirm this fingerprint, by phone or in person?
azmail-crypt-no-own-key = This account has no key. Create one in File > Info > Encryption.
azmail-crypt-no-key-for = No key for { $who }
azmail-crypt-changed-for = Key changed: { $who }
azmail-crypt-find-keys = Find Keys
azmail-crypt-ask-no-own-key = Send unencrypted and unsigned?
azmail-crypt-ask-no-own-key-detail = This account has no key.
azmail-crypt-ask-no-key = Send unencrypted?
azmail-crypt-ask-no-key-detail = At least one recipient has no key.
azmail-crypt-ask-key-changed = Use the changed key?
azmail-crypt-ask-key-changed-detail = The key of a recipient changed. Ask the recipient when this is unexpected.
azmail-crypt-ask-in-clear = Send unencrypted?
azmail-crypt-ask-in-clear-detail = The message answers an encrypted one.
azmail-crypt-send-clear = Send Unencrypted
azmail-crypt-take-and-send = Use Key and Send
azmail-crypt-draft-no-key = The draft was not saved: this account has no key to encrypt it.
azmail-crypt-not-sealed = The message was not sent: { $why }

# Above a mail that is a fraud for certain: one sentence that says what is wrong and what is real.
azmail-fraud-looks-like = { $name } only looks like { $real }.
azmail-fraud-not-of = { $name } does not belong to { $company }.
azmail-fraud-claims = This mail says it is from { $company }, but it came from { $name }.
azmail-fraud-other-address = This mail is not from { $shown } but from { $name }.
azmail-fraud-stranger = { $address } is not the address you know { $person } by.
azmail-fraud-reply-looks-like = Your answer would go to { $name }. That only looks like { $real }.
azmail-fraud-link-looks-like = A link leads to { $name }. That only looks like { $real }.
azmail-fraud-link-hides = A link shows { $shown } but leads to { $name }.
azmail-fraud-program = The attachment { $file } is a program.
azmail-fraud-new-account = This bank account is new for this sender. Call them on a number you already have.
azmail-fraud-honest = Not Fraud
azmail-fraud-account-right = Bank Account Is Correct
azmail-fraud-file-unreadable = AzMail cannot read its file { $file }. Some warnings of fraud are missing.
azmail-fraud-file-newer = A newer AzMail wrote { $file }. Some warnings of fraud are missing until you update.
azmail-fraud-account-not-yet = The bank account in this mail is not checked yet.
azmail-fraud-account-keyring = The bank account in this mail is not checked, because the keychain did not give the key ({ $why }).
azmail-fraud-account-key-lost = The bank account in this mail is not checked, because the key of the known accounts is missing from the keychain.
azmail-fraud-account-failed = The bank account in this mail is not checked: { $why }
azmail-fraud-account-encrypted = The bank account in the encrypted part of this mail is not checked.
azmail-fraud-account-one = A bank account in this mail is not checked.
azmail-fraud-account-no-sender = The bank account in this mail is not checked, because the sender is unclear.
azmail-fraud-account-other-folder = Bank accounts are not checked in this folder.
azmail-fraud-account-beside = This mail also names a bank account that is new for this sender.
azmail-fraud-new-list-failed = AzMail cannot start a new list: { $why }
azmail-fraud-text-not-read = AzMail cannot read all of this mail and has not checked it.
azmail-fraud-attached-mail = The attached mail is not checked.
azmail-fraud-stopped = the check stopped unexpectedly
azmail-fraud-new-list = Start new list
azmail-ask-link = Open { $target }?
azmail-ask-link-other = The link shows { $shown }.
azmail-ask-link-suspicious = This mail may be fraud.
azmail-ask-file = Open { $file }?
azmail-ask-file-save = Save { $file }?
azmail-ask-file-page = This attachment is a web page that asks for a password.
azmail-ask-file-program = This attachment is a program.
azmail-ask-button-save = Save
azmail-ask-button-open = Open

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
azmail-find-contact = Find a Contact
azmail-notice-read-only = This command is not in AzMail yet.
azmail-nothing-running = No send or receive activity in progress.

## The main window: the list, the reading pane, the status bar, the To-Do bar, the panes

azmail-message-list = Message list
azmail-about-summary = Syncs IMAP folders locally as .eml files, composes rich-text email, and sends directly or via an SMTP server. Built with Azul as part of the Azlin apps.
azmail-about-credits = Built with
azmail-category-mail = Mail
azmail-category-on-device-ai = On-device AI
azmail-newest-on-top = Newest on top
azmail-option-plain-text = Read as plain text
azmail-option-note = The accounts are under File > Info.
azmail-notice-outbox-first = The Outbox's mail is not in the drive yet: it is sent first.
azmail-notice-already-there = The messages are in that folder already.
azmail-notice-outbox-removed = { $count ->
    [one] 1 mail was removed from the Outbox; its text is kept in removed/outbox/.
   *[other] { $count } mails were removed from the Outbox; their texts are kept in removed/outbox/.
 }
azmail-notice-outbox-waiting = Only messages marked “Not sent” can be removed from the Outbox; others are still sending.
azmail-notice-outbox-busy = Send/Receive is using the Outbox: try again in a moment.
azmail-notice-outbox-remove-failed = A mail could not be removed from the Outbox: { $why }
azmail-notice-select-first = Select a message first.
azmail-notice-draft-open = This draft is already open in a message window.
azmail-notice-recovered = { $count ->
    [one] A message that was not saved is in Drafts.
   *[other] { $count } messages that were not saved are in Drafts.
 }
azmail-error-download = Could not download this message: { $why }
azmail-notice-marks-wait = The read and flag marks wait for the next Send/Receive: { $why }
azmail-notice-keywords-not-set = The server did not take the mark: { $why }
azmail-category-primary = Primary
azmail-category-social = Social
azmail-category-promotions = Promotions
azmail-category-updates = Updates
azmail-category-forums = Forums
azmail-chip-unread = { $name } ({ $unread })
azmail-option-chips = Show the categories over the Inbox (beta)
azmail-notice-category-select = Select the messages to put in a category first.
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
azmail-notice-category-local = Category saved locally. It will sync to the server on the next update outside Send/Receive.
azmail-notice-category-full = Too many corrections wait: try again in a moment.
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
azmail-status-keys-waiting = Passwords not fetched yet. Press Send / Receive.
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
azmail-select-item = Select an item to read
azmail-field-from = From
azmail-field-sent = Sent
azmail-field-to = To
azmail-field-cc = Cc
azmail-see-more-about = See more about: { $name }.
azmail-some-pictures = some pictures
azmail-pictures-held = Click here to download pictures. To help protect your privacy, AzMail prevented automatic download of { $held } in this message.
azmail-download-pictures = Download pictures
azmail-more-lines = ({ $count } more lines)
azmail-html-not-shown = The HTML part could not be shown: { $why }
azmail-attachment-later = { $name } is embedded in the message file; saving individual attachments is planned.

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
azmail-keyring-password-saved = The password is saved in the system keyring.
azmail-keyring-password-not-saved = The password could not be saved in the system keyring ({ $outcome }): AzMail keeps it only until it is closed.
azmail-keyring-enter-token = Enter the drive token again: the system keyring has none for this account ({ $outcome }).
azmail-keyring-enter-password = Enter the password again: the system keyring has none for this account ({ $outcome }).
azmail-keyring-dkim-saved = The DKIM key is saved in the system keyring.
azmail-keyring-dkim-not-saved = The DKIM key could not be saved in the system keyring ({ $outcome }): AzMail keeps it only until it is closed. Make a new key then.
azmail-keyring-no-dkim = The system keyring has no DKIM key for this account ({ $outcome }): signed mail waits in the Outbox until you make a new key under Account Settings, Sending.
azmail-reading-token = Reading the drive token from the system keyring…
azmail-reading-password = Reading the password from the system keyring…
azmail-reading-dkim = Reading the DKIM key from the system keyring…
azmail-connecting-azlin = Connecting to the Azlin drive…
azmail-connecting = Connecting to { $server }…
azmail-token-not-saved = The Azlin drive's new token could not be saved in the system keyring ({ $why }): AzMail keeps it only until it is closed, then asks for a drive token again.
azmail-receiving-folder = Receiving { $folder } (folder { $index } of { $count })
azmail-receiving-messages = Receiving { $folder }: { $done } of { $total } messages
azmail-new-messages = { $count ->
    [one] 1 new message.
   *[other] { $count } new messages.
 }
azmail-sign-in-failed = Sign-in failed: { $why }
azmail-restore-kept = { $count ->
    [one] The Azlin drive was restored to an earlier state and lacks 1 message you have: it stays here and goes back into the drive.
   *[other] The Azlin drive was restored to an earlier state and lacks { $count } messages you have: they stay here and go back into the drive.
 }
azmail-restore-header-only = { $count ->
    [one] The Azlin drive was restored to an earlier state and lacks 1 more message you have, of which only the header is here: it cannot go back into the drive.
   *[other] The Azlin drive was restored to an earlier state and lacks { $count } more messages you have, of which only the headers are here: they cannot go back into the drive.
 }
azmail-removed-held = { $count ->
    [one] 1 message of { $folder } was removed from the drive; it stays on this computer for { $days } days, in { $where }.
   *[other] { $count } messages of { $folder } were removed from the drive; they stay on this computer for { $days } days, in { $where }.
 }
azmail-hold-refused = { $count ->
    [one] The Azlin drive no longer lists 1 message you have, and it was left in its folder because { $why }: a later Send/Receive that can date it takes it out of the folder, and it is kept on this computer for { $days } days.
   *[other] The Azlin drive no longer lists { $count } messages you have, and they were left in their folders because { $why }: a later Send/Receive that can date them takes them out of the folders, and they are kept on this computer for { $days } days.
 }
azmail-removed-sweep-failed = Could not clean up messages removed from the drive ({ $why }); they stay on this computer.
azmail-restore-unknown = { $count ->
    [one] The Azlin drive no longer lists 1 message you have, and the token server could not be asked whether the drive was restored ({ $why }): it stays here until the next Send/Receive.
   *[other] The Azlin drive no longer lists { $count } messages you have, and the token server could not be asked whether the drive was restored ({ $why }): they stay here until the next Send/Receive.
 }
azmail-drops-wait-other-key = Incoming mail waits in the drive: its mail key belongs to another drive key than this computer holds, so it is filed once this computer has the drive's current key.
azmail-drops-wait-key-change = Incoming mail waits in the drive until your pending key rotation in AzDrive finishes, because the drive still uses the previous mail key. Finish rotating keys in AzDrive to file these messages; no messages were deleted.
azmail-drops-wait-damaged = Incoming mail cannot be filed because the drive's mail key file is damaged and unreadable. Messages encrypted with that key cannot open until it is replaced (not yet supported in AzMail/AzDrive). No messages were deleted.
azmail-send-receive-error = Send/Receive error: { $why }
azmail-error-host-unreachable = Error: Host unreachable
azmail-send-receive-stopped = Send/Receive stopped. Messages received so far are saved.
azmail-outbox-empty-no-account = Outbox is empty. Add an account under File > Info > Add Account to receive mail.
azmail-outbox-empty-local = Local Folders Outbox is empty.
azmail-sending-outbox = Sending the Outbox…
azmail-outbox-counts = Outbox: { $sent } sent, { $queued } waiting, { $failed } failed.
azmail-error-azlin-sign-in-old = the Azlin drive's sign-in is out of date: Send/Receive (F9) signs in again
azmail-notice-send-receive-first = Send/Receive (F9) first: AzMail signs in to the Azlin drive then.
azmail-error-azlin-only = This message is in the Azlin drive only: Send/Receive (F9) signs in, then it opens.
azmail-error-write-sending = Could not write the sending settings: { $why }
azmail-error-write-account = Could not write the account file: { $why }
azmail-error-read-marks = Could not load read flags ({ $why }). Existing flags stay unchanged until readable again.
azmail-error-save-marks = Could not save the read marks: { $why }
azmail-error-write = Could not write { $key }: { $why }
azmail-bridge-no-password = The system keyring has no password of the bridge ({ $outcome }). Make a new one in AzDrive: File > Options > Drives.

## Account Settings: Other programs (the Azlin Bridge)

azmail-bridge-copy = Copy
azmail-bridge-not-set-up = The Azlin Bridge lets Apple Mail, Thunderbird or Outlook, Finder or Explorer and calendar and contacts programs reach your Azlin drive on this computer. Set it up in AzDrive: File > Options > Drives.
azmail-bridge-running = The Azlin Bridge is running on this computer. Set up the other program with these settings and the bridge's password:
azmail-bridge-not-running = The Azlin Bridge is set up but not running. Start it in AzDrive: File > Options > Drives.
azmail-bridge-mail = Mail (Apple Mail, Thunderbird, Outlook)
azmail-bridge-files = Files (Finder, Explorer, the file managers)
azmail-bridge-calendars = Calendars and contacts
azmail-bridge-copy-all = Copy all settings
azmail-bridge-every-setting = every setting
azmail-bridge-copy-password = Copy password
azmail-bridge-copied = Copied: { $what }.
azmail-bridge-no-file-password = The bridge's secrets file has no password. Make a new one in AzDrive: File > Options > Drives.
azmail-bridge-asking-keyring = Asking the system keyring for the bridge's password …
azmail-bridge-password-copied = Copied the bridge's password: paste it where the other program asks for the password. It leaves the clipboard again in a minute.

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
azmail-acct-pop3-note = Downloads the Inbox to this computer. Every other folder is on this computer only.
azmail-acct-jmap-note = Keeps a copy of every mailbox on this computer.
azmail-acct-pop3-server = Incoming mail server (POP3) and port:
azmail-acct-jmap-server = JMAP server (the host of the mail provider) and port:
azmail-acct-pop3-delete = Delete messages from the server after they are downloaded
azmail-acct-pop3-delete-note = Off: the messages stay on the server, and AzMail downloads each one once.
azmail-acct-jmap-url = Session URL (only when it is not https://<server>/.well-known/jmap):
azmail-acct-jmap-url-example = https://mail.example.org/jmap/session
azmail-acct-azlin-note = Mail is kept as files in the Azlin drive (one per message, under mail/) and as a copy on this computer.
azmail-acct-azlin-sending-note = The Azlin drive stores mail. AzMail sends from this computer as chosen here; the next Send/Receive puts the sent copy into the drive.
# Mode B: the drive names the mail server, the mail is read from the drive and sent through the server.
azmail-acct-server-note = Mail is read from the Azlin drive and sent through the mail server { $host }.
azmail-acct-server-password = Mailbox password
azmail-acct-server-password-note = The password of this mailbox on the mail server. It is kept in the system keyring.
azmail-server-mode-on = Mail from this account now leaves through { $host }.
azmail-server-mode-password = Mail from this account now leaves through { $host }. Enter the mailbox password under Account Settings, Sending.
azmail-server-login-differs = Your mail server names the login “{ $login }” for this mailbox. AzMail signs in with the address only, so this account still sends from this computer.
azmail-server-elsewhere = The team’s drive names the mail server { $server }, which is not at your domain. This account keeps sending as before.
azmail-server-not-saved = The team’s mail server could not be taken into the account: { $why }
azmail-server-file-problem = The file about your mail server in the drive cannot be used: { $why }. The account sends as before.
azmail-reading-server-password = Reading the mailbox password from the system keyring…
azmail-keyring-no-server-password = The system keyring has no mailbox password for this account ({ $outcome }): mail waits in the Outbox until you enter it under Account Settings, Sending.
azmail-acct-saved = The account settings are saved.
azmail-acct-added = { $address } was added
azmail-acct-exists = { $address } is already in AzMail. Change it under Account Settings.
azmail-acct-enter-address = Enter your email address.
azmail-acct-enter-token = Enter the drive token, or create a drive.
azmail-acct-paste-token = Paste your OAuth access token.
azmail-acct-enter-password = Enter your password or app password.
azmail-form-bad-email = Enter your mail address (name@example.org).
azmail-form-no-imap-host = Enter the IMAP server.
azmail-form-no-incoming-host = Enter the { $protocol } server.
azmail-form-bad-port = The { $field } port “{ $value }” is not a port (1 - 65535).
azmail-form-plain-not-local = An unencrypted connection is only allowed to a test server on this computer, not to { $host }: your password would cross the network in the clear.
azmail-form-no-token-server = Enter the Azlin token server (https://...), or name it in the endpoints of ~/.azlin/config.json, in AZLIN_TOKEN_URL or with --azlin-token-url.
azmail-form-no-drive = Enter the drive id (d_...), or create a drive.
azmail-acct-saving = Saving the account and connecting…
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
azmail-acct-oauth-grant-note = An access token runs out after an hour or so. To have AzMail renew it, paste the grant your provider's tool gives instead, as JSON with “access_token”, “refresh_token”, “expires_at”, “token_url” and “client_id”.
azmail-acct-use-oauth = Sign in with an OAuth access token (XOAUTH2) instead of a password
azmail-acct-token-server-example = https://... (your Azlin provider's token server)
azmail-acct-keep-token = Leave empty to keep the one AzMail has
azmail-acct-token-server = Azlin token server:
azmail-acct-drive-id = Drive id:
azmail-acct-drive-token = Drive token:
azmail-acct-drive-token-note = A drive token for this computer, from your Azlin provider or AzDrive's devices. Every sign-in replaces it with a new one: give AzMail a token of its own, not one AzDrive uses.
azmail-acct-create-drive = Create a drive
azmail-acct-code-saved = I saved the code
azmail-acct-asking-drive = Asking the token server for a new drive…
azmail-acct-new-drive-what = A new, empty drive at this token server (a development token server's: a real one comes from your Azlin provider).
azmail-acct-local-folder = Local mail folder:
azmail-acct-imap-server = Incoming mail server (IMAP) and port:
azmail-acct-server-not-found = The server was not found. Enter it.
azmail-acct-user-name = User Name:
azmail-acct-unencrypted = Unencrypted connection (only for a test server on this computer)
azmail-acct-send-mail = Send mail:
azmail-acct-smtp-server = Outgoing mail server (SMTP) and port:
azmail-acct-tls-implicit = encrypted from the first byte
azmail-acct-tls-starttls = encrypted with STARTTLS before the sign-in
azmail-acct-submission-note = AzMail signs in to { $host } port { $port } (the outgoing server on the Servers page) with this account's password or token, { $protection }, and hands every mail to it. Gmail, iCloud and Fastmail want an app password. For a connection that cannot deliver directly; DKIM below still signs as your own domain.
azmail-acct-direct-note = AzMail hands each mail to the receivers' own mail servers. Some providers take mail only from a trusted server; AzMail remembers those and keeps such mail in the Outbox.
azmail-acct-starttls = Use STARTTLS when the server offers it
azmail-acct-dkim = Sign my mail with DKIM (needs a domain of your own whose DNS you can edit)
azmail-acct-domain-selector = Domain and selector:
azmail-acct-create-key = Create a key
azmail-acct-create-new-key = New key
azmail-acct-check-dns = Check DNS
azmail-acct-working = Working…
azmail-acct-dkim-what = AzMail makes the key on this computer and keeps its private half in the system keyring; you publish the public half in your domain's DNS.
azmail-acct-publish-txt = Publish this TXT record in your domain's DNS:
azmail-acct-zone-line = As a line of a zone file:
azmail-acct-new-key-note = A new key: Save puts it into the system keyring. Until its record is published, receivers cannot check the signature.
azmail-dkim-note-dmarc = DMARC: publish a TXT record { $name } with “{ $value }”. DMARC passes on DKIM alone, because the signature names { $domain }, the From address's own domain. Receivers send their reports to { $address }; once they look clean, p=quarantine asks them to file failing mail as spam.
azmail-dkim-note-spf = SPF lists the computers that may send for { $domain }. A home connection's address belongs to your Internet provider and changes, so SPF cannot list it: keep the domain's SPF record ending in ~all, not -all (or publish “v=spf1 ~all” if it has none). DKIM carries the mail through DMARC; a hard -all makes receivers that check SPF alone refuse it.
azmail-dkim-note-ptr = Reverse DNS (PTR): receivers look up the name of the address a mail comes from. A home connection has the provider's generic name, and some receivers refuse such addresses (Gmail: 5.7.25 without a PTR; Outlook and others: home address lists such as Spamhaus PBL, 5.7.1). AzMail remembers each domain that refuses and keeps that mail in the Outbox for a relay.
azmail-dkim-note-port = Direct delivery talks to each receiver's mail server on port 25. Many home Internet providers block outgoing port 25; when no mail server can be reached at all, AzMail checks the port and says so.
azmail-dkim-published = DKIM record: published, with this key.
azmail-dkim-revoked = DKIM record: the key at this name is revoked (p= is empty): publish the record above.
azmail-dkim-other-key = DKIM record: another key is published at this name (p={ $key }): publish the record above instead.
azmail-dkim-missing = DKIM record: not found yet (a new record can take up to an hour to show).
azmail-dkim-unknown = DKIM record: DNS could not be asked ({ $why }).
azmail-dkim-dmarc = DMARC: { $record }
azmail-dkim-no-dmarc = DMARC: no record yet (see the note below).
azmail-dkim-spf-hard = SPF ({ $record }) ends with -all, so receivers that enforce strict SPF reject mail sent from this computer; ~all is safer.
azmail-dkim-spf = SPF: { $record }
azmail-dkim-no-spf = SPF: no record (see the note below).
azmail-dkim-asked = DNS servers asked: { $servers }
azmail-acct-azlin-drive-at = the Azlin drive { $drive } at { $server }
azmail-acct-finish-what = Finish adds the account and receives its mail.
azmail-acct-summary-account = Account: { $address }
azmail-acct-summary-incoming = Incoming: { $server }
azmail-acct-summary-sending = Sending: { $how }
azmail-acct-new-drive-encrypted = The new drive { $drive } is ready and encrypted: Finish adds it as this account. Its RECOVERY CODE, shown this once and stored nowhere - write it down and keep it apart from this computer (Azlin cannot reset it): { $code }
azmail-acct-new-drive = The new drive { $drive } is ready: Finish adds it as this account.
azmail-pending-code = The new drive { $drive } was made and encrypted, but its recovery code was never shown: AzMail was stopped before the page could. The drive is empty and its keys are on this computer; make a new drive for this account.
azmail-pending-code-shown = The recovery code for Azlin drive { $drive } was shown during creation, though AzMail could not confirm you saved it. If you wrote it down, you are all set; otherwise, generate a new recovery code in AzDrive.
azmail-pending-code-unreadable = A note about a new drive's recovery code could not be read ({ $why }): the drive it names may be encrypted with a code nobody saw. Make a new drive for this account.
azmail-acct-no-drive = No drive was made: { $why }
azmail-route-direct = Directly
azmail-route-smtp = Through an SMTP server
azmail-route-provider-sign-in = Through my provider's server (sign in)
azmail-route-direct-delivery = Direct delivery
azmail-route-provider-signed-in = Through my provider's server, signed in
azmail-route-tls-required = { ", " }STARTTLS required
azmail-route-dkim-signed = { $route }, DKIM-signed ({ $domain })
azmail-dkim-bad-selector = The selector “{ $selector }” cannot be a DNS name: letters, digits and -, at most 63.
azmail-dkim-create-key-first = Create a key first: AzMail signs with a key of its own, whose public half goes into your domain's DNS.
azmail-smtp-enter-server = Enter the SMTP server's name, e.g. smtp.example.org.
azmail-smtp-bad-port = The port is a number from 1 to 65535.

## File: Info, Help, Print

azmail-file-info = Info
azmail-file-print = Print
azmail-file-help = Help
azmail-file-options = Options
azmail-file-exit = Exit
azmail-info-no-account = Add an email account to send and receive mail. AzMail stores every folder as files on this computer.
azmail-info-azlin = Azlin drive { $drive } ({ $server }) - { $folders } folders, { $unread } unread
azmail-info-run-server = the token server of this run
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
azmail-print-no-pdf = PDF export is not enabled in this build.
azmail-print-select-first = Select a message to print first.
azmail-printed-to = Printed to { $path }
azmail-print-not-drawn = The first page could not be drawn.
azmail-print-into = Into { $folder }
azmail-print-printer = Printer
azmail-print-pdf-file = PDF file
azmail-print-settings = Settings
azmail-print-memo = Memo Style
azmail-print-memo-what = Your name over the message's header lines, then its text.
azmail-print-preview = Preview
azmail-print-nothing-open = No message is open. Select a message in the list before using File > Print.
azmail-print-pages = { $pages ->
    [one] 1 page
   *[other] Page 1 of { $pages }
 }
azmail-print-drawing = Drawing the preview…
azmail-print-not-read = The PDF could not be read back: { $why }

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
azmail-compose-local-queued = In the Outbox of Local Folders. { $reason } AzMail tries again at every Send/Receive (F9); with an account (File > Info > Add Account) it can send through your provider instead.
azmail-compose-local-note = No account: AzMail sends from this computer, straight to the recipients' mail servers.
azmail-compose-azlin-queued = In the Outbox. { $reason } AzMail tries again at every Send/Receive (F9).
azmail-compose-azlin-note = Azlin account: drafts and Sent copies sync to your drive on Send/Receive. Outgoing messages are sent as configured in Account Settings > Sending.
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
azmail-compose-saving = Saving the draft…
azmail-compose-saved = Draft saved at { $time }.
azmail-compose-status-queued = In the Outbox, sent with the next Send/Receive: { $reason }
azmail-compose-not-sent = Not sent: { $reason }
azmail-compose-attachments = { $count ->
    [one] 1 attachment
   *[other] { $count } attachments
 }
azmail-compose-link-first = Type the link's address first.
azmail-compose-not-an-address = { $entry } is not a valid email address.
azmail-outbox-next-try = Next try { $when } ({ $attempts ->
        [one] 1 try
       *[other] { $attempts } tries
    })
azmail-outbox-failed = Not sent ({ $attempts ->
        [one] 1 try
       *[other] { $attempts } tries
    })
azmail-outbox-next-sync = Goes with the next Send / Receive
azmail-compose-account-gone = The account is gone.
azmail-compose-refused = Not delivered to { $who }.
azmail-compose-refused-waiting = AzMail is still trying { $who }.
azmail-compose-refused-others = Everyone else has it.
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
azmail-ban-sends-nothing = Sending is disabled for this account; outgoing messages stay in the Outbox.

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
azmail-shortcut-leave-file = Leave the File tab
azmail-shortcut-save-draft = Save the draft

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
    [one] The server did not give out 1 message. The next Send/Receive asks for it again.
   *[other] The server did not give out { $count } messages. The next Send/Receive asks for them again.
 }
azmail-sync-too-large = { $count ->
    [one] 1 message is too large for AzMail and stays on the server.
   *[other] { $count } messages are too large for AzMail and stay on the server.
 }
azmail-sent-notice = Sent: { $subject }

## AzMail's own refusals: a folder command it will not run, and a command that stopped (SyncError::Refused)

azmail-refuse-rename-built-in = built-in folders (Inbox, Sent, Drafts, Trash, Junk, Archive) cannot be renamed
azmail-refuse-delete-built-in = built-in folders (Inbox, Sent, Drafts, Trash, Junk, Archive) cannot be deleted
azmail-refuse-no-trash = the server has no Trash folder; delete messages from Trash on the server permanently
azmail-command-canceled = AzMail canceled this command unexpectedly. Run Send/Receive to refresh folder status.
azmail-refuse-name-empty = the folder needs a name: { $name }
azmail-refuse-name-chars = folder names cannot contain control characters, `*`, or `%`: { $name }
azmail-refuse-name-delimiter = folder names cannot contain `{ $delimiter }` (use `{ $delimiter }` only between subfolders): { $name }
azmail-refuse-name-long = the folder name is longer than 200 characters: { $name }
azmail-refuse-folder-needs-name = a folder needs a name
azmail-refuse-folder-taken = a folder of this name is there already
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
azmail-share-refused = The system refused to share: { $reason }
azmail-share-too-big = This file is too big to share ({ $size }).
azmail-share-nothing = Select an item to share first.
azmail-open-not-mail = This link is not a mail address: AzMail opens mailto: links.
azmail-open-file = AzMail cannot open the file { $name } yet.
azmail-open-text = AzMail opens mailto: links only.
azmail-mailto-cut = The link contained more text than a message allows; the excess was omitted.
azmail-more-attachments = ({ $count } more attachments)
azmail-sidebar-up-to-date = Up to date
azmail-sidebar-failed = Failed
azmail-sidebar-partly = Incomplete

azmail-notice-sync-running = Send/Receive is running: try again when it is done.
azmail-notice-no-such-folder = The server has no such folder.
azmail-notice-imap-send-receive-first = Send/Receive (F9) first: AzMail signs in to the mail server then.
azmail-imap-removed-held = { $count ->
    [one] 1 message of { $folder } is gone from the server; it stays on this computer for { $days } days, in { $where }.
   *[other] { $count } messages of { $folder } are gone from the server; they stay on this computer for { $days } days, in { $where }.
 }
azmail-imap-hold-refused = { $count ->
    [one] The server no longer has 1 message you have, and it was left in its folder because { $why }: a later Send/Receive that can date it takes it out of the folder.
   *[other] The server no longer has { $count } messages you have, and they were left in their folders because { $why }: a later Send/Receive that can date them takes them out of the folders.
 }
azmail-imap-problem = The server did not take a change in { $folder }: { $why }
azmail-imap-sweep-failed = Old removed mail could not be cleaned up on this computer: { $why }
azmail-cmd-save-attachment = Save as...
azmail-option-recent-only = Download only recent mail at first (a year, 5000 messages a folder)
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
azmail-ask-delete-folder = Delete the folder “{ $folder }”?
azmail-ask-delete-folder-detail = The folder and the mail in it are deleted on the server too.
azmail-ask-delete-all = { $count ->
    [one] Delete the one message of “{ $folder }”?
   *[other] Delete all { $count } messages of “{ $folder }”?
 }
azmail-ask-delete-all-to-trash = They move to the Trash.
azmail-ask-delete-all-for-good = They are deleted for good.
azmail-ask-delete-chosen = { $count ->
    [one] Delete this message for good?
   *[other] Delete these { $count } messages for good?
 }
azmail-ask-delete-chosen-detail = This cannot be undone.
azmail-ask-button-delete = Delete
azmail-ask-folder-name = Name (write Work/2027 for a folder inside Work):
azmail-ask-new-folder = New folder
azmail-ask-rename-folder = Rename folder
azmail-cmd-copy-to = Copy to
azmail-notice-select-folder-first = Open a folder first.
azmail-notice-folder-has-a-task = The Inbox, Sent, Drafts, Trash, Junk and Archive keep their names and stay.
azmail-notice-folder-is-empty = The folder is empty.
azmail-notice-folder-made = Folder made
azmail-notice-folder-not-made = Could not make the folder: { $why }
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
azmail-option-isp-database = Look up unknown mail servers in Mozilla's provider database (sends the domain name)

## Sending through a relay service (beta)
azmail-route-relay = Through a relay service (beta)
azmail-route-relay-described = Through { $service } (relay service)
azmail-relay-service = Service:
azmail-relay-region = Region of the service (for example eu-west-1):
azmail-relay-region-example = eu-west-1
azmail-relay-login = SMTP login of the service:
azmail-relay-key = Key or token of the service:
azmail-relay-key-note = Leave it empty to keep the saved key.
azmail-relay-note = Mail goes to { $service } ({ $host }, port { $port }), signed in with the key above. The sending domain must be verified at the service. The service's own help: { $docs }
azmail-relay-secret-cloudflare = A Cloudflare API token with the permission Email Sending: Edit
azmail-relay-secret-resend = A Resend API key
azmail-relay-secret-ses = The SMTP password made for the SMTP user (not the IAM secret key itself)
azmail-relay-secret-brevo = A Brevo SMTP key (not an API key)
azmail-relay-secret-postmark = The server token (it is the user name and the password)
azmail-relay-secret-mailgun = The SMTP password of the sending domain
azmail-relay-secret-sendgrid = A SendGrid API key with the Mail Send permission
azmail-relay-secret-mandrill = An active Mailchimp Transactional API key
azmail-relay-choose-service = Choose the relay service.
azmail-relay-enter-key = Enter the key or token of the relay service.
azmail-relay-enter-region = Enter the region of the service, for example eu-west-1.
azmail-relay-bad-region = { $region } is not a valid region name (use letters, digits, and hyphens).
azmail-relay-enter-login = Enter the SMTP login of the service.
azmail-keyring-relay-saved = The key of the relay service is saved in the system keyring.
azmail-keyring-relay-not-saved = The key of the relay service could not be saved in the system keyring ({ $outcome }): AzMail keeps it only until it is closed - enter it again then.
azmail-keyring-no-relay = The system keyring has no key of the relay service for this account ({ $outcome }): mail waits in the Outbox until you enter the key under Account Settings, Sending.
azmail-reading-relay = Reading the key of the relay service from the system keyring…

## Moving mail from an old account (beta)
azmail-info-move-mail = Move Mail (beta)
azmail-option-migration-method = Move mail with (beta)
azmail-migrate-title = Move Mail (beta)
azmail-migrate-intro = Copies the mail of an old account into a new one, folder by folder, with read marks and dates. The old account keeps its mail. A stopped run goes on where it ended.
azmail-migrate-need-two = Add the old account and the new account first (File > Info > Add Account). The new account has to be an IMAP or a JMAP account. Azlin drives are not moved from here.
azmail-migrate-from = Move the mail of:
azmail-migrate-to = into:
azmail-migrate-method = Method: { $method }. File > Options > Mail changes it.
azmail-migrate-choice-pull = Pull (beta)
azmail-migrate-choice-imap-copy = IMAP copy (beta)
azmail-migrate-choice-gmail-forwarding = Gmail forwarding rule (beta)
azmail-migrate-choice-graph-forwarding = Outlook and Microsoft 365 forwarding rule (beta)
azmail-migrate-choice-manual-forwarding = Forwarding set by hand (beta)
azmail-migrate-pull-what = Pull: while you stay signed in, AzMail downloads messages from the old account into the new one without changing settings at the old provider.
azmail-migrate-unfinished = This method is not available yet: it needs an app of ours registered at the provider. Choose Pull under File > Options > Mail.
azmail-app-id-is = App ID for { $provider }: { $id }
azmail-app-id-missing = No app ID for { $provider } yet.
azmail-app-id-problem = The team's app ID cannot be used: { $why }
azmail-app-id-share = Use for the whole team
azmail-app-id-share-of = Use for the team of { $account }
azmail-app-id-replace = Replace the team's app ID
azmail-app-id-other = The team's drive has another app ID for { $provider }: { $id }
azmail-app-id-waits = It goes into the team's drive with the next Send / Receive.
azmail-app-id-shared = The app ID for { $provider } is in the team's drive.
azmail-app-id-not-shared = The app ID could not be shared: { $why }
azmail-app-id-own = Own app ID
azmail-migrate-start = Start moving
azmail-migrate-stop = Stop
azmail-migrate-waiting-key = Reading the passwords from the system keyring…
azmail-migrate-connecting = Connecting to the two accounts…
azmail-migrate-running = Copying { $folder }: { $done } messages so far.
azmail-migrate-stopping = Stopping after the batch in progress…
azmail-migrate-done = { $copied ->
    [one] Moved 1 message.
   *[other] Moved { $copied } messages.
 } { $skipped } were there already, { $failed } could not be moved.
azmail-migrate-done-stopped = Stopped. { $copied ->
    [one] Moved 1 message.
   *[other] Moved { $copied } messages.
 } Start moving goes on where this ended.
azmail-migrate-folders-made = Folders made in the new account: { $folders }
azmail-migrate-same = Choose two different accounts.
azmail-migrate-wait-for-sync = Send / Receive is running: wait until it is done.
azmail-migrate-busy = Send / Receive waits until the mail is moved.
azmail-migrate-no-key = The system keyring has no password for { $account } ({ $outcome }): enter it under Account Settings first.
azmail-migrate-old-failed = The old account { $account } could not be opened: { $why }
azmail-migrate-new-failed = The new account { $account } could not be opened: { $why }
azmail-migrate-copy-failed = The copy stopped: { $why }
azmail-migrate-crashed = The copy stopped unexpectedly. Start moving goes on where it ended.

# ---- File > Info > Rules (beta) ----
azmail-info-rules = Rules (beta)
azmail-rules-title = Rules (beta)
azmail-rules-intro = Rules file, mark or delete new Inbox mail after each Send/Receive.
azmail-rules-no-server = Rules need an account with folders on a server (IMAP or JMAP).
azmail-rules-of = Rules of { $account }
azmail-rules-unreadable = Cannot load the rules file: { $why }. AzMail leaves it untouched and skips rules until fixed.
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
azmail-ai-sort-intro = New mail in the Inbox is sorted on this device. Words and headers decide first. A model decides only what they cannot.
azmail-ai-sort-no-model = Without an installed model, only the words decide.
azmail-ai-sort-no-account = Add an account to sort its mail.
azmail-ai-sort-unreadable = The sorting rules file cannot be read: { $why } Changes will not be saved until it is fixed.
azmail-ai-sensitivity = Sensitivity (0 to 100)
azmail-ai-rule-invoice = Invoices and receipts
azmail-ai-rule-newsletter = Newsletters and marketing
azmail-ai-rule-needs-reply = Mail that needs a reply
azmail-ai-rule-meeting = Meeting invitations
azmail-ai-rule-personal = Personal mail
azmail-ai-rule-fraud = Possible fraud
azmail-ai-then-label = Adds the label “{ $name }”
azmail-ai-then-category = Sorts it into { $name }
azmail-ai-then-folder = Suggests filing it in “{ $name }”
azmail-ai-then-archive = Suggests archiving it
azmail-ai-then-read = Suggests marking it as read
azmail-ai-then-suspect = Counts as a sign of fraud
azmail-ai-error-write = The sorting rules could not be written: { $why }
azmail-sieve-uploaded = The server runs your rules now: it files new mail itself.
azmail-sieve-declined = The server already runs its own filter script ({ $name }). AzMail leaves it untouched and runs your rules on this computer.
azmail-sieve-problem = The server did not take your rules: { $why }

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
azmail-spam-reason-too-much = It has more links than an honest mail.
azmail-spam-reason-unreadable = Some of its text cannot be read.
azmail-spam-reason-reply-elsewhere = Answers go to another address.
azmail-spam-reason-link = A link hides where it leads.
azmail-spam-reason-wants = It asks for data or money.
azmail-spam-reason-blackmail = It demands money for silence.
azmail-spam-reason-asks-password = It asks for a password.
azmail-spam-reason-program = A program is attached.
azmail-spam-reason-letters = An address mixes two alphabets.
azmail-spam-reason-only-code = It is only a picture with a QR code.
azmail-spam-reason-model = The model on this computer takes it for a fraud.
azmail-info-spam = Spam check (beta)
azmail-spam-title = Spam check (beta)
azmail-spam-intro = Checks recent mail in Inbox and Junk and suggests moves. Mail moves once you confirm.
azmail-spam-no-server = Spam check requires an IMAP or JMAP account with server folders.
azmail-spam-of = Spam check of { $account }
azmail-spam-looking = Looking at the mail…
azmail-spam-nothing = No changes to suggest: messages match where the server placed them.
azmail-spam-unreadable = Previous spam decisions file cannot be read: { $why } AzMail leaves it unchanged and skips suggestions until fixed.
azmail-spam-failed = The mail could not be looked at: { $why }
azmail-spam-to-junk = Move to Junk
azmail-spam-to-inbox = Move to the Inbox
azmail-spam-keep = Leave it
azmail-spam-row-inbox = { $from }: { $subject } (in the Inbox)
azmail-spam-row-junk = { $from }: { $subject } (in Junk)
azmail-spam-send-receive-first = Run Send / Receive first: the move needs a signed-in account.
azmail-spam-error-write = Could not save your spam decision: { $why }
azmail-spam-again = Look again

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
azmail-crypt-no-keyring = The system keyring did not answer.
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
azmail-crypt-code-noted = Code Noted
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
azmail-fraud-honest = This is not a fraud
azmail-fraud-account-right = The account is right
azmail-fraud-file-unreadable = AzMail cannot read its file { $file }. Some warnings of fraud are missing.
azmail-fraud-file-newer = A newer AzMail wrote { $file }. Some warnings of fraud are missing until you update.
azmail-fraud-account-not-yet = The bank account in this mail is not checked yet.
azmail-fraud-account-keyring = The bank account in this mail is not checked, because the keychain is closed ({ $why }).
azmail-fraud-account-key-lost = The bank account in this mail is not checked, because the key of the known accounts is missing from the keychain.
azmail-fraud-account-failed = The bank account in this mail is not checked: { $why }
azmail-fraud-account-encrypted = The bank account in the encrypted part of this mail is not checked.
azmail-fraud-account-one = A bank account in this mail is not checked.
azmail-fraud-account-no-sender = The bank account in this mail is not checked, because the mail does not name one sender.
azmail-fraud-account-other-folder = Bank accounts are not checked in this folder.
azmail-fraud-account-beside = This mail also names a bank account that is new for this sender.
azmail-fraud-new-list-failed = AzMail cannot start a new list: { $why }
azmail-fraud-text-not-read = AzMail cannot read all of this mail and has not checked it.
azmail-fraud-stopped = the check stopped unexpectedly
azmail-fraud-new-list = Start new list
azmail-ask-link = Open { $target }?
azmail-ask-link-other = The link shows { $shown }.
azmail-ask-link-suspicious = This mail may be a fraud.
azmail-ask-file = Open { $file }?
azmail-ask-file-save = Save { $file }?
azmail-ask-file-page = This attachment is a web page that asks for a password.
azmail-ask-file-program = This attachment is a program.
azmail-ask-button-save = Save
azmail-ask-button-open = Open

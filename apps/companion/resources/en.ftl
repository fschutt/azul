# The words of the AzReview companion, English. Every key is in de.ftl too (l10n_test.rs checks it).
# A { $name } is filled in by the screen. One line per key.

app-name = AzReview Companion

# ---- navigation
nav-back = Back
nav-close = Close
nav-settings = Settings
tab-remote = Remote
tab-files = Files
tab-buttons = Buttons
tabs-name = Screens

# ---- the connection
conn-connected = Connected
conn-searching = Searching
conn-lost = Connection lost
conn-offline = Not connected
conn-latency = { $ms } ms

# ---- pairing (screen A)
pair-title = Connect to AzReview
pair-intro = In AzReview, press "Pair phone". Then scan the code or paste it here.
pair-permission-ios = Your iPhone will ask to find devices on your local network. Tap Allow, or the app cannot find your Mac.
pair-permission-android = Your phone and your Mac must be on the same Wi-Fi.
pair-find = Find Mac
pair-paste = Paste pairing code
pair-scan = Scan QR code
pair-cable = Your phone and your Mac must be on the same Wi-Fi.
pair-searching-title = Looking for AzReview
pair-searching-body = AzReview must be open on your Mac, and your phone and Mac must be on the same Wi-Fi.
pair-attempt = Attempt { $n }
pair-cancel = Cancel
pair-found-title = Found { $mac }
pair-replace-title = Connect to { $mac }?
pair-replace-body = This phone will forget { $old }.
pair-replace = Replace
pair-found-body = Compare the number with the one in AzReview on your Mac, then confirm there.
pair-code-label = Pairing code
pair-waiting = Waiting for confirmation on your Mac
pair-connected-title = Connected to { $mac }
pair-connected-body = You can now pan and zoom, browse files and use the quick buttons.
pair-start = Start
pair-back = Back
pair-scan-title = Scan code in AzReview
pair-demo = Try without Mac
pair-paste-empty = No pairing code in the clipboard. Copy one in AzReview first.
pair-paste-not-offer = This is not an AzReview pairing code.
pair-paste-version = This pairing code is from another version. Update this app or AzReview.
pair-paste-damaged = This pairing code is damaged. Show another one in AzReview.
pair-paste-toolong = This is too long for a pairing code.
settings-leave-demo = Leave demo
settings-demo-note = Demo mode: a simulated Mac answers.

# ---- when it does not work
fail-retry = Try again
fail-paste = Paste another code
fail-settings = Open Settings
fail-nopermission-title = No access to local network
fail-nopermission-body = Open Settings, choose this app and turn on Local Network.
fail-camera-title = No access to camera
fail-camera-body = Open Settings, choose this app and allow the camera.
fail-notfound-title = AzReview not found
fail-notfound-body = Open AzReview on your Mac and connect your phone to the same Wi-Fi.
fail-updatecompanion-title = Update this app
fail-updatecompanion-body = AzReview on your Mac is newer. In AzReview, open Settings, Devices and install this app again over the cable.
fail-updateazreview-title = Update AzReview
fail-updateazreview-body = AzReview on your Mac is too old for this app. Update AzReview, then try again.
fail-declined-title = Pairing declined
fail-declined-body = The pairing was declined on your Mac. Try again if this was a mistake.
fail-wrongcode-title = Code not valid
fail-wrongcode-body = The code is damaged or already used. Show another one in AzReview.
fail-expired-title = Code expired
fail-expired-body = A pairing code works for five minutes. Show another one in AzReview.
fail-forgotten-title = Phone no longer paired
fail-forgotten-body = This phone was removed in AzReview. Pair it again.
fail-busy-title = AzReview is busy
fail-busy-body = Another phone is pairing, or four phones are already paired. Try again in a minute, or remove a phone in AzReview.
fail-addresschanged-title = Mac not reachable
fail-addresschanged-body = Open AzReview on your Mac. If that does not help, the Mac has another address now: pair again.
fail-pairagain = Pair again
fail-timeout-title = AzReview does not answer
fail-timeout-body = Check that the Mac is awake and on the same Wi-Fi, then try again.

# ---- the remote (screen B)
remote-no-file = No file open in AzReview
remote-page = Page { $n } of { $m }
remote-line = Line { $n }
remote-pad = Touch pad for the page in AzReview
remote-hint = Drag to pan. Pinch to zoom around the pen. Double-tap to fit the width.
remote-zoom = { $percent } %
remote-fit = Fit width
remote-reset = Reset view
remote-prev = Previous page
remote-next = Next page
remote-picture = Page in AzReview, with the visible part marked
remote-page-strip = Swipe for the next or previous page
remote-context-line = Buttons use line { $n }
remote-context-region = Buttons use the marked region
remote-context-page = Buttons use page { $n }
remote-context-board = Buttons use the whiteboard
remote-context-none = Open a file in AzReview to use the buttons
remote-lost = Connection lost. Reconnecting
remote-hint-board = Drag to move the board. Pinch to zoom. Double-tap to fit the board.
remote-picture-board = Whiteboard in AzReview, with the visible part marked
remote-overview = Overview of the whiteboard
surface-code = Code review
surface-board = Whiteboard
surface-board-named = Whiteboard { $name }
board-items = { $n } items
board-item = 1 item
board-empty = Empty board
return-back = Back to { $where }
return-where = { $file } p{ $page } l{ $line }
return-where-nolines = { $file } p{ $page }
return-continue = Continue reviewing
return-name = Continue reviewing: go back to { $where }
finished-done = Agent finished: { $where }
finished-suggestion = Agent has a suggestion: { $where }
finished-noaction = Agent finished, nothing to change: { $where }
finished-failed = Agent could not answer: { $where }

# ---- the four quick buttons
button-state-sending = Sending
button-state-received = Sent
button-state-working = Working
button-state-suggested = Suggestion waiting
button-state-done = Done
button-state-failed = Failed
button-name = { $label }: sends your instruction to AzReview

# ---- files (screen C)
files-root = Workspace
files-empty = This folder is empty
files-loading = Loading
files-more = Load more
files-error = Could not load the folder: { $why }
files-why-not-connected = the phone is not connected to the Mac
files-why-no-answer = the Mac did not answer
files-why-connection-lost = the connection was lost
files-why-outside-workspace = that folder is not inside the workspace
files-retry = Try again
files-opened = Opened in AzReview
files-under-review = Under review
files-folder = Folder
files-file = File
files-state-clean = No unresolved items
files-state-unresolved = Unresolved suggestions
files-state-working = Agent working
files-breadcrumb = Folders

# ---- the buttons editor (screen D)
editor-title = Quick buttons
editor-save = Save
editor-reset = Reset to defaults
editor-slot = Button { $n }
editor-label = Label
editor-text = Instruction
editor-count = { $n } / { $max }
editor-hint = A button sends its instruction to AzReview, with the marked region, line or page.
editor-capped = Cut to { $max } characters
editor-saved = Saved in AzReview
editor-label-name = Label of button { $n }
editor-text-name = Instruction of button { $n }

# ---- settings and about (screen E)
settings-title = Settings
settings-mac = Mac
settings-connected = Connected, { $ms } ms
settings-not-connected = Not connected
settings-quick-buttons = Quick buttons
settings-quick-buttons-hint = Hold a button on the remote to edit
settings-forget = Forget Mac
settings-forget-ask = Forget { $mac }? You will need to pair again.
settings-forget-yes = Forget
settings-forget-no = Keep
settings-about = About
settings-log = Connection log
settings-log-empty = No log entries yet.
settings-version = Version { $v }
settings-protocol = Protocol { $p }
settings-licence = MIT license. Part of AzReview.
settings-no-mac = No Mac paired

# AzReview's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzReview

azreview-about-summary = Pen-first code review: browse a repository folder page by page, annotate code with ink and voice notes, and save review sessions locally.
azreview-shortcuts-review = Review
azreview-shortcut-save = Save the session now
azreview-shortcut-meaning = Take a pen (the same key again: its next nib)
azreview-shortcut-previous-nib = The previous nib
azreview-voice-note = { $count ->
    [one] { $count } sample of spoken rationale
   *[other] { $count } samples of spoken rationale
 }
azreview-no-files = No reviewable files under { $folder }
azreview-save-failed = The session was not saved: { $why }
azreview-menu-ink = Ink
azreview-cycle-nib = Cycle nib
azreview-toggle-recording = Start / stop recording
azreview-menu-session = Session
azreview-save-now = Save now
azreview-reveal-archive = Reveal archive folder
azreview-files = Files
azreview-stop-recording = Stop recording
azreview-record = Record
azreview-save = Save
azreview-settings = Settings
azreview-files-switch = Show or hide the files
azreview-page = Page { $n }
azreview-dismiss = Dismiss
azreview-open-file = Open a file to begin
azreview-meaning-scope = scope
azreview-meaning-issue = issue
azreview-meaning-question = question
azreview-meaning-duplicate = duplicate
azreview-meaning-praise = praise
azreview-nib-marker = marker
azreview-nib-pen = pen
azreview-nib-audio-pen = audio pen

## Recording (the recorder's panel, src/recorder_panel.rs)

azreview-rec-status-idle = Not recording
azreview-rec-status-recording = Recording
azreview-rec-status-paused-user = Paused by you
azreview-rec-status-paused-idle = Paused: nothing happened for a while
azreview-rec-status-paused-quota = Paused: the disk is nearly full
azreview-rec-status-paused-locked = Paused: the screen is locked
azreview-rec-described-idle = Not recording
azreview-rec-described-recording = Recording, { $time } recorded
azreview-rec-described-paused = Recording paused, { $time } recorded. { $why }
azreview-rec-start = Start recording
azreview-rec-stop = Stop recording
azreview-rec-pause = Pause
azreview-rec-resume = Resume
azreview-rec-pause-described = Pause the recording (hotkey { $hotkey })
azreview-rec-resume-described = Resume the recording (hotkey { $hotkey })
azreview-rec-track-screen = Screen
azreview-rec-track-camera = Camera
azreview-rec-track-audio = Microphone
azreview-rec-problem = { $track }: { $why }
azreview-rec-disk-free = { $free } free on the disk.
azreview-rec-disk-low = The disk is getting full: { $free } free.
azreview-rec-disk-full = The disk is full ({ $free } free): the recording stays paused until there is room.
azreview-rec-disk-unknown = Available disk space could not be read; auto-pause is disabled.
azreview-rec-minutes-left = { $minutes ->
    [one] About { $minutes } minute left.
   *[other] About { $minutes } minutes left.
 }
azreview-rec-hours-left = { $hours ->
    [one] About { $hours } hour left.
   *[other] About { $hours } hours left.
 }
azreview-rec-dropped = { $count ->
    [one] { $count } picture was dropped: the encoder was behind.
   *[other] { $count } pictures were dropped: the encoder was behind.
 }
azreview-rec-will-display = Records everything on the display while it runs: every app, every window, and the pointer.
azreview-rec-will-window = Records only the AzReview window.
azreview-rec-will-own = Records only AzReview's rendered frames.
azreview-rec-will-camera = Records the camera
azreview-rec-will-voice = Records the microphone
azreview-rec-will-events = Keeps a log of the pen, the files opened and the words said.
azreview-rec-denied = { $track } is not recorded: the system did not allow { $who } ({ $why })
azreview-rec-access-allowed = { $track }: allowed.
azreview-rec-access-not-asked = { $track }: the system asks when the recording starts.
azreview-rec-access-denied = { $track }: off for { $who }. Switch it on in the system's privacy settings, then start again.
azreview-rec-access-restricted = { $track }: restricted on this computer (a profile or parental controls).
azreview-rec-notice-disk-low = The disk is getting full: { $free } free, and the recording pauses below { $min }.
azreview-rec-notice-resumed = The recording goes on.
azreview-rec-notice-ending = The recording reaches its longest length in { $time }.
azreview-rec-notice-length-reached = The recording reached its longest length and stopped.
azreview-rec-notice-screen-gap = The screen was away for a while ({ $why }): the video has a gap there.
azreview-rec-notice-manifest-error = The recording's notes could not be written: { $why }
azreview-rec-error-busy = A recording is going already.
azreview-rec-error-nothing = Screen, camera, and microphone are all off in Settings, so there is nothing to record.
azreview-rec-error-disk-full = The disk has { $free } free, under the { $min } the recorder keeps free: make room, or lower that limit in the settings.
azreview-rec-error-io = Could not start recording: { $why }
azreview-rec-error-window-source = Window capture requires a system window ID that is not available yet; select a display or AzReview frames in Settings instead.
azreview-rec-notice-saved = Saved: { $name } ({ $length }, { $size })
azreview-rec-notice-recovered =
    { $count ->
    [one] Recovered { $count } interrupted recording.
       *[other] Recovered { $count } interrupted recordings.
     }
azreview-rec-error-delete = { $name } was not deleted: { $why }
azreview-rec-error-recover = Could not recover { $name }: { $why }
azreview-rec-window-title = Recording
azreview-rec-hotkey-description = Pause or resume the recording
azreview-rec-hotkey-unavailable = The pause key is not available: another program has it.
azreview-rec-preview-on = Show the camera
azreview-rec-preview-off = Hide the camera
azreview-rec-preview = Camera preview
azreview-rec-list-title = Recordings
azreview-rec-reveal = Show folder
azreview-rec-delete = Delete
azreview-rec-delete-sure = Delete for good?
azreview-rec-notice-display-missing = Configured display { $id } was not found; recording the display containing this window instead.
azreview-menu-recorder = Recording...
azreview-rec-who-unknown = the program that started AzReview
azreview-rec-state-complete = Complete
azreview-rec-state-recovered = Recovered after the app ended
azreview-rec-state-unfinished = Not finished
azreview-rec-state-damaged = Cannot be read
azreview-rec-row-problem = { $why }
azreview-rec-export = Export video
azreview-rec-export-cancel = Cancel export
azreview-rec-export-open = Open video
azreview-rec-export-running = Making the video: { $percent } %
azreview-rec-export-done = Video: { $name } ({ $size })
azreview-rec-export-failed = Could not export video: { $why }
azreview-rec-export-cancelled = The export was canceled.
azreview-rec-export-note = Note: { $note }
azreview-rec-error-export = { $name } was not exported: { $why }

## Whiteboard

azreview-whiteboard-notice-too-many-items = Whiteboard limit reached ({ $limit } items): remove an item first.
azreview-whiteboard-notice-pictures-too-big = The pictures on the whiteboard take as much memory as they may ({ $limit } pixels): remove a cutout first.
azreview-whiteboard-notice-picture-too-big = This cutout's picture has { $px } pixels, more than the { $limit } a cutout may have: circle less code.
azreview-whiteboard-notice-picture-invalid = The cutout's picture could not be used: its bytes do not match its size.
azreview-whiteboard-notice-scale-lowered = This cutout is large: its picture is drawn at { $used }% scale instead of { $wanted }% so that it fits in memory, so it is a little less sharp.
azreview-whiteboard-notice-label-shortened = Labels can be at most { $limit } characters; extra text was trimmed.
azreview-whiteboard-notice-no-such-item = Item { $id } not found on whiteboard.
azreview-whiteboard-notice-arrow-to-itself = An arrow needs two different cutouts: it cannot start and end on the same one.
azreview-whiteboard-notice-arrow-needs-a-cutout = An arrow has to start or end on a cutout.
azreview-whiteboard-notice-arrow-repeated = There is an arrow like this one already.
azreview-whiteboard-notice-board-repaired = { $dropped } invalid items in the saved whiteboard were skipped.
azreview-whiteboard-jump-file-changed = The file has changed since this was circled; these lines are as they were.
azreview-whiteboard-jump-lines-moved = These lines moved: they are now at lines { $first } to { $last }.
azreview-whiteboard-jump-lines-changed = These lines have changed since they were circled.
azreview-whiteboard-jump-file-missing = File not found
azreview-whiteboard-store-not-a-board = Not a valid AzReview whiteboard ({ $why }). Original file left untouched; starting with an empty whiteboard.
azreview-whiteboard-store-too-new = This whiteboard was saved by a newer AzReview (its format is { $found }). It is left as it is and the whiteboard starts empty.
azreview-whiteboard-store-too-large = Whiteboard file exceeds the size limit ({ $bytes } bytes). Original file left untouched; starting with an empty whiteboard.
azreview-whiteboard-surface = Whiteboard
azreview-whiteboard-empty = Circle some code with the pen, then drag the circled part to this bar, or press "Send to whiteboard" under it, to keep it here. Draw arrows between the pieces to show how they belong together.
azreview-whiteboard-drawing = Drawing the picture...
azreview-whiteboard-picture-missing = The picture is not available. These are the lines it shows:
azreview-whiteboard-cutout-name = { $file }, lines { $first } to { $last }
azreview-whiteboard-label-placeholder = Add a label
azreview-whiteboard-label-name = Label of { $file }, lines { $first } to { $last }
azreview-whiteboard-arrow-label-name = Label of the arrow
azreview-whiteboard-grip = Drag me to the whiteboard
azreview-whiteboard-send = Send to whiteboard
azreview-whiteboard-send-name = Send lines { $first } to { $last } of { $file } to the whiteboard
azreview-whiteboard-armed-name = Circled lines { $first } to { $last }: { $seconds } seconds left to take them to the whiteboard
azreview-whiteboard-tip = Tip: circle some code, then drag the circled part to the right bar
azreview-whiteboard-help-title = Using the whiteboard
azreview-whiteboard-help-circle = Circle some lines of code with the pen. The circle stays armed for a few seconds; the ring round its grip shows how many are left.
azreview-whiteboard-help-lift = Take the circled part by its grip (the small square at its top right corner), or press and hold inside the circle.
azreview-whiteboard-help-drop = Drop it on the bar at the right (move to the edge of the window to open it), or press "Send to whiteboard" and it goes there by itself.
azreview-whiteboard-help-jump = Double click a cutout to jump back to its lines in the code.
azreview-whiteboard-help-boards = A folder can hold multiple whiteboards (switch via the menu at the top of the bar). Snapshots capture the current board along with your reasoning.
azreview-whiteboard-notice-too-many-boards = This folder has { $limit } whiteboards, as many as it has room for: delete one first.
azreview-whiteboard-notice-board-name-cut = Whiteboard names can be at most { $limit } characters; extra text was trimmed.
azreview-whiteboard-notice-board-name-empty = A whiteboard needs a name.
azreview-whiteboard-notice-no-such-board = Whiteboard not found in this folder.
azreview-whiteboard-notice-board-busy = The whiteboard is being kept or opened: one moment.
azreview-whiteboard-notice-history-full = Whiteboard history is full (limit: { $snapshots } snapshots, { $items } items, or { $megabytes } MB of text); current history kept.
azreview-whiteboard-notice-no-such-snapshot = Snapshot not found on this whiteboard.
azreview-whiteboard-notice-pictures-pending = A picture is still being drawn: one moment, then take the snapshot.
azreview-whiteboard-boards-not-an-index = Could not read the folder's whiteboard list ({ $why }). Existing file left untouched; starting a new list.
azreview-whiteboard-boards-too-new = Whiteboard list was saved by a newer version of AzReview (format { $found }). File left untouched.
azreview-whiteboard-boards-too-large = Whiteboard list exceeds the size limit ({ $bytes } bytes). Existing file left untouched; starting a new list.
azreview-whiteboard-board-default = Board { $n }
azreview-whiteboard-board-copy = { $name } copy
azreview-whiteboard-boards-switcher = Whiteboards, open: { $name }
azreview-whiteboard-board-new = New whiteboard
azreview-whiteboard-board-rename = Rename
azreview-whiteboard-board-duplicate = Duplicate
azreview-whiteboard-board-delete = Delete
azreview-whiteboard-board-up = Up
azreview-whiteboard-board-down = Down
azreview-whiteboard-board-undo = Undo
azreview-whiteboard-board-deleted = Whiteboard "{ $name }" deleted
azreview-whiteboard-board-rename-name = Name of the whiteboard { $name }
azreview-whiteboard-board-loading = Opening the whiteboard...
azreview-whiteboard-board-imported = Imported whiteboard
azreview-whiteboard-export = Export...
azreview-whiteboard-export-name = Export the open whiteboard as a JSON file
azreview-whiteboard-import = Import...
azreview-whiteboard-import-name = Open a whiteboard file as a new whiteboard
azreview-whiteboard-export-title = Export "{ $name }" as a JSON file
azreview-whiteboard-export-what = One file with the cutouts and arrows, and for each cutout the code it shows, a link to those lines at the revision they were circled at, and the picture. A web viewer can open it.
azreview-whiteboard-export-author = The file names its author: { $author } (the name git is set up with; the setting whiteboard-author changes it or leaves it out).
azreview-whiteboard-export-author-none = The file names no author (the setting whiteboard-author is off, or git has no name).
azreview-whiteboard-export-pictures-inside = Pictures inside the file
azreview-whiteboard-export-pictures-beside = Pictures in a folder beside the file
azreview-whiteboard-export-scope-history = Board and history ({ $n } snapshots)
azreview-whiteboard-export-scope-board = Only the board, no history
azreview-whiteboard-export-scope-snapshot = Only snapshot { $id }
azreview-whiteboard-snapshot = Snapshot...
azreview-whiteboard-snapshot-name = Take a snapshot of the whiteboard: keep the board as it is, with the reason for it
azreview-whiteboard-history = History ({ $n })
azreview-whiteboard-history-name = The snapshots of this whiteboard
azreview-whiteboard-restore-why = Restored the board of snapshot { $id }.
azreview-whiteboard-summary-first = The first snapshot of this whiteboard: everything on it is new.
azreview-whiteboard-summary-none = No changes since { $parent }.
azreview-whiteboard-summary-counts = Since { $parent }: { $added } added, { $removed } taken off, { $moved } moved, { $changed } changed.
azreview-whiteboard-sheet-title = Take a snapshot
azreview-whiteboard-sheet-restore-title = Restore snapshot { $id }
azreview-whiteboard-sheet-code = The code is at { $rev } on { $branch }.
azreview-whiteboard-sheet-code-none = The code is in no git repository: the snapshot names no revision.
azreview-whiteboard-sheet-dirty = The working tree has changes that are not committed: the revision does not say everything.
azreview-whiteboard-sheet-pending = { $n } pictures are still being drawn: the snapshot waits for them.
azreview-whiteboard-sheet-why-placeholder = Why is the architecture like this now? Why did it change since the last snapshot?
azreview-whiteboard-sheet-why-name = The reason for the snapshot
azreview-whiteboard-sheet-why = Why? This is what the history is for: the reason the board is as it is.
azreview-whiteboard-sheet-tags-name = Tags of the snapshot
azreview-whiteboard-sheet-tags = Tags: decision numbers, links to issues and pull requests, separated by commas
azreview-whiteboard-sheet-save = Save snapshot
azreview-whiteboard-sheet-cancel = Cancel
azreview-whiteboard-history-empty = No snapshots yet. Take one to keep the board as it is, with the reason for it.
azreview-whiteboard-snapshot-open-name = Look at snapshot { $id }
azreview-whiteboard-snapshot-no-why = (no reason given)
azreview-whiteboard-snapshot-unverified = This snapshot was changed after it was written: it does not match its hash.
azreview-whiteboard-viewing = Snapshot { $id } at { $rev }, { $date } UTC: read-only
azreview-whiteboard-compare-legend = Against { $parent }: green outline, { $added } added; red ghost, { $removed } taken off; orange arrow, { $moved } moved; { $changed } changed.
azreview-whiteboard-compare-first = The first snapshot: everything in it is new.
azreview-whiteboard-compare-on = Compare
azreview-whiteboard-compare-name = Compare this snapshot with the previous one
azreview-whiteboard-compare-off = Stop comparing
azreview-whiteboard-restore = Restore...
azreview-whiteboard-back = Back
azreview-whiteboard-back-name = Back to the board
azreview-whiteboard-head-moved = The code moved from { $from } to { $to }: take a new snapshot to say why the architecture changed.
azreview-whiteboard-head-material = { $n } things that were done since the last snapshot (resolved conversations, applied patches) will start the reason.
azreview-whiteboard-head-take = Take snapshot...
azreview-whiteboard-head-dismiss = Not now
azreview-whiteboard-material-intro = Since the last snapshot:
azreview-whiteboard-material-more = ... and { $n } more
azreview-whiteboard-summary-references = The code the cutouts point at: { $moved } moved, { $changed } changed, { $vanished } gone.
azreview-whiteboard-flag-moved = moved
azreview-whiteboard-flag-changed = changed
azreview-whiteboard-flag-vanished = gone
azreview-whiteboard-flag-moved-name = The code this cutout points at moved: it is at lines { $first } to { $last } now
azreview-whiteboard-flag-changed-name = The code this cutout points at changed: it is at lines { $first } to { $last } now, not as the picture shows it
azreview-whiteboard-flag-vanished-name = The code this cutout points at is gone
azreview-whiteboard-export-go = Choose the file...
azreview-whiteboard-export-cancel = Cancel
azreview-whiteboard-exported = Exported to { $path }: { $pictures } pictures, { $links } links to code.
azreview-whiteboard-export-failed = The export failed: { $why }
azreview-whiteboard-imported = Opened "{ $name }" from { $file }.
azreview-whiteboard-import-failed = That file could not be opened: { $why }

## Dictation and the side column of notes

azreview-shortcut-dictate = While a review session records: rest the pen on the code to dictate a note; resting again, moving away or drawing ends it
azreview-notes = Notes
azreview-notes-switch = Show or hide the notes
azreview-notes-hint-pen = Click "Start review" (top right) first, then rest the pen on code for { $seconds } s and speak. If dictation doesn't start, choose "Pen or mouse" under Settings > Dictation.
azreview-notes-hint-any = Press Start review (top right) first. Then rest the pen or the mouse on the code for { $seconds } s and speak: your words become a note here.
azreview-notes-off = Dictation is off. Turn it on under Settings > Dictation.
azreview-listening = Listening
azreview-finishing = Finishing
azreview-dictation-stop = Stop
azreview-note-place = Page { $page }, line { $line }
azreview-note-waiting = Waiting for words...
azreview-note-placeholder = Type or dictate a note
azreview-note-name = Note { $n }
azreview-note-delete = Delete note { $n }
azreview-conv-chip-name = Conversation { $n }: { $words }: { $state }
azreview-conv-empty = (no words yet)
azreview-conv-more = { $n } more: the bar below has them
azreview-conv-you = You
azreview-conv-agent = Agent
azreview-conv-working = The agent is working...
azreview-conv-suggestions =
    { $n ->
        [one] One suggestion waits
       *[other] { $n } suggestions wait
    }
azreview-conv-done = Done
azreview-conv-title = { $n }: { $where }
azreview-conv-close = Close the conversation
azreview-conv-reply-placeholder = Reply to the agent
azreview-conv-reply-name = Reply to the agent
azreview-conv-reopen = Open the conversation again
azreview-conv-resolve = Mark the conversation as done
azreview-conv-send = Send to the agent
azreview-conv-ask-again = Ask the agent again
azreview-conv-heard-as = Heard as: { $words }
azreview-sugg-insert =
    { $n ->
        [one] Insert one line after line { $line }
       *[other] Insert { $n } lines after line { $line }
    }
azreview-sugg-replace = Replace { $old } with the words below (line { $line })
azreview-sugg-remove = Remove { $old } (line { $line })
azreview-sugg-accept = Take this suggestion
azreview-sugg-reject = Refuse this suggestion
azreview-sugg-undo = Decide again
azreview-sugg-accept-all = Take all that wait
azreview-sugg-reject-all = Refuse all that wait
azreview-sugg-taken = Taken
azreview-sugg-refused = Refused
azreview-conv-understood = Understood as: { $words }
azreview-conv-earlier =
    { $n ->
        [one] One earlier turn is not shown
       *[other] { $n } earlier turns are not shown
    }
azreview-dictation-denied = Dictation needs speech recognition, which is not allowed for AzReview ({ $why }). Allow it in System Settings > Privacy & Security.
azreview-dictation-unavailable = Dictation is not available here: { $why }
azreview-dictation-failed = Dictation failed: { $why }
azreview-load-failed = The saved session could not be read: { $why }
azreview-category-dictation = Dictation
azreview-menu-whiteboard-help = Using the whiteboard...
azreview-whiteboard-material-accepted = Conversation { $n }: suggestions taken. { $said }
azreview-whiteboard-material-rejected = Conversation { $n }: suggestions refused. { $said }
azreview-whiteboard-material-answered = Conversation { $n }: answered in words. { $said }
azreview-whiteboard-material-closed = Conversation { $n }: closed. { $said }
azreview-category-whiteboard = Whiteboard
azreview-whiteboard-armed-when = A circle waits to be taken
azreview-armed-8 = 8 s
azreview-armed-15 = 15 s
azreview-armed-30 = 30 s
azreview-armed-60 = 60 s
azreview-dictation-when = Start by resting
azreview-dictation-off = Off
azreview-dictation-pen = Pen
azreview-dictation-any = Pen or mouse
azreview-dictation-rest = Rest time
azreview-dictation-quiet = Stop after quiet
azreview-dictation-note = Dictation stays off until you start a review session (top right or Mod+Shift+M). While recording, resting the pen on code starts a voice note; drawing, moving away, resting again, Escape, or a pause ends it. Transcribed text stays editable and saves with the session.
azreview-rest-0-8 = 0.8 s
azreview-rest-1-2 = 1.2 s
azreview-rest-2-0 = 2 s
azreview-rest-3-0 = 3 s
azreview-quiet-5 = 5 s
azreview-quiet-10 = 10 s
azreview-quiet-20 = 20 s
azreview-quiet-40 = 40 s

## Open a folder, undo, the pages

azreview-open-folder = Open folder...
azreview-choose-folder = Choose the folder to review
azreview-undo = Undo
azreview-redo = Redo
azreview-pages = Pages of the file
azreview-shortcut-open-folder = Open another folder to review
azreview-shortcut-undo = Undo the last stroke or erase (Mod+Shift+Z brings it again)
azreview-ink-surface = Drawing surface of page { $n }
azreview-recording-level = Recording level
azreview-no-folder = Choose a folder to review.
azreview-save-pointer-log = Save the pointer log
azreview-no-folder-hint = Open a folder to review its files.

## Agents (the backends that answer: claude -p, Gemini, the APIs; the failures in words)

azreview-agent-task-exploration = Exploration
azreview-agent-task-editing = Editing
azreview-agent-task-export = Export
azreview-agent-backend-claude-print = Claude Code (claude -p)
azreview-agent-backend-anthropic-api = Anthropic API
azreview-agent-backend-gemini-cli = Gemini CLI
azreview-agent-backend-gemini-api = Gemini API
azreview-agent-backend-mock = Mock (scripted)
azreview-agent-error-not-installed = { $program } is not installed (looked in { $where })
azreview-agent-error-not-logged-in = { $program } is not signed in: open a terminal, run { $program } and sign in, then try again
azreview-agent-error-key-missing = The key { $reference } is not set: put the key into that environment variable or keychain item (never into the settings)
azreview-agent-error-key-denied = The key { $reference } could not be read: { $why }
azreview-agent-error-timeout = Timeout after { $secs } s
azreview-agent-error-cancelled = Canceled
azreview-agent-error-busy = { $running } agents are working already (at most { $cap } at once): wait for one to finish
azreview-agent-error-spawn = { $program } could not be started: { $why }
azreview-agent-error-exit = { $program } stopped with exit code { $code }: { $detail }
azreview-agent-error-http = The service answered { $status } { $kind }: { $detail }
azreview-agent-error-rate-limited = The service is busy or over its limit: { $detail }
azreview-agent-error-network = The service could not be reached: { $why }
azreview-agent-no-reply = The agent did not return a valid review response.
azreview-agent-no-answer = No answer came from the agent in time.
azreview-agent-error-budget = The call would cost more than the limit of { $limit }: raise it in the settings
azreview-agent-error-max-turns = The agent used all { $turns } turns without an answer: raise the limit in the settings or ask a narrower question
azreview-agent-error-refused = The agent declined: { $detail }
azreview-agent-error-bad-output = The answer could not be read ({ $why }): { $excerpt }
azreview-agent-error-too-large = { $what } is too large ({ $size } of { $limit }): shorten it or raise the limit in the settings
azreview-agent-error-settings = The agent settings are not usable: { $why }
azreview-agent-error-unsupported = Not supported here: { $why }
azreview-agent-field-backend = Backend
azreview-agent-hint-backend = Who answers: Claude Code (claude -p, its own sign-in), the Anthropic API, the Gemini CLI, the Gemini API, or a scripted mock.
azreview-agent-field-model = Model
azreview-agent-hint-model = A model name (an alias like haiku, sonnet or opus follows the newest model of its family). Empty: the backend's own default.
azreview-agent-field-timeout = Timeout (seconds)
azreview-agent-hint-timeout = How long one call may take before it is stopped.
azreview-agent-field-max-tokens = Longest answer (tokens)
azreview-agent-hint-max-tokens = The most the service may write in one answer.
azreview-agent-field-budget = Cost limit per call (US cents, 0 = none)
azreview-agent-hint-budget = Claude Code stops a call that would cost more.
azreview-agent-field-max-turns = Most turns (0 = no limit)
azreview-agent-hint-max-turns = How many steps Claude Code may take (reading a file is a step).
azreview-agent-field-key = Key (env:NAME or keychain:ITEM)
azreview-agent-hint-key = Environment variable or keychain entry holding your key (raw keys are never stored in Settings). Leave empty to use the program's own sign-in.
azreview-agent-field-program = Program
azreview-agent-hint-program = The path of the program. Empty: look for it on the PATH and in the usual places.
azreview-agent-field-base-url = Address of the service
azreview-agent-hint-base-url = Empty: the usual address. Only for a proxy or a test server.
azreview-agent-field-args = Extra arguments
azreview-agent-hint-args = Extra command-line arguments. Arguments that would expand the agent's permissions are rejected.
azreview-agent-field-max-concurrent = Agents at work at once
azreview-agent-hint-max-concurrent = 1 to 8. More than two can use a lot of your quota.
azreview-agent-field-limit-scale = Size of the limits
azreview-agent-hint-limit-scale = 1 to 8 times the usual limits on what is sent and read. Raise it only for a big job.
azreview-agent-problem-unknown-backend = { $field }: "{ $word }" is not a backend: use claude-print, anthropic-api, gemini-cli, gemini-api or mock
azreview-agent-problem-not-a-number = { $field }: “{ $word }” is not a number
azreview-agent-problem-out-of-range = { $field }: { $value } is outside { $min } to { $max }, using { $used }
azreview-agent-problem-key-invalid = { $field }: write the key as env:NAME (an environment variable) or keychain:ITEM
azreview-agent-problem-key-secret = { $field }: this looks like a key itself: never put a key in the settings; keep it in an environment variable or the keychain and write its name here
azreview-agent-problem-arg-forbidden = { $field }: { $arg } is not allowed because it would widen agent permissions
azreview-agent-problem-model-required = { $field }: name a model
azreview-agent-problem-url-invalid = { $field }: { $text } is not a valid https:// URL (http:// works only for this computer)
azreview-agent-problem-unknown-field = { $field }: no such setting ({ $word })

## The layout: the file tree, the right bar, the bottom bar

azreview-right-bar = Show or hide the whiteboard
azreview-agents-none = No agents are working.
azreview-resize-tree = Change the width of the file tree
azreview-resize-panel = Change the width of the whiteboard
azreview-menu-view = View
azreview-speech-chain = Speech recognizers, in fallback order
azreview-speech-making = The speech session is being made.
azreview-speech-failed = Could not start speech session ({ $why }): dictation uses the recognizer's own vocabulary without page terms.
azreview-page-skip = Skip to page { $n }
azreview-reviewed-line = { $reviewed } of { $total } lines reviewed ({ $percent }%), { $seen } seen
azreview-reviewed-counting = Still counting the workspace...
azreview-shortcut-not-reviewed = Toggle reviewed state on the selected file (also in tree context menu)
azreview-shortcut-continue = Continue reviewing: back to where the jump to a conversation began
azreview-back-label = Back to { $place }
azreview-not-shown = { $file } is not shown: { $why }
azreview-not-shown-binary = not a plain text file.
azreview-not-shown-large = file size ({ $size }) exceeds the { $limit } page-strip limit.
azreview-not-shown-unreadable = it could not be read ({ $why }).
azreview-tree-loading = Reading the folder...
azreview-dictation-opening = Opening the microphone
azreview-mic-line = Microphone: { $state }
azreview-mic-cold = closed
azreview-mic-warm = closed, recognizer loaded
azreview-mic-armed = open and waiting (the system's microphone indicator is on)
azreview-mic-listening = open, listening
azreview-standby-when = Microphone ready ahead
azreview-standby-off = Off
azreview-standby-near = When the pen is near
azreview-standby-always = Always
azreview-standby-idle = Close after the pen was away
azreview-idle-15 = 15 s
azreview-idle-30 = 30 s
azreview-idle-120 = 2 min
azreview-idle-600 = 10 min
azreview-standby-note = Only while a review session records: opening the microphone takes a third of a second. Kept ready, a dictation starts the moment the pen has rested and keeps the words spoken just before. "When the pen is near" opens the microphone as the pen comes near a page and closes it when the pen has been away for the time above, or the window goes to the back. The system's microphone indicator is on while the microphone is open; with "Always" it stays on as long as AzReview runs.
azreview-chip-working = an agent is working
azreview-chip-suggested = a suggestion waits
azreview-chip-done = done
azreview-chip-failed = the agent could not answer
azreview-chip-draft = not asked yet
azreview-chip-more-done = { $n } more finished: show them
azreview-chip-fewer-done = Fold the finished ones
azreview-shortcut-files = Show or hide the files
azreview-shortcut-whiteboard = Show or hide the whiteboard
azreview-agent-field-effort = Effort
azreview-agent-hint-effort = How hard the model thinks: low is fast and cheap, max is thorough. Empty: the model's own default. A model that does not know effort refuses it: clear the row then.
azreview-agent-problem-not-a-choice = { $field }: “{ $word }” must be one of: { $choices }

## The symbol index: what the reviewer says tied to the code (symbols*.rs)
azreview-symbols-status-walking = Looking for code files: { $found } found, { $done } read
azreview-symbols-status-indexing = Indexing code: { $done } of { $found } files
azreview-symbols-status-ready = { $found } code files indexed
azreview-symbols-note-file-capped = { $file } has more definitions than the index keeps ({ $cap }): the first ones are indexed.
azreview-symbols-note-index-full = Index reached its maximum capacity ({ $cap } definitions); remaining files were skipped.
azreview-symbols-note-memory-full = The index reached the memory it may use ({ $mb } MB): the rest of the workspace is not indexed.
azreview-symbols-note-too-many-files = The workspace has more files than the index keeps ({ $cap }): the rest is not indexed.
azreview-symbols-skip-unknown-type = not a kind of file the index reads
azreview-symbols-skip-too-large = larger than the index reads
azreview-symbols-skip-binary = not text
azreview-symbols-skip-generated = generated by a tool
azreview-symbols-skip-minified = lines no one wrote by hand
azreview-symbols-skip-unreadable = could not be read

# the phone companion (off until the user turns it on)
azreview-category-phone = Phone companion
azreview-companion-when = Phones may connect
azreview-companion-off = Off
azreview-companion-on = On
azreview-companion-status-off = Off. Not listening on the network.
azreview-companion-status-starting = Starting...
azreview-companion-status-on = On. { $paired } of { $max } phones are paired, { $here } connected.
azreview-companion-status-failed = The companion could not start: { $why }
azreview-companion-note = The phone as a touchpad over local Wi-Fi: pan, zoom, browse files, four quick actions.
azreview-companion-first-run = Have a phone? Connect the companion app
azreview-companion-pair = Pair a phone
azreview-companion-phones = Phones
azreview-companion-no-phones = No phone is paired yet.
azreview-companion-no-address = Waiting for this computer's network address...
azreview-companion-full = Four phones are paired. Forget one to pair another.
azreview-companion-here = connected
azreview-companion-away = not connected
azreview-companion-forget = Forget this phone
azreview-companion-forget-name = Forget { $name }
azreview-companion-offer-title = Pairing code
azreview-companion-offer-help = Copy the code here and paste it on the phone ("Paste pairing code"), or scan the picture with a phone whose app can. Then compare the six digits that both screens show. The code works once, for five minutes.
azreview-companion-offer-text-name = The pairing code, as text
azreview-companion-copy = Copy pairing code
azreview-companion-copied = Copied. It leaves the clipboard after a minute.
azreview-companion-close = Close
azreview-companion-asks = A phone asks to be paired: { $name }
azreview-companion-code-name = { $name } asks to be paired. The code is { $code }.
azreview-companion-same = Is it the same on the phone?
azreview-companion-accept = Pair
azreview-companion-decline = Decline
azreview-companion-pref-reverse = Reverse the pan direction of the phone
azreview-companion-pref-snap = Snap to the top of a page after a drag
azreview-companion-pref-buzz-done = Buzz when an agent is done
azreview-companion-pref-buzz-suggestion = Buzz when an agent has a suggestion
azreview-companion-pref-buzz-failed = Buzz when an agent could not answer
azreview-companion-buttons-title = Quick buttons
azreview-companion-buttons-note = A tap on the phone sends the text to an agent, with the context at the pen: the marked region, else the line, else the page.
azreview-companion-button-label-name = Label of button { $n }
azreview-companion-button-text-name = Instruction of button { $n }

# the review session: nothing listens until it is started
azreview-review-start = Start review
azreview-review-start-name = Start review session — microphone stays off until started ({ $keys })
azreview-review-recording = Recording { $time }
azreview-review-recording-name = Review session recording, { $time }. Click to pause ({ $keys })
azreview-review-paused = Paused { $time }
azreview-review-paused-name = Review session paused, { $time }. Click to resume ({ $keys })
azreview-review-stop = Stop
azreview-review-stop-name = Stop the review session and close the microphone ({ $keys })
azreview-shortcut-review-toggle = Start or stop the review session (microphone stays off until started)
azreview-shortcut-review-pause = Pause or resume the review session

# Settings > Agents
azreview-category-agents = Agents
azreview-agent-all = All agents
azreview-agent-more = More settings
azreview-agent-less = Fewer settings
azreview-agent-model-default = default
azreview-agent-effort-default = default
azreview-agent-test = Test
azreview-agent-test-name = Test: { $task }
azreview-agent-test-asked = Asking...
azreview-agent-test-ok = { $who } answered in { $seconds } s: { $words }
azreview-whiteboard-sheet-words = Keep what was said in the recording (it goes out with the board)

# Settings > Review together, the bars and the strip of a review with others
azreview-category-session = Review together
azreview-peers-when = Others may find and join
azreview-peers-name = This computer's name
azreview-peers-note = Everybody on the local network can see this computer's name and your git name. Both sides confirm a join.
azreview-peers-status-starting = Waiting for a folder and the network...
azreview-peers-status-alone = On. Nobody has joined.
azreview-peers-status-on = { $count ->
    [one] 1 other computer
   *[other] { $count } other computers
}
azreview-peers-status-failed = Could not start: { $why }
azreview-peers-mine = my computer
azreview-peers-person = another person
azreview-peers-forget = Forget
azreview-peers-somebody = A computer
azreview-peers-nearby = { $who } is also reviewing this project.
azreview-peers-join = Join
azreview-peers-not-now = Not now
azreview-peers-asks = { $who } wants to review with you.
azreview-peers-let-in = Accept
azreview-peers-decline = Decline
azreview-peers-same-code = Does { $who } show this code too?
azreview-peers-same-mine = Yes, my computer
azreview-peers-same-person = Yes, another person
azreview-peers-waiting = Waiting for { $who }
azreview-peers-cancel = Cancel
azreview-peers-claims = { $who } wants to control this screen.
azreview-peers-allow = Allow
azreview-peers-driven = { $who } controls this screen
azreview-peers-take-back = Take it back
azreview-peers-place = { $file }, page { $page }
azreview-peers-no-place = no file
azreview-peers-go = Go there
azreview-peers-follow = Follow
azreview-peers-unfollow = Stop following
azreview-peers-show = Show this page there
azreview-peers-drive = Control
azreview-peers-you-drive = You control { $who }
azreview-peers-release = Let go
azreview-peers-leave = Leave
azreview-peers-joined = { $who } joined
azreview-peers-left = { $who } left
azreview-peers-lost = The connection to { $who } was lost
azreview-peers-lead-ended = { $who } has the screen back
azreview-peers-no-file = { $file } is not in this folder
azreview-peers-declined = { $who } declined
azreview-peers-no-answer = { $who } did not answer
azreview-peers-busy = { $who } is busy
azreview-peers-other-project = { $who } reviews another project
azreview-peers-version = { $who } has another version of AzReview
azreview-peers-tampered = The code of { $who } is wrong. Somebody may be in between.

# The marks of an earlier version
azreview-earlier-marks = { $count ->
    [one] 1 mark
   *[other] { $count } marks
}
azreview-earlier-boards = { $count ->
    [one] 1 whiteboard
   *[other] { $count } whiteboards
}
azreview-earlier-read = { $count ->
    [one] read pages of 1 file
   *[other] read pages of { $count } files
}
azreview-earlier-both = { $one } and { $two }
azreview-earlier-ask = From an earlier version: { $what }. Were they made in “{ $folder }”?
azreview-earlier-ask-files = From an earlier version: { $what } ({ $files }). Were they made in “{ $folder }”?
azreview-earlier-yes = Yes
azreview-earlier-no = No
azreview-earlier-here = { $count ->
    [one] Your { $what } from the earlier version is here.
   *[other] Your { $what } from the earlier version are here.
}
azreview-earlier-here-read = Your { $what } from the earlier version are here.
azreview-earlier-failed = { $count ->
    [one] 1 file could not be taken over.
   *[other] { $count } files could not be taken over.
}

# azul-appkit's own words: the settings page every Azlin app shares, the About box.
# One message per key the source names (`kit-...`); resources/de.ftl has the same keys.

## Buttons
kit-button-ok = OK
kit-button-cancel = Cancel
kit-close-question = Save changes to "{ $document }"?
kit-close-text = Your changes will be lost if you don't save them.
kit-close-save = Save
kit-close-discard = Don't Save

## The open documents of a document app (the sidebar's rows: the save dot and the collaboration icon)
kit-doc-saved = Saved
kit-doc-saving = Saving
kit-doc-unsaved = Unsaved changes
kit-doc-failed = Not saved
kit-doc-saved-detail = The document is saved on this device.
kit-doc-saving-detail = The document is being written to this device.
kit-doc-unsaved-detail = The changes are written when you save, switch to another document or leave the app.
kit-doc-failed-detail = The document could not be saved. It stays open with its changes.
kit-doc-collab-on = Collaboration is on for this document
kit-doc-collab-off = Switch collaboration on for this document
kit-doc-collab-note = This version cannot edit a document together yet.
kit-doc-new = New or open
kit-doc-section = Open documents
kit-doc-too-many = At most { $count } documents can be open. Close one first.
kit-own-version = from { $device }, { $time }
kit-file-open = Open File…
kit-file-changed = Not saved yet
kit-exported = Exported to { $path }
kit-open-too-big = This file is { $size } MiB. The largest this app opens is { $cap } MiB.
kit-copy-saved = Saved a copy as { $name }.
kit-copy-failed = The copy could not be saved: { $why }
kit-copy-no-answer = the system did not answer
kit-received-no-mark = Saved as { $name }. This disk cannot mark received files, so your computer will not ask before it runs this one.
kit-dialog-failed = The dialog did not come up: { $why }
kit-place-without-path = This place has no path on this computer.
kit-clip-refused = Not copied: the clipboard did not take it. Try again.
kit-clip-cannot = Not copied: the clipboard cannot hold this.
kit-clip-unmarked = Copied, but the clipboard history of this device may keep it.
kit-clip-not-known = This device does not say whether it was copied. Paste it to check.
kit-share-failed = The file is in { $path }, but it could not be shared: { $why }
kit-open-failed = { $name } could not be opened: { $why }

## The flow editor's quick access (the formatting buttons of the collapsed rail of a writing app)
kit-flow-undo = Undo
kit-flow-redo = Redo
kit-flow-bold = Bold
kit-flow-italic = Italic
kit-flow-underline = Underline
kit-flow-strike = Strikethrough
kit-flow-code = Code
kit-flow-size-down = Smaller text
kit-flow-size-up = Larger text
kit-flow-bullets = Bulleted list
kit-flow-numbers = Numbered list
kit-flow-checklist = Checklist
kit-flow-heading = Heading
kit-flow-quote = Quote
kit-flow-outdent = Decrease indent
kit-flow-indent = Increase indent
kit-flow-font-color = Text color
kit-flow-highlight = Highlight
kit-flow-paste = Paste
kit-flow-cut = Cut
kit-flow-copy = Copy
kit-flow-heading-1 = Heading 1
kit-flow-heading-2 = Heading 2
kit-flow-heading-3 = Heading 3
kit-flow-align-left = Align left
kit-flow-align-center = Center
kit-flow-align-right = Align right
kit-flow-align-justify = Justify
kit-flow-code-block = Code block
kit-flow-rule = Line
kit-flow-more = More formatting
kit-flow-formatting = Formatting
kit-flow-nothing-to-undo = Nothing to undo
kit-flow-nothing-to-redo = Nothing to redo
kit-flow-group-clipboard = Clipboard
kit-flow-group-font = Font
kit-flow-group-paragraph = Paragraph
kit-flow-group-styles = Styles
kit-flow-group-editing = Editing

## The categories of the settings page and the line over each
kit-category-general = General
kit-category-data = Data
kit-category-shortcuts = Shortcuts
kit-category-about = About

## General: the appearance and the language
kit-section-appearance = Language and appearance
kit-general-theme = Design
kit-general-stone = Color
kit-general-mode = Appearance
kit-general-language = Language
kit-section-start = Start
kit-general-at-login = Start with the computer
kit-general-text-size = Text size
kit-text-size-system = System
kit-text-size-100 = 100%
kit-text-size-115 = 115%
kit-text-size-130 = 130%
kit-text-size-150 = 150%
kit-general-switch-overrides = A --theme, --mode or --language switch overrides these settings until the app restarts.
kit-general-az-theme = AZ_THEME={ $value } overrides the theme of every app it runs.
kit-mode-system = System
kit-mode-light = Light
kit-mode-dark = Dark
kit-language-system = System
kit-language-english = English
kit-language-german = Deutsch
kit-theme-flat = Flat
kit-theme-flora = Flora
kit-theme-flora-green = Flora, green
kit-theme-flora-red = Flora, red
kit-theme-flora-purple = Flora, purple
kit-theme-flora-gold = Flora, gold
kit-theme-flora-rose = Flora, rose
kit-stone-blue = Blue
kit-stone-green = Green
kit-stone-red = Red
kit-stone-purple = Purple
kit-stone-gold = Gold
kit-stone-rose = Rose

## What an app does while it is not on the screen of a phone (background.rs): the setting, and the notification Android shows
kit-background = In the background
kit-background-off = Off
kit-background-checks = Every 15 minutes
kit-background-always = Always
kit-background-until = Until { $app } is closed.
kit-background-connected = Connected
kit-background-stop = Stop
kit-background-ended = The phone closed { $app }. Open it to get notifications again.

## Data
kit-section-data = Data
kit-data-folder = Data folder
kit-data-note = Plain files in this folder, one folder per app.

## The settings file
kit-settings-read-partly = The settings file could not be read fully ({ $problem }).
kit-settings-kept-beside = The settings file was damaged and is kept as { $name }.
kit-settings-unreadable = The settings file could not be read: { $detail }
kit-config-broken = The shared settings file cannot be read ({ $problem }). Until it is repaired, the app makes no connections. The file was not changed.
kit-settings-not-saved = The settings could not be saved: { $detail }

## About
kit-about-title = About { $app }
kit-about-open = About { $app }…
kit-about-version = Version
kit-about-license = License
kit-about-data-folder = Data folder
kit-about-built-with = Built with
kit-about-icons = Icons
kit-about-fonts = Fonts
kit-about-data = Data
kit-about-look = Look changed by

## Shortcuts: the kit's own, and the names of the keys
kit-shortcut-group-window = Window
kit-shortcut-settings = Open settings
kit-shortcut-shortcuts = Show keyboard shortcuts
kit-shortcut-cancel-settings = Cancel settings (close, undo changes)
kit-shortcut-group-text = Text
kit-shortcut-undo = Undo / redo
kit-shortcut-bold = Bold / italic / underline
kit-shortcut-headings = Normal text / heading 1 - 3
kit-shortcut-lists = Numbered / bulleted / check list
kit-shortcut-tick = Tick checklist item
kit-shortcut-indent = Indent / outdent list item
kit-key-ctrl = Ctrl
kit-key-cmd = Cmd
kit-key-shift = Shift
kit-key-alt = Alt
kit-key-option = Option
kit-key-escape = Escape
kit-key-enter = Enter
kit-key-space = Space
kit-key-tab = Tab
kit-key-delete = Delete
kit-key-backspace = Backspace
kit-key-insert = Insert
kit-key-home = Home
kit-key-end = End
kit-key-pageup = Page Up
kit-key-pagedown = Page Down
kit-key-up = Up
kit-key-down = Down
kit-key-left = Left
kit-key-right = Right
kit-key-arrows = Arrows

## Numbers

# The separator of a big number's groups of three digits.
kit-number-group-separator = ,
# The mark between a number's whole part and its decimals.
kit-number-decimal-separator = .
# An amount of money: the currency's code (EUR) and the amount with its decimals.
kit-money = { $currency } { $amount }

## Dates: a list's date groups, the weekdays (long and short) and the months (azul-pim
## names them by these ids)

kit-date-today = Today
kit-date-yesterday = Yesterday
kit-date-tomorrow = Tomorrow
kit-date-last-week = Last Week
kit-date-two-weeks-ago = Two Weeks Ago
kit-date-three-weeks-ago = Three Weeks Ago
kit-date-last-month = Last Month
kit-date-older = Older
kit-weekday-monday = Monday
kit-weekday-tuesday = Tuesday
kit-weekday-wednesday = Wednesday
kit-weekday-thursday = Thursday
kit-weekday-friday = Friday
kit-weekday-saturday = Saturday
kit-weekday-sunday = Sunday
kit-weekday-short-mon = Mon
kit-weekday-short-tue = Tue
kit-weekday-short-wed = Wed
kit-weekday-short-thu = Thu
kit-weekday-short-fri = Fri
kit-weekday-short-sat = Sat
kit-weekday-short-sun = Sun
kit-month-january = January
kit-month-february = February
kit-month-march = March
kit-month-april = April
kit-month-may = May
kit-month-june = June
kit-month-july = July
kit-month-august = August
kit-month-september = September
kit-month-october = October
kit-month-november = November
kit-month-december = December
kit-month-short-jan = Jan
kit-month-short-feb = Feb
kit-month-short-mar = Mar
kit-month-short-apr = Apr
kit-month-short-may = May
kit-month-short-jun = Jun
kit-month-short-jul = Jul
kit-month-short-aug = Aug
kit-month-short-sep = Sep
kit-month-short-oct = Oct
kit-month-short-nov = Nov
kit-month-short-dec = Dec
# The date styles of l10n::date_text: the names are the words above, the numbers as they are.
kit-date-style-day-long = { $weekday }, { $day } { $month } { $year }
kit-date-style-month-year = { $month } { $year }
kit-date-style-date = { $day } { $month } { $year }
kit-date-style-day-month = { $day } { $month }
kit-date-style-weekday-day-month = { $weekday } { $day } { $month }
kit-date-style-weekday = { $weekday }
kit-date-style-short-weekday-day = { $wd } { $day }
kit-date-style-short-date = { $wd } { $day } { $mon }
kit-date-style-day-short-month = { $day } { $mon }
kit-date-style-day-only = { $day }
# A list: l10n::and_list.
kit-list-and = { $first } and { $last }
# What a repeat rule does (azul-pim's Rule::description, l10n::t_said): "Every 2 weeks on Monday
# and Friday, 10 times".
kit-rule-every-weekday = Every weekday
kit-rule-daily = { $n ->
    [one] Daily
   *[other] Every { $n } days
 }
kit-rule-weekly = { $n ->
    [one] Weekly
   *[other] Every { $n } weeks
 }
kit-rule-monthly = { $n ->
    [one] Monthly
   *[other] Every { $n } months
 }
kit-rule-yearly = { $n ->
    [one] Yearly
   *[other] Every { $n } years
 }
kit-rule-on = { $every } on { $on }
kit-rule-nth-weekday = the { $nth } { $day }
kit-rule-ordinal = { $n ->
    [1] first
    [2] second
    [3] third
    [4] fourth
    [5] fifth
   *[other] { $n }th
 }
kit-rule-ordinal-last = { $n ->
    [1] last
    [2] second to last
   *[other] { $n }th to last
 }
kit-rule-month-day = day { $day }
kit-rule-last-day = the last day
kit-rule-day-from-end = the { $nth } day from the end
kit-rule-days-of-month = { $days } of { $month }
kit-rule-day-of-months = { $day } { $months }
kit-rule-times = { $count ->
    [one] { $rule }, once
   *[other] { $rule }, { $count } times
 }
kit-rule-until = { $rule }, until { $date }
kit-date-style-short-date-year = { $wd } { $day } { $mon } { $year }
kit-date-style-weekday-date = { $weekday } { $day } { $month } { $year }
kit-date-style-day-short-month-year = { $day } { $mon } { $year }
kit-date-style-weekday-day = { $weekday } { $day }
# A task's words (azul-pim's task and repeat, AzTasks).
kit-task-priority-none = None
kit-task-priority-low = Low
kit-task-priority-medium = Medium
kit-task-priority-high = High
kit-task-color-blue = Blue
kit-task-color-green = Green
kit-task-color-red = Red
kit-task-color-orange = Orange
kit-task-color-purple = Purple
kit-task-color-teal = Teal
kit-task-color-gray = Gray
kit-task-color-pink = Pink
kit-task-sort-manual = Manual
kit-task-sort-due = Due date
kit-task-sort-priority = Priority
kit-task-sort-title = Title
kit-task-sort-created = Created
kit-repeat-weekdays = Weekdays
kit-repeat-month-day = the { $day }{ $day ->
    [1] st
    [2] nd
    [3] rd
    [21] st
    [22] nd
    [23] rd
    [31] st
   *[other] th
 }
kit-repeat-after-completion = { $rule } after completion

## Links and files that did not open (files::open_link, files::open_file)
kit-link-refused = “{ $address }” was not opened: only web, mail and phone links are.
kit-link-no-program = This computer has no program that opens “{ $address }”.
kit-file-not-opened = “{ $path }” could not be opened.

## The update banner (update::app)
kit-update-banner = A new version of { $app } is available ({ $version }). Update now?
kit-update-banner-fix = { $app } { $version } closes a security hole. Update now?
kit-update-banner-fix-elsewhere = { $app } { $version } closes a security hole. It is available through your package manager.
kit-update-now = Update now
kit-update-later = Later
kit-update-skip = Skip this version
kit-update-failed = The update could not be started: { $reason }
kit-update-no-manager = Azlin Workspace was not found. Close the app and open Azlin Workspace to finish the update.
kit-update-banner-elsewhere = { $app } { $version } is available through your package manager.

## Why an update is refused (update::engine)
kit-update-refused-no-key = This version cannot check updates. Download the app again from azlin.io.
kit-update-refused-unreadable = The answer of the update server could not be read.
kit-update-refused-newer = These updates need a newer Azlin Workspace from azlin.io.
kit-update-refused-unsigned = The updates are not signed by Azlin. Nothing was installed.
kit-update-refused-retired-key = The updates are signed with a key that Azlin has replaced. Nothing was installed.
kit-update-refused-ran-out = The list of updates has expired. Check the date of this computer, or try again later.
kit-update-refused-clock = The date of this computer is wrong. Set it, then check for updates again.
kit-update-refused-older = The update server offers an older version than this computer already had. Nothing was installed.
kit-update-refused-wrong-channel = The update server sent the list of another channel.
kit-update-refused-no-build = There is no version for this system yet.
kit-update-refused-damaged = The download is damaged. Try it again.
kit-update-refused-bad-package = The package cannot be unpacked. Nothing was installed.
kit-update-refused-offline = The update server cannot be reached.
kit-update-refused-record = The record of earlier updates cannot be read.
kit-update-refused-busy = Another update of this app is running.
kit-update-refused-in-use = The app is still open. Close it and try again.
kit-update-refused-not-writable = The install folder cannot be written to. Choose another folder.
kit-update-refused-disk-full = The disk of this computer is full.
kit-update-refused-changed = The previous version was changed on this computer and is not restored.
kit-update-refused-no-previous = There is no previous version to go back to.

## Office files (office.rs: what the apps say when a Word, Excel or PowerPoint file comes in)
kit-office-refuse-empty = The file is empty.
kit-office-refuse-ole = This is not a Word, Excel or PowerPoint document.
kit-office-refuse-encrypted = This file is protected with a password. Remove the password in Office, then open the file.
kit-office-refuse-password = That password does not open the file.
kit-office-refuse-unsupported = This file is { $what }. This app does not open that kind yet.
kit-office-refuse-not-zip = This is not an Office file.
kit-office-refuse-unreadable = The file is damaged and could not be read: { $why }
kit-office-refuse-file-large = The file is { $size } MiB. The most this app opens is { $max } MiB.
kit-office-refuse-entries = This file contains { $count } parts, but the maximum supported is { $max }.
kit-office-refuse-part-large = One part of the file ({ $part }) is larger than the { $max } MiB this app opens.
kit-office-refuse-total-large = Unpacked, the file is larger than the { $max } MiB this app opens.
kit-office-refuse-bomb = A part of the file ({ $part }) becomes far too large when unpacked. The file was not opened.
kit-office-refuse-wrong-kind = This is a { $found } file, not the kind this app opens.
kit-office-refuse-sheet-missing = A sheet in this workbook references a missing part; the file is damaged.
kit-office-refuse-cells = The workbook has { $count } cells. The most this app opens is { $max }.
kit-office-refuse-formulas = The workbook has { $count } formulas. The most this app opens is { $max }.
kit-office-refuse-sheet-size = This old workbook states a sheet of { $rows } rows and { $columns } columns, more than the { $max } cells this app opens. The file seems damaged and was not opened.
kit-office-refuse-work = Calculating this workbook would take too long: its formulas read about { $reads } million cells. The limit is { $max } million.
kit-office-lost-intro = Not kept from this file: { $list }.
kit-office-kept-intro = Not shown here: { $list }. They stay in the file as long as you change only the contents of cells.
kit-office-legacy-note = This file has an old format and was converted. Text, tables, values and formulas are kept, the formatting only in part. Other documents inside the file are not kept.
kit-office-recovered-note = The end of this file is missing. The readable part was opened, the file itself was not changed.
kit-office-password-title = Password
kit-office-password-ask = { $name } is protected with a password. Enter the password to open it.
kit-office-password-field = Password
kit-office-password-too-long = A password can have at most { $max } characters. The rest was cut off.
kit-office-password-busy = { $name } is protected with a password too. Answer the question about the other file first, then open this one again.
kit-passkey-confirm = Confirm with passkey
kit-passkey-try-again = Try again
kit-passkey-without = Without passkey
kit-passkey-without-when = Without a passkey this counts from { $when }.
kit-passkey-show-again = Show again
kit-passkey-waits = Waiting for your passkey
kit-passkey-said-no = Not confirmed. If your passkey is on another device, use that device.
kit-passkey-timed-out = Nobody confirmed in time.
kit-passkey-none-here = None of your passkeys is on this device. Use the device that has it.
kit-passkey-has-one = This device already has one of your passkeys.
kit-passkey-cannot-ask = This device cannot ask for a passkey. Use another device.
kit-passkey-not-let-through = The system does not let this app use your passkeys. Trying again does not help.
kit-passkey-failed = The system could not ask for a passkey.
kit-passkey-another = That passkey is not in your account. Choose another one.
kit-passkey-changed = Something has changed in the meantime.
kit-passkey-too-old = You signed this more than a day ago.
kit-passkey-came-back = The storage was restored since then.
kit-passkey-too-late = That took too long.
kit-office-cut = The file is too long. The first { $max } paragraphs were opened, { $count } were left out.
kit-office-lost-notes = { $count ->
    [one] 1 footnote or endnote
   *[other] { $count } footnotes and endnotes
 }
kit-office-lost-comments = { $count ->
    [one] 1 comment
   *[other] { $count } comments
 }
kit-office-lost-tracked-changes = { $count ->
    [one] 1 tracked change (the final text is shown)
   *[other] { $count } tracked changes (the final text is shown)
 }
kit-office-lost-headers-footers = { $count ->
    [one] 1 header or footer
   *[other] { $count } headers and footers
 }
kit-office-lost-text-boxes = { $count ->
    [one] 1 text box
   *[other] { $count } text boxes
 }
kit-office-lost-charts = { $count ->
    [one] 1 chart
   *[other] { $count } charts
 }
kit-office-lost-diagrams = { $count ->
    [one] 1 diagram
   *[other] { $count } diagrams
 }
kit-office-lost-equations = { $count ->
    [one] 1 equation
   *[other] { $count } equations
 }
kit-office-lost-embedded-objects = { $count ->
    [one] 1 embedded object
   *[other] { $count } embedded objects
 }
kit-office-lost-macros = macros (never run)
kit-office-lost-fields = { $count ->
    [one] 1 field (its shown text is kept)
   *[other] { $count } fields (their shown text is kept)
 }
kit-office-lost-content-controls = { $count ->
    [one] 1 form control (its text is kept)
   *[other] { $count } form controls (their text is kept)
 }
kit-office-lost-pictures = { $count ->
    [one] 1 picture
   *[other] { $count } pictures
 }
kit-office-lost-pivot-tables = { $count ->
    [one] 1 pivot table
   *[other] { $count } pivot tables
 }
kit-office-lost-cell-notes = { $count ->
    [one] 1 cell note
   *[other] { $count } cell notes
 }
kit-office-lost-drawings = { $count ->
    [one] 1 picture or drawing on the sheet
   *[other] { $count } pictures and drawings on the sheets
 }
kit-office-lost-slicers = { $count ->
    [one] 1 slicer
   *[other] { $count } slicers
 }
kit-office-lost-external-links = { $count ->
    [one] 1 link to another workbook
   *[other] { $count } links to other workbooks
 }
kit-office-lost-tables = { $count ->
    [one] 1 table
   *[other] { $count } tables
 }
kit-office-lost-data-validation = { $count ->
    [one] 1 data validation rule
   *[other] { $count } data validation rules
 }
kit-office-lost-filters = { $count ->
    [one] 1 filter
   *[other] { $count } filters
 }
kit-office-lost-animations = { $count ->
    [one] animations on 1 slide
   *[other] animations on { $count } slides
 }
kit-office-lost-transitions = { $count ->
    [one] a transition on 1 slide
   *[other] transitions on { $count } slides
 }
kit-office-lost-media = { $count ->
    [one] 1 sound or video
   *[other] { $count } sounds and videos
 }
kit-office-lost-masters = { $count ->
    [one] the slide master (its look is applied)
   *[other] { $count } slide masters (their look is applied)
 }
kit-office-lost-unseen-words = { $count ->
    [one] 1 word that was not shown
   *[other] { $count } words that were not shown
 }


## A file that arrives (azul_appkit::arrive): why it was refused
kit-bar-field = Search or command
kit-bar-placeholder = { $scope }, or type / for commands
kit-settings-search = Search settings
kit-bar-commands = Commands
kit-bar-no-command = No command /{ $name }
kit-bar-no-matches = No matches
kit-bar-previous = Previous match
kit-bar-next = Next match
kit-bar-announce-commands = { $count ->
    [one] 1 command
   *[other] { $count } commands
 }
kit-bar-results = Results
kit-bar-searching = Searching...
kit-bar-show-all = { $count ->
    [one] Show the result in the list
   *[other] Show all { $count } results in the list
 }
kit-bar-announce-results = { $count ->
    [one] 1 result
   *[other] { $count } results
 }
kit-help = Help
kit-commands-more = More
kit-commands-more-of = More: { $name }
kit-this-mac = This Mac
kit-this-pc = This PC
kit-this-device = This device
kit-this-computer = This computer
kit-bar-help-title = List commands
kit-bar-shortcuts-title = Show keyboard shortcuts
kit-arrive-too-large = { $name } is too large ({ $size } MiB; the limit is { $limit } MiB)
kit-arrive-not-text = { $name } is not a text file
kit-arrive-missing = { $name } does not exist any more
kit-arrive-not-a-file = { $name } is a folder, not a file
kit-arrive-unreadable = { $name } could not be read: { $why }
kit-edit-line-edit = Edit
kit-edit-line-edit-named = Edit { $name }
kit-job-opening = Opening { $name }
kit-job-calculating = Calculating { $name }
kit-job-saving = Saving { $name }
kit-job-exporting = Exporting { $name }
kit-job-importing = Importing { $name }
kit-job-cancel = Cancel
kit-job-cancelled = Canceled.
kit-job-out-of-time = It took too long and was stopped.
kit-job-panicked = The file could not be processed: { $why }
kit-job-more = { $count } more
kit-job-word-reading = Reading
kit-job-word-unpacking = Unpacking
kit-job-word-checking = Checking
kit-job-word-parsing = Parsing
kit-job-word-calculating = Calculating
kit-job-word-writing = Writing
kit-job-word-packing = Packing

# The On-device AI page and the words of the notes it writes (azul-localai: page.rs, sorter.rs, summary.rs).
ai-page-title = On-device AI
ai-page-intro = These models run on this device. They sort mail and write meeting notes.
ai-page-intro-notes = These models run on this device. They write meeting notes.
ai-model-unused = No longer used. It can be deleted.
ai-page-nothing-leaves = With these models, your mail and your meetings stay on this device.
ai-page-uses-disk = Models use { $size } on this device.
ai-page-time-phones = Times below are for a desktop computer. On phones, processing takes longer and large models may not fit in memory.
ai-time-short = Time: 5 to 15 minutes for a meeting of an hour on a computer with 4 cores. It runs in the background after the meeting.
ai-time-minutes = Time: 10 to 30 minutes for a meeting of an hour on a computer with 4 cores. It runs in the background after the meeting.
ai-time-long = Better, but slower. Time: 20 to 50 minutes for a meeting of an hour on a computer with 4 cores. It runs in the background after the meeting. It needs much memory.
ai-setting-idle = Free the memory after this many minutes without use
ai-setting-charging = Run long jobs only while charging
ai-role-classifier = Sorts mail
ai-role-generator = Writes meeting notes
ai-state-not-installed = Not installed
ai-state-downloading = Downloading
ai-state-paused = Paused
ai-state-partial = Partly downloaded
ai-state-installed = Installed
ai-state-damaged = A file is damaged
ai-button-download = Download
ai-button-pause = Pause
ai-button-resume = Resume
ai-button-cancel = Cancel
ai-button-check = Check files
ai-button-delete = Delete
ai-download-ask = Download { $name } ({ $size })?
ai-unit-b = B
ai-unit-kb = KB
ai-unit-mb = MB
ai-unit-gb = GB
ai-error-no-consent = This download was not requested.
ai-error-not-installed = The model is not installed.
ai-error-no-space = Not enough free disk space for this model.
ai-error-cancelled = Stopped. The part already downloaded is kept.
ai-error-fetch = The download failed. Try again later.
ai-error-mismatch = A file of the model is damaged. Delete the model and download it again.
ai-error-catalog = This version of the app lists this model incorrectly. Report this issue.
ai-error-disk = The model could not be saved on the disk.
ai-limit-idle = Set to { $used } minutes instead of { $asked }.
ai-limit-ram = May be slow or stop on this device. Free memory now: { $used } MB.
ai-ram-needs = Needs about { $size } of free memory.
ai-limit-mail = A long mail was read up to its first { $used } characters. It has { $asked }.
ai-limit-questions = Only the first { $used } of { $asked } questions were asked.
ai-limit-question-long = A rule is too long for the model ({ $asked } tokens; maximum is { $used }).
ai-limit-text-tokens = The model read the first { $used } of { $asked } tokens of the mail.
ai-limit-rules = Only the first { $used } of { $asked } rules are used.
ai-limit-rule-text = A rule was cut to { $used } of its { $asked } characters.
ai-limit-cache = Only { $used } of { $asked } earlier answers are kept.
ai-limit-transcript = Only the first { $used } of { $asked } lines of the transcript were read.
ai-limit-utterance = One sentence of the transcript was cut to { $used } of its { $asked } characters.
ai-limit-speaker = A name in the transcript was cut to { $used } of its { $asked } characters.
ai-limit-voices = Only { $used } voices from this call can be transcribed ({ $asked } requested).
ai-limit-chunks = The meeting is long. Only the first { $used } of { $asked } parts were summarized.
ai-limit-input-chars = The text was cut to the first { $used } characters. It had { $asked }.
ai-job-downloading = Downloading { $name }
ai-job-checking = Checking { $name }
ai-note-checked = All files are complete and undamaged.
ai-note-one-download = Wait until the current download is done.
ai-error-no-model = Install a model first, on the On-device AI page.
ai-error-too-large = The text is too large for the model ({ $asked } tokens; maximum is { $used }).
ai-error-backend = The model stopped with an error. Check the log for details.
ai-error-runtime-missing = The file { $file } for on-device AI is missing. Download the app again. Looked in: { $places }
ai-digest-malformed = The checksum of a file is not valid.
ai-digest-unknown-algorithm = The file checksum uses an algorithm not supported by this version.
ai-why-list-header = The mail has a { $name } header.
ai-why-calendar-part = The mail carries a calendar invitation.
ai-why-subject-word = The subject has the word "{ $word }".
ai-why-body-word = The text has the word "{ $word }".
ai-why-no-cue = Nothing in this mail matches the rule.
ai-why-automated = A program or a mailing list sent this mail, not a person.
ai-why-model = The model gave this a chance of { $p } percent. The rule asks for { $needed } percent.
ai-why-no-model = No model is installed, so only the words decided.
ai-model-kev-0-6b = Mail sorting (Kev 0.6B)
ai-model-qwen3-0-6b = Qwen3 0.6B (too small for good summaries)
ai-model-qwen3-1-7b = Summaries (Qwen3 1.7B)
ai-model-qwen3-4b = Better summaries (Qwen3 4B)
ai-summary-heading-summary = Summary
ai-summary-heading-decisions = Decisions
ai-summary-heading-actions = Tasks
ai-summary-heading-open = Open questions
ai-summary-heading-links = Links from the chat
ai-summary-heading-unverified = Check these names and numbers
ai-summary-footer-model = Written on this device by { $model }. Check names and numbers against the transcript.
ai-summary-footer-extractive = These sentences are taken from the transcript, without AI.
ai-summary-nothing = No summary available yet.
ai-language-english = Made for mail in English. German mail is sorted by its rules and words.
ai-quality-kev-0-6b = Reliable for invoices, newsletters and meeting invitations. Weaker for mail that needs a reply and for personal mail.
ai-quality-qwen3-0-6b = Its notes are worse than a list of key sentences. Use a larger model.
ai-quality-qwen3-1-7b = Finds about half of the decisions and a third of the actions of a meeting. It can name people who are not in the transcript. The notes mark them as unverified.
ai-quality-qwen3-4b = Finds more actions, about half of them, and names fewer people who are not in the transcript. Slower.
ai-remote-title = Other providers
ai-remote-intro = Use a remote AI provider with an API key of your own. Text leaves this device once a provider and a feature are on below.
ai-remote-provider = Provider
ai-remote-custom = Other (OpenAI-compatible)
ai-remote-url = Address
ai-remote-model = Model
ai-remote-key = Key
ai-remote-key-note = The key is kept in the keychain.
ai-remote-key-saved = A key is saved.
ai-remote-key-none = No key is saved.
ai-remote-key-not-needed = This server needs no key. Use it only on this computer.
ai-remote-need-key-first = Save a key first.
ai-remote-use-mail = Sort my mail with this provider
ai-remote-use-meet = Write my meeting notes with this provider
ai-remote-consent-mail = If you turn this on, the text of your mail is sent to { $provider } to be sorted. It leaves this device. The terms of { $provider } apply to it.
ai-remote-consent-meet = If you turn this on, the transcript of your meetings is sent to { $provider } to write the notes. It leaves this device. The terms of { $provider } apply to it.
ai-remote-sent-to = Sent to { $provider }
ai-remote-test-ok = The connection works
ai-remote-error-no-key = No key is saved for this provider.
ai-remote-error-bad-url = The address is not a web address.
ai-remote-error-insecure = A server on another computer must be reached with https.
ai-remote-error-network = The provider could not be reached.
ai-remote-error-rejected = The provider did not accept the key.
ai-remote-error-limit = The provider reported too many requests or no remaining credit.
ai-remote-error-status = The provider returned status { $code }.
ai-remote-error-format = The answer of the provider could not be read. Check the model name.
ai-remote-error-keyring = Could not save or read the key in the keychain.
ai-button-save-key = Save key
ai-button-remove-key = Remove key
ai-button-test = Test connection
ai-job-testing = Testing { $name }
ai-job-saving-key = Saving the key for { $name }
ai-job-removing-key = Removing the key for { $name }
ai-summary-footer-remote = Written by { $model } at { $provider }. The transcript was sent there. Check names and numbers against the transcript.

# ---- Spelling (spelling.rs), the same words in every app that has it ----
spell-title = Spelling
spell-check = Check spelling
spell-language = Language
spell-language-all = All installed
spell-language-de-de = German
spell-language-en-us = English (US)
spell-language-en-gb = English (UK)
spell-download = Download
spell-stop = Cancel
spell-remove = Remove
spell-licence = License
spell-learn = Add to dictionary
spell-ignore = Ignore
spell-menu-download = Download { $name } ({ $size }, { $licence })
spell-menu-stop = Cancel { $name } ({ $percent } %)
spell-job-loading = Loading the dictionary
spell-job-downloading = Downloading { $name }
spell-error-dictionary = The dictionary cannot be used.
spell-error-damaged = The dictionary is damaged. Download it again.
spell-error-not-installed = The dictionary is not installed.
spell-error-mismatch = The download is not the expected file.
spell-error-cancelled = Stopped
spell-error-fetch = Download failed
spell-error-busy = Another app is using the dictionary. Try again.
spell-error-word = This word cannot be added.
spell-error-disk = The disk could not be read or written.

## A report of abuse (AzChat, AzMeet)

kit-abuse-opened = The report is in your mail program. Send it there to { $address }.
kit-abuse-no-mail = No mail program opened. The address is { $address }.

## The app is started a second time (one_program)
kit-open-and-hangs = { $app } is already open but does not answer. Quit it first, then open it again.

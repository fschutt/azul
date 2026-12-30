# AzCalendar's words in English (azul's Fluent; the keys are `azcalendar-<area>-<what>`).
# Every key the source names is here and in the other language's file (l10n_tests.rs).

azcalendar-tab-home = Home

## The window: the ribbon, the panes, FILE's pages

azcalendar-view-day = Day
azcalendar-view-work-week = Work Week
azcalendar-view-week = Week
azcalendar-view-month = Month
azcalendar-view-schedule = Timeline
azcalendar-view-list = List
azcalendar-colour-blue = Blue
azcalendar-colour-green = Green
azcalendar-colour-purple = Purple
azcalendar-colour-orange = Orange
azcalendar-colour-red = Red
azcalendar-colour-teal = Teal
azcalendar-colour-olive = Olive
azcalendar-colour-grey = Gray
azcalendar-print-daily = Daily Style
azcalendar-print-weekly = Weekly Agenda Style
azcalendar-print-monthly = Monthly Style
azcalendar-file-info = Info
azcalendar-file-open = Open & Export
azcalendar-file-print = Print
azcalendar-file-calendars = Calendars
azcalendar-file-options = Options
azcalendar-file-about = About
azcalendar-module-calendar = Calendar
azcalendar-new-appointment = New Event
azcalendar-new-meeting = New Meeting
azcalendar-today = Today
azcalendar-next-7-days = Next 7 Days
azcalendar-navigation-pane = Navigation Pane
azcalendar-meeting-server = Meeting server
azcalendar-import-icalendar-file-ics = Import iCalendar file (.ics)
azcalendar-export-calendar-as-icalendar = Export calendar as iCalendar file
azcalendar-new-calendar = New calendar
azcalendar-keyboard-shortcuts = Keyboard shortcuts
azcalendar-press-enter-name-rename = The events of a removed calendar move to the first one.
azcalendar-calendar-like-outlook-s = A calendar with AzMeet links, for one device or a server.
azcalendar-sync-meeting-links-now = Sync meeting links now
azcalendar-browse = Browse…
azcalendar-path-of-file = Path of the file
azcalendar-choose-file = Choose file
azcalendar-sync-now = Sync now
azcalendar-import = Import
azcalendar-export = Export
azcalendar-add = Add
azcalendar-save = Save
azcalendar-file-import = File to import
azcalendar-calendar-ics-exports-folder = calendar.ics
azcalendar-file-name-export = File name to export to
azcalendar-name = Name
azcalendar-new-calendar-s-name = New calendar's name
azcalendar-import-into = Import into
azcalendar-calendar-export = Calendar to export
azcalendar-new-calendar-named-after = New calendar named after the file
azcalendar-all-calendars = All calendars
azcalendar-show-navigation-pane = Show navigation pane
azcalendar-tab-view = View
azcalendar-arrange = Arrange
azcalendar-new = New
azcalendar-go-to = Go To
azcalendar-manage-calendars = Manage Calendars
azcalendar-layout = Layout
azcalendar-look = Look
azcalendar-tab-file = File
azcalendar-navigation-pane-label = Navigation pane
azcalendar-date-navigator = Date navigator
azcalendar-my-calendars = My calendars
azcalendar-into = Into
azcalendar-remove = Remove
azcalendar-status-sending = { $count ->
    [one] Sending 1 meeting link…
   *[other] Sending { $count } meeting links…
 }
azcalendar-status-links-unreached = { $count ->
    [one] 1 meeting link waits: the server is not reached
   *[other] { $count } meeting links wait: the server is not reached
 }
azcalendar-status-links-waiting = { $count ->
    [one] 1 meeting link waits for the server
   *[other] { $count } meeting links wait for the server
 }
azcalendar-all-day-lower = all day
azcalendar-sync-sending = { $count ->
    [one] 1 meeting link is being sent to the meeting server.
   *[other] { $count } meeting links are being sent to the meeting server.
 }
azcalendar-sync-waiting = { $count ->
    [one] 1 meeting link waits: { $why }
   *[other] { $count } meeting links wait: { $why }
 }
azcalendar-info-counts = { $events } events ({ $repeating } repeating) in { $calendars } calendars, { $tasks } tasks.
azcalendar-info-data-folder = Data folder: { $folder }
azcalendar-calendar-name-of = Name of { $name }
azcalendar-calendar-colour-of = Color of { $name }
azcalendar-keys-new-appointment = New event
azcalendar-keys-new-meeting = New meeting
azcalendar-keys-views = Day, Work Week, Week, Month, Timeline, List
azcalendar-keys-back-forward = Back, forward
azcalendar-keys-pane = Next / previous pane
azcalendar-keys-save-close = Save & Close (event window)
azcalendar-import-dialog = Import iCalendar file
azcalendar-import-give-file = Enter the file to import, or click Browse.
azcalendar-reading = Reading { $file }…
azcalendar-imported-name = Imported
azcalendar-import-left-out = “{ $title }” was skipped: { $why }.
azcalendar-imported = Imported { $added } new events from { $file }; { $there } were there already.
azcalendar-import-beside = { $count ->
    [one] 1 event differs from the one you have: yours stays as it is, the one from the file is beside it.
   *[other] { $count } events differ from the ones you have: yours stay as they are, the ones from the file are beside them.
 }
azcalendar-exported = { $count ->
    [one] Exported 1 event to { $path }.
   *[other] Exported { $count } events to { $path }.
 }
azcalendar-calendar-needs-name = A calendar needs a name.
azcalendar-calendar-give-name = Enter a name for the new calendar.
azcalendar-calendar-exists = There is a calendar named "{ $name }" already.
azcalendar-server-give-address = Enter the meeting server address, such as https://meet.example.com or http://127.0.0.1:8787.

## Views and printing

azcalendar-more = +{ $count } more
azcalendar-agenda-today = Today, { $day }
azcalendar-agenda-tomorrow = Tomorrow, { $day }
azcalendar-dismiss = Dismiss
azcalendar-empty-calendar = No events yet. Click a time to add one.
azcalendar-empty-calendar-touch = No events yet. Tap a time to add one.
azcalendar-import-more = Import…
azcalendar-back = Back
azcalendar-forward = Forward
azcalendar-open-day = Open { $day }
azcalendar-more-on = { $count } more on { $day }
azcalendar-agenda-empty = No events in the next 7 days
azcalendar-print-pages-landscape = { $pages ->
    [one] 1 page, A4 landscape
   *[other] { $pages } pages, A4 landscape
 }
azcalendar-print-pages-portrait = { $pages ->
    [one] 1 page, A4 portrait
   *[other] { $pages } pages, A4 portrait
 }
azcalendar-all-day = All day
azcalendar-print-week = Week { $week }
azcalendar-print-no-pdf = The PDF could not be created.
azcalendar-print-style = Print style
azcalendar-print-range = Print range
azcalendar-print-start = Start
azcalendar-print-end = End
azcalendar-print-date-of = { $what } of the printout
azcalendar-print-making-preview = Creating the preview…
azcalendar-print-updating-preview = Updating the preview…
azcalendar-print-page-of = Page { $page } of { $pages }
azcalendar-print-preview-first = The preview shows the first { $shown } pages; Print saves all { $pages }.
azcalendar-print-saved = Saved { $name } ({ $what })
azcalendar-print-printed = Printed { $day } - AzCalendar

## The week, meetings, files and reminders

azcalendar-meet-will-mint = The link is created when you save.
azcalendar-event-all-day = { $title }, all day
azcalendar-join-meeting = Join
azcalendar-meet-link-waits = AzMeet link waits for the server
azcalendar-add-title = Add title
azcalendar-more-options = More options
azcalendar-add-meet-link = Add AzMeet link
azcalendar-saved-with-link = Saved "{ $title }" with the AzMeet link { $link }
azcalendar-both-kept = “{ $title }” was changed on another device too. Both versions are kept.
azcalendar-both-in-one = “{ $title }” was changed on two devices. Something removed may be back.
azcalendar-both-kept-some = An event was changed on another device too. Both versions are kept.
azcalendar-meet-unreadable = The answer of the meeting server could not be read ({ $why }).
azcalendar-meet-wrong-link = The meeting server returned a link that does not match the created room: { $link }
azcalendar-meet-own-room = The meeting server at { $server } is too old for links from AzCalendar. Update the server.
azcalendar-meet-unreachable = The meeting server at { $server } is unreachable: { $why }
azcalendar-meet-rate-limited = Too many new meetings from this network; try again in a few minutes.
azcalendar-meet-answered-with = The meeting server returned { $status }: { $message }
azcalendar-meet-answered = The meeting server returned { $status }.
azcalendar-meet-timed-out = timed out
azcalendar-meet-no-answer = no answer
azcalendar-read-no-file = Could not read { $path }: file not found.
azcalendar-read-failed-why = Could not read { $path }: { $why }
azcalendar-read-failed = Could not read { $path }.
azcalendar-write-failed = Could not write { $path }: { $why }. It is tried again in a moment.
azcalendar-changes-not-written = { $count ->
    [one] 1 change could not be written. Close the window again to quit without it.
   *[other] { $count } changes could not be written. Close the window again to quit without them.
 }
azcalendar-untitled = (No title)
azcalendar-menu-open = Open & Export…
azcalendar-menu-print = Print…
azcalendar-menu-calendars = Calendars…
azcalendar-menu-view = View
azcalendar-menu-go-to-today = Go To Today
azcalendar-menu-settings = Settings
azcalendar-menu-meeting-server = Meeting server…
azcalendar-reminder-on = Reminder: { $title } is on { $day }{ $place }.
azcalendar-reminder-at = Reminder: { $title } starts at { $time }{ $place }.
azcalendar-reminder-day-at = Reminder: { $title } starts { $day } at { $time }{ $place }.
azcalendar-program-missing = { $path } does not exist
azcalendar-program-folder-unknown = the AzCalendar program's folder is unknown
azcalendar-opening-azmeet = Opening AzMeet for "{ $title }"…
azcalendar-azmeet-not-started = AzMeet could not be started ({ $why }), so the meeting link was copied: { $link }
azcalendar-azmeet-not-started-link = AzMeet could not be started ({ $why }). The meeting link: { $link }
azcalendar-azmeet-no-handler = no app on this device opens the link
azcalendar-join-other-server = This meeting is on { $host }, not on your meeting server. Join there?
azcalendar-join-open-server = { $host } has no encrypted connection. AzMeet does not join there.
azcalendar-join-unusable-server = The address of this meeting's server is not valid. AzMeet does not join there.

## The event window

azcalendar-reminder-none = None
azcalendar-reminder-at-start = At the start
azcalendar-reminder-5-minutes = 5 minutes before
azcalendar-reminder-10-minutes = 10 minutes before
azcalendar-reminder-15-minutes = 15 minutes before
azcalendar-reminder-30-minutes = 30 minutes before
azcalendar-reminder-1-hour = 1 hour before
azcalendar-reminder-1-day = 1 day before
azcalendar-reminder-1-day-at-nine = 1 day before at 9:00
azcalendar-reminder-2-days-at-nine = 2 days before at 9:00
azcalendar-reminder-1-week-at-nine = 1 week before at 9:00
azcalendar-keep-running = Keep running when window is closed
azcalendar-kept-running = AzCalendar keeps running (minimized) so your reminders ring. Ctrl+Q quits.
azcalendar-not-an-occurrence = This event is not part of a series.
azcalendar-repeat-at-least-once = Enter 1 or more repeats.
azcalendar-repeat-ends-before = The repeat must end on or after the event's first day.
azcalendar-times-end-that-day = An event with times ends on the day it starts. For several days, choose All day.
azcalendar-untitled-window = Untitled
azcalendar-kind-meeting = Meeting
azcalendar-kind-appointment = Event
azcalendar-editor-title = { $title } - { $kind }
azcalendar-give-a-title = Event title missing
azcalendar-end-after-start = The event must end after it starts.
azcalendar-end-on-first-day = The event must end on or after its first day.
azcalendar-cannot-save = This event cannot be saved: { $why }.
azcalendar-no-random-bytes = The meeting link could not be created: the system gave no random numbers.
azcalendar-not-an-address = { $who } is not a valid email address.
azcalendar-repeat-never = Does not repeat
azcalendar-repeat-weekdays = Every weekday (Monday to Friday)
azcalendar-repeat-custom-rule = Custom: { $rule }
azcalendar-repeat-custom = Custom
azcalendar-editor-already-open = An event is already open in its own window. Save or close it first.
azcalendar-editor-closed = This event is closed.
azcalendar-editor-actions = Actions
azcalendar-save-close = Save & Close
azcalendar-delete = Delete
azcalendar-delete-occurrence = Delete only this event
azcalendar-delete-series = Delete series
azcalendar-ribbon-add-meet = Add AzMeet Link
azcalendar-close = Close
azcalendar-tab-meeting = Meeting
azcalendar-tab-appointment = Event
azcalendar-replace = Replace
azcalendar-editor-edit = Edit
azcalendar-this-occurrence = This event ({ $day })
azcalendar-whole-series = Whole series
azcalendar-editor-subject = Title
azcalendar-editor-attendees = Attendees
azcalendar-editor-location = Location
azcalendar-start-date = Start date
azcalendar-start-time = Start time
azcalendar-editor-start = Start
azcalendar-end-date = End date
azcalendar-end-time = End time
azcalendar-editor-end = End
azcalendar-editor-repeat = Repeat
azcalendar-editor-reminder = Reminder
azcalendar-editor-calendar = Calendar
azcalendar-link-waits = { $link } (waits for the meeting server)
azcalendar-notes = Notes
azcalendar-series-gone = This event series has already been deleted.
azcalendar-occurrence-removed = Deleted the event on { $day }.
azcalendar-deleted-event = Deleted "{ $title }"

## Import notes

azcalendar-import-not-icalendar = Not a valid iCalendar file (missing BEGIN:VCALENDAR).
azcalendar-import-too-big = { $file } exceeds the { $max } MB import limit and was skipped.
azcalendar-import-capped = The file exceeds the import limit: { $left } events were skipped.
azcalendar-open-capped = Too many files requested ({ $count }): opened the first { $max }.
azcalendar-open-failed = { $name } could not be opened: { $why }
azcalendar-share-failed = { $title } was saved to { $path }, but the share sheet could not open: { $why }
azcalendar-import-zone-without-rules = Time zone “{ $zone }” has no rules in the file; times are kept as written.
azcalendar-import-no-start = “{ $title }” has no start time and was skipped.
azcalendar-import-past-midnight = "{ $title }" runs past midnight: here it ends at 23:59 on its first day.
azcalendar-import-first-date-only = "{ $title }": { $why }; only its first date is imported.
azcalendar-import-in-part = “{ $title }” was shortened: { $why }.
azcalendar-limit-title-length = the title is too long
azcalendar-limit-location = the location is too long
azcalendar-limit-notes = the notes are too long
azcalendar-limit-guests = too many attendees
azcalendar-limit-days = the event lasts too long
azcalendar-limit-repeat = the event repeats too often
azcalendar-limit-reminder = the reminder is too early
azcalendar-import-cancelled = "{ $title }" is canceled and was skipped.
azcalendar-import-not-events =
    { $count ->
    [one] 1 non-event item (such as a task or journal entry) was skipped.
       *[other] { $count } non-event items (such as tasks or journal entries) were skipped.
     }

## Calendars

azcalendar-default-calendar = Calendar

## The frame: the sidebar, the location, the Preview, the sheets

azcalendar-tasks-section = To-Do
azcalendar-add-a-calendar = Add calendar
azcalendar-status-links-label = Meeting links
azcalendar-goto-placeholder = Date: 24 Dec, 2026-12-24, +1w, today
azcalendar-goto-not-a-date = Not a valid date. Try 24 Dec, 2026-12-24, +1w, or today.
azcalendar-jump-field = Go to date
azcalendar-select-event = Select event
azcalendar-preview-title = Event
azcalendar-preview-pane = Preview
azcalendar-show-preview = Show Preview
azcalendar-sheet-edit = Edit
azcalendar-sheet-join = Join meeting
azcalendar-sheet-copy-link = Copy meeting link
azcalendar-copy-link = Copy link
azcalendar-link-copied = The meeting link is on the clipboard.
azcalendar-when-time = { $day }, { $time }
azcalendar-when-all-day = { $day }, all day
azcalendar-when-all-day-range = { $first } - { $last }, all day
azcalendar-detail-attendees = Attendees
azcalendar-detail-notes = Notes
azcalendar-detail-reminder = Reminder
azcalendar-detail-link = Meeting link
azcalendar-more-attendees = And { $count } more
azcalendar-preview-link-waiting = The meeting link waits for the meeting server.
azcalendar-preview-link-refused = The meeting server did not take the link.
azcalendar-file-sheet-title = AzCalendar
azcalendar-undo = Undo
azcalendar-restored-event = Restored "{ $title }"
azcalendar-print-kept = Saved printout directly to { $path }.
azcalendar-week-grid = Hours of the week
azcalendar-day-column = { $day }: drag over the hours to create an event
azcalendar-bar-scope = Search events
azcalendar-needs-an-event = Select an event first.
azcalendar-needs-a-meeting = The selected event has no meeting link.
azcalendar-cmd-new-appointment = New event
azcalendar-cmd-new-meeting = New meeting with an AzMeet link
azcalendar-cmd-today = Go to today
azcalendar-cmd-next-seven-days = List next 7 days
azcalendar-cmd-day = Show day
azcalendar-cmd-work-week = Show work week
azcalendar-cmd-week = Show week
azcalendar-cmd-month = Show month
azcalendar-cmd-schedule = Show timeline
azcalendar-cmd-go = Go to date
azcalendar-cmd-print = Print view
azcalendar-cmd-calendars = Manage calendars
azcalendar-cmd-options = Open options
azcalendar-cmd-about = About AzCalendar
azcalendar-cmd-join-meeting = Join meeting of selected event
azcalendar-cmd-copy-link = Copy meeting link of selected event
azcalendar-cmd-delete = Delete selected event

## Calendars on a server (server_events.rs)

azcalendar-server-read-only = This calendar is read only.
azcalendar-server-not-organizer = Only the organizer can change this invitation. You can change your reminder.
azcalendar-server-no-such-date = This date is no longer part of the series.
azcalendar-server-unreadable = This event cannot be changed here.
azcalendar-server-both-kept = The event was changed on the server too. Both versions were kept.

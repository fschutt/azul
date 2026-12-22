# AzCalendar's words in English (azul's Fluent; the keys are `azcalendar-<area>-<what>`).
# Every key the source names is here and in the other language's file (l10n_tests.rs).

azcalendar-tab-home = Home

## The window: the ribbon, the panes, FILE's pages

azcalendar-view-day = Day
azcalendar-view-work-week = Work Week
azcalendar-view-week = Week
azcalendar-view-month = Month
azcalendar-view-schedule = Schedule View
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
azcalendar-new-appointment = New Appointment
azcalendar-new-meeting = New Meeting
azcalendar-today = Today
azcalendar-next-7-days = Next 7 Days
azcalendar-open-calendar = Open Calendar
azcalendar-navigation-pane = Navigation Pane
azcalendar-calendar-information = Calendar information
azcalendar-meeting-server = Meeting server
azcalendar-import-icalendar-file-ics = Import an iCalendar file (.ics)
azcalendar-export-calendar-as-icalendar = Export a calendar as an iCalendar file
azcalendar-new-calendar = New calendar
azcalendar-keyboard-shortcuts = Keyboard shortcuts
azcalendar-events-from-outlook-google = Events from Outlook, Google Calendar, Apple Calendar and others. An event imported again is updated, not added twice.
azcalendar-press-enter-name-rename = Press Enter in a name to rename its calendar. Removing a calendar moves its events into the first one.
azcalendar-azmeet-links-are-made = AzMeet links are created locally offline and synced once connected to the server.
azcalendar-calendar-like-outlook-s = Calendar app with offline AzMeet link creation, recurring events, and iCalendar (.ics) import and export.
azcalendar-sync-meeting-links-now = Sync meeting links now
azcalendar-browse = Browse…
azcalendar-sync-now = Sync now
azcalendar-import = Import
azcalendar-export = Export
azcalendar-add = Add
azcalendar-save = Save
azcalendar-file-import = File to import
azcalendar-calendar-ics-exports-folder = calendar.ics (in the exports folder)
azcalendar-file-name-export = File name to export to
azcalendar-name = Name
azcalendar-new-calendar-s-name = New calendar's name
azcalendar-import-into = Import into
azcalendar-calendar-export = Calendar to export
azcalendar-new-calendar-named-after = A new calendar named after the file
azcalendar-all-calendars = All calendars
azcalendar-show-navigation-pane = Show the navigation pane
azcalendar-tab-view = View
azcalendar-arrange = Arrange
azcalendar-new = New
azcalendar-go-to = Go To
azcalendar-manage-calendars = Manage Calendars
azcalendar-current-view = Current View
azcalendar-layout = Layout
azcalendar-look = Look
azcalendar-tab-file = File
azcalendar-navigation-pane-label = Navigation pane
azcalendar-date-navigator = Date navigator
azcalendar-my-calendars = My calendars
azcalendar-into = Into
azcalendar-theme-mode = Theme and mode
azcalendar-remove = Remove
azcalendar-appearance = Appearance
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
azcalendar-sync-all-there = Every meeting link is on the meeting server.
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
azcalendar-keys-new-appointment = New appointment
azcalendar-keys-new-meeting = New meeting
azcalendar-keys-views = Day, Work Week, Week, Month, Schedule View, List
azcalendar-keys-back-forward = Back, forward
azcalendar-keys-pane = The next / previous pane
azcalendar-keys-save-close = Save & Close, in the event window
azcalendar-import-dialog = Import an iCalendar file
azcalendar-import-give-file = Enter the file to import, or click Browse.
azcalendar-reading = Reading { $file }…
azcalendar-imported-name = Imported
azcalendar-import-left-out = “{ $title }” was skipped: { $why }.
azcalendar-imported = Imported { $added } new and { $updated } updated events from { $file }.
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
azcalendar-empty-calendar = This calendar has no events yet: click a time to make one, or import an iCalendar (.ics) file.
azcalendar-empty-calendar-touch = This calendar has no events yet: tap a time to make one, or import an iCalendar (.ics) file.
azcalendar-import-more = Import…
azcalendar-back = Back
azcalendar-forward = Forward
azcalendar-open-day = Open { $day }
azcalendar-more-on = { $count } more on { $day }
azcalendar-agenda-empty = No events in the next 7 days
azcalendar-agenda-empty-detail = Events of the calendars shown come here, day by day.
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
azcalendar-print-no-pdf = azul made no PDF: this build of azul has no PDF writer (its `pdf` feature).
azcalendar-print-style = Print style
azcalendar-print-range = Print range
azcalendar-print-start = Start
azcalendar-print-end = End
azcalendar-print-what = Print saves the printout as a PDF file, to print from there or to keep.
azcalendar-print-date-of = { $what } of the printout
azcalendar-print-making-preview = Making the preview…
azcalendar-print-updating-preview = Updating the preview…
azcalendar-print-page-of = Page { $page } of { $pages }
azcalendar-print-preview-first = The preview shows the first { $shown } pages; Print saves all { $pages }.
azcalendar-print-not-saved = The printout was not saved.
azcalendar-print-saved = Saved { $name } ({ $what })
azcalendar-print-printed = Printed { $day } - AzCalendar

## The week, meetings, files and reminders

azcalendar-meet-will-mint = A new AzMeet link is generated when you save and synced with the server once connected.
azcalendar-event-all-day = { $title }, all day
azcalendar-join-meeting = Join meeting
azcalendar-meet-link-waits = AzMeet link waits for the server
azcalendar-add-title = Add title
azcalendar-more-options = More options
azcalendar-add-meet-link = Add AzMeet link
azcalendar-saved-with-link = Saved "{ $title }" with the AzMeet link { $link }
azcalendar-both-kept = “{ $title }” was changed on another device too. Both versions are kept.
azcalendar-both-kept-some = An event was changed on another device too. Both versions are kept.
azcalendar-saved-event = Saved "{ $title }"
azcalendar-meet-unreadable = The meeting server sent an answer AzCalendar cannot read ({ $why }).
azcalendar-meet-wrong-link = The meeting server returned a link that does not match the created room: { $link }
azcalendar-meet-own-room = The meeting server at { $server } made a room of its own instead of registering the link made here; it needs an update to register links made in AzCalendar.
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
azcalendar-azmeet-no-handler = no app on this device opens the link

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
azcalendar-keep-running = Keep running when the window is closed
azcalendar-kept-running = AzCalendar keeps running (minimized) so your reminders ring. Ctrl+Q quits.
azcalendar-not-an-occurrence = This appointment is not an occurrence of a series.
azcalendar-repeat-at-least-once = Repeat it at least once.
azcalendar-repeat-ends-before = The repeat must end on or after the event's first day.
azcalendar-times-end-that-day = An event with times ends on the day it starts: make it all day to span days.
azcalendar-untitled-window = Untitled
azcalendar-kind-meeting = Meeting
azcalendar-kind-appointment = Appointment
azcalendar-editor-title = { $title } - { $kind }
azcalendar-give-a-title = Enter an event title.
azcalendar-end-after-start = The event must end after it starts.
azcalendar-end-on-first-day = The event must end on or after its first day.
azcalendar-cannot-save = This event cannot be saved: { $why }.
azcalendar-no-random-bytes = This meeting link cannot be made: the system gave no random bytes.
azcalendar-not-an-address = { $who } is not a valid email address.
azcalendar-repeat-never = Does not repeat
azcalendar-repeat-weekdays = Every weekday (Monday to Friday)
azcalendar-repeat-custom-rule = Custom: { $rule }
azcalendar-repeat-custom = Custom
azcalendar-editor-already-open = An event is already open in its own window. Save or close it first.
azcalendar-editor-closed = This appointment is closed.
azcalendar-editor-actions = Actions
azcalendar-save-close = Save & Close
azcalendar-delete = Delete
azcalendar-delete-occurrence = Delete This Occurrence
azcalendar-ribbon-add-meet = Add AzMeet Link
azcalendar-close = Close
azcalendar-tab-meeting = Meeting
azcalendar-tab-appointment = Appointment
azcalendar-occurrence-only = This occurrence only - choose "The whole series" to change how it repeats.
azcalendar-replace = Replace
azcalendar-editor-edit = Edit
azcalendar-this-occurrence = This occurrence ({ $day })
azcalendar-whole-series = The whole series
azcalendar-editor-subject = Subject
azcalendar-add-a-title = Add a title
azcalendar-editor-attendees = Attendees
azcalendar-editor-location = Location
azcalendar-where = Where?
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
azcalendar-occurrence-removed = Removed the occurrence of { $day }.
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
azcalendar-add-a-calendar = Add a calendar
azcalendar-status-links-label = Meeting links
azcalendar-goto-placeholder = Go to a date: 24 Dec, 2026-12-24, +1w, today
azcalendar-goto-not-a-date = Not a valid date. Try 24 Dec, 2026-12-24, +1w, or today.
azcalendar-select-event = Select an event
azcalendar-select-event-detail = Its time, place and calendar show here.
azcalendar-preview-title = Event
azcalendar-preview-pane = Preview
azcalendar-show-preview = Show the Preview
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
azcalendar-file-sheet-detail = Calendars, import and export, print, options
azcalendar-undo = Undo
azcalendar-restored-event = Restored "{ $title }"
azcalendar-print-kept = Saved printout directly to { $path }.
azcalendar-week-grid = Hours of the week
azcalendar-day-column = { $day }: drag over the hours to make an appointment
azcalendar-bar-scope = Search events
azcalendar-needs-an-event = Select an event first.
azcalendar-needs-a-meeting = The selected event has no meeting link.
azcalendar-cmd-new-appointment = New appointment
azcalendar-cmd-new-meeting = New meeting with an AzMeet link
azcalendar-cmd-today = Go to today
azcalendar-cmd-next-seven-days = List the next 7 days
azcalendar-cmd-day = Show the day
azcalendar-cmd-work-week = Show the work week
azcalendar-cmd-week = Show the week
azcalendar-cmd-month = Show the month
azcalendar-cmd-schedule = Show the schedule view
azcalendar-cmd-go = Go to a date
azcalendar-cmd-print = Print the view
azcalendar-cmd-calendars = Manage the calendars
azcalendar-cmd-options = Open the options
azcalendar-cmd-about = About AzCalendar
azcalendar-cmd-join-meeting = Join the meeting of the selected event
azcalendar-cmd-copy-link = Copy the meeting link of the selected event
azcalendar-cmd-delete = Delete the selected event

## Calendars on a server (server_events.rs)

azcalendar-server-read-only = This calendar is read only.
azcalendar-server-not-organizer = Only the organizer can change this invitation. You can change your reminder.
azcalendar-server-no-such-date = This date is no longer part of the series.
azcalendar-server-unreadable = This event cannot be changed here.
azcalendar-server-both-kept = The event was changed on the server too. Both versions were kept.

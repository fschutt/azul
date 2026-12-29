# The import window of the Azlin apps.
azimport-title = Import from another service
azimport-choose-file = Choose file
azimport-choose-folder = Choose folder
azimport-from-extension = Azlin Drain: { $count ->
    [one] { $count } run
   *[other] { $count } runs
}
azimport-sources = Reads
azimport-reading = Reading { $name }
azimport-step-reading = Reading
azimport-step-comparing = Comparing with what is there
azimport-step-writing = Importing
azimport-step-undoing = Undoing
azimport-found-nothing = Nothing for { $app } in { $file }
azimport-new = new
azimport-there = already there
azimport-changed = changed since the last import
azimport-likely = possible duplicates
azimport-copies = Import duplicates and changed items as copies
azimport-import = Import { $count }
azimport-cancel = Cancel
azimport-stop = Stop
azimport-back = Back
azimport-undo = Undo import
azimport-undo-ask = Remove everything this import added? Items changed since then stay.
azimport-undone = { $count ->
    [one] { $count } item removed
   *[other] { $count } items removed
}
azimport-kept = { $count ->
    [one] { $count } item kept
   *[other] { $count } items kept
}
azimport-done = { $count ->
    [one] { $count } item imported
   *[other] { $count } items imported
}
azimport-stopped = Stopped: { $count } imported
azimport-busy = Another import is running
azimport-failed = Not imported: { $why }
azimport-save-report = Save report
azimport-report-file = import-report.txt
azimport-report-saved = Report saved
azimport-earlier = Earlier imports
azimport-earlier-row = { $when } · { $services } · { $count }
azimport-interrupted = interrupted
azimport-more-lines = { $count } more in the report
azimport-left-title = Not taken over: { $count }
azimport-different-title = Taken over differently: { $count }
azimport-for-other-app = For { $app }

## What is imported
azimport-kind-notes = { $count ->
    [one] { $count } note
   *[other] { $count } notes
}
azimport-kind-tasks = { $count ->
    [one] { $count } task
   *[other] { $count } tasks
}
azimport-kind-contacts = { $count ->
    [one] { $count } contact
   *[other] { $count } contacts
}
azimport-kind-events = { $count ->
    [one] { $count } event
   *[other] { $count } events
}
azimport-kind-pictures = { $count ->
    [one] { $count } picture or video
   *[other] { $count } pictures and videos
}
azimport-kind-files = { $count ->
    [one] { $count } file
   *[other] { $count } files
}

## The report
azimport-report-title = Import of { $when }
azimport-report-taken = Imported
azimport-report-there = Already there, not imported again
azimport-report-copies = Imported as copies
azimport-report-left = Not taken over
azimport-report-different = Taken over differently
azimport-report-others = For other apps
azimport-state-same = already there
azimport-state-changed = changed since the last import
azimport-state-likely = possible duplicate

## Words in the imported data
azimport-word-archive = Archive
azimport-word-comments = Comments
azimport-word-start = Start
azimport-word-created = Created
azimport-word-modified = Changed

## Why something is missing or different
azimport-why-unsafe-name = its name leads out of the archive
azimport-why-link = a link, not a file
azimport-why-encrypted = locked with a password
azimport-why-suspicious = refused, it unpacks to far more than it weighs
azimport-why-too-large = larger than { $limit } MB
azimport-why-too-many = more than the limit of { $limit }
azimport-why-unreadable = cannot be read ({ $said })
azimport-why-same-name-twice = holds two files with one name, only one can be read
azimport-why-not-in-export = the export has only its name or link
azimport-why-part-missing = this part of the export is missing
azimport-why-trashed = deleted or canceled at the service
azimport-why-empty = has no text, title or date
azimport-why-system-file = system files, nothing of yours
azimport-why-no-room = not enough space on the disk
azimport-why-twice-in-export = twice in the export, here once
azimport-why-changed-since = changed after the import, kept
azimport-why-in-use = holds other items, kept
azimport-why-not-reached = the import stopped before it
azimport-why-not-written = could not be written ({ $said })
azimport-why-git-settings = a setting of a git repository, git could start programs with it
azimport-why-git-head = a git repository, HEAD is called _HEAD here so that git starts no program of it
azimport-why-not-recorded = { $count } characters stood outside the recorded area
azimport-why-better-copy = another copy of it in the export has the text, that one is taken
azimport-why-same-text = its text is the text of another one too
azimport-why-still-changing = the page still changed the text while it was read
azimport-why-no-text = the page showed no text for it
azimport-why-not-compared = nothing on the page told whether the text belongs to it
azimport-why-not-saved = not saved by the extension ({ $said })
azimport-why-other-format = this format is not read, export as { $wanted }
azimport-why-repeat-as-text = its repeat is in the notes as text
azimport-why-date-as-text = its date is in the notes as text
azimport-why-repeat-unknown = repeats at the service, the export has only the dates
azimport-why-date-order = day and month may be swapped, the export does not say
azimport-why-past-midnight = runs past midnight, ends at 23:59 here
azimport-why-zone-unknown = time zone missing in the file, times as written
azimport-why-first-date-only = only its first date
azimport-why-too-long = lasts too long
azimport-why-text-cut = a text was too long, its end is missing
azimport-why-guests-left = too many attendees, the last ones are missing
azimport-why-no-reminder = without its reminder, which was too early
azimport-why-links-kept = links between pages, only their words are kept
azimport-why-trello-comments = Trello exports only the last 1,000 comments and changes
azimport-why-todoist-completed = Todoist does not export completed tasks
azimport-why-older-copy = an older version in the export, the newer one is taken
azimport-why-empty-list = a list without items
azimport-why-fields-left = not kept: { $fields }
azimport-why-other-reminders = only one reminder is kept
azimport-why-later-import = written by a later import, kept
azimport-why-unsure = the import was cut off here, kept
azimport-why-in-notes = in the notes as text: { $fields }
azimport-why-shortened = title shortened, in full in the text

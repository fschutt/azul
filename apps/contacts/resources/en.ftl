# AzContacts' words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## A label the tests switch the language by
azcontacts-new = New

## What the address book tells you

azcontacts-problem-no-name = A contact needs a name or a company.
azcontacts-problem-not-email = “{ $value }” is not a valid email address.
azcontacts-problem-not-a-date = "{ $value }" is not a date (DD.MM.YYYY, or DD.MM. without a year).
azcontacts-vcard-no-end = line { $line }: a card without END:VCARD
azcontacts-vcard-no-begin = line { $line }: END:VCARD without BEGIN
azcontacts-vcard-read-as-3 = line { $line }: vCard { $version } read as 3.0
azcontacts-vcard-bad-line = line { $line }: { $why }
azcontacts-vcard-last-no-end = the last card has no END:VCARD
azcontacts-load-not-a-file-name = { $file }: not a valid contact filename
azcontacts-load-no-vcard = { $file }: no vCard in the file
azcontacts-load-many-cards = { $file }: { $count } cards, the first is used
azcontacts-import-new = { $count } new
azcontacts-import-duplicates = { $count ->
    [one] 1 possible duplicate
   *[other] { $count } possible duplicates
 }
azcontacts-import-updates = { $count ->
    [one] 1 update
   *[other] { $count } updates
 }
azcontacts-dupe-same-name = same name
azcontacts-dupe-same-email = same email { $email }
azcontacts-dupe-same-phone = same phone number
azcontacts-field-skip = Do not import
azcontacts-first-name = First name
azcontacts-last-name = Last name
azcontacts-field-full-name = Full name
azcontacts-nickname = Nickname
azcontacts-field-email = Email
azcontacts-field-mobile-phone = Mobile phone
azcontacts-field-work-phone = Work phone
azcontacts-field-home-phone = Home phone
azcontacts-company = Company
azcontacts-department = Department
azcontacts-job-title = Job title
azcontacts-birthday = Birthday
azcontacts-street = Street
azcontacts-city = City
azcontacts-field-region = State / region
azcontacts-field-postal-code = Postal code
azcontacts-country = Country
azcontacts-field-web-page = Web page
azcontacts-notes = Notes
azcontacts-groups = Groups
azcontacts-csv-birthday-no-date = Row { $row }: birthday “{ $value }” is not a valid date; contact was imported without it.
azcontacts-import-not-a-file = "{ $path }" is not a file.
azcontacts-files-not-read = { $count ->
    [one] 1 contact file could not be read fully
   *[other] { $count } contact files could not be read fully
 }
azcontacts-file-missing = "{ $file }" does not exist.
azcontacts-import-no-person = No row of the file names a person: map the columns below.
azcontacts-import-no-vcard = The file contains no vCard entries.
azcontacts-import-type-path = Type the path of a .vcf file, or choose one.

## The window

azcontacts-about-summary = Manage contacts as local vCard files with groups, search, duplicate detection, and vCard/CSV import and export.
azcontacts-contacts = Contacts
azcontacts-new-contact = New contact
azcontacts-shortcut-edit = Edit the selected contact
azcontacts-shortcut-save = Save the contact being edited
azcontacts-shortcut-cancel = Cancel editing
azcontacts-shortcut-up-down = Previous / next contact in the list
azcontacts-shortcut-import = Import a vCard file
azcontacts-shortcut-export = Export the list as vCard
azcontacts-possible-duplicates = Possible duplicates
azcontacts-shortcut-panes = Panes
azcontacts-shortcut-panes-next = Next / previous pane
azcontacts-category-contacts = Contacts
azcontacts-label-mobile = mobile
azcontacts-label-work = work
azcontacts-label-home = home
azcontacts-label-main = main
azcontacts-label-fax = fax
azcontacts-label-other = other
azcontacts-no-name = (no name)
azcontacts-duplicates-count = Possible duplicates ({ $count })
azcontacts-contacts-and-groups = Contacts and groups
azcontacts-all-contacts = All contacts
azcontacts-favorites = Favorites
azcontacts-search = Search contacts
azcontacts-reading-contacts = Reading your contacts…
azcontacts-no-contacts = No contacts yet
azcontacts-no-contacts-detail = Add one, or import a vCard file.
azcontacts-nobody-here = Nobody here
azcontacts-group-empty = This group has no contacts.
azcontacts-no-match = No contact matches “{ $query }”.
azcontacts-edit = Edit
azcontacts-favorite = Favorite
azcontacts-copy-vcard = Copy vCard
azcontacts-mail = Mail
azcontacts-delete = Delete
azcontacts-delete-ask = Delete { $name }? Its file goes too.
azcontacts-keep = Keep
azcontacts-label-birthday = birthday
azcontacts-label-nickname = nickname
azcontacts-label-groups = groups
azcontacts-label-photo = photo
azcontacts-label-notes = notes
azcontacts-picture-in-card = a picture in the card
azcontacts-file = File: { $file }
azcontacts-label = Label
azcontacts-add-birthday = Add a birthday
azcontacts-year-unknown = Year unknown
azcontacts-year = Year
azcontacts-birth-year = Birth year
azcontacts-edit-contact = Edit contact
azcontacts-save = Save
azcontacts-change-photo = Change photo…
azcontacts-remove-photo = Remove photo
azcontacts-photo-set = A photo is set.
azcontacts-discard-ask = Discard your changes?
azcontacts-discard = Discard
azcontacts-keep-editing = Keep editing
azcontacts-name = Name
azcontacts-phone = Phone
azcontacts-add-phone = Add phone
azcontacts-email = Email
azcontacts-add-email = Add email
azcontacts-postcode = Postcode
azcontacts-region = Region
azcontacts-add-address = Add address
azcontacts-address = Address
azcontacts-birthday-format = DD.MM.YYYY, or DD.MM. without a year
azcontacts-add-to-a-group = Add to a group
azcontacts-add = Add
azcontacts-field-name = Field name
azcontacts-value = Value
azcontacts-add-field = Add field
azcontacts-more-fields = More fields
azcontacts-status-new = new
azcontacts-status-updates = updates { $name }
azcontacts-status-duplicate = duplicate of { $name } ({ $score })
azcontacts-columns = Columns
azcontacts-column = Column { $header }
azcontacts-import-contacts = Import contacts
azcontacts-import-path = Path to a .vcf or .csv file
azcontacts-read = Read
azcontacts-choose-file = Choose file…
azcontacts-reading = Reading…
azcontacts-import-one = Import { $name }
azcontacts-add-to-group = Add to group
azcontacts-group-optional = Group (optional)
azcontacts-import = Import
azcontacts-import-what = Import vCard 3.0/4.0 files or Outlook/Google CSV exports. Preview matches before clicking Import.
azcontacts-no-duplicates = No possible duplicates
azcontacts-no-duplicates-detail = No two contacts share a name, an email address or a phone number.
azcontacts-left = Left
azcontacts-right = Right
azcontacts-pair-of = { $pair } of { $pairs }
azcontacts-pair = { $a } ↔ { $b }   similarity { $score } ({ $why })
azcontacts-photo = Photo
azcontacts-keep-both-notes = Keep both notes
azcontacts-kept-from-both = Kept from both
azcontacts-not-a-duplicate = Not a duplicate
azcontacts-merge-contacts = Merge contacts
azcontacts-none-selected = No contact selected
azcontacts-none-selected-detail = Pick someone in the list, or add a contact.
azcontacts-settings = Settings
azcontacts-jump-to-letter = Jump to letter
azcontacts-status-duplicates = { $count ->
    [one] 1 possible duplicate – review
   *[other] { $count } possible duplicates – review
 }
azcontacts-list-and-files = List and files
azcontacts-sort-by = Sort by
azcontacts-export-as = Export as
azcontacts-files-note = Every contact is one vCard file in { $folder }. { $count ->
    [one] 1 pair marked as not duplicates.
   *[other] { $count } pairs marked as not duplicates.
 }
azcontacts-nothing-to-export = No contacts to export.
azcontacts-exporting = { $count ->
    [one] Exporting 1 contact to { $path }
   *[other] Exporting { $count } contacts to { $path }
 }
azcontacts-imported-group = Imported
azcontacts-exported = Exported to { $path }
azcontacts-both-kept = { $name } was changed on another device too. Both versions are kept: see Duplicates.
azcontacts-both-kept-some = A contact was changed on another device too. Both versions are kept: see Duplicates.
azcontacts-not-written = { $count ->
    [one] 1 file could not be written - see the log
   *[other] { $count } files could not be written - see the log
 }
azcontacts-not-written-close = { $count ->
    [one] 1 file could not be written. Close the window again to quit without it.
   *[other] { $count } files could not be written. Close the window again to quit without them.
 }
azcontacts-copied-vcard = Copied { $name } as vCard { $version }
azcontacts-deleted = Deleted { $name }
azcontacts-choose-photo = Choose a photo
azcontacts-reading-file = Reading { $path }
azcontacts-photo-done = Photo set
azcontacts-photo-too-large = That picture is larger than 2 MB.
azcontacts-imported = { $count ->
    [one] Imported 1 contact
   *[other] Imported { $count } contacts
 }
azcontacts-merged = Merged into { $name }

## The frame: the tabs, the sidebar, the ribbon, the Preview

azcontacts-tab-file = File
azcontacts-tab-home = Home
azcontacts-tab-share = Share
azcontacts-tab-view = View
azcontacts-address-books = Address books
azcontacts-recently-added = Recently added
azcontacts-help = Help
azcontacts-status-duplicates-label = Duplicates
azcontacts-preview-title = Contact
azcontacts-file-detail = File
azcontacts-group-new = New
azcontacts-group-contact = Contact
azcontacts-group-reach = Reach
azcontacts-group-manage = Manage
azcontacts-group-share = Share
azcontacts-group-export = Export
azcontacts-group-print = Print
azcontacts-group-sort = Sort by
azcontacts-group-layout = Layout
azcontacts-cmd-call = Call
azcontacts-cmd-merge = Merge duplicates
azcontacts-cmd-share = Share
azcontacts-cmd-export-contact = Export contact
azcontacts-cmd-export-list = Export list
azcontacts-cmd-print-contact = Print contact
azcontacts-cmd-print-list = Print list
azcontacts-cmd-preview = Preview
azcontacts-cmd-sidebar = Sidebar
azcontacts-shortcuts = Keyboard shortcuts
azcontacts-about = About AzContacts
azcontacts-close = Close
azcontacts-shortcut-print = Print the contact
azcontacts-call-number = Call { $number }
azcontacts-mail-address = Write to { $address }
azcontacts-favorite-add = Add to favorites
azcontacts-favorite-remove = Remove from favorites
azcontacts-select-first = Select a contact first.
azcontacts-no-phone = This contact has no phone number.
azcontacts-no-email = This contact has no email address.
azcontacts-link-failed = The link could not be opened.
azcontacts-nothing-to-print = No contacts to print.
azcontacts-print-failed = Could not create PDF.
azcontacts-list-more = { $count ->
    [one] 1 more contact is not listed: search, or pick a group.
   *[other] { $count } more contacts are not listed: search, or pick a group.
 }
azcontacts-arrive-not-contacts = { $count ->
    [one] { $name } is not a contacts file (.vcf, .vcard or .csv).
   *[other] { $count } files are not contacts files (.vcf, .vcard or .csv), the first is { $name }.
 }
azcontacts-arrive-left-out =
    { $count ->
    [one] 1 additional contacts file was skipped: only one file can open at a time.
       *[other] { $count } additional contacts files were skipped: only one file can open at a time.
     }
azcontacts-remove-phone = Remove this phone number
azcontacts-remove-email = Remove this email address
azcontacts-remove-address = Remove this address
azcontacts-remove-field = Remove this field
azcontacts-merge-previous = Previous pair
azcontacts-merge-next = Next pair
azcontacts-share-failed = Sharing failed: { $why }
azcontacts-bar-call = Call
azcontacts-bar-share = Share the contact
azcontacts-bar-export-contact = Export the contact as a vCard file
azcontacts-bar-export-list = Export the list as a vCard file
azcontacts-bar-print-contact = Print the contact's card
azcontacts-bar-print-list = Print the list
azcontacts-bar-sort = Sort the list
azcontacts-bar-preview = Show or hide the Preview
azcontacts-bar-sidebar = Show or hide the sidebar
azcontacts-bar-number = Say the place in the list, 1 for the first.
azcontacts-bar-sort-word = Sort by first or last.
azcontacts-bar-unknown = Unknown command
azcontacts-bar-needs-contact = Select a contact first.
azcontacts-shortcut-bar = Search the contacts, or type / for a command

## Address books on a server (server_book.rs)

azcontacts-category-accounts = Accounts
azcontacts-this-device = This device
azcontacts-address-book = Address book
azcontacts-server-read-only = This address book is read only.
azcontacts-server-unreadable = This contact cannot be changed here.
azcontacts-server-both-kept = The contact was changed on the server too. Both versions were kept.

# AzNotes' words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzNotes

aznotes-about-summary = Notes as plain Markdown files, with folders, tags, pinning, search, version history and a rich-text editor.
aznotes-notes = Notes
aznotes-shortcut-panes-group = Panes
aznotes-new-note = New page
aznotes-shortcut-palette = Search and commands
aznotes-shortcut-save = Save and keep version
aznotes-shortcut-pin = Pin or unpin page
aznotes-version-history = Version history
aznotes-shortcut-escape = Close dialog or history
aznotes-link = Link
aznotes-shortcut-panes = Next / previous pane
aznotes-status-edited = Edited
aznotes-status-saving = Saving...
aznotes-status-saved = Saved
aznotes-status-not-saved = Not saved: { $why }
aznotes-untitled = Untitled
aznotes-all-notes = All pages
aznotes-pinned = Pinned
aznotes-trash = Trash
aznotes-sort-modified = Date modified
aznotes-sort-created = Date created
aznotes-sort-a-on-top = A on top
aznotes-sort-z-on-top = Z on top
aznotes-sort-newest = Newest on top
aznotes-sort-oldest = Oldest on top
aznotes-previous-7-days = Previous 7 days
aznotes-previous-30-days = Previous 30 days
aznotes-words = { $count ->
    [one] 1 word
   *[other] { $count } words
 }
aznotes-checked = { $done } of { $total } done
aznotes-notebook-dot = a notebook name cannot start with a dot
aznotes-notebook-backslash = a notebook name cannot contain \ or a control character
aznotes-notebook-assets = "assets" is the name of a page's image folder
aznotes-notebook-no-name = the notebook needs a name
aznotes-notebook-too-long = a notebook name can have at most 80 characters
aznotes-notebook-too-deep = notebooks can be nested at most 8 levels deep
aznotes-text-small = Small
aznotes-text-medium = Medium
aznotes-text-large = Large
aznotes-restore = Restore
aznotes-delete-forever = Delete forever
aznotes-read-folder-again = Reload folder
aznotes-restore-version = Restore this version
aznotes-title = Title
aznotes-notebook-name = Notebook name
aznotes-new-notebook = New notebook
aznotes-settings = Settings
aznotes-link-address = Link address
aznotes-loading-notes = Loading the pages
aznotes-no-note-open = No page open
aznotes-notebooks = Notebooks
aznotes-tags = Tags
aznotes-about-aznotes = About AzNotes
aznotes-note-trash = This page is in the Trash.
aznotes-name-path-notebook-inside = Work/Ideas creates a notebook inside another.
aznotes-loading-versions = Loading versions...
aznotes-no-versions-yet-aznotes = No versions yet
aznotes-changes-from-version-now = Changes from this version to now
aznotes-no-changes = No changes
aznotes-type-1-at-start = Type # , ## , ### , - , 1. , [ ] , > or ``` at the start of a line to make it a heading, a list item, a check item, a quote or a code block.
aznotes-search = Search pages
aznotes-no-notes = No pages yet
aznotes-unpin = Unpin
aznotes-pin = Pin
aznotes-export-pdf = Export as PDF
aznotes-export-markdown = Export as Markdown
aznotes-export-text = Export as plain text
aznotes-move-to-trash = Move to Trash
aznotes-create = Create
aznotes-link-no-selection = Without selected text, the address itself becomes the link.
aznotes-link-selection = The selected text links to this address.
aznotes-open = Open
aznotes-remove-link = Remove link
aznotes-delete-forever-what = "{ $title }" is deleted with its images and versions. This cannot be undone.
aznotes-delete-forever-ask = Delete forever?
aznotes-palette-shortcuts = Keyboard shortcuts
aznotes-text-size = Text size
aznotes-category-editor = Editor
aznotes-category-storage = Storage
aznotes-save-after = Save after
aznotes-keep-version = Keep version
aznotes-every-save = Every save
aznotes-every-5-minutes = Every 5 minutes
aznotes-every-15-minutes = Every 15 minutes
aznotes-every-hour = Every hour
aznotes-markdown-shortcuts = Markdown shortcuts
aznotes-files = Files
aznotes-notes-folder = Notes folder: { $folder }
aznotes-about-counts = { $summary } { $notes } pages in { $notebooks } notebooks, { $pinned } pinned, { $trash } in the Trash.
aznotes-history = History
aznotes-close-history = Close history
aznotes-loading-version = Loading the version...
aznotes-choose-version = Choose a version first.
aznotes-changed-on-disk = "{ $title }" was also changed elsewhere. That text is in the version history.
aznotes-close-not-saved = Not saved: { $why }. Close the window again to quit without saving.
aznotes-delete-failed = The page could not be deleted: { $why }
aznotes-write-failed = { $what } could not be written: { $why }
aznotes-note-text = Page text

## The notebook frame (the sidebar, the ribbon, the location, the page)

aznotes-new-page = New page
aznotes-page-placeholder = Start writing
aznotes-search-pages = Search pages
aznotes-tab-file = File
aznotes-tab-home = Home
aznotes-tab-insert = Insert
aznotes-tab-view = View
aznotes-group-page = Page
aznotes-move-page = Move to...
aznotes-pin-page = Pin page
aznotes-unpin-page = Unpin page
aznotes-group-insert = Insert
aznotes-group-pages = Pages
aznotes-group-text-size = Text size
aznotes-group-window = Window
aznotes-sidebar = Sidebar
aznotes-page-info = Page info
aznotes-page-tags = Page tags
aznotes-page-links = Links on this page
aznotes-info-edited = Edited
aznotes-info-created = Created
aznotes-info-in = In
aznotes-info-size = Length
aznotes-info-pinned = Pinned
aznotes-info-trash = In the Trash
aznotes-yes = Yes
aznotes-no-tags = No tags. Type #tag in the text to add one.
aznotes-no-links = No links on this page.
aznotes-more-links = { $count } more links
aznotes-pages-search = Results for "{ $query }"
aznotes-pages-all = All pages
aznotes-pages-pinned = Pinned pages
aznotes-pages-trash = Pages in the Trash
aznotes-pages-in = Pages in { $name }
aznotes-pages-tagged = Pages tagged #{ $tag }
aznotes-no-pages = No pages
aznotes-more-pages = { $count } more pages
aznotes-help = Keyboard shortcuts
aznotes-notebooks-pages = Notebooks and pages
aznotes-file-sheet = File
aznotes-close = Close
aznotes-status-pages = { $count ->
    [one] 1 page
   *[other] { $count } pages
 }
aznotes-exported-to = Exported to { $path }
aznotes-pdf-failed = The PDF could not be created.
aznotes-export-failed = The export could not be written: { $why }
aznotes-open-file = Import file
aznotes-open-dialog = Open Markdown or text file
aznotes-open-failed = No file was opened: { $why }
aznotes-opened = { $count ->
    [one] 1 page opened
   *[other] { $count } pages opened
 }
aznotes-open-left-out =
    { $count ->
    [one] 1 additional file was skipped (at most { $limit } can open at once)
       *[other] { $count } additional files were skipped (at most { $limit } can open at once)
     }
aznotes-shared-text = Shared text
aznotes-share-failed = The share sheet could not be shown: { $why }
aznotes-new-notebook-inside = New notebook inside
aznotes-rename-notebook = Rename notebook
aznotes-rename-notebook-hint = Work/Ideas moves the notebook with its pages.
aznotes-rename = Rename
aznotes-trash-notebook = Move notebook to Trash
aznotes-trash-notebook-what = { $count ->
    [one] The notebook "{ $name }" and its page go to the Trash. You can restore the page from there.
   *[other] The notebook "{ $name }" and its { $count } pages go to the Trash. You can restore the pages from there.
 }
aznotes-notebook-inside-itself = A notebook cannot move into itself.
aznotes-notebook-exists = A notebook with this name exists. Choose another name.
aznotes-notebook-saving = Pages are being saved. Try again in a moment.
aznotes-notebook-renamed = The notebook is now { $name }.
aznotes-notebook-trashed = { $count ->
    [one] One page moved to the Trash.
   *[other] { $count } pages moved to the Trash.
 }
aznotes-notebook-removed = Notebook removed
aznotes-move-failed = The notebook could not be moved: { $why }
aznotes-cmd-open = Open page
aznotes-cmd-show = Show section
aznotes-cmd-sort = Sort pages
aznotes-cmd-theme = Theme
aznotes-cmd-mode = Mode
aznotes-cmd-no-notebook = No notebook has this name.
aznotes-cmd-no-page = No page with this title.
aznotes-cmd-no-section = Enter all, pinned, trash, a notebook or a #tag.
aznotes-cmd-sort-key = Enter modified, created or title.
aznotes-cmd-theme-name = Enter flat or flora.
aznotes-cmd-mode-name = Enter light, dark or system.
aznotes-cmd-unknown = Unknown command
aznotes-cmd-needs-notebook = Show a notebook first.
aznotes-cmd-needs-trashed = The page is not in the Trash.

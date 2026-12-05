# AzNotes' words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzNotes

aznotes-about-summary = Notes as plain Markdown files, with folders, tags, pinning, search, version history and a rich-text editor.
aznotes-category-editor = Editor
aznotes-category-storage = Storage
aznotes-notes = Notes
aznotes-shortcut-editing = Editing
aznotes-shortcut-panes-group = Panes
aznotes-new-note = New note
aznotes-shortcut-palette = Command palette
aznotes-shortcut-save = Save now (and keep a version)
aznotes-shortcut-pin = Pin or unpin the note
aznotes-version-history = Version history
aznotes-shortcut-escape = Close a sheet, leave the history
aznotes-shortcut-undo = Undo / redo
aznotes-shortcut-bold = Bold / italic / underline
aznotes-strikethrough = Strikethrough
aznotes-inline-code = Inline code
aznotes-link = Link
aznotes-shortcut-styles = Paragraph / heading 1-3
aznotes-shortcut-lists = Numbered / bulleted / check list
aznotes-shortcut-tick = Tick a check item
aznotes-shortcut-indent = Indent / outdent a list item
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
aznotes-notebook-dot = a folder name cannot start with a dot
aznotes-notebook-backslash = a folder name cannot hold a backslash or a control character
aznotes-notebook-assets = "assets" is the name of a note's image folder
aznotes-notebook-no-name = the folder needs a name
aznotes-notebook-too-long = a folder name can have at most 80 characters
aznotes-notebook-too-deep = notebooks can be nested at most 8 levels deep
aznotes-text-small = Small
aznotes-text-medium = Medium
aznotes-text-large = Large
aznotes-restore = Restore
aznotes-delete-forever = Delete forever
aznotes-read-folder-again = Read the folder again
aznotes-back-note = Back to the note
aznotes-restore-version = Restore this version
aznotes-title = Title
aznotes-add-tag = Add tag
aznotes-notebook-name = Notebook name
aznotes-open-note-move-run = Open a note, move it, run a command
aznotes-new-notebook = New notebook
aznotes-settings = Settings
aznotes-link-address = Link address
aznotes-loading-notes = Loading notes
aznotes-no-note-open = No page open
aznotes-choose-note-list-start = Choose a note in the list, or start a new one.
aznotes-back-notes = Back to notes
aznotes-notebooks = Notebooks
aznotes-tags = Tags
aznotes-notebooks-tags = Folders and tags
aznotes-about-aznotes = About AzNotes
aznotes-library = Library
aznotes-note-trash = This page is in the Trash.
aznotes-name-path-notebook-inside = A name, or a path for a section inside a notebook (Work/Ideas).
aznotes-loading-versions = Loading versions...
aznotes-no-versions-yet-aznotes = No versions yet: AzNotes keeps one per save, at most every few minutes while you type.
aznotes-changes-from-version-now = Changes from this version to now
aznotes-no-changes = No changes.
aznotes-type-1-at-start = Type # , ## , ### , - , 1. , [ ] , > or ``` at the start of a line to make it a heading, a list item, a check item, a quote or a code block.
aznotes-status-notes = { $count ->
    [one] 1 note
   *[other] { $count } notes
 }
aznotes-all-notes-count = All notes ({ $count })
aznotes-pinned-count = Pinned ({ $count })
aznotes-trash-count = Trash ({ $count })
aznotes-search = Search pages
aznotes-arrange-by = Arrange by:
aznotes-nothing-matches = Nothing matches
aznotes-nothing-matches-what = No note holds "{ $query }" in { $scope }.
aznotes-trash-empty = The Trash is empty
aznotes-trash-empty-what = Deleted notes wait here.
aznotes-no-notes = No notes yet
aznotes-no-notes-what = Notes are Markdown files in your AzNotes folder.
aznotes-no-notes-in = No notes in { $scope }
aznotes-tool-heading-1 = Heading 1
aznotes-tool-heading-2 = Heading 2
aznotes-tool-heading-3 = Heading 3
aznotes-tool-bold = Bold
aznotes-tool-italic = Italic
aznotes-tool-underline = Underline
aznotes-tool-bullets = Bulleted list
aznotes-tool-numbers = Numbered list
aznotes-tool-checklist = Checklist
aznotes-tool-outdent = Outdent
aznotes-tool-indent = Indent
aznotes-tool-quote = Quote
aznotes-tool-code-block = Code block
aznotes-tool-rule = Horizontal rule
aznotes-formatting = Formatting
aznotes-edited-at = Edited { $when } · { $place }
aznotes-unpin = Unpin
aznotes-pin = Pin
aznotes-export-pdf = Export as PDF
aznotes-export-markdown = Export as Markdown
aznotes-export-text = Export as plain text
aznotes-move-to-trash = Move to Trash
aznotes-create = Create
aznotes-link-no-selection = Nothing is selected: the link is added as its own text.
aznotes-link-selection = The selected text links to this address.
aznotes-open = Open
aznotes-remove-link = Remove link
aznotes-delete-forever-what = "{ $title }" is deleted for good: its file, its images and its versions.
aznotes-delete-forever-ask = Delete forever?
aznotes-unpin-note = Unpin note
aznotes-pin-note = Pin note
aznotes-palette-note = Note
aznotes-palette-move-to = Move to { $path }
aznotes-palette-move = Move
aznotes-palette-show-all = Show all notes
aznotes-palette-go = Go
aznotes-palette-show-pinned = Show pinned notes
aznotes-palette-show-trash = Show the Trash
aznotes-palette-show = Show { $what }
aznotes-palette-app = App
aznotes-palette-shortcuts = Keyboard shortcuts
aznotes-palette-theme-flat = Theme: Flat
aznotes-palette-theme-flora = Theme: Flora
aznotes-palette-mode-light = Mode: Light
aznotes-palette-mode-dark = Mode: Dark
aznotes-palette-mode-system = Mode: Follow the system
aznotes-text-size = Text size
aznotes-save-after = Save after a pause of
aznotes-keep-version = Keep a version
aznotes-every-save = Every save
aznotes-every-5-minutes = Every 5 minutes
aznotes-every-15-minutes = Every 15 minutes
aznotes-every-hour = Every hour
aznotes-markdown-shortcuts = Markdown shortcuts
aznotes-files = Files
aznotes-notes-folder = Notes folder: { $folder }
aznotes-every-note-file = Every note is a Markdown file, notes/<notebook>/<id>.md, with its title, tags, pin and dates in a front matter; its images sit in notes/<notebook>/<id>/assets/, its versions in notes/.history/<id>/, deleted notes in notes/.trash/. Edit them with any editor: AzNotes reads them again when its window gets the focus.
aznotes-about-counts = { $summary } { $notes } notes in { $notebooks } folders, { $pinned } pinned, { $trash } in the Trash.
aznotes-history-of = History: { $title }
aznotes-no-text = No text
aznotes-loading-version = Loading the version...
aznotes-choose-version = Choose a version on the left.
aznotes-changed-on-disk = "{ $title }" changed on disk; your edits are kept and will be saved over it.
aznotes-delete-failed = The note could not be deleted: { $why }
aznotes-write-failed = { $what } could not be written: { $why }
aznotes-note-text = Note text

## The notebook frame (the sidebar, the ribbon, the location, the page)

aznotes-new-page = New page
aznotes-choose-page = Choose a page in the sidebar, or start a new one.
aznotes-page-placeholder = Start writing...
aznotes-search-pages = Search pages
aznotes-tab-file = File
aznotes-tab-home = Home
aznotes-tab-insert = Insert
aznotes-tab-view = View
aznotes-group-page = Page
aznotes-move-page = Move to...
aznotes-pin-page = Pin page
aznotes-group-undo = Undo
aznotes-undo = Undo
aznotes-redo = Redo
aznotes-group-format = Format
aznotes-group-styles = Styles
aznotes-group-lists = Lists
aznotes-group-insert = Insert
aznotes-group-pages = Pages
aznotes-group-text-size = Text size
aznotes-group-window = Window
aznotes-sidebar = Sidebar
aznotes-page-info = Page info
aznotes-page-tags = Tags of this page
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
aznotes-status-save = Save state
aznotes-file-sheet = File
aznotes-close = Close
aznotes-move-prefix = Move to
aznotes-status-pages = { $count ->
    [one] 1 page
   *[other] { $count } pages
 }
aznotes-exported-to = Exported to { $path }
aznotes-export-failed = The export could not be written: { $why }
aznotes-open-file = Import a file
aznotes-open-dialog = Open a Markdown or text file
aznotes-open-failed = No file was opened: { $why }
aznotes-opened = { $count ->
    [one] 1 page opened
   *[other] { $count } pages opened
 }
aznotes-open-left-out = { $count ->
    [one] 1 more file was left out (at most { $limit } at once)
   *[other] { $count } more files were left out (at most { $limit } at once)
 }
aznotes-shared-text = Shared text
aznotes-share-failed = The share sheet could not be shown: { $why }
aznotes-new-notebook-inside = New notebook inside
aznotes-rename-notebook = Rename notebook
aznotes-rename-notebook-hint = The new name, or a new path (Work/Ideas) to move the notebook with its pages.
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
aznotes-notebook-removed = The notebook is removed.
aznotes-move-failed = The notebook could not be moved: { $why }
aznotes-palette-new-notebook-inside = New notebook inside "{ $path }"
aznotes-palette-rename-notebook = Rename notebook "{ $path }"
aznotes-palette-trash-notebook = Move notebook "{ $path }" to Trash

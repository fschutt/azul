# AzCode's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## AzCode

azcode-not-a-folder = { $path } is not a folder AzCode can open.
azcode-about-summary = A code editor: the explorer, tabs, syntax colours, find and replace, search in the folder, a terminal, go to line, files of a million lines. Your folders are edited in place; the sample lives in your data folder.
azcode-menu-file = File
azcode-shortcut-window = Window
azcode-action-find = Find
azcode-shortcut-editing = Editing
azcode-shortcut-moving = Moving
azcode-action-explorer = Explorer
azcode-shortcut-open-folder = Open a folder
azcode-shortcut-close-folder = Close the folder
azcode-shortcut-quick-open = Quick open a file of the folder
azcode-shortcut-save = Save every changed file
azcode-shortcut-close-tab = Close the tab
azcode-shortcut-palette = The command palette
azcode-shortcut-side-bar = Show / hide the side bar
azcode-shortcut-explorer = The explorer
azcode-shortcut-source-control = The source control view
azcode-shortcut-run = The run view
azcode-shortcut-problems = Show / hide the problems
azcode-shortcut-output = Show / hide the output
azcode-shortcut-terminal = Show / hide the terminal
azcode-shortcut-new-terminal = A new terminal
azcode-shortcut-find-in-files = Search the folder's files
azcode-shortcut-find = Find in the file
azcode-shortcut-replace = Replace in the file
azcode-shortcut-next-match = Next / previous match
azcode-shortcut-go-to-line = Go to line
azcode-shortcut-undo = Undo / redo
azcode-shortcut-select-word = Select the word, then its next occurrence
azcode-shortcut-cursor = Another cursor
azcode-shortcut-indent = Indent / outdent the selected lines
azcode-shortcut-clipboard = Cut / copy / paste (a whole line without a selection)
azcode-shortcut-file-ends = To the start / end of the file
azcode-shortcut-words = By words
azcode-shortcut-tree = Move in the tree, close / open a folder, open a file
azcode-shortcut-escape = Close the palette, the find bar, the go-to bar
azcode-action-open-folder = Open Folder...
azcode-action-open-file = Open File...
azcode-action-open-sample = Open the Sample Workspace
azcode-action-save-all = Save All
azcode-action-close-editor = Close Editor
azcode-action-close-folder = Close Folder
azcode-action-undo = Undo
azcode-action-redo = Redo
azcode-action-replace = Replace
azcode-action-find-in-files = Find in Files
azcode-action-command-palette = Command Palette...
azcode-action-toggle-side-bar = Toggle Side Bar
azcode-action-terminal = Terminal
azcode-action-quick-open = Go to File...
azcode-action-go-to-line = Go to Line...
azcode-action-new-terminal = New Terminal
azcode-action-kill-terminal = Kill Terminal
azcode-action-refresh-explorer = Refresh Explorer
azcode-action-collapse-folders = Collapse Folders in Explorer
azcode-action-settings = Settings
azcode-action-keyboard-shortcuts = Keyboard Shortcuts
azcode-action-about = About AzCode
azcode-menu-edit = Edit
azcode-category-search = Search
azcode-menu-view = View
azcode-menu-go = Go
azcode-category-preferences = Preferences
azcode-menu-help = Help
azcode-no-recent = No Recent Folders
azcode-open-recent = Open Recent
azcode-quick-open-placeholder = Search files by name (type > for the commands)
azcode-quick-open-listing = Listing the folder's files...
azcode-palette-placeholder = Type the name of a command to run
azcode-activity-bar = Activity bar
azcode-editor = Editor
azcode-open-place = Open { $folder }
azcode-unsaved-changes = Unsaved changes
azcode-close-tab = Close { $name }
azcode-welcome-open-folder = Open Folder
azcode-welcome-quick-open = Quick Open a File
azcode-welcome-palette = Command Palette
azcode-welcome-toggle-terminal = Toggle Terminal
azcode-welcome-save = Save
azcode-welcome-close-tab = Close the Tab
azcode-welcome-side-bar = Show / Hide the Side Bar
azcode-welcome-find = Find in the File
azcode-welcome-go-to-line = Go to Line
azcode-welcome-every-shortcut = Every Shortcut
azcode-welcome-what = A code editor on azul
azcode-welcome-start = Start
azcode-welcome-sample = Open the sample workspace
azcode-welcome-recent = Recent
azcode-welcome-shortcuts = Keyboard shortcuts
azcode-find-none = No results
azcode-find-of = { $match } of { $count }
azcode-find-results = { $count ->
    [one] 1 result
   *[other] { $count } results
 }
azcode-find-results-title = Results
azcode-find-previous = Previous
azcode-find-next = Next
azcode-match-case = Match case
azcode-word = Word
azcode-whole-word = Whole word
azcode-replace-with = Replace with
azcode-replace-all = Replace all
azcode-go-to-placeholder = line or line:column
azcode-status-terminals = Terminal ({ $count })
azcode-status-spaces = Spaces: { $count }
azcode-status-saving = Saving
azcode-replaced = Replaced { $count }
azcode-not-a-line = "{ $typed }" is not a line
azcode-files-of = Files of { $folder }
azcode-row-open-folder = , open folder
azcode-row-folder = , folder
azcode-no-folder = You have not yet opened a folder.
azcode-no-folder-what = Or press { $open }, or start AzCode with a folder: AzCode ~/my-project. Its files open in the editor; quick open ({ $quick }) finds them by name.
azcode-search-folder = Search the folder
azcode-search-no-folder = Open a folder to search its files.
azcode-search-results = Search results
azcode-terminal-failed = The terminal could not be started: { $why }
azcode-close-panel = Close Panel
azcode-shell-ended = The shell has ended. New Terminal starts another.
azcode-status-caret = Ln { $line }, Col { $column }
azcode-searching = Searching...
azcode-no-results-found = No results found.
azcode-search-summary = { $hits ->
    [one] 1 result
   *[other] { $hits } results
 } in { $files ->
    [one] 1 file
   *[other] { $files } files
 }
azcode-search-summary-first = { $hits ->
    [one] 1 result
   *[other] { $hits } results
 } in { $files ->
    [one] 1 file
   *[other] { $files } files
 } (the first ones)
azcode-save-first = Save the open files first ({ $keys }).
azcode-folder-gone = { $folder } is not there any more.
azcode-dialog-open-folder = Open a folder
azcode-dialog-open-file = Open a file
azcode-not-a-file = { $path } is not a file AzCode can open.
azcode-tab-unsaved = { $name } has unsaved changes: save it first ({ $keys }).
azcode-quick-open-no-folder = Open a folder first ({ $keys }): quick open searches its files.
azcode-chord-unknown = The key combination ({ $keys }, ...) is not a command.
azcode-chord-waiting = ({ $keys }) was pressed. Waiting for the second key of the chord...
azcode-folder-unlisted = { $folder } could not be listed: { $why }
azcode-file-unread = { $file } could not be read: { $why }
azcode-file-unsaved = { $file } could not be saved: { $why }
azcode-index-failed = The folder's files could not be listed: { $why }
azcode-index-first = Quick open searches the first { $count } files of the folder.
azcode-search-failed = The folder could not be searched: { $why }
azcode-sample-failed = The sample could not be written: { $why }

## Source control, run, the panel, the phone

azcode-action-git = Source Control
azcode-action-refresh-git = Refresh the changes
azcode-action-run = Run
azcode-change-added = added
azcode-change-conflicted = in conflict
azcode-change-copied = copied
azcode-change-deleted = deleted
azcode-change-modified = modified
azcode-change-renamed = renamed
azcode-change-untracked = untracked
azcode-close-drawer = Close the side bar
azcode-open-drawer = Open the side bar
azcode-drawer = Explorer, search, source control and run
azcode-find-close = Close find
azcode-goto-close = Close go to line
azcode-git-changes = { $count ->
    [one] 1 change
   *[other] { $count } changes
 }
azcode-git-clean = No changes.
azcode-git-loading = Reading the changes...
azcode-git-more = ... and { $count } more
azcode-git-no-folder = Open a folder to see its changes.
azcode-git-no-repository = This folder is not a git repository.
azcode-git-staged = Staged Changes ({ $count })
azcode-git-unavailable = Source control needs git, which this device does not have.
azcode-git-unstaged = Changes ({ $count })
azcode-key-back-tab = Outdent
azcode-key-braces = Curly braces
azcode-key-brackets = Square brackets
azcode-key-colon = Colon
azcode-key-down = Cursor down
azcode-key-equals = Equals sign
azcode-key-left = Cursor left
azcode-key-parentheses = Parentheses
azcode-key-quotes = Quotation marks
azcode-key-right = Cursor right
azcode-key-row = Keys for code
azcode-key-semicolon = Semicolon
azcode-key-tab = Tab
azcode-key-up = Cursor up
azcode-no-output = Nothing has been said yet.
azcode-no-problems = No problems have been detected in the workspace.
azcode-opened-file = Opened { $file }
azcode-opened-folder = Opened the folder { $folder }
azcode-panel-clear = Clear
azcode-panel-output = Output
azcode-panel-problems = Problems
azcode-ran-task = Ran { $command }
azcode-result-file = { $file }, { $count ->
    [one] 1 match
   *[other] { $count } matches
 }
azcode-result-hit = Line { $line }: { $preview }
azcode-run-loading = Looking for what can be run...
azcode-run-no-folder = Open a folder to see what can be run in it.
azcode-run-no-terminal = Tasks run in the terminal, which this device does not have.
azcode-run-none = Nothing to run: the folder has no Cargo.toml, package.json or Makefile with tasks.
azcode-run-task = Run { $command }
azcode-saved-file = Saved { $file }
azcode-searched = Searched for “{ $query }”: { $hits ->
    [one] 1 result
   *[other] { $hits } results
 } in { $files ->
    [one] 1 file
   *[other] { $files } files
 }
azcode-severity-error = Error
azcode-severity-info = Information
azcode-severity-warning = Warning
azcode-sheet = Panel
azcode-sheet-grip = Resize the panel
azcode-shell-tab = Terminal { $number }: { $title }
azcode-status-problems = Problems { $count }
azcode-task-cargo = Cargo
azcode-task-group = { $source } ({ $file })
azcode-task-make = Make targets
azcode-task-npm = npm scripts
azcode-terminal-started = Started terminal { $number } in { $folder }
azcode-panel-dropped = { $count } older entries are no longer kept.
azcode-tasks-capped = At most { $count } tasks of { $file } are listed.
azcode-terminal-unavailable = This device cannot start a terminal: its system does not let apps start other programs.

# The keys: the Emacs-style preset, the text commands, the user's keymap file.
azcode-keymap-standard = VSCode
azcode-keymap-emacs = Emacs (fschutt)
azcode-category-keyboard = Keyboard
azcode-setting-keymap = Keys
azcode-setting-meta = Meta key on a Mac
azcode-setting-meta-command = Command
azcode-setting-meta-option = Option
azcode-setting-untabify = Clear tabs from a file when it is saved
azcode-setting-on = On
azcode-setting-off = Off
azcode-keymap-file-note = Your own keys are in the file keymap.json (Open Keymap File in the command palette). A chord given there changes its command; an empty command takes the chord away.
azcode-keys-editor-key = Key of the editor
azcode-keys-more = The rest of the keys are not listed here.
azcode-keys-waiting = { $keys } was pressed. Waiting for the next key...
azcode-keys-unknown = { $keys } is not bound to a command.
azcode-keys-no-command = The keymap names a command that does not exist: { $command }
azcode-clipboard-cut = The text is longer than { $limit } MB. The clipboard has the first part.
azcode-mark-set = Mark set
azcode-mark-none = No mark is set
azcode-keymap-file-large = The keys file { $path } is larger than { $limit } KB. It is not read.
azcode-keymap-file-bad = The keys file { $path } cannot be used: { $why }
azcode-keymap-reloaded = Your keys were read again: { $count } bindings.
azcode-keymap-now = The keys are now: { $name }
azcode-action-set-mark = Set Mark
azcode-action-exchange-mark = Swap Caret and Mark
azcode-action-copy = Copy
azcode-action-kill-region = Cut
azcode-action-revert-file = Revert File from Disk
azcode-action-use-keymap-standard = Keys: VSCode
azcode-action-use-keymap-emacs = Keys: Emacs (fschutt)
azcode-action-reload-keymap = Read Keymap File Again
azcode-action-open-keymap-file = Open Keymap File
azcode-text-char-left = Character Left
azcode-text-char-right = Character Right
azcode-text-line-up = Line Up
azcode-text-line-down = Line Down
azcode-text-line-start = Start of Line
azcode-text-line-end = End of Line
azcode-text-buffer-start = Start of File
azcode-text-buffer-end = End of File
azcode-text-blank-line-up = Blank Line Up
azcode-text-blank-line-down = Blank Line Down
azcode-text-word-left = Word Left
azcode-text-word-right = Word Right
azcode-text-select-line = Select Line
azcode-text-select-all = Select All
azcode-text-duplicate-line = Duplicate Line
azcode-text-kill-word = Delete Word After
azcode-text-kill-word-back = Delete Word Before
azcode-text-kill-line = Delete to End of Line
azcode-text-upcase-word = Word to Upper Case
azcode-text-downcase-word = Word to Lower Case
azcode-text-capitalize-word = Capitalize Word
azcode-text-move-line-up = Move Line Up
azcode-text-move-line-down = Move Line Down
azcode-text-toggle-comment = Toggle Comment
azcode-text-fill-paragraph = Fill Paragraph
azcode-text-reindent = Indent Line
azcode-panel-compile = Compile
azcode-category-compile = Compile
azcode-compile-stop = Stop the Run
azcode-compile-empty = Nothing has run yet. Start a tool with the palette or its keys.
azcode-compile-running = { $command } runs in { $folder }
azcode-compile-failed = The tool did not start: { $why }
azcode-compile-ok = { $command } is done: { $errors } errors, { $warnings } warnings.
azcode-compile-errors = { $command } ended with a failure: { $errors } errors, { $warnings } warnings.
azcode-compile-stopped = { $command } was stopped: { $errors } errors, { $warnings } warnings.
azcode-compile-here = { $number } of { $count }: { $file }:{ $line }
azcode-compile-started = Started: { $command }
azcode-compile-summary = { $command } ended: { $errors } errors, { $warnings } warnings.
azcode-compile-no-folder = Open a folder or a file first. The tool needs a project.
azcode-compile-no-project = No { $marker } was found at or above { $where }.
azcode-compile-nothing-to-repeat = No tool has run yet.
azcode-compile-no-places = The run has no errors or warnings that name a place.
azcode-compile-no-more = There are no more places.
azcode-action-repeat-task = Repeat the Last Tool
azcode-action-first-error = First Error
azcode-action-previous-error = Previous Error
azcode-action-next-error = Next Error
azcode-tool-cargo-check = Cargo: Check
azcode-tool-cargo-build = Cargo: Build
azcode-tool-cargo-run = Cargo: Run
azcode-tool-cargo-test = Cargo: Test
azcode-tool-cargo-clippy = Cargo: Clippy
azcode-tool-cargo-fmt = Cargo: Format
azcode-tool-cargo-bench = Cargo: Benchmarks
azcode-tool-cargo-doc = Cargo: Documentation
azcode-tool-cargo-clean = Cargo: Clean
azcode-tool-cargo-update = Cargo: Update Dependencies
azcode-tool-go-build = Go: Build
azcode-tool-go-vet = Go: Vet
azcode-tool-go-test = Go: Test
azcode-tool-go-run = Go: Run
azcode-tool-go-lint = Go: Lint (golangci-lint)
azcode-tool-go-fmt = Go: Format
azcode-action-switch-buffer = Switch to Open File
azcode-buffers-placeholder = Go to an open file (the last used first)
azcode-category-editor = Editor
azcode-setting-format-on-save = Format on save
azcode-setting-format-note = A Rust file is formatted with rustfmt and a Go file with gofmt before it is saved. Format File does it at any time.
azcode-action-format-file = Format File
azcode-format-none = { $name } has no formatter. Rust files use rustfmt and Go files use gofmt.
azcode-format-too-large = { $name } is larger than { $limit } MB and is not formatted.
azcode-format-stale = { $name } changed while it was formatted. The formatted text was not used.
azcode-format-not-text = The formatter of { $name } did not write text.
azcode-format-failed = { $name } was not formatted: { $message }
azcode-format-missing = The formatter did not start: { $why }
azcode-format-timeout = The formatter of { $name } took too long and was stopped.
azcode-format-output-large = The formatter of { $name } wrote too much and was stopped.

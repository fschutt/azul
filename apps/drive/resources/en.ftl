# AzDrive's words. Every key the source names (`azdrive-...`) is here and in de.ftl
# (src/l10n_tests.rs). azcloud-kit's error table (`azlin-error-...`) and appkit's words
# (`kit-...`) are registered with these.

## The ribbon's tabs
azdrive-tab-home = Home

## The message bar over the content
azdrive-message-dismiss = Dismiss
azdrive-list-failed = Could not open this folder:
azdrive-transfer-failed = { $count ->
    [one] One item failed
   *[other] { $count } items failed
    }; “{ $name }”:

azdrive-transfer-left = { $count ->
        [one] The folder “{ $name }” was kept because it is not empty.
       *[other] { $count } folders (for example “{ $name }”) were kept because they are not empty.
    }
azdrive-transfer-git-settings = Settings and hooks of the git repository stay on the drive.
azdrive-transfer-unmarked = { $count ->
        [one] “{ $name }” opens without a security question, because the disk cannot store where it came from.
       *[other] { $count } files (for example “{ $name }”) open without a security question, because the disk cannot store where they came from.
    }

## The ribbon and the File menu
azdrive-file-about = About AzDrive
azdrive-file-azterm = AzTerm
azdrive-file-back-forward = Back and forward
azdrive-file-delete-history = Delete history
azdrive-file-everything = Everything
azdrive-file-help = Help
azdrive-file-new-window = Open new window
azdrive-file-recent-places = Recent places
azdrive-file-shortcuts = Keyboard shortcuts
azdrive-file-terminal = Terminal
azdrive-file-terminal-here = Open terminal here
azdrive-group-clipboard = Clipboard
azdrive-group-cloud = Cloud
azdrive-group-current-view = Current view
azdrive-group-layout = Layout
azdrive-group-location = Location
azdrive-group-network = Network
azdrive-group-new = New
azdrive-group-organize = Organize
azdrive-group-panes = Panes
azdrive-group-refine = Refine
azdrive-group-saved = Saved
azdrive-group-select = Select
azdrive-group-send = Send
azdrive-group-show-hide = Show/hide
azdrive-group-sync = Sync
azdrive-group-system = System
azdrive-ribbon-add-columns = Add columns
azdrive-ribbon-add-drive = Add drive
azdrive-ribbon-add-folder-drive = Add folder as drive
azdrive-ribbon-all-subfolders = All subfolders
azdrive-ribbon-close = Close
azdrive-ribbon-close-search = Close search
azdrive-ribbon-copy = Copy
azdrive-ribbon-copy-link = Copy link
azdrive-ribbon-copy-path = Copy path
azdrive-ribbon-copy-to = Copy to
azdrive-ribbon-current-folder = Current folder
azdrive-ribbon-cut = Cut
azdrive-ribbon-date-modified = Date modified
azdrive-ribbon-delete = Delete
azdrive-ribbon-details-pane = Details pane
azdrive-ribbon-download = Download
azdrive-ribbon-easy-access = Easy access
azdrive-ribbon-edit = Edit
azdrive-ribbon-email = Email
azdrive-ribbon-extensions = File name extensions
azdrive-ribbon-file-contents = File contents
azdrive-ribbon-fit-columns = Size all columns to fit
azdrive-ribbon-free-up-space = Free up space
azdrive-ribbon-group-by = Group by
azdrive-ribbon-hidden-items = Hidden items
azdrive-ribbon-hide-selected = Hide selected items
azdrive-ribbon-index-cloud = Index files in the cloud
azdrive-ribbon-index-drive = Index this drive
azdrive-ribbon-invert-selection = Invert selection
azdrive-ribbon-item-checkboxes = Item check boxes
azdrive-ribbon-keep-on-device = Keep on this device
azdrive-ribbon-kind = Kind
azdrive-ribbon-move-to = Move to
azdrive-ribbon-navigation-pane = Navigation pane
azdrive-ribbon-new-folder = New folder
azdrive-ribbon-new-item = New item
azdrive-ribbon-open = Open
azdrive-ribbon-open-file-location = Open file location
azdrive-ribbon-options = Options
azdrive-ribbon-paste = Paste
azdrive-ribbon-pause-sync = Pause syncing
azdrive-ribbon-preview-pane = Preview pane
azdrive-ribbon-print = Print
azdrive-ribbon-properties = Properties
azdrive-ribbon-refresh = Refresh
azdrive-ribbon-remove-drive = Remove drive
azdrive-ribbon-rename = Rename
azdrive-ribbon-resume-sync = Resume syncing
azdrive-ribbon-save-search = Save search
azdrive-ribbon-saved-searches = Saved searches
azdrive-ribbon-select-all = Select all
azdrive-ribbon-select-none = Select none
azdrive-ribbon-size = Size
azdrive-ribbon-skip-ignored = Skip ignored files
azdrive-ribbon-sort-by = Sort by
azdrive-ribbon-sync-now = Sync now
azdrive-ribbon-sync-with-folder = Sync with folder
azdrive-ribbon-unhide-selected = Unhide selected items
azdrive-ribbon-upload = Upload
azdrive-ribbon-zip = Zip
azdrive-tab-computer = Computer
azdrive-tab-file = File
azdrive-tab-search = Search
azdrive-tab-share = Share
azdrive-tab-view = View
azdrive-undo = Undo
azdrive-refine-chosen = { $name }: { $chosen }

## Commands, menus and their messages

azdrive-why-read-only = This drive is read-only: it is a database or a web server.
azdrive-why-open-folder = Open a folder first.
azdrive-why-open-and-select = Open a folder and select items first.
azdrive-why-select = Select one or more items first.
azdrive-why-pin-folder = Open a folder to pin it to Quick access.
azdrive-why-unpaid = This drive is read-only until it is paid: its files can still be read, copied and deleted.
azdrive-why-frozen = Azlin Storage set this drive to read-only for now; files can still be read, copied, and deleted.
azdrive-why-frozen-unknown = This drive is temporarily read-only; files can still be read and copied.
azdrive-why-lockdown = While a lockdown with the recovery code is pending, nothing on this drive can be changed.
azdrive-why-archived = This drive is locked: prove that it is yours and pay to get it back.
azdrive-why-banned = This drive is banned: its files can only be read and copied.
azdrive-why-closing = This drive is being closed: its files can be copied away until it is erased.
azdrive-why-moving = This drive is read-only while it is being moved. Its files can be changed and deleted again after the move.
azdrive-why-nothing-to-paste = Clipboard is empty: copy or cut something first.
azdrive-why-rename-one = Select exactly one item to rename.
azdrive-why-one-folder = Select one folder to open it in a new tab.
azdrive-why-open-result = Select a result to open.
azdrive-why-open-drive = Select a drive to open.
azdrive-why-open-pin = Select a pinned folder to open.
azdrive-why-open-item = Select an item to open.
azdrive-why-edit-folder = Only files can be edited, not folders.
azdrive-why-edit-one = Select one file to edit.
azdrive-why-built-in-drive = Home and the Azlin data folder cannot be removed.
azdrive-why-nothing-to-undo = Nothing to undo
azdrive-why-restore-trash = Select items in the trash to put them back.
azdrive-why-versions = Versions are kept for a single file on an encrypted drive.
azdrive-why-no-trash = This drive has no trash folder.
azdrive-why-no-azterm = AzTerm is not installed, or was never started.
azdrive-why-terminal-cloud = A terminal opens only in folders on this computer; this folder is in the cloud.
azdrive-why-terminal-local = Open a folder on this computer first.
azdrive-why-print-cloud = Download the file before printing.
azdrive-why-print-folder = Only files can be printed, not folders.
azdrive-why-search-contents-cloud = To search inside files on a cloud drive, turn on “Index this drive” first.
azdrive-why-index-local = Only cloud drives need an index.
azdrive-why-no-search = No search is open.
azdrive-why-search-first = Search first, then open the folder of a result.
azdrive-why-one-result = Select one result
azdrive-why-save-search = Search first, then save the search.
azdrive-why-no-saved-searches = No saved searches yet
azdrive-why-not-saved = This search is not saved.
azdrive-why-index-open = Open a drive to index it.
azdrive-why-no-cache = There is no cache folder for the search index.
azdrive-why-select-drive = Select a drive first.
azdrive-menu-pin = Pin to Quick access
azdrive-menu-add-local-drive = Add folder as drive…
azdrive-menu-drive-properties = Drive properties
azdrive-menu-forget-saved-search = Delete saved search
azdrive-menu-choose-location = Choose location…
azdrive-menu-recycle = Move to trash
azdrive-menu-delete-permanently = Permanently delete
azdrive-menu-confirm-delete = Show delete confirmation
azdrive-menu-new-folder = Folder
azdrive-menu-new-text = Text Document
azdrive-menu-new-empty = Empty file
azdrive-menu-open = Open
azdrive-menu-download = Download
azdrive-menu-versions = Versions
azdrive-menu-properties = Properties
azdrive-menu-ascending = Ascending
azdrive-menu-descending = Descending
azdrive-menu-open-file-location = Open file location
azdrive-menu-keep-on-device = Always keep on this device
azdrive-menu-free-up-space = Free up space
azdrive-menu-cut = Cut
azdrive-menu-copy = Copy
azdrive-menu-zip = Compress to zip
azdrive-menu-copy-path = Copy path
azdrive-menu-restore = Restore
azdrive-menu-open-trash = Open trash
azdrive-menu-delete = Delete
azdrive-menu-rename = Rename
azdrive-menu-view = View
azdrive-menu-sort-by = Sort by
azdrive-menu-group-by = Group by
azdrive-menu-refresh = Refresh
azdrive-menu-sync-now = Sync now
azdrive-menu-paste = Paste
azdrive-menu-undo = Undo
azdrive-menu-new = New
azdrive-pick-move-to = Move items to
azdrive-pick-copy-to = Copy items to
azdrive-pick-upload = Upload files
azdrive-pick-local-drive = Add folder as drive
azdrive-new-folder-name = New folder
azdrive-new-text-document-name = New Text Document.txt
azdrive-new-file-name = New file
azdrive-history-cleared-all = The visited places, the recent searches and the Back and Forward history are deleted.
azdrive-history-cleared-recent = The visited places are deleted. Pinned folders stay.
azdrive-history-cleared-back-forward = The Back and Forward history is deleted.
azdrive-search-saved = The search “{ $name }” is now under “Saved searches”.
azdrive-saved-search-drive-gone = The drive of the saved search “{ $name }” is no longer in the list.
azdrive-new-window-no-program = No new window: AzDrive cannot find its own program file.
azdrive-new-window-opens = “{ $path }” opens in a new window.
azdrive-new-window-failed = The new window could not be opened: { $detail }
azdrive-terminal-opens = A terminal opens in { $folder }.
azdrive-terminal-failed = The terminal could not be opened: { $detail }
azdrive-printed = Sent { $count ->
        [one] one file
       *[other] { $count } files
    } to the printer.
azdrive-print-failed = Could not print: { $detail }
azdrive-hid-items = Hid { $count ->
        [one] one item
       *[other] { $count } items
    } (View > Hidden items shows them).
azdrive-opening = Opening “{ $name }”…
azdrive-opening-copy = Opening a read-only copy of “{ $name }”…
azdrive-open-edit-kept = Your edits to the open copy of “{ $name }” were saved locally at { $path }.
azdrive-clipboard-cut = Cut { $count ->
        [one] one item
       *[other] { $count } items
    }. Ctrl+V pastes into the open folder.
azdrive-clipboard-copied = Copied { $count ->
        [one] one item
       *[other] { $count } items
    }. Ctrl+V pastes into the open folder.
azdrive-copied-paths = { $count ->
        [one] Copied the path of one item.
       *[other] Copied the paths of { $count } items.
    }
azdrive-transfer-label = { $kind ->
        [move] Moving { $count ->
            [one] “{ $name }”
           *[other] { $count } items
        } to { $target }
        [upload] Uploading { $count ->
            [one] “{ $name }”
           *[other] { $count } items
        } to { $target }
        [download] Downloading { $count ->
            [one] “{ $name }”
           *[other] { $count } items
        } to { $target }
       *[copy] Copying { $count ->
            [one] “{ $name }”
           *[other] { $count } items
        } to { $target }
    }
azdrive-transfer-drive-gone = The drive of these items is no longer in the list.
azdrive-transfer-lost = the transfer was lost
azdrive-transfer-cannot-start = The transfer cannot start:
azdrive-transfer-nothing-to-do = Selected items are already in the target folder.
azdrive-transfer-cancelled = The transfer was canceled.
azdrive-transfer-cancelled-after = Canceled after { $count ->
        [one] one item
       *[other] { $count } items
    }.
azdrive-transfer-done-skipped = Done: { $count ->
        [one] one item
       *[other] { $count } items
    }, { $skipped } skipped.
azdrive-transfer-done = Done: { $count ->
        [one] one item
       *[other] { $count } items
    }.
azdrive-downloaded = { $count ->
        [one] Downloaded one item
       *[other] Downloaded { $count } items
    } to { $folder }.
azdrive-choose-a-folder = Choose a folder on a drive.
azdrive-drop-on-folder = Drop the items on a folder.
azdrive-upload-open-folder = Open the folder to upload to first.
azdrive-cannot-upload = “{ $name }” cannot be uploaded:
azdrive-moving-to-trash = { $count ->
        [one] Moving one item
       *[other] Moving { $count } items
    } to the trash…
azdrive-deleting = { $count ->
        [one] Deleting one item…
       *[other] Deleting { $count } items…
    }
azdrive-name-taken = There is already an item named “{ $name }” in this folder.
azdrive-properties-select-drive = Select a drive to see its properties.
azdrive-properties-open-pin = Open a pinned folder to see its properties.
azdrive-link-local = Copied the paths. Only files on a cloud drive have a link to share.
azdrive-link-no-keys = Open a folder of this drive first, so that AzDrive reads its keys.
azdrive-link-failed = Could not create share link:
azdrive-link-failed-for = No link to “{ $name }”:
azdrive-link-folder = Folders have no download link. Copied the folder's s3:// address instead.
azdrive-links-copied = { $count ->
        [one] Copied a link: anyone who has it can download the file for 7 days. It cannot be revoked.
       *[other] Copied { $count } links: anyone who has one can download its file for 7 days. They cannot be revoked.
    }
azdrive-email-opened = A new message with the items' addresses is open.
azdrive-email-no-app = No email app found on this computer.
azdrive-zip-too-big = The selection is too big for a ZIP file (at most 256 MB).
azdrive-compressing = { $count ->
        [one] Compressing one item…
       *[other] Compressing { $count } items…
    }
azdrive-unpinned = “{ $name }” was removed from Quick access.
azdrive-pinned = “{ $name }” is pinned to Quick access.
azdrive-drive-not-saved = The drive could not be saved: { $detail }
azdrive-is-a-drive = “{ $name }” was added as a drive.
azdrive-is-a-drive-already = “{ $name }” is already a drive.
azdrive-pick-not-a-drive = This folder is not on any drive in AzDrive. Add it as a drive first (Computer > Add folder as drive), or choose a folder on a drive.
azdrive-drives-file-failed = The list of drives could not be saved: { $detail }
azdrive-drive-removed = “{ $name }” was removed from AzDrive. Its files stay where they are.
azdrive-pick-not-a-folder = “{ $path }” is not a folder of a drive.
azdrive-preview-folder = Folder: open it to see its contents
azdrive-queue-waiting = { $count } waiting
azdrive-queue-paused = { $count } paused
azdrive-queue-progress = { $done } of { $total } ({ $percent }%)
azdrive-undo-rename = Undo rename of “{ $name }”
azdrive-close-waits = { $count ->
    [one] A transfer or sync is still running. AzDrive closes when it ends. Close again to stop it.
   *[other] { $count } transfers or syncs are still running. AzDrive closes when they end. Close again to stop them.
 }
azdrive-undo-delete = Undo delete of { $count ->
        [one] one item
       *[other] { $count } items
    }
azdrive-undo-move = Undo move of { $count ->
        [one] one item
       *[other] { $count } items
    }
azdrive-undo-new = Undo new “{ $name }”
azdrive-preview-binary = No preview: a binary file.
azdrive-preview-not-wav = No preview: not a WAV file.
azdrive-preview-wav-broken = No preview: the WAV file is damaged.
azdrive-preview-wav-no-format = No preview: the WAV file does not say what format its sound has.
azdrive-preview-wav-no-channels = No preview: the WAV file has no channels or no sample rate.
azdrive-preview-wav-compressed = No preview: this WAV file is compressed.
azdrive-preview-wav-no-samples = No preview: the WAV file contains no sound.
azdrive-preview-audio-format = No preview: AzDrive plays only uncompressed WAV files.
azdrive-preview-none = No preview available
azdrive-preview-failed = No preview:
azdrive-preview-pdf-unreadable = No preview: this PDF could not be read.
azdrive-preview-pdf-not-drawn = No preview: the first page of the PDF could not be shown.
azdrive-preview-wav-too-big = No preview: the WAV file is too big.
azdrive-preview-video-too-big = No preview: the video is too big. Open it to watch it.
azdrive-preview-too-big = No preview: the file is too big.
azdrive-preview-image-not-prepared = No preview: the image could not be shown.
azdrive-preview-image-undecodable = No preview: this image could not be read.
azdrive-preview-cloud-only = In the cloud only: open it to download it, or keep it on this device (Share > Sync).
azdrive-preview-synced = The copy of this file is in the synced folder. Open the file, or preview it there.

## The sync's commands

azdrive-sync-why-open-cloud = Open a cloud drive to sync it with a folder.
azdrive-sync-why-local = This drive is already local. Select a cloud drive to sync with a folder.
azdrive-sync-why-no-conditional-writes = Folder sync does not work with this storage provider: without conditional writes, changes made on two devices at once would overwrite each other.
azdrive-sync-why-synced = This drive already syncs with a folder (Options > Drives).
azdrive-sync-why-no-cache = There is no cache folder for the sync state.
azdrive-sync-why-open-synced = Open a synced folder or drive first (Share > Sync with folder).
azdrive-sync-why-select = Select files or folders of a synced folder first.
azdrive-sync-why-only-synced = This works only for files in a synced folder.
azdrive-sync-menu-pair = Sync with folder on this computer…
azdrive-sync-menu-open-folder = Open synced folder
azdrive-sync-menu-now = Sync now
azdrive-sync-menu-resume = Resume syncing
azdrive-sync-menu-pause = Pause syncing
azdrive-sync-menu-stop = Stop syncing…
azdrive-sync-menu-trash = Trash…

## Dialogs and Options

azdrive-delete-title = Delete for good
azdrive-delete-question = Delete { $count ->
        [one] “{ $name }”
       *[other] these { $count } items
    } from “{ $drive }” for good?
azdrive-delete-cannot-undo = This cannot be undone.
azdrive-delete-can-restore = “Restore as of…” in the drive's menu can take the whole drive back to any day of the last { $days } days. That changes all files on it, not only these.
azdrive-delete-folders = Each folder is deleted with everything in it.
azdrive-delete-warning = { $count ->
        [one] Deletes one item
       *[other] Deletes { $count } items
    } from “{ $drive }”.
azdrive-delete-button = Delete
azdrive-forget-title = Remove drive “{ $name }”?
azdrive-forget-what = AzDrive signs this computer out of the drive, removes the drive's keys from the keychain, and deletes local copies, indexes, and settings. The keys stay only while a key change is unfinished or paid months are stored only here. The Azlin Bridge disconnects from the drive, and other apps on this computer that use these keys (such as AzMail) lose access.
azdrive-forget-what-keys-stay = AzDrive signs this computer out of the drive and deletes local copies, indexes, and settings. The keys and paid months stay for now: the recovery code was never verified, so these keys may be the only access. They are removed once the code is verified, no key change is pending, and the paid months are saved on the drive. The Azlin Bridge disconnects from the drive.
azdrive-forget-what-space = AzDrive deletes local copies, indexes, and settings of the drive. This computer stays in the account. To show the drive again, choose Add drive, then Other storage.
azdrive-forget-files-stay = Its files stay where they are.
azdrive-forget-button = Remove
azdrive-location-folder = Folder, starting with the drive (Home/docs)
azdrive-location-move-here = Move here
azdrive-location-copy-here = Copy here
azdrive-location-move-title = Move selected items to
azdrive-location-copy-title = Copy selected items to
azdrive-voucher-what = The voucher extends the paid period of “{ $name }” by its months or its value.
azdrive-voucher-code = Voucher code
azdrive-voucher-redeeming = Redeeming the voucher…
azdrive-voucher-redeem = Redeem
azdrive-voucher-title = Redeem voucher for “{ $name }”
azdrive-restore-what = Restores “{ $name }” to its state at that time: changed or deleted files return, and newer files are removed. History covers the last { $days } days.
azdrive-restore-when = When (“2 hours ago”, or a UTC time: 2026-10-10 08:00)
azdrive-restore-default-as-of = 1 hour ago
azdrive-restore-restoring = Restoring the drive…
azdrive-restore-button = Restore
azdrive-restore-title = Restore “{ $name }” as of…
azdrive-conflict-title = Replace or Skip Files
azdrive-button-close = Close
azdrive-conflict-transfer = { $kind ->
        [move] Moving
        [upload] Uploading
        [download] Downloading
       *[copy] Copying
    } { $count ->
        [one] one item
       *[other] { $count } items
    } to “{ $target }”
azdrive-conflict-taken = The destination already has a file named “{ $name }”.
azdrive-conflict-new-one = New file: { $size }
azdrive-conflict-replace = Replace file in destination
azdrive-conflict-skip = Skip this file
azdrive-conflict-keep-both = Keep both files
azdrive-conflict-apply-all = { $count ->
        [one] Do this for the next conflict
       *[other] Do this for the next { $count } conflicts
    }
azdrive-props-general = General
azdrive-props-details = Details
azdrive-props-type = Type
azdrive-props-location = Location
azdrive-props-used = Used space
azdrive-props-free = Free space
azdrive-props-capacity = Capacity
azdrive-props-bucket = Bucket
azdrive-props-endpoint = Endpoint
azdrive-props-region = Region
azdrive-props-url-style = URL style
azdrive-props-keys = Keys
azdrive-props-passwords = Passwords and tokens
azdrive-props-account = Account number
azdrive-props-drive-id = Drive id
azdrive-props-size = Size
azdrive-props-contains = Contains
azdrive-props-modified = Modified
azdrive-props-attributes = Attributes
azdrive-props-metadata = Metadata
azdrive-props-size-of-files = Size of files
azdrive-props-name = Name
azdrive-props-key = Key
azdrive-props-path-style = path
azdrive-props-virtual-host = virtual host
azdrive-props-in-keyring = in the system keychain
azdrive-props-counting = Counting…
azdrive-props-size-bytes = { $size } ({ $bytes } bytes)
azdrive-props-files-folders = { $files ->
        [one] one file
       *[other] { $files } files
    }, { $folders ->
        [one] one folder
       *[other] { $folders } folders
    }
azdrive-props-hidden = Hidden
azdrive-props-reading = Reading…
azdrive-props-items = { $count ->
        [one] one item
       *[other] { $count } items
    }
azdrive-props-title = { $name } Properties
azdrive-transfers-none = No transfers
azdrive-transfers-items = { $done } of { $total ->
        [one] one item
       *[other] { $total } items
    }
azdrive-transfers-bytes = { $done } of { $total }
azdrive-transfers-waiting = waiting
azdrive-transfers-paused = paused
azdrive-transfers-done = done
azdrive-transfers-failed = failed:
azdrive-transfers-cancelled = canceled
azdrive-transfers-clear = Clear finished
azdrive-transfers-title = Transfers
azdrive-backstage-options = Options
azdrive-backstage-about = About
azdrive-category-view = View
azdrive-category-navigation = Navigation
azdrive-category-drives = Drives
azdrive-options-layout = Folder layout
azdrive-options-show = Show
azdrive-options-hidden-items = Hidden items
azdrive-options-extensions = File name extensions
azdrive-options-item-checkboxes = Item check boxes
azdrive-options-deleting = Deleting
azdrive-options-confirm-delete = Ask before deleting for good
azdrive-options-delete-note = A local drive moves deleted items to its .azdrive-trash folder (Undo restores them). A cloud drive asks first.
azdrive-options-open-in = Open AzDrive in
azdrive-quick-access = Quick access
azdrive-options-panes = Panes
azdrive-options-navigation-pane = Navigation pane
azdrive-options-preview-pane = Preview pane
azdrive-options-pane-shows = Shows
azdrive-pane-auto = Automatic
azdrive-pane-always = Always
azdrive-pane-off = Off
azdrive-preview-show = Show preview
azdrive-preview-close = Close preview
azdrive-options-s3-at = s3://{ $bucket } at { $endpoint }
azdrive-options-redeem-voucher = Redeem voucher
azdrive-options-restore = Restore as of…
azdrive-account-key-copy = Copy account key
azdrive-account-key-copied = The account key is copied. You can send it safely: nobody can open your drive with it.
azdrive-account-key-failed = The account key could not be read: { $why }
azdrive-options-no-drives-file = (none)
azdrive-options-drives = Drives
azdrive-options-sync = Sync
azdrive-options-other-programs = Use with other programs
azdrive-options-add-drive = Add drive
azdrive-options-add-drive-button = Add drive…
azdrive-options-keys-note = List of drives: { $file }
azdrive-about-summary = File manager for local folders, S3 buckets, Azlin cloud storage, WebDAV, FTP, Google Drive, Dropbox, OneDrive, GitHub, and databases.
azdrive-no-token-server = The drive's Azlin server is not known.
azdrive-voucher-type-code = Type the voucher's code.
azdrive-voucher-added = The voucher added { $days ->
        [one] one day
       *[other] { $days } days
    } to “{ $name }”.
azdrive-voucher-added-until = The voucher added { $days ->
        [one] one day
       *[other] { $days } days
    } to “{ $name }”: it is paid until { $until }.
azdrive-voucher-failed = The voucher could not be redeemed:
azdrive-options-device = Device { $device }
azdrive-options-bridge = Azlin Bridge of { $device }
azdrive-options-bridge-here = Azlin Bridge of this computer
azdrive-options-remove-device = Remove
azdrive-device-removed-title = Device removed
azdrive-device-removed = Removed { $device } from “{ $name }”. It can no longer sign in, and the links it made for 30 days or a year have ended. It still holds the current drive key and the files it downloaded. To lock it out completely, make new keys: Drive menu > I was hacked: new keys.
azdrive-device-remove-failed = The device could not be removed:
azdrive-restore-type-time = Type the time to go back to: “2 hours ago”, or a UTC time like 2026-10-10 08:00.
azdrive-restore-unknown-time = “{ $text }” is not a recognized time. Try “2 hours ago” or a UTC time like 2026-10-10 08:00.
azdrive-restore-in-future = That time is in the future.
azdrive-restore-too-old = The drive can go back at most { $days } days.
azdrive-restored-files = “{ $drive }” was restored to { $at }: { $count ->
        [one] one file was
       *[other] { $count } files were
    } brought back or removed. The state before the restore stays in the drive's history.
azdrive-restored-objects = “{ $drive }” was restored to { $at }: { $count ->
        [one] one object was
       *[other] { $count } objects were
    } brought back or removed.
azdrive-restore-queued = The restore of “{ $drive }” to { $at } is queued on the Azlin server ({ $request }) and runs later.
azdrive-restore-open-first = Open the drive first.
azdrive-restore-encrypt-first = This drive is not encrypted yet, so it has no history to restore from: encrypt it first (Encrypt this drive).
azdrive-restore-out-of-range = The time is out of range.
azdrive-restore-node-failed = The server did not restore the drive:
azdrive-restore-failed = The drive could not be restored:
azdrive-voucher-made-new-drive = The Azlin server made a new drive instead of extending this one.

## About

azdrive-about-credits = Credits
azdrive-about-public-domain = Public domain

## The sync

azdrive-sync-status-paused = Paused
azdrive-sync-status-payment-due = Read-only (payment due)
azdrive-sync-status-newer-format = Read-only here: update the app to sync this drive
azdrive-sync-status-burst = Uploads paused: { $count ->
        [one] one change
       *[other] { $count } changes
    } at once
azdrive-sync-status-encrypted = Uploads paused: { $count ->
        [one] one file looks
       *[other] { $count } files look
    } encrypted
azdrive-sync-status-mass-delete = Waiting for you: { $count ->
        [one] one file
       *[other] { $count } files
    } would be deleted
azdrive-sync-status-read-only = Read-only
azdrive-sync-status-lockdown = Paused: the lockdown with the recovery code is pending
azdrive-sync-status-closing = Paused: the drive is being closed
azdrive-sync-status-moving = Paused: the drive is being moved; syncing resumes after the move
azdrive-sync-status-syncing = Syncing…
azdrive-sync-status-syncing-files = Syncing { $count ->
        [one] one file
       *[other] { $count } files
    } ({ $size })
azdrive-sync-status-conflicts = Waiting for you: { $count ->
        [one] one conflict
       *[other] { $count } conflicts
    }
azdrive-sync-status-failed = Not synced: { $error }
azdrive-sync-status-never = Not synced yet
azdrive-sync-status-up-to-date = Up to date
azdrive-sync-status-skipped = { $count ->
        [one] One file can't sync
       *[other] { $count } files can't sync
    }: { $names }
azdrive-sync-status-skipped-names = { $count ->
        [one] One file has a name that can't sync
       *[other] { $count } files have names that can't sync
    }: { $names }
azdrive-sync-status-skipped-too-large = { $count ->
        [one] One file is too large
       *[other] { $count } files are too large
    } for the drive: { $names }
azdrive-sync-status-skipped-unreadable = { $count ->
        [one] One file can't be read
       *[other] { $count } files can't be read
    } on this computer: { $names }
azdrive-sync-status-skipped-damaged = { $count ->
        [one] One file is damaged
       *[other] { $count } files are damaged
    } on the drive: { $names }
azdrive-sync-status-skipped-not-files = { $count ->
        [one] One link or device doesn't sync
       *[other] { $count } links or devices don't sync
    }: { $names }
azdrive-sync-status-skipped-ignored = { $count ->
        [0] The ignore file excludes every file
        [one] The ignore file was changed: one file no longer syncs ({ $names })
       *[other] The ignore file was changed: { $count } files no longer sync ({ $names })
    }
azdrive-sync-status-others = { $count ->
        [one] one more file is not synced
       *[other] { $count } more files are not synced
    }
azdrive-sync-status-disk-full = This computer's disk is full: { $count ->
        [one] one file waits
       *[other] { $count } files wait
    } ({ $names })
azdrive-sync-status-drive-full = { $count ->
        [0] The drive is full
        [one] The drive is full: one file waits here ({ $names })
       *[other] The drive is full: { $count } files wait here ({ $names })
    }
azdrive-sync-status-read-only-files = Read-only: { $count ->
        [one] one file waits
       *[other] { $count } files wait
    } here ({ $names })
azdrive-sync-status-offline = { $count ->
        [0] Offline since { $since }
        [one] Offline since { $since }: one file waits here ({ $names })
       *[other] Offline since { $since }: { $count } files wait here ({ $names })
    }
azdrive-sync-status-sign-in = { $count ->
        [0] Not synced: sign in again
        [one] Sign in again: one file waits here ({ $names })
       *[other] Sign in again: { $count } files wait here ({ $names })
    }
azdrive-sync-status-folder-gone = Not synced: the folder is not on this computer
azdrive-sync-status-drive-unreadable = Not synced: the drive's list of files can't be read
azdrive-sync-status-question = { $count ->
        [0] Waiting for your answer
        [one] Waiting for your answer: one file ({ $names })
       *[other] Waiting for your answer: { $count } files ({ $names })
    }
azdrive-sync-status-unfinished = The last sync was interrupted
azdrive-sync-status-waiting = { $count ->
        [0] Waits for the next sync
        [one] One file waits for the next sync ({ $names })
       *[other] { $count } files wait for the next sync ({ $names })
    }
azdrive-sync-state-cloud-only = Cloud only: downloaded when opened
azdrive-sync-state-downloading = Downloading
azdrive-sync-state-uploading = Uploading
azdrive-sync-state-on-device = On this device
azdrive-sync-state-on-device-encrypted = On this device (encrypted): decrypted when opened
azdrive-sync-state-pinned = Always kept on this device
azdrive-sync-state-conflict = Changed here and on the drive
azdrive-sync-state-error = Not synced: { $error }
azdrive-sync-in-the-cloud = In the cloud: downloaded when opened
azdrive-index-overlay-indexed = In the search index
azdrive-index-overlay-not-indexable = Not indexable: no text, or too big
azdrive-sync-mass-delete-there = { $count } of { $of } files in this folder were deleted on another device. The files here were kept, in case that was a mistake or ransomware.
azdrive-sync-mass-delete-here = { $count } of { $of } files are missing from this folder. Was a disk disconnected, or the folder emptied? The files on the drive were kept.
azdrive-sync-pair-what = Keeps the folder on this computer and the folder on the drive the same, in both directions. New files under 25 MB are downloaded automatically, bigger ones when you open them (Options > Drives).
azdrive-sync-pair-folder = Folder on this computer
azdrive-sync-pair-prefix = Folder on the drive (empty: the whole drive)
azdrive-sync-pair-ok = Sync
azdrive-sync-pair-title = Sync “{ $name }” with folder
azdrive-sync-conflict-what = “{ $name }” was changed on this computer and on the drive since they were last the same.
azdrive-sync-another-device = another device
azdrive-sync-conflict-theirs = The drive's version: { $size }, from { $device }.
azdrive-sync-keep-mine = Keep local version: upload this computer's file to the drive
azdrive-sync-take-theirs = Use drive version: overwrite this computer's file with the drive's version
azdrive-sync-keep-both = Keep both: drive version keeps the name, local version becomes a copy
azdrive-sync-decide-later = Decide later
azdrive-sync-conflict-title = File changed in two places
azdrive-sync-delete-title = Delete from drive
azdrive-sync-delete-what = Delete { $count ->
        [one] “{ $one }”
       *[other] these { $count } items
    } from “{ $drive }”? The next sync deletes them on the drive, here and on your other devices.
azdrive-sync-burst-changed = { $count ->
        [one] One file was
       *[other] { $count } files were
    } changed or deleted in a few minutes.
azdrive-sync-burst-encrypted = { $count ->
        [one] One file now looks
       *[other] { $count } files now look
    } encrypted.
azdrive-sync-burst-stopped = AzDrive no longer uploads changes from “{ $name }”. Changes on the drive are still downloaded.
azdrive-sync-burst-changes = Changes
azdrive-sync-i-was-hacked-button = I was hacked…
azdrive-sync-changes-are-mine = These changes are mine
azdrive-sync-burst-title = Many files changed at once
azdrive-sync-hacked-what = Lock the drive down (every other computer, key and link loses access) and restore its files to the state before the changes.
azdrive-sync-lock-down = Lock down…
azdrive-sync-hacked-not-azlin = AzDrive can lock down and restore only Azlin drives. For this drive, use the console of its storage provider.
azdrive-sync-hacked-title = I was hacked
azdrive-sync-mass-files = Files
azdrive-sync-mass-keep = Keep files
azdrive-sync-mass-delete-here-too = Delete here too
azdrive-sync-mass-delete-there-too = Delete on drive too
azdrive-sync-mass-title = Delete many files?
azdrive-sync-stop-title = Stop syncing “{ $name }”?
azdrive-sync-stop-what = The files stay where they are: on the drive, and in { $folder }. Changes are no longer synced.
azdrive-sync-stop-button = Stop syncing
azdrive-sync-trash-title = Trash of “{ $name }”
azdrive-sync-trash-what = Files that were deleted on the drive and moved here from the synced folder. Restore puts a file back in its place and uploads it again. If another file has its name now, both are kept.
azdrive-sync-trash-empty = This folder's trash is empty.
azdrive-sync-trash-row = { $key } - deleted { $deleted }, kept until { $until }
azdrive-sync-trash-restore = Restore
azdrive-sync-trash-restore-all = Restore all
azdrive-sync-trash-restored = { $count ->
        [one] 1 file is back where it was.
       *[other] { $count } files are back where they were.
    }
azdrive-sync-trash-refused = { $count ->
        [one] 1 file stays in the trash: { $why }
       *[other] { $count } files stay in the trash: { $why }
    }
azdrive-sync-trash-repository = git takes the folder for a repository, and its settings can start programs
azdrive-sync-trash-other-folder = this disk has another folder for the name of its folder
azdrive-sync-trash-more = …and { $count } more
azdrive-sync-auto-everything = Everything
azdrive-sync-auto-new-under = New files under { $mb } MB
azdrive-sync-auto-pinned = Only pinned folders
azdrive-sync-auto-nothing = None (manual only)
azdrive-sync-auto-download = Download automatically
azdrive-sync-under-mb = New files under (MB)
azdrive-sync-keep-gb = Local copies, at most (GB; empty: no limit)
azdrive-sync-keep-gb-note = The least recently used files are freed first. Pinned files stay.
azdrive-sync-file-servers = Your team's file servers (for example: files, nas)
azdrive-sync-file-servers-info = Shortcuts of other members to another computer stay on the drive.
azdrive-sync-local-copies = Local copies
azdrive-sync-copies-decrypted = Decrypted (fast to open and search)
azdrive-sync-copies-encrypted = Encrypted, decrypted when opened
azdrive-sync-resume = Resume
azdrive-sync-pause = Pause
azdrive-sync-problems = { $count ->
        [one] One file did not sync:
       *[other] { $count } files did not sync:
    }
azdrive-sync-problems-more = and { $count } more
azdrive-legacy-copies-kept = { $files ->
        [one] An older AzDrive left an unencrypted copy of a file on this computer: { $folders }. It may hold changes that were never synced. Delete the folder when you no longer need the copy.
       *[other] An older AzDrive left { $files } unencrypted copies of files on this computer: { $folders }. They may hold changes that were never synced. Delete the folders when you no longer need the copies.
    }
azdrive-sync-send-kept = Send again
azdrive-sync-kept-unreadable = The kept files could not be uploaded again: the sync state cannot be read ({ $why }). The next sync tries again.
azdrive-sync-sent-again = { $count ->
        [one] The next sync uploads the kept file again.
       *[other] The next sync uploads the { $count } kept files again.
    }
azdrive-sync-problem = { $code ->
        [symlink-skipped] A link (links are not synced)
        [special-file] Not a regular file
        [bad-name] A name that can't be synced
        [bad-remote-name] The name on the drive is not valid on any system
        [invalid-here] This computer does not allow the name (kept on the drive)
        [portability] Some other systems do not allow the name
        [display-risk] A misleading name
        [name-collision] This disk treats two names as the same
        [type-conflict] A file here, a folder on the drive (or the other way round)
        [through-link] Inside a symlink: skipped for safety
        [link-refused] A link or a shortcut that leads to another place (stays on the drive)
        [repository-settings] Settings and hooks of this repository stay on the drive. They can start programs.
        [repository-held] This git repository is not complete here
        [mount-point] Another disk inside the folder
        [hardlink] A hard link to a file outside the folder
        [unreadable] Can't be read
        [changed-during-sync] Changed while syncing (syncs next time)
        [settling] Just changed (syncs once it stops changing)
        [save-in-progress] An app is saving it
        [locked] Locked by another app
        [too-large] Too large
        [disk-reserve] Not enough free space on this computer
        [disk-full] This computer's disk is full
        [quota-exceeded] The drive is full
        [transient] Error on the drive (will be tried again)
        [rate-limited] Too many requests to the drive (tried again later)
        [remote-offline] The drive can't be reached
        [sign-in-needed] Sign in again (your changes are kept)
        [update-needed] Update AzDrive to sync this drive
        [remote-entry-unreadable] The drive's entry can't be read (kept as it is here)
        [remote-index-unreadable] Could not read drive index (no local changes made)
        [remote-rollback] Drive returned an older state (no local changes made)
        [server-restored] The drive was restored from its backup
        [hash-mismatch] The file on the drive is damaged (the old version stays)
        [decompression-bomb] A compressed file larger than it says
        [mass-delete-held] Many deletions: waiting for your confirmation
        [loop-frozen] Keeps changing back and forth: waiting for your decision
        [deleted-elsewhere-kept] Deleted on another device while this one was offline: kept
        [root-missing] The folder is gone (disk not connected?)
        [root-replaced] This is not the folder that was set up for sync
        [state-reset] Sync set up again (no files deleted)
        [ignore-change] Stopped syncing after a change to the ignore file
        [renamed-to-invalid] Renamed to a name another system does not allow
        [busy] Other devices kept changing the drive (tried again)
        [io-error] A read or write failed
        [conflict-held] Conflict: waiting for your decision
        [uploads-paused] Uploads paused until you answer
        [held-back] Waiting for an unmetered network
        [server-moved] Drive moved to a new address (no local changes made)
        [read-only] The drive takes no new files now (kept here)
        [xattrs-not-synced] Attributes and tags are not synced (the content is)
        [watch-limited] Some folders are not watched: a change there is found a minute later
        [unchecked] This computer could not make one of the checks
       *[other] Not synced
    }
azdrive-sync-none = No drive syncs with a folder yet. Set it up in the menu of a cloud drive, or under Share > Sync with folder.
azdrive-sync-freed = Freed the space of { $count ->
        [one] one file
       *[other] { $count } files
    } on this computer. The drive keeps everything.
azdrive-sync-freed-kept = “{ $name }” stays: { $why }.
azdrive-sync-pinned = { $count ->
        [one] One item is
       *[other] { $count } items are
    } always kept on this computer.
azdrive-sync-unpinned = { $count ->
        [one] One item is
       *[other] { $count } items are
    } no longer always kept on this computer.
azdrive-sync-deleted = { $count ->
        [one] One file is
       *[other] { $count } files are
    } deleted; the next sync deletes them on the drive.
azdrive-sync-fetched = { $count ->
        [one] One file downloaded.
       *[other] { $count } files downloaded.
    }
azdrive-sync-pair-type-folder = Type the folder on this computer.
azdrive-sync-pair-whole-path = Type the full path of the folder.
azdrive-sync-pair-synced = This drive already syncs with a folder.
azdrive-sync-pair-taken = { $folder } already syncs with another drive. Choose a folder outside it.
azdrive-sync-pair-home = The home folder itself cannot be synced: a file from another member could start a program at your next login. Choose a folder inside it.
azdrive-sync-pair-starts = This computer starts programs from { $place }. Choose another folder.
azdrive-sync-pair-not-shown = The folder must lie in Home or in a folder added as a drive, so AzDrive can show it.
azdrive-sync-stopped = The drive no longer syncs; its files stay where they are.
azdrive-sync-downloading-first = { $count ->
        [one] Downloading one file from the drive first…
       *[other] Downloading { $count } files from the drive first…
    }
azdrive-sync-folder-not-shown = The synced folder is not in a drive this window shows.
azdrive-sync-open-failed = “{ $name }” could not be opened:
azdrive-sync-pairing-whole = { $folder } with the whole drive
azdrive-sync-pairing-folder = { $folder } with its folder { $prefix }

## Keyboard shortcuts

azdrive-shortcut-group-open = Open and go
azdrive-shortcut-open-selected = Open selected item
azdrive-shortcut-properties = Properties
azdrive-shortcut-up = Up one level
azdrive-shortcut-back = Back
azdrive-shortcut-forward = Forward
azdrive-shortcut-refresh = Refresh
azdrive-shortcut-search = Search this folder
azdrive-shortcut-group-organize = Organize
azdrive-shortcut-rename = Rename in place
azdrive-shortcut-delete = Delete (on local drives: to the trash)
azdrive-shortcut-delete-for-good = Delete for good
azdrive-shortcut-copy = Copy
azdrive-shortcut-cut = Cut
azdrive-shortcut-paste = Paste
azdrive-shortcut-undo = Undo
azdrive-shortcut-new-folder = New folder
azdrive-shortcut-group-select = Select
azdrive-shortcut-select-all = Select all
azdrive-shortcut-toggle-focused = Select or clear focused item
azdrive-shortcut-extend = Extend selection
azdrive-shortcut-select-none = Clear selection
azdrive-shortcut-context-menu = Context menu
azdrive-shortcut-group-view = View
azdrive-shortcut-large-icons = Large icons
azdrive-shortcut-list = List
azdrive-shortcut-details = Details
azdrive-shortcut-preview-pane = Preview pane
azdrive-shortcut-details-pane = Details pane
azdrive-shortcut-group-tabs = Tabs
azdrive-shortcut-new-tab = New tab on this folder
azdrive-shortcut-close-tab = Close tab
azdrive-shortcut-next-tab = Next tab
azdrive-shortcut-previous-tab = Previous tab
azdrive-shortcut-jump-tab = Tab 1 to 9 (Ctrl+1 to Ctrl+9)
azdrive-shortcut-tab-overview = All open tabs

## Search, status line, preview and details panes

azdrive-refine-date-any = Any date
azdrive-refine-date-today = Today
azdrive-refine-date-yesterday = Yesterday
azdrive-refine-date-this-week = This week
azdrive-refine-date-last-week = Last week
azdrive-refine-date-this-month = This month
azdrive-refine-date-last-month = Last month
azdrive-refine-date-this-year = This year
azdrive-refine-date-last-year = Last year
azdrive-refine-kind-any = Any kind
azdrive-refine-kind-document = Document
azdrive-refine-kind-picture = Picture
azdrive-refine-kind-music = Music
azdrive-refine-kind-video = Video
azdrive-refine-kind-archive = Archive
azdrive-refine-kind-code = Code
azdrive-refine-kind-mail = Email
azdrive-refine-size-any = Any size
azdrive-refine-size-empty = Empty (0 KB)
azdrive-refine-size-tiny = Tiny (0 - 16 KB)
azdrive-refine-size-small = Small (16 KB - 1 MB)
azdrive-refine-size-medium = Medium (1 - 128 MB)
azdrive-refine-size-large = Large (128 MB - 1 GB)
azdrive-refine-size-huge = Huge (1 - 4 GB)
azdrive-refine-size-gigantic = Gigantic (> 4 GB)
azdrive-refine-part-date = Date modified:
azdrive-refine-part-kind = Kind:
azdrive-refine-part-size = Size:
azdrive-find-scope = Search in
azdrive-find-status-contents = Searching file contents… { $n } found
azdrive-find-status-drive-names = Searching file names on the drive… { $n } found
azdrive-find-status-cached = Searching the saved file list, then the cloud… { $n } found
azdrive-find-status-cloud = Searching names in the cloud (slower)… { $n } found
azdrive-find-status-searching = Searching… { $n } found
azdrive-find-status-stopped = The search stopped: { $error }
azdrive-find-none = No items match your search.
azdrive-find-status-found = { $count ->
        [one] { $n } item found
       *[other] { $n } items found
    }
azdrive-find-status-found-first = { $count ->
        [one] { $n } item found, there may be more
       *[other] { $n } items found, there may be more
    }
azdrive-find-note-index-contents = File names and file contents are searched in the indexes on this computer.
azdrive-find-note-index = File names are searched in the index on this computer. To search inside files too, turn on “Index this drive” (Search tab).
azdrive-find-note-cloud-contents = File names are searched in the cloud, which is slower than on this computer. File contents come from the search index.
azdrive-find-note-cloud = Only file names are searched, not file contents. In the cloud this is slower than on this computer.
azdrive-find-empty-searching = Searching…
azdrive-find-empty-cloud = Only the names in this folder and its subfolders were searched. On a cloud drive, file contents are not searched.
azdrive-find-empty-contents = File names and file contents in this folder and its subfolders were searched.
azdrive-find-empty-names = Only the names in this folder and its subfolders were searched. “File contents” (Search tab) also searches inside files.
azdrive-index-status-looking = Indexing: listing the files…
azdrive-index-status-reading = Indexing: { $read } of { $total } { $count ->
        [one] file
       *[other] files
    } read…
azdrive-index-status-failed = The index could not be updated: { $error }
azdrive-index-status-indexed = Indexed: { $n } { $count ->
        [one] file
       *[other] files
    }
azdrive-index-status-never = Not indexed yet
azdrive-sync-lookup-online-only = Available when online
azdrive-sync-lookup-on-device = Available on this device
azdrive-sync-lookup-syncing = Syncing
azdrive-sync-lookup-problem = Sync problem
azdrive-find-column-name = Name
azdrive-find-column-folder = Folder
azdrive-find-column-match = Match
azdrive-find-column-modified = Date modified
azdrive-find-column-size = Size
azdrive-find-column-status = Status
azdrive-status-items = { $count ->
        [one] { $n } item
       *[other] { $n } items
    }
azdrive-status-items-so-far = { $count ->
        [one] { $n } item so far
       *[other] { $n } items so far
    }
azdrive-no-drive-for = There is no drive for “{ $path }”.
azdrive-status-selected = { $n } selected
azdrive-status-drives = { $count ->
        [one] one drive
       *[other] { $count } drives
    }
azdrive-status-drive-selected = “{ $name }” selected, { $drives }
azdrive-status-pins = { $count ->
        [one] one pinned folder
       *[other] { $count } pinned folders
    }
azdrive-status-loading = Loading…
azdrive-server-silent = Storage server { $server } ({ $address }) is silent
azdrive-server-no-proof = Storage server { $server } ({ $address }) does not prove who it is
azdrive-server-back = Storage server { $server } ({ $address }) answers again
azdrive-servers-silent = { $count ->
        [one] one storage server is silent
       *[other] { $count } storage servers are silent
    }
azdrive-servers-none = No storage server answers this computer
azdrive-servers-no-proof = No storage server proves who it is. An update of AzDrive may be missing
azdrive-servers-again = The storage answers again
azdrive-status-selected-of = { $n } of { $shown } selected
azdrive-status-available = { $size } available
azdrive-status-clipboard = { $count } on the clipboard
azdrive-status-transfers-failed = { $count ->
        [one] one transfer failed
       *[other] { $count } transfers failed
    }
azdrive-audio-no-output = no audio output
azdrive-audio-cannot-play = The sound cannot be played: { $why }
azdrive-preview-select = Select a file to preview.
azdrive-preview-loading = Loading the preview of “{ $name }”…
azdrive-preview-mono = mono
azdrive-preview-stereo = stereo
azdrive-preview-channels = { $count } channels
azdrive-preview-stop = Stop
azdrive-preview-play = Play
azdrive-preview-video-note = { $name } (H.264, no sound)
azdrive-details-recovery-health = Recovery
azdrive-details-used = Space used
azdrive-details-free = Free space
azdrive-details-total = Total size
azdrive-details-path = Path
azdrive-details-file-folder = File folder
azdrive-details-items = Items
azdrive-details-selected = { $count ->
        [one] one item selected
       *[other] { $count } items selected
    }
azdrive-details-files = Files
azdrive-details-folders = Folders

## Places, columns, kinds, layouts and groups

azdrive-column-name = Name
azdrive-column-modified = Date modified
azdrive-column-type = Type
azdrive-column-size = Size
azdrive-column-path = Folder path
azdrive-column-tag = ETag
azdrive-kind-folder = File folder
azdrive-kind-file = File
azdrive-kind-other = { $ext } File
azdrive-kind-text = Text Document
azdrive-kind-markdown = Markdown File
azdrive-kind-pdf = PDF Document
azdrive-kind-jpeg = JPEG image
azdrive-kind-png = PNG image
azdrive-kind-gif = GIF image
azdrive-kind-bmp = BMP image
azdrive-kind-webp = WEBP image
azdrive-kind-svg = SVG Document
azdrive-kind-video = Video
azdrive-kind-audio = Audio
azdrive-kind-zip = Compressed (zipped) Folder
azdrive-kind-html = HTML Document
azdrive-kind-json = JSON File
azdrive-kind-csv = CSV File
azdrive-kind-email = Email Message
azdrive-kind-icalendar = iCalendar File
azdrive-kind-word = Word Document
azdrive-kind-excel = Excel Worksheet
azdrive-kind-powerpoint = PowerPoint Presentation
azdrive-layout-extra-large-icons = Extra large icons
azdrive-layout-large-icons = Large icons
azdrive-layout-medium-icons = Medium icons
azdrive-layout-small-icons = Small icons
azdrive-layout-list = List
azdrive-layout-details = Details
azdrive-layout-tiles = Tiles
azdrive-layout-content = Content
azdrive-group-by-none = (None)
azdrive-group-by-name = Name
azdrive-group-by-type = Type
azdrive-group-by-size = Size
azdrive-group-by-modified = Date modified
azdrive-group-other = Other
azdrive-group-folders = Folders
azdrive-group-size-unspecified = Unspecified
azdrive-group-date-unknown = Unknown date
azdrive-group-date-today = Today
azdrive-group-date-yesterday = Yesterday
azdrive-group-date-earlier-this-week = Earlier this week
azdrive-group-date-last-week = Last week
azdrive-group-date-earlier-this-month = Earlier this month
azdrive-group-date-last-month = Last month
azdrive-group-date-earlier-this-year = Earlier this year
azdrive-group-date-long-ago = A long time ago
azdrive-tile-at-root = { $kind }, { $count ->
        [one] one item
       *[other] { $count } items
    } at the top level
azdrive-this-pc-devices = Devices and drives
azdrive-this-pc-network = Network locations
azdrive-this-pc-no-cloud = No cloud drive yet
azdrive-this-pc-no-cloud-detail = Buy Azlin storage or connect storage you already have.
azdrive-this-pc-add-drive = Add drive
azdrive-quick-access-none = No folders pinned yet.
azdrive-quick-access-none-detail = Open a folder and choose See more (...) > Pin to Quick access.
azdrive-quick-access-pinned = Pinned folders
azdrive-quick-access-recent = Recent places
azdrive-rename-field = New name
azdrive-content-items = { $count ->
        [one] one item
       *[other] { $count } items
    }
azdrive-content-size = Size: { $size }
azdrive-content-modified = Date modified: { $date }
# The Date modified column of the list: a day of this year, its short date and its time (7 Dec 09:55).
azdrive-modified-day-time = { $date } { $time }
azdrive-folder-unreadable = This folder could not be read.
azdrive-folder-unreadable-detail = The reason is shown above.
azdrive-folder-empty = This folder is empty.
azdrive-folder-empty-detail = Drop files here, or use Upload or New folder on the Home tab.
azdrive-folder-filter-none-detail = Only the names in this folder were searched.

## The navigation pane

azdrive-side-favorites = Favorites
azdrive-side-locations = Locations
azdrive-side-cloud = Cloud
azdrive-standard-desktop = Desktop
azdrive-standard-documents = Documents
azdrive-standard-downloads = Downloads
azdrive-standard-pictures = Pictures
azdrive-standard-music = Music
azdrive-standard-videos = Videos
azdrive-standard-movies = Movies
azdrive-side-add-drive = Add drive…
azdrive-side-unpin = Remove from Favorites
azdrive-side-encrypt = Encrypt this drive…
azdrive-side-unlock = Unlock with recovery code…
azdrive-side-rotate = I was hacked: new keys…
azdrive-side-lockdown = Lock down with recovery code…
azdrive-side-contacts-recover = Recover with trusted contacts…
azdrive-side-remove-drive = Remove “{ $name }”…
azdrive-side-unpinned = “{ $name }” was removed from Favorites
azdrive-side-drop-folders = Drop folders on Favorites to pin them.
azdrive-side-pinned = { $count ->
        [one] One folder pinned
       *[other] { $count } folders pinned
    } to Favorites.
azdrive-side-state-busy = Syncing
azdrive-side-state-locked = Locked
azdrive-side-state-connected = Connected
azdrive-side-state-not-opened = Not opened yet
azdrive-side-activity-progress = { $done } of { $total ->
        [one] one file
       *[other] { $total } files
    } ({ $percent }%)
azdrive-side-sources = Sources

## Keyring, results of the file operations

azdrive-keyring-reading = Reading the keys of “{ $name }” from the keychain…
azdrive-keyring-not-found = The keychain has no entry for it.
azdrive-keyring-denied = The keychain denied access
azdrive-keyring-unavailable = No keychain is available on this system.
azdrive-keyring-failed = The keychain reported an error.
azdrive-keyring-unreadable = The keys of “{ $name }” cannot be read: { $detail }.
azdrive-keyring-cannot-open = “{ $name }” cannot be opened:
azdrive-keyring-token-gone = The access token of this drive is missing. On a device that has the drive, open Options > Drives > Another device > Add…, then enter the join code here under Add drive > Enter code. Or remove the drive and add it again.
azdrive-keys-gone = The keys of this drive are not on this computer
azdrive-keys-gone-detail = On a device that has the drive, make a join code: Options > Drives > Another device
azdrive-keys-gone-enter = Enter join code
azdrive-keys-gone-code = Join code
azdrive-keys-gone-join = Join
azdrive-keys-gone-form = Enter keys
azdrive-keyring-enter-keys = Enter its keys again.
azdrive-keyring-not-forgotten = A key of the removed drive could not be removed from the keychain:
azdrive-keyring-forget-by-hand = It can stay there: no program uses it any more.
azdrive-forget-keys-kept = The keys of “{ $name }” and the months paid for it stay on this computer because they may be the only access to the drive. They are removed once the recovery code is verified and known to the Azlin server, no key change is unfinished, and the paid months are saved on the drive. To get there, add the drive again, finish what is open, verify the code, then remove the drive again. If a key change was never finished, only a new one ends it: “I was hacked: new keys” in the drive's menu.
azdrive-forget-bridge-busy = The bridge is still busy. Remove the drive when it is done.
azdrive-forget-busy-title = Removing drive
azdrive-forget-busy = Removing the keys, copies, indexes and settings of “{ $name }” from this computer.
azdrive-forget-failed = “{ $name }” was only partly removed: { $why }. Remove it again to finish.
azdrive-forget-bridge-mail = { $n ->
    [one] “{ $name }” was not removed: the Azlin Bridge has an unsent email. Turn the bridge off first.
   *[other] “{ $name }” was not removed: the Azlin Bridge has { $n } unsent emails. Turn the bridge off first.
}
azdrive-forget-bridge-on = “{ $name }” was not removed: the Azlin Bridge did not stop. { $why }
azdrive-forget-grant-kept = Another of your drives is signed in at { $provider } and may use the same sign-in, so it was kept. To end it, remove the app from the apps with access in your { $provider } account.
azdrive-forget-grant-in-account = AzDrive cannot end the sign-in to { $provider }. To end it, remove the app from the apps with access in your account: { $page }
azdrive-forget-grant-not-ended = The sign-in to { $provider } could not be ended ({ $why }). It stays valid until you remove the app from the apps with access in your { $provider } account.
azdrive-side-sign-in-again = Sign in again…
azdrive-keyring-saved = “{ $name }” is saved; its keys are in the system keychain.
azdrive-keyring-not-saved = The keys of “{ $name }” could not be saved:
azdrive-keyring-kept-until-close = They are kept until AzDrive closes.
azdrive-keyring-bridge-unreadable = The bridge's password could not be read:
azdrive-keyring-bridge-new = Press New password
azdrive-unlock = Unlock
azdrive-unlock-drives = Unlock drives
azdrive-unlock-bar-one = “{ $name }” is locked. Unlocking reads its keys from this computer's keychain.
azdrive-unlock-bar-many = { $count } drives are locked. Unlocking reads their keys from this computer's keychain.
azdrive-unlock-locked = This drive is locked
azdrive-unlock-locked-detail = Unlock reads its keys from this computer's keychain. The system may ask for your password or Touch ID.

# The account of a drive on Azlin servers (accounts.rs), and what its drive has to say (space_state.rs).
azdrive-account-closed = This drive is not open
azdrive-account-again = Try again
azdrive-account-offline = The storage does not answer.
azdrive-account-not-paid = This storage takes a new account only after a payment or with an invitation.
azdrive-account-invite-unknown = The storage does not know this invitation. Copy the whole line once more, or ask for a new one.
azdrive-account-invite-used = Somebody has opened an account with this invitation already. If that was not you, tell the person who sent it.
azdrive-account-invite-over = This invitation is no longer valid. Ask for a new one.
azdrive-account-no-space = This computer does not know yet where the files of the account are. Open the account on another computer of yours, or try again later.
azdrive-account-in-use = Another program has this account open. Close it first.
azdrive-account-later = The account could not be opened: { $why }.
azdrive-account-waits = This computer was let in and has to wait until it counts.
azdrive-account-waits-until = This computer was let in. It counts from { $why }.
azdrive-account-signed-out = This computer is signed out of the account. Add it again on another computer of yours.
azdrive-account-gone = This account is not on this computer.
azdrive-account-no-folder = This run of AzDrive keeps no accounts.
azdrive-account-not-open = The account could not be opened: { $why }.
azdrive-account-alarm = The storage says something that cannot be right: { $why }. AzDrive does not go on. Ask the people who run the storage.
azdrive-space-refused = The storage shows a state of this drive that AzDrive does not believe: { $why }. Nothing was changed on this computer. Ask the people who run the storage.
azdrive-space-behind = The storage shows change { $shown } of this drive as the newest, and there is a change { $named }. Nothing was changed on this computer. Ask the people who run the storage.
azdrive-space-note-lost = This computer has lost its note of the last state of this drive. Check on another computer that the newest files are there. Then begin anew: your files here are compared with the drive, and none is deleted.
azdrive-space-begin-anew = Begin anew
azdrive-space-update = Update AzDrive. A newer version has written into this drive.
azdrive-space-may-not-write = You can only read this drive now. What this computer had not sent stays here.
azdrive-space-seen = OK
azdrive-keys-hers = This computer does not have your key, and no other computer of yours can give it. It is on your paper.
azdrive-keys-failed = The keys of this account could not be renewed: { $why }. Until then, whoever was removed can have the key to new files. AzDrive tries again.
azdrive-keys-no-answer = The storage does not answer, so the keys of this account are not renewed yet. Until then, whoever was removed can have the key to new files. AzDrive tries again.
azdrive-keys-no-time = The storage does not know the time now. The keys of this account are renewed later.
azdrive-keys-manager = Whoever was removed from this drive still has the key to new files. The next key comes when a computer of somebody who manages the drive is on.
azdrive-space-set-back = The storage was set back to a copy. A deleted file can be back, and a file that was changed can be there twice.
azdrive-space-not-allowed = The last change of this drive was taken back: its author was no longer allowed to write. A deleted file can be back, and a file that was changed can be there twice.
azdrive-space-not-shown = The last change of this drive was taken back: its author was no longer allowed to write. A change of somebody else can be missing. Ask the others whether their files are there.
azdrive-space-other-history = The storage had shown this computer something else than the others. It is right again. A deleted file can be back, and a file that was changed can be there twice.

# Add drive > Other storage (ui_storage_pick.rs, ui_storage_page.rs), and the computers of an account (account_devices.rs).
azdrive-storage-title = Other storage
azdrive-storage-address = Storage address
azdrive-storage-connect = Connect
azdrive-storage-yes = Use this storage
azdrive-storage-connected = Connected
azdrive-storage-no-address = A storage address starts with azlin:// and numbers.
azdrive-storage-not-whole = The address is not complete. Copy it again.
azdrive-storage-other-link = This link is not for a storage.
azdrive-storage-silent = The storage does not answer.
azdrive-storage-again = The storage does not answer. Try again.
azdrive-storage-in-use = Another program has this storage open.
azdrive-storage-update = Update AzDrive to use this storage.
azdrive-storage-another = Another storage answers at this address. Ask the provider for a new one.
azdrive-storage-poses = The storage calls itself { $name }, but that is a different one.
azdrive-storage-new-account = New account
azdrive-storage-have-account = I have an account
azdrive-storage-begun = You began a new account here before. “New account” goes on with it.
azdrive-storage-in-already = This computer already has an account here.
azdrive-storage-again-drives = Show my drives
azdrive-storage-name = Your name
azdrive-storage-name-empty = Your name is missing.
azdrive-storage-name-long = This name is too long.
azdrive-storage-name-hidden = This name has a character that cannot be shown.
azdrive-storage-paper-why = Print or save this page first. It brings your account back when no computer with it is left. Whoever has it can take over the account.
azdrive-storage-paper-first = Print or save the page first
azdrive-storage-paper-title = The way back to your account
azdrive-storage-paper-what = Keep this page in a safe place. It brings your account back when no computer with it is left. Whoever has it can take over the account.
azdrive-storage-paper-label = Code
azdrive-storage-paper-qr = Scan this square, or type the lines above.
azdrive-storage-open-account = Open the account
azdrive-storage-join-how = On a computer with your account, open the menu of the drive, then Computers of the account… and Add a computer. Put this code in. Both screens have to show the same six words.
azdrive-storage-copy-code = Copy code
azdrive-storage-line = Line from the other computer
azdrive-storage-continue = Continue
azdrive-storage-no-line = This is not the line from the other computer. Copy it again.
azdrive-storage-other-line = This line is for another storage.
azdrive-storage-code-anew = The code was too old. This is a new one.
azdrive-storage-not-let-in = The other computer has not let this one in yet.
azdrive-camera-use = Use camera
azdrive-camera-stop = Turn camera off
azdrive-camera-point = Point the camera at the code on the other computer.
azdrive-camera-squares = { $have } of { $of }
azdrive-camera-newer = The other computer has a newer version of AzDrive. Update AzDrive on this one.
# A link that somebody has sent (link_window.rs)
azdrive-openlink-title = Open a link
azdrive-openlink-where = The files are in the storage { $storage }.
azdrive-openlink-open = Open
azdrive-openlink-wait = One moment…
azdrive-openlink-not-whole = This link is incomplete. Ask for the whole link.
azdrive-openlink-no-storage = This link does not say which storage it belongs to. Ask for a new one.
azdrive-openlink-in-browser = This link opens in the browser.
azdrive-openlink-browser = Open in the browser
azdrive-openlink-no-browser = The browser did not open.
azdrive-openlink-named = Whoever sent this link sees that you open it.
azdrive-openlink-password = Password
azdrive-openlink-left = { $count ->
    [one] The password is wrong. 1 try left.
   *[other] The password is wrong. { $count } tries left.
}
azdrive-openlink-show = Show
azdrive-openlink-save = Save
azdrive-openlink-save-all = Save all
azdrive-openlink-more = { $count ->
    [one] and 1 more file
   *[other] and { $count } more files
}
azdrive-openlink-wants-files = Somebody asks you for files.
azdrive-openlink-empty = There are no files here.
azdrive-openlink-look-only = These files cannot be saved.
azdrive-openlink-unseen = This file cannot be shown here.
azdrive-openlink-mark = Link { $id } · { $day }
azdrive-openlink-send = Send files
azdrive-openlink-sent = { $count ->
    [one] 1 file sent
   *[other] { $count } files sent
}
azdrive-openlink-not-sent = { $name } was not sent.
azdrive-openlink-broken = This link cannot take files. Ask for a new one.
azdrive-openlink-takes-none = This link takes no files.
azdrive-openlink-full = This link has all the files that it takes.
azdrive-openlink-other-sender = This link takes files from somebody else only.
azdrive-openlink-once-more = Send it again.
azdrive-openlink-too-long = The file or its name is too long.
azdrive-openlink-cancelled = Cancelled
azdrive-openlink-err-other = That did not work: { $why }
azdrive-openlink-ask-message = Your message
azdrive-openlink-ask = Send
azdrive-openlink-ask-file = Please let me in.txt
azdrive-openlink-asked = Sent. Try again when you have an answer.
azdrive-openlink-again = Try again
azdrive-openlink-with-account = Open with my account
azdrive-openlink-stop-gone = This link does not work. It may have ended.
azdrive-openlink-stop-ended = This link has ended.
azdrive-openlink-stop-used = This link was for one download, and it has been used.
azdrive-openlink-stop-blocked = This link is blocked.
azdrive-openlink-stop-paused = This link is paused. Try again later.
azdrive-openlink-stop-early = This link opens on { $when }.
azdrive-openlink-stop-expired = This link has expired.
azdrive-openlink-stop-used-up = This link has reached its limit of downloads.
azdrive-openlink-stop-devices = This link has been opened on too many devices.
azdrive-openlink-stop-today = This link has reached its limit for today. Try again tomorrow.
azdrive-openlink-stop-sign-in = This link is for people with an account. Open it with yours.
azdrive-openlink-stop-no-account = This link is for people with an account at this storage. Add the storage under “Add drive” first.
azdrive-openlink-stop-others = This link is for other people.
azdrive-openlink-stop-ask-first = Whoever sent this link decides who opens it. Say who you are.
azdrive-openlink-stop-newer = This link needs a newer AzDrive. Update it.
azdrive-openlink-stop-tries = Too many wrong passwords. Try again on { $when }.
azdrive-openlink-stop-tries-of-all = Too many wrong passwords were typed for this link. Nobody can open it until { $when }.
azdrive-openlink-stop-memory = This computer has too little free memory for the password. Close other programs and try again.
azdrive-openlink-stop-offline = The storage does not answer. Try again.
azdrive-openlink-stop-busy = The storage is busy. Try again in a moment.
azdrive-openlink-stop-odd = The storage gave an odd answer. Try again.
azdrive-weblink-err-few = Too few servers have kept the link. Try again.

azdrive-devices-menu = Computers of the account…
azdrive-devices-title = Computers of the account
azdrive-devices-loading = Loading…
azdrive-devices-this = This computer
azdrive-devices-this-named = { $name } (this computer)
azdrive-devices-since = Computer added { $when }
azdrive-devices-waits = Computer that counts from { $when }
azdrive-devices-seen = { $number }, last seen { $when }
azdrive-devices-twice = Its key was used on two computers on { $when }. If that was not you, remove it.
azdrive-devices-twice-this = Its key was used on two computers on { $when }. If that was not you, remove this computer on another one.
azdrive-devices-add = Add a computer
azdrive-devices-remove = Remove
azdrive-devices-remove-others = Remove all others
azdrive-devices-ask-remove = Remove “{ $name }”? It can no longer open the drives of this account. Files that are on it already stay there.
azdrive-devices-ask-others = Remove every other computer? None of them can open the drives of this account any more. Files that are on them already stay there.
azdrive-devices-code = Code of the new computer
azdrive-devices-code-how = On the new computer, open Add drive, then Other storage, and choose “I have an account”. Copy its code into this field.
azdrive-devices-needs-passkey = This needs your passkey, and it was not asked for.
azdrive-devices-no-code = This is not the code of a computer. Copy it again.
azdrive-devices-compare = Next
azdrive-devices-words-how = Does the new computer show the same six words?
azdrive-devices-name = Name of the new computer
azdrive-devices-same = The words are the same
azdrive-devices-not-same = They are different
azdrive-devices-line-how = The new computer is in. Put this line into the field on its screen.
azdrive-devices-copy-line = Copy line
azdrive-devices-done = Done
azdrive-locked = “{ $name }” is locked. AzDrive has removed its keys from memory.
azdrive-side-unlock-keys = Unlock
azdrive-side-lock-keys = Lock
azdrive-presence-forget = remove a drive and its keys
azdrive-presence-rotate = make new keys for a drive
azdrive-presence-add-device = let another device open a drive
azdrive-presence-add-code = make another recovery code for a drive
azdrive-presence-remove-code = remove a recovery code of a drive
azdrive-presence-cancelled = Authentication canceled; no changes were made.
azdrive-presence-failed = Authentication failed; no changes were made.
azdrive-presence-unavailable = No changes were made: this device has no Touch ID or lock password, and the drive was not found.
azdrive-presence-name-title = Confirm: { $name }
azdrive-presence-name-what = You are about to { $action }. Because this computer has no fingerprint reader or lock password, type the drive name to continue.
azdrive-presence-name-label = Enter drive name: { $name }
azdrive-presence-name-wrong = Incorrect drive name; no changes were made.
azdrive-presence-name-confirm = Confirm
azdrive-list-folder-failed = Could not open the folder:
azdrive-deleted-for-good = { $count ->
        [one] Deleted one item for good.
       *[other] Deleted { $count } items for good.
    }
azdrive-deleted-with-history = Deleted { $count ->
        [one] one item
       *[other] { $count } items
    }. For { $days } days, “Restore as of…” in the drive's menu can bring { $count ->
        [one] it
       *[other] them
    } back.
azdrive-trashed = { $count ->
        [one] Moved one item
       *[other] Moved { $count } items
    } to the trash. Undo brings { $count ->
        [one] it
       *[other] them
    } back.
azdrive-delete-failed = Could not delete:
azdrive-rename-failed = “{ $name }” could not be renamed:
azdrive-create-failed = “{ $name }” could not be created:
azdrive-undone = Undone
azdrive-restoring-from-trash = Putting back { $count ->
        [one] one item
       *[other] { $count } items
    }…
azdrive-restored-from-trash = { $count ->
        [one] Put one item back where it was.
       *[other] Put { $count } items back where they were.
    }
azdrive-restore-trash-failed = Could not restore from the trash:
azdrive-undo-failed = Could not undo:
azdrive-zipped = Compressed into “{ $name }” ({ $size }).
azdrive-zip-failed = Could not compress:
azdrive-settings-not-saved = The settings could not be saved:
azdrive-index-not-removed = The index could not be removed: { $detail }
azdrive-drives-file-unreadable = The list of drives could not be read: { $detail }
azdrive-name-empty = A name cannot be empty.
azdrive-name-reserved = “{ $name }” is reserved
azdrive-name-forbidden-chars = A name cannot contain any of these characters: \ / : * ? " < > |
azdrive-name-control-chars = A name cannot contain control characters.
azdrive-name-unusable = This computer cannot use this name: { $why }
azdrive-copy-word = Copy

## Periods and lockdowns

azdrive-new-device = A new device was added to “{ $drive }” ({ $member }). Not you? Lock the drive down in AzDrive: the drive's menu, “I was hacked”.
azdrive-recovery-used = The recovery code of “{ $drive }” was used to lock it down. In { $hours ->
        [0] less than an hour
        [one] an hour
       *[other] { $hours } hours
    } ({ $at }) the device that used the code takes over the drive, and every other device loses access. If that was not you, cancel it in AzDrive now.
azdrive-lockdown-pending = A lockdown with the recovery code is pending until { $until }. After that, every other device loses access to this drive. If that was not you, cancel it now with your recovery code.
azdrive-lockdown-cancel = Cancel lockdown
azdrive-period-not-bought = Buying the next month for “{ $drive }” failed { $tries } times in a row: { $why }. AzDrive tries again every hour.
azdrive-lockdown-cancelled = The lockdown with the recovery code was canceled. If you did not start it, someone has your recovery code: make a new one (Drive menu > I was hacked: new keys).

## Use with other programs

azdrive-bridge-copy = Copy
azdrive-bridge-not-set-up = The Azlin Bridge shows an Azlin drive in Finder, Explorer and the file managers.
azdrive-bridge-drive = Drive
azdrive-bridge-address = Your email address (the user name in the other programs)
azdrive-bridge-set-up = Set up
azdrive-bridge-setting-up = Setting up…
azdrive-bridge-needs-drive = Open an encrypted Azlin drive first.
azdrive-bridge-needs-address = Type your email address.
azdrive-bridge-device = Azlin Bridge
azdrive-bridge-start = Start
azdrive-bridge-computer = You set this up in AzDrive on a computer.
azdrive-bridge-what-more = Other programs on this computer get your mail and calendars through it.
azdrive-bridge-change = Change
azdrive-bridge-off = Turn off
azdrive-bridge-remove = Remove
azdrive-bridge-ask-remove = Remove the bridge? Your other programs no longer reach the files, mail and calendars of this drive.
azdrive-bridge-leave-again = Try again
azdrive-bridge-still-in = The bridge was disconnected from “{ $name }”, but its access has not ended yet.
azdrive-bridge-still-in-reason = Reason: { $why }
azdrive-bridge-drives-not-read = The bridge's list of drives cannot be read: { $why }
azdrive-bridge-device-left = The bridge is still in the drive's list of devices. Remove it there. { $why }
azdrive-bridge-new-password = New password
azdrive-bridge-working = One moment…
azdrive-bridge-failed = The bridge could not be changed:
azdrive-bridge-no-sending = To send email from other programs, set up this address in AzMail first. Then press Change and Set up here.
azdrive-bridge-running = The Azlin Bridge is running on this computer: connect to it with these settings and the bridge's password (Finder: Go > Connect to Server; Explorer: Map network drive).
azdrive-bridge-not-running = The Azlin Bridge is set up but not running.
azdrive-bridge-start-failed = The bridge did not start: { $why }
azdrive-bridge-port-taken = Another program uses port { $port } of this computer. The bridge cannot start, and gets a new password at its next start.
azdrive-bridge-renewed = The bridge has a new password. Copy it into your other programs.
azdrive-bridge-readable = Your other programs can read the bridge's access to the drive, because the system's keyring did not answer. Unlock the keyring and start the bridge again.
azdrive-bridge-new-port = Another program uses port { $before }. The bridge now has port { $port }: change it in your other programs first.
azdrive-bridge-mail-waits = { $n ->
    [one] One email is not sent yet.
   *[other] { $n } emails are not sent yet.
}
azdrive-bridge-not-sent = { $n ->
    [one] One email could not be sent. { $why }
   *[other] { $n } emails could not be sent. { $why }
}
azdrive-bridge-still-sending = The bridge is still sending. Turn it off in a few minutes.
azdrive-bridge-mail-later = { $n ->
    [one] One email waits here. It is sent when you start the bridge.
   *[other] { $n } emails wait here. They are sent when you start the bridge.
}
azdrive-bridge-mail-not-counted = AzDrive could not check for unsent emails: { $why }
azdrive-bridge-send-first = Send first
azdrive-bridge-off-keep = Turn off, send later
azdrive-bridge-files = Files (Finder, Explorer)
azdrive-bridge-mail = Mail (Apple Mail, Thunderbird, Outlook)
azdrive-bridge-calendars = Calendars and contacts
azdrive-bridge-copy-all = Copy all settings
azdrive-bridge-every-setting = every setting
azdrive-bridge-copy-password = Copy password
azdrive-bridge-copied = Copied: { $what }.
azdrive-bridge-no-password = The bridge has no password. Press New password.
azdrive-bridge-password-copied = Copied the bridge's password. Paste it where the other program asks for it. It is cleared from the clipboard in a minute.

## Panes

azdrive-pane-details = Details

## Recovery health

azdrive-method-code = Recovery code
azdrive-method-contacts = Trusted contacts
azdrive-method-device = Another device
azdrive-method-passkey = Passkey
azdrive-health-line = { $health ->
        [green] Secured
        [yellow] Partly secured
       *[red] Not secured
    }: { $methods ->
        [one] 1 method
       *[other] { $methods } methods
    }, { $checked ->
        [never] code never checked
       *[other] code checked on { $checked }
    }
azdrive-health-add-method = add a second method
azdrive-health-check-code = check the code (Options > Drives > Test)
azdrive-health-new-code = create another recovery code
azdrive-health-older-code = create another recovery code: this one is the older, shorter kind (128 bits, 26 characters)
azdrive-health-not-registered = the Azlin server does not have the recovery code yet: AzDrive sends it again at every start
azdrive-kit-not-active-yet = You get the emergency kit once the Azlin server knows this code. Until then the code can neither find the drive nor lock it down. AzDrive tries again at every start.
azdrive-enc-key-refused = The Azlin server refused the recovery code of “{ $name }” ({ $why }). Create another code (Drive menu > I was hacked: new keys) and print its kit.
azdrive-invite-title = Add device
azdrive-invite-making = Creating join code…
azdrive-invite-what = Open AzDrive on your other device and choose Add drive > Enter code. Then paste this join code for “{ $name }”, scan the QR code or open the file. The code works once and contains the key of the drive: never send it by email or to someone else.
azdrive-invite-save = Save to file…
azdrive-invite-file-name = AzDrive join code.txt
azdrive-invite-not-made = No join code was made: { $why }
azdrive-invite-seal-damaged = The join code is corrupted. Request a new code.
azdrive-join-invite-left-title = Join code still valid
azdrive-join-invite-left = Joined “{ $name }” and saved its key on this computer. The join code could not be deleted from the drive ({ $why }), so it still works: anyone who has it can open the key. If someone else may have seen it, make new keys: Drive menu > I was hacked: new keys.
azdrive-add-joining = Joining the drive…
azdrive-add-not-joined = Could not join the drive: { $why }
azdrive-method-code-checked = Checked on { $on }
azdrive-method-code-no-checks = no more checks
azdrive-method-code-next = next check on { $on }
azdrive-method-code-never = Never checked: create another recovery code
azdrive-method-contacts-none = None
azdrive-method-contacts-handed = { $handed } of { $total } shares handed over ({ $names })
azdrive-method-contacts-too-few = { $handed } of { $total } shares handed over ({ $names }): two are needed to restore the code
azdrive-method-devices = { $count ->
        [0] None known
        [one] 1 other device has the key
       *[other] { $count } other devices have the key
    }
azdrive-method-passkey-later = Not available yet
azdrive-methods-warning = Fewer than two recovery methods: if you lose the only one, you are locked out of the drive. Add trusted contacts or another device.

## The emergency kit and the drills

azdrive-kit-title = Azlin Emergency Kit
azdrive-kit-generic-name = your Azlin drive
azdrive-kit-only-key = This is the only key to your files. Azlin can't reset it: without this code and without your devices, nobody can open them, not even Azlin.
azdrive-kit-keep-apart = Keep it apart from your computers and phones: in a drawer at home, in a safe, or on a USB stick kept somewhere safe. Never type it into a website and never send it to anyone.
azdrive-kit-how-to-use = To use it, in AzDrive: the drive's menu, then “Unlock with recovery code” on a computer the drive is on, or “Lock down with recovery code” when your devices are lost or in someone else's hands.
azdrive-kit-whoever-has-it = Anyone who has this page can request your drive. Your devices are notified at once and have 48 hours to stop the recovery.
azdrive-kit-code-label = Recovery code
azdrive-kit-qr-label = Recovery code as QR code
azdrive-kit-for-drive = For the drive “{ $name }”, made on { $made }.
azdrive-kit-for-generic = For { $name }, made on { $made }.
azdrive-kit-no-pdf = The PDF could not be created.
azdrive-kit-print = Print…
azdrive-kit-save-pdf = Save as PDF…
azdrive-kit-usb = Save to USB stick…
azdrive-kit-take-photo = Or take a photo of this QR code with your phone and keep it offline.
azdrive-kit-print-open = The kit is open in your PDF viewer. Print it from there. AzDrive deletes this copy when you close the dialog.
azdrive-kit-print-failed = The kit could not be opened for printing: { $why }
azdrive-kit-saved = Saved { $name }
azdrive-kit-not-saved = The kit was not saved.
azdrive-kit-usb-title = Save to USB stick
azdrive-kit-writing = Saving to { $folder }…
azdrive-kit-written = Saved on the stick: { $path }
azdrive-kit-not-written = Could not save the kit: { $why }
azdrive-drill-what = Type the recovery code of “{ $name }” from your emergency kit (any case, with or without dashes). AzDrive checks it on this computer and does not store it.
azdrive-drill-code = Recovery code
azdrive-drill-later = Later
azdrive-drill-stop = Stop checks
azdrive-drill-check = Check
azdrive-drill-title = Do you still have your emergency kit?
azdrive-drill-passed-title = Emergency kit works
azdrive-drill-passed-next = That is the recovery code of “{ $name }”. AzDrive asks again on { $day }.
azdrive-drill-passed = That is the recovery code of “{ $name }”.
azdrive-drill-not-the-code = That is not this drive's recovery code. If your kit is lost, create another code (Drive menu > I was hacked: new keys) and print its kit.
azdrive-drill-not-a-code = Invalid recovery code: expected 52 letters and digits in 13 groups of four. A code of 26 letters and digits in five groups, made before 2026-12, works too.
azdrive-drill-not-this-drives = That is not this drive's recovery code.
azdrive-drill-wrap-of-another-key = This code belongs to a different drive key than the one on this computer, so it cannot unlock the drive here. Get a join code from a computer with the current key, or create another code with “I was hacked: new keys”.
azdrive-drill-not-checked = The code could not be checked
azdrive-drill-stopped = No more checks of the recovery code: two printed shares are a second way to recover it.
azdrive-method-test = Test
azdrive-method-add = Add…
azdrive-method-remove = Remove
azdrive-method-count-again = Count again
azdrive-recovery-none = No encrypted drive yet. To encrypt an Azlin drive, choose “Encrypt this drive” in its menu.
azdrive-recovery-section = Recovery
azdrive-recovery-held-section = Shares you hold for others

azdrive-devices-not-counted = The other devices were not counted: { $why }

## Trusted contacts

azdrive-contacts-no-name = Person { $n } has no name.
azdrive-contacts-old-key = That contact key is from an older AzDrive and cannot be used any more. Ask { $name } to update AzDrive and to send a new contact key file.
azdrive-contacts-file-too-large = The file for { $name } has { $len } bytes. A contact key file has { $cap } bytes at most, so this is not a contact key file.
azdrive-contacts-file-truncated = The file for { $name } is cut short: it has { $have } bytes and a contact key file has { $want }. Copy the whole file again.
azdrive-contacts-file-not-a-key = The file for { $name } is not a contact key file. Ask { $name } for the file that AzDrive saves under Options > Drives > Become trusted contact.
azdrive-contacts-file-newer = The key file for { $name } is of version { $found }, and this AzDrive reads up to version { $newest }. Update AzDrive.
azdrive-contacts-file-other-suite = The contact key of { $name } is of the wrong kind (suite { $found } instead of 4). Ask { $name } to update AzDrive and to send a new contact key file.
azdrive-contacts-file-damaged = The key file for { $name } is damaged. Ask { $name } to send it again.
azdrive-contacts-file-unreadable = The file for { $name } could not be read: { $why }
azdrive-contacts-key-twice = { $name } has the same contact key as someone above.
azdrive-contacts-two-shares = Two shares are needed to restore the code: paste the replies of two contacts, or type their printed shares.
azdrive-contacts-shares-no-code = These two shares do not fit together: one is mistyped, or belongs to an older recovery code.
azdrive-contacts-label-drive = the drive “{ $name }”
azdrive-contacts-label-generic = an Azlin drive
azdrive-share-title = Azlin Recovery Share
azdrive-share-subtitle = Share { $index } of { $of }, for { $name }, made on { $day }.
azdrive-share-one-of-three = This is one of three recovery shares for { $drive }. One share cannot unlock it alone; any two together restore the recovery code.
azdrive-share-keep-safe = Keep it somewhere safe. The owner of the drive may ask you for it one day, when their computers and their kit are lost. Give it only to them: meet them, or call them on a number you know - never because of an email or a message you did not expect.
azdrive-share-how-to-use = They type the text below into AzDrive (the drive's menu, then “Recover with trusted contacts”), or scan the QR code. Their devices are told, and the recovery waits 48 hours.
azdrive-share-label = Share
azdrive-share-qr-label = Share as QR code
azdrive-contacts-forgotten = The trusted contacts are no longer counted. Two of their shares still restore the recovery code: to make them useless, create another code (Drive menu > I was hacked: new keys).
azdrive-contacts-copied = Copied: paste it into a message to that person.
azdrive-contacts-add-what = Three trusted contacts each get a share of the recovery code. Two shares together recover the code, one alone is useless. A recovery waits 48 hours, so that your devices can cancel it.
azdrive-contacts-add-keys = For someone with AzDrive, choose the contact key file their AzDrive made (Options > Drives > Become trusted contact). Leave it empty to print their share instead.
azdrive-contacts-add-code = Your recovery code (from the emergency kit)
azdrive-contacts-person = Person { $n }
azdrive-contacts-name = Name
azdrive-contacts-key-placeholder = Contact key file (empty: print)
azdrive-contacts-choose = Choose…
azdrive-contacts-choose-title = Contact key file
azdrive-contacts-make = Create shares
azdrive-contacts-add-title = Trusted contacts for “{ $name }”
azdrive-contacts-made-what = Give each person their share. A sealed share opens only in their AzDrive, so you can send it in any message. Hand over a printed share in person.
azdrive-contacts-made-row = { $name } - share { $index } of { $of }
azdrive-contacts-made-row-handed = { $name } - share { $index } of { $of } (handed over)
azdrive-contacts-done = Done
azdrive-contacts-made-title = Shares of “{ $name }”
azdrive-contacts-key-title = Contact key
azdrive-contacts-key-what = Save this public key as a file and send the file to the person who asked you to be a trusted contact. Only this computer can open the share they send back: save it under Options > Drives > Accept share.
azdrive-contacts-key-file = { $name } ({ $size } bytes)
azdrive-contacts-key-save = Save key file…
azdrive-contacts-key-saved = Saved { $name }: send the file to that person.
azdrive-contacts-text-cut = { $start } … ({ $total } characters: Copy takes all of them)
azdrive-contacts-help-title = Help with recovery
azdrive-contacts-help-what = Paste the request your contact sent you (it starts with azlin-recover:).
azdrive-contacts-take-title = Accept share
azdrive-contacts-take-what = Paste the share someone sent you (it starts with azlin-share:). It stays sealed on this computer; only your key opens it.
azdrive-contacts-continue = Continue
azdrive-contacts-answer-what = Someone is asking for your share of a recovery code. Scammers pretend to be friends: meet the owner, or call them on a number you know. Answer only if they asked for it themselves and their screen shows this safety number:
azdrive-contacts-answer-safe = Your share alone cannot unlock the drive. The owner's devices are notified and have 48 hours to stop the recovery.
azdrive-contacts-send-answer = Send them this answer:
azdrive-contacts-numbers-match = Numbers match: { $label } ({ $day })
azdrive-contacts-numbers-match-older = Older share: { $label } ({ $day })
azdrive-contacts-answer-title = Check who is asking
azdrive-contacts-recover-test-what = To test your trusted contacts, send this request to two of them. The answers are checked on this computer; the drive is not locked.
azdrive-contacts-recover-what = Send this request to two of your trusted contacts, and call them or meet them: they answer only when their screen shows this safety number.
azdrive-contacts-answers = Their answers (azlin-share-reply:...), or printed shares (S1-..., S2-...)
azdrive-contacts-recover = Recover
azdrive-contacts-test-title = Test trusted contacts of “{ $name }”
azdrive-contacts-recover-title = Recover “{ $name }”
azdrive-contacts-rebuilt-what =
    Your trusted contacts recovered the code for “{ $name }”. The lockdown is pending{ $until ->
        [none] { "" }
       *[other] { " " }until { $until }
    }: your other devices are alerted and can cancel it. After that, unlock the drive on this computer with the recovered code (Drive menu > Unlock with recovery code).
azdrive-contacts-write-it-down = Write it down, or save a new emergency kit:
azdrive-contacts-rebuilt-title = Recovery code restored
azdrive-contacts-check-code-first = This computer does not know the drive's recovery key yet: check the code once first (Options > Drives > Test).
azdrive-contacts-no-share-held = This computer holds no share for anyone. Accept a share first.
azdrive-contacts-not-a-request = That is not a request (azlin-recover:...).
azdrive-contacts-old-request = That request is from an older AzDrive. Ask the sender to update AzDrive and to send a new request.
azdrive-contacts-not-a-share = That is not a sealed share (azlin-share:...).
azdrive-contacts-err-not-a-share = not a sealed share
azdrive-contacts-err-other-key = it is sealed for a different key than this computer has
azdrive-contacts-err-not-a-request = not a request
azdrive-contacts-err-damaged = the share kept is damaged
azdrive-contacts-err-key-gone = this computer no longer has the key for that share
azdrive-contacts-no-key = No contact key was made: { $why }
azdrive-contacts-taken = You hold share { $index } of { $of } of the recovery code of { $label }. If the owner ever asks you for it: Options > Drives > Help with recovery.
azdrive-contacts-not-taken = The share was not accepted: { $why }.
azdrive-contacts-no-answer = No answer was made: { $why }.
azdrive-contacts-no-request = No recovery request was made: { $why }
azdrive-contacts-old-code = The two shares give a code, but not the current one of this drive. Add the contacts again.
azdrive-contacts-tested-title = Trusted contacts work
azdrive-contacts-tested = Two shares restore this drive's recovery code. The drive was not locked.
azdrive-contacts-held-key-only = Contact key sent, no share received yet
azdrive-contacts-held-taken = A share of { $label }, accepted on { $day }
azdrive-contacts-held = A share of { $label }
azdrive-contacts-held-none = None. When someone asks you to be a trusted contact, create a key here.
azdrive-contacts-be-contact = Become trusted contact…
azdrive-contacts-take = Accept share…
azdrive-contacts-help = Help with recovery…

## Encrypted drives

azdrive-enc-err-no-key = this computer has no key for this drive
azdrive-enc-err-no-index = this version of AzDrive cannot open encrypted drives
azdrive-enc-err-device-no-key = This device has no key for the drive.
azdrive-enc-err-made-later = This drive did not exist yet at that time. Choose a later date.
azdrive-enc-err-code-mismatch = That recovery code does not match the drive's recovery key.
azdrive-enc-err-no-lockdown-pending = No lockdown is pending any more: either it was canceled, or its time ran out and the drive was handed over. The Azlin server does not say which. Check the drive's list of devices.
azdrive-enc-err-no-recovery-key = The Azlin server has no recovery key for this drive: its recovery code was made by an older AzDrive.
azdrive-enc-groups-and = { $rest } and { $last }
azdrive-enc-confirm-title = Encrypt “{ $name }”?
azdrive-enc-confirm-cannot-tell = This drive already has files and shows no visible key files, and this computer has no key for it. If the drive is already encrypted, stop here and use “Unlock with recovery code…”. Encrypt only if it was never encrypted before.
azdrive-enc-confirm-1 = Its files are encrypted on this computer before they are uploaded. Azlin sees neither their contents nor their names or folders.
azdrive-enc-confirm-2 = This computer keeps the drive's key in its keychain. Other computers get it with a join code from one that has it.
azdrive-enc-confirm-3 = You get a RECOVERY CODE: the only way back in when every computer with the key is lost. Azlin cannot reset it.
azdrive-enc-confirm-4 = Then the files already on the drive are encrypted. This runs in the background and continues where it stopped if AzDrive closes.
azdrive-enc-encrypt = Encrypt
azdrive-enc-hide = Hide
azdrive-enc-sheet-check = The code is hidden now. To check your copy, type groups { $groups } from it:
azdrive-enc-sheet-next = Save the code first. The next step hides it and asks for groups { $groups }, typed from your copy: the printed kit, the saved file or your password manager.
azdrive-enc-sheet-hide = Hide code and check
azdrive-enc-sheet-show = Show code again
azdrive-enc-group = Group { $n }
azdrive-enc-written-down = I have written it down
azdrive-enc-sheet-title = Recovery code
azdrive-enc-unlock-what = This computer has no key for this drive. Type the drive's recovery code (any case, with or without dashes) to save the key here.
azdrive-enc-unlock = Unlock
azdrive-enc-unlock-title = Unlock “{ $name }”
azdrive-enc-lock-down = Lock down
azdrive-enc-lockdown-title = Lock down “{ $name }”
azdrive-enc-rotate-title = New keys for “{ $name }”?
azdrive-enc-rotate-when = Use this when a computer, a phone or a key of this drive may be in someone else's hands.
azdrive-enc-rotate-1 = 1. The drive is locked down: every other computer, every key and every shared link loses access at once.
azdrive-enc-rotate-2 = 2. The drive gets a new key, and you get a NEW RECOVERY CODE. The old code stops working. So do the other recovery codes you made (printed kits) and the shares your trusted contacts hold.
azdrive-enc-rotate-3 = 3. After that, your other computers must join again with a new join code from this one, and links must be shared again. Incoming mail gets a new drop key.
azdrive-enc-rotate-then = Re-encrypt every file afterwards (recommended). Then the current files no longer open with the old key.
azdrive-enc-rotate-history = Older versions of your files and the trash stay readable after the change, so you can still restore an earlier day. Until they expire, they also stay readable to anyone who had the old key and can reach your storage. New keys do not change that.
azdrive-enc-rotate-button = Lock down, change keys
azdrive-enc-reencrypt-title = Re-encrypt every file?
azdrive-enc-reencrypt-why = Recommended if someone else had access. “{ $name }” has a new key now, but each file still has its own old file key: anyone who copied the drive's data and its old key before the lockdown could read those copies. Older versions in the drive's history stay readable with the old key until they expire.
azdrive-enc-reencrypt-how = Re-encrypting writes every file anew with new keys. It runs in the background and continues where it stopped if AzDrive closes.
azdrive-enc-reencrypt-button = Re-encrypt everything
azdrive-enc-only-azlin = Only an Azlin drive can be encrypted.
azdrive-enc-only-azlin-lockdown = Only an Azlin drive can be locked down.
azdrive-enc-rotating-title = Changing keys
azdrive-enc-rotating = Locking the drive down, then making its new key and recovery code…
azdrive-enc-reencrypting = The files of “{ $name }” are being re-encrypted in the background.
azdrive-enc-encrypting-title = Encrypting drive
azdrive-enc-encrypting = Creating the drive's keys (a few seconds)…
azdrive-enc-groups-wrong = Groups { $groups } do not all match the code. Check your copy: the setup finishes once they match.
azdrive-enc-migrating-title = Encrypting files
azdrive-enc-migrating = The files of “{ $name }” are being encrypted. You can hide this window: it continues in the background, and where it stopped if AzDrive closes.
azdrive-enc-unlocking-title = Unlocking drive
azdrive-enc-unlocking = Opening the drive's key with the recovery code…
azdrive-enc-not-encrypted = The drive was not encrypted
azdrive-enc-unlocked = “{ $name }” is unlocked on this computer.
azdrive-enc-not-unlocked = The drive was not unlocked
azdrive-enc-migrated = { $count ->
        [one] One file
       *[other] { $count } files
    } of “{ $name }” { $count ->
        [one] is
       *[other] are
    } encrypted{ $skipped ->
        [0] { "" }
        [one] ; one left as it was (other contents under its name, or a name an encrypted drive cannot take)
       *[other] ; { $skipped } left as they were (other contents under their names, or names an encrypted drive cannot take)
    }.
azdrive-enc-migrated-changed = Some files changed in the meantime. Choose “Encrypt” again to encrypt them too.
azdrive-enc-migrate-stopped = Encrypting files for “{ $name }” paused: { $why }. It will resume from here next time.
azdrive-enc-rotated = “{ $name }” is locked down and has new keys. Removed: { $members } other devices and invites, { $codes } recovery codes, { $links } share links. The shares of your trusted contacts no longer work: add the contacts again.
azdrive-enc-not-rotated = The new keys are not finished
azdrive-enc-not-rotated-why = { $why }. Try again on this computer: the key change continues where it stopped. Until it is done, do not rely on the old recovery code. Keep the code shown at the end.
azdrive-enc-rotated-left-over = The new keys are in place. Some leftovers of the change could not be deleted. They do no harm, and the next key change deletes them: { $what }
azdrive-enc-reencrypted = { $count ->
        [one] One file
       *[other] { $count } files
    } of “{ $name }” { $count ->
        [one] has
       *[other] have
    } new keys. The current files no longer open with the old key. Their older versions and the trash still do, until they expire.
azdrive-enc-reencrypt-damaged = { $count ->
        [one] One damaged file was
       *[other] { $count } damaged files were
    } left as they were.
azdrive-enc-reencrypt-stopped = Re-encrypting “{ $name }” paused: { $why }. It will resume from here next time.
azdrive-enc-key-not-registered = The recovery code of “{ $name }” is not registered yet ({ $why }). AzDrive sends it again at the next start and every day. Until then it unlocks the drive's files but cannot lock the drive down.
azdrive-enc-locked-title = “{ $name }” is locked down
azdrive-enc-locked = The lockdown with the recovery code is pending{ $until ->
        [none] { "" }
       *[other] { " " }until { $until }
    }: for now nothing can be written to the drive, and a device of the owner can still cancel it. After that, every other device and key loses access, and this computer keeps the drive.
azdrive-enc-not-locked = The drive was not locked down
azdrive-enc-checking-title = Checking recovery code
azdrive-enc-checking = Checking the drive's recovery key against the code (a few seconds)…
azdrive-enc-lockdown-bad-code = The recovery code is not valid, or this drive has no Azlin server. A code has 52 characters in 13 groups of four, or 26 in five groups if it was made before 2026-12.
azdrive-enc-locking-title = Locking down drive
azdrive-enc-locking = Signing the lockdown with the recovery code…

## A user's own errors

azdrive-err-not-found = “{ $name }” does not exist.
azdrive-err-link-out = “{ $name }” is not opened: a link here leads out of the synced folder, and someone else can have made it.
azdrive-err-invalid-name = “{ $name }” is not a valid name: { $reason }
azdrive-err-range = The requested range is outside “{ $name }”.
azdrive-err-io = File error: { $detail }
azdrive-err-unsupported = Not supported yet: { $detail }

## The sync on a metered network

azdrive-sync-status-metered = Paused (metered network)
azdrive-sync-status-locked = Paused: the drive is locked

## Encrypted drives at the purchase

azdrive-enc-your-new-drive-encrypted = Your new drive is encrypted on this computer: nobody else can open its files, not even Azlin. This recovery code is the only way back in when every computer with the drive is lost.
azdrive-enc-write-down-print-save = Write it down, print it or save the emergency kit, and keep it away from this computer. It is not stored anywhere and is shown only this once.
azdrive-enc-from-computer-lost-drive = From a computer that lost access, the recovery code starts a 48-hour lockdown. During that time nothing can be written to the drive, and the recovery code can cancel it. After that, every other device and key loses access and only this computer keeps the drive.
azdrive-enc-lockdown-started-recovery-code = A lockdown started with the recovery code can only be canceled using the recovery code. Enter the drive's recovery code from its emergency kit.
azdrive-enc-cancel-lockdown = Cancel lockdown
azdrive-enc-your-current-recovery-code = Your current recovery code, if you have it
azdrive-enc-token-server-takes-new = The Azlin server accepts the new code only when signed by the current one. Without it, the drive still gets new keys, but the old code can keep locking down the drive and canceling lockdowns.
azdrive-enc-sheet-title-new = Recovery code of your new drive
azdrive-enc-code-copied = Copied: paste it into your password manager now - the clipboard is cleared in a minute.
azdrive-enc-cancel-title = Cancel lockdown of “{ $name }”
azdrive-enc-finishing-title = Finishing encryption
azdrive-enc-finishing = Creating a new recovery code. The earlier one was never confirmed and stops working…
azdrive-enc-setting-up-title = Setting up encryption
azdrive-enc-setting-up = Every file of the drive is encrypted on this computer before it leaves it. Creating the drive's keys and its recovery code (a few seconds)…
azdrive-enc-new-drive-ready = “{ $name }” is ready: encrypted on this computer, its emergency kit set up.
azdrive-enc-err-keeps-previous-code = the Azlin server keeps the drive's previous recovery code. It accepts a new one only together with the current one: type that under “I was hacked: new keys”
azdrive-enc-not-current-code = That is not the current recovery code. Older codes no longer work.
azdrive-enc-new-drive-not-encrypted = { $why }. The drive was created, but it is not encrypted yet. Choose “Encrypt this drive…” from its menu before adding files.
azdrive-enc-new-drive-encrypted-elsewhere = { $name } was encrypted on the computer it was bought on. Open it here with a join code from that computer, or with its recovery code: “Unlock with recovery code…” in its menu.
azdrive-enc-new-code-old-key = The recovery key stored for “{ $name }” belongs to a different drive key than the one on this computer. Get a join code from a device with the current key, or unlock with the recovery code. Nothing was changed.
azdrive-enc-new-code-wrap-moved = The recovery key for “{ $name }” was changed elsewhere at the same time, so it was not replaced. Open the drive again and try once more.
azdrive-enc-new-code-failed = A new recovery code for “{ $name }” was not created: { $why }. The drive is encrypted and your files are not affected. AzDrive tries again the next time you open the drive.
azdrive-enc-no-token-server-here = The drive's Azlin server is not known here.
azdrive-enc-cancelling-title = Canceling lockdown
azdrive-enc-cancelling = Signing the cancelation with the recovery code…

## Lockdowns, the metered network, paper

azdrive-lockdown-needs-encryption = Canceling this lockdown needs the recovery code. This AzDrive was built without encryption and cannot read it.
azdrive-sync-metered-note = On a metered network, files over { $mb } MB wait for an unmetered one.
azdrive-sync-anyway = Sync anyway on this network
# Options > Drives > Sync: this computer's state and the sync's pace by it (its client health).
azdrive-sync-health = This computer: { $state } - { $pace }
azdrive-sync-health-mains = on mains power
azdrive-sync-health-battery = on battery
azdrive-sync-health-battery-level = on battery, { $percent }%
azdrive-sync-health-low-power = Low Power Mode
azdrive-sync-health-hot = running hot
azdrive-sync-health-hotspot = on a phone's hotspot
azdrive-sync-health-metered = on a metered network
azdrive-sync-health-low-data = Low Data Mode
azdrive-sync-health-offline = offline
azdrive-sync-health-full = syncing at full speed
azdrive-sync-health-gentle = syncing at reduced speed
azdrive-sync-health-slow = syncing slowly, big files wait
azdrive-sync-health-waits = waiting for a network
azdrive-paper-send-to = Send it to:

## A banned drive, a drive's space

azdrive-ban-refused = This drive is banned ({ $reason }): it takes no uploads, new folders or links. Copy your files to this computer before the drive is closed.
azdrive-ban-sync-paused = Uploads paused: this drive is banned ({ $reason }) and cannot accept new files.
azdrive-ban-copy-folder = Azlin drive
azdrive-ban-copy-everything = Copy everything…
azdrive-ban-copy-title = Copy everything to this computer
azdrive-ban-copy-not-opened = The drive could not be opened to copy its files.
azdrive-archive-grace = “{ $drive }” was paid until { $paid }. It stays writable until { $read_only }, then it is read-only. On { $locked } it is locked: its files are moved to one offline copy and come back only after payment, which can take some days. Renew it to keep it as it is.
azdrive-archive-read-only = “{ $drive }” is read-only since { $read_only } because it is unpaid: its files can still be read and copied. On { $locked } it is locked: its files are moved to one offline copy and come back only after payment, which can take some days. Renew it now, or keep a copy of your files on this computer.
azdrive-archive-rescue-running = AzDrive is copying this drive's files to { $folder }: { $copied } of { $total } so far.
azdrive-archive-rescue-done = Every file of this drive is copied to { $folder }.
azdrive-archive-rescue-missing = { $missing ->
        [one] 1 file is
       *[other] { $missing } files are
    } not copied to { $folder } yet ({ $names }). AzDrive tries again at the next check.
azdrive-archive-rescue-no-space = This computer has too little free space to copy the drive: { $needed } needed, { $free } free. Free some space, or copy it elsewhere with “Copy everything to this computer”.
azdrive-archive-rescue-why-disk-space = could not read available disk space
azdrive-archive-rescue-note-room-unknown = the free space of the disk could not be read, so the copy starts without checking it ({ $why })
azdrive-archive-rescue-note-unrecorded = { $count ->
        [one] 1 file was
       *[other] { $count } files were
    } in the folder and may not come from this copy: kept unchanged, not updated from the drive
azdrive-archive-rescue-problem-record = AzDrive did not copy this drive's files to { $folder }: the backup record cannot be read ({ $why }). AzDrive tries again at the next check.
azdrive-archive-rescue-problem-list = AzDrive could not copy this drive's files to { $folder }: the drive's list cannot be read ({ $why }). AzDrive tries again at the next check.
azdrive-archive-open-copy = Open copy
azdrive-archive-locked = “{ $drive }” was locked on { $locked } because it stayed unpaid since { $paid }: its files were moved to one offline copy. To get it back, prove that it is yours and pay for the time it was kept for you ({ $months ->
        [one] 1 month
       *[other] { $months } months
    }). Restoring it can take some days. Files you copied to this computer stay where they are.
azdrive-archive-locked-proven = You have proven that “{ $drive }” is yours. It was locked on { $locked } after staying unpaid since { $paid }: pay at least { $months ->
        [one] 1 month
       *[other] { $months } months
    } to get it back. Restoring it can take some days.
azdrive-archive-restore-pending = Your payment arrived: “{ $drive }” is being brought back from its offline copy. This can take some days; AzDrive opens it as soon as it is back.
azdrive-archive-back = “{ $drive }” is restored and can be used again.
azdrive-archive-get-back = Get drive back
azdrive-archive-pay = Pay and restore
azdrive-archive-proving = Proving that “{ $drive }” is yours…
azdrive-archive-proof-failed = Could not prove that “{ $drive }” is yours: { $why }
azdrive-archive-no-key-here = This computer has no key of “{ $drive }”. Type the drive's recovery code to prove it is yours.
azdrive-archive-no-key-at-all = “{ $drive }” has neither a recovery code nor a device key to verify ownership, so it cannot be restored.
azdrive-archive-wrong-key = That key does not belong to “{ $drive }”: use the recovery code of this drive, or a computer that used it before it was locked.
azdrive-archive-try-again = Proving that “{ $drive }” is yours took too long. Try again.
azdrive-archive-not-locked = “{ $drive }” is already unlocked.
azdrive-archive-not-paid = The payment for “{ $drive }” has not arrived yet. Once it has, AzDrive asks for the drive again.
azdrive-archive-other-tier = This payment is for a different size than “{ $drive }”. A locked drive comes back in its own size; you can change it after that.
azdrive-archive-code-title = Get “{ $name }” back
azdrive-archive-code-why = This drive was locked because it stayed unpaid. Azlin stores no names or addresses, so only the drive's recovery code proves that it is yours. Type it, then pay to get the drive back.
azdrive-archive-sync-locked = Locked since { $locked }: its files are in one offline copy, the ones here stay
azdrive-archive-sync-restoring = Being restored from its offline copy
azdrive-unpaid-promise = { $grace } days after the paid period ends, the drive becomes read-only. { $read_only } days after that (day { $lock }), it is locked and its files are moved to one offline copy. Paying restores them.
azdrive-usage-available = { $about ->
        [yes] about { $size } available
       *[no] { $size } available
    }
azdrive-usage-used = { $about ->
        [yes] about { $used } used of { $quota } (estimated on this computer)
       *[no] { $used } used of { $quota }
    }
azdrive-usage-original = your files are { $size } before compression
azdrive-usage-nearly-full = “{ $name }” is nearly full ({ $about ->
        [yes] about { $used } of { $quota } used, counted after compression, estimated on this computer
       *[no] { $used } of { $quota } used, counted after compression
    }): free up space{ $bigger ->
        [none] .
       *[other] { " " }or move it to { $bigger } (Renew, then choose it).
    }
azdrive-usage-full = “{ $name }” is full ({ $about ->
        [yes] about { $used } of { $quota } used, counted after compression, estimated on this computer
       *[no] { $used } of { $quota } used, counted after compression
    }): new files are refused until space is freed{ $bigger ->
        [none] .
       *[other] { " " }or the drive moves to { $bigger } (Renew, then choose it).
    }

## Cash by post

azdrive-cash-waiting = Waiting for your letter. AzDrive checks once a day.
azdrive-cash-bought = Azlin storage{ $months ->
        [0] { "" }
        [one] { " " }for 1 month
       *[other] { " " }for { $months } months
    }
azdrive-cash-bought-tier = Azlin storage, { $tier }{ $months ->
        [0] { "" }
        [one] { " " }for 1 month
       *[other] { " " }for { $months } months
    }
azdrive-cash-copy-title = Azlin cash order - your copy
azdrive-cash-copy-subtitle = Checkout { $checkout }, made on { $made }.
azdrive-cash-copy-bought = You bought: { $bought }. The amount: { $amount } ({ $words }).
azdrive-cash-copy-keep = Keep this page. AzDrive adds your drive once the money has arrived.
azdrive-cash-copy-daily = Cash by post takes a few days. AzDrive checks once a day and sends no notification, so look again in a day or two.
azdrive-cash-copy-lost = If this computer is lost: open AzDrive on another computer, choose Add drive > Enter code, then type the code below or scan its QR code.
azdrive-cash-copy-key = The claim code is the key to the drive: whoever has it can add the drive. Keep this page like a key, never send the code to anyone and never post it with the cash.
azdrive-cash-copy-label = Claim code
azdrive-cash-copy-qr = The same claim code as a QR code. Scan it with a phone's camera and enter the text it shows in AzDrive.
azdrive-cash-slip-amount = Amount: { $amount } - { $words }.
azdrive-cash-slip-envelope = Put this slip and exactly { $amount } in cash in the envelope.
azdrive-cash-slip-send = Send it to the address above. Azlin activates the order when the letter has arrived. This slip holds no key to the drive.
azdrive-cash-slip-expires = The order expires on { $day } if no letter has arrived by then.
azdrive-cash-slip-title = Azlin cash order - slip to post
azdrive-cash-slip-subtitle = For checkout { $checkout }, { $amount }, made on { $made }.
azdrive-cash-slip-label = Activation code
azdrive-cash-slip-qr = The same activation code as a QR code. Azlin scans it when your letter arrives.
azdrive-cash-ended = Your cash order ended: { $why }.
azdrive-cash-no-token-server = No Azlin server is set to ask for the drive: start AzDrive with --token-url or set AZLIN_TOKEN_URL.
azdrive-cash-unreadable-code = AzDrive cannot read this code ({ $detail }). Type the claim code as printed on your copy, or scan its QR code.
azdrive-cash-print-open = The page is open in your PDF viewer. Print it from there. AzDrive deletes this copy at its next start.
azdrive-cash-both-pages = Save or print both pages. Keep your copy; post the slip with exactly { $amount } in cash to the address on it.
azdrive-cash-claim-code-is = Your claim code (it is on your copy too). Use it to add the drive on another computer:
azdrive-cash-save-copy = Save copy as PDF…
azdrive-cash-print-copy = Print copy…
azdrive-cash-save-slip = Save slip as PDF…
azdrive-cash-print-slip = Print slip…
azdrive-cash-your-copy = Your copy
azdrive-cash-the-slip = Slip
azdrive-cash-orders = Cash orders

## Add a drive

azdrive-add-claim-code = Claim code or join code
azdrive-add-loading-storage-tiers = Loading plans…
azdrive-add-loading-payment-options = Loading payment methods…
azdrive-add-paying-happens-payment-page = You pay in your browser. This window waits for the drive.
azdrive-add-voucher-buys-new-drive = A voucher buys a new drive with the plan it names, otherwise with the plan chosen under Buy storage.
azdrive-add-no-payment-method-app = This app has no payment method for this country. The payment page opens in your browser.
azdrive-add-pay = Pay with
azdrive-add-name-card = Name on card
azdrive-add-choose-source-first = Choose a source first.
azdrive-add-azdrive-browses-source-does = Read-only: AzDrive cannot change this source.
azdrive-add-name = Name
azdrive-add-wait-step = Wait until the current step is done.
azdrive-add-back = Back
azdrive-add-title = Add drive
azdrive-add-buy-title = Buy storage
azdrive-add-sources-title = Connect data source
azdrive-add-claim-title = Enter code
azdrive-add-keys-again = Enter keys of “{ $name }” again
azdrive-add-connect = Connect { $name }
azdrive-add-buy-detail = Azlin cloud storage from 100 GB - the first month is free
azdrive-add-connect-title = Connect data source
azdrive-add-connect-detail = S3, WebDAV, FTP, Google Drive, Dropbox, GitHub, databases …
azdrive-add-claim-button = Enter code
azdrive-add-claim-detail = From another computer, or for a drive paid in cash
azdrive-add-connection-info = Passwords, tokens and keys stay in the keychain of this computer.
azdrive-add-country-info = The country decides about currency, price, taxes and payment methods. AzDrive saves it on this computer only.
azdrive-add-every-file-info = Files are compressed and encrypted on this computer before they are uploaded. Only the compressed size counts: photos (JPEG) take about a fifth less, documents a fifth to two fifths less.
azdrive-add-drive-paid-cash-info = The claim code is on your copy of a cash order; a join code comes from another device that has the drive. After a cash payment AzDrive checks once a day whether the money has arrived. Up to three computers can use one claim code within 30 days of its first use.
azdrive-add-pick-up = Add drive
azdrive-add-azlin-storage = Azlin cloud storage
azdrive-add-tiers-failed = The plans could not be loaded: { $why }
azdrive-add-try-again = Try again
azdrive-add-price-on-request = price on request
azdrive-add-pay-yearly = Pay yearly
azdrive-add-pay-yearly-saves = Pay yearly (saves { $percent } %)
azdrive-add-sold-by-the-year = Sold by the year only.
azdrive-add-open-again = Open page again
azdrive-add-stop-waiting = Stop waiting
azdrive-add-check-again = Check again
azdrive-add-test-drive = Create test drive
azdrive-add-have-voucher = Redeem voucher
azdrive-add-open-browser = Open in browser instead
azdrive-add-test-connection = Test connection
azdrive-add-tiers-not-loaded = The plans are not loaded yet.
azdrive-add-payment-provider = Payment provider
azdrive-add-consent = I ask Azlin to start the service now. If I withdraw, I pay for the service provided until then.
azdrive-add-consent-name = Consent to the order
azdrive-add-refund = Refunds: { $page }
azdrive-add-pay-confirming = The payment is being confirmed.
azdrive-add-pay-details-first = Fill in the payment details first.
azdrive-add-sold-by = { $name } - sold by { $seller }
azdrive-add-more-sources = { $count } more sources need a build of AzDrive with OpenDAL or the database drivers.
azdrive-add-sign-in-waiting = Waiting for the sign-in in your browser …
azdrive-add-signing-in = Signing in …
azdrive-add-signed-in = Signed in to { $provider }. “Add drive” saves the sign-in in this computer's keychain.
azdrive-add-sign-in-runs = Sign-in in progress
azdrive-add-sign-in-again = Sign in to { $provider } again
azdrive-add-sign-in-to = Sign in to { $provider }
azdrive-add-testing = Testing the connection …
azdrive-add-test-failed = The connection failed: { $why }
azdrive-add-test-runs = The connection test is running.
azdrive-add-save-keys = Save keys
azdrive-add-save-new = Add
azdrive-add-choose-folder = Choose folder
azdrive-add-choose-database = Choose database file

## Add a drive: sign-in, buying, saving

azdrive-add-cannot-open-source = This app cannot open that source.
azdrive-add-no-encryption = This version of AzDrive cannot encrypt drives. Azlin drives are always encrypted, so it cannot create one.
azdrive-add-sign-in-cancelled = The sign-in was canceled.
azdrive-add-sign-in-timed-out = The sign-in took too long. Try again.
azdrive-add-sign-in-unsupported = Signing in is not possible on this computer: { $why }.
azdrive-add-sign-in-unfinished = The sign-in did not finish: { $why }.
azdrive-add-sign-in-token-failed = The sign-in failed, no access token was received: { $why }
azdrive-add-no-config-folder = There is no configuration folder to save the drive in.
azdrive-add-drive-with-session = “{ $name }” was added as a drive. Its sign-in is saved in the system keychain.
azdrive-add-drive-ready = “{ $name }” is ready. It is in the navigation pane.
azdrive-add-no-token-server = No Azlin server is set: start AzDrive with --token-url, set AZLIN_TOKEN_URL, or name one in the endpoints of the shared Azlin config.
azdrive-add-choose-tier = Choose a plan first.
azdrive-add-give-name = Give the drive a name.
azdrive-add-creating-test-drive = Creating the test drive…
azdrive-add-choose-payment = Choose how to pay first.
azdrive-add-picking-up = Adding drive…
azdrive-add-preparing-payment = Preparing the payment…
azdrive-add-pay-page-not-shown = The payment page is not loaded here yet.
azdrive-add-no-server-or-tier = missing Azlin server or plan
azdrive-add-open-pay-page = Open this payment page in your browser: { $page }
azdrive-add-no-surface = the Azlin server did not offer a way to pay
azdrive-add-pay-not-prepared = The payment could not be prepared: { $why }
azdrive-add-pay-page-open = The payment page is open in your browser. The drive appears here once the payment has gone through.
azdrive-add-pay-page-open-yourself = Open this payment page in your browser: { $page }. The drive appears here once the payment has gone through.
azdrive-add-stopped-waiting-for = AzDrive no longer waits for the payment of order { $checkout }. If you still pay, the drive is added: AzDrive checks in the background and at its next start.
azdrive-add-stopped-waiting = Stopped waiting
azdrive-add-not-made = The new drive could not be created: { $why }
azdrive-add-unsaved = { $problem } The drive works until AzDrive closes; its session is in the keychain.
azdrive-add-unsaved-again = { $problem } The drive works until AzDrive closes; its session is in the keychain, and AzDrive adds it again at its next start.
azdrive-add-checkout-dropped = AzDrive no longer waits for order { $checkout }: { $why }.
azdrive-add-checkout-taken-back = Order { $checkout }: { $why }. If the refund fails or the dispute is won, the drive is added here automatically. AzDrive checks once a day for { $days } days.
azdrive-add-picked-up = Code accepted. AzDrive asks for the drive now, then once a day until the money has arrived.
azdrive-add-claim-not-kept = The claim code was not saved: { $why }
azdrive-add-months-not-fetched = The paid months of order { $checkout } could not be fetched: { $why }.
azdrive-add-months-stopped = No more paid months arrive for order { $checkout } ({ $why }). If the payment goes through after all or a dispute is won, AzDrive adds them automatically. It checks once a week for { $days } days.
azdrive-add-checkout-unfinished = AzDrive could not mark order { $checkout } as done in the keychain ({ $why }). It asks about the order again at its next start.
azdrive-receipt-not-kept = The receipt of your payment could not be saved on this computer: { $why }. The drive is paid. Keep the confirmation of your payment.
azdrive-add-options-failed = The payment options could not be loaded: { $why }
azdrive-add-options-failed-short = The payment options are not loaded yet. Try again.
azdrive-add-options-missing = The Azlin server returned no payment options. Try again in a moment.
azdrive-order-page-not-ours = The payment page does not belong to the Azlin server, so the order was canceled. You were not charged. Check your Azlin server setting.
azdrive-order-price-changed = The price changed from { $shown } to { $charged } during checkout, so no order was placed. Review the refreshed prices and try again.
azdrive-order-renewal-price = This renewal costs { $price }. Order again to agree.
azdrive-order-no-price = There is no price for this order yet, so nothing was ordered. Check the price and order again.
azdrive-order-changed = The order came to { $charged } instead of { $shown }, so it was not placed. Review the refreshed prices and try again.
azdrive-options-receipts = Receipts
azdrive-options-receipts-show = Show receipts
azdrive-receipts-title = Receipts
azdrive-receipts-none = No payments recorded on this computer yet.
azdrive-receipts-unreadable = The list of payments could not be read: { $why }
azdrive-receipts-row = { $date }: { $drive }, { $tier }, { $months ->
        [one] 1 month
       *[other] { $months } months
    } { $amount }
azdrive-receipts-save = Save as PDF
azdrive-receipt-title = Payment receipt
azdrive-receipt-subtitle = Azlin Storage
azdrive-receipt-note = This page lists what the Azlin server booked for this payment. It gives no tax advice.
azdrive-receipt-no-sale = The Azlin server booked no sale for this payment, so there is no amount to show.
azdrive-receipt-checkout = Order
azdrive-receipt-drive = Drive
azdrive-receipt-tier = Storage
azdrive-receipt-months = Months paid
azdrive-receipt-refund = Refunds
azdrive-receipt-refund-says = See { $to }
azdrive-refund-page = azlin.io/legal/refunds
azdrive-receipt-date = Date
azdrive-receipt-service = Service
azdrive-receipt-amount = Amount paid
azdrive-receipt-vat = VAT rate
azdrive-receipt-vat-rate = { $rate } %
azdrive-receipt-country = Country
azdrive-receipt-method = Paid by
azdrive-receipt-document = Document
azdrive-receipt-kind-receipt = Payment receipt
azdrive-receipt-kind-small = Small-amount invoice
azdrive-receipt-eur = Amount in euros
azdrive-receipt-eur-rate = { $amount } at the rate of { $source } of { $day }
azdrive-order-earlier-paid = Your earlier order ({ $checkout }) is already paid. Its drive arrives once the payment is confirmed. No second order was placed.
azdrive-order-earlier-open = Your earlier order for this ({ $checkout }) may still be paid, so AzDrive does not start another one yet. Try again in a moment.
azdrive-order-no-room = { $waiting } unfinished orders are still open. Pay or cancel them first.
azdrive-order-not-kept = The order could not be saved in the keychain ({ $why }), so it was not sent.
azdrive-order-lock-unread = Could not check the drive's price lock ({ $why }), so no order was placed. Open the drive and try again.
azdrive-renew-lock-unread = The drive's price lock cannot be read now. Open the drive and try again.
azdrive-order-not-shown-paid = The order { $checkout } is paid: its drive arrives as soon as the payment is confirmed.
azdrive-order-not-shown-open = Order { $checkout } could not be closed. If it is still paid, its drive is added.
azdrive-grant-local-only = The months you paid for ({ $drive }) are kept on this computer only: { $why }. Back up AzDrive's data folder so that they are not lost with it.
azdrive-add-no-sign-in-waits = No sign-in is waiting for an answer.
azdrive-add-buy-tier-price = Buy { $quota } - { $price }
azdrive-add-buy-tier = Buy { $quota }
azdrive-add-buy = Buy
azdrive-add-renew-tier-price = Renew { $quota } - { $price }
azdrive-add-renew-tier = Renew { $quota }
azdrive-add-move-tier = Move to { $quota }
azdrive-add-move-tier-price = Move to { $quota } - { $price }
azdrive-tier-wait = Notify me
azdrive-add-tier-closed = { $tier } is sold out for now.
azdrive-renew = Renew
azdrive-renew-period-end = “{ $drive }” is paid until { $at }. Renew it to keep writing to it after that.
azdrive-renew-read-only = “{ $drive }” turns read-only on { $at } unless it is renewed. Its files stay readable.
azdrive-renew-closing = “{ $drive }” is locked on { $at } unless it is renewed: its files are then moved to one offline copy and come back only after payment, which can take some days. Copy what you need, or renew it now.
azdrive-months-renewed = { $months ->
        [one] 1 month is bought for “{ $drive }”. It is added a week before the paid period ends.
       *[other] { $months } months are bought for “{ $drive }”. Each month is added a week before the paid period ends.
    }
azdrive-months-renewed-next-look = { $months ->
        [one] 1 month is bought for “{ $drive }”. It is added within a few hours.
       *[other] { $months } months are bought for “{ $drive }”. The first is added within a few hours, each next one a week before the paid period ends.
    }
azdrive-tier-change-bought = The new plan for “{ $drive }” is paid. An upgrade takes effect within a few hours, a downgrade at the end of the paid period.
azdrive-tier-change-waits = “{ $drive }” moves to the smaller plan at the end of its paid period, from { $at }.
azdrive-tier-change-too-full = “{ $drive }” does not fit the smaller plan yet: free { $free } first. The new plan starts after that.
azdrive-tier-changed = “{ $drive }” is on { $tier } now{ $days ->
        [0] .
       *[other] ; the remaining paid time is worth { $days } days of it.
    }
azdrive-plan-cancel = Cancel monthly payment
azdrive-plan-cancelled = The monthly payment is canceled: no further charges will be made, and your paid months remain.
azdrive-plan-not-cancelled = The monthly plan was not canceled: { $why }
azdrive-confirm-notice = Your bank wants you to confirm the monthly payment for “{ $drive }”. Confirm it to keep the drive paid.
azdrive-confirm-warning = The monthly payment for “{ $drive }” is not confirmed. Your bank wants you to confirm it. The drive turns read-only on { $readonly }. It is locked on { $locked }.
azdrive-confirm-alarm = “{ $drive }” is read-only. The monthly payment is not confirmed. Confirm it to write to the drive again. The drive is locked on { $locked }.
azdrive-confirm-locked = “{ $drive }” is locked. The monthly payment was never confirmed. Confirm it to pay. Then you can get the drive back.
azdrive-confirm-payment = Confirm payment
azdrive-confirm-opened = Your bank's page is open in the browser. Confirm the payment there, then come back.
azdrive-confirm-not-opened = The page could not be opened. Try “Confirm payment” again.
azdrive-confirm-done = The payment for “{ $drive }” is confirmed.
azdrive-confirm-notify = “{ $drive }”: your bank wants you to confirm the monthly payment.
azdrive-price-notice-new = Price notice from Azlin: from { $at } your plan { $tier } costs { $price } at its next renewal. You can renew before then at the current price, or end the plan. { $note }
azdrive-price-notice-ends = Price notice from Azlin: the plan { $tier } is no longer sold from { $at }. Choose another plan at your next renewal. { $note }
azdrive-tier-back = { $tier } is on sale again.
azdrive-tier-waitlisted = AzDrive tells you when { $tier } is on sale again.
azdrive-tier-not-waitlisted = The notification could not be set up: { $why }
azdrive-notice-not-saved = The price notice could not be saved in the drive:
azdrive-country-ad = Andorra
azdrive-country-ae = United Arab Emirates
azdrive-country-af = Afghanistan
azdrive-country-ag = Antigua and Barbuda
azdrive-country-ai = Anguilla
azdrive-country-al = Albania
azdrive-country-am = Armenia
azdrive-country-ao = Angola
azdrive-country-ar = Argentina
azdrive-country-as = American Samoa
azdrive-country-at = Austria
azdrive-country-au = Australia
azdrive-country-aw = Aruba
azdrive-country-ax = Åland Islands
azdrive-country-az = Azerbaijan
azdrive-country-ba = Bosnia and Herzegovina
azdrive-country-bb = Barbados
azdrive-country-bd = Bangladesh
azdrive-country-be = Belgium
azdrive-country-bf = Burkina Faso
azdrive-country-bg = Bulgaria
azdrive-country-bh = Bahrain
azdrive-country-bi = Burundi
azdrive-country-bj = Benin
azdrive-country-bl = Saint Barthélemy
azdrive-country-bm = Bermuda
azdrive-country-bn = Brunei
azdrive-country-bo = Bolivia
azdrive-country-bq = Caribbean Netherlands
azdrive-country-br = Brazil
azdrive-country-bs = Bahamas
azdrive-country-bt = Bhutan
azdrive-country-bw = Botswana
azdrive-country-bz = Belize
azdrive-country-ca = Canada
azdrive-country-cc = Cocos (Keeling) Islands
azdrive-country-cd = Democratic Republic of the Congo
azdrive-country-cf = Central African Republic
azdrive-country-cg = Republic of the Congo
azdrive-country-ch = Switzerland
azdrive-country-ci = Côte d'Ivoire
azdrive-country-ck = Cook Islands
azdrive-country-cl = Chile
azdrive-country-cm = Cameroon
azdrive-country-cn = China
azdrive-country-co = Colombia
azdrive-country-cr = Costa Rica
azdrive-country-cu = Cuba
azdrive-country-cv = Cape Verde
azdrive-country-cw = Curaçao
azdrive-country-cx = Christmas Island
azdrive-country-cy = Cyprus
azdrive-country-cz = Czechia
azdrive-country-de = Germany
azdrive-country-dj = Djibouti
azdrive-country-dk = Denmark
azdrive-country-dm = Dominica
azdrive-country-do = Dominican Republic
azdrive-country-dz = Algeria
azdrive-country-ec = Ecuador
azdrive-country-ee = Estonia
azdrive-country-eg = Egypt
azdrive-country-eh = Western Sahara
azdrive-country-er = Eritrea
azdrive-country-es = Spain
azdrive-country-et = Ethiopia
azdrive-country-fi = Finland
azdrive-country-fj = Fiji
azdrive-country-fk = Falkland Islands
azdrive-country-fm = Micronesia
azdrive-country-fo = Faroe Islands
azdrive-country-fr = France
azdrive-country-ga = Gabon
azdrive-country-gb = United Kingdom
azdrive-country-gd = Grenada
azdrive-country-ge = Georgia
azdrive-country-gf = French Guiana
azdrive-country-gg = Guernsey
azdrive-country-gh = Ghana
azdrive-country-gi = Gibraltar
azdrive-country-gl = Greenland
azdrive-country-gm = Gambia
azdrive-country-gn = Guinea
azdrive-country-gp = Guadeloupe
azdrive-country-gq = Equatorial Guinea
azdrive-country-gr = Greece
azdrive-country-gt = Guatemala
azdrive-country-gu = Guam
azdrive-country-gw = Guinea-Bissau
azdrive-country-gy = Guyana
azdrive-country-hk = Hong Kong
azdrive-country-hn = Honduras
azdrive-country-hr = Croatia
azdrive-country-ht = Haiti
azdrive-country-hu = Hungary
azdrive-country-id = Indonesia
azdrive-country-ie = Ireland
azdrive-country-il = Israel
azdrive-country-im = Isle of Man
azdrive-country-in = India
azdrive-country-io = British Indian Ocean Territory
azdrive-country-iq = Iraq
azdrive-country-ir = Iran
azdrive-country-is = Iceland
azdrive-country-it = Italy
azdrive-country-je = Jersey
azdrive-country-jm = Jamaica
azdrive-country-jo = Jordan
azdrive-country-jp = Japan
azdrive-country-ke = Kenya
azdrive-country-kg = Kyrgyzstan
azdrive-country-kh = Cambodia
azdrive-country-ki = Kiribati
azdrive-country-km = Comoros
azdrive-country-kn = Saint Kitts and Nevis
azdrive-country-kr = South Korea
azdrive-country-kw = Kuwait
azdrive-country-ky = Cayman Islands
azdrive-country-kz = Kazakhstan
azdrive-country-la = Laos
azdrive-country-lb = Lebanon
azdrive-country-lc = Saint Lucia
azdrive-country-li = Liechtenstein
azdrive-country-lk = Sri Lanka
azdrive-country-lr = Liberia
azdrive-country-ls = Lesotho
azdrive-country-lt = Lithuania
azdrive-country-lu = Luxembourg
azdrive-country-lv = Latvia
azdrive-country-ly = Libya
azdrive-country-ma = Morocco
azdrive-country-mc = Monaco
azdrive-country-md = Moldova
azdrive-country-me = Montenegro
azdrive-country-mf = Saint Martin
azdrive-country-mg = Madagascar
azdrive-country-mh = Marshall Islands
azdrive-country-mk = North Macedonia
azdrive-country-ml = Mali
azdrive-country-mm = Myanmar
azdrive-country-mn = Mongolia
azdrive-country-mo = Macao
azdrive-country-mp = Northern Mariana Islands
azdrive-country-mq = Martinique
azdrive-country-mr = Mauritania
azdrive-country-ms = Montserrat
azdrive-country-mt = Malta
azdrive-country-mu = Mauritius
azdrive-country-mv = Maldives
azdrive-country-mw = Malawi
azdrive-country-mx = Mexico
azdrive-country-my = Malaysia
azdrive-country-mz = Mozambique
azdrive-country-na = Namibia
azdrive-country-nc = New Caledonia
azdrive-country-ne = Niger
azdrive-country-nf = Norfolk Island
azdrive-country-ng = Nigeria
azdrive-country-ni = Nicaragua
azdrive-country-nl = Netherlands
azdrive-country-no = Norway
azdrive-country-np = Nepal
azdrive-country-nr = Nauru
azdrive-country-nu = Niue
azdrive-country-nz = New Zealand
azdrive-country-om = Oman
azdrive-country-pa = Panama
azdrive-country-pe = Peru
azdrive-country-pf = French Polynesia
azdrive-country-pg = Papua New Guinea
azdrive-country-ph = Philippines
azdrive-country-pk = Pakistan
azdrive-country-pl = Poland
azdrive-country-pm = Saint Pierre and Miquelon
azdrive-country-pn = Pitcairn Islands
azdrive-country-pr = Puerto Rico
azdrive-country-ps = Palestine
azdrive-country-pt = Portugal
azdrive-country-pw = Palau
azdrive-country-py = Paraguay
azdrive-country-qa = Qatar
azdrive-country-re = Réunion
azdrive-country-ro = Romania
azdrive-country-rs = Serbia
azdrive-country-rw = Rwanda
azdrive-country-sa = Saudi Arabia
azdrive-country-sb = Solomon Islands
azdrive-country-sc = Seychelles
azdrive-country-sd = Sudan
azdrive-country-se = Sweden
azdrive-country-sg = Singapore
azdrive-country-sh = Saint Helena
azdrive-country-si = Slovenia
azdrive-country-sj = Svalbard and Jan Mayen
azdrive-country-sk = Slovakia
azdrive-country-sl = Sierra Leone
azdrive-country-sm = San Marino
azdrive-country-sn = Senegal
azdrive-country-so = Somalia
azdrive-country-sr = Suriname
azdrive-country-ss = South Sudan
azdrive-country-st = São Tomé and Príncipe
azdrive-country-sv = El Salvador
azdrive-country-sx = Sint Maarten
azdrive-country-sy = Syria
azdrive-country-sz = Eswatini
azdrive-country-tc = Turks and Caicos Islands
azdrive-country-td = Chad
azdrive-country-tg = Togo
azdrive-country-th = Thailand
azdrive-country-tj = Tajikistan
azdrive-country-tk = Tokelau
azdrive-country-tl = Timor-Leste
azdrive-country-tm = Turkmenistan
azdrive-country-tn = Tunisia
azdrive-country-to = Tonga
azdrive-country-tr = Türkiye
azdrive-country-tt = Trinidad and Tobago
azdrive-country-tv = Tuvalu
azdrive-country-tw = Taiwan
azdrive-country-tz = Tanzania
azdrive-country-ua = Ukraine
azdrive-country-ug = Uganda
azdrive-country-us = United States
azdrive-country-uy = Uruguay
azdrive-country-uz = Uzbekistan
azdrive-country-va = Vatican City
azdrive-country-vc = Saint Vincent and the Grenadines
azdrive-country-ve = Venezuela
azdrive-country-vg = British Virgin Islands
azdrive-country-vi = U.S. Virgin Islands
azdrive-country-vn = Vietnam
azdrive-country-vu = Vanuatu
azdrive-country-wf = Wallis and Futuna
azdrive-country-ws = Samoa
azdrive-country-xk = Kosovo
azdrive-country-ye = Yemen
azdrive-country-yt = Mayotte
azdrive-country-za = South Africa
azdrive-country-zm = Zambia
azdrive-country-zw = Zimbabwe
azdrive-add-no-sign-in-for = A { $scheme } source has no sign-in. Enter its keys in the form.
azdrive-add-missing-client = To sign in to { $provider }, AzDrive needs the OAuth client id registered for it: set { $variable } or { $setting } in the shared Azlin config (~/.azlin/config.json).
azdrive-add-no-refresh-token = { $provider } did not allow a lasting sign-in, so the drive could not stay signed in. Sign in again and allow offline access.

## Recovery keys (the kit's lookup, a second kit, a key removed)

azdrive-keys-label-second-kit = another recovery code
azdrive-keys-label-findable = recovery code (finds the drive on a new computer)
azdrive-keys-none-known = This computer does not know the drive's recovery keys yet. Check them first.
azdrive-keys-not-this-drives = That is not a recovery code of this drive.
azdrive-keys-kit-what = Type the recovery code from the drive's emergency kit. AzDrive finds the drive at its Azlin server by the code alone, then locks it down for this computer: the drive's other devices are notified and have 48 hours to stop it.
azdrive-keys-find = Find drive
azdrive-keys-kit-title = Recover drive with emergency kit
azdrive-keys-found-one = The kit's code belongs to this drive. Lock it down for this computer? Its other devices are notified and can stop it within 48 hours. After that, the drive belongs to this computer.
azdrive-keys-found-several = The kit's code belongs to these drives. Lock one down for this computer?
azdrive-keys-found-title = Drive of this kit
azdrive-keys-add-title = Another recovery code for “{ $name }”
azdrive-keys-add-what = A second emergency kit, to keep in another place: a new recovery code that opens the drive just as the first does. Type a recovery code the drive has now. The new one is then shown once, for you to write down.
azdrive-keys-add-button = Create code
azdrive-keys-findable-title = Register emergency kit of “{ $name }”
azdrive-keys-findable-what = On a new computer the emergency kit finds this drive only when its code is registered. Type the recovery code to register it.
azdrive-keys-findable-button = Register
azdrive-keys-remove-title = Remove recovery key of “{ $name }”
azdrive-keys-remove-what = “{ $label }” can then no longer lock the drive down. To confirm, type a recovery code of the drive. The drive's last key cannot be removed.
azdrive-keys-a-code = A recovery code of the drive
azdrive-keys-listed = Recovery keys at the Azlin server ({ $count }, listed on { $day })
azdrive-keys-not-listed = Recovery keys at the Azlin server: not listed yet
azdrive-keys-add-another = Add another recovery code…
azdrive-keys-from-before = added earlier
azdrive-keys-added-on = added on { $day }
azdrive-keys-key-line = { $label } - { $added }
azdrive-keys-key-line-unverified = { $label } - { $added }, not verified yet
azdrive-keys-remove-button = Remove…
azdrive-keys-findable-missing = The emergency kit is not registered: a new computer cannot find this drive with it.
azdrive-keys-make-findable = Register kit…
azdrive-keys-never-had = Drive that was never on this computer:
azdrive-keys-recover-kit = Recover with kit…
azdrive-keys-recover-contacts = Recover with contacts…
azdrive-keys-recovering-until = Recovering { $drive }: its lockdown is pending until { $until }. After that, press Finish to add the drive here.
azdrive-keys-recovering = Recovering { $drive }: its lockdown is pending. After that, press Finish to add the drive here.
azdrive-keys-finish = Finish
azdrive-keys-recovered-name = Recovered drive
azdrive-keys-no-azlin-server = No Azlin server is set in this AzDrive.
azdrive-keys-err-no-session = no recovery is running on this computer
azdrive-keys-wrap-not-deleted = Could not delete the stored recovery key ({ $why }), so the code remains active. No changes were made; try again.
azdrive-keys-drive-not-open = the drive is not open on this computer
azdrive-keys-wrap-lost = The Azlin server did not remove the recovery key ({ $refused }). The kit's copy in your storage was already taken out and could not be put back ({ $why }). The kit's code no longer opens the drive: create another kit.
azdrive-keys-left-title = Copies of recovery codes remain
azdrive-keys-left-first = The key is removed, but the drive's first recovery code still opens the drive: its copy in your storage stays. A key change replaces it.
azdrive-keys-left-copies = { $count ->
        [one] One copy of a recovery code in your storage belongs
       *[other] { $count } copies of recovery codes in your storage belong
    } to no key the Azlin server lists: from an old kit, or from a key removed earlier. Anyone who has such a code and can reach your storage can still open the drive. A key change removes these copies.
azdrive-keys-left-unreadable = The key is removed. Whether copies of recovery codes remain in your storage could not be checked: { $why }
azdrive-keys-found-none = No drive was found for this code. Older versions of AzDrive did not register the code of a kit. You can still do that on a computer that has the drive: Options > Drives > Register kit.
azdrive-keys-locked-down-title = Lockdown started
azdrive-keys-locked-down-until = The lockdown with the kit's code is pending until { $until }. The drive's other devices are notified and can stop it. After that, add the drive here under Options > Drives > Finish and open it with “Unlock with recovery code”.
azdrive-keys-locked-down-what = The lockdown with the kit's code is pending. The drive's other devices are notified and can stop it. After that, add the drive here under Options > Drives > Finish and open it with “Unlock with recovery code”.
azdrive-keys-finished = { $drive } now belongs to this computer. To open it, choose “Unlock with recovery code” in its menu and type the kit's code.
azdrive-keys-not-finished = The recovery of { $drive } is not finished: { $why }
azdrive-keys-not-listed-why = The recovery keys could not be listed: { $why }
azdrive-keys-findable-now = The emergency kit now finds this drive on any computer.
azdrive-keys-second-works = The second recovery code works: keep its kit apart from the first.
azdrive-keys-not-findable-yet = A computer that never had “{ $name }” cannot find it with the emergency kit yet ({ $why }). Register the kit under Options > Drives > Register kit.
azdrive-contacts-err-finds-no-drive = The recovery code from these shares finds no drive because it was never registered (the drive was set up with an older AzDrive). Recover from the drive's menu on a computer that lists it.
azdrive-contacts-err-several-drives = The recovery code from these shares belongs to several drives. Recover from the drive's menu instead.
azdrive-contacts-recover-a-drive-title = Recover drive with trusted contacts

## Buy storage: the payment's words (methods, providers, notices, prices)

azdrive-pay-method-sepa-debit = Direct debit
azdrive-pay-method-card = Card
azdrive-pay-method-apple-pay = Apple Pay
azdrive-pay-method-paypal = PayPal
azdrive-pay-method-wero = Wero
azdrive-pay-method-bank-transfer = Bank transfer
azdrive-pay-method-voucher = Voucher
azdrive-pay-method-cash = Cash by post
azdrive-pay-method-google-pay = Google Pay
azdrive-pay-method-link = Link
azdrive-pay-method-amazon-pay = Amazon Pay
azdrive-pay-method-klarna = Klarna
azdrive-pay-method-us-bank-account = ACH Direct Debit
azdrive-pay-method-bacs-debit = Bacs Direct Debit
azdrive-pay-method-autogiro = Autogiro
azdrive-pay-method-betalingsservice = Betalingsservice
azdrive-pay-method-becs-debit = BECS Direct Debit
azdrive-pay-method-becs-nz-debit = BECS Direct Debit (New Zealand)
azdrive-pay-method-pad-debit = Pre-authorized debit
azdrive-pay-method-ideal = iDEAL
azdrive-pay-method-bancontact = Bancontact
azdrive-pay-method-eps = EPS
azdrive-pay-method-p24 = Przelewy24
azdrive-pay-method-blik = BLIK
azdrive-pay-method-twint = TWINT
azdrive-pay-method-swish = Swish
azdrive-pay-method-mobilepay = MobilePay
azdrive-pay-method-vipps = Vipps
azdrive-pay-method-mb-way = MB WAY
azdrive-pay-method-multibanco = Multibanco
azdrive-pay-method-bizum = Bizum
azdrive-pay-method-satispay = Satispay
azdrive-pay-method-revolut-pay = Revolut Pay
azdrive-pay-method-pay-by-bank = Pay by Bank
azdrive-pay-method-upi = UPI
azdrive-pay-method-pix = Pix
azdrive-pay-method-boleto = Boleto
azdrive-pay-method-alipay = Alipay
azdrive-pay-method-wechat-pay = WeChat Pay
azdrive-pay-method-kr-card = Korean card
azdrive-pay-method-kakao-pay = Kakao Pay
azdrive-pay-method-naver-pay = Naver Pay
azdrive-pay-method-payco = PAYCO
azdrive-pay-method-samsung-pay = Samsung Pay
azdrive-pay-method-konbini = Konbini
azdrive-pay-method-paypay = PayPay
azdrive-pay-method-oxxo = OXXO
azdrive-pay-method-paynow = PayNow
azdrive-pay-method-promptpay = PromptPay
azdrive-pay-method-fpx = FPX
azdrive-pay-method-grabpay = GrabPay
azdrive-pay-method-airtel-money = Airtel Money
azdrive-pay-method-au-pay = au PAY
azdrive-pay-method-capitec-pay = Capitec Pay
azdrive-pay-method-dana = DANA
azdrive-pay-method-efecty = Efecty
azdrive-pay-method-fawry = Fawry
azdrive-pay-method-gcash = GCash
azdrive-pay-method-khipu = Khipu
azdrive-pay-method-maya = Maya
azdrive-pay-method-mercado-pago = Mercado Pago
azdrive-pay-method-momo = MoMo
azdrive-pay-method-mpesa = M-PESA
azdrive-pay-method-nequi = Nequi
azdrive-pay-method-netbanking-in = Netbanking
azdrive-pay-method-ng-bank-transfer = Bank transfer
azdrive-pay-method-opay = OPay
azdrive-pay-method-ovo = OVO
azdrive-pay-method-ozow = Ozow
azdrive-pay-method-pagoefectivo = PagoEfectivo
azdrive-pay-method-pay-easy = Pay-easy
azdrive-pay-method-pse = PSE
azdrive-pay-method-qris = QRIS
azdrive-pay-method-spei = SPEI
azdrive-pay-method-webpay = Webpay
azdrive-pay-method-yape = Yape
azdrive-pay-method-zalopay = ZaloPay
azdrive-pay-method-alipay-hk = AlipayHK
azdrive-pay-method-merpay = Merpay
azdrive-pay-method-paidy = Paidy
azdrive-pay-method-touch-n-go = Touch 'n Go eWallet
azdrive-pay-hint-phone-qr = Scan with your phone
azdrive-pay-hint-phone-push = Confirm in your phone's app
azdrive-pay-hint-bank-app = Code from your banking app
azdrive-pay-hint-bank-login = Opens your bank's website
azdrive-pay-hint-provider-login = Opens { $method }'s website
azdrive-pay-hint-store-cash = Pay at a shop or ATM
azdrive-pay-hint-bank-transfer = A transfer from your bank
azdrive-pay-hint-post = Cash in a letter
azdrive-pay-hint-browser = Opens in the browser
azdrive-pay-note-anonymous = { $method } needs no name, account or email address.
azdrive-pay-note-identity-card = { $method }: the card network sees your { $fields }.
azdrive-pay-note-identity-provider = { $method }: { $provider } asks for your { $fields } on its own page.
azdrive-pay-note-identity-app = { $method }: { $provider } needs your { $fields } with the order. AzDrive sends them once and does not keep them.
azdrive-pay-note-files = Your files stay encrypted and are not linked to the payment.
azdrive-pay-note-phone-qr = You scan a QR code with your phone's app; the payment page shows it.
azdrive-pay-note-phone-push = You confirm the payment in the app on your phone.
azdrive-pay-note-bank-app = You type a code from your banking app on the payment page.
azdrive-pay-note-bank-login = You log in at your bank's website to confirm the payment.
azdrive-pay-note-provider-login = You log in at { $method } to confirm the payment.
azdrive-pay-note-store-cash = You get a reference to pay at a shop or an ATM; the drive comes when the money arrives.
azdrive-pay-note-bank-transfer = You transfer the amount from your bank; the drive comes when the money arrives.
azdrive-pay-note-valid-minutes = It stays valid for { $count } minutes.
azdrive-pay-note-valid-hours = It stays valid for { $count } hours.
azdrive-pay-note-valid-days = It stays valid for { $count } days.
azdrive-pay-note-browser = The payment opens in your browser; the drive appears here when it is confirmed.
azdrive-pay-note-converted = { $provider } shows the price in { $currency } and converts it.
azdrive-pay-field-name = name
azdrive-pay-field-email = email address
azdrive-pay-field-national-id = national ID number
azdrive-pay-field-phone = phone number
azdrive-pay-field-tax-id = tax number
azdrive-pay-field-address = postal address
azdrive-pay-payer-name = Name
azdrive-pay-payer-email = Email address
azdrive-pay-payer-national-id = National ID number
azdrive-pay-payer-tax-id = Tax number
azdrive-pay-payer-phone = Phone number
azdrive-pay-payer-heading = Your details for { $provider }
azdrive-pay-notice-identity-incomplete = This payment method needs your { $fields } first. They are sent once with the order and not kept.
azdrive-add-country-title = Where do you live?
azdrive-add-country-search = Search for your country
azdrive-add-country-none = No country found
azdrive-add-country-pick-first = Choose the country you live in first.
azdrive-add-country-continue = Continue
azdrive-add-country-line = You live in { $country }.
azdrive-add-country-change = Change
azdrive-add-vat-id = VAT number, for a business
azdrive-add-vat-id-wrong = This is not an EU VAT number
azdrive-pay-via = via { $provider }
azdrive-pay-via-sold-by = via { $provider } - sold by { $seller }
azdrive-pay-chip-card-fields = card fields by { $provider }
azdrive-pay-chip-debit-fields = direct debit fields by { $provider }
azdrive-pay-chip-fields = payment fields by { $provider }
azdrive-pay-chip-page = payment page of { $provider }
azdrive-pay-notice-consent = Tick the box above to order: the service starts as soon as the payment is confirmed.
azdrive-pay-notice-no-surface = This payment method cannot be shown on this computer. Choose another one.
azdrive-pay-notice-blocked = The payment page tried to open { $host }; it was blocked. Use “Open in browser instead” to go on in your browser.
azdrive-pay-notice-left-for-browser = { $host } opens in your browser: finish the payment there.
azdrive-pay-notice-browser-opened = Finish the payment in your browser ({ $host }). The drive appears here as soon as the payment is confirmed - also after a restart.
azdrive-pay-notice-try-another = Confirming the payment failed three times. Try another payment method.
azdrive-pay-notice-fields-incomplete = Fill in the payment details first.
azdrive-pay-notice-load-failed = The payment page of { $host } could not be loaded. AzDrive tries another method.
azdrive-pay-notice-provider-unavailable = { $provider } is not reachable. Try another payment method.
azdrive-pay-notice-cancelled = Payment canceled; you were not charged.
azdrive-pay-notice-settles-in-days = AzDrive adds the drive once your bank confirms the payment. You can close AzDrive until then.
azdrive-pay-notice-stopped-waiting = Stopped waiting. If payment still goes through, the drive will be added automatically.
azdrive-pay-notice-declined = The payment did not go through: { $why }
azdrive-pay-notice-no-browser = This payment cannot be opened in the browser.
azdrive-pay-notice-surface-refused = The payment could not be moved to the browser: { $why }
azdrive-pay-notice-waiting-for-letter = Waiting for your letter. AzDrive checks once a day and sends no notification, so look again in a few days.
azdrive-pay-notice-checking-earlier = Your last order may still be paid: AzDrive asks about it first, so you never pay twice.
azdrive-pay-notice-earlier-paid = Your last order is paid: its drive arrives as soon as the payment is confirmed.
azdrive-pay-notice-earlier-open = Your last order could not be closed and may still be paid. If it is, its drive arrives. Try a new order in a moment.
azdrive-pay-price-incl-vat = { $amount }, incl. { $rate } % VAT ({ $vat })
azdrive-pay-price-plus-vat = { $amount }, plus { $rate } % VAT ({ $vat })
azdrive-pay-a-month = { $price } a month
azdrive-pay-a-year = { $price } a year
azdrive-pay-for-months = { $price } for { $months ->
        [one] 1 month
       *[other] { $months } months
    }
azdrive-pay-what = { $quota }, { $months ->
    [one] 1 month
   *[other] { $months } months
 }
azdrive-pay-pay-amount = Pay { $amount }
azdrive-pay-no-payment = No payment arrived within an hour. The order stays open: if you pay later, the drive is still added, at the next start at the latest.
azdrive-pay-no-payment-last = No payment arrived within an hour (last: { $last }). The order stays open: if you pay later, the drive is still added, at the next start at the latest.
azdrive-pay-checkout-ended = The order ended: { $why }.
azdrive-pay-taken-back = AzDrive keeps the order: { $why }. If the payment goes through after all, the drive is added automatically. You can place a new order in the meantime.
azdrive-pay-other-window = Another AzDrive window finished this order.
azdrive-pay-checkouts-unread = The unfinished orders could not be read from the keychain: { $why }
azdrive-pay-claims-no-server = There are unfinished orders in the keychain, but no Azlin server is set to ask about them.
azdrive-add-connection-ok-empty = Connection works. The source is empty.
azdrive-add-connection-ok = Connection works
azdrive-add-checkout-only = This Azlin server does not create test drives. Use Buy instead.
azdrive-add-days-not-drive = The Azlin server returned renewal days instead of a new drive.
azdrive-pay-err-no-surface = the answer contains no payment page

## Why a name cannot be (DriveError::InvalidKey's reasons, by their English: l10n::named)

azdrive-reason-something-has-this-name-already = something has this name already
azdrive-reason-a-folder-is-copied-object-by-object = a folder is copied object by object
azdrive-reason-a-folder-has-this-name = a folder has this name
azdrive-reason-a-file-has-this-name = a file has this name
azdrive-reason-a-folder-cannot-move-into-itself = a folder cannot move into itself
azdrive-reason-a-file-and-a-folder-cannot-trade-places = a file and a folder cannot trade places
azdrive-reason-it-names-a-folder-not-a-file = it names a folder, not a file
azdrive-reason-it-is-a-folder = it is a folder
azdrive-reason-it-is-a-file = it is a file
azdrive-reason-it-has-no-usable-file-name = it has no usable file name
azdrive-reason-it-is-not-empty-any-more-delete-it-instead = it is not empty any more; delete it instead
azdrive-reason-it-is-the-drive-s-root = it is the drive's root
azdrive-reason-it-is-the-drive-s-own-bookkeeping-azlin = it is the drive's own bookkeeping (.azlin)
azdrive-reason-a-folder-name-ends-with = a folder name ends with /
azdrive-reason-two-shared-files-have-this-name = two shared files have this name
azdrive-reason-a-grant-covers-a-folder-which-ends-with = a grant covers a folder, which ends with /
azdrive-reason-the-destination-folder-is-inside-the-folder-it-would-receive = the destination folder is inside the folder it would receive
azdrive-reason-the-destination-is-the-very-file-being-copied = the destination is the very file being copied
azdrive-reason-it-is-empty = it is empty
azdrive-reason-it-contains-a-nul-character = it contains a NUL character
azdrive-reason-it-contains-a-backslash = it contains a backslash
azdrive-reason-it-is-an-absolute-path = it is an absolute path
azdrive-reason-it-has-an-empty-path-segment = it has an empty path segment
azdrive-reason-it-has-a-segment = it has a “.” segment
azdrive-reason-it-climbs-out-of-its-folder = it climbs out of its folder (“..”)

## Add a drive: the catalog's sources, fields and problems (by their English: l10n::named)

azdrive-field-folder = Folder
azdrive-field-endpoint = Endpoint
azdrive-field-region = Region
azdrive-field-bucket = Bucket
azdrive-field-access-key = Access key
azdrive-field-secret-key = Secret key
azdrive-field-path-style-urls-self-hosted-servers = Path-style URLs (self-hosted servers)
azdrive-field-service-account-key = Service account key
azdrive-field-public-bucket-no-credentials = Public bucket, no credentials
azdrive-field-use-this-computer-s-google-login = Use this computer's Google login
azdrive-field-container = Container
azdrive-field-account-name = Account name
azdrive-field-account-key = Account key
azdrive-field-sas-token = SAS token
azdrive-field-file-system = File system
azdrive-field-share = Share
azdrive-field-bucket-id = Bucket ID
azdrive-field-key-id = Key ID
azdrive-field-application-key = Application key
azdrive-field-token = Token
azdrive-field-access-key-id = Access key ID
azdrive-field-access-key-secret = Access key secret
azdrive-field-secret-id = Secret ID
azdrive-field-secret-access-key = Secret access key
azdrive-field-service = Service
azdrive-field-operator = Operator
azdrive-field-password = Password
azdrive-field-server-address = Server address
azdrive-field-user-name = User name
azdrive-field-bearer-token = Bearer token
azdrive-field-address = Address
azdrive-field-namenode-address = NameNode address
azdrive-field-delegation-token = Delegation token
azdrive-field-refresh-token = Refresh token
azdrive-field-oauth-client-id = OAuth client ID
azdrive-field-oauth-client-secret = OAuth client secret
azdrive-field-access-token = Access token
azdrive-field-server = Server
azdrive-field-email = Email
azdrive-field-application-password = Application password
azdrive-field-library = Library
azdrive-field-oauth-token = OAuth token
azdrive-field-owner = Owner
azdrive-field-repository = Repository
azdrive-field-branch = Branch
azdrive-field-read-write-token = Read-write token
azdrive-field-workspace = Workspace
azdrive-field-gateway = Gateway
azdrive-field-path = Path
azdrive-field-database-number = Database number
azdrive-field-key-prefix = Key prefix
azdrive-field-host = Host
azdrive-field-port = Port
azdrive-field-database = Database
azdrive-field-user = User
azdrive-field-tls = TLS
azdrive-field-database-file = Database file
azdrive-help-kept-in-the-system-keyring-only = Kept in the system keychain only.
azdrive-help-the-service-account-s-json-key-base64-encoded = The service account's JSON key, base64-encoded.
azdrive-help-instead-of-a-password = Instead of a password.
azdrive-help-ftps-for-ftp-over-tls = ftps:// for FTP over TLS.
azdrive-help-from-the-service-s-oauth-consent-with-the-client-below = From the service's OAuth consent, with the client below.
azdrive-help-instead-of-a-refresh-token-it-expires = Instead of a refresh token (it expires).
azdrive-help-made-in-koofr-s-preferences-not-your-login-password = Made in Koofr's preferences, not your login password.
azdrive-help-needed-for-private-repositories-and-to-write = Needed for private repositories and to write.
azdrive-help-rediss-for-tls-keys-with-in-them-show-as-folders = rediss:// for TLS. Keys with / in them show as folders.
azdrive-help-verify-full-checks-the-server-s-certificate-and-name-require-encrypts-without-checking-it-prefer-falls-back-to-no-encryption = verify-full checks the server's certificate and name; require encrypts without checking it; prefer falls back to no encryption.
azdrive-help-verify-identity-checks-the-server-s-certificate-and-name-required-encrypts-without-checking-it-preferred-falls-back-to-no-encryption = verify-identity checks the server's certificate and name; required encrypts without checking it; preferred falls back to no encryption.
azdrive-placeholder-the-whole-source = / (the whole source)
azdrive-summary-any-s3-compatible-storage = Any S3-compatible storage
azdrive-summary-a-bucket-with-a-service-account-s-key = A bucket with a service account's key
azdrive-summary-a-container-of-a-storage-account = A container of a storage account
azdrive-summary-a-file-system-of-a-storage-account = A file system of a storage account
azdrive-summary-a-file-share-of-a-storage-account = A file share of a storage account
azdrive-summary-b2-s-own-api-its-s3-api-s3-compatible-storage = B2's own API (its S3 API: S3-compatible storage)
azdrive-summary-a-container-with-a-token = A container, with a token
azdrive-summary-object-storage-service = Object Storage Service
azdrive-summary-cloud-object-storage = Cloud Object Storage
azdrive-summary-upyun-storage = Upyun storage
azdrive-summary-a-folder-a-mounted-nas-share-an-external-disk = A folder, a mounted NAS share, an external disk
azdrive-summary-nextcloud-owncloud-synology-qnap-any-webdav-server = Nextcloud, ownCloud, Synology, QNAP, any WebDAV server
azdrive-summary-a-nas-or-a-server-over-ftp = A NAS or a server over FTP
azdrive-summary-files-of-a-website-read-only = Files of a website (read-only)
azdrive-summary-hdfs-through-its-rest-api = HDFS through its REST API
azdrive-summary-my-drive-with-an-oauth-token = My Drive, with an OAuth token
azdrive-summary-your-dropbox-with-an-oauth-token = Your Dropbox, with an OAuth token
azdrive-summary-your-onedrive-with-an-oauth-token = Your OneDrive, with an OAuth token
azdrive-summary-koofr-with-an-application-password = Koofr with an application password
azdrive-summary-pcloud-api-pcloud-com-eapi-pcloud-com-in-europe = pCloud (api.pcloud.com, eapi.pcloud.com in Europe)
azdrive-summary-a-library-of-a-seafile-server = A library of a Seafile server
azdrive-summary-yandex-disk-with-an-oauth-token = Yandex Disk with an OAuth token
azdrive-summary-a-repository-s-files = A repository's files
azdrive-summary-a-branch-of-a-lakefs-repository = A branch of a lakeFS repository
azdrive-summary-a-vercel-blob-store = A Vercel Blob store
azdrive-summary-the-databricks-file-system = The Databricks file system
azdrive-summary-content-on-ipfs-through-a-gateway-read-only = Content on IPFS through a gateway (read-only)
azdrive-summary-its-tables-as-folders-every-row-a-file = Its tables as folders, every row a file
azdrive-summary-its-keys-as-files = Its keys as files
azdrive-service-s3-compatible-storage = S3-compatible storage
azdrive-service-folder-on-this-computer = Folder on this computer
azdrive-service-web-server = Web server
azdrive-service-github-repository = GitHub repository
azdrive-service-sqlite-file = SQLite file
azdrive-group-cloud-object-storage = Cloud object storage
azdrive-group-network-nas = Network & NAS
azdrive-group-consumer-clouds = Consumer clouds
azdrive-group-developer = Developer
azdrive-group-databases-key-value = Databases & key-value
azdrive-form-optional = { $field } (optional)
azdrive-form-required = “{ $field }” is required.
azdrive-form-not-an-address = “{ $field }” must be a full address, such as { $scheme }://...
azdrive-form-not-a-number = “{ $field }” must be a number.
azdrive-form-not-on-off = “{ $field }” must be on or off.
azdrive-form-not-one-of = “{ $field }” must be one of: { $words }.
azdrive-form-wrong-scheme = “{ $field }” must start with { $schemes }.
azdrive-form-address-has-login = “{ $field }” must not contain a user name or a password. Type them in their own fields.
azdrive-form-sends-in-clear = “{ $field }” would send the password over the internet unencrypted: use the secure address (https://, ftps://, rediss://). A server on your own network may use the plain one.
azdrive-form-no-credential = “{ $field }” or another credential is needed: without one the service would use whatever credentials this computer has.
azdrive-form-not-a-key = “{ $field }” is not the key the service hands out (its JSON text, or that text in base64).
azdrive-source-row-limit = Rows shown per table (at most)
azdrive-kind-local-disk = Local Disk
azdrive-kind-azlin = Azlin cloud drive
azdrive-kind-s3-bucket = S3 bucket
azdrive-kind-database = { $engine } database
azdrive-add-choose-path = Choose ...

## Buy storage: cash by post beside the payment page

azdrive-add-no-cash = This Azlin server does not accept postal cash.
azdrive-add-pay-cash = Pay with cash by post…

## The last sweep: the home folder, a session not kept, a preview's cut, a drive's metadata

azdrive-home-drive = Home
azdrive-session-not-saved = The new sign-in of “{ $name }” could not be saved in the keychain: { $why }. It works until AzDrive closes. After that, the drive must be added again.
azdrive-meta-location = Location
azdrive-meta-created = Created
azdrive-meta-read-only = Read-only
azdrive-meta-storage-class = Storage class
azdrive-meta-encryption = Encryption
azdrive-meta-version = Version
azdrive-meta-redirect = Redirect
azdrive-meta-source = Source
azdrive-meta-content-type = Content type
azdrive-meta-content-encoding = Content encoding
azdrive-meta-cache-control = Cache control
azdrive-meta-database = Database
azdrive-meta-engine = Engine
azdrive-meta-table = Table
azdrive-meta-row-limit = Row limit
azdrive-meta-yes = Yes
azdrive-meta-no = No

## The navigation pane's pies (no status bar) and the sync popover

azdrive-pie-no-sync = No sync
azdrive-pie-space-unknown = space not known yet
azdrive-pie-space-nearly-full = The drive is nearly full.
azdrive-pie-space-full = The drive is full.
azdrive-pie-show-transfers = Transfers
azdrive-sync-detail-up-to-date = Every file of the drive is the same here and in the cloud.
azdrive-sync-detail-syncing = Uploading the changes made on this computer.

## Location tabs (Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+1 to Ctrl+9, the tab overview)

azdrive-loctabs-title = Tabs
azdrive-loctab-new = New tab
azdrive-loctab-close = Close tab
azdrive-loctab-opened = New tab: { $place }
azdrive-loctab-last = This is the only tab.
azdrive-loctab-search = Search: { $text }
azdrive-loctabs-hint = ⌃T new tab · ⌃W close · ⌃Tab next · ⌃1-9 jump
azdrive-loctabs-count = { $count ->
        [one] One tab
       *[other] { $count } tabs
    }
azdrive-menu-open-in-new-tab = Open in new tab

## The search view (behaviour B): its bar, its empty states, its results' folders

azdrive-scope-folder = This folder
azdrive-scope-drive = This drive
azdrive-scope-all = All drives
azdrive-find-type-to-search = Type to search the names and contents of your files.
azdrive-find-did-you-mean = Did you mean “{ $word }”?
azdrive-find-search-everywhere = Search all drives
azdrive-find-search-contents = Search file contents too
azdrive-find-clear-filters = Clear filters
azdrive-find-group-count = { $count ->
        [one] one item
       *[other] { $count } items
    }

## Quick Look

azdrive-shortcut-quick-look = Quick Look

# The file picker of other apps (--pick)
azdrive-why-picking = Not available while you choose a file for another app.
azdrive-pick-title-open = Open
azdrive-pick-title-folder = Select folder
azdrive-pick-title-save = Save as
azdrive-pick-file-name = File name:
azdrive-pick-type = File type
azdrive-pick-all-files = All files
azdrive-pick-open = Open
azdrive-pick-save = Save
azdrive-pick-select-folder = Select folder
azdrive-pick-cancel = Cancel
azdrive-pick-replace-title = Replace file?
azdrive-pick-replace-button = Replace
azdrive-pick-name-needed = Type a name for the file.
azdrive-pick-local-only = Choose a file on this computer.
azdrive-pick-cloud-only = Choose a file on a cloud drive.
azdrive-pick-fetching = Downloading the file…
azdrive-pick-fetch-failed = The file could not be downloaded.
azdrive-pick-drive-closed = The drive could not be opened.

## The git chip at the end of the address row and its quick switcher
azdrive-git-chip-detached = { $id } (detached)
azdrive-git-chip-unreadable = git ?
azdrive-git-tip-branch = This folder is in a git repository, on the branch { $branch }.
azdrive-git-tip-unborn = This folder is in a new git repository; its branch { $branch } has no commits yet.
azdrive-git-tip-detached = This folder is in a git repository at the commit { $id }, on no branch (a detached HEAD).
azdrive-git-tip-bare = Bare git repository on { $branch }, without a working tree.
azdrive-git-tip-linked = It is a linked worktree of another repository.
azdrive-git-tip-clean = Everything is committed
azdrive-git-tip-dirty = Not committed yet: { $changed ->
        [0] no changed files
        [one] one changed file
       *[other] { $changed } changed files
    } and { $untracked ->
        [0] no new files
        [one] one new file
       *[other] { $untracked } new files
    }.
azdrive-git-tip-too-big = This repository is too big to check for uncommitted changes quickly, so AzDrive does not show them.
azdrive-git-tip-timed-out = Checking for uncommitted changes took too long, so AzDrive does not show them.
azdrive-git-tip-scan-failed = AzDrive could not check for uncommitted changes: { $detail }
azdrive-git-tip-upstream = Compared with { $upstream }: { $ahead } commits ahead and { $behind } behind.
azdrive-git-tip-upstream-capped = Compared with { $upstream }: at least { $ahead } commits ahead and { $behind } behind.
azdrive-git-tip-click = Click to switch to another branch ({ $keys }).
azdrive-git-tip-unreadable = This folder is in a git repository AzDrive cannot read: { $detail }
azdrive-git-no-repository = This folder is not in a git repository.
azdrive-git-none-synced = This folder is synced with a drive, so its git settings can come from someone else and start a program. AzDrive does not run git here. /status shows the branch and the changes.
azdrive-git-no-hooks = git runs here without hooks, such as pre-commit. Open in Terminal to use them.
azdrive-git-none-another-folder = Open the other folder first with /go, then run git there.
azdrive-git-none-inside = Another repository is inside this one, and its own git settings can start a program. AzDrive does not run typed git commands here.
azdrive-git-none-settings = AzDrive does not run git here: { $why }
azdrive-git-switcher-title = Switch branch
azdrive-git-switcher-filter = Filter branches
azdrive-git-switcher-info = The current branch comes first, then the branches with the newest commits. Type to filter, choose with the arrow keys and press Return to switch. AzDrive checks your uncommitted changes first and never overwrites them.
azdrive-git-switcher-loading = Reading the branches…
azdrive-git-switcher-failed = The branches could not be read: { $detail }
azdrive-git-switcher-none = No branch matches what you typed.
azdrive-git-switcher-current = current
azdrive-git-switcher-keys = ↑ ↓ choose · ↩ switch · esc close
azdrive-git-row-tip = Switch to { $branch }
azdrive-git-row-current-tip = Current branch: { $branch }
azdrive-git-changes = { $changed ->
        [0] no changed files
        [one] one changed file
       *[other] { $changed } changed files
    } and { $untracked ->
        [0] no new files
        [one] one new file
       *[other] { $untracked } new files
    }
azdrive-git-switch-checking = Checking your uncommitted changes before switching to { $branch }…
azdrive-git-switch-carry = This folder has uncommitted changes ({ $changes }). The changed files are the same on { $branch }, so git keeps your changes when you switch.
azdrive-git-carry = Switch anyway (carry changes)
azdrive-git-carry-tip = Runs git switch { $branch } and keeps uncommitted changes
azdrive-git-switch-blocked = Your uncommitted changes to { $files } are different on { $branch }. Switching would overwrite them, so AzDrive does not switch. Commit or stash them first.
azdrive-git-switch-blocked-more = { $count ->
        [one] one more file
       *[other] { $count } more files
    }
azdrive-git-switch-unknown = AzDrive could not check your uncommitted changes ({ $why }), so it does not switch. To let git decide, run git switch { $branch } in the command bar yourself.
azdrive-git-why-too-big = the repository is too big
azdrive-git-why-timed-out = it took too long
azdrive-git-switch-gone = The branch { $branch } no longer exists. Close the list and open it again to refresh it.
azdrive-git-switch-bare = A bare repository has no working tree, so there is nothing to switch.
azdrive-git-switch-failed = The check before switching failed: { $detail }
azdrive-git-show-changes = Show changes
azdrive-git-show-changes-tip = List changed files
azdrive-git-back = Back
azdrive-git-back-tip = Back to branches

## The command bar at the foot of a folder
azdrive-cli-info = Search the current folder and subfolders as you type, or start with / to run commands (/ lists all commands, /help shows details). Use /go <path> to navigate and /sh <command> to run commands in your normal login shell. Command output appears above the bar; Ctrl+C stops running commands, arrow keys browse history, and Ctrl+F (Cmd+F on macOS) focuses the bar. Full-screen tools like vim or less require Open in Terminal.
azdrive-bar-go = Go to folder
azdrive-bar-sh = Run command in shell
azdrive-bar-undo = Undo
azdrive-bar-exit = Close window
azdrive-bar-search-all = Search every drive
azdrive-bar-scope-folder = Search this folder
azdrive-bar-scope-drive = Search this drive
azdrive-bar-scope-all = Search every drive
azdrive-bar-path-hint = A path or a program needs a command in front: /go <path> goes to a folder, /sh <command> runs a command in the shell.
azdrive-cli-stop = Stop
azdrive-cli-stop-tip = Interrupt command (Ctrl+C); click again to force quit
azdrive-cli-show-output = Show output
azdrive-cli-hide-output = Hide output
azdrive-cli-output-tip = Show or hide output of last command
azdrive-cli-why-no-output = No command has run yet.
azdrive-cli-open-terminal = Open in Terminal
azdrive-cli-open-terminal-tip = Open terminal in this folder
azdrive-cli-dismiss = Close
azdrive-cli-dismiss-tip = Close
azdrive-cli-output = Command output
azdrive-cli-typing-info = The command is still running. To answer a question it asks, click into its output and type there. Ctrl+C stops it.
azdrive-cli-running = Running…
azdrive-cli-done = Done
azdrive-cli-exit-code = Ended with code { $code }
azdrive-cli-ended = Ended
azdrive-cli-stopped = Stopped
azdrive-cli-busy = A command is still running. Wait for it to end, or stop it with Ctrl+C.
azdrive-cli-needs-terminal = { $program } takes the whole screen, so it needs a real terminal. Open one in this folder with Open in Terminal.
azdrive-cli-spawn-failed = The command could not be started: { $detail }
azdrive-cli-why-cloud = Commands run in folders on this computer, and this folder is in a cloud drive.
azdrive-cli-why-no-folder = Open a folder on this computer to run commands in it.
azdrive-cli-cd-no-home = There is no home folder.
azdrive-cli-cd-missing = There is no folder { $folder }.
azdrive-cli-cd-outside = { $folder } is not in a drive on this computer that AzDrive shows. Add the folder as a drive to go there.
azdrive-cli-action-status = Shows the sync, the branch and the uncommitted changes.
azdrive-cli-action-log = Shows the last 30 commits as a graph.
azdrive-cli-action-git = Runs git with what you type after it, without hooks.
azdrive-cli-action-switch = Opens the list of branches, filtered by what you type.
azdrive-cli-action-clear = Clear output
azdrive-cli-action-terminal = Opens your system's terminal in this folder.

## The frame: the sidebar, the location, the preview, the command line (the sidebar family)
azdrive-pie-sync-label = Sync
azdrive-pie-space-label = Space
azdrive-side-help = Help
azdrive-location-placeholder = Search, or type path
azdrive-group-navigate = Navigate
azdrive-ribbon-back = Back
azdrive-ribbon-forward = Forward
azdrive-ribbon-up = Up
azdrive-why-no-back = No previous folder in history.
azdrive-why-no-forward = No next folder in history.
azdrive-why-no-up = This is the top: there is no folder above it.
azdrive-preview-title = Preview
azdrive-preview-details = About this item
azdrive-sheet-preview = Preview
azdrive-sheet-trash = Move to trash
azdrive-sync-state-error-short = Not synced
azdrive-sheet-share = Share
azdrive-share-unavailable = This device cannot share files with other apps.
azdrive-share-not-shown = The file could not be shared: { $why }
azdrive-preview-cut-banner = Only the start of the file is shown
azdrive-preview-cut-detail = The file is { $size }. Open it to read all of it.

## The repository's page (the forge's views of the open folder's remote)
azdrive-forge-open = Repository
azdrive-forge-open-tip = Show files, commits, issues, pull requests and runs
azdrive-forge-tab = Repository
azdrive-forge-title = { $repo } on { $host }
azdrive-forge-accounts = Accounts
azdrive-forge-back = Back
azdrive-forge-reload = Reload
azdrive-forge-close = Close
azdrive-forge-why-no-folder = The repository's page needs a folder of this computer. Open one that was cloned from GitHub or GitLab.
azdrive-forge-why-no-repository = This folder is not in a git repository.
azdrive-forge-why-no-remote = This repository has no remote. Add one with “git remote add origin <address>” and it shows here.
azdrive-forge-why-not-a-forge = The remote of this repository is not an address on a git host.
azdrive-forge-copied = Copied
azdrive-forge-checked-out = Pull request #{ $number } is checked out as { $branch }.
azdrive-forge-checkout-failed = Pull request #{ $number } could not be checked out: { $why }
azdrive-forge-checking-out = Checking out pull request #{ $number } ...
azdrive-forge-checkout-no-folder = A pull request can only be checked out into a folder on this computer.
azdrive-forge-clone-copied = The clone address is on the clipboard: { $address }
azdrive-forge-opened = Opened: { $address }
azdrive-forge-open-failed = The address could not be opened: { $why }
azdrive-forge-no-local-file = This clone has no file { $path }.

# New website, Package as website, /deploy (new_website.rs, page_deploy.rs)
azdrive-menu-new-template = New from template
azdrive-menu-more-templates = More templates…
azdrive-website-title-of = New { $name } website in “{ $place }”
azdrive-website-title = New website in “{ $place }”
azdrive-website-search = Search
azdrive-website-group-websites = Websites
azdrive-website-group-documentation = Documentation
azdrive-website-group-blogs = Blogs
azdrive-website-group-servers = Apps with server
azdrive-website-none = No results
azdrive-website-name-label = Name
azdrive-website-name = Website
azdrive-website-create = Create
azdrive-website-making = Creating…
azdrive-website-made = “{ $name }” was created.
azdrive-website-made-readme = “{ $name }” was created. The commands are in README.md.
azdrive-website-taken = “{ $name }” already exists.
azdrive-website-local = { $name } needs a folder on this computer.
azdrive-website-no-answer = { $host } does not answer. Nothing was created.
azdrive-website-other-file = { $host } sent an unknown file. It was not used.
azdrive-website-failed = The website could not be created:
azdrive-menu-package-page = Package as website
azdrive-menu-deploy-azpages = Deploy to AzPages
azdrive-menu-deploy-azpages-of = Deploy to AzPages ({ $name })
azdrive-azworkspace-opens = Opening AzWorkspace…
azdrive-azworkspace-failed = AzWorkspace could not be opened: { $detail }
azdrive-azworkspace-no-answer = AzWorkspace does not answer.
azdrive-azworkspace-folder-gone = The folder is gone.
azdrive-why-no-azworkspace = AzWorkspace is not installed.
azdrive-offer-website = Website found
azdrive-offer-jobs = CI jobs found
azdrive-offer-deploy = Deploy
azdrive-offer-roll-out = Roll out to 5 %
azdrive-offer-run = Run
azdrive-offer-not-now = Not now
azdrive-ribbon-package-page = Package as website
azdrive-group-pages = Websites
azdrive-bar-deploy = Deploy folder as website
azdrive-why-page-local = A website can only be made from a folder on this computer.
azdrive-why-page-gone = This folder or file was renamed or deleted.
azdrive-why-page-root = Open or select the folder of the website. A whole drive is not a website.
azdrive-page-packaging = Packaging “{ $name }” as a website ...
azdrive-page-made = { $files ->
        [one] “{ $name }” is a website of one file ({ $size }), version { $version }, for proxy { $proxy }.
       *[other] “{ $name }” is a website of { $files } files ({ $size }), version { $version }, for proxy { $proxy }.
    }
azdrive-page-sent = Sent to visitors: { $after } instead of { $before }.
azdrive-page-next-place = The website is the file { $file }, in the drive “{ $drive }”. Proxy { $proxy } follows “{ $object }” in that drive and takes the website from there. It answers on { $address }.
azdrive-page-next-link = The website is the file { $file }. Publish it at { $link }, where proxy { $proxy } follows it.
azdrive-page-next-upload = The website was packaged as { $file } and uploaded to “{ $object }” in the drive “{ $drive }”. Proxy { $proxy } follows it there and takes the website from there. It answers on { $address }.
azdrive-page-next-file = The website is the file { $file }. Type /deploy to put it where proxy { $proxy } follows. To put it on the proxy directly, type: azproxy deploy “{ $file }” --proxy { $proxy }
azdrive-page-no-proxy = No proxy is installed from this computer. Install one with: azproxy install --ssh USER@HOST --key FILE --name NAME
azdrive-page-unknown-proxy = There is no proxy called { $name } here. Installed: { $names }.
azdrive-page-many-proxies = Several proxies are installed ({ $names }). Type /deploy and the name of one.
azdrive-page-record-bad = The record of proxy { $name } cannot be read: { $why }
azdrive-page-not-connected = Proxy { $name } is not connected yet. Connect it first with: azproxy connect PLACE-FILE --proxy { $name }
azdrive-page-drive-unrecorded = Proxy { $proxy } follows “{ $object }”, but its record does not say in which drive. Nothing was uploaded. Connect it again with: azproxy connect PLACE-FILE --proxy { $proxy }
azdrive-page-drive-unknown = Proxy { $proxy } follows “{ $object }” in the drive “{ $drive }”, which AzDrive does not have on this computer. Nothing was uploaded. Package the website, then put it on the proxy with: azproxy deploy FILE --proxy { $proxy }
azdrive-page-drive-encrypted = Proxy { $proxy } follows “{ $object }” in the drive “{ $drive }”. That drive is encrypted, and a proxy reads only unencrypted files. Nothing was uploaded.
azdrive-page-inside = The website would be written inside the folder it packages ({ $file }). Choose another folder.
azdrive-page-no-home = No home folder is set on this computer, so AzDrive cannot find the folder of azproxy.
azdrive-page-args-long = The text after /deploy is longer than { $max } characters.
azdrive-page-args-many = /deploy takes at most one word: the name of the proxy.
azdrive-page-no-keyring = This computer has no keychain for the owner key. Package the website with the azproxy command line, which keeps the key in a file.
azdrive-page-key-denied = The keychain did not give the owner key. Allow AzDrive to use it and try again.
azdrive-page-key-closed = The keychain is not open yet. Try again.
azdrive-page-key-failed = The keychain reported an error: { $why }
azdrive-page-key-damaged = The owner key in the keychain cannot be read: { $why } It was not changed.
azdrive-page-key-not-kept = The new owner key could not be saved in the keychain. No website was created.
azdrive-page-key-not-shown = The keychain has the owner key but does not give it out. It may be locked: unlock it and try again. No new key and no website were created.
azdrive-page-old-key-file = An older version of azproxy left the owner key in the file { $file }. Run “azproxy package FOLDER FILE.sdt” once: it moves the key into the keychain. Then try again.
azdrive-page-err-too-large = The folder is too large for a website. { $detail } The azproxy command line can raise a limit with --limit.
azdrive-page-err-secret = The folder contains a file that looks like a secret. Take it out of the folder, or add its path to the allow list of azproxy.json. { $detail }
azdrive-page-err-link = The folder contains a link, and a website cannot include links: { $detail }
azdrive-page-err-name = A name in the folder is not allowed in a website: { $detail }
azdrive-page-err-toml = The folder is not ready to be packaged: { $detail } “New website” creates a folder with an azproxy.json.
azdrive-page-err-io = The folder could not be read or the file could not be written: { $detail }
azdrive-page-err-upload = The website could not be uploaded to “{ $object }” in the drive “{ $drive }”: { $detail }
azdrive-page-err-other = The website could not be created: { $detail }
azdrive-page-warning = Note: { $text }
azdrive-page-file-made = The folder now has an azproxy.json, created from its sdt.toml. Change the website there: sdt.toml is no longer read.
azdrive-page-warnings-more = { $count ->
        [one] And one more note. Package the folder with azproxy package to read it.
       *[other] And { $count } more notes. Package the folder with azproxy package to read them all.
    }
azdrive-page-builds-not-kept = The build could not be added to the list of builds of { $host } ({ $why }). azproxy deploy cannot find it by its number.

# Backup servers of a drive (its menu)
azdrive-side-backup-hosts = Backup servers…
azdrive-hosts-title = Backup servers of “{ $name }”
azdrive-hosts-name = Server name
azdrive-hosts-term = Key valid for
azdrive-hosts-term-year = 1 year
azdrive-hosts-term-quarter = 90 days
azdrive-hosts-term-month = 30 days
azdrive-hosts-policy = Policy for a new key at your provider
azdrive-hosts-key-id = Access key ID
azdrive-hosts-secret = Secret access key
azdrive-hosts-save = Save in folder…
azdrive-hosts-busy = Saving…
azdrive-hosts-where = Folder for the files of the server
azdrive-hosts-saved = Copy the files in { $folder } to the server, with backups.pub from “azdrive keygen backups”. Then run there:
azdrive-hosts-until = { $name }, until { $day }
azdrive-hosts-last = Last backup: { $when } UTC
azdrive-hosts-no-backup = No backup yet
azdrive-hosts-remove = Remove
azdrive-hosts-remove-sure = Remove now
azdrive-hosts-remove-named = Remove { $name }
azdrive-hosts-bad-name = Use letters, digits, dots, dashes and underscores, 40 at most.
azdrive-hosts-name-taken = This server has a key already. Remove it first, or choose another name.
azdrive-hosts-key-missing = Enter the access key ID and the secret access key.
azdrive-hosts-folder-there = This folder already contains a folder with the server's name. Choose another folder.
azdrive-hosts-not-written = The files could not be written.
azdrive-hosts-key-left = The new key is still in the list. Remove it.
azdrive-hosts-failed = Backup servers:

# "Send to admin": a page goes to the admin who approves it
azdrive-menu-send-page = Send to admin
azdrive-ribbon-send-page = Send to admin
azdrive-ribbon-sent-pages = Sent websites
azdrive-why-send-page = Select a folder or a .sdt file.
azdrive-send-title = Send to admin
azdrive-send-looking = Checking drives…
azdrive-send-statements = Database statements: { $file }
azdrive-send-no-admin = No admin accepts websites on your open drives. Open the drive you share with your admin and try again.
azdrive-send-admin = Admin
azdrive-send-admin-code = Code of the admin: { $code }
azdrive-send-code-compared = The admin told me this code
azdrive-send-name = Your name
azdrive-send-message = Note
azdrive-send-expires = Expires after
azdrive-send-days = { $count ->
    [one] 1 day
   *[other] { $count } days
}
azdrive-send-go = Send
azdrive-send-sending = Sending ...
azdrive-send-done = The website was sent to { $name }.
azdrive-send-err-name = Enter your name
azdrive-send-err-code = Ask the admin for their code. When it is this one, check the box.
azdrive-send-err-other-key = Another computer packaged this website. Package the folder on this computer and send it again.
azdrive-send-err-package = The website cannot be sent: { $detail }
azdrive-send-err-statements = The database statements cannot be read: { $detail }
azdrive-send-err-answered = This request was already answered.
azdrive-send-err-drive = The drive did not answer: { $detail }
azdrive-send-err-drive-closed = The drive is not open. Open it and try again.
azdrive-send-err-other = The website was not sent: { $detail }
azdrive-sent-title = Sent websites
azdrive-sent-none = No websites sent yet
azdrive-sent-code = Your code: { $code }
azdrive-sent-head = { $host }, version { $version }
azdrive-sent-waiting = Waiting for { $name }, until { $date }
azdrive-sent-approved = Approved by { $name }, { $date }
azdrive-sent-approved-later = Approved by { $name }, { $date }. Later versions that ask for nothing new go live too.
azdrive-sent-refused = Refused by { $name }, { $date }: { $reason }
azdrive-sent-withdrawn = Withdrawn
azdrive-sent-expired = Expired
azdrive-sent-withdraw = Withdraw
azdrive-sent-check = Check now

# Links of an encrypted drive that open in a browser (links.rs)
azdrive-weblink-title = Share “{ $name }”
azdrive-weblink-title-many = Share { $count } items
azdrive-weblink-ends = Ends
azdrive-weblink-hour = In 1 hour
azdrive-weblink-day = In 1 day
azdrive-weblink-week = In 7 days
azdrive-weblink-month = In 30 days
azdrive-weblink-year = In 1 year
azdrive-weblink-password = Password (optional)
azdrive-weblink-password-short = The password needs at least { $count } characters.
azdrive-weblink-make = Create link
azdrive-weblink-making = Creating the link…
azdrive-weblink-copied = Link copied
azdrive-weblink-made = The link to { $name } is under My links
azdrive-weblink-mine = My links
azdrive-weblink-none = No links
azdrive-weblink-files = { $count ->
        [one] 1 file
       *[other] { $count } files
    }
azdrive-weblink-until = Until { $date }
azdrive-weblink-with-password = Password
azdrive-weblink-and-more = { $name } and { $count } more
azdrive-weblink-downloads = { $count ->
        [one] 1 download
       *[other] { $count } downloads
    }
azdrive-weblink-no-name = Link { $id }
azdrive-weblink-key-later = Not readable yet. Open My links again in a moment.
azdrive-weblink-no-copy = This link cannot be copied. Stop it and make a new one.
azdrive-weblink-paused = Paused
azdrive-weblink-paused-operator = Paused by the people who run the storage
azdrive-weblink-reported = Paused, because people have reported it
azdrive-weblink-resume = Resume
azdrive-weblink-more = There are more links than fit into this list.
azdrive-weblink-renew-ask = Give the links of this drive new addresses? The old ones stop working.
azdrive-weblink-renew = New addresses
azdrive-weblink-err-empty = There is no file in it.
azdrive-weblink-err-rules = The rules of this account do not allow this link.
azdrive-weblink-err-key-due = The drive gets a new key first. Try again in a moment.
azdrive-weblink-err-changed = Somebody has changed this link in the meantime.
azdrive-weblink-err-over = This link has ended.
azdrive-weblink-err-others = One of these links is somebody else’s, and you may not stop it.
azdrive-weblink-err-old-address = These links keep their old address: { $names }. Stop them and make new ones.
azdrive-weblink-err-other = The link could not be made or changed: { $why }.
azdrive-weblink-changed = Changed since: the link opens the old file.
azdrive-weblink-gone = Moved or deleted: the link opens the old files.
azdrive-weblink-other-page = Leads to another page than your links do.
azdrive-weblink-closing = Not stopped completely: anyone who opened the link before can still download. Press Stop again.
azdrive-weblink-stop = Stop
azdrive-weblink-stop-all = Stop all
azdrive-weblink-stop-sure = Stop now?
azdrive-weblink-stop-named = Stop link to { $name }
azdrive-weblink-err-page = The page for links does not answer: { $page }
azdrive-weblink-err-policy = The page { $page } may not read from this storage.
azdrive-weblink-err-read = This storage does not let a browser open links yet.
azdrive-weblink-err-long = This server does not support links longer than 7 days yet.
azdrive-weblink-err-files = A link opens at most { $count } files.
azdrive-weblink-err-many = This drive has reached its limit of links and server keys. Stop a link or remove a backup server first.
azdrive-versions-title = Versions of “{ $name }”
azdrive-versions-loading = Loading the versions…
azdrive-versions-none = No older versions
azdrive-versions-now = Now
azdrive-versions-restoring = Restoring…
azdrive-versions-restore-named = Restore version of { $date }
azdrive-versions-back = “{ $name }” is the version of { $date } again.
azdrive-options-link-page = Page that opens links

# Add drive > Storage operators
azdrive-operators-title = Storage providers
azdrive-operators-built-in = Built in
azdrive-operators-test-name = TEST { $name }
azdrive-operators-no-card = The provider file is missing. Add it again.
azdrive-operators-new-drive = New drive
azdrive-operators-new-drive-name = New drive at { $name }
azdrive-operators-seller = { $name }: { $contact }
azdrive-operators-link = Provider link
azdrive-operators-look = Check link
azdrive-operators-file = Open provider file
azdrive-operators-add = Add provider
azdrive-operators-remove = Remove
azdrive-operators-remove-name = Remove { $name }
azdrive-operators-ask-new = Is this the fingerprint the provider gave you?
azdrive-operators-ask-newer = This is a newer provider file. Is the address right?
azdrive-operators-have = You already have this provider.
azdrive-operators-ask-remove = Remove { $name }?
azdrive-operators-ask-remove-drives = Remove { $name }? These drives stop working until you add the provider again: { $drives }
azdrive-operators-no-link = A link starts with { $start }
azdrive-operators-not-added = This drive is from a storage provider that is not on this computer ({ $fingerprint }). Add the provider.
azdrive-operators-goes-to = Goes to storage provider { $operator }.
azdrive-operators-mismatch = The drive list names another storage provider than the key of this drive. Nothing was sent.
azdrive-operators-card-missing = The provider file of { $name } ({ $fingerprint }) is missing or was changed. Add the provider again.
azdrive-operators-failed = Failed: { $why }
azdrive-operators-list-unread = Done, but the list of providers cannot be read: { $why }

# Paying for an account (pay_page.rs, ui_pay_page.rs)
azdrive-paying-menu = Plan and payments…
azdrive-paying-title = Plan and payments
azdrive-paying-asks = Loading the prices…
azdrive-paying-until = Paid until { $when }: { $size }
azdrive-paying-plan = Storage
azdrive-paying-not-sold-so = Not sold for this period
azdrive-paying-pick-country = Choose a country
azdrive-paying-days = Your { $days ->
    [one] 1 day
   *[other] { $days } days
} of { $from } will become { $left ->
    [one] 1 day
   *[other] { $left } days
} of { $size }.
azdrive-paying-repeats = { $size } is paid every month.
azdrive-paying-repeats-other = { $size } is still paid every month. Each month adds a few days to your plan.
azdrive-paying-months = Numbers of your months, for a refund
azdrive-paying-copy = Copy number
azdrive-paying-how = How do you want to pay?
azdrive-paying-no-way = There is no way to pay for this in your country.
azdrive-paying-details-first = Fill in all fields first.
azdrive-paying-consent-first = Tick the box first.
azdrive-paying-price = { $size } for { $months ->
    [one] 1 month
   *[other] { $months } months
}: { $price }
azdrive-paying-monthly = You pay this again every month until you cancel.
azdrive-paying-at = You pay at { $host }.
azdrive-paying-consent = Please start the service now. If I cancel, I pay for what I have used until then.
azdrive-paying-order = Order and pay
azdrive-paying-what = { $size }: { $price }
azdrive-paying-waits = Pay in the browser. This page then goes on by itself.
azdrive-paying-earlier = You have ordered this and not paid yet. To choose again, cancel the order.
azdrive-paying-number = Order { $order }
azdrive-paying-give-up = Cancel the order
azdrive-paying-given-up = The order is canceled. You have not paid.
azdrive-paying-is-paid = This order is already paid.
azdrive-paying-on-its-way = This order cannot be canceled any more.
azdrive-paying-over = The order is over and not paid: { $why }
azdrive-paying-taken-back = The payment was taken back: { $why }
azdrive-paying-needs-help = Write to the operator of the storage. The order { $order } is paid, but it did not work: { $why }
azdrive-paying-stuck = The order { $order } is paid, but it did not work. Write to the operator of the storage.
azdrive-paying-nobody-fetched = No device fetched the month for 25 days. So the monthly payment has ended, and you get the money for that month back.
azdrive-paying-ended-taken-back = Your payment was taken back, so no more months come from it.
azdrive-paying-ended-stopped = Your payments were taken back more than once, so the monthly payment has ended.
azdrive-paying-never = The storage does not take this payment. Write to its operator.
azdrive-paying-still-open = The order { $order } is still open.
azdrive-paying-no-order = This order is not on this computer.
azdrive-paying-not-written = This computer could not save the order, so it was canceled. You have not paid.
azdrive-paying-month-later = Your paid month could not be added yet. AzDrive tries again.
azdrive-paying-voucher-again = The storage does not know about the voucher yet. Redeem it again in a minute.
azdrive-paying-nothing-on-sale = This storage sells nothing.
azdrive-paying-coming = Paid. The storage hears of it in a minute.
azdrive-paying-opens = Your account is being opened.
azdrive-paying-thanks = Paid. AzDrive adds the months by itself.
azdrive-paying-credited = Paid. { $days ->
    [one] 1 day of your new plan was added for the rest of the old one.
   *[other] { $days } days of your new plan were added for the rest of the old one.
}
azdrive-paying-no-browser = The browser did not open.

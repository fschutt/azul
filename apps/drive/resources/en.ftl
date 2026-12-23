# AzDrive's words. Every key the source names (`azdrive-...`) is here and in de.ftl
# (src/l10n_tests.rs). azcloud-kit's error table (`azlin-error-...`) and appkit's words
# (`kit-...`) are registered with these.

## The ribbon's tabs
azdrive-tab-home = Home

## The message bar over the content
azdrive-message-dismiss = Dismiss
azdrive-list-failed = Could not list this folder:
azdrive-transfer-failed = { $count ->
    [one] One item failed
   *[other] { $count } items failed
    }; “{ $name }”:

azdrive-transfer-left = { $count ->
        [one] The folder “{ $name }” stays: something is still in it.
       *[other] { $count } folders stay (for example “{ $name }”): something is still in them.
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

azdrive-why-read-only = This drive is browsed, not written (a database, a web server).
azdrive-why-open-folder = Open a folder of a drive first.
azdrive-why-open-and-select = Open a folder and select items first.
azdrive-why-select = Select one or more items first.
azdrive-why-pin-folder = Open a folder to pin it to Quick access.
azdrive-why-unpaid = This drive is read-only until it is paid: its files can still be read, copied and deleted.
azdrive-why-frozen = Azlin Storage set this drive to read-only for now; files can still be read, copied, and deleted.
azdrive-why-frozen-unknown = This drive is temporarily read-only; files can still be read and copied.
azdrive-why-lockdown = This drive takes no changes while the lockdown with its recovery code is pending.
azdrive-why-archived = This drive is locked: prove that it is yours and pay to get it back.
azdrive-why-banned = This drive is banned: its files can only be read and copied.
azdrive-why-closing = This drive is being closed: its files can be copied away until it is erased.
azdrive-why-moving = This drive is read-only while it is being moved: its files stay readable, and changes and deletes resume after the move.
azdrive-why-nothing-to-paste = Clipboard is empty: copy or cut something first.
azdrive-why-rename-one = Select exactly one item to rename.
azdrive-why-one-folder = Select one folder to open it in a new tab.
azdrive-why-open-result = Select a result to open.
azdrive-why-open-drive = Select a drive to open.
azdrive-why-open-pin = Select a pinned folder to open.
azdrive-why-open-item = Select an item to open.
azdrive-why-edit-folder = Edit opens a file; this is a folder.
azdrive-why-edit-one = Select one file to edit.
azdrive-why-built-in-drive = Home and the Azlin data folder stay.
azdrive-why-nothing-to-undo = No previous action to undo.
azdrive-why-restore-trash = Select items in the trash to put them back.
azdrive-why-versions = Versions are kept for a single file on an encrypted drive.
azdrive-why-no-trash = No trash to open from here.
azdrive-why-no-azterm = AzTerm is not installed next to AzDrive.
azdrive-why-terminal-cloud = Terminals open only in local folders; this folder is inside an S3 bucket.
azdrive-why-terminal-local = Open a local drive folder first.
azdrive-why-print-cloud = Download the file first before printing.
azdrive-why-print-folder = Select files to print; a folder does not print.
azdrive-why-search-contents-cloud = A cloud drive's files are searched through its index: turn on Index this drive first.
azdrive-why-index-local = The files of a drive on this computer are read where they are.
azdrive-why-no-search = No search is open.
azdrive-why-search-first = Search first: this opens the folder a result is in.
azdrive-why-one-result = Select one result
azdrive-why-save-search = Search first: Save search keeps the search box's text and its choices.
azdrive-why-no-saved-searches = No saved searches yet: Save search keeps the open one.
azdrive-why-not-saved = The open search is not a saved one.
azdrive-why-index-open = Open a drive to index it.
azdrive-why-no-cache = No cache folder available to store search index.
azdrive-why-select-drive = Select a drive first.
azdrive-menu-pin = Pin to Quick access
azdrive-menu-add-local-drive = Add folder as drive…
azdrive-menu-drive-properties = Drive properties
azdrive-menu-forget-saved-search = Forget this saved search
azdrive-menu-choose-location = Choose location…
azdrive-menu-recycle = Move to trash folder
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
azdrive-history-cleared-all = The places visited, the recent searches and the Back and Forward history are gone.
azdrive-history-cleared-recent = The places visited are gone (the pins stay).
azdrive-history-cleared-back-forward = Back and Forward start from here.
azdrive-search-saved = Saved the search “{ $name }”: Saved searches runs it again.
azdrive-saved-search-drive-gone = The drive the saved search “{ $name }” searched is not in the list any more.
azdrive-new-window-no-program = Could not locate the AzDrive executable to open another window.
azdrive-new-window-opens = Another window opens at “{ $path }”.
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
    }: Ctrl+V pastes them into the open folder.
azdrive-clipboard-copied = Copied { $count ->
        [one] one item
       *[other] { $count } items
    }: Ctrl+V pastes them into the open folder.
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
azdrive-transfer-drive-gone = The items' drive is gone.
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
azdrive-choose-a-folder = Choose a folder of a drive.
azdrive-drop-on-folder = Drop the items on a folder of a drive.
azdrive-upload-open-folder = Open a folder of a drive to upload into.
azdrive-cannot-upload = “{ $name }” cannot be uploaded:
azdrive-moving-to-trash = { $count ->
        [one] Moving one item
       *[other] Moving { $count } items
    } to the trash folder…
azdrive-deleting = { $count ->
        [one] Deleting one item…
       *[other] Deleting { $count } items…
    }
azdrive-name-taken = There is already an item named “{ $name }” in this folder.
azdrive-properties-select-drive = Select a drive to see its properties.
azdrive-properties-open-pin = Open a pinned folder to see its properties.
azdrive-link-local = Copied the items' paths (a link to share is a cloud drive's).
azdrive-link-no-keys = The drive's keys are not read yet: open one of its folders first.
azdrive-link-failed = Could not create share link:
azdrive-link-failed-for = No link to “{ $name }”:
azdrive-link-folder = A folder has no download link: copied its s3:// address.
azdrive-links-copied = { $count ->
        [one] Copied a link: anyone holding it can download the file for 7 days. It cannot be stopped.
       *[other] Copied { $count } links: anyone holding one can download its file for 7 days. They cannot be stopped.
    }
azdrive-email-opened = A new message with the items' addresses is open.
azdrive-email-no-app = The system has no mail app to open.
azdrive-zip-too-big = The selection is too big to compress in memory (more than 256 MB).
azdrive-compressing = { $count ->
        [one] Compressing one item…
       *[other] Compressing { $count } items…
    }
azdrive-unpinned = “{ $name }” left Quick access.
azdrive-pinned = “{ $name }” is pinned to Quick access.
azdrive-drive-not-saved = The drive could not be saved: { $detail }
azdrive-is-a-drive = “{ $name }” is a drive now.
azdrive-is-a-drive-already = “{ $name }” is a drive already.
azdrive-pick-not-a-drive = This folder is not on a drive of AzDrive. Add it as a drive first (Computer > Add folder as drive), or type a folder of a drive.
azdrive-drives-file-failed = The drives file could not be updated: { $detail }
azdrive-drive-removed = “{ $name }” was removed from AzDrive. Its files stay where they are.
azdrive-pick-not-a-folder = “{ $path }” is not a folder of a drive.
azdrive-preview-folder = Folder: open it to see its contents
azdrive-queue-waiting = { $count } waiting
azdrive-queue-paused = { $count } paused
azdrive-queue-progress = { $done } of { $total } ({ $percent }%)
azdrive-undo-rename = Undo rename of “{ $name }”
azdrive-close-waits = { $count ->
    [one] A transfer or sync still runs: AzDrive closes when it ends. Close again to stop it.
   *[other] { $count } transfers or syncs still run: AzDrive closes when they end. Close again to stop them.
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
azdrive-preview-wav-broken = No preview: a broken format chunk.
azdrive-preview-wav-no-format = No preview: no format chunk before the samples.
azdrive-preview-wav-no-channels = No preview: no channels or no sample rate.
azdrive-preview-wav-compressed = No preview: its samples are compressed, not PCM or float.
azdrive-preview-wav-no-samples = No preview: no samples in the file.
azdrive-preview-audio-format = No preview: azul plays raw samples and has no decoder for this audio format (a WAV file plays).
azdrive-preview-none = No preview available
azdrive-preview-failed = No preview:
azdrive-preview-pdf-unreadable = No preview: azul could not read this PDF.
azdrive-preview-pdf-not-drawn = No preview: the PDF's first page could not be drawn.
azdrive-preview-wav-too-big = No preview: the WAV file is too big to fetch for a preview.
azdrive-preview-video-too-big = No preview: the video is too big to fetch for a preview; open it instead.
azdrive-preview-too-big = No preview: the file is too big to fetch for a preview.
azdrive-preview-image-not-prepared = No preview: the image could not be prepared.
azdrive-preview-image-undecodable = No preview: azul cannot decode this image.
azdrive-preview-cloud-only = In the cloud only: open it to download it, or keep it on this device (Share > Sync).
azdrive-preview-synced = Synced: its copy is in the synced folder - open it, or preview it there.

## The sync's commands

azdrive-sync-why-open-cloud = Open a cloud drive to sync it with a folder.
azdrive-sync-why-local = This drive is already local. Select a cloud drive to sync with a folder.
azdrive-sync-why-no-conditional-writes = This storage provider does not support folder sync because it lacks conditional writes needed to detect concurrent changes on another device.
azdrive-sync-why-synced = This drive syncs with a folder already (Options > Drives).
azdrive-sync-why-no-cache = No cache folder available to store sync state.
azdrive-sync-why-open-synced = Open a synced folder or drive first (Share > Sync with folder).
azdrive-sync-why-select = Select files or folders of a synced folder first.
azdrive-sync-why-only-synced = Only the files of a synced folder are kept on this device or freed.
azdrive-sync-menu-pair = Sync with folder on this computer…
azdrive-sync-menu-open-folder = Open synced folder
azdrive-sync-menu-now = Sync now
azdrive-sync-menu-resume = Resume syncing
azdrive-sync-menu-pause = Pause syncing
azdrive-sync-menu-stop = Stop syncing…
azdrive-sync-menu-trash = Trash…

## Dialogs and Options

azdrive-delete-title = Delete for good
azdrive-delete-question = Are you sure you want to delete { $count ->
        [one] “{ $name }”
       *[other] these { $count } items
    } from “{ $drive }” for good?
azdrive-delete-cannot-undo = This cannot be undone.
azdrive-delete-can-restore = The drive keeps its last { $days } days: “Restore as of…” in its menu brings the whole drive back as it was on a day (everything on it, not only these files).
azdrive-delete-folders = A folder goes with everything in it.
azdrive-delete-warning = { $count ->
        [one] Deletes one item
       *[other] Deletes { $count } items
    } from “{ $drive }”.
azdrive-delete-button = Delete
azdrive-forget-title = Remove drive “{ $name }”?
azdrive-forget-what = AzDrive signs this computer out of the drive, removes its keys from the keychain, and deletes local copies, indexes, and settings. Keys stay only if a key change is unfinished or paid months exist only locally. The Azlin Bridge leaves the drive, and other local apps using these keys (such as AzMail) lose access.
azdrive-forget-what-keys-stay = AzDrive signs this computer out of the drive and deletes local copies, indexes, and settings. The keys and paid months stay because the recovery code was never verified and may be your only access. They are removed once the code is verified, no key change is pending, and paid months are saved on the drive. The Azlin Bridge leaves the drive.
azdrive-forget-files-stay = Its files stay where they are.
azdrive-forget-button = Remove
azdrive-location-folder = Folder (name of the drive first: Home/docs)
azdrive-location-move-here = Move here
azdrive-location-copy-here = Copy here
azdrive-location-move-title = Move selected items to
azdrive-location-copy-title = Copy selected items to
azdrive-voucher-what = A voucher adds its months (or its value) to “{ $name }”'s paid period.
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
azdrive-props-in-keyring = in the system keychain (never in a file)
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
azdrive-options-details-pane = Details pane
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
azdrive-device-removed = Removed { $device } from “{ $name }”: it can no longer sign in, and the links of 30 days or a year that it made have ended. It still holds the current drive key and cached files. To revoke all file access too, rotate keys via Drive menu > I was hacked: new keys.
azdrive-device-remove-failed = The device could not be removed:
azdrive-restore-type-time = Type the time to restore the drive to: type “2 hours ago” or a UTC time like 2026-10-10 08:00.
azdrive-restore-unknown-time = “{ $text }” is not a recognized time. Try “2 hours ago” or a UTC time like 2026-10-10 08:00.
azdrive-restore-in-future = That time is still to come.
azdrive-restore-too-old = AzDrive can restore the last { $days } days (what the drive keeps).
azdrive-restored-files = “{ $drive }” is as it was at { $at }: { $count ->
        [one] one file came
       *[other] { $count } files came
    } back or went. The drive as it was before the restore stays in its history.
azdrive-restored-objects = “{ $drive }” is as it was at { $at }: { $count ->
        [one] one object came
       *[other] { $count } objects came
    } back or went.
azdrive-restore-queued = The restore of “{ $drive }” as of { $at } is queued at the Azlin server ({ $request }): the drive's node does it later.
azdrive-restore-open-first = Open the drive first: its session is read from the keychain.
azdrive-restore-encrypt-first = This drive is not encrypted yet, so it has no history to restore from: encrypt it first (Encrypt this drive).
azdrive-restore-out-of-range = The time is out of range.
azdrive-restore-node-failed = The drive's node did not restore it:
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
        [0] The ignore file leaves no file to sync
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
        [0] Waiting for you
        [one] Waiting for you: one file ({ $names })
       *[other] Waiting for you: { $count } files ({ $names })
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
azdrive-sync-mass-delete-there = The drive reports that { $count } of { $of } files in this folder were deleted on another device. Local files were left untouched in case this was accidental or ransomware.
azdrive-sync-mass-delete-here = { $count } of { $of } files disappeared from this local folder (was a drive disconnected or emptied?). Remote files were left untouched.
azdrive-sync-pair-what = The files of the folder on this computer and of the drive's folder are kept the same, both ways. New files under 25 MB come down by themselves; bigger ones stay in the cloud until you open them (Options > Drives).
azdrive-sync-pair-folder = Folder on this computer
azdrive-sync-pair-prefix = Folder of the drive (empty: the whole drive)
azdrive-sync-pair-ok = Sync
azdrive-sync-pair-title = Sync “{ $name }” with folder
azdrive-sync-conflict-what = “{ $name }” was changed on this computer and on the drive since they were last the same.
azdrive-sync-another-device = another device
azdrive-sync-conflict-theirs = The drive's version: { $size }, from { $device }.
azdrive-sync-keep-mine = Keep local version: upload this computer's file to the drive
azdrive-sync-take-theirs = Use drive version: overwrite this computer's file with the drive's version
azdrive-sync-keep-both = Keep both: drive version keeps the name, local version becomes a copy
azdrive-sync-decide-later = Decide later
azdrive-sync-conflict-title = Someone changed this file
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
        [one] One file turned
       *[other] { $count } files turned
    } into what looks like encrypted data.
azdrive-sync-burst-stopped = AzDrive stopped sending changes of “{ $name }” to the drive - what the drive changes still comes here.
azdrive-sync-burst-changes = Changes
azdrive-sync-i-was-hacked-button = I was hacked…
azdrive-sync-changes-are-mine = These changes are mine
azdrive-sync-burst-title = Many files changed at once
azdrive-sync-hacked-what = Lock the drive down (every other computer, key and link loses access) and put its files back as they were before the changes.
azdrive-sync-lock-down = Lock down…
azdrive-sync-hacked-not-azlin = Only an Azlin drive can be locked down and restored by AzDrive: do it at the storage service's console.
azdrive-sync-hacked-title = I was hacked
azdrive-sync-mass-files = Files
azdrive-sync-mass-keep = Keep files
azdrive-sync-mass-delete-here-too = Delete here too
azdrive-sync-mass-delete-there-too = Delete on drive too
azdrive-sync-mass-title = Delete most files?
azdrive-sync-stop-title = Stop syncing “{ $name }”?
azdrive-sync-stop-what = The files stay where they are: on the drive, and in { $folder }. Changes no longer travel between them.
azdrive-sync-stop-button = Stop syncing
azdrive-sync-trash-title = Trash of “{ $name }”
azdrive-sync-trash-what = Files the drive deleted were moved here from the synced folder. Restore puts a file back where it was - beside the file that has its name now, if there is one - and it syncs up again.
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
azdrive-sync-trash-more = …and { $count } more
azdrive-sync-auto-everything = Everything
azdrive-sync-auto-new-under = New files under { $mb } MB
azdrive-sync-auto-pinned = Only pinned folders
azdrive-sync-auto-nothing = None (manual only)
azdrive-sync-auto-download = Download by themselves
azdrive-sync-under-mb = New files under (MB)
azdrive-sync-keep-gb = Keep local copies at most (GB; empty: no limit)
azdrive-sync-keep-gb-note = The least recently used files are freed first. Pinned files stay.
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
        [one] An unencrypted copy of a file opened by an older AzDrive stays on this computer because unsynced changes may remain: { $folders }. Delete the folder once you no longer need it.
       *[other] { $files } unencrypted copies of files opened by an older AzDrive stay on this computer because unsynced changes may remain: { $folders }. Delete the folders once you no longer need them.
    }
azdrive-sync-send-kept = Send again
azdrive-sync-kept-unreadable = Could not re-upload kept files now because the sync record is unreadable ({ $why }). The next sync will retry.
azdrive-sync-sent-again = { $count ->
        [one] The kept file goes to the drive again with the next sync.
       *[other] The { $count } kept files go to the drive again with the next sync.
    }
azdrive-sync-problem = { $code ->
        [symlink-skipped] A link (never followed)
        [special-file] Not a regular file
        [bad-name] A name that can't be synced
        [bad-remote-name] A name on the drive no system can hold
        [invalid-here] A name this computer can't hold (kept on the drive)
        [portability] A name another system can't hold
        [display-risk] A misleading name
        [name-collision] Two names this disk takes for one
        [type-conflict] A file here, a folder on the drive (or the other way round)
        [through-link] Inside a symlink: skipped for safety
        [link-refused] A link from another device (not created)
        [mount-point] Another disk inside the folder
        [hardlink] A hard link to a file outside the folder
        [unreadable] Can't be read
        [changed-during-sync] Changed while syncing (next time)
        [settling] Just changed (synced once it's quiet)
        [save-in-progress] An app is saving it
        [locked] Locked by another app
        [too-large] Too large
        [disk-reserve] Not enough free space on this computer
        [disk-full] This computer's disk is full
        [quota-exceeded] The drive is full
        [transient] The drive failed for it (tried again)
        [rate-limited] The drive asked to wait
        [remote-offline] The drive can't be reached
        [sign-in-needed] Sign in again (your changes are kept)
        [update-needed] Update AzDrive to sync this drive
        [remote-entry-unreadable] The drive's entry can't be read (kept as it is here)
        [remote-index-unreadable] Could not read drive index (no local changes made)
        [remote-rollback] Drive returned an older state (no local changes made)
        [server-restored] The drive was restored from its backup
        [hash-mismatch] The drive's bytes are damaged (the old version stays)
        [decompression-bomb] A compressed file larger than it says
        [mass-delete-held] Many deletes wait for you
        [loop-frozen] Keeps changing back and forth: waits for you
        [deleted-elsewhere-kept] Deleted on another device while this one was away: kept
        [root-missing] The folder is gone (a disk not connected?)
        [root-replaced] The folder is not the one that was paired
        [state-reset] Re-paired safely (no files deleted)
        [ignore-change] Stopped syncing after a change to the ignore file
        [renamed-to-invalid] Renamed to a name another system can't hold
        [busy] Other devices kept changing the drive (tried again)
        [io-error] A read or write failed
        [conflict-held] A conflict waits for you
        [uploads-paused] Uploads paused until you answer
        [held-back] Waits for a free network
        [server-moved] Drive moved to a new address (no local changes made)
        [read-only] The drive takes no new files now (kept here)
        [xattrs-not-synced] Attributes and tags are not synced (the content is)
        [watch-limited] Some folders are not watched: a change there is found a minute later
        [unchecked] A check was left out: this computer could not answer it
       *[other] Not synced
    }
azdrive-sync-none = No drive syncs with a folder yet: a cloud drive's menu in the source list (or Share > Sync with folder) pairs it with one.
azdrive-sync-freed = Freed { $count ->
        [one] one file
       *[other] { $count } files
    } on this computer; the drive keeps them.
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
azdrive-sync-pair-whole-path = Type the whole path of the folder (it starts at the top of the disk).
azdrive-sync-pair-synced = This drive syncs with a folder already.
azdrive-sync-pair-taken = { $folder } syncs with another drive already; pick a folder outside it.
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
azdrive-shortcut-delete = Delete (a local drive keeps it in its trash folder)
azdrive-shortcut-delete-for-good = Delete for good
azdrive-shortcut-copy = Copy
azdrive-shortcut-cut = Cut
azdrive-shortcut-paste = Paste
azdrive-shortcut-undo = Undo
azdrive-shortcut-new-folder = New folder
azdrive-shortcut-group-select = Select
azdrive-shortcut-select-all = Select all
azdrive-shortcut-toggle-focused = Select or clear focused item
azdrive-shortcut-extend = Extend the selection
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
azdrive-find-status-contents = Searching file contents… { $n } found
azdrive-find-status-drive-names = Searching the drive's names… { $n } found
azdrive-find-status-cached = Searching the last listing, then the cloud… { $n } found
azdrive-find-status-cloud = Searching names in the cloud (slower)… { $n } found
azdrive-find-status-searching = Searching… { $n } found
azdrive-find-status-stopped = The search stopped: { $error }
azdrive-find-none = No items match your search.
azdrive-find-status-found = { $count ->
        [one] { $n } item found
       *[other] { $n } items found
    }
azdrive-find-status-found-first = { $count ->
        [one] { $n } item found (the first ones)
       *[other] { $n } items found (the first ones)
    }
azdrive-find-note-index-contents = The drive's names come from its index on this computer, file contents from its search index (Index this drive).
azdrive-find-note-index = The drive's names come from its index on this computer; Index this drive (the Search tab) searches its files' contents too.
azdrive-find-note-cloud-contents = A cloud drive is searched by name over a listing of every file below this folder (slower than a folder on this computer), file contents from its search index.
azdrive-find-note-cloud = A cloud drive is searched by name, over a listing of every file below this folder: slower than a folder on this computer, and file contents are not searched.
azdrive-find-empty-searching = Searching…
azdrive-find-empty-cloud = The search looked at the names in this folder and every folder below it; a cloud drive's files are not read.
azdrive-find-empty-contents = The search looked at the names and the contents of the files in this folder and every folder below it.
azdrive-find-empty-names = The search looked at the names in this folder and every folder below it; File contents (the Search tab) reads the files too.
azdrive-index-status-looking = Indexing: looking at the files…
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
azdrive-status-selected-of = { $n } of { $shown } selected
azdrive-status-available = { $size } available
azdrive-status-clipboard = { $count } on the clipboard
azdrive-status-transfers-failed = { $count ->
        [one] one transfer failed
       *[other] { $count } transfers failed
    }
azdrive-audio-no-output = no audio output
azdrive-audio-cannot-play = The sound cannot play: { $why }
azdrive-preview-select = Select a file to preview.
azdrive-preview-loading = Loading the preview of “{ $name }”…
azdrive-preview-mono = mono
azdrive-preview-stereo = stereo
azdrive-preview-channels = { $count } channels
azdrive-preview-stop = Stop
azdrive-preview-play = Play
azdrive-preview-video-note = { $name } (H.264, picture only)
azdrive-details-recovery-health = Recovery health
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
    } at the root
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
azdrive-folder-unreadable-detail = See the error message above. Press Refresh (F5) to try again.
azdrive-folder-empty = This folder is empty.
azdrive-folder-empty-detail = Drop files here from your computer, or use New folder (or Upload) on the ribbon's Home tab.
azdrive-folder-filter-none-detail = The search looks at the names in this folder.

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
azdrive-side-unpinned = “{ $name }” left Favorites
azdrive-side-drop-folders = Drop folders on Favorites to pin them.
azdrive-side-pinned = { $count ->
        [one] One folder pinned
       *[other] { $count } folders pinned
    } to Favorites.
azdrive-side-state-busy = Syncing
azdrive-side-state-locked = Its keys are in the keychain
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
azdrive-keyring-denied = The keychain refused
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
azdrive-keyring-not-forgotten = A key of the removed drive could not be taken out of the keychain:
azdrive-keyring-forget-by-hand = It can stay there: no program uses it any more.
azdrive-forget-keys-kept = The keys of “{ $name }” and the months paid for it stay on this computer: they may be the only way into the drive. They go once its recovery code is checked and known to the Azlin server, no key change is unfinished, and the months paid are in the drive too. Add the drive again, finish what is open, check the code, then remove the drive once more. If a key change that was never finished is what keeps them, only a new key change ends it: the drive's menu, “I was hacked: new keys”.
azdrive-forget-bridge-busy = The bridge is still busy. Remove the drive when it is done.
azdrive-forget-busy-title = Removing drive
azdrive-forget-busy = Taking “{ $name }” off this computer: its keys, copies, indexes and settings.
azdrive-forget-failed = “{ $name }” is still on the list: { $why }. Remove it again to try the rest.
azdrive-forget-bridge-mail = { $n ->
    [one] “{ $name }” stays: the Azlin Bridge has an unsent e-mail. Turn the bridge off first.
   *[other] “{ $name }” stays: the Azlin Bridge has { $n } unsent e-mails. Turn the bridge off first.
}
azdrive-forget-bridge-on = “{ $name }” stays: the Azlin Bridge did not stop. { $why }
azdrive-forget-grant-kept = Another drive of yours is signed in at { $provider }, so this drive's sign-in was kept: it may be the same one. To end it, remove the app under the apps with access in your { $provider } account.
azdrive-forget-grant-in-account = { $provider } cannot end a sign-in from here. To end this drive's, remove the app under the apps with access in your account: { $page }
azdrive-forget-grant-not-ended = The sign-in to { $provider } could not be ended ({ $why }): it stays valid until you remove the app under the apps with access in your { $provider } account.
azdrive-side-sign-in-again = Sign in again…
azdrive-keyring-saved = “{ $name }” is saved; its keys are in the system keychain.
azdrive-keyring-not-saved = The keys of “{ $name }” could not be saved:
azdrive-keyring-kept-until-close = They are kept until AzDrive closes.
azdrive-keyring-bridge-unreadable = The bridge's password could not be read:
azdrive-keyring-bridge-new = Press New password
azdrive-unlock = Unlock
azdrive-unlock-drives = Unlock drives
azdrive-unlock-bar-one = “{ $name }” is locked: its keys are in this computer's keychain, and AzDrive reads them when you unlock it.
azdrive-unlock-bar-many = { $count } drives are locked: their keys are in this computer's keychain, and AzDrive reads them when you unlock them.
azdrive-unlock-locked = This drive is locked
azdrive-unlock-locked-detail = Its keys are in this computer's keychain. Unlock reads them; the system may ask for your password or Touch ID.
azdrive-locked = “{ $name }” is locked: its keys left AzDrive's memory.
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
azdrive-os-cannot-open = The system could not open { $path }.
azdrive-os-not-a-url = { $url } is not a URL: { $detail }
azdrive-list-folder-failed = Could not list the folder:
azdrive-deleted-for-good = { $count ->
        [one] Deleted one item for good.
       *[other] Deleted { $count } items for good.
    }
azdrive-deleted-with-history = Deleted { $count ->
        [one] one item
       *[other] { $count } items
    }. “Restore as of…” in the drive's menu brings { $count ->
        [one] it
       *[other] them
    } back for { $days } days.
azdrive-trashed = { $count ->
        [one] Moved one item
       *[other] Moved { $count } items
    } to the trash folder. Undo brings { $count ->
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
azdrive-restore-trash-failed = Could not put back:
azdrive-undo-failed = Could not undo:
azdrive-zipped = Compressed into “{ $name }” ({ $size }).
azdrive-zip-failed = Could not compress:
azdrive-settings-not-saved = The settings could not be saved:
azdrive-index-not-removed = The index could not be removed: { $detail }
azdrive-drives-file-unreadable = The drives file could not be read: { $detail }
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
    } ({ $at }) that device takes the drive and every other device loses it. If that was not you, cancel it in AzDrive now.
azdrive-lockdown-pending = A lockdown with the recovery code is pending until { $until }: then every other device loses this drive. If that was not you, cancel it now with your recovery code.
azdrive-lockdown-cancel = Cancel lockdown
azdrive-period-not-bought = The next month of “{ $drive }” could not be bought { $tries } times in a row: { $why }. AzDrive tries again every hour.
azdrive-lockdown-cancelled = The lockdown with the recovery code was canceled. If you did not start it, someone has your recovery code: make a new one (Drive menu > I was hacked: new keys).

## Use with other programs

azdrive-bridge-copy = Copy
azdrive-bridge-not-set-up = The Azlin Bridge shows an Azlin drive in Finder, Explorer and the file managers.
azdrive-bridge-drive = Drive
azdrive-bridge-address = Your e-mail address (the user name in the other programs)
azdrive-bridge-set-up = Set up
azdrive-bridge-setting-up = Setting up…
azdrive-bridge-needs-drive = Open an encrypted Azlin drive first.
azdrive-bridge-needs-address = Type your e-mail address.
azdrive-bridge-device = Azlin Bridge
azdrive-bridge-start = Start
azdrive-bridge-computer = You set this up in AzDrive on a computer.
azdrive-bridge-what-more = Other programs on this computer get your mail and calendars through it.
azdrive-bridge-change = Change
azdrive-bridge-off = Turn off
azdrive-bridge-remove = Remove
azdrive-bridge-leave-again = Try again
azdrive-bridge-still-in = The bridge has left “{ $name }”, but its access has not ended yet.
azdrive-bridge-still-in-reason = Reason: { $why }
azdrive-bridge-drives-not-read = The bridge's list of drives cannot be read: { $why }
azdrive-bridge-device-left = The bridge is still in the drive's list of devices. Remove it there. { $why }
azdrive-bridge-new-password = New password
azdrive-bridge-working = One moment…
azdrive-bridge-failed = That did not work:
azdrive-bridge-no-sending = To send mail from other programs, set up this address in AzMail first and then press Change and Set up here.
azdrive-bridge-running = The Azlin Bridge is running on this computer: connect to it with these settings and the bridge's password (Finder: Go > Connect to Server; Explorer: Map network drive).
azdrive-bridge-not-running = The Azlin Bridge is set up but not running.
azdrive-bridge-start-failed = The bridge did not start: { $why }
azdrive-bridge-port-taken = Another program uses port { $port } of this computer. The bridge cannot start, and gets a new password at its next start.
azdrive-bridge-renewed = The bridge has a new password. Copy it into your other programs.
azdrive-bridge-new-port = Another program uses port { $before }. The bridge now has port { $port }: change it in your other programs first.
azdrive-bridge-mail-waits = { $n ->
    [one] One e-mail is not sent yet.
   *[other] { $n } e-mails are not sent yet.
}
azdrive-bridge-not-sent = { $n ->
    [one] One e-mail could not be sent. { $why }
   *[other] { $n } e-mails could not be sent. { $why }
}
azdrive-bridge-still-sending = The bridge is still sending. Turn it off in a few minutes.
azdrive-bridge-mail-later = { $n ->
    [one] One e-mail waits here. It is sent when you start the bridge.
   *[other] { $n } e-mails wait here. They are sent when you start the bridge.
}
azdrive-bridge-mail-not-counted = It is not known whether e-mails wait to be sent: { $why }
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
azdrive-bridge-password-copied = Copied the bridge's password: paste it where the other program asks for the password. It leaves the clipboard again in a minute.

## Panes

azdrive-pane-details = Details

## Recovery health

azdrive-method-code = Recovery code
azdrive-method-contacts = Trusted contacts
azdrive-method-device = Another device
azdrive-method-passkey = Passkey
azdrive-health-line = { $health ->
        [green] Green
        [yellow] Yellow
       *[red] Red
    }: { $methods ->
        [one] 1 method
       *[other] { $methods } methods
    }, { $checked ->
        [never] the code never checked
       *[other] the code checked on { $checked }
    }
azdrive-health-add-method = add a second method
azdrive-health-check-code = check the code (Options > Drives > Test)
azdrive-health-new-code = create another recovery code
azdrive-health-older-code = create another recovery code: this one is the older, shorter kind (128 bits, 26 characters)
azdrive-health-not-registered = the Azlin server does not have the recovery code yet: AzDrive sends it again at every start
azdrive-kit-not-active-yet = The emergency kit comes once the Azlin server has this code (AzDrive is registering it, and tries again at every start): until then the code cannot lock the drive down or find it.
azdrive-enc-key-refused = The Azlin server refused the recovery code of “{ $name }” ({ $why }): create another code (the drive's menu: I was hacked: new keys) and print its kit.
azdrive-invite-title = Add device
azdrive-invite-making = Creating join code…
azdrive-invite-what = On your other device, open AzDrive > Add drive > Enter code, then paste this join code for “{ $name }”, scan the QR code or open the file. The code works once and contains the key of the drive: never send it by email or to someone else.
azdrive-invite-save = Save to file…
azdrive-invite-file-name = AzDrive join code.txt
azdrive-invite-not-made = No join code was made: { $why }
azdrive-invite-seal-damaged = The join code is corrupted. Request a new code.
azdrive-join-invite-left-title = Join code still valid
azdrive-join-invite-left = Joined “{ $name }” and saved its key locally. Could not delete the temporary invite key from the drive ({ $why }), so anyone with that code can still open the key. Rotate keys via Drive menu > I was hacked: new keys if the code was exposed.
azdrive-add-joining = Joining the drive…
azdrive-add-not-joined = The drive was not joined: { $why }
azdrive-method-code-checked = Checked on { $on }
azdrive-method-code-no-checks = no more checks
azdrive-method-code-next = next check on { $on }
azdrive-method-code-never = Never typed back: create another recovery code
azdrive-method-contacts-none = None
azdrive-method-contacts-handed = { $handed } of { $total } shares handed over ({ $names })
azdrive-method-contacts-too-few = { $handed } of { $total } shares handed over ({ $names }): two open the code
azdrive-method-devices = { $count ->
        [0] None counted
        [one] 1 other device has the key
       *[other] { $count } other devices have the key
    }
azdrive-method-passkey-later = Not yet: a passkey comes with a later AzDrive
azdrive-methods-warning = Fewer than two ways back in: with one, losing it locks you out of the drive. Add trusted contacts or another device.

## The emergency kit and the drills

azdrive-kit-title = Azlin Emergency Kit
azdrive-kit-generic-name = your Azlin drive
azdrive-kit-only-key = This is the only key to your files. Azlin can't reset it: without this code and without your devices nobody can open them, Azlin neither.
azdrive-kit-keep-apart = Keep it apart from your computers and phones: in a drawer at home, in a safe, or on a USB stick kept somewhere safe. Never type it into a website and never send it to anyone.
azdrive-kit-how-to-use = To use it, in AzDrive: the drive's menu, then “Unlock with recovery code” on a computer the drive is on, or “Lock down with recovery code” when your devices are lost or in someone else's hands.
azdrive-kit-whoever-has-it = Whoever has this page can ask for your drive. Your devices are told at once, and a recovery with it waits 48 hours so that they can stop it.
azdrive-kit-code-label = Recovery code
azdrive-kit-qr-label = Recovery code as QR code
azdrive-kit-for-drive = For the drive “{ $name }”, made on { $made }.
azdrive-kit-for-generic = For { $name }, made on { $made }.
azdrive-kit-no-pdf = azul's PDF writer made no file (a build without its `pdf` feature?).
azdrive-kit-print = Print…
azdrive-kit-save-pdf = Save as PDF…
azdrive-kit-usb = Save to USB stick…
azdrive-kit-take-photo = Or take a photo of this QR code with your phone and keep it offline.
azdrive-kit-print-open = It is open in your PDF viewer: print it from there. AzDrive deletes this copy when the dialog closes.
azdrive-kit-print-failed = It could not be opened for printing: { $why }
azdrive-kit-saved = Saved { $name }
azdrive-kit-not-saved = It was not saved.
azdrive-kit-usb-title = Save to USB stick
azdrive-kit-writing = Saving to { $folder }…
azdrive-kit-written = Saved on the stick: { $path }
azdrive-kit-not-written = Could not be saved: { $why }
azdrive-drill-what = A short check that the recovery code of “{ $name }” still works: type it from your emergency kit (any case, with or without dashes). It is checked on this computer and kept nowhere.
azdrive-drill-code = Recovery code
azdrive-drill-later = Later
azdrive-drill-stop = Stop checks
azdrive-drill-check = Check
azdrive-drill-title = Do you still have your emergency kit?
azdrive-drill-passed-title = Emergency kit works
azdrive-drill-passed-next = That is the recovery code of “{ $name }”. AzDrive asks again on { $day }.
azdrive-drill-passed = That is the recovery code of “{ $name }”.
azdrive-drill-not-the-code = That is not this drive's recovery code. If your kit is lost, create another code (the drive's menu: I was hacked: new keys) and print its kit.
azdrive-drill-not-a-code = Invalid recovery code: expected 52 letters and digits in 13 groups of four. A code of 26 letters and digits in five groups, made before 2026-12, works too.
azdrive-drill-not-this-drives = That is not this drive's recovery code.
azdrive-drill-wrap-of-another-key = The recovery key stored in this drive matches a different drive key than this computer holds, so this code cannot unlock it here. Rejoin from a computer with the current key, or create another code via “I was hacked: new keys”.
azdrive-drill-not-checked = The code could not be checked
azdrive-drill-stopped = No more checks of the recovery code: two printed shares are a second way to recover it.
azdrive-method-test = Test
azdrive-method-add = Add…
azdrive-method-remove = Remove
azdrive-method-count-again = Count again
azdrive-recovery-none = No encrypted drive yet: an Azlin drive's menu in the source list offers “Encrypt this drive”.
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
azdrive-contacts-file-other-suite = The key for { $name } is of suite { $found }, and shares are sealed to keys of suite 4. Ask { $name } to update AzDrive and to send a new contact key file.
azdrive-contacts-file-damaged = The key file for { $name } is damaged. Ask { $name } to send it again.
azdrive-contacts-file-unreadable = The file for { $name } could not be read: { $why }
azdrive-contacts-key-twice = { $name } has the contact key of someone above.
azdrive-contacts-two-shares = Two shares give the code back: paste the replies of two contacts (or type their printed shares).
azdrive-contacts-shares-no-code = These two shares do not give a code back: one is mistyped, or of a code made before the last one.
azdrive-contacts-label-drive = the drive “{ $name }”
azdrive-contacts-label-generic = an Azlin drive
azdrive-share-title = Azlin Recovery Share
azdrive-share-subtitle = Share { $index } of { $of }, for { $name }, made on { $day }.
azdrive-share-one-of-three = This is one of three recovery shares for { $drive }. One share cannot unlock it alone; any two together restore the recovery code.
azdrive-share-keep-safe = Keep it somewhere safe. The owner of the drive may ask you for it one day, when their computers and their kit are lost. Give it only to them: meet them, or call them on a number you know - never because of an email or a message you did not expect.
azdrive-share-how-to-use = They type the text below into AzDrive (the drive's menu, then “Recover with trusted contacts”), or scan the QR code. Their devices are told, and the recovery waits 48 hours.
azdrive-share-label = Share
azdrive-share-qr-label = Share as QR code
azdrive-contacts-forgotten = The trusted contacts are no longer counted. The shares they hold still give back the recovery code: to make them useless, create another code (the drive's menu: I was hacked: new keys).
azdrive-contacts-copied = Copied: paste it into a message to that person.
azdrive-contacts-add-what = Three trusted contacts each get a share of the recovery code. Two shares together recover the code, one alone is useless. A recovery waits 48 hours, so that your devices can cancel it.
azdrive-contacts-add-keys = For someone with AzDrive, choose the contact key file their AzDrive made (Options > Drives > Become trusted contact). Leave it empty to print their piece instead.
azdrive-contacts-add-code = Your recovery code (from the emergency kit)
azdrive-contacts-person = Person { $n }
azdrive-contacts-name = Name
azdrive-contacts-key-placeholder = Contact key file (empty: print)
azdrive-contacts-choose = Choose…
azdrive-contacts-choose-title = Contact key file
azdrive-contacts-make = Create shares
azdrive-contacts-add-title = Trusted contacts for “{ $name }”
azdrive-contacts-made-what = Hand each piece to its person. A sealed one opens only in their AzDrive: send it by any message. A printed one is paper: give it to them yourself.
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
azdrive-contacts-answer-what = Someone asks for your piece of a recovery code. Scammers pretend to be friends: answer only if the owner asked you themselves - meet them, or call them on a number you know - and their screen shows this safety number:
azdrive-contacts-answer-safe = Your share alone cannot unlock the drive, and the owner's devices are alerted with a 48-hour window to stop recovery.
azdrive-contacts-send-answer = Send them this answer:
azdrive-contacts-numbers-match = Numbers match: { $label } ({ $day })
azdrive-contacts-numbers-match-older = Older share: { $label } ({ $day })
azdrive-contacts-answer-title = Check who is asking
azdrive-contacts-recover-test-what = To test your trusted contacts, send this request to two of them. The answers are checked on this computer; the drive is not locked.
azdrive-contacts-recover-what = Send this request to two of your trusted contacts, and call them or meet them: they answer only when the safety number on their screen is this one.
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
azdrive-contacts-old-request = That request is from an older AzDrive. Ask the person who recovers to update AzDrive and to send a new request.
azdrive-contacts-not-a-share = That is not a sealed share (azlin-share:...).
azdrive-contacts-err-not-a-share = not a sealed share
azdrive-contacts-err-other-key = it is sealed for a different key than this computer has
azdrive-contacts-err-not-a-request = not a request
azdrive-contacts-err-damaged = the share kept is damaged
azdrive-contacts-err-key-gone = this computer no longer has the key for that share
azdrive-contacts-no-key = No contact key was made: { $why }
azdrive-contacts-taken = You hold share { $index } of { $of } of the recovery code of { $label }. If they ever ask you for it: Options > Drives > Help with recovery.
azdrive-contacts-not-taken = The share was not taken: { $why }.
azdrive-contacts-no-answer = No answer was made: { $why }.
azdrive-contacts-no-request = No recovery request was made: { $why }
azdrive-contacts-old-code = The two shares give a code, but not this drive's: they are of a code made before the last one. Add the contacts again.
azdrive-contacts-tested-title = Trusted contacts work
azdrive-contacts-tested = Verified: two shares restore this drive's recovery code. No lockdown was triggered.
azdrive-contacts-held-key-only = A contact key sent, no share taken yet
azdrive-contacts-held-taken = A share of { $label }, taken on { $day }
azdrive-contacts-held = A share of { $label }
azdrive-contacts-held-none = None. When someone asks you to be a trusted contact, create a key here.
azdrive-contacts-be-contact = Become trusted contact…
azdrive-contacts-take = Accept share…
azdrive-contacts-help = Help with recovery…

## Encrypted drives

azdrive-enc-err-no-key = this computer has no key for this drive
azdrive-enc-err-no-index = this build of AzDrive has no drive index to open encrypted drives with
azdrive-enc-err-device-no-key = This device has no key for the drive.
azdrive-enc-err-made-later = This drive did not exist yet at that time. Choose a later date.
azdrive-enc-err-code-mismatch = That recovery code does not match the drive's recovery key.
azdrive-enc-err-no-lockdown-pending = No lockdown is pending any more. Either it was called off, or its notice ended and the drive was handed over - the Azlin server does not say which. Look at the drive's devices before you rely on either.
azdrive-enc-err-no-recovery-key = The drive has no recovery key at its Azlin server (its recovery sheet was made before AzDrive registered one).
azdrive-enc-groups-and = { $rest } and { $last }
azdrive-enc-confirm-title = Encrypt “{ $name }”?
azdrive-enc-confirm-cannot-tell = This drive already has files and shows no visible key files, and this computer has no key for it. If the drive is already encrypted, stop here and use “Unlock with recovery code…”. Encrypt only if it was never encrypted before.
azdrive-enc-confirm-1 = Its files are encrypted on this computer before they leave it: Azlin stores ciphertext under random names, without the files' names or folders.
azdrive-enc-confirm-2 = This computer keeps the drive's key in its keychain. Other computers get it with a join code from one that has it.
azdrive-enc-confirm-3 = You get a RECOVERY CODE: the only way back in when every computer with the key is lost. Azlin cannot reset it.
azdrive-enc-confirm-4 = Then the drive's files move into the encryption. It runs in the background and continues where it stopped if AzDrive closes.
azdrive-enc-encrypt = Encrypt
azdrive-enc-hide = Hide
azdrive-enc-sheet-check = The code is hidden now. To check that you have it, type groups { $groups } of the code from your copy:
azdrive-enc-sheet-next = When it is saved, the next step hides the code and asks for groups { $groups } of it, typed from your copy - the printed kit, the saved file, your password manager. Pasting it from this screen would only show that the boxes work.
azdrive-enc-sheet-hide = Hide code and check
azdrive-enc-sheet-show = Show code again
azdrive-enc-group = Group { $n }
azdrive-enc-written-down = I have written it down
azdrive-enc-sheet-title = Recovery code
azdrive-enc-unlock-what = This computer has no key for this drive. Type its recovery code (any case, with or without dashes) to keep the key here.
azdrive-enc-unlock = Unlock
azdrive-enc-unlock-title = Unlock “{ $name }”
azdrive-enc-lock-down = Lock down
azdrive-enc-lockdown-title = Lock down “{ $name }”
azdrive-enc-rotate-title = New keys for “{ $name }”?
azdrive-enc-rotate-when = Use this when a computer, a phone or a key of this drive may be in someone else's hands.
azdrive-enc-rotate-1 = 1. The drive is locked down: every other computer, every key and every shared link loses access at once.
azdrive-enc-rotate-2 = 2. The drive gets a new key, and you get a NEW RECOVERY CODE. The old code stops working, and so do the further recovery codes you made (printed kits) and the shares your trusted contacts hold of the old code.
azdrive-enc-rotate-3 = 3. Your other computers join again with a new join code from this one; links are shared again; incoming mail gets a new drop key.
azdrive-enc-rotate-then = Then re-encrypting every file is recommended: afterwards the files as they are now no longer open with the old key.
azdrive-enc-rotate-history = Older versions of your files and the trash stay readable after the change, so a restore to a time before it works. They also stay readable to anyone who held the old key and can reach your storage, until they expire: new keys cannot take that back.
azdrive-enc-rotate-button = Lock down, change keys
azdrive-enc-reencrypt-title = Re-encrypt every file?
azdrive-enc-reencrypt-why = Recommended after a compromise. The files of “{ $name }” are under the new key now, but each file still has its own old file key: whoever copied the drive's data and its old key before the lockdown could read those copies. Older versions in the drive's history stay readable with the old key until they expire.
azdrive-enc-reencrypt-how = Re-encrypting writes every file anew with new keys. It runs in the background and continues where it stopped if AzDrive closes.
azdrive-enc-reencrypt-button = Re-encrypt everything
azdrive-enc-only-azlin = Only an Azlin drive can be encrypted.
azdrive-enc-only-azlin-lockdown = Only an Azlin drive can be locked down.
azdrive-enc-rotating-title = Changing keys
azdrive-enc-rotating = Locking the drive down, then making its new key and recovery code…
azdrive-enc-reencrypting = The files of “{ $name }” are being re-encrypted in the background.
azdrive-enc-encrypting-title = Encrypting drive
azdrive-enc-encrypting = Creating the drive's keys (the recovery code's protection takes a few seconds)…
azdrive-enc-groups-wrong = Groups { $groups } are not all the code's. Look at what you wrote down: the setup finishes when they are.
azdrive-enc-migrating-title = Encrypting files
azdrive-enc-migrating = The files of “{ $name }” are being encrypted. You can hide this: it continues in the background, and where it stopped if AzDrive closes.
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
azdrive-enc-migrated-changed = Some changed meanwhile: “Encrypt” again moves them.
azdrive-enc-migrate-stopped = Encrypting files for “{ $name }” paused: { $why }. It will resume from here next time.
azdrive-enc-rotated = “{ $name }” is locked down with new encryption keys: { $members } other devices/invites removed, { $codes } recovery codes removed, and { $links } share links revoked. Previous trusted contact shares are no longer valid; re-create them.
azdrive-enc-rotated-mail = Incoming mail has a new drop key: give it to your mail Worker (AzMail, or azdrive cloud mail-drop).
azdrive-enc-not-rotated = The new keys are not finished
azdrive-enc-not-rotated-why = { $why }. Try again on this computer: a rotation that stopped continues where it stopped. Until it is done, do not rely on the old recovery code; the code shown at the end is the one to keep.
azdrive-enc-rotated-left-over = The new keys are in place. These leftovers of the change could not be cleared (they do no harm; the next key change clears them): { $what }
azdrive-enc-reencrypted = { $count ->
        [one] One file
       *[other] { $count } files
    } of “{ $name }” { $count ->
        [one] has
       *[other] have
    } new keys: the files as they are now no longer open with the old key. Their older versions and the trash still do, until they expire.
azdrive-enc-reencrypt-damaged = { $count ->
        [one] One damaged file was
       *[other] { $count } damaged files were
    } left as they were.
azdrive-enc-reencrypt-stopped = Re-encrypting “{ $name }” paused: { $why }. It will resume from here next time.
azdrive-enc-key-not-registered = The recovery code of “{ $name }” is not registered yet ({ $why }): AzDrive sends it again at the next start and every day. Until then it unlocks the drive's files but cannot lock the drive down, and the drive's health is red.
azdrive-enc-locked-title = “{ $name }” is locked down
azdrive-enc-locked = The lockdown with the recovery code is pending{ $until ->
        [none] { "" }
       *[other] { " " }until { $until }
    }: the drive takes no writes, and a device of the owner may still cancel it. Then every other device and key loses the drive, and this computer keeps it.
azdrive-enc-not-locked = The drive was not locked down
azdrive-enc-checking-title = Checking recovery code
azdrive-enc-checking = Checking the drive's recovery key against the code (a few seconds)…
azdrive-enc-lockdown-bad-code = Invalid recovery code (expected 52 characters in 13 groups of four, or 26 in five groups for a code made before 2026-12) or missing Azlin server for this drive.
azdrive-enc-locking-title = Locking down drive
azdrive-enc-locking = Signing the lockdown with the recovery code…

## A user's own errors

azdrive-err-not-found = “{ $name }” does not exist.
azdrive-err-invalid-name = “{ $name }” is not a valid name: { $reason }
azdrive-err-range = The requested range is outside “{ $name }”.
azdrive-err-io = File error: { $detail }
azdrive-err-unsupported = Not supported yet: { $detail }

## The sync on a metered network

azdrive-sync-status-metered = Paused (metered network)
azdrive-sync-status-locked = Locked (waits for Unlock)

## Encrypted drives at the purchase

azdrive-enc-your-new-drive-encrypted = Your new drive is encrypted on this computer: nobody else - Azlin included - can open its files. This recovery code is the only way back in when every computer with the drive is lost.
azdrive-enc-write-down-print-save = Write it down, print it or save the emergency kit, and keep it apart from this computer (a safe is a good place). It is stored nowhere: this is the one time it shows.
azdrive-enc-from-computer-lost-drive = From a computer that lost access, the recovery code starts a 48-hour lockdown (no writes allowed, cancelable with the recovery code). Afterward, every other device and key loses access and only this computer keeps the drive.
azdrive-enc-lockdown-started-recovery-code = A lockdown started with the recovery code can only be canceled using the recovery code. Enter the drive's recovery code from its emergency kit.
azdrive-enc-cancel-lockdown = Cancel lockdown
azdrive-enc-your-current-recovery-code = Your current recovery code, if you have it
azdrive-enc-token-server-takes-new = The Azlin server accepts the new code only when signed by the current one. Without it, the drive still gets new keys, but the old code can keep locking down the drive and canceling lockdowns.
azdrive-enc-sheet-title-new = Recovery code of your new drive
azdrive-enc-code-copied = Copied: paste it into your password manager now - the clipboard is cleared in a minute.
azdrive-enc-cancel-title = Cancel lockdown of “{ $name }”
azdrive-enc-finishing-title = Finishing encryption
azdrive-enc-finishing = Creating a new confirmed recovery code (the previous unconfirmed code is invalidated)…
azdrive-enc-setting-up-title = Setting up encryption
azdrive-enc-setting-up = Every file of the drive is encrypted on this computer before it leaves it. Creating the drive's keys and its recovery code (a few seconds)…
azdrive-enc-new-drive-ready = “{ $name }” is ready: encrypted on this computer, its emergency kit set up.
azdrive-enc-err-keeps-previous-code = the Azlin server keeps the drive's previous recovery code: it takes a new one only signed with the current one (type it under “I was hacked: new keys”)
azdrive-enc-not-current-code = That is not the current recovery code; older rotated codes no longer work.
azdrive-enc-new-drive-not-encrypted = { $why }. The drive was created, but it is not encrypted yet. Choose “Encrypt this drive…” from its menu before adding files.
azdrive-enc-new-drive-encrypted-elsewhere = { $name } was encrypted on the computer it was bought on. Open it here with an invite from that computer, or with its recovery code: “Unlock with recovery code…” in its menu.
azdrive-enc-new-code-old-key = The stored recovery key for “{ $name }” uses a different drive key than this computer has. Rejoin from an updated device or unlock with the recovery code; no changes were made.
azdrive-enc-new-code-wrap-moved = The recovery key for “{ $name }” changed concurrently, so the key was not replaced. Reopen the drive and try again.
azdrive-enc-new-code-failed = A new recovery code for “{ $name }” was not created: { $why }. The drive is encrypted and your files are not affected; AzDrive makes the code again the next time the drive is opened.
azdrive-enc-no-token-server-here = The drive's Azlin server is not known here.
azdrive-enc-cancelling-title = Canceling lockdown
azdrive-enc-cancelling = Signing the cancelation with the recovery code…

## Lockdowns, the metered network, paper

azdrive-lockdown-needs-encryption = A lockdown triggered with the recovery code requires the recovery code to cancel, which this AzDrive build (without encryption) cannot read.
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
azdrive-sync-health-gentle = syncing gently
azdrive-sync-health-slow = syncing slowly, big files wait
azdrive-sync-health-waits = waiting for a network
azdrive-paper-send-to = Send it to:

## A banned drive, a drive's space

azdrive-ban-refused = This drive is banned ({ $reason }): it takes no uploads, new folders or links. Copy your files to this computer before it closes.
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
    } not copied to { $folder } yet ({ $names }). AzDrive tries again at its next look.
azdrive-archive-rescue-no-space = This computer has too little free space to copy the drive: { $needed } needed, { $free } free. Free some space, or copy it elsewhere with “Copy everything to this computer”.
azdrive-archive-rescue-why-disk-space = could not read available disk space
azdrive-archive-rescue-note-room-unknown = the free space of the disk cannot be read: the copy begins without the look at its room ({ $why })
azdrive-archive-rescue-note-unrecorded = { $count ->
        [one] 1 file was
       *[other] { $count } files were
    } in the folder with no record that this copy wrote them: they are kept as they are, and a change on the drive does not reach them
azdrive-archive-rescue-problem-record = AzDrive tried to copy this drive's files to { $folder }, but the backup record cannot be read now: { $why }; copy skipped. AzDrive tries again at its next look.
azdrive-archive-rescue-problem-list = AzDrive could not copy this drive's files to { $folder }: the drive's list cannot be read ({ $why }). AzDrive tries again at its next look.
azdrive-archive-open-copy = Open copy
azdrive-archive-locked = “{ $drive }” was locked on { $locked } because it stayed unpaid since { $paid }: its files were moved to one offline copy. To get it back, prove that it is yours and pay for the time it was kept for you ({ $months ->
        [one] 1 month
       *[other] { $months } months
    }). Restoring it can take some days. Files you copied to this computer stay where they are.
azdrive-archive-locked-proven = “{ $drive }” is proven to be yours. It was locked on { $locked } after staying unpaid since { $paid }: pay at least { $months ->
        [one] 1 month
       *[other] { $months } months
    } to get it back. Restoring it can take some days.
azdrive-archive-restore-pending = Your payment arrived: “{ $drive }” is being brought back from its offline copy. This can take some days; AzDrive opens it as soon as it is back.
azdrive-archive-back = “{ $drive }” is back. Its files are where you left them.
azdrive-archive-get-back = Get my drive back
azdrive-archive-pay = Pay and restore
azdrive-archive-proving = Proving that “{ $drive }” is yours…
azdrive-archive-proof-failed = “{ $drive }” could not be proven yours: { $why }
azdrive-archive-no-key-here = This computer has no key of “{ $drive }”. Type the drive's recovery code to prove it is yours.
azdrive-archive-no-key-at-all = “{ $drive }” has neither a recovery code nor a device key to verify ownership, so it cannot be restored.
azdrive-archive-wrong-key = That key is not one of “{ $drive }”: use the recovery code of this drive, or a computer that used it before it was locked.
azdrive-archive-try-again = The proof for “{ $drive }” ran out of time. Try again.
azdrive-archive-not-locked = “{ $drive }” is already unlocked.
azdrive-archive-not-paid = The payment for “{ $drive }” has not arrived yet: once it is paid, AzDrive names it in the proof again.
azdrive-archive-other-tier = This payment is for another size than “{ $drive }”: a locked drive comes back in its own size; change it once the drive is back.
azdrive-archive-code-title = Get “{ $name }” back
azdrive-archive-code-why = This drive was locked because it stayed unpaid. Azlin keeps no name or address of anyone, so only the drive's recovery code proves that it is yours. Type it, then pay to get the drive back.
azdrive-archive-sync-locked = Locked since { $locked }: its files are in one offline copy, the ones here stay
azdrive-archive-sync-restoring = Coming back from its offline copy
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
azdrive-usage-nearly-full = “{ $name }”: The drive is nearly full ({ $about ->
        [yes] about { $used } of { $quota } used, counted after compression, estimated on this computer
       *[no] { $used } of { $quota } used, counted after compression
    }): free up space{ $bigger ->
        [none] .
       *[other] { " " }or move it to { $bigger } (Renew, then choose it).
    }
azdrive-usage-full = “{ $name }”: The drive is full ({ $about ->
        [yes] about { $used } of { $quota } used, counted after compression, estimated on this computer
       *[no] { $used } of { $quota } used, counted after compression
    }): new files are refused until space is freed{ $bigger ->
        [none] .
       *[other] { " " }or the drive moves to { $bigger } (Renew, then choose it).
    }

## Cash by post

azdrive-cash-waiting = Waiting for your letter: postal cash takes a while, AzDrive checks once a day.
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
azdrive-cash-copy-keep = Keep this; AzDrive adds your drive once the money has arrived.
azdrive-cash-copy-daily = Postal cash takes a few days to arrive; AzDrive checks status daily with no separate notification, so check back in a day or two.
azdrive-cash-copy-lost = If this computer is lost: open AzDrive on another computer, choose Add drive > Enter code, then type the code below or scan its QR code.
azdrive-cash-copy-key = The claim code is the key to the drive: whoever has it can add the drive. Keep this page like a key, never send the code to anyone and never post it with the cash.
azdrive-cash-copy-label = Claim code
azdrive-cash-copy-qr = The same claim code as a QR code: a phone's camera reads it, and AzDrive takes the text it shows as it is.
azdrive-cash-slip-amount = Amount: { $amount } - { $words }.
azdrive-cash-slip-envelope = Put this slip and exactly { $amount } in cash in the envelope.
azdrive-cash-slip-send = Send it to the address above. Azlin activates the order when the letter arrived; this slip holds no key to the drive.
azdrive-cash-slip-expires = The order ends unpaid on { $day } if no letter arrived by then.
azdrive-cash-slip-title = Azlin cash order - slip to post
azdrive-cash-slip-subtitle = For checkout { $checkout }, { $amount }, made on { $made }.
azdrive-cash-slip-label = Activation code
azdrive-cash-slip-qr = The same activation code as a QR code, for Azlin to read the slip back.
azdrive-cash-ended = Your cash order ended: { $why }.
azdrive-cash-no-token-server = No Azlin server is set to ask for the drive: start AzDrive with --token-url or set AZLIN_TOKEN_URL.
azdrive-cash-unreadable-code = AzDrive cannot read that ({ $detail }): type the claim code as your copy prints it, or scan its QR code.
azdrive-cash-print-open = It is open in your PDF viewer: print it from there. AzDrive deletes this copy at its next start.
azdrive-cash-both-pages = Save or print both pages. Keep your copy; post the slip with exactly { $amount } in cash to the address on it.
azdrive-cash-claim-code-is = Your claim code (it is on your copy too) - another computer adds the drive with it:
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
azdrive-add-no-payment-method-app = No payment method of this app is offered for this country: the payment page opens in your browser.
azdrive-add-pay = Pay with
azdrive-add-name-card = Name on card
azdrive-add-choose-source-first = Choose a source first.
azdrive-add-azdrive-browses-source-does = Read-only: AzDrive cannot change this source.
azdrive-add-name = Name
azdrive-add-wait-step = Wait for the step that runs.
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
azdrive-add-refund = Not happy? Write us an e-mail: { $page }
azdrive-add-pay-confirming = The payment is being confirmed.
azdrive-add-pay-details-first = Fill in the payment details first.
azdrive-add-sold-by = { $name } - sold by { $seller }
azdrive-add-more-sources = { $count } more sources need a build of AzDrive with OpenDAL or the database drivers.
azdrive-add-sign-in-waiting = Waiting for the sign-in in your browser …
azdrive-add-signing-in = Signing in …
azdrive-add-signed-in = Signed in to { $provider }. Add drive keeps the refresh token in this computer's keychain.
azdrive-add-sign-in-runs = The sign-in runs
azdrive-add-sign-in-again = Sign in to { $provider } again
azdrive-add-sign-in-to = Sign in to { $provider }
azdrive-add-testing = Testing the connection …
azdrive-add-test-failed = The connection failed: { $why }
azdrive-add-test-runs = The connection test runs.
azdrive-add-save-keys = Save keys
azdrive-add-choose-folder = Choose folder
azdrive-add-choose-database = Choose database file

## Add a drive: sign-in, buying, saving

azdrive-add-cannot-open-source = This app cannot open that source.
azdrive-add-no-encryption = This build of AzDrive cannot encrypt drives, and every Azlin drive is encrypted as it is made: it makes none.
azdrive-add-sign-in-cancelled = The sign-in was canceled.
azdrive-add-sign-in-timed-out = The sign-in did not come back in time. Try again.
azdrive-add-sign-in-unsupported = This computer cannot run the sign-in: { $why }.
azdrive-add-sign-in-unfinished = The sign-in did not finish: { $why }.
azdrive-add-sign-in-token-failed = The sign-in's token request failed: { $why }
azdrive-add-no-config-folder = There is no configuration folder to save the drive in.
azdrive-add-drive-with-session = “{ $name }” is a drive now; its session is in the system keychain.
azdrive-add-drive-ready = “{ $name }” is ready: it is in the source list.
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
azdrive-add-pay-page-open = The payment page is open in your browser. The drive appears here once the payment went through.
azdrive-add-pay-page-open-yourself = Open this payment page in your browser: { $page }. The drive appears here once the payment went through.
azdrive-add-stopped-waiting-for = Stopped waiting for the payment of checkout { $checkout }. A payment made now still brings the drive: AzDrive asks in the background, and again at its next start.
azdrive-add-stopped-waiting = Stopped waiting
azdrive-add-not-made = The new drive could not be created: { $why }
azdrive-add-unsaved = { $problem } The drive works until AzDrive closes; its session is in the keychain.
azdrive-add-unsaved-again = { $problem } The drive works until AzDrive closes; its session is in the keychain, and AzDrive adds it again at its next start.
azdrive-add-checkout-dropped = The checkout { $checkout } is not waited for any more: { $why }.
azdrive-add-checkout-taken-back = The checkout { $checkout }: { $why }. It may come back - a refund can fail, a dispute can be won - and then its drive arrives here by itself. AzDrive keeps the checkout and asks about it once a day for { $days } days.
azdrive-add-picked-up = Code accepted. AzDrive asks for the drive now, then once a day until the money arrived: postal cash takes a while.
azdrive-add-claim-not-kept = The claim code was not kept: { $why }
azdrive-add-months-not-fetched = The paid months of the checkout { $checkout } could not be fetched: { $why }.
azdrive-add-months-stopped = Paid months for checkout { $checkout } stopped updating ({ $why }). If the payment succeeds or a dispute is won, AzDrive will add them automatically (checking weekly for { $days } days).
azdrive-add-checkout-unfinished = The checkout { $checkout } could not be finished in the keychain's list ({ $why }); AzDrive asks about it again at its next start.
azdrive-receipt-not-kept = The receipt of your payment could not be saved on this computer: { $why }. The drive is yours all the same. Keep the confirmation of your payment.
azdrive-add-options-failed = The payment options could not be loaded: { $why }
azdrive-add-options-failed-short = The payment options are not here yet. Try again.
azdrive-add-options-missing = The Azlin server returned no payment options. Try again in a moment.
azdrive-order-page-not-ours = The payment URL returned by the Azlin server failed verification, so the order was canceled without charging you. Check your Azlin server setting.
azdrive-order-price-changed = The price changed from { $shown } to { $charged } during checkout, so no order was placed. Review the refreshed prices and try again.
azdrive-order-changed = Order amount differed ({ $charged } vs { $shown }), so no order was placed. Review the refreshed prices and try again.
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
azdrive-receipt-refund = Not happy?
azdrive-receipt-refund-says = Write us an e-mail: { $to }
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
azdrive-order-earlier-paid = Your previous order ({ $checkout }) is already paid and will arrive once confirmed; no duplicate order was created.
azdrive-order-earlier-open = Your earlier order for this ({ $checkout }) may still be paid, so AzDrive does not start another one yet. Try again in a moment.
azdrive-order-no-room = { $waiting } unfinished orders wait already. Let them be paid or end them first.
azdrive-order-not-kept = The keychain did not keep the order ({ $why }), so it was not sent.
azdrive-order-lock-unread = Could not check the drive's price lock ({ $why }), so no order was placed. Open the drive and try again.
azdrive-renew-lock-unread = The drive's price lock cannot be read now. Open the drive and try again.
azdrive-order-not-shown-paid = The order { $checkout } is paid: its drive arrives as soon as the payment is confirmed.
azdrive-order-not-shown-open = The order { $checkout } could not be closed and may still be paid: its drive comes if it is.
azdrive-grant-local-only = The months you paid for ({ $drive }) are kept on this computer only: { $why }. Back up AzDrive's data folder so that they are not lost with it.
azdrive-add-no-sign-in-waits = No sign-in waits for an answer.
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
        [one] 1 month is bought for “{ $drive }”. It is added at the next look at the drive, within a few hours.
       *[other] { $months } months are bought for “{ $drive }”. The first is added at the next look at the drive, within a few hours, and each next one a week before the paid period ends.
    }
azdrive-tier-change-bought = The new plan for “{ $drive }” is paid. An upgrade takes effect within a few hours, a downgrade at the end of the paid period.
azdrive-tier-change-waits = “{ $drive }” moves to the smaller plan at the end of its paid period, from { $at }.
azdrive-tier-change-too-full = “{ $drive }” does not fit the smaller plan yet: free { $free } first. The new plan starts after that.
azdrive-tier-changed = “{ $drive }” is on { $tier } now{ $days ->
        [0] .
       *[other] ; its remaining paid time counts { $days } days of it.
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
azdrive-add-no-sign-in-for = A { $scheme } source does not sign in; its form takes its keys.
azdrive-add-missing-client = To sign in to { $provider }, AzDrive needs the OAuth client id registered for it: set { $variable } or { $setting } in the shared Azlin config (~/.azlin/config.json).
azdrive-add-no-refresh-token = { $provider } gave no refresh token, so the drive could not stay signed in. Sign in again and allow offline access.

## Recovery keys (the kit's lookup, a second kit, a key removed)

azdrive-keys-label-second-kit = another recovery code
azdrive-keys-label-findable = recovery code (finds the drive on a new computer)
azdrive-keys-none-known = This computer knows no recovery keys of the drive: Check them first.
azdrive-keys-not-this-drives = That is not a recovery code of this drive (none of its keys at the Azlin server).
azdrive-keys-kit-what = Type the recovery code from the drive's emergency kit. AzDrive finds the drive at its Azlin server by the code alone, then locks it down for this computer: the drive's other devices are told and have 48 hours to stop it.
azdrive-keys-find = Find drive
azdrive-keys-kit-title = Recover drive with emergency kit
azdrive-keys-found-one = The kit's code belongs to this drive. Lock it down for this computer? Its other devices are told and may stop it within 48 hours; then the drive is this computer's.
azdrive-keys-found-several = The kit's code belongs to these drives. Lock one down for this computer?
azdrive-keys-found-title = Drive of this kit
azdrive-keys-add-title = Another recovery code for “{ $name }”
azdrive-keys-add-what = A second emergency kit: a new recovery code that opens the drive as the first does - for a kit kept in another place. Type a recovery code the drive has now; then the new one shows once, to write down.
azdrive-keys-add-button = Create code
azdrive-keys-findable-title = Register emergency kit of “{ $name }”
azdrive-keys-findable-what = On a new computer the emergency kit finds this drive only when its code is registered. Type the recovery code to register it.
azdrive-keys-findable-button = Register
azdrive-keys-remove-title = Remove recovery key of “{ $name }”
azdrive-keys-remove-what = “{ $label }” stops locking the drive down. Type a recovery code the drive has to confirm. The drive's last key always stays.
azdrive-keys-a-code = A recovery code of the drive
azdrive-keys-listed = Recovery keys at the Azlin server ({ $count }, listed on { $day })
azdrive-keys-not-listed = Recovery keys at the Azlin server: not listed yet
azdrive-keys-add-another = Add another recovery code…
azdrive-keys-from-before = from before
azdrive-keys-added-on = added on { $day }
azdrive-keys-key-line = { $label } - { $added }
azdrive-keys-key-line-unverified = { $label } - { $added }, not verified yet
azdrive-keys-remove-button = Remove…
azdrive-keys-findable-missing = The emergency kit is not registered: a new computer cannot find this drive with it.
azdrive-keys-make-findable = Register kit…
azdrive-keys-never-had = A drive this computer never had:
azdrive-keys-recover-kit = Recover with kit…
azdrive-keys-recover-contacts = Recover with contacts…
azdrive-keys-recovering-until = Recovering { $drive }: its lockdown is pending until { $until }. Then Finish adds the drive here.
azdrive-keys-recovering = Recovering { $drive }: its lockdown is pending. Then Finish adds the drive here.
azdrive-keys-finish = Finish
azdrive-keys-recovered-name = Recovered drive
azdrive-keys-no-azlin-server = This AzDrive knows no Azlin server.
azdrive-keys-err-no-session = no active recovery session on this computer
azdrive-keys-wrap-not-deleted = Could not delete the stored recovery key ({ $why }), so the code remains active. No changes were made; try again.
azdrive-keys-drive-not-open = the drive is not open on this computer
azdrive-keys-wrap-lost = The Azlin server did not remove the recovery key ({ $refused }), and the kit's copy in your storage, taken out before, could not be put back ({ $why }). The kit's code no longer opens the drive: create another kit.
azdrive-keys-left-title = Copies of recovery codes remain
azdrive-keys-left-first = The key is removed, but the drive's first recovery code still opens the drive: its copy in your storage stays. A key change replaces it.
azdrive-keys-left-copies = { $count ->
        [one] One copy of a recovery code in your storage belongs
       *[other] { $count } copies of recovery codes in your storage belong
    } to no key the Azlin server lists (kits made before copies were named by their key, or whose key was removed earlier). Each still opens the drive for whoever has its code and reaches your storage. A key change removes them.
azdrive-keys-left-unreadable = The key is removed. Whether copies of recovery codes remain in your storage could not be checked: { $why }
azdrive-keys-found-none = No drive has this code as a key that finds it. A kit made before AzDrive registered findable keys finds its drive only after a computer that has the drive lets it (Options > Drives > Register kit).
azdrive-keys-locked-down-title = Lockdown started
azdrive-keys-locked-down-until = The lockdown with the kit's code is pending until { $until }: the drive's other devices are told and may stop it. Then Options > Drives > Finish adds the drive here, and “Unlock with recovery code” opens it.
azdrive-keys-locked-down-what = The lockdown with the kit's code is pending: the drive's other devices are told and may stop it. Then Options > Drives > Finish adds the drive here, and “Unlock with recovery code” opens it.
azdrive-keys-finished = { $drive } is this computer's now. Open it with the kit's code: its menu > Unlock with recovery code.
azdrive-keys-not-finished = The recovery of { $drive } is not finished: { $why }
azdrive-keys-not-listed-why = The recovery keys were not listed: { $why }
azdrive-keys-findable-now = Its kit finds the drive now, on any computer.
azdrive-keys-second-works = The second recovery code works: keep its kit apart from the first.
azdrive-keys-not-findable-yet = A computer that never had “{ $name }” cannot find it from its kit yet ({ $why }): Options > Drives > Register kit.
azdrive-contacts-err-finds-no-drive = The code the shares give back finds no drive: its findable key is not registered (a drive set up before findable keys). Recover from the drive's menu on a computer that lists it.
azdrive-contacts-err-several-drives = The code the shares give back belongs to several drives: recover from the drive's menu instead.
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
azdrive-pay-note-anonymous = { $method } requires no personal details—no name, account, or email address.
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
azdrive-add-country-none = No country is called like that.
azdrive-add-country-pick-first = Choose the country you live in first.
azdrive-add-country-continue = Continue
azdrive-add-country-line = You live in { $country }.
azdrive-add-country-change = Change
azdrive-add-vat-id = VAT number, for a business
azdrive-add-vat-id-wrong = This is no VAT number of the EU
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
azdrive-pay-notice-try-another = The payment was not confirmed three times. Try another payment method.
azdrive-pay-notice-fields-incomplete = Fill in the payment details first.
azdrive-pay-notice-load-failed = Could not load the payment page for { $host }; trying another method.
azdrive-pay-notice-provider-unavailable = { $provider } is not reachable. Try another payment method.
azdrive-pay-notice-cancelled = Payment canceled; you were not charged.
azdrive-pay-notice-settles-in-days = We'll add the drive when your bank confirms. You can close AzDrive.
azdrive-pay-notice-stopped-waiting = Stopped waiting. If payment still goes through, the drive will be added automatically.
azdrive-pay-notice-declined = The payment did not go through: { $why }
azdrive-pay-notice-no-browser = This payment cannot be opened in the browser.
azdrive-pay-notice-surface-refused = The payment could not be moved to the browser: { $why }
azdrive-pay-notice-waiting-for-letter = Waiting for postal cash. AzDrive checks once per day with no separate notification; check back in a few days.
azdrive-pay-notice-checking-earlier = Your last order may still be paid: AzDrive asks about it first, so you never pay twice.
azdrive-pay-notice-earlier-paid = Your last order is paid: its drive arrives as soon as the payment is confirmed.
azdrive-pay-notice-earlier-open = Your last order could not be closed and may still be paid. Its drive comes if it is; try a new order again in a moment.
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
azdrive-pay-no-payment = No payment arrived within an hour. The checkout is kept: a payment made later still brings the drive, at the next start at the latest.
azdrive-pay-no-payment-last = No payment arrived within an hour (last: { $last }). The checkout is kept: a payment made later still brings the drive, at the next start at the latest.
azdrive-pay-checkout-ended = The checkout ended: { $why }.
azdrive-pay-taken-back = The checkout is kept: { $why }. It may come back, and then its drive arrives here by itself - you can order again meanwhile.
azdrive-pay-other-window = Another AzDrive window finished this checkout.
azdrive-pay-checkouts-unread = The unfinished checkouts could not be read from the keychain: { $why }
azdrive-pay-claims-no-server = Unfinished checkouts wait in the keychain, but no Azlin server is set to ask about them.
azdrive-add-connection-ok-empty = Connection OK: the source answered; it is empty.
azdrive-add-connection-ok = Connection OK: the source answered and lists its files.
azdrive-add-checkout-only = This Azlin server sells drives through a checkout only: it makes no test drives. Use Buy.
azdrive-add-days-not-drive = The Azlin server returned renewal days instead of a new drive.
azdrive-pay-err-no-surface = no payment interface returned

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
azdrive-form-not-an-address = “{ $field }” must be an address with its scheme, such as { $scheme }://...
azdrive-form-not-a-number = “{ $field }” must be a number.
azdrive-form-not-on-off = “{ $field }” must be on or off.
azdrive-form-not-one-of = “{ $field }” must be one of: { $words }.
azdrive-form-wrong-scheme = “{ $field }” must start with { $schemes }.
azdrive-form-address-has-login = “{ $field }” must not hold a user name or a password: type them in their own fields.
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
azdrive-session-not-saved = The new session of “{ $name }” could not be saved in the keychain: { $why }. AzDrive keeps it until it closes; after that the drive must be added again.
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

azdrive-pie-no-sync = Sync inactive here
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
azdrive-why-picking = Not while choosing a file for another app.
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
azdrive-pick-cloud-only = Choose a file of a cloud drive.
azdrive-pick-fetching = Fetching the file...
azdrive-pick-fetch-failed = The file could not be fetched.
azdrive-pick-drive-closed = The drive could not be opened.

## The git chip at the end of the address row and its quick switcher
azdrive-git-chip-detached = { $id } (detached)
azdrive-git-chip-unreadable = git ?
azdrive-git-tip-branch = This folder is in a git repository, on the branch { $branch }.
azdrive-git-tip-unborn = This folder is in a new git repository; its branch { $branch } has no commits yet.
azdrive-git-tip-detached = This folder is in a git repository at the commit { $id }, on no branch (a detached HEAD).
azdrive-git-tip-bare = Bare git repository on { $branch } with no working tree to check out.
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
azdrive-git-no-repository = This folder is not in a git repository, so there are no branches to switch to.
azdrive-git-switcher-title = Switch branch
azdrive-git-switcher-filter = Filter branches
azdrive-git-switcher-info = These are the branches of this repository: the one you are on first, then the ones with the newest commits. Type to filter them, choose one with the arrow keys and press Return to switch. AzDrive checks your uncommitted changes first and never switches over them.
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
azdrive-git-switch-carry = This folder has uncommitted changes ({ $changes }). None of their files is different on { $branch }, so git keeps them as they are when you switch.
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
azdrive-git-switch-gone = The branch { $branch } is gone. Close the list and open it again to see the branches as they are now.
azdrive-git-switch-bare = Bare repository has no working tree to switch branches.
azdrive-git-switch-failed = AzDrive could not check the switch: { $detail }
azdrive-git-show-changes = Show changes
azdrive-git-show-changes-tip = Runs git status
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
azdrive-cli-output = Output of the command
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
azdrive-cli-cd-no-home = There is no home folder to go to.
azdrive-cli-cd-missing = There is no folder { $folder }.
azdrive-cli-cd-outside = { $folder } is not in a drive on this computer that AzDrive shows. Add the folder as a drive to go there.
azdrive-cli-action-status = Shows the branch and the uncommitted changes (git status, short).
azdrive-cli-action-log = Shows the last 30 commits as a graph.
azdrive-cli-action-git = Runs git with what you type after it.
azdrive-cli-action-switch = Opens the quick switcher, filtered by what you type.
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
azdrive-share-unavailable = This device has no share sheet to hand the file to.
azdrive-share-not-shown = The file could not be shared: { $why }
azdrive-preview-cut-banner = Only the start of the file is shown
azdrive-preview-cut-detail = This file is { $size }: its preview shows the start of it. Open the file to read all of it.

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
azdrive-forge-open-failed = Could not open it: { $why }
azdrive-forge-no-local-file = This clone has no file { $path }.

# New folder from template, Package as website, /deploy (page_deploy.rs, page_templates.rs)
azdrive-menu-new-from-template = New folder from template
azdrive-menu-package-page = Package as website
azdrive-ribbon-package-page = Package as website
azdrive-group-pages = Websites
azdrive-bar-deploy = Deploy folder as website
azdrive-template-static = Static website
azdrive-template-static-folder = My website
azdrive-template-spa = Single-page app (Vite, React, Vue)
azdrive-template-spa-folder = My app
azdrive-template-astro = Astro website
azdrive-template-astro-folder = My Astro website
azdrive-template-svelte = SvelteKit website
azdrive-template-svelte-folder = My SvelteKit website
azdrive-template-next = Next.js export
azdrive-template-next-folder = My Next.js website
azdrive-template-remix = Remix export
azdrive-template-remix-folder = My Remix website
azdrive-template-gatsby = Gatsby website
azdrive-template-gatsby-folder = My Gatsby website
azdrive-template-angular = Angular app
azdrive-template-angular-folder = My Angular app
azdrive-template-docusaurus = Docusaurus website
azdrive-template-docusaurus-folder = My Docusaurus website
azdrive-template-eleventy = Eleventy website
azdrive-template-eleventy-folder = My Eleventy website
azdrive-template-hexo = Hexo website
azdrive-template-hexo-folder = My Hexo website
azdrive-template-hugo = Hugo website
azdrive-template-hugo-folder = My Hugo website
azdrive-template-jekyll = Jekyll website
azdrive-template-jekyll-folder = My Jekyll website
azdrive-template-mkdocs = MkDocs website
azdrive-template-mkdocs-folder = My MkDocs website
azdrive-template-pelican = Pelican website
azdrive-template-pelican-folder = My Pelican website
azdrive-template-sphinx = Sphinx website
azdrive-template-sphinx-folder = My Sphinx website
azdrive-template-vitepress = VitePress website
azdrive-template-vitepress-folder = My VitePress website
azdrive-template-zola = Zola website
azdrive-template-zola-folder = My Zola website
azdrive-template-az-app = Azul app in the browser
azdrive-template-az-app-folder = My Azul app
azdrive-why-page-local = A website is made from a folder on this computer.
azdrive-why-page-root = Open or select the folder of the website. A whole drive is not a website.
azdrive-page-template-made = The folder “{ $name }” is made. Open azproxy.json, write the host of your website there, then package the folder as a website.
azdrive-page-template-failed = The folder could not be created:
azdrive-page-packaging = Packaging “{ $name }” as a website ...
azdrive-page-made = { $files ->
        [one] “{ $name }” is a website of one file ({ $size }), version { $version }, for proxy { $proxy }.
       *[other] “{ $name }” is a website of { $files } files ({ $size }), version { $version }, for proxy { $proxy }.
    }
azdrive-page-sent = Sent to visitors: { $after } instead of { $before }.
azdrive-page-next-place = The website is the file { $file }, in the drive “{ $drive }”. Proxy { $proxy } follows “{ $object }” in that drive and takes the website from there. It answers on { $address }.
azdrive-page-next-link = The website is the file { $file }. Publish it at { $link }, where proxy { $proxy } follows it.
azdrive-page-next-upload = The website was made as { $file } and uploaded to “{ $object }” in the drive “{ $drive }”. Proxy { $proxy } follows it there and takes the website from there. It answers on { $address }.
azdrive-page-next-file = The website is the file { $file }. Type /deploy to put it where proxy { $proxy } follows. To put it on the proxy directly, type: azproxy deploy “{ $file }” --proxy { $proxy }
azdrive-page-no-proxy = No proxy is installed from this computer. Install one with: azproxy install --ssh USER@HOST --key FILE --name NAME
azdrive-page-unknown-proxy = There is no proxy called { $name } here. Installed: { $names }.
azdrive-page-many-proxies = Several proxies are installed ({ $names }). Type /deploy and the name of one.
azdrive-page-record-bad = The record of proxy { $name } cannot be read: { $why }
azdrive-page-not-connected = Proxy { $name } follows nothing yet. Connect it first with: azproxy connect PLACE-FILE --proxy { $name }
azdrive-page-drive-unrecorded = Proxy { $proxy } follows “{ $object }”, but its record does not say in which drive. Nothing was put anywhere. Connect it again with: azproxy connect PLACE-FILE --proxy { $proxy }
azdrive-page-drive-unknown = Proxy { $proxy } follows “{ $object }” in the drive “{ $drive }”. AzDrive has no such drive on this computer, so it stopped before it put a file on the proxy. Package the website, then put it on the proxy with: azproxy deploy FILE --proxy { $proxy }
azdrive-page-drive-encrypted = Proxy { $proxy } follows “{ $object }” in the drive “{ $drive }”. That drive is encrypted, and a proxy reads plain files only. Nothing was put there.
azdrive-page-inside = The website would be written inside the folder it packages ({ $file }). Choose another folder.
azdrive-page-no-home = The folder of azproxy on this computer is not known: no home folder is set.
azdrive-page-args-long = The text after /deploy is longer than { $max } characters.
azdrive-page-args-many = /deploy takes at most one word: the name of the proxy.
azdrive-page-no-keyring = This computer has no keychain for the owner key. Package the website with the azproxy command line, which keeps the key in a file.
azdrive-page-key-denied = The keychain did not give the owner key. Allow AzDrive to use it and try again.
azdrive-page-key-closed = The keychain was not asked yet. Try again.
azdrive-page-key-failed = The keychain failed: { $why }
azdrive-page-key-damaged = The owner key in the keychain cannot be read: { $why } It is left as it is.
azdrive-page-key-not-kept = The new owner key could not be kept in the keychain. No website was made.
azdrive-page-key-not-shown = The keychain of this computer holds the owner key and does not show it now. It may be locked. No new key and no website were made.
azdrive-page-old-key-file = An earlier azproxy keeps the owner key in the file { $file }. Run “azproxy package FOLDER FILE.sdt” once there: it moves the key into the keychain. Then try again.
azdrive-page-err-too-large = The folder is too large for a website. { $detail } The azproxy command line can raise a cap with --limit.
azdrive-page-err-secret = The folder holds a file that looks like a secret. Take it out of the folder, or write its path in the allow list of azproxy.json. { $detail }
azdrive-page-err-link = The folder holds a link, which a website cannot hold: { $detail }
azdrive-page-err-name = A name in the folder cannot be in a website: { $detail }
azdrive-page-err-toml = The folder is not ready to be packaged: { $detail } “New folder from template” makes a folder with an azproxy.json.
azdrive-page-err-io = The folder could not be read or the file could not be written: { $detail }
azdrive-page-err-upload = The website could not be put into the drive “{ $drive }” at “{ $object }”: { $detail }
azdrive-page-err-other = The website could not be created: { $detail }
azdrive-page-warning = Note: { $text }
azdrive-page-file-made = The folder has an azproxy.json now, made from its sdt.toml. Change the website there: sdt.toml is not read any more.
azdrive-page-warnings-more = { $count ->
        [one] And one more note. Package the folder with azproxy package to read it.
       *[other] And { $count } more notes. Package the folder with azproxy package to read them all.
    }
azdrive-page-builds-not-kept = The build is not in the list of builds of { $host } ({ $why }): azproxy deploy cannot name it by its number.

# Backup servers of a drive (its menu)
azdrive-side-backup-hosts = Backup servers…
azdrive-hosts-title = Backup servers of “{ $name }”
azdrive-hosts-name = Name of the server
azdrive-hosts-term = The key works for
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
azdrive-hosts-folder-there = This folder already has a folder with the name of the server.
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
azdrive-send-statements = Texts of the database statements: { $file }
azdrive-send-no-admin = No admin takes websites on your open drives. Open the drive you share with your admin and try again.
azdrive-send-admin = Admin
azdrive-send-admin-code = Code of the admin: { $code }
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
azdrive-send-err-other-key = Another computer packaged this website. Package the folder on this computer and send it again.
azdrive-send-err-package = The website cannot be sent: { $detail }
azdrive-send-err-statements = The database statements cannot be read: { $detail }
azdrive-send-err-answered = The request is answered already.
azdrive-send-err-drive = The drive did not answer: { $detail }
azdrive-send-err-drive-closed = The drive is not open. Open it and try again.
azdrive-send-err-other = The website was not sent: { $detail }
azdrive-sent-title = Sent websites
azdrive-sent-none = No website was sent yet.
azdrive-sent-code = Your code: { $code }
azdrive-sent-head = { $host }, version { $version }
azdrive-sent-waiting = Waits for { $name }, until { $date }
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
azdrive-weblink-password-short = A password has at least { $count } characters.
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
azdrive-weblink-changed = Changed since: the link opens the old file.
azdrive-weblink-gone = Moved or deleted: the link opens the old files.
azdrive-weblink-closing = Not quite stopped: whoever opened it before can still download. Press Stop again.
azdrive-weblink-stop = Stop
azdrive-weblink-stop-all = Stop all
azdrive-weblink-stop-sure = Stop now?
azdrive-weblink-stop-named = End link to { $name }
azdrive-weblink-err-page = The page for links does not answer: { $page }
azdrive-weblink-err-policy = The page { $page } may not read from this storage.
azdrive-weblink-err-read = This storage does not let a browser open links yet.
azdrive-weblink-err-long = This server does not support links longer than 7 days yet.
azdrive-weblink-err-files = A link opens at most { $count } files.
azdrive-weblink-err-many = This drive has all the links and server keys it can have. Stop one first.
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
azdrive-operators-ask-remove-drives = Remove { $name }? These drives stop until you add the provider again: { $drives }
azdrive-operators-no-link = A link starts with { $start }
azdrive-operators-not-added = This drive is from a storage provider that is not on this computer ({ $fingerprint }). Add the provider.
azdrive-operators-goes-to = Goes to storage provider { $operator }.
azdrive-operators-mismatch = The drive list names another storage provider than the key of this drive. Nothing was sent.
azdrive-operators-card-missing = The provider file of { $name } ({ $fingerprint }) is missing or was changed. Add the provider again.
azdrive-operators-failed = That did not work: { $why }
azdrive-operators-list-unread = Done, but the list of providers cannot be read: { $why }

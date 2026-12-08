# AzWorkspace's words in English (src/l10n.rs). Every key the source names is here and in de.ftl.

## The window
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin Workspace Setup
azworkspace-about-title = About Azlin Workspace
azworkspace-about-summary = Installs the Azlin apps and keeps them up to date: stable or beta, releases that reach every computer in stages, one previous version kept for Revert. Part of the Azlin apps, built with azul.
azworkspace-version = Version
azworkspace-yes = Yes
azworkspace-no = No
azworkspace-exit-title = Exit Setup?
azworkspace-exit-text = Setup is not complete. If you exit now, the Azlin apps will not be installed.

    You can run Setup again at another time.
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = About Azlin Workspace
azworkspace-shortcut-check = Check for updates
azworkspace-shortcut-escape = Close the box that is open, or ask to exit Setup

## The wizard's steps
azworkspace-step-welcome = Welcome
azworkspace-step-package-manager = Package manager
azworkspace-step-destination = Destination
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Ready to install
azworkspace-step-installing = Installing
azworkspace-step-finish = Done
azworkspace-subtitle-package-manager = The Azlin apps can also come through your package manager.
azworkspace-subtitle-destination = Where should the Azlin apps be installed?
azworkspace-subtitle-components = Which apps should be installed?
azworkspace-subtitle-channel = How should the apps stay up to date?
azworkspace-subtitle-ready = Setup is ready to install the Azlin apps.
azworkspace-subtitle-installing = Please wait while Setup fetches and installs the apps.
azworkspace-button-back = < Back
azworkspace-button-next = Next >
azworkspace-button-install = Install
azworkspace-button-finish = Finish
azworkspace-button-cancel = Cancel

## The wizard's pages
azworkspace-welcome-title = Welcome to Azlin Workspace
azworkspace-welcome-text = This installs the Azlin apps for you: the ones you pick, into a folder of your own, without administrator rights.
azworkspace-welcome-signed = Every app is fetched from its update source and checked against its signature before it is installed.
azworkspace-welcome-unsigned = This is a test build of Setup: apps are checked against their checksum only, not against a signature.
azworkspace-welcome-unavailable = This build of Setup carries no update signing key, so it cannot fetch or install apps: updates are not available in this build.
azworkspace-welcome-next = Click Next to continue, or Cancel to exit Setup.
azworkspace-pm-found = { $manager } is installed on this computer. It can install the Azlin apps instead, and then keeps them up to date with everything else it installs.
azworkspace-pm-root = { $manager } is installed on this computer, and installing with it asks for administrator rights. Setup does not run that for you: the apps are installed Azlin's own way, into your home folder. If you want them through { $manager } anyway, the command is below.
azworkspace-pm-how = To install the apps you pick on the next pages through { $manager }, run this in a terminal:
azworkspace-copy = Copy
azworkspace-copied = The command is on the clipboard.
azworkspace-pm-choose-manager = Install with { $manager } (recommended)
azworkspace-pm-choose-azlin = Install Azlin's own way: into your home folder, updated from an update source
azworkspace-pm-runs = Azlin Workspace runs this through { $manager } for the apps you pick next and shows what it says. { $manager } may ask for your password.
azworkspace-ready-manager-intro = { $manager } installs these apps and keeps them up to date with everything else it installs.
azworkspace-ready-command = Command
azworkspace-ready-no-apps = Pick at least one app.
azworkspace-installing-through = Installing through { $manager }...
azworkspace-destination-intro = Setup will install the apps into the following folder. To use another folder, type it or click Browse. The folder must be one you can write to: Setup does not ask for administrator rights.
azworkspace-components-intro = Select the apps you want to install; clear the ones you do not. The runtime is shared by every app.
azworkspace-component-runtime = Azlin runtime
azworkspace-group-office = Office
azworkspace-group-communication = Mail, calendar and contacts
azworkspace-group-media = Pictures, music and video
azworkspace-group-tools = Tools
azworkspace-channel-stable = Stable
azworkspace-channel-stable-help = Tested releases. A new release reaches this computer a few days after it is published, when it has proven itself on others.
azworkspace-channel-beta = Beta
azworkspace-channel-beta-help = Every release the moment it is published, before everyone else. For testing.
azworkspace-autoupdate = Keep the apps up to date automatically
azworkspace-autoupdate-help = Updates are fetched and checked in the background; an app asks before it installs one.
azworkspace-ready-intro = Setup is ready to install the Azlin apps. Review the choices below; go back to change one.
azworkspace-ready-folder = Destination folder
azworkspace-ready-apps = Apps
azworkspace-ready-channel = Channel
azworkspace-installing-status = Installing the Azlin apps...
azworkspace-installing-app = Installing { $app }...
azworkspace-installing-wait = Installing the apps...
azworkspace-installed-status = { $count ->
    [one] One app installed
   *[other] { $count } apps installed
}{ $failed ->
    [0] .
   *[other] , { $failed } could not be installed. The log says why.
}
azworkspace-log-installed = Installed { $app } { $version }
azworkspace-log-failed = { $app } was not installed: { $reason }
azworkspace-finish-title = The Azlin apps are installed
azworkspace-finish-text = Setup has finished installing the Azlin apps on your computer.

    You find them with your other programs. Azlin Workspace keeps them up to date.
azworkspace-finish-show-apps = Show the installed apps

## The apps
azworkspace-app-runtime = The library every Azlin app runs on.
azworkspace-app-azwriter = Documents on A4 pages, kept as Markdown files.
azworkspace-app-azsheets = Spreadsheets with formulas and charts.
azworkspace-app-azshow = Presentations and the presenter view.
azworkspace-app-aznotes = Notes in notebooks, with tags.
azworkspace-app-azpdf = Read and search PDF files.
azworkspace-app-azreader = Read e-books.
azworkspace-app-azreview = Review code with a pen.
azworkspace-app-azmail = Mail from your accounts, kept as files.
azworkspace-app-azcalendar = Your calendars and meetings.
azworkspace-app-azcontacts = Your address book.
azworkspace-app-aztasks = To-dos and reminders.
azworkspace-app-azmeet = Video meetings.
azworkspace-app-aznews = News from the feeds you follow.
azworkspace-app-azphoto = Edit photos.
azworkspace-app-azpaint = Paint and draw.
azworkspace-app-azmusic = Your music library.
azworkspace-app-azplayer = Watch videos.
azworkspace-app-azvideocut = Cut videos.
azworkspace-app-azdrive = Your files, here and in the cloud.
azworkspace-app-azpasswordmanager = Your passwords, encrypted.
azworkspace-app-azmaps = Maps and routes.
azworkspace-app-azclock = Alarms, timers and the world clock.
azworkspace-app-azcalculator = Calculations, dates and units.
azworkspace-app-azcode = Edit code.
azworkspace-app-azterm = A terminal.
azworkspace-app-azmonitor = What your computer is doing.
azworkspace-app-azdashboard = Orders and figures in tables and charts.
azworkspace-app-azerp = Assets and records of a business.

## The installed apps
azworkspace-check = Check for updates
azworkspace-update-all = { $count ->
    [0] Update all
   *[other] Update all ({ $count })
}
azworkspace-busy = Wait until the current work is done.
azworkspace-nothing-to-update = There is nothing to update.
azworkspace-cohort = This computer is in rollout group { $cohort } of 100.
azworkspace-no-apps = No Azlin app is installed yet. Run Setup with --screen wizard to install some.
azworkspace-column-app = App
azworkspace-column-installed = Installed
azworkspace-column-available = Available
azworkspace-column-channel = Channel
azworkspace-column-size = Size
azworkspace-column-updated = Last updated
azworkspace-column-actions = Actions
azworkspace-status-checking = Checking...
azworkspace-status-working = Working...
azworkspace-status-up-to-date = Up to date
azworkspace-status-available = available
azworkspace-status-staged = ready to install
azworkspace-status-skipped = skipped
azworkspace-status-failed = Check failed
azworkspace-update = Update
azworkspace-revert-to = Revert to { $version }
azworkspace-uninstall = Uninstall
azworkspace-uninstall-title = Uninstall { $app }?
azworkspace-uninstall-text = The app and its previous version are removed from this computer. Your documents and settings stay where they are.
azworkspace-owner-elsewhere = Not installed by Azlin Workspace
azworkspace-owner-readonly = Installed for every user of this computer
azworkspace-update-through = Update through { $manager }
azworkspace-copied-command = Copied: { $command }
azworkspace-updated = { $app } is now { $version }.
azworkspace-update-failed = { $app } was not updated: { $reason }
azworkspace-reverted = { $app } is back to { $version }. Version { $skipped } is skipped from now on; a newer one is offered again.
azworkspace-uninstalled = { $app } was uninstalled.
azworkspace-all-up-to-date = Every app is up to date.
azworkspace-updates-found = { $count ->
    [one] One update is available.
   *[other] { $count } updates are available.
}
azworkspace-check-failed = A check failed: { $reason }

## The update settings
azworkspace-settings = Update settings
azworkspace-back-to-apps = Back to the apps
azworkspace-settings-every-app = Every app
azworkspace-settings-each-app = Each app
azworkspace-settings-channel = Channel
azworkspace-settings-this-computer = This computer
azworkspace-settings-folder = Install folder
azworkspace-settings-source = Update source
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-help = The apps and their updates come from this address: {"{app}"} stands for the app (azwriter), {"{channel}"} for its channel (stable or beta). Press Enter to keep a new one. Apps a package manager installed are updated by it; this address is for the apps Azlin Workspace installs itself.
azworkspace-source-none = No update source is set, so nothing can be installed or updated yet. Type the address of the apps' update manifests here: whoever gives you the Azlin apps tells you where they are published.
azworkspace-source-not-web = An update source is a web address that starts with https:// (or http://).
azworkspace-source-unset = none
azworkspace-source-unset-reason = Set an update source in the settings first.
azworkspace-ready-no-source = Set an update source on the Updates page first: the apps are fetched from it.
azworkspace-ready-no-key = Updates are not available in this build: it carries no update signing key, so no app can be fetched.
azworkspace-settings-signatures = Signature check
azworkspace-settings-signed = Every release must be signed by Azlin's update key.
azworkspace-settings-digest-only = Test build: releases are not signed, only the checksum of a download is checked.
azworkspace-settings-unavailable = Updates are not available in this build: it carries no update signing key, so no app can be installed or updated.
azworkspace-settings-group = Rollout group
azworkspace-settings-window = Background updates
azworkspace-settings-any-time = At any time
azworkspace-settings-config = These settings are kept in { $path }.
azworkspace-settings-saved = Saved. The apps follow it from their next check.

## The wizard pages' own words
azworkspace-destination-field = Destination folder
azworkspace-browse = Browse...
azworkspace-destination-dialog = Choose the folder for the Azlin apps
azworkspace-space-required = Space required:
azworkspace-space-available = Space available:
azworkspace-destination-empty = Choose a folder to install into.
azworkspace-destination-short = There is not enough free space on the drive.
azworkspace-show-details = Show details
azworkspace-hide-details = Hide details

## The first page's storage question
azworkspace-storage-title = Where is your storage?
azworkspace-storage-intro = Your mail and files are kept on a storage server. Azlin storage at storage.azlin.io is the default. You can leave both fields empty and answer this later.
azworkspace-storage-server = Storage server
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team drive ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-help = Press Enter to keep an answer. It is saved on this computer only.
azworkspace-storage-server-invalid = The storage server is a web address, such as storage.example.com.
azworkspace-storage-drive-invalid = A team drive ID has letters, digits, hyphens and underscores, at most 64.

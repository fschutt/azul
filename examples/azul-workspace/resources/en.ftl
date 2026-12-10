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
azworkspace-storage-intro = Your mail and files are kept on a storage server. Azlin storage at storage.azlin.io is the default. An answer is saved on this computer only. You can leave both fields empty and answer this later.
azworkspace-storage-server = Storage server
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team drive ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-server-invalid = The storage server is a web address, such as storage.example.com.
azworkspace-storage-drive-invalid = A team drive ID has letters, digits, hyphens and underscores, at most 64.

## Problems of the administration core (examples/azul-workspace-core): looking up names
azworkspace-dns-name-invalid = "{ $name }" is not a valid name. A name has letters, digits and hyphens, in parts separated by dots.
azworkspace-dns-unreachable = No answer from the name server { $server }.
azworkspace-dns-server-error = The name server answered with the error code { $code }.
azworkspace-dns-truncated = The answer for { $name } was too big to read.
azworkspace-dns-answer-malformed = The name server's answer could not be read.

## Problems of the administration core: the link to your name provider
azworkspace-dc-no-zone = { $name } is a top-level name. Give the name of your domain, such as example.org.
azworkspace-dc-endpoint-invalid = The provider gave an address that cannot be used.
azworkspace-dc-url-not-https = The provider's page is not an https address. It was not opened.
azworkspace-dc-settings-unreadable = The provider's answer could not be read.
azworkspace-dc-settings-status = The provider answered with status { $status }.
azworkspace-dc-settings-unreachable = { $host } did not answer.
azworkspace-dc-probe-status = The provider answered the question about our lines with status { $status }.
azworkspace-dc-no-sync = This provider cannot add the lines for you.
azworkspace-dc-no-signer = The signature for the link is not available. Add the lines by hand instead.
azworkspace-secret-missing = The administrator's secret could not be read from the server.
azworkspace-dc-signature-algorithm = The signature for the link uses a method no provider checks ({ $algorithm }). Add the lines by hand instead.
azworkspace-conflict-dmarc = { $name } has a DMARC record already: { $found }. If ours is added, two are there, and a receiver then reads neither. Remove the old one first.
azworkspace-conflict-tls-report = { $name } has a TLS report record already: { $found }. If ours is added, two are there. Remove the old one first.
azworkspace-conflict-mail-exchanger = { $name } sends mail to { $found } already. Ours would come in addition.
azworkspace-conflict-address = { $name } points to { $found } already. Ours would come in addition.
azworkspace-conflict-dkim = { $name } holds another key already: { $found }. Ours is { $wanted }.
azworkspace-conflict-spf = { $name } has an SPF record already: { $found }. The provider adds ours to it.
azworkspace-conflict-alias = { $name } points to { $found } already. Mail programs would look for their settings there, and ours would replace it.
azworkspace-conflict-service = { $name } has a service record already: { $found }. Ours is { $wanted }.
azworkspace-dc-variables-missing = Something is missing for the lines: { $what }.
azworkspace-dc-why-no-provider = We could not tell who looks after the names of this domain.
azworkspace-dc-why-unreadable = The provider did not tell us how to add lines for you.
azworkspace-dc-why-no-sync = This provider does not add lines on a click.
azworkspace-dc-why-no-template = This provider does not know our lines yet.
azworkspace-dc-why-unchecked = We could not check whether this provider knows our lines.
azworkspace-dc-why-no-signer = The signature for the link is not available yet.

## Problems of the administration core: keys and the connection to a server
azworkspace-ssh-key-invalid = This is not a private key that can be used.
azworkspace-ssh-key-is-public = This is the public half of a key. Choose the private one.
azworkspace-ssh-key-passphrase = This key is protected by a passphrase. Use a key without one, or let the app make a key.
azworkspace-ssh-key-putty = This is a PuTTY key. Save it as an OpenSSH key first.
azworkspace-ssh-key-too-big = The key is longer than { $max } bytes. A key is much shorter.
azworkspace-ssh-key-unreadable = The key file { $path } could not be read.
azworkspace-ssh-key-write-failed = The key could not be saved in { $folder }.
azworkspace-ssh-random-failed = This computer gave no random numbers for a key.
azworkspace-ssh-host-invalid = This is not an address of a server.
azworkspace-ssh-user-invalid = This is not a user name on a server.
azworkspace-ssh-port-invalid = The port must be a number from 1 to 65535.
azworkspace-ssh-no-client = This computer has no ssh program. Install the OpenSSH client.
azworkspace-ssh-auth-failed = { $host } did not accept the key for { $user }. Is the public key on the server?
azworkspace-ssh-host-key-changed = The key of { $host } is not the one you confirmed. Do not go on until you know why.
azworkspace-ssh-refused = { $host } refused the connection. Is the ssh service running?
azworkspace-ssh-unreachable = { $host } did not answer.
azworkspace-ssh-no-such-host = { $host } does not exist. Check the address.
azworkspace-ssh-key-unusable = The key file cannot be used by ssh.
azworkspace-ssh-timeout = { $host } took too long to answer. The command was stopped.
azworkspace-ssh-failed = The connection to { $host } failed.

## Checks and steps of the administration core: looking at a server
azworkspace-check-system = { $os } on a { $cpu } computer.
azworkspace-check-not-linux = This server runs { $system }. The mail server needs Linux.
azworkspace-check-no-privilege = This user cannot act as administrator. Use root, or a user that may run sudo without a password.
azworkspace-check-no-systemd = This server does not use systemd. The mail server needs it to start by itself.
azworkspace-check-disk-small = Only { $free } MB of space is free. The mail server needs at least 2 GB.
azworkspace-check-disk = { $free } GB of space is free.
azworkspace-check-memory-small = This server has { $ram } MB of memory. Mail works, but 1 GB or more is better.
azworkspace-check-tools-missing = These programs are missing, and the app cannot install them: { $tools }.
azworkspace-check-port-taken = Port { $port } is used by { $program }. The mail server needs it.
azworkspace-check-installed = The mail server is installed: { $version }.
azworkspace-install-cpu = This server has a { $cpu } processor. The mail server runs on x86_64 and aarch64.
azworkspace-install-script-unsafe = A text of the setup cannot be sent safely.
azworkspace-install-version = { $version } is not a version number such as v1.2.4.

## Checks of the administration core: a server that runs
azworkspace-check-service-running = The mail server is running ({ $version }).
azworkspace-check-service-stopped = The mail server is not running ({ $state }).
azworkspace-check-ready = The mail server answers.
azworkspace-check-not-ready = The mail server is running but does not answer yet (code { $code }).
azworkspace-check-port-open = Port { $port } ({ $name }) is open.
azworkspace-check-port-closed = Port { $port } ({ $name }) is closed.
azworkspace-check-certificate-ok = The certificate is valid.
azworkspace-check-certificate-temporary = The certificate is a temporary one. Mail programs will warn until you get a real one.
azworkspace-check-certificate-expiring = The certificate ends in less than two weeks.
azworkspace-check-certificate-none = The server shows no certificate yet.
azworkspace-check-disk-full = The disk is { $used } percent full. Free some space now.
azworkspace-check-disk-filling = The disk is { $used } percent full.
azworkspace-check-disk-fine = The disk is { $used } percent full.

## The seven steps of the install
azworkspace-install-step-connect = Sign in to the server
azworkspace-install-step-host-check = Look at the server
azworkspace-install-step-download = Fetch the mail server and check it
azworkspace-install-step-service = Set it up as a service
azworkspace-install-step-configure = Set up your domain and the mail ports
azworkspace-install-step-firewall = Open the mail ports
azworkspace-install-step-verify = Check that it works

## The saved workspace
azworkspace-limit-name = The name was cut to { $max } characters.
azworkspace-limit-servers = A workspace holds at most { $max } servers.
azworkspace-limit-domains = A workspace holds at most { $max } domains.
azworkspace-limit-people = A workspace holds at most { $max } people.
azworkspace-model-server-exists = { $host } is already in the list.
azworkspace-model-domain-exists = { $name } is already in the list.
azworkspace-model-person-exists = { $address } is already there.
azworkspace-model-last-owner = A workspace needs at least one owner.
azworkspace-model-local-part = The part before the @ has letters, digits and . _ - + only, at most { $max } characters.
azworkspace-model-unknown = { $what } is not in this workspace.
azworkspace-model-newer = The file { $path } was saved by a newer version of this app. It was not opened.
azworkspace-model-unreadable = The saved workspace could not be read. Nothing was deleted. The file is { $path }.
azworkspace-model-too-big = The saved workspace in { $path } is too big.
azworkspace-model-save-failed = The workspace could not be saved in { $path }.

## People and groups
azworkspace-groups-kind-team = Team
azworkspace-groups-kind-department = Department
azworkspace-groups-kind-project = Project
azworkspace-groups-kind-everyone = Everyone
azworkspace-groups-role-member = Member
azworkspace-groups-role-admin = Admin
azworkspace-groups-role-owner = Owner
azworkspace-groups-state-active = Active
azworkspace-groups-state-archived = Archived
azworkspace-groups-act-create = Make a group inside
azworkspace-groups-act-rename = Rename a group
azworkspace-groups-act-move = Move a group
azworkspace-groups-act-archive = Archive or restore a group
azworkspace-groups-act-delete = Delete an empty group
azworkspace-groups-act-add = Add a person
azworkspace-groups-act-remove = Remove a person
azworkspace-groups-act-role = Name admins and owners
azworkspace-groups-act-policy = Make the rules stricter
azworkspace-groups-rule-devices = Devices per person
azworkspace-groups-rule-signin = Length of a sign-in
azworkspace-groups-rule-approval = Who approves a new device
azworkspace-groups-rule-sso = Sign in through the company
azworkspace-groups-rule-passkey = Recovery with a passkey
azworkspace-groups-rule-audit = What the audit records
azworkspace-groups-rule-browser = Devices in the browser
azworkspace-groups-rule-sharing = Sharing outside the workspace
azworkspace-groups-value-on = On
azworkspace-groups-value-off = Off
azworkspace-groups-value-devices = { $count ->
    [one] One device
   *[other] { $count } devices
}
azworkspace-groups-value-hours = { $count ->
    [one] One hour
   *[other] { $count } hours
}
azworkspace-groups-value-approval-quorum = The person's own device, or two admins
azworkspace-groups-value-approval-self = Only the person's own device
azworkspace-groups-value-audit-none = Only the signed log of admin changes
azworkspace-groups-value-audit-admin = Admin actions
azworkspace-groups-value-audit-summary = A summary of accesses
azworkspace-groups-value-audit-full = Every access
azworkspace-groups-value-sharing-allowed = Allowed
azworkspace-groups-value-sharing-inside = Inside the workspace only
azworkspace-groups-not-allowed = Your role does not allow this here.
azworkspace-groups-everyone-fixed = The group Everyone cannot be changed.
azworkspace-groups-everyone-implied = Everyone holds every person who is not a guest. Nobody is added to it.
azworkspace-groups-archived = The group is archived. Restore it first.
azworkspace-groups-parent-kind = A group of this kind does not go in there.
azworkspace-groups-limit-groups = A workspace holds at most { $max } groups.
azworkspace-groups-limit-depth = Groups go at most { $max } levels deep.
azworkspace-groups-limit-members = A group holds at most { $max } people.
azworkspace-groups-limit-person = A person is in at most { $max } groups.
azworkspace-groups-limit-total = A workspace holds at most { $max } memberships.
azworkspace-groups-limit-admins = A group has at most { $max } admins and owners.
azworkspace-groups-name-empty = Give the group a name.
azworkspace-groups-name-taken = Another group here is called { $name }.
azworkspace-groups-cycle = A group cannot go into itself or into a group inside it.
azworkspace-groups-move-loosens = This move would loosen the rules of a group inside. An admin of the workspace has to do it.
azworkspace-groups-move-loosened = Moved. { $count } rules are looser now.
azworkspace-groups-not-empty = The group still has people or groups in it.
azworkspace-groups-project-only = Only a project has an end day.
azworkspace-groups-date-past = The day has to be in the future.
azworkspace-groups-date-far = The day is too far away. The limit is { $days } days.
azworkspace-groups-guest-only-projects = A guest can only be in a project.
azworkspace-groups-other-part = This person belongs to another part of the company. Ask an admin of the workspace.
azworkspace-groups-not-member = This person is not in the group.
azworkspace-groups-policy-loosens = A group can make a rule stricter, never looser.
azworkspace-groups-policy-held = The rules of { $name } are looser than this group allows. The stricter ones hold.
azworkspace-groups-policy-range = The value for { $rule } is from { $min } to { $max }.
azworkspace-groups-offboard-stop = Stop the sign-ins of the person.
azworkspace-groups-offboard-leave = { $count ->
    [one] Take the person out of one group.
   *[other] Take the person out of { $count } groups.
}
azworkspace-groups-offboard-handover = { $count ->
    [one] Give one group they alone own to another owner.
   *[other] Give { $count } groups they alone own to other owners.
}
azworkspace-groups-offboard-rekey = { $count ->
    [one] Change the key of one group.
   *[other] Change the keys of { $count } groups.
}
azworkspace-groups-offboard-keep = The files and mail of the person stay where they are.
azworkspace-groups-heal-everyone = The group Everyone was there twice. One is left.
azworkspace-groups-heal-duplicate = Two groups had the same id. One of them was dropped.
azworkspace-groups-heal-cap = { $count } groups over the limit of { $max } were dropped.
azworkspace-groups-heal-parent = { $count } groups had no valid parent. They are on the top level now.
azworkspace-groups-heal-members = { $count } memberships of people or groups that are gone were dropped.
azworkspace-groups-heal-cap-members = { $count } memberships over the limit of { $max } were dropped.

## Problems of the install and of the mailboxes
azworkspace-install-blocked = The install cannot start. Look at the line "{ $why }" first.
azworkspace-install-failed = The step "{ $step }" stopped with code { $code }. { $detail }
azworkspace-install-checksum = The file { $file } does not match its checksum. It was not used.
azworkspace-install-tools-missing = These programs are missing on the server, and could not be installed: { $tools }.
azworkspace-install-recovery = The mail server did not start for its setup. Look at the server's log.
azworkspace-install-archive = The downloaded file did not hold the mail server.
azworkspace-install-not-running = The mail server is not running after the install ({ $state }).
azworkspace-install-no-keys = The server has not made its signing keys yet. Try again in a minute.
azworkspace-mail-no-domain = The server does not know the domain { $domain }.
azworkspace-mail-failed = The address { $address } could not be made. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) answers from this computer.
azworkspace-check-unreachable = Port { $port } ({ $name }) does not answer from this computer. A network can block it. This does not mean the server is down.

## The header of every record, the rule for a weaker key exchange
azworkspace-record-magic = This record is of a kind this app does not know: { $magic }.
azworkspace-record-kind = This is a record of kind { $found }, and kind { $wanted } was expected.
azworkspace-record-unknown-suite = This record is protected by method number { $suite }, which this app does not know. It was not opened.
azworkspace-record-too-new = This record was written by a newer version of the app (version { $version }, this one reads up to { $newest }). It was not opened.
azworkspace-record-key-id = The key number in this record is not valid.
azworkspace-record-short = This record is too short to be read.
azworkspace-record-flags = This record has a mark ({ $flags }) that this app does not know. It was not opened.
azworkspace-rule-reason = Say why a weaker exchange is allowed for this server.
azworkspace-rule-name = { $name } is not the name of a key exchange.
azworkspace-ssh-weaker-kex-used = { $host } was reached with the weaker key exchange { $kex }, allowed by { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } offers no key exchange that resists quantum computers. It offers: { $offer }. The connection was refused. You can allow a weaker one for this server on purpose.
azworkspace-ssh-local-no-pq-kex = The ssh program on this computer knows no key exchange that resists quantum computers. Update it, or allow a weaker exchange on purpose.
azworkspace-check-kex-strong = The connection to the server uses { $kex }, which resists quantum computers.
azworkspace-check-kex-weak = The connection to the server uses { $kex }, which does not resist quantum computers. A rule you made allows it.

# Check mode of the install steps: what a look at the server found
azworkspace-check-no-answer = The server did not say whether the step "{ $step }" is done.
azworkspace-install-step-has-no-script = The step "{ $step }" has no script of this kind on the server.
azworkspace-drift-file = The file { $what } is different from what Azlin would write.
azworkspace-drift-dir = The folder { $what } has other rights or another owner than Azlin sets.
azworkspace-drift-binary = The program { $what } is not the one Azlin installed.
azworkspace-drift-unit = The service file { $what } is different from what Azlin would write.
azworkspace-drift-version = Another version is installed: { $what }.
azworkspace-drift-checksum = The file { $what } was changed after it was installed.
azworkspace-drift-listener = The mail server has no listener "{ $what }" any more.
azworkspace-drift-domain = The domain { $what } is not on the mail server any more.
azworkspace-drift-dkim = The mail server has no DKIM keys.
azworkspace-drift-drive = The link to the drive is different: { $what }.
azworkspace-drift-rules = The sync rules are different: { $what }.
azworkspace-drift-credentials = The drive's credentials need attention: { $what }.
azworkspace-drift-other = The server differs from what Azlin wants: { $code }.
azworkspace-missing-file = The file { $what } is not there.
azworkspace-missing-dir = The folder { $what } is not there.
azworkspace-missing-user = The user { $what } does not exist.
azworkspace-missing-port = Port { $what } is not open in the firewall.
azworkspace-missing-binary = The program { $what } is not installed.
azworkspace-missing-unit = The service { $what } is not installed.
azworkspace-missing-running = The service { $what } is not running.
azworkspace-missing-other = Something is missing: { $code }.
azworkspace-drift-action-apply = Apply this step
azworkspace-drift-action-put-back = Put it back
azworkspace-drift-action-keep = Keep it
azworkspace-drift-action-check-again = Check again
# The four steps after the mail server; each says in its last sentence how it is undone
azworkspace-install-step-deliver = Install the programs that move your mail to the drive. They are installed and not started. To undo: stop and remove both services and both programs. Mail that waits in their folder stays.
azworkspace-install-step-names = Put the records of your domain in the zone. To undo: remove the records Azlin wrote. The app lists them with their values.
azworkspace-install-step-drive = Link the server to your drive and start the two services. To undo: stop the services and remove the link. Mail that is already in the drive stays there.
azworkspace-install-step-sync-rule = Write the rules for the mail sync: what is deleted after it is in the drive, and when. To undo: write the old rules back.
azworkspace-deliver-binaries = The list of programs has no file of azlin-deliver and azdrive for the CPU { $target }.
azworkspace-deliver-binary-bad = The program { $name } cannot be installed: the field { $field } is not valid.
azworkspace-drive-link-bad = The link to the drive cannot be written: the field { $field } is not valid.
azworkspace-rules-bad = The sync rules cannot be written: the field { $field } is not valid.
azworkspace-rules-delete-without-rule = Old mail cannot be copied and then deleted when the mailbox does not delete after the sync.
# Cloudflare
azworkspace-cf-url-refused = The address of the Cloudflare service is not allowed. Only https is.
azworkspace-cf-unreachable = Cloudflare cannot be reached.
azworkspace-cf-token-denied = Cloudflare did not accept the token (code { $code }). It needs the rights "Zone: Read" and "DNS: Edit" for this domain.
azworkspace-cf-token-inactive = The token is not active. Cloudflare says: { $status }.
azworkspace-cf-error = Cloudflare answered with an error ({ $code }): { $message }
azworkspace-cf-rate-limited = Cloudflare asks to wait { $seconds } seconds before the next call.
azworkspace-cf-answer-unreadable = The answer of Cloudflare could not be read (status { $status }).
azworkspace-cf-too-many = The zone has more than { $max } records. The app does not read so many.
azworkspace-cf-no-zone = The domain { $domain } is not in the Cloudflare account of this token.
azworkspace-cf-zone-pending = The domain { $domain } is not active at Cloudflare yet ({ $status }). Change its name servers first.


## The window of the workspace: sections and views
azworkspace-section-overview = Overview
azworkspace-section-servers = Servers
azworkspace-section-domains = Domains
azworkspace-section-mail = Mail
azworkspace-section-updates = Updates
azworkspace-section-settings = Settings
azworkspace-sections = Sections
azworkspace-view-overview = Overview
azworkspace-view-servers = Servers
azworkspace-view-keys = Keys
azworkspace-view-activity = Activity
azworkspace-view-domains = Domains
azworkspace-view-names = Names
azworkspace-view-mailboxes = Mailboxes
azworkspace-view-setup = Set up
azworkspace-view-health = Health
azworkspace-view-apps = Apps
azworkspace-view-channel = Channel
azworkspace-view-storage = Storage
azworkspace-view-services = Services
azworkspace-view-language = Language
azworkspace-sheet = Sheet
azworkspace-sheet-grip = Drag to change the size of the sheet
azworkspace-dismiss = Dismiss
azworkspace-close = Close
azworkspace-cancel = Cancel
azworkspace-look = Look
azworkspace-check-now = Check now
azworkspace-level-ok = Fine
azworkspace-level-warn = Needs a look
azworkspace-level-fail = Needs a change
azworkspace-busy-who = Finding out who looks after your names
azworkspace-busy-names = Reading your names from the internet
azworkspace-busy-link = Making the link to your provider
azworkspace-busy-save = Saving a file
azworkspace-busy-key = Making the key ready
azworkspace-busy-server = Looking at the server
azworkspace-busy-pin = Remembering the server's code
azworkspace-ago-now = just now
azworkspace-ago-seconds = { $count ->
    [one] a second ago
   *[other] { $count } seconds ago
}
azworkspace-ago-minutes = { $count ->
    [one] a minute ago
   *[other] { $count } minutes ago
}
azworkspace-ago-hours = { $count ->
    [one] an hour ago
   *[other] { $count } hours ago
}

## The status line and the Overview
azworkspace-status-label = To look at
azworkspace-status-fine = Everything is fine
azworkspace-status-look = { $count ->
    [one] One thing needs a look
   *[other] { $count } things need a look
}
azworkspace-overview-fine = Everything is fine.
azworkspace-overview-look = { $count ->
    [one] One thing needs a look.
   *[other] { $count } things need a look.
}
azworkspace-overview-checked = The servers were looked at. Press Check now to look again.
azworkspace-overview-not-checked = Nothing was looked at yet. Press Check now.
azworkspace-overview-things = Things to look at
azworkspace-overview-nothing = There is nothing to look at.
azworkspace-health-note = A check runs when you press Check now.
azworkspace-tile-servers = { $count ->
    [0] No server yet
    [one] One server
   *[other] { $count } servers
}
azworkspace-tile-domains = { $count ->
    [0] No domain yet
    [one] One domain
   *[other] { $count } domains
}
azworkspace-tile-mail-not-set = Not set up yet
azworkspace-tile-mail-setting-up = Being set up
azworkspace-tile-mail-works = { $count ->
    [one] Works, one person
   *[other] Works, { $count } people
}
azworkspace-tile-mail-trouble = Needs a change
azworkspace-tile-updates = { $count ->
    [one] One update is waiting
   *[other] { $count } updates are waiting
}
azworkspace-tile-updates-none = Up to date
azworkspace-mail-state-not-set = Mail is not set up yet.
azworkspace-mail-state-setting-up = Mail is being set up.
azworkspace-mail-state-works = Mail works.
azworkspace-mail-state-trouble = Mail needs a change.
azworkspace-line-no-mail-server = The names have no mail server to point to yet.
azworkspace-line-install-open = The mail program is not on the server yet.
azworkspace-line-dns-missing = { $count ->
    [one] One line is missing or wrong at your names.
   *[other] { $count } lines are missing or wrong at your names.
}
azworkspace-line-dns-waiting = { $count ->
    [one] One line is not seen yet. The internet needs a few minutes.
   *[other] { $count } lines are not seen yet. The internet needs a few minutes.
}
azworkspace-line-dns-advised = { $count ->
    [one] One more line is advised.
   *[other] { $count } more lines are advised.
}
azworkspace-line-mailbox-open = The mailbox of { $address } is not made yet.
azworkspace-line-updates = { $count ->
    [one] One app has an update.
   *[other] { $count } apps have an update.
}
azworkspace-fix-restart = Restart it
azworkspace-fix-open-ports = Open the doors
azworkspace-fix-add-lines = Add the lines
azworkspace-fix-certificate = Get a certificate
azworkspace-fix-install-again = Set it up again

## Domains and their names
azworkspace-domains-none = No domain yet. Add the web address of your mail.
azworkspace-domain-add-title = Add a domain
azworkspace-domain-add-note = It is the part after the @ in your mail address.
azworkspace-domain-field = Web address
azworkspace-domain-placeholder = example.org
azworkspace-domain-add = Add
azworkspace-domain-at = Names kept at { $provider }
azworkspace-domain-no-provider = Not asked yet who keeps the names
azworkspace-domain-fine = All lines are there
azworkspace-domain-look = { $count ->
    [one] One line to look at
   *[other] { $count } lines to look at
}
azworkspace-names-back = Back to the domains
azworkspace-names-no-lines = The lines come when a mail server is chosen. Add a server first.
azworkspace-names-add-server = Add a server
azworkspace-who-title = Your names are kept at { $provider }
azworkspace-who-found = { $provider } can add the lines for you. You log in there and press Approve.
azworkspace-who-at = Your names are kept at { $provider }.
azworkspace-who-again = Ask again
azworkspace-connect-button = Continue to { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-note = You log in at your provider, not here. We never see your password.
azworkspace-connect-done = I added them
azworkspace-connect-browser = Open in my browser instead
azworkspace-checklist-title = Add these lines at your provider
azworkspace-checklist-lead = We cannot set this up for you at your provider yet. Here is what to add.
azworkspace-col-name = Name
azworkspace-col-type = Type
azworkspace-col-should = Should be
azworkspace-col-state = State
azworkspace-row-ok = Found
azworkspace-row-waiting = Waiting
azworkspace-row-missing = Missing
azworkspace-row-optional = Optional
azworkspace-row-change = Needs a change
azworkspace-row-could-not-ask = Could not ask
azworkspace-row-found = Found: { $value }
azworkspace-wrong-title = { $name } needs a change
azworkspace-wrong-text = The line at your provider is not the one we need.
azworkspace-wrong-now = Now
azworkspace-wrong-after = After the change
azworkspace-wrong-copy = Copy the new line
azworkspace-dc-signer-unreachable = The signing service did not answer.

## The page for a domain you manage yourself
azworkspace-adv-title = Add these lines where your DNS is managed
azworkspace-adv-intro = Azlin cannot change your DNS here. You add the lines. Azlin looks at each one every 30 seconds.
azworkspace-adv-enter = I manage my DNS myself
azworkspace-adv-back = Let the provider add them
azworkspace-adv-servers = Your name servers: { $servers }
azworkspace-adv-table = Table
azworkspace-adv-zone = Zone file
azworkspace-adv-ask = Ask
azworkspace-adv-ask-zone = The zone's own name servers
azworkspace-adv-ask-public = A public resolver
azworkspace-adv-ask-one = One I name
azworkspace-adv-one-label = Name server
azworkspace-adv-one-placeholder = ns1.example.org
azworkspace-adv-copy-all = Copy all
azworkspace-adv-copy-zone = Copy the zone file
azworkspace-adv-copy-again = Copy again
azworkspace-adv-save = Save as a file
azworkspace-adv-saved = Saved in { $path }.
azworkspace-adv-check = Check now
azworkspace-adv-copied = Copied to the clipboard.
azworkspace-adv-sheet-lines = The lines
azworkspace-adv-sheet-zone = The zone file
azworkspace-adv-table-note = Add one line per row. The type and the name stay as they are.
azworkspace-adv-zone-note = A zone file can be imported at most providers. Read it before you import it.
azworkspace-adv-ttl-note = A new line can take a few minutes to show.
azworkspace-adv-last-look = Last look { $ago }.
azworkspace-adv-answered = { $server } answered.
azworkspace-adv-silent = { $server } did not answer.

## Servers, keys and the code of a server
azworkspace-servers-none = No server yet.
azworkspace-servers-none-note = Mail needs a small computer that is always on. Add yours with a key.
azworkspace-server-add = Add a server
azworkspace-server-add-title = Add a server
azworkspace-server-name = Name
azworkspace-server-name-placeholder = My mail server
azworkspace-server-host = Its address
azworkspace-server-host-placeholder = 203.0.113.10
azworkspace-server-user = User name
azworkspace-server-user-placeholder = root
azworkspace-server-port = Port
azworkspace-server-port-placeholder = 22
azworkspace-server-connect = Connect
azworkspace-server-remove = Remove from the list
azworkspace-server-installed = What is set up
azworkspace-server-health = How it is
azworkspace-server-works = Works
azworkspace-server-look = { $count ->
    [one] One thing to look at
   *[other] { $count } things to look at
}
azworkspace-server-trouble = Needs a change
azworkspace-server-not-looked = Not looked at yet
azworkspace-server-needs-key = Make a key or paste one first.
azworkspace-server-key-title = A key to let this app in
azworkspace-server-key-choose = A key is like a house key that fits only your server. Let the app make one, or use the one you have.
azworkspace-server-key-ready = The key is ready
azworkspace-server-key-share = Give the server this public half. The other half never leaves this computer.
azworkspace-server-key-put = Put it in the form where your server company asks for a key.
azworkspace-server-key-kept = Your key is kept. Its code is { $fingerprint }.
azworkspace-server-key-empty = Paste the key first.
azworkspace-key-make = Make a key for me
azworkspace-key-paste = Use my own key
azworkspace-key-title = Your own key
azworkspace-key-paste-note = Paste the private key of your server. It stays on this computer and is never saved in the workspace file.
azworkspace-key-paste-label = Private key
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Use this key
azworkspace-key-copy = Copy key
azworkspace-key-line = { $label } ({ $algorithm })
azworkspace-keys-none = No key yet. A key is made when you add a server.
azworkspace-hostkey-title = Is this your server?
azworkspace-hostkey-ask = { $host } shows this code. Compare it with the code in your server company's page. If they are the same, it is your server.
azworkspace-hostkey-note = If they differ, stop. Do not go on.
azworkspace-hostkey-yes = Yes, it is mine
azworkspace-hostkey-no = No, stop
azworkspace-hostkey-changed = The code of { $host } is not the one you confirmed. Do not go on until you know why.
azworkspace-password-title = A password for the mailbox
azworkspace-password-for = The password of { $address }:
azworkspace-password-once = It is shown once. Give it to the person now.
azworkspace-password-copy = Copy the password
azworkspace-activity-none = Nothing happened yet.
azworkspace-role-mail = Mail
azworkspace-role-pages = Web pages
azworkspace-role-runner = Runner
azworkspace-role-owner = Owner
azworkspace-role-admin = Administrator
azworkspace-role-member = Member
azworkspace-role-guest = Guest
azworkspace-step-done = Done
azworkspace-step-failed = Stopped
azworkspace-step-next = Next
azworkspace-step-later = Later
azworkspace-step-go = Do it
azworkspace-step-running = Running
azworkspace-step-pending = Waiting

## Mail
azworkspace-people-none = Nobody yet. Add the first person below.
azworkspace-person-add-title = Add a person
azworkspace-person-add-note = The person gets a mailbox on your server.
azworkspace-person-needs-domain = Add a domain first. The address needs one.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-local = Address before the @
azworkspace-person-local-placeholder = anna
azworkspace-person-add = Add
azworkspace-mailbox-yes = Mailbox made
azworkspace-mailbox-no = Mailbox not made yet
azworkspace-setup-note = The steps in the order they are done. The next one is marked.
azworkspace-setup-install = Put the mail program on the server
azworkspace-setup-names = Add the lines to your web address
azworkspace-setup-certificate = Get a certificate
azworkspace-setup-address = Make the first address

## Settings
azworkspace-services-title = Services
azworkspace-services-note = What this app talks to, and why.
azworkspace-services-servers = Your servers: over ssh, only to the addresses you added.
azworkspace-services-domains = Your domain: public name lookups, and your provider's page when you press Continue.
azworkspace-services-dns = Name servers: each one of your zone, to see the lines.
azworkspace-language-title = Language
azworkspace-language-note = The app follows the language of this computer. Start it with --language en or --language de to choose.

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Servers
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail to your storage
azworkspace-part-domains = Domains
azworkspace-part-pages = Pages
azworkspace-part-runners = Runners
azworkspace-part-storage = Storage
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Overview
azworkspace-dash-servers = Servers
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail to your storage
azworkspace-dash-domains = Domains
azworkspace-dash-pages = Pages
azworkspace-dash-runners = Runners
azworkspace-dash-storage = Storage
azworkspace-panel-kind-line = Line
azworkspace-panel-kind-area = Area
azworkspace-panel-kind-bar = Bars
azworkspace-panel-kind-gauge = Gauge
azworkspace-panel-kind-stat = Number
azworkspace-panel-kind-state = Status strip
azworkspace-panel-net-in = Received per second
azworkspace-panel-net-out = Sent per second
azworkspace-metric-server-cpu-pct = Processor use
azworkspace-metric-server-load-1m = Load, 1 minute
azworkspace-metric-server-load-5m = Load, 5 minutes
azworkspace-metric-server-load-15m = Load, 15 minutes
azworkspace-metric-server-mem-used-pct = Memory used
azworkspace-metric-server-mem-avail-bytes = Memory available
azworkspace-metric-server-swap-used-pct = Swap used
azworkspace-metric-server-disk-used-pct = Disk used
azworkspace-metric-server-disk-inodes-pct = File entries used
azworkspace-metric-server-net-rx-bytes = Network received
azworkspace-metric-server-net-tx-bytes = Network sent
azworkspace-metric-server-uptime-seconds = Time since the last start
azworkspace-metric-server-reboot-needed = Restart needed
azworkspace-metric-server-units-failed = Failed services
azworkspace-metric-server-unit-failed = Service problems
azworkspace-metric-server-journal-errors = Errors in the log
azworkspace-metric-server-reach-ms = Time to answer
azworkspace-metric-server-reach-down = Reachability
azworkspace-metric-mail-queue-length = Mail queue
azworkspace-metric-mail-port-closed = Closed mail ports
azworkspace-metric-mail-cert-days = Certificate: days left
azworkspace-metric-mail-dns-drift = Name lines that differ
azworkspace-metric-mail-delivered-count = Mail delivered to your storage
azworkspace-metric-mail-failed-count = Mail that failed
azworkspace-metric-mail-rep-rdns-failed = Reverse name not confirmed
azworkspace-metric-mail-rep-listed-count = Block lists that name you
azworkspace-metric-mail-rep-bounce-percent = Mail refused for good
azworkspace-metric-mail-rep-dmarc-pass-percent = Mail that passes DMARC
azworkspace-metric-drive-spool-bytes = Waiting mail, size
azworkspace-metric-drive-spool-files = Waiting mail, files
azworkspace-metric-drive-unsynced-oldest-seconds = Age of the oldest waiting file
azworkspace-metric-drive-ack-age-seconds = Time since your storage last answered
azworkspace-metric-drive-storage-down = Link to your storage
azworkspace-metric-drive-failed-files = Files that failed
azworkspace-metric-domain-records-drift = Name lines
azworkspace-metric-domain-records-missing = Missing name lines
azworkspace-metric-domain-expiry-days = Domain: days left
azworkspace-metric-domain-dns-ms = Name lookup time
azworkspace-metric-pages-down = Page reachability
azworkspace-metric-pages-cert-days = Page certificate: days left
azworkspace-metric-pages-served-count = Pages served
azworkspace-metric-pages-response-ms = Page answer time
azworkspace-metric-runner-offline = Runners offline
azworkspace-metric-runner-queue-length = Runner queue
azworkspace-metric-runner-job-seconds = Job time
azworkspace-metric-runner-job-failed-count = Failed jobs
azworkspace-metric-runner-secrets-used-count = Secrets in use
azworkspace-metric-storage-used-bytes = Storage used
azworkspace-metric-storage-plan-bytes = Storage in your plan
azworkspace-metric-storage-used-pct = Storage used, share
azworkspace-metric-storage-bill-days = Days to the next bill
azworkspace-metric-workspace-members-count = People
azworkspace-metric-workspace-servers-count = Servers
azworkspace-metric-workspace-domains-count = Domains
azworkspace-alert-server-down = { $server } does not answer.
azworkspace-alert-server-down-name = Server does not answer
azworkspace-alert-disk-85 = The disk { $mount } on { $server } is { $value } full.
azworkspace-alert-disk-85-name = Disk more than 85 % full
azworkspace-alert-disk-95 = The disk { $mount } on { $server } is almost full: { $value }.
azworkspace-alert-disk-95-name = Disk more than 95 % full
azworkspace-alert-inodes-90 = { $mount } on { $server } has used { $value } of its file entries.
azworkspace-alert-inodes-90-name = More than 90 % of the file entries used
azworkspace-alert-mem-90 = { $server } uses { $value } of its memory.
azworkspace-alert-mem-90-name = Memory more than 90 % used
azworkspace-alert-cpu-90 = { $server } has been busy for a while: { $value } of the processor.
azworkspace-alert-cpu-90-name = Processor over 90 % for a while
azworkspace-alert-unit-failed = The service { $unit } on { $server } has stopped.
azworkspace-alert-unit-failed-name = A service has stopped
azworkspace-alert-reboot-needed = { $server } needs a restart to finish an update.
azworkspace-alert-reboot-needed-name = A restart is needed
azworkspace-alert-cert-14 = The certificate of { $server } ends in { $value }.
azworkspace-alert-cert-14-name = Certificate ends in under 14 days
azworkspace-alert-cert-3 = The certificate of { $server } ends very soon, in { $value }.
azworkspace-alert-cert-3-name = Certificate ends in under 3 days
azworkspace-alert-queue-growing = The mail queue of { $server } keeps growing. { $value } messages wait now.
azworkspace-alert-queue-growing-name = The mail queue keeps growing
azworkspace-alert-port-closed-server = Nothing listens on port { $port } of { $server }.
azworkspace-alert-port-closed-server-name = A mail port is closed on the server
azworkspace-alert-port-closed-app = Port { $port } of { $server } cannot be reached from this computer.
azworkspace-alert-port-closed-app-name = A mail port cannot be reached from here
azworkspace-alert-sync-lag-1h = Mail on { $server } has waited { $value } to reach your storage.
azworkspace-alert-sync-lag-1h-name = Mail waits over an hour for your storage
azworkspace-alert-sync-lag-1d = Mail on { $server } is not reaching your storage. The oldest has waited { $value }.
azworkspace-alert-sync-lag-1d-name = Mail waits over a day for your storage
azworkspace-alert-storage-waiting = { $server } is waiting for your storage.
azworkspace-alert-storage-waiting-name = The server waits for your storage
azworkspace-alert-storage-down = { $server } cannot reach your storage.
azworkspace-alert-storage-down-name = The server cannot reach your storage
azworkspace-alert-failed-files = Some files on { $server } could not be saved to your storage: { $value }.
azworkspace-alert-failed-files-name = Files could not be saved to your storage
azworkspace-alert-drift = The { $check } line of { $domain } is not as it should be.
azworkspace-alert-drift-name = A name line differs
azworkspace-alert-drift-required = The { $check } line of { $domain } is missing or wrong.
azworkspace-alert-drift-required-name = A required name line is missing or wrong
azworkspace-alert-domain-expiry-30 = { $domain } ends in { $value }. Renew it soon.
azworkspace-alert-domain-expiry-30-name = Domain ends in under 30 days
azworkspace-alert-domain-expiry-7 = { $domain } ends very soon, in { $value }. Renew it now.
azworkspace-alert-domain-expiry-7-name = Domain ends in under 7 days
azworkspace-alert-pages-down = The page { $page } does not answer.
azworkspace-alert-pages-down-name = A page does not answer
azworkspace-alert-runner-offline = The runner { $runner } is offline.
azworkspace-alert-runner-offline-name = A runner is offline
azworkspace-alert-custom = { $name }: { $value }. The limit is { $limit }.
azworkspace-gap-app-only-queue = The mail queue is read only while this app is open.
azworkspace-gap-app-only-certificate = The certificate is read only while this app is open.
azworkspace-gap-app-only-ports-outside = The mail ports are tried from this computer only while this app is open.
azworkspace-gap-app-only-storage = The link to your storage is looked at only while this app is open.
azworkspace-gap-dns = The names of { $domain } could not be asked.
azworkspace-gap-domain-expiry = The end date of { $domain } is not known.
azworkspace-gap-drive-deliver = The delivery of mail to your storage could not be read.
azworkspace-gap-drive-missing = The program for mail to your storage is not on this server.
azworkspace-gap-drive-upload = The upload to your storage could not be read.
azworkspace-gap-mail-cert = The end of the certificate could not be read.
azworkspace-gap-mail-host = No mail server is set up on this server.
azworkspace-gap-mail-queue = The mail queue could not be read.
azworkspace-gap-pages-none = No pages are set up yet.
azworkspace-gap-runners-none = No runners are set up yet.
azworkspace-gap-storage-none = This app cannot read the storage account yet.
azworkspace-gap-sampler-missing = The history program is not on this server. History is kept only while this app is open.
azworkspace-gap-sampler-old = The history program on this server is too old. History is kept only while this app is open.
azworkspace-gap-sampler-none = The history timer has not written anything yet. History is kept only while this app is open.
azworkspace-gap-sampler-stale = The history timer on this server has stopped. History is kept only while this app is open.
azworkspace-gap-script-unreadable = The server answered, but its answer could not be read (code { $code }).
azworkspace-gap-source-failed = Something went wrong while this was being read.
azworkspace-monitor-name-invalid = The name of a metric is empty, too long or has a character that is not allowed.
azworkspace-monitor-label-key-invalid = The name of a label is not allowed.
azworkspace-monitor-label-too-long = The value of a label is too long or has a control character. The limit is { $max } bytes.
azworkspace-monitor-too-many-labels = A series has more than { $max } labels.
azworkspace-monitor-too-many-series = The history holds the most series it may, { $max }. New ones are left out.
azworkspace-monitor-not-finite = A value is not a number and was left out.
azworkspace-monitor-too-many-lines = The answer was cut to { $max } lines.
azworkspace-monitor-too-many-points = The step was raised so that a line has at most { $max } points.
azworkspace-monitor-file-too-big = The history file is bigger than { $max } bytes and was not read.
azworkspace-monitor-file-broken = The history file is damaged. It was put aside and a new one was started.
azworkspace-monitor-file-tail = The end of the history file was damaged and was cut off.
azworkspace-monitor-file-newer = The history file comes from a newer version of this app. It was left alone.
azworkspace-monitor-line-skipped = A line of the history could not be read and was left out.
azworkspace-monitor-io = The history file could not be read or written.
azworkspace-monitor-import-invalid = This file is not a dashboard of this app.
azworkspace-monitor-import-newer = This dashboard was made by a newer version of this app.
azworkspace-monitor-import-too-big = This file is bigger than { $max } KiB and was not read.
azworkspace-monitor-limit-dashboards = You can keep { $max } dashboards of your own.
azworkspace-monitor-limit-filters = A panel can have { $max } filters at most.
azworkspace-monitor-limit-panels-row = A row can hold { $max } panels at most.
azworkspace-monitor-limit-panels = A dashboard can hold { $max } panels at most.
azworkspace-monitor-limit-rows = A dashboard can hold { $max } rows at most.
azworkspace-monitor-limit-silences = You can keep { $max } silences at once.
azworkspace-monitor-limit-thresholds = A panel can have { $max } thresholds at most.
azworkspace-monitor-limit-title = A title can have { $max } letters at most.
azworkspace-monitor-metric-invalid = This is not the name of a metric.
azworkspace-monitor-no-dashboard = This dashboard is not there.
azworkspace-monitor-no-panel = This panel is not there.
azworkspace-monitor-shipped = A dashboard that comes with the app cannot be changed. Duplicate it first.
azworkspace-monitor-title-empty = Give it a title.

## The Graphs and Alerts tabs
azworkspace-view-graphs = Graphs
azworkspace-view-alerts = Alerts
azworkspace-range-1h = 1 hour
azworkspace-range-6h = 6 hours
azworkspace-range-24h = 24 hours
azworkspace-range-7d = 7 days
azworkspace-range-30d = 30 days
azworkspace-range-1y = 1 year
azworkspace-agg-avg = Average
azworkspace-agg-min = Lowest
azworkspace-agg-max = Highest
azworkspace-agg-sum = Sum
azworkspace-agg-rate = Rate per second
azworkspace-agg-last = Latest
azworkspace-graphs-new = New dashboard
azworkspace-graphs-new-title = Dashboard { $number }
azworkspace-graphs-copy-title = Copy of { $name }
azworkspace-graphs-import = Import a dashboard
azworkspace-graphs-import-apply = Import
azworkspace-graphs-import-note = Paste a dashboard that was exported from this app. It is checked before it is used.
azworkspace-graphs-import-placeholder = Paste the JSON here
azworkspace-graphs-imported = The dashboard was imported.
azworkspace-graphs-refresh = Look now
azworkspace-graphs-auto = Refresh every
azworkspace-graphs-auto-off = Off
azworkspace-graphs-auto-seconds = { $count } s
azworkspace-graphs-auto-minutes = { $count } min
azworkspace-graphs-add-panel = Add panel
azworkspace-graphs-edit = Edit
azworkspace-graphs-duplicate = Duplicate
azworkspace-graphs-delete = Delete
azworkspace-graphs-rename = Rename
azworkspace-graphs-save = Save
azworkspace-graphs-cancel = Cancel
azworkspace-graphs-copied = Copied.
azworkspace-graphs-export = Export as JSON
azworkspace-graphs-export-dashboard = Dashboard as JSON
azworkspace-graphs-export-csv = Values as CSV
azworkspace-graphs-csv = Values as CSV
azworkspace-graphs-csv-cut = The file was cut to { $rows } rows.
azworkspace-graphs-move-left = Move left
azworkspace-graphs-move-right = Move right
azworkspace-graphs-move-up = Move up
azworkspace-graphs-move-down = Move down
azworkspace-graphs-editor-add = Add a panel
azworkspace-graphs-editor-edit = Change the panel
azworkspace-graphs-field-title = Title
azworkspace-graphs-field-metric = Number to show
azworkspace-graphs-field-kind = Kind of chart
azworkspace-graphs-field-agg = How values are combined
azworkspace-graphs-field-by = Lines
azworkspace-graphs-field-warn = Needs a look at
azworkspace-graphs-field-fail = Needs a change at
azworkspace-graphs-field-direction = A limit is passed when the value is
azworkspace-graphs-limit-above = above the limit
azworkspace-graphs-limit-below = below the limit
azworkspace-graphs-limit-above-name = { $level }: above { $value }
azworkspace-graphs-limit-below-name = { $level }: below { $value }
azworkspace-graphs-by-every = One line per series
azworkspace-graphs-by-one = One line for all
azworkspace-graphs-by-label = One line per { $label }
azworkspace-graphs-gaps = What is missing
azworkspace-graphs-no-data = No data yet.
azworkspace-graphs-no-data-hint = The first numbers appear after the next look at your servers.
azworkspace-graphs-no-data-invented = This is a sample window. It looks at nothing.
azworkspace-graphs-no-panels = This dashboard has no panels yet. Add one.
azworkspace-graphs-picked = { $name }: { $value } at { $time }
azworkspace-graphs-as-of = Measured { $ago }.
azworkspace-graphs-more-series = { $count ->
    [one] One more line is not drawn.
   *[other] { $count } more lines are not drawn.
}
azworkspace-graphs-history-note = Times are shown in UTC. By default the history keeps minutes for 2 days, quarter hours for 30 days and days for 2 years.
azworkspace-monitor-install = Install the history timer
azworkspace-monitor-installing = Installing the timer
azworkspace-monitor-installed = The history timer is on. It writes a number every minute, also while this app is closed.
azworkspace-monitor-install-needs-key = Add a key and confirm the code of the server first.
azworkspace-monitor-install-no-program = The program of the mail to your storage is not on this server yet. Set up the mail first.
azworkspace-monitor-install-old-program = The program on this server is too old for the history. Update it first.
azworkspace-monitor-install-failed = The history timer could not be put on the server (code { $code }).
azworkspace-monitor-threshold-invalid = A limit must be a number.
azworkspace-monitor-rule-when = { $metric } { $op } { $value }
azworkspace-monitor-rule-rises = { $metric } rises by { $value } within { $minutes } minutes
azworkspace-monitor-rule-for = { $minutes ->
    [one] for one minute
   *[other] for { $minutes } minutes
}
azworkspace-alerts-none = Nothing fires right now.
azworkspace-alerts-count = { $count ->
    [one] One alert fires now.
   *[other] { $count } alerts fire now.
}
azworkspace-alerts-firing = Firing now
azworkspace-alerts-quiet = All rules are quiet.
azworkspace-alerts-since = Started { $ago }.
azworkspace-alerts-seen = You marked it as seen.
azworkspace-alerts-silenced = It is silenced.
azworkspace-alerts-ack = Seen
azworkspace-alerts-silence-hour = Silence for an hour
azworkspace-alerts-silence-day = Silence for a day
azworkspace-alerts-silences = Silenced
azworkspace-alerts-silence-line = { $rule } is silenced until { $until }.
azworkspace-alerts-every-rule = Every rule
azworkspace-alerts-unsilence = End the silence
azworkspace-alerts-rules = Rules
azworkspace-alerts-rules-note = Each rule watches one number. When its condition holds long enough, a line appears in the list of things to look at. Nothing is sent by mail or to a web service.
azworkspace-alerts-turn-off = Turn off
azworkspace-alerts-turn-on = Turn on
azworkspace-alerts-look = Needs a look
azworkspace-alerts-broken = Needs a change
azworkspace-alerts-history = History
azworkspace-alerts-history-none = Nothing has fired yet.
azworkspace-alerts-did-fire = fired
azworkspace-alerts-did-resolve = went away
azworkspace-alerts-did-ack = was marked as seen
azworkspace-alerts-did-silence = was silenced

## The first setup
azworkspace-ob-step = Step { $n } of { $of }
azworkspace-ob-back = Back
azworkspace-ob-next = Next
azworkspace-ob-begin = Let's start
azworkspace-ob-finish = Open the overview
azworkspace-busy-install = Setting up the mail program
azworkspace-busy-health = Looking at the mail program on the server
azworkspace-ob-install-needed = Set it up first. Then you can go on.
azworkspace-ob-install-needs-server = The server needs its key and its code first. Go back to the steps before.
azworkspace-health-not-looked = Not looked at yet.
azworkspace-health-looked = Last look { $ago }.
azworkspace-health-state-done = As wanted
azworkspace-health-state-kept = Different, and kept
azworkspace-health-state-needed = Not done yet
azworkspace-health-state-differs = Different from what Azlin writes
azworkspace-ob-skip-storage = Skip storage
azworkspace-ob-stop = Stop for now
azworkspace-ob-continue = Continue
azworkspace-ob-again = Start again
azworkspace-ob-back-title = Welcome back
azworkspace-ob-back-lead = You stopped at step { $page }. Everything you answered is still here.
azworkspace-ob-chapter-start = Start
azworkspace-ob-chapter-storage = Storage
azworkspace-ob-chapter-address = Your address
azworkspace-ob-chapter-server = Your server
azworkspace-ob-chapter-setup = Set up
azworkspace-ob-chapter-connect = Connect
azworkspace-ob-chapter-first = First mail
azworkspace-ob-welcome-title = Your own mail, your own address
azworkspace-ob-welcome-lead = Azlin Workspace helps you run mail on your own address. You stay in charge. It takes about 20 minutes. You can stop at any time and come back.
azworkspace-ob-welcome-note = Your answers are kept on this computer.
azworkspace-ob-goal-title = What do you want to do?
azworkspace-ob-goal-lead = Pick one. You can add the rest later.
azworkspace-ob-goal-mail = Mail on my own address
azworkspace-ob-goal-mail-note = We set up a mail server with you, step by step.
azworkspace-ob-goal-look = Only look around
azworkspace-ob-goal-look-note = Open the app without setting anything up.
azworkspace-ob-goal-needed = Pick one to go on.
azworkspace-ob-storage-title = Where should your mail be kept safe?
azworkspace-ob-storage-lead = Your mail lives on your server. You can also keep a safe copy in Azlin storage. It is your choice.
azworkspace-ob-address-title = Who looks after your domain?
azworkspace-ob-address-lead = Type your web address, the part after the @, and let Azlin look. Or pick the company yourself.
azworkspace-ob-quick-address = Look it up
azworkspace-ob-quick-running = Looking it up ...
azworkspace-ob-quick-address-empty = Type your web address first.
azworkspace-ob-quick-address-found = We found it. You add the lines yourself later.
azworkspace-ob-quick-address-provider = We found it. Your names are kept at { $provider }.
azworkspace-ob-question-label = Quick check
azworkspace-ob-question-storage = If you skip this, where is your mail?
azworkspace-ob-question-storage-a1 = Only on my server
azworkspace-ob-question-storage-a2 = Nowhere
azworkspace-ob-question-storage-right = Right. You can add storage later in Settings.
azworkspace-ob-question-storage-wrong = Not quite. Without storage your mail stays only on your server. You can add storage later in Settings.
azworkspace-ob-question-address = In ben@shop.example, which part is the web address?
azworkspace-ob-question-address-a1 = shop.example
azworkspace-ob-question-address-a2 = ben
azworkspace-ob-question-address-right = Right. That is the one we set up.
azworkspace-ob-question-address-wrong = Not quite. The web address is the part after the @, here shop.example.
azworkspace-ob-question-key = Is the public half a secret?
azworkspace-ob-question-key-a1 = No, it is safe to share
azworkspace-ob-question-key-a2 = Yes, keep it hidden
azworkspace-ob-question-key-right = Right. Only the other half is secret.
azworkspace-ob-question-key-wrong = Not quite. The public half is safe to share. Only the other half is secret.
azworkspace-ob-server-title = Mail needs a small computer that is always on
azworkspace-ob-server-lead = This is called a server. Type its address and the user name your server company gave you.
azworkspace-ob-key-title = Let this app in with a key
azworkspace-ob-key-lead = A key is like a house key that fits only your server. The app makes a pair. Give the server the public half. The other half never leaves this computer.
azworkspace-ob-fingerprint-title = Is this your server?
azworkspace-ob-fingerprint-lead = Your server shows a code. Compare it with the code in your server company's page. If they are the same, it is your server.
azworkspace-ob-fingerprint-wait = Waiting for the server to show its code.
azworkspace-ob-hostcheck-title = Looking at your server
azworkspace-ob-hostcheck-lead = A few quick questions to your server.
azworkspace-ob-hostcheck-wait = Asking the server ...
azworkspace-ob-install-title = Setting up the mail program
azworkspace-ob-install-lead = The app puts the mail program on your server. Please keep this window open.
azworkspace-ob-install-go = Set it up now
azworkspace-ob-dns-title = Add the lines to your web address
azworkspace-ob-dns-lead = These lines tell the internet where your mail goes and who may send it.
azworkspace-ob-dns-none = Type your web address on step 4 first.
azworkspace-ob-waiting-title = Waiting for the internet
azworkspace-ob-waiting-lead = The internet needs a few minutes to learn the new lines. You can close the app. It keeps your answers.
azworkspace-ob-waiting-tally = { $found } of { $all } lines are there.
azworkspace-ob-first-title = Make your first address
azworkspace-ob-first-lead = This is the address people will write to. You can add more people later.
azworkspace-ob-first-label = Your address
azworkspace-ob-first-placeholder = anna
azworkspace-ob-done-title = You are set up
azworkspace-ob-done-lead = The steps are done. The overview keeps looking after your mail.
azworkspace-ob-done-text = Mail for { $domain } is set up on your server.
# Who looks after your domain (presets)
azworkspace-choice-title = Who looks after your domain?
azworkspace-choice-native-reason = You stay in this app.
azworkspace-choice-no-domain = I do not have a domain yet
azworkspace-choice-do-not-know = I do not know
azworkspace-choice-manage-myself = I manage my DNS myself
azworkspace-preset-cloudflare-where = DNS, Records, Add record.
azworkspace-preset-cloudflare-trap = Mail lines must be "DNS only". Never turn the orange cloud on for them.
azworkspace-preset-godaddy-where = Domain Portfolio, your domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = A domain with Domain Protection needs extra identity checks before you can change it.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = The mail line is in "Mail Settings" and needs "Custom MX". Email Forwarding locks the mail line.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = A parking ALIAS line and a "*" line that points to pixie.porkbun.com stop new lines. Delete them first.
azworkspace-preset-gandi-where = Your domain, DNS Records, Add.
azworkspace-preset-gandi-trap = The shortest time to live is 300 seconds.
azworkspace-preset-ionos-where = Domains and SSL, the gear, DNS, Add Record.
azworkspace-preset-ionos-trap = IONOS may block mail port 25 on a virtual server.
azworkspace-preset-hetzner-where = Console, your project, DNS, the zone, Add.
azworkspace-preset-hetzner-trap = Cloud servers have the mail ports 25 and 465 closed for new accounts. End a mail target with a dot.
azworkspace-preset-ovh-where = Web Cloud, Domain names, the DNS zone, Add an entry.
azworkspace-preset-ovh-trap = Servers of the public cloud may have mail port 25 closed.
azworkspace-preset-squarespace-where = Domains, your domain, DNS, the pencil. This also fits domains that came from Google Domains.
azworkspace-preset-squarespace-trap = Changes take 24 to 48 hours. Do not delete the old mail line before you have changed the login email.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, the gear, DNS. The page is in German.
azworkspace-preset-strato-trap = The mail line needs "Eigener Mailserver". Its target needs a dot at the end and an address line of its own.
azworkspace-preset-inwx-where = Open the DNS page of your domain at INWX and add the lines there.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = The zone editor works only when the domain uses the name servers of Hostinger.
azworkspace-preset-epik-where = Your domain, Manage, DNS records, add a record.
# What the app finds out about a domain
azworkspace-facts-same = Your domain is at { $host }.
azworkspace-facts-both = Your domain was sold by { $seller }. Its DNS is at { $host }.
azworkspace-facts-host-only = The DNS of your domain is at { $host }.
azworkspace-facts-unknown-with-seller = Your domain was sold by { $seller }. Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-unknown = Its name servers are { $servers }. We do not know this provider.
azworkspace-facts-seller-only = Your domain was sold by { $seller }. We could not tell who looks after its DNS.
azworkspace-facts-nothing = We found no name servers for { $domain }. Is the name spelled right?
azworkspace-avail-taken = { $name } is taken.
azworkspace-avail-free = { $name } looks free. The seller gives the final answer and shows the price.
azworkspace-avail-cannot-tell = We cannot tell if { $name } is free. The page of the seller can.
azworkspace-avail-leaving = The registry says this name is on hold or about to be deleted.
azworkspace-avail-no-service = This ending has no public check. The page of the seller can tell.
azworkspace-wait-ask-yours = { $domain } was registered in { $year }. Is it yours?
azworkspace-wait-ask-yours-no-year = { $domain } was registered some time ago. Is it yours?
azworkspace-wait-registered-no-dns = { $domain } is registered. Its name servers are not there yet.
azworkspace-wait-not-yet = { $domain } is not registered yet. We look again soon.
azworkspace-wait-appeared-at = Your domain is now at { $host }. Continue with { $host }?
azworkspace-wait-appeared-unknown = Your domain now has name servers: { $servers }. We do not know this provider. You can copy the lines yourself.
azworkspace-rdap-url-refused = The address of the registry service is not allowed. Only https is.
azworkspace-rdap-unreachable = The registry service cannot be reached.
azworkspace-rdap-rate-limited = The registry service asks to wait { $seconds } seconds.
azworkspace-rdap-status = The registry service answered with the status { $status }.
azworkspace-rdap-answer-unreadable = The answer of the registry service could not be read.
azworkspace-rdap-bootstrap-unreadable = The list of registry services could not be read.
# Advanced: I manage my DNS myself
azworkspace-adv-state-waiting = Not checked yet
azworkspace-adv-state-found = There
azworkspace-adv-state-missing = Not there yet
azworkspace-adv-state-wrong = A different line is there: { $found }
azworkspace-adv-state-could-not-ask = Could not ask
azworkspace-adv-state-needs-change = Needs a change
azworkspace-adv-ptr-set-at-server-company = Set at the server company
azworkspace-adv-ptr-wrong = The server company has a different name: { $found }
azworkspace-adv-summary = { $found } of { $total } lines are there
azworkspace-adv-zone-hint = Raise the serial of the zone and reload it.
azworkspace-adv-servers-capped = At most { $max } servers are used.
azworkspace-adv-server-invalid = "{ $text }" is not the address of a name server.
azworkspace-zone-no-servers = The zone { $zone } has no name server that we can ask.
azworkspace-zone-not-delegated = The zone { $zone } is not delegated yet. Name a server by its address.
azworkspace-zone-server-no-address = The name server { $host } has no address.
azworkspace-zone-ask-failed = Asking this server failed.
# The upgrade card (read only)
azworkspace-upgrade-url-refused = The address of the list of new versions is not allowed. Only https is.
azworkspace-upgrade-offline = The list of new versions cannot be reached. The last answer is shown.
azworkspace-upgrade-unreadable = The list of new versions could not be read.
azworkspace-upgrade-rate-limited = The list of new versions asks us to wait. The last answer is shown.
azworkspace-upgrade-status = The list of new versions answered with the status { $status }.
azworkspace-upgrade-available = Stalwart { $installed } installed. { $newest } is available.
azworkspace-upgrade-current = Stalwart { $installed } installed. It is the newest.
azworkspace-upgrade-ahead = Stalwart { $installed } installed. It is newer than the newest published version.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } installed. We have not found out the newest version yet.
azworkspace-upgrade-installed-unknown = We could not read the installed version of Stalwart.
azworkspace-upgrade-untested = Azlin has tested versions up to { $tested }. The newest one is not tested yet.
azworkspace-upgrade-program = { $name } { $version } installed.
azworkspace-upgrade-program-missing = { $name } is not installed.
azworkspace-upgrade-updates-none = The system is up to date.
azworkspace-upgrade-updates = Updates waiting: { $total }. For security: { $security }.
azworkspace-upgrade-updates-unknown = We cannot tell which system updates wait.
azworkspace-upgrade-restart-needed = A restart is needed.
azworkspace-upgrade-cert-days = The certificate is valid for { $days } days.
azworkspace-upgrade-cert-expired = The certificate has expired.
azworkspace-upgrade-cert-renews = It renews by itself.
# Which way the DNS lines are written
azworkspace-path-why-own-servers = Your domain uses your own name servers.
azworkspace-path-own = Your domain uses your own name servers. You will copy { $count } lines into your zone. Azlin checks each one against your servers.
azworkspace-path-native = Azlin changes the DNS lines at { $provider } with your key.
azworkspace-path-one-click = { $provider } opens a page that shows the lines and asks you to approve them.
azworkspace-path-calm = { $provider } can add lines, but not for Azlin yet. You will copy { $count } lines. Azlin checks each one for you.
azworkspace-path-calm-unknown = We do not know who looks after your DNS. You will copy { $count } lines. Azlin checks each one for you.
azworkspace-adv-calm = Nothing is wrong. This is also how people who run their own name servers do it.
azworkspace-copy-name = Copy name
azworkspace-copy-value = Copy value
azworkspace-adv-copy-line = Copy the line
azworkspace-adv-check-title = Check now
azworkspace-adv-server-found = { $server } answered: { $found } of { $total } lines are right
azworkspace-adv-not-green = Not green yet
azworkspace-adv-silent-note = A server that does not answer is not an error. Azlin asks again in 30 seconds.
azworkspace-adv-check-again = Check again
azworkspace-adv-back-to-lines = Back to the lines
# Page 4: who looks after your domain, a name that is wanted, waiting for it
azworkspace-pick-picked = We picked { $host } for you.
azworkspace-pick-continue-with = Continue with { $host }
azworkspace-pick-native-next = Next: connect your { $host } account. Azlin shows what it asks for, and you can take the key away at any time.
azworkspace-pick-rows-next = Next: Azlin shows the lines to add at { $host }, and checks each one for you.
azworkspace-pick-advanced-next = You add the lines yourself. Azlin shows them, and checks each one for you.
azworkspace-pick-show-lines = Show me the lines instead
azworkspace-pick-need-name = Buy a name first. Azlin waits for it here.
azworkspace-pick-need-wait = Azlin is waiting for your name.
azworkspace-name-title = Do you want a new domain?
azworkspace-name-lead = Type a name you would like. Azlin asks the internet if it looks free.
azworkspace-name-field = A name you would like
azworkspace-name-placeholder = my-mail.org
azworkspace-name-check = Check
azworkspace-name-empty = Type a name first.
azworkspace-name-looks-free = Looks free
azworkspace-name-taken = Taken
azworkspace-name-cannot-tell = Cannot tell
azworkspace-name-kept = Azlin keeps the last { $count } names you checked.
azworkspace-name-buy-title = Buy somewhere else
azworkspace-name-buy-note = Opens the seller's page.
azworkspace-name-copy = Copy the name
azworkspace-name-bought = I bought it
azworkspace-name-back = Back to the list
azworkspace-wait-title = Waiting for { $name }
azworkspace-wait-lead = When you have bought the name, it appears here. Azlin looks every 30 seconds, and again at every start.
azworkspace-wait-look = Look now
azworkspace-wait-yes = Yes, it is mine
azworkspace-wait-no = No, it is not mine
# The lines at Cloudflare, written with a key the user pastes
azworkspace-cf-title = Add the lines at { $host }
azworkspace-cf-lead = Azlin writes the lines for you. You give it a key that may change the DNS of this one domain. The key stays in this window. It is never saved. You can take it away at any time.
azworkspace-cf-where = At Cloudflare: My Profile, API Tokens, Create token, the template "Edit zone DNS", only this domain. Copy the key and paste it here.
azworkspace-cf-key = Key from Cloudflare
azworkspace-cf-key-placeholder = Paste the key here
azworkspace-cf-token-shape = This does not look like a key. Copy it again from Cloudflare, without spaces.
azworkspace-cf-check = Check the key
azworkspace-cf-write = Add the lines
azworkspace-cf-need-check = Check the key first.
azworkspace-cf-forget = Take the key away
azworkspace-cf-ready = The key works. { $domain } is at Cloudflare, in the account { $account }. { $count } lines will be added.
azworkspace-cf-done = { $created } lines added, { $kept } were already right.
azworkspace-cf-replaced = { $count } of your lines were replaced: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] One line of yours is in the way and was left alone: { $names }
   *[other] { $count } lines of yours are in the way and were left alone: { $names }
}
azworkspace-cf-replace = Replace them
azworkspace-cf-replace-note = Replacing takes your line away and puts ours there.
azworkspace-busy-cf = Talking to Cloudflare

## The Versions tab of the servers (read only)
azworkspace-view-versions = Versions
azworkspace-ago-days = { $count ->
    [one] a day ago
   *[other] { $count } days ago
}
azworkspace-versions-mail = Mail program (Stalwart)
azworkspace-versions-sync = Sync program (azdrive)
azworkspace-versions-system = Operating system
azworkspace-versions-cert = Certificate
azworkspace-versions-released = Released { $date }
azworkspace-versions-changed = What changed
azworkspace-versions-changed-note = Opens the release notes.
azworkspace-versions-read-first = Read the notes first: this release may need a migration.
azworkspace-versions-by-hand = Upgrading from here comes in a later version. The notes say how to do it by hand.
azworkspace-versions-last-checked = Last checked { $ago }.
azworkspace-versions-never = The newest version has not been asked for yet.
azworkspace-versions-not-looked = Not looked at yet. Press Check now.
azworkspace-versions-facts-failed = We could not read the versions on the server.
azworkspace-versions-command = To update the system by hand, run this on the server:
azworkspace-versions-no-key = This server has no key yet, so we cannot look at it.
azworkspace-busy-versions = Reading the versions

## Mailboxes, fixes and the certificate
azworkspace-busy-mailbox = Making the mailbox on the server
azworkspace-busy-fix = Fixing it on the server
azworkspace-fix-not-here = This fix is not made from here.
azworkspace-fix-needs-key = The server needs its key and its code first. Add them on the Servers page.
azworkspace-fix-done-restart = The mail program was started again.
azworkspace-fix-done-open-ports = The doors of the server are open.
azworkspace-fix-done-certificate = The server was asked for a certificate. This takes a minute or two.
azworkspace-mailbox-needs-server = There is no server to make the mailbox on yet. Set up your server first.
azworkspace-mailbox-no-password = The server made the mailbox of { $address } but did not tell the password. Make the mailbox again to get a new one.
azworkspace-mailbox-made-log = The mailbox of { $address } was made.
azworkspace-mailbox-make = Make the mailbox
azworkspace-mailbox-new-password = New password
azworkspace-cert-title = The certificate
azworkspace-cert-lead = Mail programs trust your server only with a certificate. Your server asks for one by itself once your lines are there.
azworkspace-cert-wait-lines = Your lines are not all there yet. The certificate comes after them, because the authority looks up your names first.
azworkspace-cert-asked = The server is asking for the certificate. This takes a minute or two. Look again after that.
azworkspace-cert-get = Get the certificate
azworkspace-cert-look = Look again
azworkspace-ob-waiting-needed = Your first lines are not there yet. You can stop and come back later.
azworkspace-ob-first-empty = Type the part of the address before the @ first.
azworkspace-ob-first-preview = Your address will be { $address }.
azworkspace-ob-first-password = The server makes the password. It is shown once. Give it to the person right away.
azworkspace-ob-signin-title = Sign in with a mail app
azworkspace-ob-signin-lead = Put these into the mail app of your phone or computer.
azworkspace-ob-signin-user = User name
azworkspace-ob-signin-server = Mail server
azworkspace-ob-signin-imap = Incoming port (IMAP)
azworkspace-ob-signin-smtp = Outgoing port (SMTP)
azworkspace-ob-signin-password = The password is the one that was shown once. If it is lost, make a new one under Mail.

## Mail to your storage (the Sync tab of Mail)
azworkspace-view-sync = Sync
azworkspace-busy-sync = Looking at the copy of your mail
azworkspace-busy-sync-write = Telling the server
azworkspace-sync-saved = The server has the new rule.
azworkspace-sync-held-now = Deleting is stopped.
azworkspace-sync-released-now = Deleting goes on.
azworkspace-sync-needs-server = There is no server to tell yet. Set up your server first.
azworkspace-sync-log-empty = There is nothing in the log yet.
azworkspace-sync-exported = The log was copied.
azworkspace-sync-write-failed = The server did not take the rule. Nothing was changed.
azworkspace-sync-read-failed = The server did not answer.
azworkspace-sync-nothing = There is no mailbox to copy yet.
azworkspace-sync-nothing-note = Make a mailbox under Mailboxes first. The copy starts after that.
azworkspace-sync-none-title = Not set up yet
azworkspace-sync-none-lead = Your mail stays on your server only. If the server is lost, the mail is lost. Add storage to keep a safe copy.
azworkspace-sync-add-storage = Add storage
azworkspace-sync-none-note = Nothing else changes. Your mail works as it does now.
azworkspace-sync-not-looked = The server was not asked yet. Press Check now.
azworkspace-sync-missing-title = The copy program is not on the server
azworkspace-sync-missing = The program that copies your mail to your storage is not installed on this server.
azworkspace-sync-missing-note = It is installed together with the storage link. Your mail is not touched.
azworkspace-sync-idle-title = Waiting for the storage link
azworkspace-sync-idle = The copy program is installed and has not started yet. It starts when the storage link is written to the server.
azworkspace-sync-setting-title = Delete the copy on the server after it is safe in your storage
azworkspace-sync-setting-lead = The server then keeps no old mail. A mail app that talks to the server (IMAP) sees only what is still there. Your mail stays in your storage. A message is deleted only after your storage has it and it was read back and checked.
azworkspace-sync-on = On
azworkspace-sync-off = Off
azworkspace-sync-wait-label = Wait before deleting
azworkspace-sync-delay-none = No wait
azworkspace-sync-delay-hour = 1 hour
azworkspace-sync-delay-day = 24 hours
azworkspace-sync-delay-week = 7 days
azworkspace-sync-delay-month = 30 days
azworkspace-sync-held = Deleting is stopped. Nothing is deleted until you go on.
azworkspace-sync-go-on = Go on deleting
azworkspace-sync-stop = Stop deleting
azworkspace-sync-old-title = Old mail on the server
azworkspace-sync-old-lead = { $count ->
    [one] One message was on the server before the copy began. What should happen to it?
   *[other] { $count } messages were on the server before the copy began. What should happen to them?
}
azworkspace-sync-old-keep = Copy them and keep them on the server
azworkspace-sync-old-delete = Copy them, then delete each one from the server after it is checked
azworkspace-sync-old-needs-delete = Turn deleting on first.
azworkspace-sync-old-note = You are asked this once. New mail follows the setting above.
azworkspace-sync-old-kept = { $count ->
    [one] One old message is copied and stays on the server.
   *[other] { $count } old messages are copied and stay on the server.
}
azworkspace-sync-old-deleted = { $count ->
    [one] One old message is copied, then deleted from the server after it is checked.
   *[other] { $count } old messages are copied, then deleted from the server after they are checked.
}
azworkspace-sync-progress-title = Sync to your storage
azworkspace-sync-count-copying = Being copied
azworkspace-sync-count-waiting = Checked, waiting
azworkspace-sync-count-deleted = Deleted from the server
azworkspace-sync-count-kept = Kept on the server
azworkspace-sync-problems = { $count ->
    [one] One message was left on the server or could not be copied. See the log.
   *[other] { $count } messages were left on the server or could not be copied. See the log.
}
azworkspace-sync-never-deleted = A message that was not checked is never deleted.
azworkspace-sync-log-title = Log on the server
azworkspace-sync-export = Copy the log
azworkspace-sync-log-note = The log holds the time, the first 8 characters of the hash and the state. No subject, no address.
azworkspace-sync-step-seen = noticed
azworkspace-sync-step-sealed = sealed for your storage
azworkspace-sync-step-verified = checked in your storage
azworkspace-sync-step-deleted = deleted from the server
azworkspace-sync-step-kept = checked, kept on the server
azworkspace-sync-step-skipped = left on the server
azworkspace-sync-step-failed = could not be copied
azworkspace-sync-code-storage-down = The storage does not answer. Nothing is lost. The copy goes on when it does.
azworkspace-sync-code-storage-denied = The storage refused the sign-in of the server.
azworkspace-sync-code-storage-full = The storage is full or cannot be written to.
azworkspace-sync-code-clock = The clock of the server is wrong. Set it right so that the storage accepts it.
azworkspace-sync-code-credentials = The sign-in to the storage has run out. Open Settings to renew it.
azworkspace-sync-code-update = Update Azlin on the server.
azworkspace-sync-code-disk = The disk of the server is nearly full. The copy waits. No mail is lost.
azworkspace-sync-code-jmap-down = The mail program did not answer the copy program.
azworkspace-sync-code-jmap-denied = The mail program did not accept the password of a mailbox. Make a new password under Mailboxes.
azworkspace-sync-code-waiting = The copy program waits for its rules or its storage link.
azworkspace-sync-code-large = A message is too large for the storage. It stays on the server.
azworkspace-sync-code-other = The copy program reports { $code }.
# The signing service for Domain Connect links
azworkspace-dc-signer-url-refused = The address of the signing service is not allowed. Only https is.
azworkspace-dc-signer-unreadable = The signing service answered in a form we cannot read.
azworkspace-dc-signer-status = The signing service answered with the status { $status }.
azworkspace-dc-signer-refused = The signing service did not sign this request ({ $reason }).
azworkspace-dc-signer-busy = The signing service asks us to wait { $seconds } seconds.
azworkspace-dc-signer-failed = The signing service could not sign now.

# Local files for the programs on the server
azworkspace-ssh-copy-unsupported = This connection cannot copy files to the server.
azworkspace-ssh-copy-failed = The file could not be copied to { $host }.
azworkspace-deliver-stage-failed = No folder for the programs could be made on { $host }.

# The mail settings in the team drive (for AzMail)
azworkspace-mail-settings-bad = The mail settings for the team drive cannot be written: the field { $field } is not valid.

# The exception for one server (the rule of azul-crypto)
azworkspace-rule-peer = Name the server the weaker exchange is allowed for.
azworkspace-rule-refused = The exception could not be made ({ $code }).


# Follow-up lane: the Cloudflare Registrar (WS-22)
azworkspace-reg-account-invalid = This Cloudflare account number does not look right.
azworkspace-reg-already = You already bought { $name }.
azworkspace-reg-answer-unreadable = Cloudflare sent an answer that Azlin cannot read.
azworkspace-reg-buy-button = Buy { $name } for { $price } { $currency }
azworkspace-reg-cap-changed = The limit was { $was }. It is now { $now }.
azworkspace-reg-cap-currency = "{ $currency }" is not a currency. The limits use USD.
azworkspace-reg-confirm-mismatch = What is on the screen is not what you would buy. Nothing was bought. Look at { $name } again.
azworkspace-reg-confirm = This charges your Cloudflare account { $price } { $currency } for one year. You cannot undo it. Cloudflare does not refund it.
azworkspace-reg-confirm-premium = { $name } is a premium name. This charges your Cloudflare account { $price } { $currency } for one year. The price is high. You cannot undo it. Cloudflare does not refund it.
azworkspace-reg-currency = Cloudflare quotes the price in { $currency }. Your limit is in { $cap_currency }. Nothing was bought.
azworkspace-reg-expired = { $name } ran out on { $date }. Renew it at Cloudflare now.
azworkspace-reg-expires-red = { $name } runs out on { $date }, in { $days } days. Renew it at Cloudflare.
azworkspace-reg-expires-yellow = { $name } runs out on { $date }. Renew it at Cloudflare.
azworkspace-reg-journal-unreadable = The list of your purchases cannot be read. Nothing is bought until you have looked at your Cloudflare account.
azworkspace-reg-journal-write = The list of your purchases cannot be saved. Nothing was bought.
azworkspace-reg-name-invalid = "{ $name }" is not a name you can buy.
azworkspace-reg-no-agreement = Cloudflare wants you to accept its terms first. Do that in your Cloudflare account. Nothing was bought.
azworkspace-reg-no-contact = Your Cloudflare account has no contact for the owner of the name. Add one at Cloudflare. Nothing was bought.
azworkspace-reg-no-funds = Your Cloudflare account cannot pay this. Nothing was bought.
azworkspace-reg-no-payment = Your Cloudflare account has no way to pay. Add one at Cloudflare. Nothing was bought.
azworkspace-reg-no-price = Cloudflare gave no price for { $name }. Nothing was bought.
azworkspace-reg-over-cap = { $price } { $currency } is more than your limit of { $cap } { $currency } for one name. Nothing was bought. You can raise the limit under Domains, in the card Spending limits.
azworkspace-reg-over-day = After the { $spent } { $currency } of the last day, { $price } { $currency } is more than your limit of { $cap } { $currency } for one day. Nothing was bought.
azworkspace-reg-pending = A purchase of { $name } is still open. Look at your Cloudflare account first.
azworkspace-reg-poll-timeout = Cloudflare is still working on { $name }. Azlin looks again when you open it.
azworkspace-reg-premium-off = { $name } is a premium name. Azlin does not sell those. Open the page of Cloudflare.
azworkspace-reg-state-action = Cloudflare needs something from you for { $name }. Open your Cloudflare account.
azworkspace-reg-state-blocked = Cloudflare stopped the purchase of { $name }. Open your Cloudflare account.
azworkspace-reg-state-done = { $name } is yours.
azworkspace-reg-state-failed = Cloudflare could not register { $name } ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare is registering { $name }.
azworkspace-reg-state-unknown = Cloudflare has no answer for { $name }.
azworkspace-reg-too-many = Ask for { $max } names at most.
azworkspace-reg-unknown = We do not know yet if the purchase of { $name } went through. Look at your Cloudflare account.
azworkspace-reg-verdict-buy = You can buy it.
azworkspace-reg-verdict-not-allowed = Not allowed.
azworkspace-reg-verdict-not-api = Cloudflare cannot sell this ending through its API. Open their page.
azworkspace-reg-verdict-not-supported = Cloudflare does not sell this ending.
azworkspace-reg-verdict-premium = Premium: a high price.
azworkspace-reg-verdict-taken = Taken.
azworkspace-reg-verdict-unknown = Cannot tell.

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare did not accept this key for buying a name (code { $code }). The key needs the right to use the Registrar. A key that only changes DNS cannot buy.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } already uses Cloudflare for its DNS. There is nothing to move.
azworkspace-move-zone-elsewhere = { $domain } is already at Cloudflare in another account. Sign in to that account, or remove the name there first.
azworkspace-move-scan-after-switch = The name servers of { $domain } are already Cloudflare's. The old lines cannot be read from them any more. Paste your old zone file instead.
azworkspace-move-scan-failed = No server of { $domain } answered. Check your connection and try again, or paste your old zone file.
azworkspace-move-file-capped = The file was too long. The app read up to { $records } lines and { $kilobytes } KB. Cut it in two and paste the rest.
azworkspace-move-new-servers-unreachable = The new name servers cannot be found yet. Wait a little and try again.
azworkspace-move-not-copied = { $count } lines are not at Cloudflare yet. Copy them first.
azworkspace-move-session-write = The state of this move could not be saved.
azworkspace-move-session-unreadable = The saved state of this move cannot be read. Start the move again. Nothing at Cloudflare is lost.
azworkspace-move-cannot-redirect = A redirect of your old provider. At Cloudflare this is a redirect rule. Make it there by hand.
azworkspace-move-cannot-dnssec = A DNSSEC line. Cloudflare makes its own. Nothing to copy.
azworkspace-move-cannot-type = A line of type { $type }. The app does not copy this type. Add it at Cloudflare by hand.
azworkspace-move-cannot-directive = The file says { $name }. The app never follows that. Paste the lines themselves.
azworkspace-move-cannot-class = A line of another class than IN. Cloudflare does not take it.
azworkspace-move-cannot-outside = This name is not in your domain. It was left out.
azworkspace-move-cannot-badline = This line could not be read. Check it in your old zone file.
azworkspace-move-cannot-unreadable = The old servers have a service line here, and the app cannot read its value. Paste your old zone file, or add it at Cloudflare by hand.
azworkspace-move-cannot-refused = Cloudflare did not take this line. Add it by hand in Cloudflare.
azworkspace-move-state-copied = Copied
azworkspace-move-state-to-copy = To copy
azworkspace-move-state-different = Different at Cloudflare
azworkspace-move-state-cannot = Cannot be copied
azworkspace-move-state-only-cloudflare = Only at Cloudflare
azworkspace-move-dnssec-off = DNSSEC is off. You can go on.
azworkspace-move-dnssec-on = DNSSEC is on ({ $count } key lines at the registry). Turn it off at your registrar first. Wait until the old line is gone, about a day. Otherwise your domain stops working for many people.
azworkspace-move-dnssec-unknown = The app could not check DNSSEC. Make sure it is off at your registrar before you change the name servers.
azworkspace-move-wait-old = The registry still shows the old name servers: { $servers }. This can take minutes, or a day or two.
azworkspace-move-wait-mixed = The registry shows old and new name servers: { $servers }. The change is on its way.
azworkspace-move-wait-other = The registry shows other name servers than the old ones and Cloudflare's: { $servers }. Check what you entered.
azworkspace-move-wait-new = The registry shows the Cloudflare name servers. Waiting for Cloudflare to say active.
azworkspace-move-wait-new-asked = The registry shows the Cloudflare name servers. Cloudflare was asked to check. Waiting for it to say active.
azworkspace-move-wait-active = Cloudflare looks after your DNS now.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-preflight = Look at the mail server
azworkspace-upgrade-step-hold = Pause incoming mail. Senders try again later.
azworkspace-upgrade-step-stop = Stop the mail server
azworkspace-upgrade-step-backup = Copy your mail and settings
azworkspace-upgrade-step-replace = Fetch the new version and check it
azworkspace-upgrade-step-start = Start the new version
azworkspace-upgrade-step-health = Check that everything works as before
azworkspace-upgrade-step-open = Let mail in again
azworkspace-upgrade-step-rollback = Go back to the old version
azworkspace-upgrade-differs-service = The mail server is not running. It says: { $state }.
azworkspace-upgrade-differs-ready = The mail server runs, but it is not ready. It answered { $code }.
azworkspace-upgrade-differs-port = The mail server does not answer on port { $port } any more.
azworkspace-upgrade-differs-domain = The domain { $domain } is gone from the mail server.
azworkspace-upgrade-differs-key = The signing key { $selector } is gone or has changed.
azworkspace-upgrade-differs-version = The mail server runs { $have }. It should run { $want }.
azworkspace-upgrade-differs-disk = The disk is { $percent } percent full.
azworkspace-upgrade-space = There is not enough room on the server. It needs { $need_mb } MB free and has { $free_mb } MB.
azworkspace-upgrade-stop = The mail server did not stop.
azworkspace-upgrade-backup-count = The copy of your mail is not complete.
azworkspace-upgrade-no-old-program = The old version is not on the server any more. Your copy is kept.
azworkspace-upgrade-step-failed = The step { $step } failed with the code { $code }. { $detail }
azworkspace-upgrade-unfinished = An earlier upgrade was not finished. Continue it or go back first.
azworkspace-upgrade-no-install = We cannot tell which version of the mail server runs here.
azworkspace-upgrade-same = The mail server already runs { $version }.
azworkspace-upgrade-unhealthy = The mail server does not work right now. Fix that before you upgrade.
azworkspace-upgrade-nothing-to-continue = No upgrade is waiting.
azworkspace-upgrade-marker-unreadable = The note about the unfinished upgrade cannot be read.
azworkspace-upgrade-interrupted = The way back was interrupted.
azworkspace-upgrade-by-user = You went back.
azworkspace-upgrade-done = Your mail server runs { $release } now.
azworkspace-upgrade-backup-kept = Your copy from before is in { $backup }.
azworkspace-upgrade-rolled-back = The upgrade did not work. The old version { $version } runs again, with your mail as it was.
azworkspace-upgrade-kept-data = The data of the failed try is in { $kept }.
azworkspace-upgrade-rollback-failed = The old version could not be put back. Incoming mail stays paused. Do not delete anything on the server.
azworkspace-key-store-failed = The key store of this computer did not accept the key { $name }. Unlock it and try again.
azworkspace-key-store-missing = The key { $name } is not in the key store of this computer. Add the key again.
azworkspace-ssh-agent-unavailable = This computer cannot keep the key in memory for ssh: there is no ssh-agent. The app uses its own connection instead.
azworkspace-ssh-key-paste-needs-store = A pasted key is kept in the key store of this computer. Use the paste field of the key page.
azworkspace-test-mail-ok = A test mail to { $address } arrived and was read back ({ $seconds } seconds).
azworkspace-test-mail-late = The server took the test mail to { $address }, but it did not arrive within { $seconds } seconds. Try again in a minute.
azworkspace-test-mail-not-sent = The server did not take the test mail to { $address }.
azworkspace-test-mail-address-bad = { $address } cannot be used for a test mail.
azworkspace-test-mail-running = Sending a test mail to this mailbox. The result shows here.

# Follow-up lane: other providers' DNS with a pasted key (WS-27)
azworkspace-prov-field-api-key = API key
azworkspace-prov-field-secret-key = Secret key
azworkspace-prov-field-token = Access token
azworkspace-prov-field-app-key = Application key
azworkspace-prov-field-app-secret = Application secret
azworkspace-prov-field-consumer-key = Consumer key
azworkspace-prov-field-region = Region (eu, ca or us)
azworkspace-prov-help-porkbun = In your { $provider } account, open API Access and make a key. Then switch on API access for this domain.
azworkspace-prov-help-gandi = In your { $provider } account, make a Personal Access Token. It must be allowed to see and change DNS records.
azworkspace-prov-help-hetzner = In the { $provider } Console, open the project that holds your domain and make an API token that may read and write.
azworkspace-prov-help-godaddy = In the { $provider } developer dashboard, make a Personal Access Token that may change DNS records.
azworkspace-prov-help-epik = In your { $provider } account, open the API settings and make a key. If { $provider } asks for allowed addresses, add the address of this computer.
azworkspace-prov-help-hostinger = In your { $provider } account, open the API settings and make a token.
azworkspace-prov-help-ovh = In your { $provider } account, make an application and a consumer key that may change the DNS of this domain.
azworkspace-prov-help-ionos = In the { $provider } developer portal, make an API key for the DNS service. Paste it as it is, with the dot in the middle.
azworkspace-prov-hint-porkbun = Check both keys. Check that API access is on for this domain in { $provider }.
azworkspace-prov-hint-gandi = Check that the token may see and change DNS records.
azworkspace-prov-hint-hetzner = Check that the token is from the project that holds this domain, and that it may write.
azworkspace-prov-hint-godaddy = Check that the token may change DNS records for this domain.
azworkspace-prov-hint-epik = Check the key. Check that the address of this computer is allowed in the API settings.
azworkspace-prov-hint-hostinger = Check that the token is still valid.
azworkspace-prov-hint-ovh = Check all values. Check that the consumer key may change the DNS of this domain.
azworkspace-prov-hint-ionos = Check the key. Check that the DNS service is on for your account.
azworkspace-prov-key-denied = { $provider } did not accept the key.
azworkspace-prov-rate-limited = { $provider } asks us to wait { $seconds } seconds. Try again then.
azworkspace-prov-error = { $provider } said no: { $message }
azworkspace-prov-unreachable = { $provider } cannot be reached. Check your connection.
azworkspace-prov-url-refused = The address of { $provider } is not allowed. Only https is.
azworkspace-prov-no-zone = { $provider } does not list { $domain } in this account.
azworkspace-prov-too-many = { $provider } would need { $count } changes. The app makes up to { $max } at once.
azworkspace-prov-partial = { $done } of { $total } records were written before { $provider } stopped: { $why } Run it again to finish. Nothing is written twice.
azworkspace-prov-key-missing = The field { $field } is empty.
azworkspace-prov-key-invalid = The field { $field } is not a key. Paste it again.
azworkspace-prov-keyring = The key could not be kept in the key store of this computer.
azworkspace-prov-key-unreadable = The saved key for { $provider } cannot be read. Paste it again.
azworkspace-prov-name-refused = A name in this domain has a character that cannot go into the address of the call.
azworkspace-prov-delegated = The name servers of { $domain } are not those of { $provider }. The records were saved there, but nothing changes until the domain uses the name servers of { $provider }.

## The People section
azworkspace-section-people = People
azworkspace-view-people = People
azworkspace-view-groups = Groups
azworkspace-view-permissions = Permissions
azworkspace-date = { $day } { $month }
azworkspace-month-1 = Jan
azworkspace-month-2 = Feb
azworkspace-month-3 = Mar
azworkspace-month-4 = Apr
azworkspace-month-5 = May
azworkspace-month-6 = Jun
azworkspace-month-7 = Jul
azworkspace-month-8 = Aug
azworkspace-month-9 = Sep
azworkspace-month-10 = Oct
azworkspace-month-11 = Nov
azworkspace-month-12 = Dec
azworkspace-people-empty = Nobody yet. Add the first person with the button above.
azworkspace-people-no-groups = No group
azworkspace-people-role = Role
azworkspace-people-groups = Groups
azworkspace-people-none-open = Choose a person.
azworkspace-people-may-do = What the role { $role } allows
azworkspace-people-role-ask = Change the role of { $name } to { $role }?
azworkspace-people-role-gains = They may then: { $list }.
azworkspace-people-role-loses = They may no longer: { $list }.
azworkspace-people-role-same = Nothing changes in what they may do.
azworkspace-people-role-confirm = Yes, change it
azworkspace-people-role-cancel = No
azworkspace-people-remove = Remove this person
azworkspace-people-removed = { $name } was removed.
azworkspace-people-act-read = Read the shared files and mail
azworkspace-people-act-write = Write shared files
azworkspace-people-act-people = Add and remove people
azworkspace-people-act-servers = Change servers and domains
azworkspace-people-act-owners = Name owners
azworkspace-permissions-workspace = In the workspace
azworkspace-permissions-group = In a group
azworkspace-permissions-read-only = read only
azworkspace-permissions-group-admin = Group admin
azworkspace-permissions-group-owner = Group owner
azworkspace-permissions-workspace-admin = Admin of the workspace
azworkspace-permissions-note-1 = A group admin acts in the group and in every group inside it. Not above it and not beside it.
azworkspace-permissions-note-2 = A guest never acts.
azworkspace-permissions-note-3 = A team or a project takes any person.
azworkspace-permissions-note-4 = A department takes people who are in no group yet, or who are in its own part of the company.
azworkspace-groups-everyone-name = Everyone
azworkspace-groups-everyone-note = everyone who is not a guest
azworkspace-groups-everyone-lead = Everyone holds every person who is not a guest. It cannot be changed.
azworkspace-groups-count = { $count ->
    [one] One group
   *[other] { $count } groups
}
azworkspace-groups-counts-once = a person counts once
azworkspace-groups-fold = Fold the group
azworkspace-groups-unfold = Open the group
azworkspace-groups-ends = Ends { $date }
azworkspace-groups-end-none = No end day
azworkspace-groups-end-30 = In 30 days
azworkspace-groups-end-90 = In 90 days
azworkspace-groups-end-365 = In a year
azworkspace-groups-end-clear = No end day
azworkspace-groups-new = New group
azworkspace-groups-none-yet = No group yet. Make the first one with New group.
azworkspace-groups-none-open = Choose a group.
azworkspace-groups-add-person = Add person
azworkspace-groups-add-group = Add group inside
azworkspace-groups-rename = Rename
azworkspace-groups-move = Move
azworkspace-groups-archive = Archive
azworkspace-groups-restore = Restore
azworkspace-groups-members = Members ({ $count })
azworkspace-groups-inside = Groups inside
azworkspace-groups-no-members = Nobody in this group yet.
azworkspace-groups-via = via { $group }
azworkspace-groups-added = added by { $by }, { $date }
azworkspace-groups-until-date = until { $date }
azworkspace-groups-change = Change
azworkspace-groups-remove = Remove
azworkspace-groups-rules-title = Rules that hold here
azworkspace-groups-rules-rule = Rule
azworkspace-groups-rules-holds = Holds now
azworkspace-groups-rules-from = Comes from
azworkspace-groups-source-workspace = Workspace
azworkspace-groups-held-back = held back
azworkspace-groups-stricter = stricter
azworkspace-groups-held-count = { $count } held back
azworkspace-groups-held-note = A rule of this group is looser than the group above allows. It stays saved and is held back.
azworkspace-groups-note-rules = A group can make a rule stricter, never looser. A looser value under a stricter one stays saved and is held back.
azworkspace-groups-note-up = Membership goes up: a person in a group inside is also in the groups above. Rights go down: an admin of a group acts on every group inside it.
azworkspace-groups-rules-edit = Edit rules
azworkspace-groups-rules-in = Rules in { $group }
azworkspace-groups-rules-edit-lead = Choose a value only where this group should be stricter. Not set means the group above decides.
azworkspace-groups-rules-above = Holds above: { $value }
azworkspace-groups-rule-unset = Not set
azworkspace-groups-rule-looser = Looser than the group above allows. It cannot be saved.
azworkspace-groups-rules-clear = Clear all
azworkspace-groups-rules-save = Save the rules
azworkspace-groups-back = Back
azworkspace-groups-cancel = Cancel
azworkspace-groups-sheet-group = Group
azworkspace-groups-sheet-person = Person
azworkspace-groups-sheet-add = Add a person
azworkspace-groups-sheet-new = New group
azworkspace-groups-sheet-rename = Rename the group
azworkspace-groups-sheet-move = Move the group
azworkspace-groups-sheet-rules = Rules of the group
azworkspace-groups-sheet-offboard = Remove a person
azworkspace-groups-add-title = Add a person to { $group }
azworkspace-groups-add-search = Person
azworkspace-groups-add-search-placeholder = Name or address, then Enter
azworkspace-groups-add-already = already here: change the role below
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = Nobody matches.
azworkspace-groups-add-more = { $count } more. Type to narrow the list.
azworkspace-groups-add-role = Role in the group
azworkspace-groups-add-role-note = Naming an admin or an owner needs an owner of the group.
azworkspace-groups-until = Until
azworkspace-groups-until-none = No end day
azworkspace-groups-until-7 = 7 days
azworkspace-groups-until-30 = 30 days
azworkspace-groups-until-90 = 90 days
azworkspace-groups-until-365 = A year
azworkspace-groups-until-on = The person leaves the group on { $date }.
azworkspace-groups-add-go = Add person
azworkspace-groups-pick-person = Pick a person first.
azworkspace-groups-new-top = New group on the top level
azworkspace-groups-new-in = New group in { $group }
azworkspace-groups-rename-title = Rename { $group }
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Docs team
azworkspace-groups-kind = Kind
azworkspace-groups-kinds-note = A department and a team hold teams and projects. A project holds no group and may take guests.
azworkspace-groups-new-go = Make the group
azworkspace-groups-rename-go = Rename
azworkspace-groups-move-title = Move { $group }
azworkspace-groups-move-takes = The groups inside it, and the people in them, move with it.
azworkspace-groups-move-into = Move it into
azworkspace-groups-move-preview = { $count ->
    [one] This move loosens one rule inside the group.
   *[other] This move loosens { $count } rules inside the group.
}
azworkspace-groups-move-preview-line = { $group }: { $rule }
azworkspace-groups-move-preview-more = and { $count } more
azworkspace-groups-place-top = Top level
azworkspace-groups-place-top-note = only admins of the workspace
azworkspace-groups-place-here = now here
azworkspace-groups-place-itself = a group cannot go into itself
azworkspace-groups-place-kind = does not take this kind
azworkspace-groups-place-project = a project holds no group
azworkspace-groups-move-go = Move
azworkspace-groups-pick-place = Pick the place first.
azworkspace-groups-offboard-title = Remove { $name }
azworkspace-groups-offboard-lead = The sheet lists every effect before it does anything.
azworkspace-groups-offboard-warning = This cannot be undone. The person can be invited again.
azworkspace-groups-offboard-go = Remove person
azworkspace-groups-handover-to = { $group }: { $person } takes over.
azworkspace-groups-handover-admins = { $group }: no owner above it, so the admins of the workspace take over.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = A workspace holds at most { $max } runners.
azworkspace-runners-not-allowed = Only admins and owners of the workspace may change the runners.
azworkspace-runners-not-a-runner = This server is not a runner.
azworkspace-runners-looks-like-value = This looks like a secret itself, not like its name. Type a name such as "Pages deploy key". The secret itself is never typed here.
azworkspace-runners-secret-name-empty = Give the secret a name.
azworkspace-runners-secret-exists = A secret named { $name } is already in the list.
azworkspace-runners-limit-secrets = The list holds at most { $max } secrets.
azworkspace-runners-limit-secrets-runner = A runner may see at most { $max } secrets.
azworkspace-runners-unknown-secret = This secret is not in the list.
azworkspace-runners-secret-removed = { $count ->
    [one] The secret was taken away from one runner.
   *[other] The secret was taken away from { $count } runners.
}
azworkspace-runners-agent-name-empty = Give the agent a name.
azworkspace-runners-agent-exists = An agent named { $name } is already in the list.
azworkspace-runners-limit-agents = The list holds at most { $max } agents.
azworkspace-runners-unknown-agent = This agent is not in the list.
azworkspace-runners-agent-unconfirmed = Confirm the agent first. It may send runs to a runner only after an admin has looked at it.
azworkspace-runners-compute-confirm = Say first that you understand what this does.
azworkspace-runners-compute-check-failed = The last check of this runner found a problem. Fix it before you turn this on.
azworkspace-runners-heal = { $count ->
    [one] One entry of the runner settings did not fit any more and was dropped.
   *[other] { $count } entries of the runner settings did not fit any more and were dropped.
}
azworkspace-runners-state-ok = In order
azworkspace-runners-state-unknown = Not checked yet
azworkspace-runners-duty-build = Builds the programs
azworkspace-runners-duty-test = Runs the tests
azworkspace-runners-sign-failed = The settings could not be signed. Reason: { $why }.
azworkspace-runners-settings-bad = This settings file is not one this app can read.
azworkspace-runners-settings-too-big = The settings file is larger than { $max } bytes.
azworkspace-runners-settings-too-new = This settings file has layout { $version }. This app reads up to layout { $newest }.
azworkspace-runners-settings-unverified = The signature of the settings could not be checked. Reason: { $why }.
azworkspace-runners-settings-changed = The settings changed after they were signed. Sign them again.
azworkspace-runners-job-unknown-runner = This runner is not in the signed settings.
azworkspace-runners-job-no-build = This runner may not build.
azworkspace-runners-job-no-test = This runner may not run tests.
azworkspace-runners-job-compute-off = This runner does not take part in confidential compute.
azworkspace-runners-job-compute-secret = A confidential compute job may not ask for a secret.
azworkspace-runners-job-offload = This runner takes no heavy runs from the team's computers.
azworkspace-runners-job-agent = The agent { $name } may not send runs to this runner.
azworkspace-runners-job-secret = This runner may not see the secret { $name }.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = Runners
azworkspace-view-runners = Runners
azworkspace-view-secrets = Secrets
azworkspace-view-agents = Agents
azworkspace-view-compute = Compute
azworkspace-server-role = What is it for?
azworkspace-server-role-note-mail = A mail server keeps the mail of your people.
azworkspace-server-role-note-pages = A web pages server shows your web pages to the world.
azworkspace-server-role-note-runner = A runner builds and tests your programs by itself.
azworkspace-runners-add = Add a runner
azworkspace-runners-intro = A runner is a computer that builds and tests your programs while you do something else. It sees only what you allow here.
azworkspace-runners-empty = No runner yet. Add a computer as a runner with the button above.
azworkspace-runners-tag-build = Builds
azworkspace-runners-tag-test = Tests
azworkspace-runners-tag-compute = Compute on
azworkspace-runners-count-secrets = { $count ->
    [one] 1 secret
   *[other] { $count } secrets
}
azworkspace-runners-count-agents = { $count ->
    [one] 1 agent
   *[other] { $count } agents
}
azworkspace-runners-none-open = No runner is open.
azworkspace-runners-sheet-runner = Runner
azworkspace-runners-detail-may = What it may do
azworkspace-runners-offload = Computers of your team may hand heavy runs to this runner
azworkspace-runners-offload-note = Off until you turn it on. A team computer then hands this runner the runs that are too heavy for it.
azworkspace-runners-secrets-title = Secrets it may see
azworkspace-runners-secrets-note = Only the names are listed. A secret goes to a runner for one job, and only to a runner that may see it.
azworkspace-runners-secrets-none = No secret names yet.
azworkspace-runners-agents-title = Agents that may send runs here
azworkspace-runners-agents-none = No agents yet.
azworkspace-runners-agent-waiting = Not confirmed yet
azworkspace-runners-compute-line-off = Confidential compute is off for this runner.
azworkspace-runners-compute-line-idle = Confidential compute is on for this runner, only while it is idle.
azworkspace-runners-compute-line-always = Confidential compute is on for this runner, also while it works.
azworkspace-secrets-add = Add a secret name
azworkspace-secrets-intro = Only the name of a secret is kept here. The secret itself stays where you keep it. It goes to a runner for one job, and only to a runner that may see it.
azworkspace-secrets-empty = No secret names yet.
azworkspace-secrets-seen-by = Seen by: { $runners }
azworkspace-secrets-seen-by-none = No runner sees it.
azworkspace-secrets-rename = Rename
azworkspace-secrets-remove = Remove
azworkspace-secrets-sheet-new = New secret name
azworkspace-secrets-sheet-rename = Rename the secret
azworkspace-secrets-sheet-remove = Remove the secret name
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = Pages deploy key
azworkspace-secrets-name-note = Type only the name. Never type the secret itself.
azworkspace-secrets-add-go = Add the name
azworkspace-secrets-rename-go = Rename
azworkspace-secrets-remove-title = Remove { $name }?
azworkspace-secrets-remove-lead = The name is taken out of the list and away from every runner. The secret itself stays where it is.
azworkspace-secrets-remove-go = Remove the name
azworkspace-agents-add = Add an agent
azworkspace-agents-intro = An agent is a program that sends runs to your runners for you. It may send runs to a runner only after you confirmed it and allowed it there.
azworkspace-agents-empty = No agents yet.
azworkspace-agents-confirmed = Confirmed
azworkspace-agents-waiting = Waiting for you
azworkspace-agents-sends-to = Sends runs to: { $runners }
azworkspace-agents-sends-to-none = Sends runs to no runner.
azworkspace-agents-confirm = Confirm
azworkspace-agents-remove = Remove
azworkspace-agents-sheet-new = New agent
azworkspace-agents-sheet-remove = Remove the agent
azworkspace-agents-name = Name
azworkspace-agents-name-placeholder = Docs agent
azworkspace-agents-new-note = A new agent waits until you confirm it.
azworkspace-agents-add-go = Add the agent
azworkspace-agents-remove-title = Remove { $name }?
azworkspace-agents-remove-lead = The agent is taken out of the list and away from every runner.
azworkspace-agents-remove-go = Remove the agent
azworkspace-compute-title = Confidential compute
azworkspace-compute-what-1 = A runner that takes part may be given sealed jobs from other teams while it has nothing to do.
azworkspace-compute-what-2 = You cannot read what such a job holds. The job cannot read your files or your secrets.
azworkspace-compute-what-3 = It uses the processor and the memory of the runner. You can turn it off at any time.
azworkspace-compute-note = The app only records your choice. No runner takes a sealed job yet.
azworkspace-compute-empty = No runner yet. Add one on the Runners tab.
azworkspace-compute-off = Off
azworkspace-compute-on = On
azworkspace-compute-on-since = On since { $date }
azworkspace-compute-idle-only = Only while the runner is idle
azworkspace-compute-turn-on = Turn on
azworkspace-compute-turn-off = Turn off
azworkspace-compute-sheet-title = Turn on confidential compute
azworkspace-compute-sheet-lead = { $runner } may then be given sealed jobs from other teams.
azworkspace-compute-understand = I understand what this means.
azworkspace-compute-go = Turn on
azworkspace-groups-unnamed = A group with no name

# Follow-up lane: Epik as a registrar (WS-27)
azworkspace-epik-confirm = This takes { $price } { $currency } from the balance of your Epik account for one year. You cannot undo it. Epik does not refund it.
azworkspace-epik-balance-low = The balance of your Epik account is { $balance } { $currency }, and { $name } costs { $price } { $currency }. Nothing was bought. Add money in your Epik account first. Azlin does not take payments.
azworkspace-epik-balance-unreadable = Azlin cannot read the balance of your Epik account. Nothing was bought.
azworkspace-epik-premium-api = { $name } is a premium name. Epik does not sell premium names through its API. Open the Epik page.
azworkspace-epik-currency = Epik quotes the price in { $currency }, but your limit is in { $cap_currency }. Nothing was bought.
azworkspace-epik-pending = A purchase of { $name } is still open. Look at your Epik account first.
azworkspace-epik-unknown = We do not know yet if the purchase of { $name } went through. Look at your Epik account.
azworkspace-epik-refused = Epik did not take the order for { $name }: { $message } Nothing was bought.
azworkspace-epik-state-progress = Epik is registering { $name }.
azworkspace-epik-state-failed = Epik could not register { $name }: { $message }
azworkspace-epik-state-unknown = Epik has no answer for { $name }.
azworkspace-epik-answer-unreadable = Epik sent an answer that Azlin cannot read.
azworkspace-epik-poll-timeout = Epik is still working on { $name }. Azlin looks again when you open it.
azworkspace-epik-verdict-no = Epik does not sell this ending.

# Follow-up lane: get a domain, buy a name at Cloudflare or Epik (WS-23)
azworkspace-buy-start-title = Get a domain
azworkspace-buy-start-lead = Type the name you want. Azlin asks the registry first. If the name is free, you can buy it here.
azworkspace-buy-title = Buy { $name }
azworkspace-buy-lead = Pick who sells { $name }. You see the price and confirm before anything is bought.
azworkspace-buy-key-looking = Azlin looks for your key.
azworkspace-buy-key-kept = Azlin has your key for { $seller }.
azworkspace-buy-check = Ask for the price
azworkspace-buy-key-forget = Forget the key
azworkspace-buy-dns-only = The key for { $seller } cannot register domains. It can only change DNS lines. Make a new key that may register domains.
azworkspace-buy-key-help-cloudflare = Make a key in your Cloudflare account that may register domains. Your payment method at Cloudflare pays for the name.
azworkspace-buy-key-help-epik = Paste the API key of your Epik account. Epik takes the price from the balance of that account.
azworkspace-buy-key-field = Key
azworkspace-buy-key-placeholder = Paste the key here
azworkspace-buy-key-save = Check and keep the key
azworkspace-buy-key-note = Azlin keeps the key in the key store of this computer. It is never written to a file.
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } for the first year
azworkspace-buy-review = Review the purchase
azworkspace-buy-open-seller = Open { $seller }
azworkspace-buy-sending-lead = The order is on its way. Azlin never sends it a second time.
azworkspace-buy-waiting-title = { $name } is being registered
azworkspace-buy-waiting-note = Azlin only looks. It does not buy again. This can take a few minutes.
azworkspace-buy-look-now = Look now
azworkspace-buy-open-title = The purchase of { $name } is not finished
azworkspace-buy-unknown-title = Did the purchase of { $name } go through?
azworkspace-buy-unknown-lead = Azlin does not know yet if { $name } was bought at { $seller }.
azworkspace-buy-unknown-note = Azlin never buys the same name twice. Look at your account at the seller. Then press Look again.
azworkspace-buy-look-again = Look again
azworkspace-buy-dismiss = It did not go through
azworkspace-buy-receipt-title = { $name } is yours
azworkspace-buy-label-name = Name
azworkspace-buy-label-paid = Paid
azworkspace-buy-label-bought = Bought on
azworkspace-buy-label-expires = Runs until
azworkspace-buy-label-seller = Seller
azworkspace-buy-label-price = Price
azworkspace-buy-label-period = Period
azworkspace-buy-label-charged = Charged to
azworkspace-buy-paid = { $price } { $currency }
azworkspace-buy-use = Use { $name } in the workspace
azworkspace-buy-close = Close
azworkspace-buy-confirm-title = Confirm the purchase
azworkspace-buy-charged-cloudflare = The payment method of your Cloudflare account
azworkspace-buy-charged-epik = The balance of your Epik account
azworkspace-buy-premium-line = This is a premium name. It costs far more than a normal name.
azworkspace-buy-caps = Azlin stops a purchase of more than { $one } { $currency }, and of more than { $day } { $currency } in one day.
azworkspace-buy-period = { $years ->
    [one] { $years } year
   *[other] { $years } years
}
azworkspace-buy-not-allowed = Your role may not buy a domain.
azworkspace-buy-open = The purchase of { $name } at { $seller } is not finished. Look at it first. Nothing new is bought.
azworkspace-buy-sending = An order is on its way. Wait for its answer.
azworkspace-buy-mismatch = The words on the screen do not match the order for { $name }. Nothing was bought.
azworkspace-buy-gone = { $name } is not for sale any more. Nothing was bought.
azworkspace-buy-gone-sheet = This purchase is not open any more.
azworkspace-buy-key-shape = The key looks wrong. It is one line with no spaces.
azworkspace-buy-key-forgotten = Azlin forgot the key for { $seller }.
azworkspace-buy-keyring = The key store of this computer did not keep the key for { $seller }. Azlin holds it until you close the app.
azworkspace-buy-no-key = There is no key for { $seller } yet. Paste one first.
azworkspace-buy-no-account = This key sees no Cloudflare account.
azworkspace-buy-many-accounts = This key sees more than one Cloudflare account. Azlin does not guess which one pays. Make a key for one account.
azworkspace-buy-no-answer = The seller sent no answer for { $name }. Nothing was bought.
azworkspace-buy-busy-key = Azlin checks the key.
azworkspace-buy-busy-look = Azlin looks at the account.
azworkspace-buy-busy-check = Azlin asks for the price.
azworkspace-buy-busy-buy = Azlin sends the order.
azworkspace-buy-bought = Bought { $name } at { $seller }.
azworkspace-buy-price-changed = The price of { $name } is now { $price } { $currency }. Nothing was bought. Read it again and confirm.
azworkspace-buy-dismissed = The purchase is closed. Nothing was bought.
azworkspace-buy-dismiss-none = Nothing was closed. A purchase that the seller works on stays open.
azworkspace-buy-seller-unknown = your registrar
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } runs out in 1 day, on { $date }. Renew it at { $seller }.
   *[other] { $name } runs out in { $days } days, on { $date }. Renew it at { $seller }.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } runs out today, { $date }. Renew it at { $seller } now.
    [one] { $name } runs out in 1 day, on { $date }. Renew it at { $seller } now.
   *[other] { $name } runs out in { $days } days, on { $date }. Renew it at { $seller } now.
}
azworkspace-buy-expired = { $name } ran out on { $date }. Renew it at { $seller } before someone else takes it.
azworkspace-buy-limits-title = Spending limits
azworkspace-buy-limits-lead = Azlin stops a purchase above these limits. They are in { $currency }. They protect you from a typing mistake.
azworkspace-buy-limit-one = Most for one name
azworkspace-buy-limit-day = Most in one day
azworkspace-buy-limit-placeholder = 50.00
azworkspace-buy-limits-save = Save the limits
azworkspace-buy-limits-saved = The limits are saved.
azworkspace-buy-limits-unreadable = The file of your limits cannot be read. The standard limits are in force.
azworkspace-buy-limits-write = The limits cannot be saved. They stay as they were.
azworkspace-buy-limit-shape = A limit is a number, like 50 or 49.90.
azworkspace-buy-busy-limits = Azlin saves the limits.

# Follow-up lane: the slips of the checklist path, named under a row (WS-27)
azworkspace-adv-hint-doubled-name = A line of this type is at { $found }. Your provider added the domain to the name for you. Enter only { $name } in the name field.
azworkspace-adv-hint-alias-in-the-way = { $name } is an alias of { $target }. An alias shares its name with no other line. Remove the alias or use another name.
azworkspace-adv-hint-proxied = Cloudflare answers for { $name }, not your server. Switch the cloud of this line to grey (DNS only).
azworkspace-adv-hint-quotes = The value of { $name } has quote marks in it. Your provider adds them by itself. Remove the quote marks you typed.
azworkspace-adv-hint-missing-dot = The host of this line needs a dot at the end: { $host } Without it, the domain is added a second time.

# Follow-up lane: "Continue with Cloudflare" (WS-25)
azworkspace-cfsign-not-set-up = Continue with Cloudflare is not set up yet. Use a key instead.
azworkspace-cfsign-setup-invalid = The sign-in settings are not valid: { $field }.
azworkspace-cfsign-random-failed = Azlin could not make a safe random number. Nothing was started.
azworkspace-cfsign-redirect = The answer did not come back to Azlin. Nothing was signed in.
azworkspace-cfsign-denied = You said no at Cloudflare. Nothing was signed in.
azworkspace-cfsign-error = Cloudflare stopped the sign-in: { $reason }
azworkspace-cfsign-state = The answer does not belong to this sign-in. Nothing was signed in. Try again.
azworkspace-cfsign-no-code = Cloudflare sent no code. Nothing was signed in.
azworkspace-cfsign-code-refused = Cloudflare did not accept the sign-in. Try again.
azworkspace-cfsign-unreachable = Azlin cannot reach Cloudflare. Check your connection and try again.
azworkspace-cfsign-answer-unreadable = Cloudflare sent an answer that Azlin cannot read.
azworkspace-cfsign-not-signed-in = You are not signed in at Cloudflare.
azworkspace-cfsign-expired = Your Cloudflare sign-in has ended. Sign in again.
azworkspace-cfsign-no-refresh = Cloudflare did not offer to keep you signed in. Azlin uses the sign-in for this session only.
azworkspace-cfsign-keyring = Azlin cannot keep the sign-in in the key store.
azworkspace-cfsign-stored-unreadable = The saved Cloudflare sign-in cannot be read. Sign in again.
azworkspace-cfsign-revoke-failed = Azlin could not tell Cloudflare to end the sign-in. Try again, or remove Azlin in your Cloudflare account.

# Getting a server at the user's own provider account: the order, the guided path, the facts before the order
azworkspace-vm-account-buyvm = BuyVM wants a home address and an order from your own home connection. Staff set the server up by hand. A new account can wait up to 24 hours.
azworkspace-vm-account-digitalocean = { $provider } takes cards and PayPal. Prepaid and virtual cards are not accepted. A new account can be held for a check.
azworkspace-vm-account-hetzner = { $provider } may ask for a copy of an ID, or a payment by card, before the first order.
azworkspace-vm-account-linode = { $provider } wants a phone number for a text message code, and a card or PayPal. A few new accounts are checked by hand.
azworkspace-vm-account-vultr = { $provider } takes cards, PayPal and some other ways to pay. A new account can be held for up to a day for a check.
azworkspace-vm-answer-unreadable = { $provider } sent an answer that Azlin cannot read (status { $status }).
azworkspace-vm-broken = { $provider } says the server { $name } is in the state "{ $why }". Look at your account there. You can delete the server in Azlin.
azworkspace-vm-cap-changed = The limit was { $was } { $currency }. It is now { $now } { $currency }.
azworkspace-vm-cap-currency-bad = "{ $currency }" is not a currency.
azworkspace-vm-cap-none = There is no spending limit for { $currency }. Set one in the settings. Nothing was ordered.
azworkspace-vm-cap-too-many = Azlin keeps limits for { $max } currencies at most.
azworkspace-vm-confirm = This starts a bill at your { $provider } account. Server: { $size }, { $system }, in { $place }. Price: { $price } { $currency } a month. The bill runs until you delete the server. Azlin takes no money. { $provider } charges you.
azworkspace-vm-confirm-mismatch = What is on the screen is not what you would order. Nothing was ordered at { $provider }. Look at the offer again.
azworkspace-vm-confirm-tax = This starts a bill at your { $provider } account. Server: { $size }, { $system }, in { $place }. Price: { $price } { $currency } a month, without tax. { $provider } adds the tax. The bill runs until you delete the server. Azlin takes no money. { $provider } charges you.
azworkspace-vm-delete-confirm = This deletes the server { $name } ({ $address }) at { $provider }. Everything on it is lost. You cannot undo it.
azworkspace-vm-delete-no-server = Azlin has no server to delete for { $name }.
azworkspace-vm-delete-not-ours = { $name } is not a server that Azlin made. Azlin does not delete it.
azworkspace-vm-err-account-step = { $provider } wants something from your account first, such as a way to pay or a check. Open your account there.
azworkspace-vm-err-duplicate = { $provider } says this name or key is there already: { $message }
azworkspace-vm-err-invalid = { $provider } did not accept the request (status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } does not know what we asked for.
azworkspace-vm-err-other = { $provider } answered with status { $status }: { $message }
azworkspace-vm-err-permission = The token is good, but { $provider } does not let it do this. Make a new token with write rights.
azworkspace-vm-err-quota = Your { $provider } account has no room for another server. Ask { $provider } to raise the limit, or delete a server you do not use.
azworkspace-vm-err-rate = { $provider } asks us to wait { $seconds } seconds. Try again then.
azworkspace-vm-err-server = { $provider } had a problem on its side (status { $status }). It may or may not have done what we asked.
azworkspace-vm-err-token = { $provider } did not accept the token. Paste it again, or make a new one.
azworkspace-vm-err-unavailable = { $provider } cannot make this server now: { $message } Pick another size or place.
azworkspace-vm-gone = { $provider } knows no server { $name } any more.
azworkspace-vm-id-bad = The id of the server is not one that a provider hands out. Azlin did not use it.
azworkspace-vm-image-missing = { $provider } does not list { $image } now. Pick another system or another provider.
azworkspace-vm-ip-not-address = "{ $text }" is not an IP address. Paste the numbers only, for example 203.0.113.10.
azworkspace-vm-ip-private = { $address } cannot be a server on the internet ({ $kind }). Paste the public address from your provider.
azworkspace-vm-ip-too-long = That is too long for an address. The most is { $max } characters.
azworkspace-vm-ipv4-extra = { $provider } charges extra for the IPv4 address.
azworkspace-vm-ipv4-included = The IPv4 address is in the price.
azworkspace-vm-journal-unreadable = The list of your servers cannot be read. Nothing is ordered until you have looked at your provider account.
azworkspace-vm-journal-write = The list of your servers cannot be saved. Nothing was ordered.
azworkspace-vm-key-bad = The SSH key is not a valid public key. Nothing was ordered.
azworkspace-vm-order-button = Order for { $price } { $currency } a month
azworkspace-vm-order-gone = { $provider } does not offer this size in { $place } any more. Nothing was ordered.
azworkspace-vm-order-no-price = { $provider } gave no price. Nothing was ordered.
azworkspace-vm-order-open = The order of { $name } at { $provider } is still open. Look at it first. Nothing new was ordered.
azworkspace-vm-order-out-of-stock = { $provider } has no stock in { $place } now. Nothing was ordered.
azworkspace-vm-over-cap = { $price } { $currency } is more than your limit of { $cap } { $currency } for one server. Nothing was ordered. You can raise the limit in the settings.
azworkspace-vm-over-total = Your servers already cost { $committed } { $currency } a month. With { $price } { $currency } more you would pass your limit of { $cap } { $currency }. Nothing was ordered. You can raise the limit in the settings.
azworkspace-vm-poll-timeout = The server is still being made after { $minutes } minutes. Azlin looks again when you open it.
azworkspace-vm-port25-ask-form = Ask { $provider } support to open outgoing port 25. Say what it is for: a mail server for your own domain. Say that SPF, DKIM and DMARC are set.
azworkspace-vm-port25-ask-month = After one month and the first paid invoice, ask { $provider } to open ports 25 and 465. In the console, open your limits and ask for the change.
azworkspace-vm-port25-ask-never = { $provider } gives no way to open port 25. Send the mail through a relay on port 587, or use another provider.
azworkspace-vm-port25-ask-ticket = Open a ticket at { $provider } and say what the mail is for: your own domain, with SPF and DKIM, and a small volume. They decide each case.
azworkspace-vm-port25-form = { $provider } may close port 25 on a new account. Support opens it after a short form. Until then the server can receive mail but cannot send it.
azworkspace-vm-port25-month = { $provider } closes port 25 on new servers. It opens after one month of service and a paid first invoice, when you ask. Until then the server can receive mail but cannot send it.
azworkspace-vm-port25-never = { $provider } blocks the mail ports 25, 465 and 587 on every server and gives no way to lift it. This server cannot send mail by itself. It is fine for pages and runners.
azworkspace-vm-port25-ticket = { $provider } closes port 25 on new servers. You ask by support ticket, and they decide each case. Until then the server can receive mail but cannot send it.
azworkspace-vm-ptr-app = Azlin sets the reverse name of the address for you.
azworkspace-vm-ptr-fix-app = Azlin sets it when the server is ready. If it shows a problem, set the reverse name to your mail name in the { $provider } panel.
azworkspace-vm-ptr-fix-panel = Set it in the { $provider } panel. Open the server, open its network settings, and enter your mail name as the reverse name.
azworkspace-vm-ptr-fix-record = Add the address record of your mail name first. Then Azlin sets the reverse name. { $provider } wants the record before it takes the reverse name.
azworkspace-vm-ptr-fix-rename = Name the server in the { $provider } panel exactly like your mail name. { $provider } uses the server name as the reverse name.
azworkspace-vm-ptr-panel = You set the reverse name in the { $provider } panel. The check list shows where.
azworkspace-vm-ptr-record = Azlin sets the reverse name when the address record of your mail name is in place. { $provider } wants that first.
azworkspace-vm-ptr-rename = Azlin names the server after your mail name. { $provider } takes that as the reverse name.
azworkspace-vm-random-failed = The system gave no random numbers for the name of the server. Nothing was ordered.
azworkspace-vm-rdns-name-bad = That is not a name that can be a reverse name.
azworkspace-vm-rdns-no-server = The server has no address yet. The reverse name is set when it has one.
azworkspace-vm-scope-digitalocean = In your { $provider } account, make a token with custom scopes. Give it these: droplet create, read and delete, SSH key read and create, image read, regions read and sizes read.
azworkspace-vm-scope-hetzner = In the { $provider } Console, open a project and make an API token with Read and Write. The token belongs to that project only.
azworkspace-vm-scope-linode = In Cloud Manager, make a personal access token. Give it read and write for Linodes and for IPs, and nothing else.
azworkspace-vm-scope-none = This provider has no token. You order on its own page.
azworkspace-vm-scope-vultr = In your { $provider } account, open API and make a key. A { $provider } key has the rights of your whole account, so keep it safe. Azlin keeps it in the key store of this computer.
azworkspace-vm-tax-excluded = The price has no tax. The tax is added on your invoice.
azworkspace-vm-tax-included = The price has the tax in it.
azworkspace-vm-tax-unknown = The shop does not say if the price has tax.
azworkspace-vm-token-keyring = The token for { $provider } could not be kept in the key store of this computer. Paste it again next time.
azworkspace-vm-token-shape = That is not a token. A token has no spaces and is at most { $max } characters.
azworkspace-vm-unknown = We do not know yet if the order of { $name } went through at { $provider }. Look at your account there.
azworkspace-vm-unreachable = { $provider } cannot be reached. Check your connection.
azworkspace-vm-url-refused = The address of { $provider } is not allowed. Only https is.
azworkspace-vm-watch-blocked = The shop refused our look (status { $status }). Azlin waits longer before it looks again.
azworkspace-vm-watch-challenge = The shop asked for a check that a person is there. Azlin stops looking. Open the shop in your browser.
azworkspace-vm-watch-in-stock = { $name } in { $city } is in stock at { $price } USD a month. Open the order page now.
azworkspace-vm-watch-interval = Azlin looks at most once in { $min } minutes, to be polite to the shop.
azworkspace-vm-watch-layout = The order page of the shop looks different now. Azlin cannot read it. Open the shop in your browser.
azworkspace-vm-watch-status = The shop answered with status { $status }. Azlin waits and looks again.
azworkspace-vm-watch-unreachable = The shop cannot be reached. Azlin looks again later.

# Port 25 facts of the providers, the ticket text, the lights and the provider list of "Get a server"
azworkspace-vm-ask-account-age = A month of service first.
azworkspace-vm-ask-domains = The domain names the mail is sent from.
azworkspace-vm-ask-identity = A proof of who you are.
azworkspace-vm-ask-name = Your first and last name.
azworkspace-vm-ask-paid-invoice = The first invoice, paid.
azworkspace-vm-ask-payment = A proof of your payment method.
azworkspace-vm-ask-reverse-dns = A reverse name that matches your mail name.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM and DMARC set up for your domain.
azworkspace-vm-ask-use-case = What the mail is for.
azworkspace-vm-ask-volume = How much mail you expect.
azworkspace-vm-chan-in-smtp = Mail in (port 25)
azworkspace-vm-chan-in-ssh = SSH in (port 22)
azworkspace-vm-chan-in-web = Web in (ports 80 and 443)
azworkspace-vm-chan-out-465 = Mail to a relay (port 465)
azworkspace-vm-chan-out-587 = Mail to a relay (port 587)
azworkspace-vm-chan-out-https = HTTPS out (port 443)
azworkspace-vm-chan-out-smtp = Mail out (port 25)
azworkspace-vm-light-closed = Closed
azworkspace-vm-light-closed-at-first = Closed at first
azworkspace-vm-light-covers-mail-in = Port 25 in, and the web ports for the mail name.
azworkspace-vm-light-covers-mail-out = Port 25 out. Ports 587 and 465 are the way to a relay.
azworkspace-vm-light-covers-pages-in = The web ports 80 and 443 in.
azworkspace-vm-light-covers-pages-out = HTTPS out.
azworkspace-vm-light-covers-runner-in = SSH in.
azworkspace-vm-light-covers-runner-out = HTTPS out, to the code host and the registries.
azworkspace-vm-light-inbound = Inbound
azworkspace-vm-light-not-known = Not known
azworkspace-vm-light-open = Open
azworkspace-vm-light-outbound = Outbound
azworkspace-vm-light-source-both = Some paths were tried from your server on { $day }. For the rest this is the word of { $provider }.
azworkspace-vm-light-source-measured = Tried from your server on { $day }.
azworkspace-vm-light-source-provider = The word of { $provider }, read on its pages on { $day }.
azworkspace-vm-light-unverified = Not every fact here was read on a page of { $provider }. It may be wrong.
azworkspace-vm-light-why-closed = { $provider } keeps this closed and does not open it.
azworkspace-vm-light-why-closed-at-first = { $provider } has this closed on a new server. You can ask to open it.
azworkspace-vm-light-why-not-known = We could not find out how { $provider } handles this.
azworkspace-vm-light-why-open = { $provider } has this open on a new server.
azworkspace-vm-reach-blocked = Closed, and the provider does not open it
azworkspace-vm-reach-capped = Open, but capped too low for a mail server
azworkspace-vm-reach-closed-at-first = Closed at first, and it can be opened
azworkspace-vm-reach-disputed = The pages of the provider disagree
azworkspace-vm-reach-open = Open
azworkspace-vm-reach-relay-only = Open only to a relay with a login
azworkspace-vm-reach-unknown = Not known
azworkspace-vm-role-mail = Mail server
azworkspace-vm-role-pages = Pages server
azworkspace-vm-role-runner = Build runner
azworkspace-vm-ticket-domain-bad = That is not a domain name that a mail server can send from.
azworkspace-vm-ticket-name-cut = The name was cut to { $max } characters.
azworkspace-vm-ticket-need-name = { $provider } wants your first and last name in the request. Enter it first.
azworkspace-vm-ticket-none = { $provider } has no written request for this. Use the page it names.
azworkspace-vm-ticket-purpose-cut = The text was cut to { $max } characters.
azworkspace-vm-ticket-purpose-empty = Say in a few words what the server is for.
azworkspace-vm-ticket-volume-cut = The number of messages was lowered to { $max } a day. More than that is not a low volume.
azworkspace-vm-wait-days = Up to { $days } days.
azworkspace-vm-wait-hours = Up to { $hours } hours.
azworkspace-vm-wait-instant = At once.
azworkspace-vm-wait-month = After a month of service and a paid first invoice.
azworkspace-vm-wait-unstated = The provider does not say how long it takes.
azworkspace-vm-way-checkbox = After the identity check, you turn it on yourself in the { $provider } panel.
azworkspace-vm-way-not-at-all = { $provider } does not open this port.
azworkspace-vm-way-not-needed = Nothing to do. The port is open.
azworkspace-vm-way-panel-rule = Remove the rule that blocks it from the firewall in the { $provider } panel.
azworkspace-vm-way-phone = Call the customer service of { $provider }.
azworkspace-vm-way-ticket = Send a request to the support of { $provider }.
azworkspace-vm-way-unknown = We do not know yet how { $provider } opens it. Ask its support.
azworkspace-vm-way-wait-then-request = { $provider } opens it after a month of service and a paid first invoice. Then you send a request.
azworkspace-vm-orderway-api = Azlin orders the server for you, after you confirm.
azworkspace-vm-orderway-facts = Azlin does not order here. You see what the network allows, to compare.
azworkspace-vm-orderway-guided = You order on the page of the provider. Azlin waits for the server to appear.
azworkspace-vm-stock-in = In stock
azworkspace-vm-stock-none = Not ordered from Azlin
azworkspace-vm-stock-out = Out of stock
azworkspace-vm-stock-unknown = Stock not told
azworkspace-vm-ask-spf = An SPF record for your domain.
# Outgoing mail through a relay (WS-29)
azworkspace-relay-plain-truth = A relay sends your mail for you. It sees every message you send, while the message passes through. It costs money. It has its own signup and its own rules for new senders. Without a relay, your server sends the mail directly.
azworkspace-relay-setup-invalid = The relay settings are not valid: { $field }.
azworkspace-relay-too-many = You can set up { $max } relays at most.
azworkspace-relay-settings-unreadable = The relay settings cannot be read. Nothing was changed.
azworkspace-relay-secret-invalid = The key or password of the relay is empty, too long or has a line break in it. Paste it again.
azworkspace-relay-keyring = Azlin cannot keep the relay key in the key store of this computer.
azworkspace-relay-secret-unreadable = The saved relay key cannot be read. Paste it again.
azworkspace-relay-check-rdns-not-needed = The reverse name of your server does not matter now. { $host } sends your mail, and its own addresses are known.
azworkspace-relay-check-spf-ok = Your SPF record names { $name }: { $include }.
azworkspace-relay-check-spf-missing = Your SPF record does not name { $name } yet. Add { $include } to it. Without it, some mail servers may doubt your mail.
azworkspace-relay-check-spf-none = { $name } does not ask for a change in your SPF record.
azworkspace-relay-check-spf-own = Ask the people who run your relay ({ $name }) whether your SPF record needs an include for it.
azworkspace-relay-get-ses = In the Amazon SES console, open SMTP settings and make SMTP credentials. They are not your AWS access keys. Each region has its own.
azworkspace-relay-get-mailgun = In Mailgun, open Sending, then Domain settings, then SMTP credentials. Each sending domain has its own.
azworkspace-relay-get-postmark = In Postmark, open your server and its settings, and turn on SMTP. The server token is the user name and the password.
azworkspace-relay-get-sendgrid = In SendGrid, make an API key that may send mail. The user name is always apikey. The key is the password.
azworkspace-relay-get-brevo = In Brevo, open SMTP and API, then SMTP. Use the login shown there and make an SMTP key. An API key does not work here.
azworkspace-relay-get-mailjet = In Mailjet, open the SMTP settings of your account. The API key is the user name. The secret key is the password.
azworkspace-relay-get-smtp2go = In SMTP2GO, make an SMTP user in your account. Use its name and its password here.
azworkspace-relay-get-resend = In Resend, make an API key. The user name is always resend. The key is the password.
azworkspace-relay-probe-ready = { $host } on port { $port } answered, protects the connection and accepted your login. No mail was sent.
azworkspace-relay-probe-blocked = Your server cannot reach { $host } on port { $port }. Your hosting company may keep this port closed. Try port 2525 or 465, or ask the relay for another port.
azworkspace-relay-probe-not-smtp = Something answered at { $host } on port { $port }, but it is not a mail server. Check the host and the port.
azworkspace-relay-probe-no-tls = { $host } does not offer to protect the connection on port { $port }. Azlin sends nothing in the clear. Try another port.
azworkspace-relay-probe-tls-failed = The protected connection to { $host } on port { $port } did not work, or its certificate is not good. Azlin sends nothing then.
azworkspace-relay-probe-wrong-password = { $host } refused the login. Check the user name and paste the key or password again.
azworkspace-relay-probe-try-later = { $host } is busy right now. Try again in a few minutes.
azworkspace-relay-probe-no-login = { $host } on port { $port } does not offer a login. Check the port.
azworkspace-relay-probe-unclear = Azlin could not read the answer of { $host }. Try again.
azworkspace-relay-reply-delay = The relay delays your mail (code { $code }). It tries again by itself. New senders are often slowed down at first.
azworkspace-relay-reply-login = The relay does not accept the login (code { $code }). Paste the key or password again.
azworkspace-relay-reply-sender = The relay does not accept this sender yet (code { $code }). Confirm your domain or your address at the relay first.
azworkspace-relay-reply-refused = The relay refused a message (code { $code }). Look at the page of the relay for this code.
azworkspace-relay-reply-unknown = The relay answered with code { $code }. Azlin does not know this answer.
azworkspace-rep-dnsbl-terms = The free block lists are made for light use. A company that sends a lot of mail may need the paid service of a list.
azworkspace-rep-dnsbl-listed = { $list } lists { $subject } (answer { $code }). Some mail servers refuse your mail because of this. Find out why first: the page of the list says what it saw. Fix the cause, then ask the list to remove you.
azworkspace-rep-dnsbl-refused = { $list } did not answer the question. It refuses questions that come through big public resolvers, or that ask too much. This is not a listing.
azworkspace-rep-dnsbl-clear = None of { $count } block lists names you.
azworkspace-rep-dnsbl-clear-some = { $count } block lists do not name you.
azworkspace-rep-dnsbl-unclear = Azlin could not ask { $lists }. This is not a listing. Try again later.
azworkspace-rep-dmarc-unreadable = This DMARC report could not be read.
azworkspace-rep-dmarc-none-yet = No DMARC reports yet. The large mail providers send one a day, once you send them mail.
azworkspace-rep-dmarc-good = { $percent } % of { $messages } mails passed DMARC, in { $reports } reports.
azworkspace-rep-dmarc-some-fail = Only { $percent } % of { $messages } mails passed DMARC, in { $reports } reports. The senders that fail are listed below.
azworkspace-rep-dmarc-own-fails = { $failed } of { $messages } mails from your server { $ip } failed DMARC. Check that DKIM signs the mail and that SPF names the server.
azworkspace-rep-dmarc-other-fails = { $failed } of { $messages } mails from { $ip } failed DMARC. That address is not your server. It may be a forwarder, or someone who sends as your domain.
azworkspace-rep-dmarc-ok = DMARC is set at { $name }. The policy is { $policy }.
azworkspace-rep-dmarc-ok-none = DMARC is set at { $name }. The policy is none: it only watches. After some weeks of clean reports you can change it to quarantine.
azworkspace-rep-dmarc-missing = There is no DMARC record at { $name }. Large providers trust a domain more when it has one. Add the records of the DNS step.
azworkspace-rep-dmarc-wrong = The DMARC record at { $name } is not the one Azlin made. It says: { $found }
azworkspace-rep-rdns-relay = Not needed: your mail leaves through your relay, so the reverse name of this server does not matter.
azworkspace-rep-rdns-ok = The address { $ip } names { $host }, and { $host } gives { $ip } back. This is what mail providers look for.
azworkspace-rep-rdns-other-name = The address { $ip } names { $host }, and that checks out. Your mail host is called { $wanted }. Ask your hosting company to set the reverse name to { $wanted }.
azworkspace-rep-rdns-not-confirmed = The address { $ip } names { $names }, but that name does not give { $ip } back. Ask your hosting company to set the reverse name of { $ip } to { $wanted }.
azworkspace-rep-rdns-missing = The address { $ip } has no reverse name. Many providers refuse mail from such a server. Ask your hosting company to set it to { $wanted }. Only they can do this.
azworkspace-rep-rdns-unknown = Azlin could not ask for the reverse name of { $ip }. Try again later.
azworkspace-rep-dns-unknown = Azlin could not ask DNS for { $name }. Try again later.
azworkspace-rep-spf-ok = SPF is set at { $name }. It says which servers may send your mail.
azworkspace-rep-spf-missing = There is no SPF record at { $name }. Without it, many providers put your mail into spam. Add the records of the DNS step.
azworkspace-rep-spf-wrong = The SPF record at { $name } says something else: { $found } Mail from your server may not pass. The DNS step shows the record Azlin wants.
azworkspace-rep-dkim-ok = DKIM is set at { $name }. Your mail is signed, so a provider can see that nobody changed it on the way.
azworkspace-rep-dkim-missing = The DKIM key is not in DNS at { $name }. Your mail is signed, but a provider cannot check the signature. Add the records of the DNS step.
azworkspace-rep-dkim-wrong = The DKIM key at { $name } is not the one your server made: { $found } Mail may fail the check.
azworkspace-rep-tls-relay = The connection to your relay is protected. Azlin does not send to it without protection.
azworkspace-rep-tls-plain = { $percent } % of your last { $mails } mails left without a protected connection. The other server did not offer protection. This is usually not in your hands.
azworkspace-rep-tls-ok = { $percent } % of your last { $mails } mails were sent over a protected connection.
azworkspace-rep-delivery-early = { $mails } mails with an outcome so far. A rate needs at least { $needed }. It is too early to say how delivery goes.
azworkspace-rep-delivery-ok = Delivery looks healthy: { $bounced } % of { $mails } mails bounced and { $deferred } % were delayed.
azworkspace-rep-delivery-bounces = Too many mails bounce: { $bounced } % of { $mails }. The other servers refuse them for good. Look at the addresses you send to, and at the checks above.
azworkspace-rep-delivery-some-bounces = Some mails bounce: { $bounced } % of { $mails }. A few wrong addresses are normal. If it grows, look at the checks above.
azworkspace-rep-delivery-deferred = Other servers ask you to try again later for { $deferred } % of the attempts. New senders are often slowed down. Send less for some days.
azworkspace-rep-warmup-relay = Warming up is the job of your relay. Follow its rules for new senders.
azworkspace-rep-warmup-new = Your server is { $days } days old. Start small: a few dozen mails a day to people who know you, and grow slowly. Mail providers learn who you are over weeks.
azworkspace-rep-warmup-growing = Your server is { $days } days old. Keep growing slowly, and do not send to many new addresses on one day.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google shows senders how Gmail sees their domain: spam rate and reputation. It needs a free account and a DNS record that proves the domain is yours. It shows data only when you send enough mail to Gmail. Azlin does not log in there.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft shows the owner of a server address how Outlook and Hotmail see its mail. It needs a free account, and you must prove that the address is yours. Azlin does not log in there.
azworkspace-port25-open = Your server can send mail. Outgoing port 25 is open.
azworkspace-port25-shut = Your server can receive mail, but cannot send yet. Your provider keeps this closed at first.
azworkspace-port25-unclear = Azlin could not tell whether your server can send mail. Try again in a moment.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Only admins and owners of the workspace may change the pages.
azworkspace-pages-unknown = There is no such page.
azworkspace-pages-limit-pages = A workspace holds at most { $max } pages.
azworkspace-pages-limit-vms = A page may be served by at most { $max } Pages VMs.
azworkspace-pages-file-empty = Choose the file of the page.
azworkspace-pages-file-too-long = The name of the file may have at most { $max } characters.
azworkspace-pages-file-not-sdt = The file must end in .sdt.
azworkspace-pages-file-name = That is not the name of a file. Give the name only, without a folder.
azworkspace-pages-file-exists = The file { $file } is a page already.
azworkspace-pages-name-empty = Give the page a name.
azworkspace-pages-name-exists = A page named { $name } is in the list already.
azworkspace-pages-mode-link = Link
azworkspace-pages-mode-proxy = Proxy
azworkspace-pages-mode-cleared-proxy = The address and the Pages VMs of the page were taken away. A Link page has none.
azworkspace-pages-mode-cleared-link = The share link of the page was taken away. A Proxy page is served under its own address.
azworkspace-pages-address-empty = Type the address of the page.
azworkspace-pages-address-invalid = { $name } is not an address that visitors can type. Use a name such as www.example.org.
azworkspace-pages-address-exists = The address { $name } belongs to another page.
azworkspace-pages-address-needs-proxy = Only a Proxy page has an address. A Link page is its share link.
azworkspace-pages-vm-needs-proxy = Only a Proxy page is served by Pages VMs.
azworkspace-pages-vm-not-a-vm = That server is not a Pages VM.
azworkspace-pages-link-needs-link = Only a Link page has a share link.
azworkspace-pages-link-empty = Paste the share link.
azworkspace-pages-link-too-long = A share link has at most { $max } characters.
azworkspace-pages-link-spaces = The link has a space or a line break in it. Paste it again, in one piece.
azworkspace-pages-link-not-https = A share link starts with https://.
azworkspace-pages-link-credentials = The link holds a user name. A share link has none.
azworkspace-pages-link-host = The address in the link is not the name of a server.
azworkspace-pages-link-query = The link has a ? before the #. Paste the link as it was made.
azworkspace-pages-link-no-key = The link has no part after a #, so it cannot open a page. Paste the whole link.
azworkspace-pages-link-key = The part after the # holds no key. Paste the whole link.
azworkspace-pages-link-manifest = The list of the page in the link is not an https:// address.
azworkspace-pages-version-unknown = The version { $version } is not in the list.
azworkspace-pages-no-older = There is no older version to go back to.
azworkspace-pages-state-paused = Paused
azworkspace-pages-state-no-link = No share link yet
azworkspace-pages-state-link-ok = Served from its share link
azworkspace-pages-state-no-address = No address yet
azworkspace-pages-state-no-vm = No Pages VM yet
azworkspace-pages-state-vm-down = { $vm } does not answer
azworkspace-pages-state-vm-quiet = { $vm } needs a look
azworkspace-pages-state-cert-ended = The certificate has ended
azworkspace-pages-state-cert-soon = { $days ->
    [0] The certificate ends today
    [one] The certificate ends tomorrow
   *[other] The certificate ends in { $days } days
}
azworkspace-pages-state-no-version = Waiting for the first version
azworkspace-pages-state-proxy-ok = Served
azworkspace-pages-vm-reporting = Reporting
azworkspace-pages-vm-no-report = No report for 2 minutes
azworkspace-pages-vm-state-ok = Reporting
azworkspace-pages-vm-state-unknown = Not heard from yet
azworkspace-pages-clear-text = The proxy on { $vm } will read this page in clear text. Visitors see it anyway. The storage never does.
azworkspace-pages-clear-text-many = The proxies on { $vms } will read this page in clear text. Visitors see it anyway. The storage never does.
azworkspace-pages-heal = { $count ->
    [one] One entry of the pages did not fit any more and was corrected.
   *[other] { $count } entries of the pages did not fit any more and were corrected.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Pages
azworkspace-view-pages = Pages
azworkspace-view-pages-vms = Pages VMs
azworkspace-view-links = Share links
azworkspace-pages-add = Add a page
azworkspace-pages-intro = A page is a .sdt file you copied into the folder ~/.azlin/pages. A Link page is served from its share link. A Proxy page is served by your own Pages VMs, under your own address.
azworkspace-pages-empty = No page yet. Copy a .sdt file into ~/.azlin/pages and add it with the button above.
azworkspace-pages-none-open = Choose a page.
azworkspace-pages-served-by-link = From its share link
azworkspace-pages-no-address-short = No address yet
azworkspace-pages-detail-mode = How it is served
azworkspace-pages-mode-note-link = The page is served from its share link. It has no machine and no address of its own.
azworkspace-pages-mode-note-proxy = Your Pages VMs serve the page under your address. They keep the files in memory, ready to send.
azworkspace-pages-address-title = Address
azworkspace-pages-address-none = No address yet.
azworkspace-pages-address-set = Set the address
azworkspace-pages-address-change = Change the address
azworkspace-pages-address-note = The address that visitors type, such as www.example.org. The DNS lines for it are on the page.
azworkspace-pages-vms-title = Pages VMs
azworkspace-pages-vms-none = No Pages VM yet. Add one on the Pages VMs tab.
azworkspace-pages-dns-title = DNS lines
azworkspace-pages-dns-note = These lines go into the DNS of { $zone }.
azworkspace-pages-dns-none = Set the address and choose a Pages VM. The lines are here then.
azworkspace-pages-dns-copy = Copy the lines
azworkspace-pages-link-title = Share link
azworkspace-pages-link-none = No share link yet.
azworkspace-pages-link-add = Paste the share link
azworkspace-pages-link-new = Paste a new link
azworkspace-pages-link-remove = Remove the link
azworkspace-pages-link-tail = The key ends in { $tail }
azworkspace-pages-link-store = The page is kept at { $store }
azworkspace-pages-link-from = Added { $date }
azworkspace-pages-link-field = Share link
azworkspace-pages-link-placeholder = https://
azworkspace-pages-link-note = The link opens the page for anyone who has it. Only its end is shown here. The rest is kept in the key store of this device.
azworkspace-pages-link-go = Use this link
azworkspace-pages-versions-title = Versions
azworkspace-pages-versions-none = No version has come in yet. Copy the file into ~/.azlin/pages.
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Live
azworkspace-pages-versions-roll-back = Roll back
azworkspace-pages-versions-all = All versions
azworkspace-pages-versions-lead = The live version is the one that visitors get. Roll back to the one before it, or pick one.
azworkspace-pages-make-live = Make live
azworkspace-pages-rename = Rename
azworkspace-pages-pause = Pause
azworkspace-pages-resume = Serve again
azworkspace-pages-remove = Remove
azworkspace-pages-sheet-page = Page
azworkspace-pages-sheet-add = Add a page
azworkspace-pages-sheet-rename = Rename the page
azworkspace-pages-sheet-address = The address of the page
azworkspace-pages-sheet-link = The share link
azworkspace-pages-sheet-versions = Versions
azworkspace-pages-sheet-remove = Remove the page
azworkspace-pages-add-lead = Copy the .sdt file into ~/.azlin/pages first. Then type its name here.
azworkspace-pages-file = File
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-placeholder = Company site
azworkspace-pages-name-note = The name is optional. The name of the file is used when you leave it empty.
azworkspace-pages-address = Address
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Pages VMs that serve the page
azworkspace-pages-add-go = Add the page
azworkspace-pages-rename-go = Rename
azworkspace-pages-address-go = Save the address
azworkspace-pages-remove-title = Remove { $name }?
azworkspace-pages-remove-lead = The page is taken out of the list. The file stays in your folder.
azworkspace-pages-remove-go = Remove the page
azworkspace-pages-vm-add = Add a Pages VM
azworkspace-pages-vms-intro = A Pages VM is a machine that serves your Proxy pages. It runs AzPageProxy. You add it the way you added the mail server.
azworkspace-pages-vms-empty = No Pages VM yet.
azworkspace-pages-vm-open = Open
azworkspace-pages-vm-serves = { $count ->
    [0] Serves no page
    [one] Serves one page
   *[other] Serves { $count } pages
}
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-vm-no-version = Not installed yet
azworkspace-pages-links-intro = A Link page is served from its share link. Only the end of each key is shown. The rest is kept in the key store of this device.
azworkspace-pages-links-empty = No Link page yet.
## Mail: Sending, port 25 and the ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Sending
azworkspace-busy-port25 = Looking at port 25 of your server
azworkspace-busy-port25-key = Looking for the saved key
azworkspace-busy-port25-send = Sending the ticket
azworkspace-port25-title = Can this server send mail?
azworkspace-port25-not-looked = Not checked yet.
azworkspace-port25-not-looked-note = Azlin connects to your server and tries port 25 of a few big mail hosts. It sends no mail.
azworkspace-port25-why = Most providers close outgoing port 25 on a new server. This stops spam. They open it when you ask.
azworkspace-port25-which = Where does your server run?
azworkspace-port25-change = Another provider
azworkspace-port25-asks = The provider asks for:
azworkspace-port25-unconfirmed = Some of this is not confirmed on the page of the provider. Check it there.
azworkspace-port25-open-support = Open the support page of { $provider }
azworkspace-port25-ticket-title = The ticket text
azworkspace-port25-ticket-english = The text is in English. The support team of your provider reads it.
azworkspace-port25-copy = Copy the ticket
azworkspace-port25-send-for-me = Send this ticket for me
azworkspace-port25-purpose = What the server is for (in English)
azworkspace-port25-purpose-placeholder = Mail server of a small business
azworkspace-port25-contact = Your first and last name
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = Messages a day
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = I filed it
azworkspace-port25-not-filed = Not filed after all
azworkspace-port25-waiting = You filed the ticket { $ago }. Azlin looks again every four hours.
azworkspace-port25-gave-up = You filed the ticket { $ago }. Port 25 is still shut. Ask your provider what happened, or send the mail through a relay.
azworkspace-port25-sent-no-number = The app sent a ticket { $ago }. The provider gave no number.
azworkspace-port25-sent-number = The app sent ticket { $id } { $ago }.
azworkspace-port25-filed-now = Noted. Azlin looks again in four hours.
azworkspace-port25-copied = The ticket is copied.
azworkspace-port25-no-ticket = There is no ticket text for this provider.
azworkspace-port25-needs-server = Add a mail server first. Then Azlin can look at port 25.
azworkspace-port25-needs-domain = Add a domain first. The ticket names it.
azworkspace-port25-failed = Azlin could not look at port 25. Check that your server is on and try again.
azworkspace-port25-not-saved = Azlin could not save this page in the workspace folder. It will ask again next time.
azworkspace-port25-line-shut = Your server can receive mail, but cannot send yet. Open the Sending tab.
azworkspace-port25-line-waiting = Your server cannot send yet. The ticket is filed. Azlin looks again every four hours.
azworkspace-port25-line-gave-up = Your server still cannot send mail. The ticket was filed 30 days ago.
azworkspace-port25-send-title = Send the ticket
azworkspace-port25-send-heading = Send the ticket to { $provider }
azworkspace-port25-preview-intro = Azlin sends exactly this to { $provider }. Read it first.
azworkspace-port25-key-from-ticket = It uses the key you saved for tickets.
azworkspace-port25-key-from-order = It uses the key you saved for ordering servers.
azworkspace-port25-key-scope = The key needs this permission: { $scope }
azworkspace-port25-key-wider = This is more than ordering servers needs. Make a key only for this, or use the support page.
azworkspace-port25-send-again-warning = You already sent a ticket to this provider. Sending now opens a second one.
azworkspace-port25-send-now = Send now
azworkspace-port25-send-another = Send another ticket
azworkspace-port25-other-key = Use another key
azworkspace-port25-forget-key = Forget this key
azworkspace-port25-send-done = The ticket is sent. Its number is { $id }.
azworkspace-port25-send-done-no-number = The ticket is sent. The provider gave no number.
azworkspace-port25-send-done-note = Azlin marked it as filed. The provider answers by email. Azlin looks at port 25 again in four hours.
azworkspace-port25-key-intro = Azlin needs your own key at { $provider } to send the ticket.
azworkspace-port25-key-token = Key
azworkspace-port25-key-token-placeholder = Paste the key
azworkspace-port25-key-ovh-app = Application key
azworkspace-port25-key-ovh-app-placeholder = Paste the application key
azworkspace-port25-key-ovh-secret = Application secret
azworkspace-port25-key-ovh-secret-placeholder = Paste the application secret
azworkspace-port25-key-ovh-consumer = Consumer key
azworkspace-port25-key-ovh-consumer-placeholder = Paste the consumer key
azworkspace-port25-key-ovh-region = Region
azworkspace-port25-key-ovh-region-placeholder = eu
azworkspace-port25-key-stays = The key stays in the key store of this computer. Azlin sends it only to { $provider }.
azworkspace-port25-key-save = Save the key
azworkspace-port25-key-saved = The key is saved.
azworkspace-port25-key-forgotten = The key is removed.
azworkspace-port25-key-missing = No key is saved for { $provider }.
azworkspace-port25-key-linode = In the Cloud Manager of Linode, open your profile and then API Tokens. Make a token with the permission Account: Read/Write.
azworkspace-port25-key-vultr = In the customer portal of Vultr, open Account and then API. Copy the key. If you limited the key to some addresses, allow this computer too.
azworkspace-port25-key-ovh = At OVHcloud, make an application and a consumer key with the right to open tickets. You get an application key, an application secret and a consumer key.
azworkspace-port25-key-keyring = The key store of this computer did not work for the key of { $provider }. Nothing was saved or read.
azworkspace-port25-key-unreadable = The key saved for { $provider } cannot be read. Forget it and paste the key again.
azworkspace-port25-key-wrong = This key does not fit { $provider }. Nothing was sent.
azworkspace-port25-send-none = { $provider } has no way to send a ticket from here. Copy the text and send it on the support page.
azworkspace-port25-send-cut-subject = The subject was shortened to { $max } characters.
azworkspace-port25-send-cut-text = The text was shortened to { $max } characters.
azworkspace-port25-send-refused = The address of { $provider } is not a secure address. Nothing was sent.
azworkspace-port25-send-not-sent = Azlin could not reach { $provider }. Nothing was sent.
azworkspace-port25-send-lost = The answer of { $provider } did not come back. The ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-key = { $provider } did not accept the key (status { $status }). Check the key and paste it again.
azworkspace-port25-send-err-permission = { $provider } says the key may not open tickets (status { $status }). The key needs this permission: { $scope }
azworkspace-port25-send-err-rate = { $provider } asks you to wait. Try again in { $seconds } seconds.
azworkspace-port25-send-err-maybe = { $provider } had a problem on its side (status { $status }). The ticket may have arrived. Look at your tickets at { $provider } before you send it again.
azworkspace-port25-send-err-other = { $provider } did not take the ticket (status { $status }): { $message }

## Get a server

azworkspace-vmp-tab = Get a server
azworkspace-vmp-title = Get a server
azworkspace-vmp-intro = You have a domain and no server yet. Order one at a hosting company, with your own account. Azlin shows what each company allows and what it costs. You confirm every order. Azlin takes no payment.
azworkspace-vmp-role-lead = What is the server for?
azworkspace-vmp-list-title = Providers for the { $role }
azworkspace-vmp-lights-note = Each provider has two lights. The first is for traffic that comes in. The second is for traffic that goes out. The question mark shows what a light rests on.
azworkspace-vmp-light-help = What does this light rest on?
azworkspace-vmp-light-title = About this light
azworkspace-vmp-light-none = There is nothing to say about this provider yet.
azworkspace-vmp-light-unsure = (not sure)
azworkspace-vmp-way-api = Order in Azlin
azworkspace-vmp-way-guided = Order on its page
azworkspace-vmp-way-facts = To compare only
azworkspace-vmp-from = From { $price } { $currency } a month
azworkspace-vmp-see-offers = See offers
azworkspace-vmp-guided-open = Start the steps
azworkspace-vmp-offers-title = Offers at { $provider }
azworkspace-vmp-size = { $cpus } CPU, { $ram } GB memory, { $disk } GB disk
azworkspace-vmp-price-month = { $price } { $currency } a month
azworkspace-vmp-badge-cheapest = Cheapest
azworkspace-vmp-badge-recommended = Recommended
azworkspace-vmp-badge-no-mail = Cannot send mail
azworkspace-vmp-choose = Choose
azworkspace-vmp-token-kept = Your token is in the key store of this computer.
azworkspace-vmp-token-session = Your token is held until you close Azlin. The key store did not take it.
azworkspace-vmp-forget-token = Forget the token
azworkspace-vmp-reload = Read again
azworkspace-vmp-hide-out = Hide what is out of stock
azworkspace-vmp-europe = Europe only
azworkspace-vmp-sort-cheapest = Cheapest first
azworkspace-vmp-sort-place = By place
azworkspace-vmp-no-offers = Nothing fits. Change the filters.
azworkspace-vmp-hidden = Offers not shown: { $count }.
azworkspace-vmp-back = Back to the providers
azworkspace-vmp-token-title = Your token for { $provider }
azworkspace-vmp-token-note = Paste the token here. Azlin checks it and keeps it in the key store of this computer. It never writes the token to a file.
azworkspace-vmp-token-label = Token
azworkspace-vmp-token-placeholder = Paste the token
azworkspace-vmp-token-go = Check and keep
azworkspace-vmp-token-forgotten = The token for { $provider } was removed from this computer. At { $provider } it still works until you delete it there.
azworkspace-vmp-token-read-only = This token for { $provider } can only read. Azlin needs a token that can read and write. Make a new one.
azworkspace-vmp-no-token = There is no token for { $provider }. Paste one first.
azworkspace-vmp-confirm-title = Confirm the order
azworkspace-vmp-confirm-delete = Deleting the server at your provider ends the bill.
azworkspace-vmp-caps = Your limits: { $one } { $currency } for one server, { $all } { $currency } for all servers Azlin orders.
azworkspace-vmp-label-provider = Provider
azworkspace-vmp-label-place = Place
azworkspace-vmp-label-size = Size
azworkspace-vmp-label-system = System
azworkspace-vmp-label-price = Price
azworkspace-vmp-offer-gone = This offer is no longer in the list. Nothing was ordered.
azworkspace-vmp-orders-title = Your orders
azworkspace-vmp-orders-open = One order is not finished. A new order is possible when it is.
azworkspace-vmp-state-sent = Sent
azworkspace-vmp-state-pending = Being made
azworkspace-vmp-state-unknown = Answer lost
azworkspace-vmp-state-ready = Ready
azworkspace-vmp-state-failed = Refused
azworkspace-vmp-state-dismissed = Closed
azworkspace-vmp-state-deleting = Being deleted
azworkspace-vmp-state-deleted = Deleted
azworkspace-vmp-order-sending = Sending the order. Do not close Azlin.
azworkspace-vmp-order-sending-note = Azlin sends the order once. It does not send it again, even when the answer is slow.
azworkspace-vmp-following = Waiting for the server. This takes a few minutes.
azworkspace-vmp-look-again = Look again
azworkspace-vmp-dismiss = Close the order
azworkspace-vmp-dismiss-note = Press this only after you looked at your account and there is no server.
azworkspace-vmp-dismissed = The order was closed. You can order again. Azlin asks you again before it orders.
azworkspace-vmp-dismiss-none = This order has a server. It cannot be closed here.
azworkspace-vmp-set-up = Set up the server
azworkspace-vmp-open-server = Open the server
azworkspace-vmp-no-key = Azlin has no key for the new server. Choose the offer again.
azworkspace-vmp-no-address = The provider has not told Azlin the address of the server yet. Look again in a minute.
azworkspace-vmp-ssh-late = { $name } is up, but its SSH port does not answer yet. The setup tries again by itself.
azworkspace-vmp-server-added = { $name } is among your servers now. Check its host key to go on.
azworkspace-vmp-price-changed = The price changed to { $price } { $currency } a month. Nothing was ordered. Read the new offer and confirm again.
azworkspace-vmp-not-allowed = Only administrators of the workspace can order a server.
azworkspace-vmp-plan-unknown = Azlin does not know this plan. Nothing was opened.
azworkspace-vmp-address-empty = Paste the address of the server first.
azworkspace-vmp-guided-title = { $provider }: order on its page
azworkspace-vmp-guided-lead = Azlin cannot order at { $provider } for you. You order on its page, in five short steps. Azlin takes no payment.
azworkspace-vmp-guided-step-place = 1. Choose the place
azworkspace-vmp-guided-step-key = 2. Copy the public key
azworkspace-vmp-guided-key-note = Azlin made this key for the server. This is its public half. It is safe to share. Paste it into the field for the SSH key when you order. The private half stays on this computer.
azworkspace-vmp-guided-key-wait = Azlin is making the key.
azworkspace-vmp-guided-step-order = 3. Order on the page of the provider
azworkspace-vmp-guided-order-note = A button opens the order page of the plan in your browser. You order and pay there.
azworkspace-vmp-guided-step-address = 4. Paste the address
azworkspace-vmp-guided-step-watch = 5. Watch the stock (optional)
azworkspace-vmp-watch = Watch the stock
azworkspace-vmp-watch-note = Plans are often out of stock. Azlin can look at the order page once in five minutes while this page is open. It tells you when a plan is back.
azworkspace-vmp-copy-key = Copy the key
azworkspace-vmp-open-shop = Open the order page
azworkspace-vmp-address-label = Address of the server
azworkspace-vmp-address-placeholder = for example 203.0.113.7
azworkspace-vmp-address-go = Add the server
azworkspace-vmp-busy-open = Reading the offers
azworkspace-vmp-busy-token = Checking the token
azworkspace-vmp-busy-key = Making a key for the server
azworkspace-vmp-busy-order = Sending the order
azworkspace-vmp-busy-look = Looking at your orders
azworkspace-vmp-busy-watch = Looking at the order page
azworkspace-vmp-busy-forget = Removing the token

## Mail: outgoing mail through a relay and the reputation of the server (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: the relay of a domain ("Outgoing mail"), on the Sending tab
azworkspace-relay-title = Outgoing mail of { $domain }
azworkspace-relay-direct = Your server sends the mail of this domain directly.
azworkspace-relay-setup = Send through a relay
azworkspace-relay-through = The mail of this domain goes through { $name }: { $host }, port { $port }.
azworkspace-relay-copy-include = Copy { $include }
azworkspace-relay-include-copied = Copied. Add it to the SPF record of the domain.
azworkspace-relay-no-include = This relay needs no change in your SPF record.
azworkspace-relay-test = Test the relay
azworkspace-relay-change = Change the relay
azworkspace-relay-off = Send directly again
azworkspace-relay-need-server = Set up the mail server first. The relay is set on that server.
azworkspace-relay-busy-test = Testing the relay
azworkspace-relay-busy-on = Testing the relay and switching it on
azworkspace-relay-busy-off = Putting the direct way back
azworkspace-relay-on = The mail of { $domain } now goes through the relay.
azworkspace-relay-direct-again = The mail of { $domain } is sent directly again. The key of the relay is removed from this computer.
azworkspace-relay-direct-again-keyring = The mail of { $domain } is sent directly again. The key of the relay could not be removed from the key store of this computer.
azworkspace-relay-not-saved = The relay is on at your server. Azlin could not save the setting in the workspace folder.
azworkspace-relay-secret-missing = The key of the relay of { $domain } is not in the key store of this computer. Choose "Change the relay" and paste it again.
azworkspace-relay-pick-first = Choose a relay first.
azworkspace-relay-sheet-title = Send through a relay
azworkspace-relay-form-heading = Relay for { $domain }
azworkspace-relay-steps = You sign up at the relay yourself. Then you paste the login here. Azlin tests the login from your server before it changes anything.
azworkspace-relay-which = Which relay?
azworkspace-relay-own = My own relay
azworkspace-relay-get-own = Ask the people who run your relay for the host, the port, the user name and the key or password.
azworkspace-relay-unverified = Not everything about { $name } was checked against its own pages: { $what }. Compare it with the page of the service.
azworkspace-relay-fact-host = the host
azworkspace-relay-fact-ports = the ports
azworkspace-relay-fact-login = the login
azworkspace-relay-fact-regions = the regions
azworkspace-relay-fact-spf = the SPF entry
azworkspace-relay-fact-other = other settings
azworkspace-relay-signup = Open the signup of { $name }
azworkspace-relay-docs = Open the SMTP page of { $name }
azworkspace-relay-region = Region
azworkspace-relay-port = Port
azworkspace-relay-port-tls = { $port } (TLS)
azworkspace-relay-port-starttls = { $port } (STARTTLS)
azworkspace-relay-user = User name
azworkspace-relay-user-placeholder = Copy it from the relay
azworkspace-relay-user-fixed = The user name is always { $user }.
azworkspace-relay-host = Host of the relay
azworkspace-relay-host-placeholder = smtp.example.net
azworkspace-relay-secret = Key or password
azworkspace-relay-secret-placeholder = Paste the key or password
azworkspace-relay-secret-stays = The key stays in the key store of this computer. Azlin sends it only to your server, over SSH.
azworkspace-relay-switch-on = Switch on
azworkspace-relay-switch-note = "Switch on" tests the relay first. Only when the test works, Azlin changes the settings of your server, and { $domain } sends through the relay.
azworkspace-relay-plan-unsafe = A value of the relay cannot be put into the setting safely. Nothing was changed.
azworkspace-relay-apply-failed = Your server did not accept the relay setting: { $detail }
azworkspace-port25-use-relay = Use a relay instead

# Mail: the Reputation tab
azworkspace-view-reputation = Reputation
azworkspace-busy-reputation = Looking at the reputation of your server
azworkspace-rep-title = Reputation of { $domain }
azworkspace-rep-intro = Mail providers look at your server before they let your mail into the inbox. This is what they can see, and what you can do about it.
azworkspace-rep-not-looked = Not checked yet. The records come from the last DNS check. The reverse name, the block lists and the delivery rates need a look from your server.
azworkspace-rep-need-server = Set up the mail server first. The look is made from that server.
azworkspace-rep-look-failed = Your server could not be asked for the block lists and the delivery rates.
azworkspace-rep-relay-note = This domain sends through a relay. The mail leaves from the addresses of the relay, so the reverse name and the address lists of your server do not matter.
azworkspace-rep-no-ip = Azlin does not know the public address of your server yet. The reverse name and the block lists of the address are left out.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] One report of your server could not be read. It is left out.
   *[other] { $count } reports of your server could not be read. They are left out.
}
azworkspace-rep-fix-dns = Open the DNS records
azworkspace-rep-open-list = Open the page of { $list }
azworkspace-rep-cards-title = Where the big providers show your reputation
azworkspace-rep-cards-note = Azlin does not sign in there for you. You open the page and sign in yourself.
azworkspace-rep-card-open = Open { $title }
azworkspace-rep-card-unverified = Azlin has not read this page. The address may have changed.

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Copy to your drive
azworkspace-drive-lead = Your server needs three things to copy mail to your drive: the bucket, the region and the public key of the drive.
azworkspace-drive-enter = Enter them
azworkspace-drive-summary = Bucket { $bucket }, region { $region }, key { $key }.
azworkspace-drive-run = Set up the copy
azworkspace-drive-run-again = Run the steps again
azworkspace-drive-change = Change
azworkspace-drive-remove = Remove
azworkspace-drive-open-names = Open the names
azworkspace-drive-waiting = Not all lines of your domain are in the zone yet. Add them, then run the steps again.
azworkspace-drive-credentials-note = The key for uploading is added later, when you sign in to your drive. Until then the copy waits.
azworkspace-drive-not-allowed = Only admins and owners of the workspace may set up the copy.
azworkspace-busy-drive = Setting up the copy to your drive
azworkspace-drive-done = The copy to your drive is set up on the server.
azworkspace-drive-wait-names = The steps stopped before the names. Add the lines of your domain, then run the steps again.
azworkspace-drive-saved = Saved. Press "Set up the copy" to run the steps.
azworkspace-drive-removed = The inputs are removed. What the server has stays there.
azworkspace-drive-needs-mail = Install the mail on the server first.
azworkspace-drive-needs-storage = Choose a drive first. The Settings page asks where your mail is kept.
azworkspace-drive-needs-key = The public key of the drive is missing. Paste it into the form.
azworkspace-drive-drop-bad = { $why ->
    [empty] Nothing was pasted. Paste the public key of the drive.
    [too-big] The text is too long to be a key.
    [not-json] The text is not a key. Paste the record that the drive shows.
   *[other] The text holds no key.
}
azworkspace-drive-list-bad = The list of programs cannot be read.
azworkspace-drive-list-unpublished = The list of programs has files of a local build only. Update the app.
azworkspace-drive-folder-bad = The folder is not a valid path.
azworkspace-drive-folder-missing = The folder { $folder } does not exist on this computer.
azworkspace-drive-names-none = The lines of your domain are not planned yet. Install the mail first.
azworkspace-drive-sheet-form = Inputs of the copy
azworkspace-drive-sheet-remove = Remove the inputs
azworkspace-drive-sheet-lead = Give what the server needs to reach your drive. The key is the public one. Nothing secret is typed here.
azworkspace-drive-bucket = Bucket
azworkspace-drive-bucket-placeholder = for example mail-drops
azworkspace-drive-region = Region
azworkspace-drive-region-placeholder = auto
azworkspace-drive-key = Public key of the drive
azworkspace-drive-key-placeholder = Paste the key, or the text of drop.json
azworkspace-drive-key-kept = A key is saved ({ $key }). Leave this empty to keep it.
azworkspace-drive-folder = Folder of the drive on this computer
azworkspace-drive-folder-placeholder = for example /home/anna/AzDrive/team
azworkspace-drive-folder-note = Optional. The signed settings of your runners are written there.
azworkspace-drive-save = Save
azworkspace-drive-remove-lead = The bucket, the region, the key and the folder are forgotten here. The server keeps what it has.
azworkspace-drive-remove-go = Remove

# ---- deleting an empty group ----
azworkspace-groups-delete = Delete
azworkspace-groups-sheet-delete = Delete a group
azworkspace-groups-delete-title = Delete { $name }?
azworkspace-groups-delete-lead = The group is empty. To keep it and stop new members, archive it instead.
azworkspace-groups-delete-warning = A deleted group cannot be brought back.
azworkspace-groups-delete-go = Delete the group
azworkspace-groups-deleted = { $name } was deleted.

# ---- publishing the settings of the runners (ws_publish.rs, ws_publish_ui.rs, runner_publish) ----
azworkspace-publish-title = Settings for your runners
azworkspace-publish-lead = Your runners read what each one may do and see from one signed file in the folder of your drive. The file holds names, never secrets.
azworkspace-publish-folder = Folder: { $folder }
azworkspace-publish-no-folder = Your drive has no folder yet. Give one with the inputs of the copy to the drive.
azworkspace-publish-give-folder = Give the folder
azworkspace-publish-go = Publish the settings
azworkspace-publish-again = Publish again
azworkspace-publish-state-never = Nothing is published yet.
azworkspace-publish-state-current = Published as version { $rev }. The runners read this version.
azworkspace-publish-state-changed = Changed since version { $rev }. Publish again so that the runners see it.
azworkspace-publish-key-note = The file is signed with a key that stays in the key store of this computer. The public key is written next to it.
azworkspace-publish-needs-folder = Give the folder of your drive first.
azworkspace-publish-done = { $count ->
    [one] Published version { $rev } for one runner.
   *[other] Published version { $rev } for { $count } runners.
}
azworkspace-busy-publish = Signing and writing the settings
azworkspace-runners-publish-failed = The settings could not be written to { $folder }. Reason: { $why }.
azworkspace-runners-publish-folder-missing = The folder { $folder } is not there.

# ---- guests in groups (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Guests in groups
azworkspace-groups-guests-switch = A guest counts for the groups above its project
azworkspace-groups-guests-on = A guest of a project is also in the team and the department that hold it, as every other person is.
azworkspace-groups-guests-off = A guest is only in the groups it was put into, and in none above them.
azworkspace-groups-guests-owner-only = Only owners of the workspace may change this.
azworkspace-groups-guests-set-up = A guest now counts for the groups above its project.
azworkspace-groups-guests-set-stay = A guest now stays in the groups it was put into.
